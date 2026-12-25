//! The recent-projects index stored next to the app data folder.

use crate::atomic::{ensure_dir, read_file, recover_stale_temps, write_atomic};
use crate::{LibraryEntry, LibraryIndex, StorageError, library_path};
use ezdit_core::ProjectId;
use ezdit_model::Project;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum number of recent projects kept on disk.
const MAX_ENTRIES: usize = 100;

/// Returns the current UTC time as an ISO-8601 timestamp (`2026-12-04T13:05:09Z`).
#[must_use]
pub fn now_iso8601() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    format_epoch_seconds(seconds)
}

/// Formats Unix seconds as an ISO-8601 UTC timestamp.
fn format_epoch_seconds(seconds: u64) -> String {
    let seconds = i64::try_from(seconds).unwrap_or(i64::MAX);
    let days = seconds.div_euclid(86_400);
    let remainder = seconds.rem_euclid(86_400);
    let hour = remainder / 3_600;
    let minute = (remainder % 3_600) / 60;
    let second = remainder % 60;

    // Civil-from-days, after Howard Hinnant's public-domain algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// The library index together with the file it is stored in.
#[derive(Clone, Debug)]
pub struct LibraryStore {
    path: PathBuf,
    index: LibraryIndex,
}

impl LibraryStore {
    /// Loads `<app data>/library.json`, or starts an empty index on first launch.
    pub fn open(app_data: &Path) -> Result<Self, StorageError> {
        ensure_dir(app_data)?;
        recover_stale_temps(app_data)?;
        Self::open_at(library_path(app_data))
    }

    /// Loads a library index from an explicit path.
    pub fn open_at(path: impl Into<PathBuf>) -> Result<Self, StorageError> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            ensure_dir(parent)?;
        }
        let index = match fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => {
                let bytes = read_file(&path)?;
                serde_json::from_slice(&bytes).map_err(|error| StorageError::InvalidLibrary {
                    message: error.to_string(),
                })?
            }
            Ok(_) => {
                return Err(StorageError::InvalidLibrary {
                    message: format!("{} is not a file", path.display()),
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => LibraryIndex::default(),
            Err(error) => return Err(StorageError::io(&path, &error)),
        };
        Ok(Self { path, index })
    }

    /// Returns the index file path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Borrows the index.
    #[must_use]
    pub fn index(&self) -> &LibraryIndex {
        &self.index
    }

    /// Returns entries newest first.
    #[must_use]
    pub fn newest_first(&self) -> Vec<&LibraryEntry> {
        self.index.newest_first()
    }

    /// Returns the last opened project id.
    #[must_use]
    pub fn last_opened(&self) -> Option<&ProjectId> {
        self.index.last_opened.as_ref()
    }

    /// Records a save, replacing any existing entry for the same project.
    pub fn record_saved(&mut self, project: &Project, root: &Path, thumbnail: Option<PathBuf>) {
        let updated_at = if project.updated_at.is_empty() {
            now_iso8601()
        } else {
            project.updated_at.clone()
        };
        let entry = LibraryEntry {
            id: project.id.clone(),
            name: project.name.clone(),
            path: root.to_path_buf(),
            updated_at,
            thumbnail,
        };
        self.upsert(entry);
    }

    /// Inserts or replaces an entry, keeping the index bounded and newest first.
    pub fn upsert(&mut self, entry: LibraryEntry) {
        self.index
            .entries
            .retain(|existing| existing.id != entry.id);
        self.index.entries.push(entry);
        self.index
            .entries
            .sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        self.index.entries.truncate(MAX_ENTRIES);
    }

    /// Removes an entry, clearing `lastOpened` when it pointed at that project.
    pub fn remove(&mut self, id: &ProjectId) -> bool {
        let before = self.index.entries.len();
        self.index.entries.retain(|entry| &entry.id != id);
        if self.index.last_opened.as_ref() == Some(id) {
            self.index.last_opened = None;
        }
        self.index.entries.len() != before
    }

    /// Marks a project as the most recently opened one.
    pub fn mark_opened(&mut self, id: &ProjectId) {
        self.index.last_opened = Some(id.clone());
    }

    /// Writes the index atomically.
    pub fn save(&self) -> Result<(), StorageError> {
        let bytes = serde_json::to_vec_pretty(&self.index).map_err(|error| {
            StorageError::InvalidLibrary {
                message: error.to_string(),
            }
        })?;
        write_atomic(&self.path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str, name: &str, updated_at: &str) -> Project {
        let mut project = Project::blank(ProjectId::from(id), name);
        project.updated_at = updated_at.to_owned();
        project
    }

    #[test]
    fn iso_timestamps_are_utc() {
        assert_eq!(format_epoch_seconds(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_epoch_seconds(1_704_067_200), "2024-01-01T00:00:00Z");
    }

    #[test]
    fn index_round_trips_and_sorts_newest_first() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut store = LibraryStore::open(dir.path()).expect("open");
        store.record_saved(
            &project("old", "Old", "2026-01-01T00:00:00Z"),
            Path::new("/tmp/old.ezdit"),
            None,
        );
        store.record_saved(
            &project("new", "New", "2026-06-01T00:00:00Z"),
            Path::new("/tmp/new.ezdit"),
            Some(PathBuf::from("/tmp/new.ezdit/cache/thumbnail.webp")),
        );
        store.mark_opened(&ProjectId::from("new"));
        store.save().expect("save");

        let reloaded = LibraryStore::open(dir.path()).expect("reload");
        assert_eq!(reloaded.newest_first()[0].name, "New");
        assert_eq!(reloaded.last_opened(), Some(&ProjectId::from("new")));
        assert_eq!(reloaded.index().entries.len(), 2);
    }

    #[test]
    fn saving_the_same_project_replaces_its_entry() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut store = LibraryStore::open(dir.path()).expect("open");
        store.record_saved(
            &project("p1", "First", "2026-01-01T00:00:00Z"),
            Path::new("/tmp/a.ezdit"),
            None,
        );
        store.record_saved(
            &project("p1", "Renamed", "2026-02-01T00:00:00Z"),
            Path::new("/tmp/a.ezdit"),
            None,
        );
        assert_eq!(store.index().entries.len(), 1);
        assert_eq!(store.index().entries[0].name, "Renamed");
    }

    #[test]
    fn removing_the_last_opened_project_clears_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut store = LibraryStore::open(dir.path()).expect("open");
        store.record_saved(
            &project("p1", "One", "2026-01-01T00:00:00Z"),
            Path::new("/tmp/a.ezdit"),
            None,
        );
        store.mark_opened(&ProjectId::from("p1"));
        assert!(store.remove(&ProjectId::from("p1")));
        assert!(store.last_opened().is_none());
        assert!(store.index().entries.is_empty());
    }

    #[test]
    fn a_damaged_index_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(library_path(dir.path()), b"{ not json").expect("corrupt");
        let error = LibraryStore::open(dir.path()).expect_err("must fail");
        assert!(matches!(error, StorageError::InvalidLibrary { .. }));
    }
}
