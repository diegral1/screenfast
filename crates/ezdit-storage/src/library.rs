//! The recent-projects index stored next to the app data folder.
use crate::atomic::{ensure_dir, read_file, recover_stale_temps, write_atomic};
use crate::{LibraryEntry, LibraryIndex, StorageError, library_path};
use ezdit_core::ProjectId;
use ezdit_model::Project;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
const MAX_ENTRIES: usize = 100;
/// Current UTC time as an ISO-8601 timestamp (`2026-12-04T13:05:09Z`).
pub fn now_iso8601() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    format_epoch_seconds(seconds)
}
fn format_epoch_seconds(seconds: u64) -> String {
    let seconds = i64::try_from(seconds).unwrap_or(i64::MAX);
    let days = seconds.div_euclid(86_400);
    let rem = seconds.rem_euclid(86_400);
    let (hour, minute, second) = (rem / 3_600, (rem % 3_600) / 60, rem % 60);
    // Civil-from-days, after Howard Hinnant's public-domain algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    year += i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}
fn invalid_library(message: String) -> StorageError {
    StorageError::InvalidLibrary { message }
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
    pub(crate) fn open_at(path: impl Into<PathBuf>) -> Result<Self, StorageError> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            ensure_dir(parent)?;
        }
        let index = match fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => {
                let bytes = read_file(&path)?;
                serde_json::from_slice(&bytes)
                    .map_err(|error| invalid_library(error.to_string()))?
            }
            Ok(_) => return Err(invalid_library(format!("{} is not a file", path.display()))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => LibraryIndex::default(),
            Err(error) => return Err(StorageError::io(&path, &error)),
        };
        Ok(Self { path, index })
    }
    /// Index file path.
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Borrows the index.
    pub fn index(&self) -> &LibraryIndex {
        &self.index
    }
    /// Entries newest first. Kept: live callers in `ezdit-app` (CLI + project library).
    pub fn newest_first(&self) -> Vec<&LibraryEntry> {
        let mut entries: Vec<&LibraryEntry> = self.index.entries.iter().collect();
        entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        entries
    }
    /// Last opened project id.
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
        let bytes = serde_json::to_vec_pretty(&self.index)
            .map_err(|error| invalid_library(error.to_string()))?;
        write_atomic(&self.path, &bytes)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{project_at as pa, tempdir};
    #[test]
    fn index_round_trips_sorts_replaces_and_reports_damage() {
        for (seconds, want) in [
            (0, "1970-01-01T00:00:00Z"),
            (1_704_067_200, "2024-01-01T00:00:00Z"),
        ] {
            assert_eq!(format_epoch_seconds(seconds), want);
        }
        let dir = tempdir();
        let mut s = LibraryStore::open(dir.path()).expect("open");
        let (o, n) = (Path::new("/tmp/o.ezdit"), Path::new("/tmp/n.ezdit"));
        s.record_saved(&pa("old", "Old", "2026-01-01"), o, None);
        let new_project = pa("new", "New", "2026-06-01");
        s.record_saved(&new_project, n, Some(PathBuf::from("/tmp/t.webp")));
        s.mark_opened(&ProjectId::from("new"));
        s.save().expect("save");
        let mut r = LibraryStore::open(dir.path()).expect("reload");
        assert_eq!(r.newest_first()[0].name, "New");
        assert_eq!(r.last_opened(), Some(&ProjectId::from("new")));
        assert_eq!(r.index().entries.len(), 2);
        r.record_saved(&pa("new", "Renamed", "2026-07-01"), n, None);
        assert_eq!(r.index().entries.len(), 2);
        assert_eq!(r.newest_first()[0].name, "Renamed");
        assert!(r.remove(&ProjectId::from("new")));
        assert_eq!(r.last_opened(), None);
        assert_eq!(r.index().entries.len(), 1);
        let damaged = tempdir();
        fs::write(library_path(damaged.path()), b"{ not json").expect("corrupt");
        let error = LibraryStore::open(damaged.path()).expect_err("must fail");
        assert!(matches!(error, StorageError::InvalidLibrary { .. }));
    }
}
