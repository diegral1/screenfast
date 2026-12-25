//! Cheap extension/MIME based media-kind detection.
use crate::MediaKind;
use std::path::Path;
const KINDS: &[(&str, MediaKind, &[&str])] = &[
    ("video/mp4", MediaKind::Video, &["mp4", "m4v"]),
    ("video/quicktime", MediaKind::Video, &["mov"]),
    ("video/webm", MediaKind::Video, &["webm"]),
    ("video/x-matroska", MediaKind::Video, &["mkv"]),
    ("video/ogg", MediaKind::Video, &["ogv"]),
    ("audio/mpeg", MediaKind::Audio, &["mp3"]),
    ("audio/mp4", MediaKind::Audio, &["m4a"]),
    ("audio/aac", MediaKind::Audio, &["aac"]),
    ("audio/wav", MediaKind::Audio, &["wav"]),
    ("audio/flac", MediaKind::Audio, &["flac"]),
    ("audio/ogg", MediaKind::Audio, &["ogg", "oga"]),
    ("audio/opus", MediaKind::Audio, &["opus"]),
    ("image/png", MediaKind::Image, &["png"]),
    ("image/jpeg", MediaKind::Image, &["jpg", "jpeg"]),
    ("image/webp", MediaKind::Image, &["webp"]),
    ("image/avif", MediaKind::Image, &["avif"]),
    ("image/gif", MediaKind::Image, &["gif"]),
    ("image/bmp", MediaKind::Image, &["bmp"]),
];
pub(crate) fn extension_of(path: &Path) -> String {
    path.extension()
        .map(|v| v.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}
fn kind_entry(path: &Path) -> Option<&'static (&'static str, MediaKind, &'static [&'static str])> {
    let ext = extension_of(path);
    KINDS
        .iter()
        .find(|(_, _, exts)| exts.contains(&ext.as_str()))
}
pub(crate) fn guess_from_path(path: &Path) -> Option<MediaKind> {
    kind_entry(path).map(|e| e.1)
}
pub(crate) fn mime_for_path(path: &Path) -> &'static str {
    kind_entry(path).map_or("application/octet-stream", |e| e.0)
}
