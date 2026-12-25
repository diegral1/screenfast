//! A deterministic media provider for headless tests and the welcome scene.
//!
//! No file is read: assets carry synthetic metadata, and registration derives a stable id from
//! the path. Tests that need real probing use `ezdit-media`; this provider only exercises the
//! panel's state machine.

use std::path::{Path, PathBuf};

use ezdit_model::{AssetId, MediaKind};

use super::library::{
    AssetSource, BinAsset, MediaError, MediaProvider, display_name, media_kind_for_path,
};

/// Three assets — one of each kind — for the demo project and tree tests.
#[must_use]
pub fn demo_assets() -> Vec<BinAsset> {
    vec![
        BinAsset {
            id: AssetId::from("video-1"),
            name: "Screen 2026-12-04".to_owned(),
            kind: MediaKind::Video,
            duration: 27.0,
            width: 1920,
            height: 1080,
            has_audio: true,
            file_size: 48_000_000,
            path: Some(PathBuf::from("media/screen.mp4")),
            missing: false,
            source: AssetSource::Import,
        },
        BinAsset {
            id: AssetId::from("image-1"),
            name: "Cover".to_owned(),
            kind: MediaKind::Image,
            duration: 0.0,
            width: 1600,
            height: 900,
            has_audio: false,
            file_size: 420_000,
            path: Some(PathBuf::from("media/cover.png")),
            missing: false,
            source: AssetSource::Import,
        },
        BinAsset {
            id: AssetId::from("audio-1"),
            name: "Narration".to_owned(),
            kind: MediaKind::Audio,
            duration: 27.0,
            width: 0,
            height: 0,
            has_audio: true,
            file_size: 5_200_000,
            path: Some(PathBuf::from("media/narration.wav")),
            missing: false,
            source: AssetSource::Voiceover,
        },
    ]
}

/// An in-memory provider: registration never fails for a supported extension.
#[derive(Debug, Default)]
pub struct DemoMedia {
    next: u64,
}

impl MediaProvider for DemoMedia {
    fn register(&mut self, path: &Path) -> Result<BinAsset, MediaError> {
        let kind = media_kind_for_path(path).ok_or_else(|| MediaError::Unsupported {
            name: display_name(&path.to_string_lossy()),
        })?;
        self.next += 1;
        let name = display_name(&path.to_string_lossy());
        Ok(BinAsset {
            id: AssetId::from(path.to_string_lossy().as_ref()),
            name,
            kind,
            duration: if kind == MediaKind::Image { 0.0 } else { 12.0 },
            width: if kind == MediaKind::Audio { 0 } else { 1280 },
            height: if kind == MediaKind::Audio { 0 } else { 720 },
            has_audio: kind != MediaKind::Image,
            file_size: 1_200_000 + self.next,
            path: Some(path.to_path_buf()),
            missing: false,
            source: AssetSource::Import,
        })
    }

    fn remove(&mut self, _asset: &AssetId) -> Result<(), MediaError> {
        Ok(())
    }

    fn relink(&mut self, _asset: &AssetId, _path: &Path) -> Result<(), MediaError> {
        Ok(())
    }
}
