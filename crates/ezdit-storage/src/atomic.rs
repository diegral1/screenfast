//! Atomic writes: temp sibling + fsync + rename; [`recover_stale_temps`] sweeps crash leftovers.
use crate::StorageError;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
const TEMP_MARKER: &str = ".ezdit-tmp-";
static COUNTER: AtomicU64 = AtomicU64::new(0);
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
pub(crate) fn ensure_dir(path: &Path) -> Result<(), StorageError> {
    fs::create_dir_all(path).map_err(|error| StorageError::io(path, &error))
}
fn sync_dir(path: &Path) {
    #[cfg(unix)]
    if let Ok(dir) = File::open(path)
        && let Err(error) = dir.sync_all()
    {
        tracing::debug!(path = %path.display(), %error, "could not fsync directory");
    }
    #[cfg(not(unix))]
    let _ = path;
}
fn with_temp_file<T>(
    path: &Path,
    write: impl FnOnce(&Path, &mut File) -> std::io::Result<T>,
) -> Result<T, StorageError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    ensure_dir(parent)?;
    let temp = temp_path(path);
    let outcome = (|| -> std::io::Result<T> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        let value = write(&temp, &mut file)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        Ok(value)
    })();
    match outcome {
        Ok(value) => {
            sync_dir(parent);
            Ok(value)
        }
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(StorageError::io(path, &error))
        }
    }
}
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    write_atomic_with(path, |writer| writer.write_all(bytes))
}
pub(crate) fn write_atomic_with(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> std::io::Result<()>,
) -> Result<(), StorageError> {
    with_temp_file(path, |_, file| {
        let mut writer = std::io::BufWriter::new(file);
        write(&mut writer).and_then(|()| writer.flush())
    })
}
pub(crate) fn copy_atomic(source: &Path, destination: &Path) -> Result<u64, StorageError> {
    // `fs::copy` takes the Linux `copy_file_range`/reflink fast path, unlike a generic `io::copy`.
    with_temp_file(destination, |temp, _file| fs::copy(source, temp))
}
pub(crate) fn recover_stale_temps(directory: &Path) -> Result<usize, StorageError> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(StorageError::io(directory, &error)),
    };
    let mut removed = 0;
    for entry in entries {
        let entry = entry.map_err(|error| StorageError::io(directory, &error))?;
        if !entry.file_name().to_string_lossy().contains(TEMP_MARKER) {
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
    let mut bytes =
        Vec::with_capacity(file.metadata().map(|meta| meta.len()).unwrap_or_default() as usize);
    file.read_to_end(&mut bytes)
        .map_err(|error| StorageError::io(path, &error))?;
    Ok(bytes)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::tempdir;
    fn pending_temps(dir: &Path) -> usize {
        fs::read_dir(dir)
            .expect("list")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(TEMP_MARKER))
            .count()
    }
    #[test]
    fn writes_replace_content_and_survive_a_crash_mid_write() {
        let dir = tempdir();
        let path = dir.path().join("project.json");
        write_atomic(&path, b"first").expect("first write");
        write_atomic_with(&path, |writer| {
            writer.write_all(b"sec")?;
            writer.write_all(b"ond")
        })
        .expect("streamed write");
        assert_eq!(read_file(&path).expect("read"), b"second");
        assert_eq!(
            pending_temps(dir.path()),
            0,
            "no temp files may survive a write"
        );
        // Simulate dying after temp creation, before rename: old document stays intact.
        let crashed = temp_path(&path);
        fs::write(&crashed, br#"{"version":2,"id":"half-writ"#).expect("partial temp");
        assert_eq!(read_file(&path).expect("intact"), b"second");
        assert_eq!(recover_stale_temps(dir.path()).expect("sweep"), 1);
        assert!(!crashed.exists());
        write_atomic(&path, br#"{"version":2,"id":"new"}"#).expect("save after recovery");
        assert_eq!(
            read_file(&path).expect("read"),
            br#"{"version":2,"id":"new"}"#
        );
        assert_eq!(recover_stale_temps(dir.path()).expect("sweep again"), 0);
        // `copy_atomic` (via `fs::copy`) reports the copied size and lands the bytes.
        let source = dir.path().join("source.bin");
        let destination = dir.path().join("nested").join("media.bin");
        fs::write(&source, b"hello media").expect("source");
        assert_eq!(copy_atomic(&source, &destination).expect("copy"), 11);
        assert_eq!(read_file(&destination).expect("read"), b"hello media");
    }
}
