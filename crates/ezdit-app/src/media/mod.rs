//! Local media library, import, previews and project files.
pub(crate) mod library;
pub(crate) mod panel;
pub(crate) mod picker;
pub(crate) mod preview;
pub mod recording_import;
pub(crate) mod thumbs;
pub(crate) use library::{AssetSource, BinAsset, LibraryStatus, MediaLibrary};
pub(crate) use panel::MediaHost;
pub use recording_import::{RecordingImport, TakeFile, import_recording};
#[cfg(test)]
mod tests {
    use crate::media::library::{format_bytes, media_kind_for_path};
    use ezdit_model::MediaKind;
    use std::path::Path;
    #[test]
    fn media_helpers_classify_paths_and_format_sizes() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.0 GB");
        let kinds: Vec<MediaKind> = ["a.mp4", "b.png", "c.wav", "d.txt"]
            .iter()
            .filter_map(|p| media_kind_for_path(Path::new(p)))
            .collect();
        assert_eq!(
            kinds,
            vec![MediaKind::Video, MediaKind::Image, MediaKind::Audio]
        );
    }
}
