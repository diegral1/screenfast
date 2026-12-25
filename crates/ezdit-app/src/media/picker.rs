use std::path::PathBuf;
const MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "mov", "webm", "m4v", "mkv", "png", "jpg", "jpeg", "webp", "gif", "mp3", "wav", "m4a",
    "aac", "ogg", "flac",
];
pub(crate) fn pick_media_files() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Import media")
        .add_filter("Video, image or audio", MEDIA_EXTENSIONS)
        .pick_files()
        .unwrap_or_default()
}
pub(crate) fn pick_background_file(kind: ezdit_model::BackgroundType) -> Option<PathBuf> {
    let (title, extensions): (&str, &[&str]) = match kind {
        ezdit_model::BackgroundType::Video => (
            "Upload background video",
            &["mp4", "mov", "webm", "m4v", "mkv"],
        ),
        _ => (
            "Upload background image",
            &["png", "jpg", "jpeg", "webp", "gif"],
        ),
    };
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter("Background media", extensions)
        .pick_file()
}
