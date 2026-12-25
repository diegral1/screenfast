//! Atomic file writes and crash recovery.
//!
//! Every write goes to a sibling temporary file, is flushed to disk, and is then renamed over the
//! destination. A crash therefore leaves either the previous complete file or the new complete
//! file, never a half-written document. Temporary files left behind by a crash are named
//! `<name>.ezdit-tmp-*` and are swept by [`recover_stale_temps`].

use crate::StorageError;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const TEMP_MARKER: &str = ".ezdit-tmp-";

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Returns the sibling temporary path used for an atomic write of `path`.
fn temp_path(path: &Path) -> PathBuf {
    let nonce = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_owned());
    let temp = format!("{name}{TEMP_MARKER}{}-{nanos}-{nonce}", std::process::id());
    match path.parent() {
        Some(parent) => parent.join(temp),
        None => PathBuf::from(temp),
    }
}

/// Creates a directory and all of its parents when missing.
pub(crate) fn ensure_dir(path: &Path) -> Result<(), StorageError> {
    fs::create_dir_all(path).map_err(|error| StorageError::io(path, &error))
}

/// Flushes a directory entry so a rename survives a power loss. Best effort: not every platform
/// allows opening a directory, and a missing flush is not worth failing a user-visible save.
fn sync_dir(path: &Path) {
    #[cfg(unix)]
    {
        if let Ok(dir) = File::open(path)
            && let Err(error) = dir.sync_all()
        {
            tracing::debug!(path = %path.display(), %error, "could not fsync directory");
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// Writes `bytes` to `path` atomically.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    ensure_dir(parent)?;
    let temp = temp_path(path);

    let outcome = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        Ok(())
    })();

    if let Err(error) = outcome {
        let _ = fs::remove_file(&temp);
        return Err(StorageError::io(path, &error));
    }
    sync_dir(parent);
    Ok(())
}

/// Copies `source` to `destination` atomically and returns the number of bytes written.
pub(crate) fn copy_atomic(source: &Path, destination: &Path) -> Result<u64, StorageError> {
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    ensure_dir(parent)?;
    let temp = temp_path(destination);

    let outcome = (|| -> std::io::Result<u64> {
        let mut input = File::open(source)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        let written = std::io::copy(&mut input, &mut output)?;
        output.sync_all()?;
        drop(output);
        fs::rename(&temp, destination)?;
        Ok(written)
    })();

    match outcome {
        Ok(written) => {
            sync_dir(parent);
            Ok(written)
        }
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(StorageError::io(destination, &error))
        }
    }
}

/// Removes temporary files left behind by an interrupted write.
///
/// Returns how many files were swept. Callers run this after opening a bundle; a partial temp
/// file is never referenced by `project.json` and can be removed safely.
pub fn recover_stale_temps(directory: &Path) -> Result<usize, StorageError> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(StorageError::io(directory, &error)),
    };

    let mut removed = 0;
    for entry in entries {
        let entry = entry.map_err(|error| StorageError::io(directory, &error))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.contains(TEMP_MARKER) {
            continue;
        }
        match fs::remove_file(entry.path()) {
            Ok(()) => removed += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(StorageError::io(entry.path(), &error)),
        }
    }
    Ok(removed)
}

/// Reads a whole file, mapping a missing file to `StorageError::NotFound`.
pub(crate) fn read_file(path: &Path) -> Result<Vec<u8>, StorageError> {
    let mut file = File::open(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            StorageError::NotFound {
                path: path.display().to_string(),
            }
        } else {
            StorageError::io(path, &error)
        }
    })?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| StorageError::io(path, &error))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir() -> tempfile::TempDir {
        tempfile::tempdir().expect("temp dir")
    }

    #[test]
    fn write_is_atomic_and_replaces_content() {
        let dir = tempdir();
        let path = dir.path().join("project.json");
        write_atomic(&path, b"first").expect("first write");
        write_atomic(&path, b"second").expect("second write");
        assert_eq!(read_file(&path).expect("read"), b"second");

        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .expect("list")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(TEMP_MARKER))
            .collect();
        assert!(leftovers.is_empty(), "no temp files may survive a write");
    }

    #[test]
    fn a_crash_mid_write_keeps_the_previous_document() {
        let dir = tempdir();
        let path = dir.path().join("project.json");
        write_atomic(&path, br#"{"version":2,"id":"old"}"#).expect("seed");

        // Simulate the process dying after the temp file was created but before the rename.
        let crashed = temp_path(&path);
        fs::write(&crashed, br#"{"version":2,"id":"half-writ"#).expect("partial temp");

        let recovered = read_file(&path).expect("the previous document is intact");
        assert_eq!(recovered, br#"{"version":2,"id":"old"}"#);

        let swept = recover_stale_temps(dir.path()).expect("sweep");
        assert_eq!(swept, 1);
        assert!(!crashed.exists());

        // The next save replaces the document and leaves no temp files behind.
        write_atomic(&path, br#"{"version":2,"id":"new"}"#).expect("save after recovery");
        assert_eq!(
            read_file(&path).expect("read"),
            br#"{"version":2,"id":"new"}"#
        );
        assert_eq!(recover_stale_temps(dir.path()).expect("sweep again"), 0);
    }

    #[test]
    fn a_failed_write_leaves_the_original_untouched() {
        let dir = tempdir();
        let path = dir.path().join("project.json");
        write_atomic(&path, b"original").expect("seed");

        let blocked = dir.path().join("blocked");
        fs::write(&blocked, b"not a directory").expect("file");
        let impossible = blocked.join("project.json");

        assert!(write_atomic(&impossible, b"new").is_err());
        assert_eq!(read_file(&path).expect("read"), b"original");
    }

    #[test]
    fn copy_is_atomic_and_reports_the_size() {
        let dir = tempdir();
        let source = dir.path().join("source.bin");
        let destination = dir.path().join("nested").join("media.bin");
        fs::write(&source, b"hello media").expect("source");
        let written = copy_atomic(&source, &destination).expect("copy");
        assert_eq!(written, 11);
        assert_eq!(read_file(&destination).expect("read"), b"hello media");
    }
}
