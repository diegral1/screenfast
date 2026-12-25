//! Cheap extension/MIME based media-kind detection.

use crate::MediaKind;
use std::path::Path;

const VIDEO_EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv", "ogv"];
const AUDIO_EXTENSIONS: &[&str] = &["mp3", "m4a", "aac", "wav", "flac", "ogg", "oga", "opus"];
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "avif", "gif", "bmp"];

/// Returns the lowercase extension without the dot.
#[must_use]
pub(crate) fn extension_of(path: &Path) -> String {
    path.extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Guesses the kind from the file extension. The probe still inspects the tracks.
#[must_use]
pub(crate) fn guess_from_path(path: &Path) -> Option<MediaKind> {
    let extension = extension_of(path);
    if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        Some(MediaKind::Image)
    } else if AUDIO_EXTENSIONS.contains(&extension.as_str()) {
        Some(MediaKind::Audio)
    } else if VIDEO_EXTENSIONS.contains(&extension.as_str()) {
        Some(MediaKind::Video)
    } else {
        None
    }
}

/// Returns the MIME type for an extension.
#[must_use]
pub(crate) fn mime_for_path(path: &Path) -> &'static str {
    match extension_of(path).as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "ogv" => "video/ogg",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "ogg" | "oga" => "audio/ogg",
        "opus" => "audio/opus",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_follow_extensions() {
        assert_eq!(guess_from_path(Path::new("a.MP4")), Some(MediaKind::Video));
        assert_eq!(guess_from_path(Path::new("a.wav")), Some(MediaKind::Audio));
        assert_eq!(guess_from_path(Path::new("a.webp")), Some(MediaKind::Image));
        assert_eq!(guess_from_path(Path::new("a.txt")), None);
    }

    #[test]
    fn mime_types_are_stable() {
        assert_eq!(mime_for_path(Path::new("clip.mov")), "video/quicktime");
        assert_eq!(mime_for_path(Path::new("still.jpeg")), "image/jpeg");
        assert_eq!(
            mime_for_path(Path::new("unknown")),
            "application/octet-stream"
        );
    }
}
