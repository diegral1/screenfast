//! Stable cache keys for source files.
use crate::MediaFingerprint;
use std::path::Path;
use std::time::UNIX_EPOCH;
pub(crate) fn fingerprint(path: &Path) -> MediaFingerprint {
    let metadata = std::fs::metadata(path).ok();
    let modified_ms = metadata
        .as_ref()
        .and_then(|v| v.modified().ok())
        .and_then(|v| v.duration_since(UNIX_EPOCH).ok())
        .map(|v| v.as_millis() as i64)
        .unwrap_or(0);
    MediaFingerprint {
        name: path
            .file_name()
            .map(|v| v.to_string_lossy().into_owned())
            .unwrap_or_default(),
        size: metadata.map(|v| v.len()).unwrap_or(0),
        modified_ms,
    }
}
pub(crate) fn fingerprint_key(path: &Path) -> String {
    let v = fingerprint(path);
    let name = v
        .name
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("_");
    format!("{name}:{}:{}", v.size, v.modified_ms)
}
