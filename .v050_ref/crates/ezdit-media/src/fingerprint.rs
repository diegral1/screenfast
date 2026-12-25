//! Stable cache keys for source files.

use crate::MediaFingerprint;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Reads name, size and last-modified time without opening the file contents.
#[must_use]
pub fn fingerprint(path: &Path) -> MediaFingerprint {
    let metadata = std::fs::metadata(path).ok();
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let size = metadata.as_ref().map(|value| value.len()).unwrap_or(0);
    let modified_ms = metadata
        .and_then(|value| value.modified().ok())
        .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0);
    MediaFingerprint {
        name,
        size,
        modified_ms,
    }
}

/// Formats a fingerprint the same way the TypeScript engine does, for persisted cache keys.
#[must_use]
pub fn fingerprint_key(path: &Path) -> String {
    let value = fingerprint(path);
    let name = value
        .name
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("_");
    format!("{name}:{}:{}", value.size, value.modified_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_still_hashes_its_name() {
        let value = fingerprint_key(Path::new("/tmp/Does Not Exist.mp4"));
        assert!(value.starts_with("does_not_exist.mp4:0:"));
    }

    #[test]
    fn real_file_records_size() {
        let path = std::env::temp_dir().join("ezdit-fingerprint-test.bin");
        std::fs::write(&path, b"abc").unwrap();
        let value = fingerprint(&path);
        assert_eq!(value.name, "ezdit-fingerprint-test.bin");
        assert_eq!(value.size, 3);
        let _ = std::fs::remove_file(path);
    }
}
