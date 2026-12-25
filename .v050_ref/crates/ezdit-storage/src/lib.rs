//! Project bundles, library index, autosave and media registry.
//!
//! A project is a folder on disk (see `docs/ARCHITECTURE.md`, "Rust architecture"):
//!
//! ```text
//! ~/Videos/ezdit/<Name>.ezdit/
//!   project.json
//!   media/<assetId>.<ext>
//!   telemetry/<assetId>.json
//!   cache/
//! ```
//!
//! Every write is atomic (temp file + rename) and every error has one actionable sentence.

#![forbid(unsafe_code)]

mod atomic;
mod autosave;
mod bundle;
mod library;
mod registry;
mod telemetry;

pub use atomic::recover_stale_temps;
pub use autosave::{AUTOSAVE_DELAY, Autosave};
pub use bundle::{Bundle, delete_bundle};
pub use library::{LibraryStore, now_iso8601};
pub use registry::{FileRegistry, delete_managed_file, fingerprint_file};
pub use telemetry::{
    has_telemetry, load_telemetry, parse_telemetry, save_telemetry, telemetry_for_clip,
};

use ezdit_core::{AssetId, ProjectId, UserError};
use ezdit_model::Project;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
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
        /// What is wrong, in one sentence.
        message: String,
    },

    /// The library index is not valid.
    #[error("The project list is damaged: {message}")]
    InvalidLibrary {
        /// What is wrong, in one sentence.
        message: String,
    },

    /// A telemetry file is not a compatible track.
    #[error("This recording's input data is damaged: {message}")]
    InvalidTelemetry {
        /// What is wrong, in one sentence.
        message: String,
    },

    /// A referenced file does not exist.
    #[error("{path} is missing; it may have been moved or deleted.")]
    NotFound {
        /// Path that is gone.
        path: String,
    },

    /// A bundle already exists at the requested path.
    #[error("{path} already contains a project; open it instead of creating a new one.")]
    AlreadyExists {
        /// Bundle folder that is already in use.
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
        /// Path that was refused.
        path: String,
    },
}

impl StorageError {
    /// Wraps an I/O error with its path, translating the common OS error kinds.
    #[must_use]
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

impl LibraryIndex {
    /// Returns entries newest first by their ISO timestamp.
    #[must_use]
    pub fn newest_first(&self) -> Vec<&LibraryEntry> {
        let mut entries: Vec<&LibraryEntry> = self.entries.iter().collect();
        entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        entries
    }
}

/// Paths inside one project bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundlePaths {
    root: PathBuf,
}

impl BundlePaths {
    /// Wraps an existing bundle folder.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Returns the bundle root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns `project.json`.
    #[must_use]
    pub fn project_json(&self) -> PathBuf {
        self.root.join("project.json")
    }

    /// Returns the `media/` folder.
    #[must_use]
    pub fn media_dir(&self) -> PathBuf {
        self.root.join("media")
    }

    /// Returns the `telemetry/` folder.
    #[must_use]
    pub fn telemetry_dir(&self) -> PathBuf {
        self.root.join("telemetry")
    }

    /// Returns the `cache/` folder.
    #[must_use]
    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }

    /// Returns the media path for an asset id with an extension.
    #[must_use]
    pub fn media_path(&self, asset: &AssetId, extension: &str) -> PathBuf {
        let extension = extension.trim_start_matches('.').to_ascii_lowercase();
        let extension = if extension.is_empty() {
            "bin".to_owned()
        } else {
            extension
        };
        self.media_dir().join(format!("{asset}.{extension}"))
    }

    /// Returns the telemetry path for an asset id.
    #[must_use]
    pub fn telemetry_path(&self, asset: &AssetId) -> PathBuf {
        self.telemetry_dir().join(format!("{asset}.json"))
    }

    /// Creates `media/`, `telemetry/` and `cache/` when missing.
    pub(crate) fn ensure_layout(&self) -> Result<(), StorageError> {
        for directory in [
            self.root.clone(),
            self.media_dir(),
            self.telemetry_dir(),
            self.cache_dir(),
        ] {
            atomic::ensure_dir(&directory)?;
        }
        Ok(())
    }

    /// Resolves a project-relative media path against the bundle root.
    #[must_use]
    pub fn resolve_relative(&self, relative: &Path) -> PathBuf {
        if relative.is_absolute() {
            relative.to_path_buf()
        } else {
            self.root.join(relative)
        }
    }
}

/// Returns `true` when a stored relative path stays inside the bundle root.
///
/// `project.json` can be edited by hand, so a `relPath` such as `../../notes.txt` must never be
/// resolved or deleted outside the bundle.
#[must_use]
pub(crate) fn is_safe_relative(relative: &Path) -> bool {
    !relative.as_os_str().is_empty()
        && relative
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
}

/// The on-disk operations the UI needs from a project bundle.
pub trait ProjectBundle {
    /// Writes the project atomically.
    fn save(&self, project: &Project) -> Result<(), StorageError>;

    /// Reads and migrates the project.
    fn load(&self) -> Result<Project, StorageError>;

    /// Copies or links one media file into the bundle.
    fn import_media(
        &self,
        source: &Path,
        asset: &AssetId,
        copy: bool,
    ) -> Result<ImportOutcome, StorageError>;
}

/// How an imported media file is referenced by the bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportOutcome {
    /// The file was copied into `media/`.
    Copied(PathBuf),
    /// The original absolute path is stored and fingerprinted.
    Linked(PathBuf),
}

/// Resolves media ids to files for the engine.
pub trait MediaRegistry {
    /// Returns the absolute path for a registered asset.
    fn media_path(&self, asset: &AssetId) -> Result<PathBuf, StorageError>;

    /// Registers an existing file, copying it or linking it.
    fn register(
        &mut self,
        asset: AssetId,
        source: &Path,
        copy: bool,
    ) -> Result<ImportOutcome, StorageError>;

    /// Drops a registration without deleting shared media.
    fn unregister(&mut self, asset: &AssetId) -> bool;
}

/// Returns `<app data>/library.json` for a platform app-data directory.
#[must_use]
pub fn library_path(app_data: &Path) -> PathBuf {
    app_data.join("library.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_paths_match_the_documented_layout() {
        let paths = BundlePaths::new("/tmp/My Project.ezdit");
        assert_eq!(
            paths.project_json(),
            Path::new("/tmp/My Project.ezdit/project.json")
        );
        assert_eq!(paths.media_dir(), Path::new("/tmp/My Project.ezdit/media"));
        assert_eq!(
            paths.media_path(&AssetId::from("a1"), "mp4"),
            Path::new("/tmp/My Project.ezdit/media/a1.mp4")
        );
        assert_eq!(
            paths.telemetry_path(&AssetId::from("a1")),
            Path::new("/tmp/My Project.ezdit/telemetry/a1.json")
        );
    }

    #[test]
    fn storage_errors_convert_to_user_errors() {
        let error = StorageError::MissingMedia {
            asset: "a1".to_owned(),
        };
        let user = UserError::from(error);
        assert!(user.message().contains("Relink") || user.message().contains("missing"));
    }

    #[test]
    fn unknown_io_kinds_keep_the_path() {
        let error = std::io::Error::other("boom");
        let mapped = StorageError::io("/tmp/x", &error);
        assert_eq!(mapped.to_string(), "Could not access /tmp/x: boom");
    }
}
