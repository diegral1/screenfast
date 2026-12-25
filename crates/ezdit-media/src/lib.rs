//! FFmpeg probe, decode, seek, frame cache, filmstrips and waveforms.
// `unsafe` is denied crate-wide except in the `trim` FFI module (glibc `mallopt`/`malloc_trim`).
#![deny(unsafe_code)]
mod audio;
mod cache;
mod color;
mod decode;
mod engine;
mod ff;
mod filmstrip;
pub mod filmstrip_math;
pub(crate) mod fingerprint;
pub mod frame_math;
mod image_source;
mod media_kind;
mod probe;
mod trim;
pub mod waveform_math;
pub use color::{ColorInfo, ColorMatrix, ColorRange, ColorTransfer};
pub use engine::MediaEngine;
use ezdit_core::AssetId;
pub use ezdit_model::{AssetMetadata, MediaKind, Rotation};
use frame_math::{
    DEFAULT_FRAME_CACHE_BYTES, DEFAULT_FRAME_CACHE_ENTRIES, DEFAULT_LOOK_AHEAD_FRAMES,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use thiserror::Error;
pub(crate) use trim::trim_allocator;
pub use trim::tune_allocator;
#[cfg(feature = "demo")]
pub mod demo;
/// Errors the media engine can return.
#[derive(Debug, Error)]
pub enum MediaError {
    /// The file could not be opened.
    #[error("Could not open {path}: {message}")]
    Open {
        /// Path involved.
        path: String,
        /// Underlying reason.
        message: String,
    },
    /// The file uses a format this build cannot decode.
    #[error("{path} uses a format this build cannot decode.")]
    Unsupported {
        /// Path involved.
        path: String,
    },
    /// Decoding failed at a source time.
    #[error("Decoding stopped at {time:.2}s: {message}")]
    Decode {
        /// Source time where decoding failed.
        time: f64,
        /// Underlying reason.
        message: String,
    },
    /// The asset is no longer registered.
    #[error("That media asset is no longer in the project.")]
    NotFound,
    /// The asset has no video frames.
    #[error("\"{name}\" has no video frames.")]
    NoVideo {
        /// Asset display name.
        name: String,
    },
    /// The asset has no audio track.
    #[error("\"{name}\" has no audio track.")]
    NoAudio {
        /// Asset display name.
        name: String,
    },
    /// The media cache could not be written.
    #[error("Could not write the media cache in {path}: {message}")]
    Cache {
        /// Path involved.
        path: String,
        /// Underlying reason.
        message: String,
    },
    /// The operation was cancelled.
    #[error("The media operation was cancelled.")]
    Cancelled,
}
impl MediaError {
    pub(crate) fn open(path: &Path, error: impl std::fmt::Display) -> Self {
        Self::Open {
            path: path.display().to_string(),
            message: error.to_string(),
        }
    }
    pub(crate) fn decode(time: f64, error: impl std::fmt::Display) -> Self {
        Self::Decode {
            time,
            message: error.to_string(),
        }
    }
    pub(crate) fn unsupported(path: &Path) -> Self {
        Self::Unsupported {
            path: path.display().to_string(),
        }
    }
}
/// Decoded pixels handed to the renderer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FramePixels {
    /// Tightly packed RGBA8, `width * height * 4` bytes.
    Rgba8 {
        /// Width in pixels.
        width: u32,
        /// Height in pixels.
        height: u32,
        /// Pixel bytes.
        pixels: Vec<u8>,
    },
    /// NV12: full-size Y plane plus half-size interleaved UV plane.
    Nv12 {
        /// Width in pixels.
        width: u32,
        /// Height in pixels.
        height: u32,
        /// Luma plane.
        y: Vec<u8>,
        /// Interleaved chroma plane.
        uv: Vec<u8>,
    },
}
impl FramePixels {
    /// Returns the frame size as `(width, height)`.
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Rgba8 { width, height, .. } | Self::Nv12 { width, height, .. } => {
                (*width, *height)
            }
        }
    }
    /// Returns the total pixel byte length.
    pub fn byte_len(&self) -> usize {
        match self {
            Self::Rgba8 { pixels, .. } => pixels.len(),
            Self::Nv12 { y, uv, .. } => y.len() + uv.len(),
        }
    }
    /// Converts to tightly packed RGBA8 using the frame's signalled matrix/range
    pub fn to_rgba8(&self, color: &ColorInfo) -> Self {
        match self {
            Self::Rgba8 { .. } => self.clone(),
            Self::Nv12 {
                width,
                height,
                y,
                uv,
            } => {
                let pixels = color::nv12_to_rgba(*width, *height, y, uv, color)
                    .unwrap_or_else(|| vec![0; *width as usize * *height as usize * 4]);
                Self::Rgba8 {
                    width: *width,
                    height: *height,
                    pixels,
                }
            }
        }
    }
}
/// Borrowed handle to a decoded frame. The cache keeps its own reference, so the
#[derive(Clone, Debug)]
pub struct FrameLease {
    /// Asset this frame belongs to.
    pub asset_id: AssetId,
    /// Frame presentation timestamp in seconds.
    pub timestamp: f64,
    /// Frame duration in seconds.
    pub duration: f64,
    /// Whether the frame exactly covers the requested time.
    pub exact: bool,
    /// Decoded pixels.
    pub pixels: Arc<FramePixels>,
    /// Colour metadata for the frame.
    pub color: ColorInfo,
}
impl FrameLease {
    /// Releases this lease, dropping the handle.
    pub fn release(self) {
        drop(self);
    }
    /// Returns the frame size as `(width, height)`.
    pub fn size(&self) -> (u32, u32) {
        self.pixels.size()
    }
}
/// Options for the media engine's caches.
#[derive(Clone, Copy, Debug)]
pub struct MediaEngineOptions {
    /// Maximum total bytes held by the frame cache.
    pub max_frame_bytes: usize,
    /// Maximum number of frames held by the frame cache.
    pub max_frame_entries: usize,
    /// Frames decoded ahead of the playhead during preview.
    pub look_ahead_frames: usize,
}
impl Default for MediaEngineOptions {
    fn default() -> Self {
        Self {
            max_frame_bytes: DEFAULT_FRAME_CACHE_BYTES,
            max_frame_entries: DEFAULT_FRAME_CACHE_ENTRIES,
            look_ahead_frames: DEFAULT_LOOK_AHEAD_FRAMES,
        }
    }
}
/// Filmstrip options.
#[derive(Clone, Copy, Debug)]
pub struct FilmstripOptions {
    /// Thumbnail width in pixels.
    pub width: u32,
    /// Thumbnail height in pixels (`0` = keep aspect).
    pub height: u32,
    /// Seconds between thumbnails.
    pub interval: f64,
    /// PNG/JPEG quality in `0..1`.
    pub quality: f32,
}
impl Default for FilmstripOptions {
    fn default() -> Self {
        Self {
            width: 160,
            height: 0,
            interval: 1.0,
            quality: 0.72,
        }
    }
}
/// One filmstrip thumbnail.
#[derive(Clone, Debug, PartialEq)]
pub struct FilmstripFrame {
    /// Source time where decoding failed.
    pub time: f64,
    /// Encoded PNG bytes written to the bundle cache.
    pub png: Vec<u8>,
    /// Path involved.
    pub path: Option<PathBuf>,
}
/// A filmstrip for a clip's source.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filmstrip {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Thumbnails in time order.
    pub frames: Vec<FilmstripFrame>,
}
/// Waveform options.
#[derive(Clone, Copy, Debug)]
pub struct WaveformOptions {
    /// Bucket count, or `None` for the default per-second density.
    pub buckets: Option<usize>,
    /// Window start in seconds.
    pub start: f64,
    /// Window end in seconds.
    pub end: f64,
}
impl Default for WaveformOptions {
    fn default() -> Self {
        Self {
            buckets: None,
            start: 0.0,
            end: f64::INFINITY,
        }
    }
}
/// Interleaved min/max waveform peaks in `-1..1`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Waveform {
    /// Source sample rate.
    pub sample_rate: u32,
    /// Source channel count.
    pub channels: u16,
    /// Duration in seconds; `0` for stills.
    pub duration: f64,
    /// Range start in seconds.
    pub start: f64,
    /// Number of min/max pairs.
    pub buckets: usize,
    /// Interleaved min/max pairs.
    pub peaks: Vec<f32>,
}
/// Decoded PCM ready for the mixer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioBuffer {
    /// Audio sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count.
    pub channels: u16,
    /// Interleaved f32 samples.
    pub samples: Vec<f32>,
}
impl AudioBuffer {
    /// Returns the duration in seconds (`0` for empty/invalid buffers).
    pub fn duration(&self) -> f64 {
        if self.sample_rate == 0 || self.channels == 0 {
            0.0
        } else {
            self.samples.len() as f64 / (f64::from(self.sample_rate) * f64::from(self.channels))
        }
    }
}
/// Options for range audio decode.
#[derive(Clone, Copy, Debug, Default)]
pub struct AudioDecodeOptions {
    /// Range start in seconds, or `None` for the beginning.
    pub start: Option<f64>,
    /// Range end in seconds, or `None` for the end.
    pub end: Option<f64>,
}
/// The media-engine seam consumed by render, audio, export and the UI.
pub trait MediaProvider: Send + Sync {
    /// Probes a file for metadata.
    fn probe(&self, path: &Path) -> Result<AssetMetadata, MediaError>;
    /// Returns a decoded frame at a source time.
    fn frame_lease(&self, asset: &AssetId, source_time: f64) -> Result<FrameLease, MediaError>;
    /// Decodes ahead of the playhead.
    fn prefetch(&self, asset: &AssetId, from: f64, frames: usize) -> Result<(), MediaError>;
    /// Builds a filmstrip and writes the PNGs into the bundle cache.
    fn filmstrip(
        &self,
        asset: &AssetId,
        options: &FilmstripOptions,
    ) -> Result<Filmstrip, MediaError>;
    /// Computes waveform peaks for a time range.
    fn waveform(&self, asset: &AssetId, options: &WaveformOptions) -> Result<Waveform, MediaError>;
    /// Decodes a range to interleaved f32 PCM.
    fn decode_audio(
        &self,
        asset: &AssetId,
        options: &AudioDecodeOptions,
    ) -> Result<AudioBuffer, MediaError>;
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaFingerprint {
    pub name: String,
    pub size: u64,
    pub modified_ms: i64,
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_sizes_and_rgba_passthrough() {
        let o = MediaEngineOptions::default();
        assert_eq!(
            (o.max_frame_bytes, o.max_frame_entries, o.look_ahead_frames),
            (48 * 1024 * 1024, 96, 6)
        );
        assert_eq!(DEFAULT_FRAME_CACHE_BYTES, 48 * 1024 * 1024);
        assert_eq!(DEFAULT_LOOK_AHEAD_FRAMES, 6);
        let b = AudioBuffer {
            sample_rate: 48_000,
            channels: 2,
            samples: vec![0.0; 96_000],
        };
        assert!((b.duration() - 1.0).abs() < 1e-12);
        assert_eq!(AudioBuffer::default().duration(), 0.0);
        let rgba = FramePixels::Rgba8 {
            width: 4,
            height: 2,
            pixels: vec![0; 32],
        };
        assert_eq!((rgba.size(), rgba.byte_len()), ((4, 2), 32));
        assert_eq!(rgba.to_rgba8(&ColorInfo::default()), rgba);
        let nv12 = FramePixels::Nv12 {
            width: 4,
            height: 2,
            y: vec![0; 8],
            uv: vec![0; 4],
        };
        assert_eq!(nv12.byte_len(), 12);
    }
}
