//! Offscreen render → NV12 → FFmpeg encoder → MP4/WebM mux.
#![forbid(unsafe_code)]
/// Generates a documented value struct: one `doc field: type;` line per field.
macro_rules! value_struct {
    ($name:ident; $sdoc:literal; default; $(#[$meta:meta])*; $( $(#[$fmeta:meta])* $doc:literal $field:ident: $ty:ty = $def:expr; )*) => {
        $(#[$meta])*
        #[doc = $sdoc]
        pub struct $name {
            $( #[doc = $doc] $(#[$fmeta])* pub $field: $ty ),*
        }
        impl Default for $name {
            fn default() -> Self {
                Self { $( $field: $def ),* }
            }
        }
    };
    ($name:ident; $sdoc:literal; $(#[$meta:meta])*; $( $(#[$fmeta:meta])* $doc:literal $field:ident: $ty:ty; )*) => {
        $(#[$meta])*
        #[doc = $sdoc]
        pub struct $name {
            $( #[doc = $doc] $(#[$fmeta])* pub $field: $ty ),*
        }
    };
}
/// Generates a documented unit-variant enum: one `doc Variant;` entry per variant.
macro_rules! unit_enum {
    ($name:ident; $sdoc:literal; $(#[$meta:meta])*; $( $(#[$vmeta:meta])* $doc:literal $variant:ident; )*) => {
        $(#[$meta])*
        #[doc = $sdoc]
        pub enum $name {
            $( #[doc = $doc] $(#[$vmeta])* $variant ),*
        }
    };
}
pub mod capabilities;
pub mod encoder;
pub mod frames;
pub mod gpu;
pub mod plan;
pub mod sink;
pub mod subtitles;
pub use capabilities::probe_capabilities;
use ezdit_audio::plan::{
    AudioRange, DecodedAudio, MixdownSettings, audio_frame_count, render_mixdown_chunks,
};
use ezdit_autoedit::ReframeKeyframe;
use ezdit_autoedit::types::{CameraState, CursorPath, ZoomPlan};
use ezdit_media::{AudioBuffer, AudioDecodeOptions, FrameLease};
use ezdit_render::{
    CaptionTheme, Compositor, GpuContext, OffscreenTarget, Overlays, RenderOptions,
};
use ezdit_scene::{BuildSceneOptions, Camera, RenderCursor, SceneBuilder};
use frames::{
    DecodeAheadWorker, ExportFrameSource, PrefetchScheduler, collect_scene_requests_into,
};
pub use frames::{FrameRequest, PrefetchJob};
use gpu::Nv12Pipeline;
pub use plan::{
    CropBox, ExportPlan, ExportRangePlan, ExportSize, ResolvedAudioSettings, export_filename,
    plan_export,
};
use plan::{
    apply_codec_selection, capability_options, create_crop_sampler_for_aspect,
    ensure_export_extension, resolve_audio_settings,
};
use serde::{Deserialize, Serialize};
pub use sink::OutputPlan;
use sink::resolve_output;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use thiserror::Error;
type Res<T> = Result<T, ExportError>;
pub use subtitles::{SubtitleCue, project_captions, to_srt, to_vtt};
unit_enum! {
    ExportFormat; "Container the shell asks for.";
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    #[default] "Prefer MP4, fall back to a container the platform supports." Auto;
    "MP4." Mp4; "WebM." Webm;
    "Animated GIF (palette-optimised, ≤15 fps, ≤720p long edge, no audio)." Gif;
}
unit_enum! {
    ExportContainer; "The container actually written.";
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "MP4." Mp4; "WebM." Webm; "Animated GIF." Gif;
}
unit_enum! {
    ExportAspect; "Output shape.";
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    #[default] "Keep the project canvas aspect." Source;
    #[serde(rename = "16:9")] "16:9." Wide;
    #[serde(rename = "9:16")] "9:16." Vertical;
    #[serde(rename = "1:1")] "1:1." Square;
}
unit_enum! {
    ExportResolution; "Named delivery resolution.";
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    #[serde(rename = "720p")] "1280×720." P720;
    #[serde(rename = "1080p")] "1920×1080." P1080;
    #[serde(rename = "4k")] "3840×2160." P4k;
}
impl ExportResolution {
    /// Returns the short side and long side in pixels.
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::P720 => (720, 1280),
            Self::P1080 => (1080, 1920),
            Self::P4k => (2160, 3840),
        }
    }
}
unit_enum! {
    ExportQuality; "Delivery quality preset.";
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Low bitrate." Low; "Medium bitrate." Medium; #[default] "High bitrate." High;
    #[serde(rename = "very-high")] "Very high bitrate." VeryHigh; "Draft alias." Draft;
    "Balanced alias." Balanced; "Best alias." Best;
}
unit_enum! {
    ExportHardwarePreference; "Hardware encoder preference.";
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    #[default] "Let the encoder choose." Auto;
    "Require hardware." PreferHardware; "Require software." PreferSoftware;
    "No preference." NoPreference;
}
value_struct! {
    ExportRange; "Time range on the project timeline in seconds.";
    #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Range start in seconds." start: Option<f64>; "Range end in seconds." end: Option<f64>;
}
value_struct! {
    ExportAudioSettings; "Audio encoder settings."; default;
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Audio bitrate in bits per second." bitrate: Option<u64> = Some(192_000);
    "Sample rate in Hz." sample_rate: Option<u32> = Some(48_000);
    "Channel count." channels: Option<u16> = Some(2);
    "Master volume gain." master_volume: Option<f64> = None;
    "Mixdown chunk length in seconds." chunk_seconds: Option<f64> = None;
    "Decode window length in seconds." decode_seconds: Option<f64> = None;
}
value_struct! {
    ExportSettings; "The shell's export settings.";
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Explicit output width in pixels." width: Option<u32>;
    "Explicit output height in pixels." height: Option<u32>;
    "Named delivery resolution." resolution: Option<ExportResolution>;
    "Output frame rate." fps: Option<f64>;
    "Video bitrate in bits per second." bitrate: Option<u64>;
    "Requested container." format: Option<ExportFormat>;
    "Output aspect shape." aspect: Option<ExportAspect>;
    "Export time range." range: Option<ExportRange>;
    "Whether to include audio." audio: Option<bool>;
    "Audio encoder settings." audio_settings: Option<ExportAudioSettings>;
    "Quality preset." quality: Option<ExportQuality>;
    "Keyframe interval in seconds." key_frame_interval: Option<f64>;
    "Frames decoded ahead of the encoder." prefetch_frames: Option<usize>;
    "Hardware encoder preference." hardware_acceleration: Option<ExportHardwarePreference>;
    "Reframe choice." reframe: Option<ReframeChoice>;
    "Where the encoded bytes go." target: Option<ExportTarget>;
    "Output file name." filename: Option<String>;
    "Legacy sidecar toggle, ignored: captions are burned into the frames." export_captions: Option<bool>;
}
/// Reframe choice: centre crop, auto zoom, or explicit keyframes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ReframeChoice {
    /// `center` or `auto`.
    Mode(String),
    /// Explicit keyframes.
    Keyframes(Vec<ReframeKeyframe>),
}
/// Where the encoded bytes go.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ExportTarget {
    /// Prefer the bundle scratch folder, fall back to the system temp directory.
    Auto,
    /// A scratch file in the system temp directory (native export always names a file).
    Memory,
    /// Bundle cache folder.
    Bundle {
        /// Optional file name.
        filename: Option<String>,
        /// Keep the scratch file after export.
        keep_file: bool,
    },
    /// A path chosen by the user.
    File {
        /// Destination path.
        path: PathBuf,
    },
}
/// The media-engine seam export needs.
pub trait ExportMedia: Send + Sync {
    /// Returns a decoded frame at a source time.
    fn frame_lease(
        &self,
        asset: &ezdit_core::AssetId,
        source_time: f64,
    ) -> Result<FrameLease, ezdit_media::MediaError>;
    /// Decodes an audio range.
    fn decode_audio(
        &self,
        asset: &ezdit_core::AssetId,
        options: &AudioDecodeOptions,
    ) -> Result<AudioBuffer, ezdit_media::MediaError>;
    /// Warms frames ahead of the encoder.
    fn prefetch(
        &self,
        asset: &ezdit_core::AssetId,
        from: f64,
        frames: usize,
    ) -> Result<(), ezdit_media::MediaError>;
}
/// A cooperative cancellation flag shared with the UI.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);
impl CancelToken {
    /// Creates an uncancelled token.
    pub fn new() -> Self {
        Self::default()
    }
    /// Requests cancellation.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    /// Returns true once cancellation was requested.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    /// Clears the flag so the token can be reused.
    pub fn reset(&self) {
        self.0.store(false, Ordering::SeqCst);
    }
}
/// Everything one export call needs.
pub struct ExportOptions<'a> {
    /// Settings from the dialog.
    pub settings: ExportSettings,
    /// Media provider.
    pub media: &'a dyn ExportMedia,
    /// Optional webcam alpha masks.
    pub matte_source: Option<&'a dyn ezdit_scene::MatteSource>,
    /// Optional synthetic cursor, either fixed or sampled per output frame.
    pub cursor: Option<CursorProvider<'a>>,
    /// Optional smoothed cursor path, already shifted onto the timeline, so export follows the
    /// same auto-focus camera as the live preview.
    pub cursor_path: Option<CursorPath>,
    /// Optional cancellation flag.
    pub cancel: Option<&'a CancelToken>,
    /// Directory for temporary files; defaults to the system temp directory.
    pub scratch_dir: Option<&'a Path>,
}
/// Cursor source for export.
pub enum CursorProvider<'a> {
    /// One prebuilt cursor reused for every frame.
    Fixed(&'a RenderCursor),
    /// Called once per timeline time.
    Sampled(&'a dyn Fn(f64) -> Option<RenderCursor>),
}
unit_enum! {
    ExportPhase; "Export phases reported to the UI.";
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Probing codecs and preparing the sink." Preparing; "Decoding and mixing audio." Audio;
    "Rendering and encoding video." Video; "Muxing and moving the file into place." Finalizing;
    "Finished." Done;
}
value_struct! {
    ExportProgress; "Progress for the export dialog; `percent` is the whole-export fraction.";
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Current export phase." phase: Option<ExportPhase>;
    "Video frames rendered so far." frame: u64; "Total video frames." frames: u64;
    "Whole-export completion fraction (0..1)." percent: f64;
    "Elapsed export time in milliseconds." elapsed_ms: u64;
    "Video-stage frames per second." fps: f64;
    "Estimated remaining video seconds." eta_seconds: Option<f64>;
    "Encoded bytes written so far." encoded_bytes: u64;
    "Audio frames mixed so far." audio_frames: u64; "Total audio frames." audio_total_frames: u64;
    "Output width in pixels." width: u32; "Output height in pixels." height: u32;
}
/// Callbacks the UI installs for an export.
#[derive(Default)]
pub struct ExportCallbacks<'a> {
    /// Progress updates.
    pub on_progress: Option<&'a dyn Fn(&ExportProgress)>,
    /// Phase changes.
    pub on_phase: Option<&'a dyn Fn(ExportPhase)>,
    /// Non-fatal warnings.
    pub on_warning: Option<&'a dyn Fn(&str)>,
}
value_struct! {
    ExportTimings; "Where time went during export.";
    #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Total export time in milliseconds." total_ms: u64;
    "Scene build plus GPU render time." render_ms: u64;
    "Time waiting on frame decodes." decode_wait_ms: u64;
    "Time waiting on the encoder." encode_wait_ms: u64; "Audio mixdown time." audio_ms: u64;
    "Finalize (rename) time." finalize_ms: u64;
    #[serde(default)] "Encoder probing time (near-zero on a cache hit)." probe_ms: u64;
    #[serde(default)] "GPU init time (near-zero when the cached context is reused)." gpu_init_ms: u64;
}
value_struct! {
    ExportResult; "The finished file.";
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Output file path." path: PathBuf; "Output file name." filename: String;
    "MIME type of the container." mime_type: String;
    "Container written." container: ExportContainer; "Video codec used." codec: String;
    "Audio codec used, if any." audio_codec: Option<String>; "Output width in pixels." width: u32;
    "Output height in pixels." height: u32; "Output frame rate." fps: f64;
    "Output frame count." frames: u64; "Output duration in seconds." duration_seconds: f64;
    "Output size in bytes." bytes: u64; "Wall time in milliseconds." milliseconds: u64;
    "Stage timings." timings: ExportTimings;
    "Non-fatal warnings emitted during export." warnings: Vec<String>;
    "True when the file is a scratch file deletable by [`Self::cleanup`]." temporary: bool;
    #[serde(default)] "Legacy `.srt` sidecar path; always `None` (captions are burned in)." subtitle_path: Option<PathBuf>;
}
impl ExportResult {
    /// Deletes the file when it is a scratch file. Safe to call more than once.
    pub fn cleanup(&self) -> Result<(), ExportError> {
        if self.temporary {
            sink::remove_quiet(&self.path);
        }
        Ok(())
    }
}
value_struct! {
    ProbedCodecPlan; "One encoder candidate the platform accepted.";
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Container the candidate encodes." container: ExportContainer;
    "Video codec name." video_codec: String;
    "FFmpeg encoder name that accepted the configuration." encoder: String;
    "Audio codec name, if any." audio_codec: Option<String>; "Dialog label." label: String;
    "Whether the video encoder accepted the configuration." video_supported: bool;
    "Whether the audio encoder accepted the configuration." audio_supported: bool;
    "Hardware preference that produced this candidate." hardware_acceleration: String;
}
value_struct! {
    ExportCapabilities; "Codec capabilities for the export dialog.";
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Whether any encoder accepted the configuration." available: bool;
    "First verified candidate, if any." chosen: Option<ProbedCodecPlan>;
    "Every probed candidate." candidates: Vec<ProbedCodecPlan>;
    "Human-readable probe notes." notes: Vec<String>;
    #[serde(default)] "Ordered fallbacks to retry with when the chosen encoder fails." fallbacks: Vec<ProbedCodecPlan>;
}
value_struct! {
    CapabilityOptions; "Options for capability probing.";
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Probe width in pixels." width: Option<u32>; "Probe height in pixels." height: Option<u32>;
    "Probe frame rate." fps: Option<f64>; "Probe video bitrate." bitrate: Option<u64>;
    "Requested container format." format: Option<ExportFormat>;
    "Quality preset." quality: Option<ExportQuality>;
    "Hardware encoder preference." hardware_acceleration: Option<ExportHardwarePreference>;
    "Whether audio is probed." audio: Option<bool>;
    "Audio bitrate to probe." audio_bitrate: Option<u64>;
    "Audio sample rate to probe." audio_sample_rate: Option<u32>;
    "Audio channel count to probe." audio_channels: Option<u16>;
    "Keyframe interval in seconds." key_frame_interval: Option<f64>;
    #[serde(default)] "Probe every candidate instead of stopping at the first verified one." full_probe: Option<bool>;
}
/// Export errors.
#[derive(Debug, Error)]
pub enum ExportError {
    #[error("No video encoder can produce this export; choose 1080p H.264 and try again.")]
    /// No encoder can satisfy the requested settings.
    NoEncoder,
    #[error("This export cannot be encoded: {message}")]
    /// The requested format is not supported by this build.
    Unsupported {
        /// Actionable reason.
        message: String,
    },
    #[error("The export range is empty.")]
    /// The export range is empty.
    InvalidRange,
    #[error("The export frame rate must be positive.")]
    /// The export frame rate is invalid.
    InvalidFps,
    #[error("The export renderer could not start: {message}")]
    /// The GPU pipeline could not be prepared.
    Setup {
        /// Underlying reason.
        message: String,
    },
    #[error(
        "Could not decode the first export frame. This build may not support the source video codec."
    )]
    /// A source frame could not be decoded.
    Decode,
    #[error("Encoding failed at frame {frame}: {message}")]
    /// Encoding failed.
    Encode {
        /// Output frame index.
        frame: u64,
        /// Underlying reason.
        message: String,
    },
    #[error("Could not write {path}: {message}")]
    /// The output file could not be written.
    Write {
        /// Destination path.
        path: String,
        /// Underlying reason.
        message: String,
    },
    #[error("Export cancelled.")]
    /// Cancelled by the user.
    Cancelled,
    #[error("The temporary export file {path} could not be removed.")]
    /// A scratch file could not be removed.
    Cleanup {
        /// Path involved.
        path: String,
    },
}
impl ExportError {
    fn render(error: ezdit_render::RenderError) -> Self {
        Self::Setup {
            message: error.to_string(),
        }
    }
    fn setup(message: impl Into<String>) -> Self {
        Self::Setup {
            message: message.into(),
        }
    }
}
fn check_cancel(options: &ExportOptions<'_>) -> Result<(), ExportError> {
    if options.cancel.is_some_and(CancelToken::is_cancelled) {
        Err(ExportError::Cancelled)
    } else {
        Ok(())
    }
}
fn retry_note(
    warn: &mut impl FnMut(&str),
    warnings: &mut Vec<String>,
    sel: &ProbedCodecPlan,
    detail: &str,
    next: &str,
) {
    note(
        warn,
        warnings,
        format!("Encoder {} failed ({detail}); trying {next}.", sel.encoder),
    );
}
fn unique_warnings<'a>(callbacks: &'a ExportCallbacks<'_>) -> impl FnMut(&str) + 'a {
    let mut seen = std::collections::HashSet::new();
    move |message: &str| {
        if seen.insert(message.to_owned()) {
            tracing::warn!(%message, "export warning");
            if let Some(on_warning) = callbacks.on_warning {
                on_warning(message);
            }
        }
    }
}
fn rm(path: &Option<PathBuf>) {
    if let Some(path) = path {
        sink::remove_quiet(path);
    }
}
fn note(warn: &mut impl FnMut(&str), warnings: &mut Vec<String>, message: String) {
    warn(&message);
    warnings.push(message);
}
fn millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}
fn mime_type(container: ExportContainer) -> &'static str {
    match container {
        ExportContainer::Mp4 => "video/mp4",
        ExportContainer::Webm => "video/webm",
        ExportContainer::Gif => "image/gif",
    }
}
pub(crate) fn overall_percent(ph: ExportPhase, f: u64, n: u64, af: u64, at: u64) -> f64 {
    let frac = |num: u64, den: u64| {
        if den > 0 {
            (num as f64 / den as f64).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    match ph {
        ExportPhase::Preparing => 0.0,
        ExportPhase::Audio => 0.02 + 0.03 * frac(af, at),
        ExportPhase::Video => 0.05 + 0.90 * frac(f, n),
        ExportPhase::Finalizing => 0.97,
        ExportPhase::Done => 1.0,
    }
}
pub(crate) fn progress_due(force: bool, since_last_ms: u64, previous: f64, now: f64) -> bool {
    force
        || (since_last_ms >= 50 && now > previous)
        || (since_last_ms >= 33 && now - previous >= 0.005)
}
struct Prog<'a> {
    frames: u64,
    width: u32,
    height: u32,
    cb: &'a ExportCallbacks<'a>,
    started: Instant,
}
impl<'a> Prog<'a> {
    fn new(plan: &ExportPlan, cb: &'a ExportCallbacks<'a>, started: Instant) -> Self {
        Self {
            frames: plan.frames,
            width: plan.width,
            height: plan.height,
            cb,
            started,
        }
    }
    fn phase(&self, phase: ExportPhase) {
        if let Some(on_phase) = self.cb.on_phase {
            on_phase(phase);
        }
    }
    fn emit(&self, ph: ExportPhase, f: u64, st: Instant, af: u64, at: u64, b: u64) {
        let Some(on_progress) = self.cb.on_progress else {
            return;
        };
        let phase_ms = millis(st);
        let rate = if ph == ExportPhase::Video && f > 0 && phase_ms >= 250 {
            f as f64 / (phase_ms as f64 / 1000.0)
        } else {
            0.0
        };
        on_progress(&ExportProgress {
            phase: Some(ph),
            frame: f,
            frames: self.frames,
            percent: overall_percent(ph, f, self.frames, af, at),
            elapsed_ms: millis(self.started),
            fps: rate,
            eta_seconds: (rate > 0.0)
                .then(|| (self.frames.saturating_sub(f) as f64 / rate).max(0.0)),
            encoded_bytes: b,
            audio_frames: af,
            audio_total_frames: at,
            width: self.width,
            height: self.height,
        });
    }
}
struct CachedExportGpu {
    context: GpuContext,
    compositor: Compositor,
    target: Option<OffscreenTarget>,
    pipeline: Option<Nv12Pipeline>,
}
fn export_gpu_cache() -> &'static std::sync::Mutex<Option<CachedExportGpu>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<CachedExportGpu>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(None))
}
/// Drops the cached offscreen GPU context. Tests call this between scenarios.
pub fn reset_export_gpu_cache() {
    if let Ok(mut slot) = export_gpu_cache().lock() {
        *slot = None;
    }
}
struct ExportGpuGuard {
    entry: Option<CachedExportGpu>,
    discard: bool,
}
impl ExportGpuGuard {
    fn acquire(width: u32, height: u32) -> Result<Self, ExportError> {
        let taken = export_gpu_cache()
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        let mut entry = match taken {
            Some(entry) => entry,
            None => {
                let context = GpuContext::new().map_err(ExportError::render)?;
                let (device, queue) = context.parts();
                CachedExportGpu {
                    context,
                    compositor: Compositor::new(device, queue),
                    target: None,
                    pipeline: None,
                }
            }
        };
        entry
            .compositor
            .resize(width, height)
            .map_err(ExportError::render)?;
        let sized = entry
            .target
            .as_ref()
            .is_some_and(|t| t.width == width && t.height == height)
            && entry
                .pipeline
                .as_ref()
                .is_some_and(|p| p.size() == (width, height));
        if !sized {
            entry.target = None;
            entry.pipeline = None;
            let (device, queue) = entry.context.parts();
            let target =
                OffscreenTarget::new(&device, width, height, wgpu::TextureFormat::Rgba8Unorm)
                    .map_err(ExportError::render)?;
            let pipeline = Nv12Pipeline::new(&device, &queue, &target.view, width, height)?;
            entry.pipeline = Some(pipeline);
            entry.target = Some(target);
        }
        Ok(Self {
            entry: Some(entry),
            discard: false,
        })
    }
}
impl Drop for ExportGpuGuard {
    fn drop(&mut self) {
        if self.discard {
            return;
        }
        let Some(mut entry) = self.entry.take() else {
            return;
        };
        if let Some(pipeline) = entry.pipeline.as_mut() {
            pipeline.reset();
        }
        if let Ok(mut slot) = export_gpu_cache().lock()
            && slot.is_none()
        {
            *slot = Some(entry);
        }
    }
}
/// Runs a complete export.
pub fn export_project(
    project: &ezdit_model::Project,
    options: &ExportOptions<'_>,
    callbacks: &ExportCallbacks<'_>,
) -> Result<ExportResult, ExportError> {
    let started = Instant::now();
    let mut warn = unique_warnings(callbacks);
    check_cancel(options)?;
    let base_plan = plan_export(project, &options.settings)?;
    let mut timings = ExportTimings::default();
    let mut warnings: Vec<String> = Vec::new();
    let probe_started = Instant::now();
    let capabilities = probe_capabilities(&capability_options(&base_plan, &options.settings));
    timings.probe_ms = millis(probe_started);
    tracing::info!(probe_ms = timings.probe_ms, "export encoder probe finished");
    check_cancel(options)?;
    let Some(selection) = capabilities.chosen.clone() else {
        return Err(capabilities::unsupported_error(&capabilities));
    };
    let mut plan = apply_codec_selection(&base_plan, &selection);
    if plan.video_codec.is_none() {
        return Err(ExportError::NoEncoder);
    }
    let chain: Vec<ProbedCodecPlan> = std::iter::once(selection)
        .chain(capabilities.fallbacks.iter().cloned())
        .collect();
    let filename = options.settings.filename.as_deref().map_or_else(
        || export_filename(&project.name, plan.container),
        |n| ensure_export_extension(n, plan.container),
    );
    let output = resolve_output(
        options.settings.target.as_ref(),
        &filename,
        options.scratch_dir,
    )?;
    let final_path = output.path.clone();
    let part = sink::part_path(&final_path);
    let prog = Prog::new(&plan, callbacks, started);
    prog.phase(ExportPhase::Preparing);
    prog.emit(ExportPhase::Preparing, 0, started, 0, 0, 0);
    let mut audio_frames = 0_u64;
    let audio_total = if plan.audio {
        audio_frame_count(plan.duration, f64::from(plan.audio_sample_rate))
    } else {
        0
    };
    let audio_path = if plan.audio {
        prog.phase(ExportPhase::Audio);
        let dir = final_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map_or_else(std::env::temp_dir, Path::to_path_buf);
        let path = sink::temporary_path(&dir, "ezdit-audio", "pcm");
        let audio_started = Instant::now();
        match render_audio_file(
            project, options, &plan, &path, &mut warn, callbacks, started,
        ) {
            Ok(frames) => {
                audio_frames = frames;
                timings.audio_ms = millis(audio_started);
                Some(path)
            }
            Err(error) => {
                sink::remove_quiet(&path);
                return Err(error);
            }
        }
    } else {
        None
    };
    if let Err(error) = check_cancel(options) {
        rm(&audio_path);
        return Err(error);
    }
    prog.phase(ExportPhase::Video);
    let gpu_started = Instant::now();
    let mut guard = match ExportGpuGuard::acquire(plan.width, plan.height) {
        Ok(guard) => guard,
        Err(error) => {
            rm(&audio_path);
            return Err(error);
        }
    };
    timings.gpu_init_ms = millis(gpu_started);
    tracing::info!(
        probe_ms = timings.probe_ms,
        gpu_init_ms = timings.gpu_init_ms,
        "export startup ready"
    );
    let mut builder = SceneBuilder::new(project.canvas.width.max(1), project.canvas.height.max(1));
    let mut source = ExportFrameSource::new(options.media);
    let Some(cached) = guard.entry.as_mut() else {
        rm(&audio_path);
        return Err(ExportError::setup("The export GPU cache was empty."));
    };
    let (Some(render_target), Some(pipeline)) = (cached.target.as_ref(), cached.pipeline.as_mut())
    else {
        rm(&audio_path);
        return Err(ExportError::setup(
            "The export GPU pipeline was not prepared.",
        ));
    };
    let mut last_error: Option<ExportError> = None;
    let mut discard_gpu = false;
    let mut succeeded = false;
    for (attempt, sel) in chain.iter().enumerate() {
        if let Err(error) = check_cancel(options) {
            last_error = Some(error);
            break;
        }
        let mut attempt_plan = apply_codec_selection(&base_plan, sel);
        attempt_plan.audio_sample_rate = plan.audio_sample_rate;
        let audio_track = audio_path.as_ref().map(|path| encoder::AudioTrack {
            path,
            sample_rate: attempt_plan.audio_sample_rate,
            channels: attempt_plan.audio_channels,
            bitrate: attempt_plan.audio_bitrate,
        });
        let encoder = match encoder::VideoEncoder::spawn(
            sel,
            &attempt_plan,
            audio_track.as_ref(),
            &part,
            plan::resolve_key_frame_interval(&options.settings, &attempt_plan),
        ) {
            Ok(encoder) => encoder,
            Err(error) => {
                let next = chain
                    .get(attempt + 1)
                    .map_or("none", |p| p.encoder.as_str());
                note(
                    &mut warn,
                    &mut warnings,
                    format!(
                        "Encoder {} could not start ({error}); trying {next}.",
                        sel.encoder
                    ),
                );
                last_error = Some(error);
                sink::remove_quiet(&part);
                continue;
            }
        };
        let render_result = render_video(RenderArgs {
            project,
            options,
            plan: &attempt_plan,
            compositor: &mut cached.compositor,
            builder: &mut builder,
            source: &mut source,
            pipeline: &mut *pipeline,
            target: render_target,
            encoder: &encoder,
            part_path: &part,
            started,
            warn: &mut warn,
            callbacks,
            timings: &mut timings,
            warnings: &mut warnings,
        });
        if let Err(error) = render_result {
            encoder.abort();
            source.clear();
            sink::remove_quiet(&part);
            discard_gpu |= matches!(error, ExportError::Setup { .. });
            let retryable = matches!(error, ExportError::Encode { .. });
            let detail = error.to_string();
            last_error = Some(error);
            if retryable && attempt + 1 < chain.len() {
                retry_note(
                    &mut warn,
                    &mut warnings,
                    sel,
                    &detail,
                    &chain[attempt + 1].encoder,
                );
                pipeline.reset();
                continue;
            }
            break;
        }
        if let Err(error) = check_cancel(options) {
            encoder.abort();
            sink::remove_quiet(&part);
            last_error = Some(error);
            break;
        }
        let finish_started = Instant::now();
        let finish_result = encoder.finish();
        timings.encode_wait_ms = timings
            .encode_wait_ms
            .saturating_add(millis(finish_started));
        match finish_result {
            Ok(()) => {
                plan = attempt_plan;
                succeeded = true;
                break;
            }
            Err(error) => {
                sink::remove_quiet(&part);
                let detail = error.to_string();
                last_error = Some(error);
                if attempt + 1 < chain.len() {
                    retry_note(
                        &mut warn,
                        &mut warnings,
                        sel,
                        &detail,
                        &chain[attempt + 1].encoder,
                    );
                    pipeline.reset();
                    continue;
                }
                break;
            }
        }
    }
    if !succeeded {
        if discard_gpu {
            guard.discard = true;
        }
        rm(&audio_path);
        return Err(last_error.unwrap_or(ExportError::NoEncoder));
    }
    prog.phase(ExportPhase::Finalizing);
    prog.emit(
        ExportPhase::Finalizing,
        plan.frames,
        started,
        audio_frames,
        audio_total,
        0,
    );
    let finalize_started = Instant::now();
    if let Err(error) = sink::atomic_replace(&part, &final_path) {
        sink::remove_quiet(&part);
        rm(&audio_path);
        return Err(error);
    }
    rm(&audio_path);
    timings.finalize_ms = millis(finalize_started);
    timings.total_ms = millis(started);
    let bytes = std::fs::metadata(&final_path).map_or(0, |m| m.len());
    let result = ExportResult {
        path: final_path.clone(),
        filename: final_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&filename)
            .to_owned(),
        mime_type: mime_type(plan.container).to_owned(),
        container: plan.container,
        codec: plan.video_codec.clone().unwrap_or_default(),
        audio_codec: plan.audio_codec.clone(),
        width: plan.width,
        height: plan.height,
        fps: plan.fps,
        frames: plan.frames,
        duration_seconds: plan.frames as f64 * plan.frame_duration,
        bytes,
        milliseconds: timings.total_ms,
        timings,
        warnings,
        temporary: output.temporary,
        subtitle_path: None,
    };
    prog.emit(
        ExportPhase::Done,
        plan.frames,
        started,
        audio_frames,
        audio_total,
        bytes,
    );
    prog.phase(ExportPhase::Done);
    Ok(result)
}
struct RenderArgs<'a, 'b, 'c> {
    project: &'a ezdit_model::Project,
    options: &'b ExportOptions<'b>,
    plan: &'a ExportPlan,
    compositor: &'a mut Compositor,
    builder: &'a mut SceneBuilder,
    source: &'a mut ExportFrameSource<'b>,
    pipeline: &'a mut Nv12Pipeline,
    target: &'a OffscreenTarget,
    encoder: &'a encoder::VideoEncoder,
    part_path: &'a Path,
    started: Instant,
    warn: &'c mut (dyn FnMut(&str) + 'c),
    callbacks: &'b ExportCallbacks<'b>,
    timings: &'a mut ExportTimings,
    warnings: &'a mut Vec<String>,
}
fn render_video(a: RenderArgs<'_, '_, '_>) -> Res<()> {
    std::thread::scope(|scope| {
        let (ahead, jobs) = DecodeAheadWorker::channel();
        let completed = ahead.completion_counter();
        let media: &dyn ExportMedia = a.options.media;
        scope.spawn(move || DecodeAheadWorker::run_worker(jobs, media, &completed));
        render_loop(a, &ahead)
    })
}
fn render_loop(a: RenderArgs<'_, '_, '_>, ahead: &DecodeAheadWorker) -> Res<()> {
    let RenderArgs {
        project,
        options,
        plan,
        compositor,
        builder,
        source,
        pipeline: pipe,
        target,
        encoder: enc,
        part_path,
        started,
        warn,
        callbacks,
        timings,
        warnings,
    } = a;
    let canvas_width = f64::from(project.canvas.width.max(1));
    let canvas_height = f64::from(project.canvas.height.max(1));
    let zoom_plan = ZoomPlan {
        default_effect: project.zoom_effect(),
        segments: project.zooms.clone().unwrap_or_default(),
        keyframes: Vec::new(),
        duration: project.duration(),
        cursor: options.cursor_path.clone().unwrap_or_default(),
    };
    let mut camera_state = CameraState::default();
    let mut crop = create_crop_sampler_for_aspect(project, plan.aspect, plan.reframe.as_deref());
    let fb = pipe.frame_bytes();
    let mut pool: Vec<Vec<u8>> = Vec::new();
    let mut pend: VecDeque<(usize, u64)> = VecDeque::new();
    let mut written = 0_u64;
    let mut last_progress = 0_u64;
    let mut last_percent = 0.0_f64;
    let video_started = Instant::now();
    let lookahead = options.settings.prefetch_frames.unwrap_or(4).clamp(1, 8);
    let mut scheduler = PrefetchScheduler::new(lookahead);
    let prog = Prog::new(plan, callbacks, started);
    let mut frame_requests: Vec<FrameRequest> = Vec::new();
    let mut seen_micros: Vec<i64> = Vec::new();
    for index in 0..plan.frames {
        check_cancel(options)?;
        let frame_time = plan.start + index as f64 * plan.frame_duration;
        let crop_box = crop.sample(frame_time);
        let scale = f64::from(plan.width) / crop_box.width.max(1.0);
        let viewport = ezdit_core::Viewport::new(-crop_box.x * scale, -crop_box.y * scale, scale);
        ezdit_autoedit::camera_at(&zoom_plan, frame_time, &mut camera_state);
        let zoomed = camera_state.scale > 1.0001;
        let camera = zoomed.then_some(Camera {
            scale: camera_state.scale,
            center_x: camera_state.cx * canvas_width,
            center_y: camera_state.cy * canvas_height,
            tilt_x: camera_state.tilt_x,
            tilt_y: camera_state.tilt_y,
            perspective: camera_state.perspective,
            tilt_z: camera_state.tilt_z,
            window_offset_x: camera_state.window_offset_x,
            window_offset_y: camera_state.window_offset_y,
            window_lift: camera_state.window_lift,
            shadow_offset_x: camera_state.shadow_offset_x,
            shadow_offset_y: camera_state.shadow_offset_y,
            shadow_lift: camera_state.shadow_lift,
            bg_offset_x: camera_state.bg_offset_x,
            bg_offset_y: camera_state.bg_offset_y,
            bg_scale: camera_state.bg_scale,
            bg_blur_boost: camera_state.bg_blur_boost,
            lens_distortion: camera_state.lens_distortion,
            lens_vignette: camera_state.lens_vignette,
            ..Camera::identity()
        });
        let spotlight =
            (camera_state.spotlight.intensity > 0.0).then_some(ezdit_scene::ZoomSpotlightSample {
                intensity: camera_state.spotlight.intensity,
                radius: camera_state.spotlight.radius,
                feather: camera_state.spotlight.feather,
            });
        let build_options = BuildSceneOptions {
            camera,
            use_keyframe_camera: !zoomed,
            spotlight,
        };
        let build_started = Instant::now();
        let scene = builder.build(project, frame_time, &build_options);
        timings.render_ms = timings.render_ms.saturating_add(millis(build_started));
        let decode_started = Instant::now();
        let prime = source.prime(scene);
        timings.decode_wait_ms = timings
            .decode_wait_ms
            .saturating_add(millis(decode_started));
        if index + 1 < plan.frames {
            let primed_miss = prime.slow_decodes > 0;
            if primed_miss {
                ahead.wait_idle();
            }
            collect_scene_requests_into(scene, &mut frame_requests, &mut seen_micros);
            for request in &frame_requests {
                let Some((lease_ts, lease_duration)) =
                    source.frame_span(&request.asset_id, request.source_time)
                else {
                    continue;
                };
                let args = (
                    &request.asset_id,
                    lease_ts,
                    lease_duration,
                    request.source_time,
                    plan.frame_duration,
                );
                if primed_miss {
                    scheduler.reset(args.0, args.1, args.2, args.3, args.4);
                }
                if let Some(job) = scheduler.observe(args.0, args.1, args.2, args.3, args.4)
                    && !ahead.submit(&job)
                {
                    scheduler.rewind(&job);
                }
            }
        }
        if index == 0 && prime.requests > 0 && prime.missing == prime.requests {
            return Err(ExportError::Decode);
        }
        for warning in source.warnings() {
            warn(warning);
            if !warnings.contains(warning) {
                warnings.push(warning.clone());
            }
        }
        let overlays = Overlays {
            captions: &project.captions,
            caption_theme: CaptionTheme::default(),
            keystrokes: project.keystrokes.as_deref().unwrap_or(&[]),
            keystroke_style: project.keystroke_style.as_ref(),
            blurs: project.blurs.as_deref().unwrap_or(&[]),
            canvas_width,
            canvas_height,
        };
        let cursor = match options.cursor.as_ref() {
            Some(CursorProvider::Fixed(c)) => Some((*c).clone()),
            Some(CursorProvider::Sampled(sample)) => sample(frame_time),
            None => None,
        };
        let render_options = RenderOptions {
            viewport: Some(viewport),
            cursor: cursor.as_ref(),
            captions: true,
            caption_scale: 1.0,
            keystrokes: true,
            keystroke_scale: 1.0,
            matte_source: options.matte_source,
            overlays: Some(&overlays),
            fps: plan.fps,
        };
        let render_started = Instant::now();
        compositor
            .render(scene, source, &render_options, &target.render_target())
            .map_err(ExportError::render)?;
        timings.render_ms = timings.render_ms.saturating_add(millis(render_started));
        if pipe.free_slot().is_none() {
            let encode_started = Instant::now();
            drain_pending(pipe, &mut pend, enc, &mut pool, &mut written, fb, true)?;
            timings.encode_wait_ms = timings
                .encode_wait_ms
                .saturating_add(millis(encode_started));
        }
        let Some(slot) = pipe.free_slot() else {
            return Err(ExportError::setup("The GPU readback pipe is full."));
        };
        pipe.submit(slot, &target.view)?;
        pend.push_back((slot, index));
        pipe.poll()?;
        let encode_started = Instant::now();
        drain_pending(pipe, &mut pend, enc, &mut pool, &mut written, fb, false)?;
        timings.encode_wait_ms = timings
            .encode_wait_ms
            .saturating_add(millis(encode_started));
        let elapsed = millis(started);
        let percent = overall_percent(ExportPhase::Video, index + 1, plan.frames, 0, 0);
        let force = index + 1 == plan.frames || index == 0;
        if progress_due(
            force,
            elapsed.saturating_sub(last_progress),
            last_percent,
            percent,
        ) {
            last_progress = elapsed;
            last_percent = percent;
            let bytes = std::fs::metadata(part_path).map_or(0, |m| m.len());
            prog.emit(ExportPhase::Video, index + 1, video_started, 0, 0, bytes);
        }
    }
    loop {
        pipe.wait_idle()?;
        if drain_pending(pipe, &mut pend, enc, &mut pool, &mut written, fb, true)? == 0
            && pend.is_empty()
        {
            break;
        }
    }
    if written != plan.frames {
        return Err(ExportError::Encode {
            frame: written,
            message: "The enc did not receive every frame.".to_owned(),
        });
    }
    Ok(())
}
fn drain_pending(
    pipe: &mut Nv12Pipeline,
    pend: &mut VecDeque<(usize, u64)>,
    enc: &encoder::VideoEncoder,
    pool: &mut Vec<Vec<u8>>,
    total: &mut u64,
    fb: usize,
    force: bool,
) -> Result<usize, ExportError> {
    let mut written = 0;
    while let Some(&(slot, frame_index)) = pend.front() {
        if !pipe.is_ready(slot) {
            if !force {
                break;
            }
            pipe.wait_slot(slot)?;
            pipe.poll()?;
            if !pipe.is_ready(slot) {
                return Err(ExportError::setup("The GPU frame never finished mapping."));
            }
        }
        if pipe.failed(slot) {
            return Err(ExportError::setup("The GPU frame mapping failed."));
        }
        let mut buffer = pool
            .pop()
            .or_else(|| enc.try_recv_recycle())
            .unwrap_or_else(|| vec![0_u8; fb]);
        pipe.write_frame(slot, &mut buffer)?;
        enc.send(buffer, frame_index)?;
        pend.pop_front();
        *total = total.saturating_add(1);
        written += 1;
    }
    Ok(written)
}
fn render_audio_file(
    project: &ezdit_model::Project,
    options: &ExportOptions<'_>,
    plan: &ExportPlan,
    path: &Path,
    warn: &mut impl FnMut(&str),
    callbacks: &ExportCallbacks<'_>,
    started: Instant,
) -> Result<u64, ExportError> {
    use std::io::Write;
    let settings = resolve_audio_settings(&options.settings);
    let file = std::fs::File::create(path).map_err(|e| ExportError::Write {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    let mut writer = std::io::BufWriter::with_capacity(1024 * 1024, file);
    let mut write_error: Option<String> = None;
    let mut frames_written = 0_u64;
    let audio_started = Instant::now();
    let mut last_progress_ms = 0_u64;
    let mut last_percent = 0.0_f64;
    let cancel = options.cancel.cloned();
    let channels = usize::from(plan.audio_channels.max(1));
    let prog = Prog::new(plan, callbacks, started);
    let mix_settings = MixdownSettings {
        range: Some(AudioRange {
            start: plan.start,
            end: plan.end,
        }),
        sample_rate: Some(f64::from(plan.audio_sample_rate)),
        channels: Some(u32::from(plan.audio_channels)),
        chunk_seconds: Some(settings.chunk_seconds),
        decode_seconds: Some(settings.decode_seconds),
        master_volume: Some(settings.master_volume),
        has_audio: None,
        cancelled: Some(Box::new(move || {
            cancel.as_ref().is_some_and(CancelToken::is_cancelled)
        })),
    };
    let mut load = |asset: &ezdit_core::AssetId, from: f64, to: f64| {
        let buffer = options
            .media
            .decode_audio(
                asset,
                &AudioDecodeOptions {
                    start: Some(from),
                    end: Some(to),
                },
            )
            .map_err(|e| e.to_string())?;
        Ok(Some(to_planar(buffer)))
    };
    let mut scratch: Vec<f32> = Vec::new();
    let channels_u = channels;
    let mut emit = |chunk: ezdit_audio::plan::AudioChunk| {
        if write_error.is_some() {
            return;
        }
        let frames_n = chunk.frames as usize;
        scratch.resize(frames_n * channels_u, 0.0);
        let rows = &chunk.channels;
        if channels_u == 2 && rows.len() >= 2 {
            for (pair, (l, r)) in scratch
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(rows[0].iter().zip(rows[1].iter()))
            {
                pair[0] = *l;
                pair[1] = *r;
            }
        } else {
            for f in 0..frames_n {
                for c in 0..channels_u {
                    scratch[f * channels_u + c] = rows
                        .get(c)
                        .and_then(|row| row.get(f))
                        .copied()
                        .unwrap_or(0.0);
                }
            }
        }
        if let Err(error) =
            writer.write_all(bytemuck::cast_slice(&scratch[..frames_n * channels_u]))
        {
            write_error = Some(error.to_string());
            return;
        }
        frames_written = frames_written.saturating_add(chunk.frames);
        let audio_total = audio_frame_count(plan.duration, f64::from(plan.audio_sample_rate));
        let percent = overall_percent(
            ExportPhase::Audio,
            0,
            plan.frames,
            frames_written,
            audio_total,
        );
        let elapsed = millis(started);
        if progress_due(
            false,
            elapsed.saturating_sub(last_progress_ms),
            last_percent,
            percent,
        ) {
            last_progress_ms = elapsed;
            last_percent = percent;
            prog.emit(
                ExportPhase::Audio,
                0,
                audio_started,
                frames_written,
                audio_total,
                0,
            );
        }
    };
    let result = render_mixdown_chunks(project, &mix_settings, &mut load, &mut emit);
    if let Some(error) = write_error.take() {
        return Err(ExportError::Write {
            path: path.display().to_string(),
            message: error,
        });
    }
    let report = match result {
        Ok(report) => report,
        Err(ezdit_audio::plan::MixdownError::Cancelled) => return Err(ExportError::Cancelled),
    };
    for warning in &report.warnings {
        warn(warning);
    }
    writer.flush().map_err(|e| ExportError::Write {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    Ok(frames_written)
}
fn to_planar(buffer: AudioBuffer) -> DecodedAudio {
    let channels = usize::from(buffer.channels.max(1));
    let frames = buffer.samples.len() / channels;
    let mut planar = vec![Vec::with_capacity(frames); channels];
    for (channel, row) in planar.iter_mut().enumerate() {
        row.extend(
            buffer
                .samples
                .iter()
                .skip(channel)
                .step_by(channels)
                .copied(),
        );
    }
    DecodedAudio {
        sample_rate: f64::from(buffer.sample_rate),
        channels: planar,
    }
}
#[cfg(test)]
mod tests;
