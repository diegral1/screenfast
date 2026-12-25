//! Turns a recording result into importable media assets.
use super::library::{AssetSource, BinAsset, base_name};
use ezdit_capture::{AssetKind, RecordedAsset, RecordingResult};
use ezdit_core::TelemetryTrack;
use ezdit_editor::placement::PlacementAsset;
use ezdit_model::{AssetId, AssetMetadata, ClipKind, MediaKind, ProjectAsset};
use std::path::PathBuf;
#[derive(Clone, Debug, PartialEq, Eq)]
/// Where the bytes for one recorded source ended up.
pub enum TakeFile {
    /// The file was written.
    Ready {
        /// Path to the recorded file.
        path: PathBuf,
        /// Content fingerprint used to detect the file changing.
        fingerprint: String,
    },
    /// The recorder never wrote the file.
    Missing,
    /// The file exists but could not be read.
    Failed,
}
#[derive(Clone, Debug, PartialEq)]
/// One recorded source whose file could be read.
pub struct ImportedRecordingAsset {
    pub(crate) recorded: RecordedAsset,
    pub(crate) path: PathBuf,
    pub(crate) fingerprint: String,
}
impl ImportedRecordingAsset {
    pub(crate) fn media_kind(&self) -> MediaKind {
        recording_media_kind(self.recorded.kind)
    }
    pub(crate) fn clip_kind(&self) -> ClipKind {
        recording_clip_kind(self.recorded.kind)
    }
    pub(crate) fn asset_id(&self) -> AssetId {
        AssetId::from(self.recorded.id.clone())
    }
    pub(crate) fn name(&self) -> String {
        let file_name = base_name(&self.recorded.file_name);
        let path_name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .map(base_name)
            .unwrap_or_default();
        let name = if file_name.is_empty() {
            path_name
        } else {
            file_name
        };
        if name.is_empty() {
            "Recording".to_owned()
        } else {
            name
        }
    }
    fn has_audio(&self) -> bool {
        self.media_kind() == MediaKind::Audio || self.recorded.has_audio
    }
    fn audio_codec(&self) -> Option<String> {
        (self.media_kind() == MediaKind::Video && self.recorded.has_audio).then(|| "aac".to_owned())
    }
    pub(crate) fn to_bin_asset(&self) -> BinAsset {
        let kind = self.media_kind();
        BinAsset {
            id: self.asset_id(),
            name: self.name(),
            kind,
            duration: self.recorded.duration,
            width: self.recorded.width.unwrap_or(0),
            height: self.recorded.height.unwrap_or(0),
            has_audio: self.has_audio(),
            file_size: self.recorded.bytes,
            path: Some(self.path.clone()),
            missing: false,
            source: AssetSource::Import,
        }
    }
    pub(crate) fn to_project_asset(&self) -> ProjectAsset {
        let kind = self.media_kind();
        let mut metadata = AssetMetadata::image(
            self.recorded.width.unwrap_or(0),
            self.recorded.height.unwrap_or(0),
            self.recorded.mime_type.clone(),
        );
        metadata.kind = kind;
        metadata.duration = self.recorded.duration;
        metadata.audio_codec = self.audio_codec();
        metadata.has_video = kind == MediaKind::Video;
        metadata.has_audio = self.has_audio();
        metadata.file_size = self.recorded.bytes;
        ProjectAsset {
            id: self.asset_id(),
            name: self.recorded.file_name.clone(),
            rel_path: None,
            abs_path: Some(self.path.to_string_lossy().into_owned()),
            fingerprint: self.fingerprint.clone(),
            metadata,
            extra: serde_json::Map::new(),
        }
    }
    pub(crate) fn to_placement_asset(&self) -> PlacementAsset {
        PlacementAsset {
            id: self.asset_id(),
            name: self.name(),
            kind: self.media_kind(),
            clip_kind: Some(self.clip_kind()),
            duration: (self.recorded.duration > 0.0).then_some(self.recorded.duration),
            start_offset: self.recorded.start_offset,
            width: self.recorded.width,
            height: self.recorded.height,
            volume: None,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
/// A take adapted for the editor: readable sources plus what could not be imported.
pub struct RecordingImport {
    /// Sources whose files could be read.
    pub ready: Vec<ImportedRecordingAsset>,
    pub(crate) missing: Vec<AssetKind>,
    pub(crate) failed: Vec<AssetKind>,
    pub(crate) duration: f64,
    pub(crate) telemetry: TelemetryTrack,
}
impl RecordingImport {
    pub(crate) fn screen(&self) -> Option<&ImportedRecordingAsset> {
        self.ready
            .iter()
            .find(|asset| asset.recorded.kind == AssetKind::Screen)
    }
    /// One readable line naming what could not be imported, or `None` when everything worked.
    pub fn warning(&self) -> Option<String> {
        let mut problems = Vec::new();
        for (kinds, phrase) in [
            (&self.missing, "file was missing"),
            (&self.failed, "could not be read"),
        ] {
            for kind in kinds {
                problems.push(format!("the {} {phrase}", recording_asset_label(*kind)));
            }
        }
        if problems.is_empty() {
            return None;
        }
        Some(format!(
            "{}. The rest of the take is on the timeline.",
            problems.join("; ")
        ))
    }
}
pub(crate) fn recording_media_kind(kind: AssetKind) -> MediaKind {
    match kind {
        AssetKind::Mic | AssetKind::SystemAudio => MediaKind::Audio,
        AssetKind::Screen | AssetKind::Webcam => MediaKind::Video,
    }
}
pub(crate) fn recording_clip_kind(kind: AssetKind) -> ClipKind {
    match kind {
        AssetKind::Screen => ClipKind::Screen,
        AssetKind::Webcam => ClipKind::Webcam,
        AssetKind::Mic | AssetKind::SystemAudio => ClipKind::Audio,
    }
}
pub(crate) fn recording_asset_label(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Screen => "screen recording",
        AssetKind::Webcam => "camera recording",
        AssetKind::Mic => "microphone recording",
        AssetKind::SystemAudio => "system audio",
    }
}
/// Resolves every source of a finished take through `resolve`.
pub fn import_recording(
    result: &RecordingResult,
    mut resolve: impl FnMut(&RecordedAsset) -> TakeFile,
) -> RecordingImport {
    let mut ready = Vec::new();
    let mut missing = Vec::new();
    let mut failed = Vec::new();
    let sources = [
        Some(&result.screen),
        result.webcam.as_ref(),
        result.mic.as_ref(),
        result.system_audio.as_ref(),
    ];
    for source in sources.into_iter().flatten() {
        match resolve(source) {
            TakeFile::Ready { path, fingerprint } => ready.push(ImportedRecordingAsset {
                recorded: source.clone(),
                path,
                fingerprint,
            }),
            TakeFile::Missing => missing.push(source.kind),
            TakeFile::Failed => failed.push(source.kind),
        }
    }
    RecordingImport {
        ready,
        missing,
        failed,
        duration: result.duration,
        telemetry: result.telemetry.clone(),
    }
}
