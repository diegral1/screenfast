//! Screen, webcam, mic and system audio capture plus the recording session.
#![deny(unsafe_code)]
use ezdit_core::TelemetryTrack;
use serde::{Deserialize, Serialize};
use thiserror::Error;
mod devices;
mod errors;
pub mod phone_camera;
pub mod platform;
mod session;
mod state;
mod telemetry_recorder;
mod writer;
#[cfg(target_os = "linux")]
pub use platform::linux::{CursorMetadataMode, CursorSample, CursorTelemetry, LinuxCaptureBackend};
#[cfg(target_os = "macos")]
pub use platform::macos::{MacCaptureBackend, Permission};
#[cfg(target_os = "windows")]
#[path = "platform/windows/mod.rs"]
pub mod platform_windows;
#[cfg(not(target_os = "windows"))]
#[cfg_attr(not(test), allow(dead_code))]
#[path = "platform/windows/protocol.rs"]
mod windows_protocol;
pub use devices::{AudioCapture, CpalMicCapture, DeviceCatalog, DeviceOption, list_devices};
pub use phone_camera::{
    PHONE_CAMERA_DEVICE_ID, PHONE_CAMERA_LABEL, PHONE_MIC_DEVICE_ID, PHONE_MIC_LABEL,
    PhoneCameraServer, PhoneCameraStatus, PhoneSessionMode, is_phone_camera_id, is_phone_id,
    is_phone_mic_id,
};
#[cfg(target_os = "windows")]
pub use platform_windows::WindowsCaptureBackend;
pub use session::{EncoderFactory, RecordingSession, SessionConfig, VideoEncoder};
pub use state::{Clock, ManualClock, SystemClock, format_elapsed};
pub use telemetry_recorder::{
    HUD_COLLAPSED_HEIGHT, HUD_COLLAPSED_WIDTH, HUD_DOT_HEIGHT, HUD_DOT_WIDTH, HUD_HEIGHT,
    HUD_WIDTH, HudRect, HudRectMapping, HudRectSpace, InputTelemetryProvider, hud_position,
};
pub use writer::{
    EncodedSample, MIN_SAMPLE_DURATION_SECS, VideoSpec, WavAssetWriter, WrittenAsset,
    sample_duration_from_gap,
};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// What kind of surface the user picked.
pub enum CaptureSurface {
    /// A monitor.
    Monitor,
    /// A window.
    Window,
    /// A browser tab (unused natively, kept for telemetry compatibility).
    Browser,
    #[default]
    /// Unknown.
    Unknown,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Explicit recorder lifecycle.
pub enum RecorderPhase {
    #[default]
    /// Nothing is recording.
    Idle,
    /// Opening the OS screen-share picker and waiting for the capture stream.
    Preparing,
    /// Counting down.
    Countdown,
    /// Recording.
    Recording,
    /// Recording is paused.
    Paused,
    /// Flushing files.
    Stopping,
    /// Finished successfully.
    Stopped,
    /// Discarded.
    Cancelled,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Where the floating control HUD lives.
pub enum PanelMode {
    /// Native picture-in-picture window.
    Pip,
    /// In-app overlay.
    Overlay,
    #[default]
    /// Hidden.
    None,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// One independently editable recording source.
pub enum AssetKind {
    #[default]
    /// Screen recording.
    Screen,
    /// Webcam recording.
    Webcam,
    /// Microphone.
    Mic,
    /// System audio.
    SystemAudio,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A finished source file in the project bundle.
pub struct RecordedAsset {
    /// Stable asset id referenced by the project.
    pub id: String,
    /// Which recording source produced the frame.
    pub kind: AssetKind,
    /// MIME type of the written file.
    pub mime_type: String,
    /// File name inside the bundle's media directory.
    pub file_name: String,
    /// Size of the written file in bytes.
    pub bytes: u64,
    /// Asset duration in seconds.
    pub duration: f64,
    #[serde(default)]
    /// Seconds from the shared take start until this source delivered its first frame.
    pub start_offset: f64,
    /// Encoded width for video assets.
    pub width: Option<u32>,
    /// Encoded height for video assets.
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "is_false")]
    /// Whether the file itself carries an audio track. Audio sources always do; screen/webcam
    pub has_audio: bool,
}
fn is_false(value: &bool) -> bool {
    !*value
}
/// Raw HUD position over time, in physical screen pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipRectSample {
    /// The `t`.
    pub t: f64,
    /// The `screen_x`.
    pub screen_x: f64,
    /// The `screen_y`.
    pub screen_y: f64,
    /// The `width`.
    pub width: f64,
    /// The `height`.
    pub height: f64,
    /// The `collapsed`.
    pub collapsed: bool,
}
/// Context handed to an external telemetry provider when a take starts.
#[derive(Clone, Debug, PartialEq)]
pub struct TelemetryProviderContext {
    /// The `surface`.
    pub surface: CaptureSurface,
    /// The `started_at`.
    pub started_at: u64,
    /// Take start instant; the first pointer event defines t = 0.
    pub origin: std::time::Instant,
    /// The `width`.
    pub width: u32,
    /// The `height`.
    pub height: u32,
}
/// A source of global input telemetry.
pub trait TelemetryProvider: Send {
    /// Starts collecting; the provider's `t = 0` must be this moment.
    fn start(&mut self, context: &TelemetryProviderContext) -> Result<(), CaptureError>;
    /// Pauses or resumes collection; events during a pause are dropped.
    fn set_active(&mut self, _active: bool) {}
    /// Resize notification: providers that normalize coordinates should rescale what they collected so far.
    fn set_surface_size(&mut self, _width: u32, _height: u32) {}
    /// Stops collecting and returns the track, or `None` when nothing was captured.
    fn stop(&mut self) -> Result<Option<TelemetryTrack>, CaptureError>;
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Recording options chosen in the recorder UI.
pub struct RecordingOptions {
    /// Record the webcam.
    pub webcam: bool,
    /// Record the microphone.
    pub mic: bool,
    /// Record desktop audio.
    pub system_audio: bool,
    /// Collect pointer and keyboard telemetry.
    #[serde(default = "default_true")]
    pub telemetry: bool,
    /// Surface kind the recorder should pick by default.
    pub prefer_surface: Option<CaptureSurface>,
    /// Explicit surface id, bypassing the picker.
    pub surface_id: Option<String>,
    /// Preferred capture frame rate; the backend clamps it.
    pub frame_rate: Option<f64>,
    /// Countdown length before capture starts.
    pub countdown_seconds: Option<f64>,
    /// Webcam device id chosen in the picker.
    pub cam_device_id: Option<String>,
    /// Microphone device id chosen in the picker.
    pub mic_device_id: Option<String>,
    /// Loopback input the user explicitly picked, when the backend can honour it.
    pub system_audio_device_id: Option<String>,
    /// Whether to show the floating control HUD.
    pub floating_panel: Option<bool>,
    #[serde(default)]
    /// Whether the OS/compositor natively excludes the floating HUD from screen capture.
    pub hud_capture_excluded: Option<bool>,
    /// Enable global start/stop shortcuts.
    pub shortcuts: Option<bool>,
}
const fn default_true() -> bool {
    true
}
impl Default for RecordingOptions {
    fn default() -> Self {
        Self {
            webcam: false,
            mic: true,
            system_audio: true,
            telemetry: true,
            prefer_surface: None,
            surface_id: None,
            frame_rate: None,
            countdown_seconds: None,
            cam_device_id: None,
            mic_device_id: None,
            system_audio_device_id: None,
            floating_panel: None,
            hud_capture_excluded: None,
            shortcuts: None,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A snapshot for the HUD and the recorder UI.
pub struct RecordingSnapshot {
    /// Current lifecycle phase.
    pub phase: RecorderPhase,
    /// Recorded time in seconds, excluding pauses.
    pub elapsed: f64,
    /// Whole seconds left on the countdown.
    pub countdown: u32,
    /// Surface kind of the active take.
    pub surface: CaptureSurface,
    /// Where the floating HUD is shown.
    pub panel_mode: PanelMode,
    /// Microphone recording is on.
    pub mic_enabled: bool,
    /// Webcam recording is on.
    pub cam_enabled: bool,
    /// A microphone source is available.
    pub has_mic: bool,
    /// A webcam source is available.
    pub has_webcam: bool,
    /// Non-fatal problems surfaced in the UI.
    pub warnings: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Everything a finished take produces.
pub struct RecordingResult {
    /// Take id shared by every asset.
    pub id: String,
    /// Wall-clock start time in Unix milliseconds.
    pub started_at: u64,
    /// Take duration in seconds, excluding pauses.
    pub duration: f64,
    /// Surface kind that was recorded.
    pub surface: CaptureSurface,
    /// Where the floating HUD was shown.
    pub panel_mode: PanelMode,
    /// Screen recording asset.
    pub screen: RecordedAsset,
    /// Webcam asset, when enabled.
    pub webcam: Option<RecordedAsset>,
    /// Microphone asset, when enabled.
    pub mic: Option<RecordedAsset>,
    /// Desktop-audio asset, when enabled.
    pub system_audio: Option<RecordedAsset>,
    /// Captured input telemetry.
    pub telemetry: TelemetryTrack,
    /// Telemetry sidecar file name inside the bundle.
    pub telemetry_file: Option<String>,
    /// HUD position samples over the take.
    pub pip_rects: Vec<PipRectSample>,
    /// Non-fatal problems surfaced in the UI.
    pub warnings: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
/// A pickable surface.
pub struct CaptureSurfaceInfo {
    /// Platform surface id.
    pub id: String,
    /// Label shown in the picker.
    pub name: String,
    /// Surface kind.
    pub kind: CaptureSurface,
    /// Surface width in pixels.
    pub width: u32,
    /// Surface height in pixels.
    pub height: u32,
}
#[derive(Clone, Debug, PartialEq)]
/// A capture request handed to a platform backend.
pub struct CaptureRequest {
    /// Surface id picked earlier, when known.
    pub surface_id: Option<String>,
    /// Also capture the webcam.
    pub include_webcam: bool,
    /// Also capture desktop audio.
    pub include_system_audio: bool,
    /// Loopback input the user explicitly picked, when the backend can honour it.
    pub system_audio_device_id: Option<String>,
    /// Preferred capture frame rate.
    pub frame_rate: f64,
}
#[derive(Clone, Debug, Default, PartialEq)]
/// One captured video frame before encoding.
pub struct CapturedFrame {
    /// Monotonic capture timestamp.
    pub timestamp: f64,
    /// Which recording source produced the frame.
    pub kind: AssetKind,
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Packed RGBA8 pixels, top row first.
    pub rgba: Vec<u8>,
}
/// One block of captured audio before encoding, interleaved f32.
#[derive(Clone, Debug, PartialEq)]
pub struct CapturedAudio {
    /// Monotonic capture timestamp.
    pub timestamp: f64,
    /// The `sample_rate`.
    pub sample_rate: u32,
    /// The `channels`.
    pub channels: u16,
    /// The `samples`.
    pub samples: Vec<f32>,
}
/// Receives captured video frames on a worker thread.
pub type FrameSink = Box<dyn FnMut(CapturedFrame) + Send>;
/// Receives captured audio blocks on a worker thread.
pub type AudioSink = Box<dyn FnMut(CapturedAudio) + Send>;
/// The platform seam for screen / webcam / audio capture.
pub trait CaptureBackend: Send {
    /// Lists surfaces the user may pick.
    fn surfaces(&self) -> Result<Vec<CaptureSurfaceInfo>, CaptureError>;
    /// Opens whatever the platform needs before the countdown: the system screen-share picker
    fn prepare(&mut self, _request: &CaptureRequest) -> Result<(), CaptureError> {
        Ok(())
    }
    /// Starts capturing video into the sink.
    fn start(&mut self, request: &CaptureRequest, sink: FrameSink) -> Result<(), CaptureError>;
    /// Starts system audio into `sink` when the backend supports it.
    fn start_audio(&mut self, _sink: AudioSink) -> Result<(), CaptureError> {
        Err(CaptureError::start(
            "this capture backend cannot record system audio; pick a loopback input instead."
                .to_owned(),
        ))
    }
    /// Stops capture and flushes the current file.
    fn stop(&mut self) -> Result<(), CaptureError>;
}
#[derive(Debug, Error)]
/// Capture errors, each with a user-readable fix.
pub enum CaptureError {
    /// The user or OS denied a required permission.
    #[error("Permission needed: {message}")]
    Permission {
        /// The permission and the shortest path to grant it.
        message: String,
    },
    #[error("That screen or window is no longer available; pick another one.")]
    /// No surface matches the request.
    SurfaceGone,
    /// A capture source failed to start.
    #[error("Could not start recording: {message}")]
    Start {
        /// The permission and the shortest path to grant it.
        message: String,
    },
    /// A recording file could not be written.
    #[error("Could not write the recording: {message}")]
    Write {
        /// The permission and the shortest path to grant it.
        message: String,
    },
    #[error("Recording was cancelled.")]
    /// Discarded.
    Cancelled,
    /// The operation does not fit the current phase.
    #[error("Recording is in the wrong state: {message}")]
    State {
        /// The permission and the shortest path to grant it.
        message: String,
    },
}
impl CaptureError {
    /// Starts collecting; the provider's `t = 0` must be this moment.
    pub fn start(message: impl Into<String>) -> Self {
        Self::Start {
            message: message.into(),
        }
    }
    pub(crate) fn write(message: impl Into<String>) -> Self {
        Self::Write {
            message: message.into(),
        }
    }
    pub(crate) fn state(message: impl Into<String>) -> Self {
        Self::State {
            message: message.into(),
        }
    }
    pub(crate) fn permission(message: impl Into<String>) -> Self {
        Self::Permission {
            message: message.into(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_and_camel_case_serialisation() {
        let options = RecordingOptions::default();
        assert!(options.telemetry && options.mic && options.system_audio);
        assert!(!options.webcam);
        let json = serde_json::to_value(CaptureSurface::Monitor).expect("serialises");
        assert_eq!(json, serde_json::json!("monitor"));
        let asset: RecordedAsset = serde_json::from_value(serde_json::json!({"id": "take-screen", "kind": "screen", "mimeType": "video/mp4", "fileName": "take-screen.mp4", "bytes": 1024, "duration": 2.0, "startOffset": 0.0, "width": 1920, "height": 1080, "hasAudio": false})).expect("asset");
        let json = serde_json::to_value(&asset).expect("serialises");
        assert_eq!(json["fileName"], "take-screen.mp4");
        assert_eq!(json["mimeType"], "video/mp4");
        assert_eq!(json["kind"], "screen");
    }
}
