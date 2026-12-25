//! Project bundle folders: create, open, atomic save and media import.

use crate::atomic::{copy_atomic, ensure_dir, read_file, recover_stale_temps, write_atomic};
use crate::registry::FileRegistry;
use crate::{BundlePaths, ImportOutcome, ProjectBundle, StorageError, is_safe_relative};
use ezdit_core::AssetId;
use ezdit_model::{PROJECT_VERSION, Project};
use std::fs;
use std::path::{Path, PathBuf};

/// A project bundle folder on disk.
///
/// Creating or saving a bundle never writes `project.json` in place: the JSON is written to a
/// temporary sibling and renamed, so a crash leaves the last complete document readable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bundle {
    paths: BundlePaths,
}

impl Bundle {
    /// Creates a new bundle at `root` and writes the first `project.json`.
    ///
    /// Fails with [`StorageError::AlreadyExists`] instead of overwriting a folder that already
    /// holds a project.
    pub fn create(root: impl Into<PathBuf>, project: &Project) -> Result<Self, StorageError> {
        let bundle = Self {
            paths: BundlePaths::new(root),
        };
        if bundle.paths.project_json().exists() {
            return Err(StorageError::AlreadyExists {
                path: bundle.paths.root().display().to_string(),
            });
        }
        bundle.paths.ensure_layout()?;
        bundle.save(project)?;
        Ok(bundle)
    }

    /// Opens an existing bundle and sweeps temporary files left by an interrupted save.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, StorageError> {
        let bundle = Self {
            paths: BundlePaths::new(root),
        };
        if !bundle.paths.project_json().exists() {
            return Err(StorageError::NotFound {
                path: bundle.paths.project_json().display().to_string(),
            });
        }
        bundle.paths.ensure_layout()?;
        recover_stale_temps(bundle.paths.root())?;
        recover_stale_temps(&bundle.paths.media_dir())?;
        recover_stale_temps(&bundle.paths.telemetry_dir())?;
        Ok(bundle)
    }

    /// Returns the bundle paths.
    #[must_use]
    pub fn paths(&self) -> &BundlePaths {
        &self.paths
    }

    /// Returns the bundle root folder.
    #[must_use]
    pub fn root(&self) -> &Path {
        self.paths.root()
    }

    /// Returns the `cache/` folder, creating it when missing.
    pub fn cache_dir(&self) -> Result<PathBuf, StorageError> {
        let directory = self.paths.cache_dir();
        ensure_dir(&directory)?;
        Ok(directory)
    }

    /// Returns the shared thumbnail path inside `cache/`.
    #[must_use]
    pub fn thumbnail_path(&self) -> PathBuf {
        self.paths.cache_dir().join("thumbnail.webp")
    }

    /// Builds a registry seeded with the project's persisted assets.
    #[must_use]
    pub fn registry(&self, project: &Project) -> FileRegistry {
        FileRegistry::from_project(self.paths.clone(), project)
    }

    /// Resolves the file for a persisted asset, checking `relPath` then `absPath`.
    pub fn media_path_for(
        &self,
        project: &Project,
        asset: &AssetId,
    ) -> Result<PathBuf, StorageError> {
        let stored = project
            .assets
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|entry| &entry.id == asset)
            .ok_or_else(|| StorageError::MissingMedia {
                asset: asset.to_string(),
            })?;
        let path = stored
            .rel_path
            .as_deref()
            .filter(|relative| is_safe_relative(Path::new(relative)))
            .map(|relative| self.paths.resolve_relative(Path::new(relative)))
            .or_else(|| stored.abs_path.as_deref().map(PathBuf::from))
            .ok_or_else(|| StorageError::MissingMedia {
                asset: asset.to_string(),
            })?;
        if path.is_file() {
            Ok(path)
        } else {
            Err(StorageError::MissingMedia {
                asset: asset.to_string(),
            })
        }
    }

    /// Writes a thumbnail into `cache/thumbnail.webp` atomically.
    pub fn save_thumbnail(&self, bytes: &[u8]) -> Result<PathBuf, StorageError> {
        self.cache_dir()?;
        let path = self.thumbnail_path();
        write_atomic(&path, bytes)?;
        Ok(path)
    }

    /// Returns `true` when the bundle folder holds a `project.json`.
    #[must_use]
    pub fn exists(root: &Path) -> bool {
        root.join("project.json").is_file()
    }
}

impl ProjectBundle for Bundle {
    fn save(&self, project: &Project) -> Result<(), StorageError> {
        self.paths.ensure_layout()?;
        let json =
            serde_json::to_vec_pretty(project).map_err(|error| StorageError::InvalidProject {
                message: error.to_string(),
            })?;
        let mut bytes = json;
        bytes.push(b'\n');
        write_atomic(&self.paths.project_json(), &bytes)
    }

    fn load(&self) -> Result<Project, StorageError> {
        let bytes = read_file(&self.paths.project_json())?;
        let mut project: Project =
            serde_json::from_slice(&bytes).map_err(|error| StorageError::InvalidProject {
                message: error.to_string(),
            })?;
        if project.version > PROJECT_VERSION {
            return Err(StorageError::InvalidProject {
                message: format!(
                    "it was saved by a newer version of ezdit (format {}); update ezdit to open it",
                    project.version
                ),
            });
        }
        if project.version < PROJECT_VERSION {
            project.version = PROJECT_VERSION;
        }
        Ok(project)
    }

    fn import_media(
        &self,
        source: &Path,
        asset: &AssetId,
        copy: bool,
    ) -> Result<ImportOutcome, StorageError> {
        let mut registry = FileRegistry::empty(self.paths.clone());
        registry.register_asset(asset.clone(), source, copy)?;
        if copy {
            Ok(ImportOutcome::Copied(registry.resolve(asset)?))
        } else {
            let absolute = fs::canonicalize(source).unwrap_or_else(|_| source.to_path_buf());
            Ok(ImportOutcome::Linked(absolute))
        }
    }
}

/// Removes a bundle folder after confirming it holds a project document.
///
/// Media shared with other bundles is untouched because deletion only ever targets this folder.
pub fn delete_bundle(root: &Path) -> Result<(), StorageError> {
    if !Bundle::exists(root) {
        return Err(StorageError::NotFound {
            path: root.display().to_string(),
        });
    }
    fs::remove_dir_all(root).map_err(|error| StorageError::io(root, &error))
}

/// Copies one already-resolved file into a bundle's `media/` folder.
pub(crate) fn copy_into_media(
    paths: &BundlePaths,
    source: &Path,
    asset: &AssetId,
) -> Result<PathBuf, StorageError> {
    let destination = paths.media_path(asset, &extension_of(source));
    copy_atomic(source, &destination)?;
    Ok(destination)
}

/// Returns the lowercase extension of a file, or `bin` when it has none.
pub(crate) fn extension_of(path: &Path) -> String {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .filter(|extension| !extension.is_empty())
        .unwrap_or_else(|| "bin".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ezdit_core::ProjectId;
    use std::fs;

    fn tempdir() -> tempfile::TempDir {
        tempfile::tempdir().expect("temp dir")
    }

    fn project(name: &str) -> Project {
        Project::blank(ProjectId::from("p1"), name)
    }

    #[test]
    fn create_writes_the_layout_and_round_trips() {
        let dir = tempdir();
        let root = dir.path().join("Demo.ezdit");
        Bundle::create(&root, &project("Demo")).expect("create");

        assert!(root.join("project.json").is_file());
        assert!(root.join("media").is_dir());
        assert!(root.join("telemetry").is_dir());
        assert!(root.join("cache").is_dir());

        let opened = Bundle::open(&root).expect("open");
        let loaded = opened.load().expect("load");
        assert_eq!(loaded.id, ProjectId::from("p1"));
        assert_eq!(loaded.name, "Demo");
        assert_eq!(loaded.version, PROJECT_VERSION);
    }

    #[test]
    fn create_refuses_to_overwrite_an_existing_bundle() {
        let dir = tempdir();
        let root = dir.path().join("Demo.ezdit");
        Bundle::create(&root, &project("Demo")).expect("first");
        let error = Bundle::create(&root, &project("Other")).expect_err("must refuse");
        assert!(matches!(error, StorageError::AlreadyExists { .. }));
    }

    #[test]
    fn open_rejects_a_folder_without_a_project() {
        let dir = tempdir();
        let root = dir.path().join("Empty.ezdit");
        fs::create_dir_all(&root).expect("folder");
        let error = Bundle::open(&root).expect_err("must fail");
        assert!(matches!(error, StorageError::NotFound { .. }));
    }

    #[test]
    fn save_replaces_the_document_atomically() {
        let dir = tempdir();
        let root = dir.path().join("Demo.ezdit");
        let bundle = Bundle::create(&root, &project("Before")).expect("create");
        bundle.save(&project("After")).expect("save");

        let loaded = bundle.load().expect("load");
        assert_eq!(loaded.name, "After");
        assert!(!root.join("project.json.ezdit-tmp").exists());
    }

    #[test]
    fn load_reports_damaged_json() {
        let dir = tempdir();
        let root = dir.path().join("Demo.ezdit");
        let bundle = Bundle::create(&root, &project("Demo")).expect("create");
        fs::write(root.join("project.json"), b"{ half").expect("corrupt");
        let error = bundle.load().expect_err("must fail");
        assert!(matches!(error, StorageError::InvalidProject { .. }));
    }

    #[test]
    fn load_rejects_a_newer_format() {
        let dir = tempdir();
        let root = dir.path().join("Demo.ezdit");
        let bundle = Bundle::create(&root, &project("Demo")).expect("create");
        let mut future = project("Future");
        future.version = PROJECT_VERSION + 5;
        fs::write(
            root.join("project.json"),
            serde_json::to_vec(&future).expect("json"),
        )
        .expect("write");
        let error = bundle.load().expect_err("must fail");
        assert!(error.to_string().contains("newer version"));
    }

    #[test]
    fn import_media_copies_into_the_bundle() {
        let dir = tempdir();
        let root = dir.path().join("Demo.ezdit");
        let bundle = Bundle::create(&root, &project("Demo")).expect("create");
        let source = dir.path().join("take.mp4");
        fs::write(&source, b"fake video").expect("source");

        let outcome = bundle
            .import_media(&source, &AssetId::from("a1"), true)
            .expect("import");
        let ImportOutcome::Copied(path) = outcome else {
            panic!("expected a copy");
        };
        assert_eq!(path, root.join("media").join("a1.mp4"));
        assert_eq!(fs::read(&path).expect("read"), b"fake video");
    }

    #[test]
    fn delete_bundle_only_removes_the_folder() {
        let dir = tempdir();
        let root = dir.path().join("Demo.ezdit");
        Bundle::create(&root, &project("Demo")).expect("create");
        let shared = dir.path().join("shared.mp4");
        fs::write(&shared, b"shared").expect("shared");
        delete_bundle(&root).expect("delete");
        assert!(!root.exists());
        assert!(shared.exists());
    }
}
