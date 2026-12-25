//! Project bundle folders: create, open, atomic save and media import.
use crate::ImportResult;
use crate::atomic::{copy_atomic, read_file, recover_stale_temps, write_atomic_with};
use crate::{BundlePaths, ImportOutcome, ProjectBundle, StorageError};
use ezdit_core::AssetId;
use ezdit_model::{PROJECT_VERSION, Project};
use std::fs;
use std::path::{Path, PathBuf};
fn invalid_project(message: String) -> StorageError {
    StorageError::InvalidProject { message }
}
/// A project bundle folder on disk. Saves never write `project.json` in place (temp + rename).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bundle {
    paths: BundlePaths,
}
impl Bundle {
    fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            paths: BundlePaths::new(root),
        }
    }
    /// Creates a new bundle at `root`; fails with `AlreadyExists` instead of overwriting.
    pub fn create(root: impl Into<PathBuf>, project: &Project) -> Result<Self, StorageError> {
        let bundle = Self::at(root);
        if bundle.paths.project_json().exists() {
            return Err(StorageError::AlreadyExists {
                path: bundle.paths.root().display().to_string(),
            });
        }
        bundle.paths.ensure_layout()?;
        bundle.save(project)?;
        Ok(bundle)
    }
    /// Opens an existing bundle, sweeping temp files left by an interrupted save.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, StorageError> {
        let bundle = Self::at(root);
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
    /// Bundle paths.
    pub fn paths(&self) -> &BundlePaths {
        &self.paths
    }
    /// Bundle root folder.
    pub fn root(&self) -> &Path {
        self.paths.root()
    }
    /// True when the bundle folder holds a `project.json`.
    pub fn exists(root: &Path) -> bool {
        root.join("project.json").is_file()
    }
}
impl ProjectBundle for Bundle {
    fn save(&self, project: &Project) -> Result<(), StorageError> {
        self.paths.ensure_layout()?;
        write_atomic_with(&self.paths.project_json(), |writer| {
            serde_json::to_writer_pretty(&mut *writer, project)
                .map_err(std::io::Error::other)
                .and_then(|()| writer.write_all(b"\n"))
        })
    }
    fn load(&self) -> Result<Project, StorageError> {
        let bytes = read_file(&self.paths.project_json())?;
        let mut project: Project =
            serde_json::from_slice(&bytes).map_err(|error| invalid_project(error.to_string()))?;
        if project.version > PROJECT_VERSION {
            return Err(invalid_project(format!(
                "it was saved by a newer version of ezdit (format {}); update ezdit to open it",
                project.version
            )));
        }
        project.version = PROJECT_VERSION;
        Ok(project)
    }
    fn import_media(&self, source: &Path, asset: &AssetId, copy: bool) -> ImportResult {
        if !source.is_file() {
            return Err(StorageError::NotFound {
                path: source.display().to_string(),
            });
        }
        if copy {
            Ok(ImportOutcome::Copied(copy_into_media(
                &self.paths,
                source,
                asset,
            )?))
        } else {
            let absolute = fs::canonicalize(source).unwrap_or_else(|_| source.to_path_buf());
            Ok(ImportOutcome::Linked(absolute))
        }
    }
}
/// Removes a bundle folder after confirming it holds a project document.
pub fn delete_bundle(root: &Path) -> Result<(), StorageError> {
    if !Bundle::exists(root) {
        return Err(StorageError::NotFound {
            path: root.display().to_string(),
        });
    }
    fs::remove_dir_all(root).map_err(|error| StorageError::io(root, &error))
}
pub(crate) fn copy_into_media(
    paths: &BundlePaths,
    source: &Path,
    asset: &AssetId,
) -> Result<PathBuf, StorageError> {
    let destination = paths.media_path(asset, &extension_of(source));
    copy_atomic(source, &destination)?;
    Ok(destination)
}
pub(crate) fn extension_of(path: &Path) -> String {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .filter(|extension| !extension.is_empty())
        .unwrap_or_else(|| "bin".to_owned())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{project, tempdir};
    use ezdit_core::{AssetId as A, ProjectId};
    #[test]
    fn lifecycle_create_save_load_import_delete() {
        let dir = tempdir();
        let root = dir.path().join("Demo.ezdit");
        let bundle = Bundle::create(&root, &project("Demo")).expect("create");
        let error = Bundle::create(&root, &project("Other")).expect_err("must refuse");
        assert!(matches!(error, StorageError::AlreadyExists { .. }));
        let empty = dir.path().join("Empty.ezdit");
        fs::create_dir_all(&empty).expect("folder");
        let error = Bundle::open(&empty).expect_err("must fail");
        assert!(matches!(error, StorageError::NotFound { .. }));
        assert!(root.join("project.json").is_file());
        for folder in ["media", "telemetry", "cache"] {
            assert!(root.join(folder).is_dir(), "{folder} must exist");
        }
        let loaded = Bundle::open(&root).expect("open").load().expect("load");
        assert_eq!(loaded.id, ProjectId::from("p1"));
        assert_eq!(loaded.name, "Demo");
        assert_eq!(loaded.version, PROJECT_VERSION);
        bundle.save(&project("After")).expect("save");
        assert_eq!(bundle.load().expect("load").name, "After");
        assert!(!root.join("project.json.ezdit-tmp").exists());
        fs::write(root.join("project.json"), b"{ half").expect("write");
        assert!(matches!(
            bundle.load().expect_err("must fail"),
            StorageError::InvalidProject { .. }
        ));
        bundle.save(&project("After")).expect("save");
        let source = dir.path().join("take.mp4");
        fs::write(&source, b"fake video").expect("source");
        let outcome = bundle
            .import_media(&source, &A::from("a1"), true)
            .expect("import");
        let ImportOutcome::Copied(path) = outcome else {
            panic!("expected a copy")
        };
        assert_eq!(path, root.join("media").join("a1.mp4"));
        assert_eq!(fs::read(&path).expect("read"), b"fake video");
        delete_bundle(&root).expect("delete");
        assert!(!root.exists());
    }
}
