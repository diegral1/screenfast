//! Project bundles, library index, autosave and media registry. Every write is atomic (temp file + rename).
#![forbid(unsafe_code)]
mod atomic;
mod autosave;
mod bundle;
mod library;
mod registry;
mod telemetry;

pub use autosave::Autosave;
pub use bundle::{Bundle, delete_bundle};
use ezdit_core::{AssetId, ProjectId, UserError};
use ezdit_model::Project;
pub use library::{LibraryStore, now_iso8601};
pub use registry::{FileRegistry, delete_managed_file, fingerprint_file};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
pub use telemetry::{load_telemetry, parse_telemetry, save_telemetry, telemetry_for_clip};
use thiserror::Error;
/// Errors storage can return. Every `Display` is one actionable sentence.
#[derive(Debug, Error)]
pub enum StorageError {
    /// A disk read or write failed.
    #[error("Could not access {path}: {message}")]
    Io {
        /// Path involved.
        path: String,
        /// Underlying reason.
        message: String,
    },
    /// The project JSON is not valid.
    #[error("This project file is damaged: {message}")]
    InvalidProject {
        /// Underlying reason.
        message: String,
    },
    /// The library index is not valid.
    #[error("The project list is damaged: {message}")]
    InvalidLibrary {
        /// Underlying reason.
        message: String,
    },
    /// A telemetry file is not a compatible track.
    #[error("This recording's input data is damaged: {message}")]
    InvalidTelemetry {
        /// Underlying reason.
        message: String,
    },
    /// A referenced file does not exist.
    #[error("{path} is missing; it may have been moved or deleted.")]
    NotFound {
        /// Path involved.
        path: String,
    },
    /// A bundle already exists at the requested path.
    #[error("{path} already contains a project; open it instead of creating a new one.")]
    AlreadyExists {
        /// Path involved.
        path: String,
    },
    /// A referenced media file is missing.
    #[error("The media file for {asset} is missing; use Relink to point at it again.")]
    MissingMedia {
        /// Asset id whose file is gone.
        asset: String,
    },
    /// The disk is full.
    #[error("There is not enough free disk space to save this project.")]
    Quota,
    /// A file operation was refused by the OS.
    #[error("Permission denied for {path}; choose a folder you can write to.")]
    Permission {
        /// Path involved.
        path: String,
    },
}
impl StorageError {
    /// Wraps an I/O error with its path, translating the common OS error kinds.
    pub fn io(path: impl AsRef<Path>, error: &std::io::Error) -> Self {
        let path = path.as_ref().display().to_string();
        match error.kind() {
            std::io::ErrorKind::PermissionDenied => Self::Permission { path },
            std::io::ErrorKind::NotFound => Self::NotFound { path },
            std::io::ErrorKind::StorageFull => Self::Quota,
            _ => Self::Io {
                path,
                message: error.to_string(),
            },
        }
    }
}
impl From<StorageError> for UserError {
    fn from(error: StorageError) -> Self {
        match error {
            StorageError::MissingMedia { asset } => {
                Self::media(format!("the media file for {asset} is missing"))
            }
            StorageError::InvalidProject { message }
            | StorageError::InvalidLibrary { message }
            | StorageError::InvalidTelemetry { message } => Self::project(message),
            StorageError::NotFound { path } => Self::io(path, "the file is missing"),
            other => Self::project(other.to_string()),
        }
    }
}
/// Autosave status shown in the status bar.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "state", content = "message")]
pub enum SaveStatus {
    /// Nothing to save yet.
    #[default]
    Idle,
    /// A write is in flight.
    Saving,
    /// The newest snapshot is on disk.
    Saved,
    /// The last write failed; the message is user-readable.
    Error(String),
}
/// One recent project in the library index.
#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryEntry {
    pub id: ProjectId,
    pub name: String,
    pub path: PathBuf,
    /// ISO-8601 timestamp of the last save.
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<PathBuf>,
}
/// The recent-projects index stored in app data.
#[allow(missing_docs)]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryIndex {
    #[serde(default)]
    pub entries: Vec<LibraryEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_opened: Option<ProjectId>,
}
/// Paths inside one project bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundlePaths {
    root: PathBuf,
}
impl BundlePaths {
    /// Wraps an existing bundle folder.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    /// Bundle root.
    pub fn root(&self) -> &Path {
        &self.root
    }
    /// `project.json`.
    pub fn project_json(&self) -> PathBuf {
        self.root.join("project.json")
    }
    /// `media/` folder.
    pub fn media_dir(&self) -> PathBuf {
        self.root.join("media")
    }
    /// `telemetry/` folder.
    pub fn telemetry_dir(&self) -> PathBuf {
        self.root.join("telemetry")
    }
    /// `cache/` folder.
    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }
    /// Media path for an asset id with an extension.
    pub fn media_path(&self, asset: &AssetId, extension: &str) -> PathBuf {
        let ext = extension.trim_start_matches('.').to_ascii_lowercase();
        let ext = if ext.is_empty() {
            "bin".to_owned()
        } else {
            ext
        };
        self.media_dir().join(format!("{asset}.{ext}"))
    }
    pub(crate) fn telemetry_path(&self, asset: &AssetId) -> PathBuf {
        self.telemetry_dir().join(format!("{asset}.json"))
    }
    pub(crate) fn ensure_layout(&self) -> Result<(), StorageError> {
        let dirs = [
            self.root.clone(),
            self.media_dir(),
            self.telemetry_dir(),
            self.cache_dir(),
        ];
        for dir in dirs.iter().filter(|dir| !dir.is_dir()) {
            atomic::ensure_dir(dir)?;
        }
        Ok(())
    }
    pub(crate) fn resolve_relative(&self, relative: &Path) -> PathBuf {
        if relative.is_absolute() {
            relative.to_path_buf()
        } else {
            self.root.join(relative)
        }
    }
}
pub(crate) fn is_safe_relative(relative: &Path) -> bool {
    !relative.as_os_str().is_empty()
        && relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}
/// On-disk operations the UI needs from a project bundle.
pub trait ProjectBundle {
    /// Writes the project atomically.
    fn save(&self, project: &Project) -> Result<(), StorageError>;
    /// Reads and migrates the project.
    fn load(&self) -> Result<Project, StorageError>;
    /// Copies or links one media file into the bundle.
    fn import_media(&self, source: &Path, asset: &AssetId, copy: bool) -> ImportResult;
}
/// How an imported media file is referenced by the bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportOutcome {
    /// The file was copied into `media/`.
    Copied(PathBuf),
    /// The original absolute path is stored and fingerprinted.
    Linked(PathBuf),
}
/// Result of importing one media file.
pub type ImportResult = Result<ImportOutcome, StorageError>;
pub(crate) fn library_path(app_data: &Path) -> PathBuf {
    app_data.join("library.json")
}
#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;
    use ezdit_core::ProjectId;
    pub(crate) fn tempdir() -> tempfile::TempDir {
        tempfile::tempdir().expect("temp dir")
    }
    pub(crate) fn project(name: &str) -> Project {
        Project::blank(ProjectId::from("p1"), name)
    }
    pub(crate) fn project_at(id: &str, name: &str, updated_at: &str) -> Project {
        let mut project = Project::blank(ProjectId::from(id), name);
        project.updated_at = updated_at.to_owned();
        project
    }
    pub(crate) fn fixture() -> (tempfile::TempDir, BundlePaths) {
        let dir = tempdir();
        let paths = BundlePaths::new(dir.path().join("Demo.ezdit"));
        paths.ensure_layout().expect("layout");
        (dir, paths)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_and_error_mapping() {
        let paths = BundlePaths::new("/tmp/My Project.ezdit");
        let r = Path::new("/tmp/My Project.ezdit");
        for (got, want) in [
            (paths.project_json(), r.join("project.json")),
            (paths.media_dir(), r.join("media")),
            (
                paths.media_path(&AssetId::from("a1"), "mp4"),
                r.join("media/a1.mp4"),
            ),
            (
                paths.telemetry_path(&AssetId::from("a1")),
                r.join("telemetry/a1.json"),
            ),
        ] {
            assert_eq!(got, want);
        }
        let user = UserError::from(StorageError::MissingMedia {
            asset: "a1".to_owned(),
        });
        assert!(user.message().contains("Relink") || user.message().contains("missing"));
        let mapped = StorageError::io("/tmp/x", &std::io::Error::other("boom"));
        assert_eq!(mapped.to_string(), "Could not access /tmp/x: boom");
    }
}
