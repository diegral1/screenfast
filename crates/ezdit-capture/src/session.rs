//! The recording session state machine and its encoder/writer worker.
use crate::devices::AudioCapture;
use crate::errors::{
    device_error_message, missing_screen_error, storage_error_message, transition_error,
};
use crate::phone_camera::{
    PhoneCameraServer, PhoneSessionMode, is_phone_camera_id, is_phone_mic_id,
};
use crate::state::{Clock, RecorderClock, SystemClock, assert_transition, countdown_remaining};
use crate::telemetry_recorder::{
    HUD_HEIGHT, HUD_WIDTH, HudRect, HudRectMapping, HudRectSpace, TelemetryRecorder, hud_position,
    is_plausible_hud_rect,
};
use crate::writer::{EncodedSample, Mp4AssetWriter, VideoSpec, WavAssetWriter, WrittenAsset};
use crate::{
    AssetKind, AudioSink, CaptureBackend, CaptureError, CaptureRequest, CaptureSurface,
    CapturedAudio, CapturedFrame, FrameSink, PanelMode, RecordedAsset, RecorderPhase,
    RecordingOptions, RecordingResult, RecordingSnapshot, TelemetryProvider,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
/// Encodes RGBA frames for one source.
pub trait VideoEncoder: Send {
    /// The stream shape and `avcC` payload the writer needs for the initialisation segment.
    fn spec(&self) -> &VideoSpec;
    /// Encodes one frame at the active-timeline timestamp.
    fn encode(
        &mut self,
        frame: &CapturedFrame,
        pts: f64,
    ) -> Result<Vec<EncodedSample>, CaptureError>;
    /// Flushes buffered samples at the end of the take.
    fn flush(&mut self) -> Result<Vec<EncodedSample>, CaptureError> {
        Ok(Vec::new())
    }
}
/// Creates per-source encoders for a take.
pub trait EncoderFactory: Send + Sync {
    /// Warms any process-wide encoder state (codec probing, candidate
    fn prewarm(&self) {}
    /// Creates an encoder for one capture source.
    fn video(
        &self,
        kind: AssetKind,
        width: u32,
        height: u32,
        frame_rate: f64,
    ) -> Result<Box<dyn VideoEncoder>, CaptureError>;
}
/// Everything the session needs from the shell.
pub struct SessionConfig {
    /// Folder that receives finished assets (`<bundle>/media`).
    pub media_dir: PathBuf,
    /// Optional deterministic session id; generated when missing.
    pub session_id: Option<String>,
    /// Platform encoder factory.
    pub encoder: Option<Arc<dyn EncoderFactory>>,
    /// Microphone capture; `None` disables the mic even when options ask for it.
    pub mic: Option<Box<dyn AudioCapture>>,
    /// Global input telemetry provider.
    pub telemetry: Option<Box<dyn TelemetryProvider>>,
    /// Monotonic clock.
    pub clock: Arc<dyn Clock>,
    /// Phone-over-LAN webcam server; the webcam source when the user picked
    pub phone_camera: Option<Arc<PhoneCameraServer>>,
}
macro_rules! config_builder {
    ($( $(#[$doc:meta])* $name:ident, $field:ident, $ty:ty );* $(;)?) => {
        $(
            $(#[$doc])*
            /// Sets the builder field, returning `self`.
            pub fn $name(mut self, value: $ty) -> Self {
                self.$field = Some(value);
                self
            }
        )*
    };
}
impl SessionConfig {
    /// Creates a config that writes into `media_dir` on the system clock.
    pub fn new(media_dir: impl Into<PathBuf>) -> Self {
        Self {
            media_dir: media_dir.into(),
            session_id: None,
            encoder: None,
            mic: None,
            telemetry: None,
            clock: Arc::new(SystemClock::new()),
            phone_camera: None,
        }
    }
    config_builder! {
        with_phone_camera, phone_camera, Arc<PhoneCameraServer>;
        with_encoder, encoder, Arc<dyn EncoderFactory>;
        with_mic, mic, Box<dyn AudioCapture>;
        with_telemetry, telemetry, Box<dyn TelemetryProvider>
    }
    /// Overrides the clock (tests).
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }
}
const GATE_TIMEOUT_SECONDS: f64 = 3.0;
struct Timeline {
    clock: RecorderClock,
    system_clock: Arc<dyn Clock>,
    active: bool,
    gate_required: Vec<AssetKind>,
    gate_first: Vec<(AssetKind, f64)>,
    gate_opened_at: Option<f64>,
    armed_at: f64,
}
impl Timeline {
    fn new(start: f64, clock: Arc<dyn Clock>, gate_required: Vec<AssetKind>) -> Self {
        Self {
            clock: RecorderClock::begin(start),
            system_clock: clock,
            active: true,
            gate_required,
            gate_first: Vec::new(),
            gate_opened_at: None,
            armed_at: start,
        }
    }
    fn gate_observe(&mut self, kind: AssetKind, timestamp: f64) -> bool {
        if self.gate_opened_at.is_some() {
            return true;
        }
        if !self.gate_required.contains(&kind) {
            return false;
        }
        if !self.gate_first.iter().any(|(seen, _)| *seen == kind) {
            self.gate_first.push((kind, timestamp));
        }
        self.gate_try_open()
    }
    fn gate_try_open(&mut self) -> bool {
        if self.gate_opened_at.is_some() {
            return true;
        }
        let complete = self
            .gate_required
            .iter()
            .all(|r| self.gate_first.iter().any(|(s, _)| s == r));
        if !complete {
            return false;
        }
        let opened = self.gate_max(f64::NEG_INFINITY);
        self.open_gate(opened);
        true
    }
    fn gate_max(&self, seed: f64) -> f64 {
        self.gate_first
            .iter()
            .map(|(_, at)| *at)
            .fold(seed, f64::max)
    }
    fn open_gate(&mut self, opened_at: f64) {
        self.gate_opened_at = Some(opened_at);
        self.clock.started_at = Some(opened_at);
    }
    fn gate_disarm(&mut self, kind: AssetKind) {
        self.gate_required.retain(|required| *required != kind);
        let _ = self.gate_try_open();
    }
    fn gate_open_timeout(&mut self, now: f64) -> Option<f64> {
        if self.gate_opened_at.is_some() || now - self.armed_at <= GATE_TIMEOUT_SECONDS {
            return None;
        }
        let screen_at = self
            .gate_first
            .iter()
            .find(|(kind, _)| *kind == AssetKind::Screen)
            .map(|(_, at)| *at)?;
        let opened = self.gate_max(screen_at);
        self.open_gate(opened);
        Some(opened)
    }
    fn gate_opened_at(&self) -> Option<f64> {
        self.gate_opened_at
    }
    fn gate_missing(&self) -> Vec<AssetKind> {
        self.gate_required
            .iter()
            .copied()
            .filter(|required| !self.gate_first.iter().any(|(seen, _)| seen == required))
            .collect()
    }
    fn adjust(&self, timestamp: f64) -> f64 {
        self.clock.elapsed(timestamp)
    }
    fn pause(&mut self) {
        self.active = false;
        self.clock.pause(self.system_clock.now());
    }
    fn resume(&mut self) {
        self.clock.resume(self.system_clock.now());
        self.active = true;
    }
    fn deactivate(&mut self) {
        self.active = false;
    }
}
enum MediaMessage {
    Video(CapturedFrame),
    Audio {
        kind: AssetKind,
        chunk: CapturedAudio,
    },
    Finish(Sender<Result<Vec<ClosedAsset>, CaptureError>>),
    Abort(Sender<()>),
}
struct ClosedAsset {
    kind: AssetKind,
    asset: RecordedAsset,
}
struct VideoPipeline {
    encoder: Box<dyn VideoEncoder>,
    writer: Mp4AssetWriter,
}
struct WorkerHandle {
    tx: SyncSender<MediaMessage>,
    join: Option<std::thread::JoinHandle<()>>,
}
const MEDIA_CHANNEL_CAPACITY: usize = 32;
const VIDEO_BYTE_BUDGET: u64 = 64 * 1024 * 1024;
struct VideoBackpressure {
    inflight_bytes: AtomicU64,
    dropped_frames: AtomicU64,
    last_drop_warn: Mutex<std::time::Instant>,
}
impl VideoBackpressure {
    fn new() -> Self {
        Self {
            inflight_bytes: AtomicU64::new(0),
            dropped_frames: AtomicU64::new(0),
            last_drop_warn: Mutex::new(std::time::Instant::now() - DROP_WARN_INTERVAL),
        }
    }
    fn reserve(&self, bytes: u64) -> bool {
        self.inflight_bytes
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |c| {
                (c == 0 || c.saturating_add(bytes) <= VIDEO_BYTE_BUDGET)
                    .then_some(c.saturating_add(bytes))
            })
            .is_ok()
    }
    fn release(&self, bytes: u64) {
        self.inflight_bytes.fetch_sub(bytes, Ordering::Relaxed);
    }
    fn count_drop(&self) {
        let dropped = self.dropped_frames.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut last) = self.last_drop_warn.lock()
            && last.elapsed() >= DROP_WARN_INTERVAL
        {
            *last = std::time::Instant::now();
            tracing::warn!(
                dropped_frames = dropped,
                "capture encoder is lagging; dropping video frames to bound memory"
            );
        }
    }
}
struct InflightGuard(Arc<VideoBackpressure>, u64);
impl Drop for InflightGuard {
    fn drop(&mut self) {
        self.0.release(self.1);
    }
}
const DROP_WARN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);
fn try_send_video_frame(
    tx: &SyncSender<MediaMessage>,
    frame: CapturedFrame,
    backpressure: &VideoBackpressure,
) -> bool {
    let bytes = frame.rgba.len() as u64;
    if !backpressure.reserve(bytes) {
        backpressure.count_drop();
        return false;
    }
    match tx.try_send(MediaMessage::Video(frame)) {
        Ok(()) => true,
        Err(TrySendError::Full(_)) => {
            backpressure.release(bytes);
            backpressure.count_drop();
            false
        }
        Err(TrySendError::Disconnected(_)) => {
            backpressure.release(bytes);
            false
        }
    }
}
/// One recording session.
pub struct RecordingSession {
    backend: Box<dyn CaptureBackend>,
    config: SessionConfig,
    options: RecordingOptions,
    phase: RecorderPhase,
    clock: RecorderClock,
    countdown_started_at: f64,
    started_at_epoch: u64,
    session_id: String,
    surface: CaptureSurface,
    panel_mode: PanelMode,
    warnings: Arc<Mutex<Vec<String>>>,
    timeline: Option<Arc<Mutex<Timeline>>>,
    worker: Option<WorkerHandle>,
    telemetry: Option<TelemetryRecorder>,
    mic: Option<Box<dyn AudioCapture>>,
    mic_started: bool,
    gate_synced: bool,
    telemetry_started: bool,
    screen_size: Arc<Mutex<Option<(u32, u32)>>>,
    hud_mask_rect: Arc<Mutex<Option<HudRect>>>,
    snapshot: RecordingSnapshot,
    listeners: Vec<SnapshotListener>,
}
type SnapshotListener = Box<dyn FnMut(&RecordingSnapshot) + Send>;
fn canonical_telemetry_path(media_dir: &std::path::Path, screen_asset_id: &str) -> Option<PathBuf> {
    if media_dir.file_name()?.to_str()? != "media" {
        return None;
    }
    Some(
        media_dir
            .parent()?
            .join("telemetry")
            .join(format!("{screen_asset_id}.json")),
    )
}
impl RecordingSession {
    /// Creates an idle session around a platform backend.
    pub fn new(backend: Box<dyn CaptureBackend>, config: SessionConfig) -> Self {
        let session_id = config
            .session_id
            .clone()
            .unwrap_or_else(|| make_session_id("rec"));
        Self {
            backend,
            config,
            options: RecordingOptions::default(),
            phase: RecorderPhase::Idle,
            clock: RecorderClock::idle(),
            countdown_started_at: 0.0,
            started_at_epoch: 0,
            session_id,
            surface: CaptureSurface::Unknown,
            panel_mode: PanelMode::None,
            warnings: Arc::new(Mutex::new(Vec::new())),
            timeline: None,
            worker: None,
            telemetry: None,
            mic: None,
            mic_started: false,
            gate_synced: false,
            telemetry_started: false,
            screen_size: Arc::new(Mutex::new(None)),
            hud_mask_rect: Arc::new(Mutex::new(None)),
            snapshot: RecordingSnapshot::default(),
            listeners: Vec::new(),
        }
    }
    /// Returns the latest captured screen frame dimensions, if any frame has arrived.
    pub fn screen_size(&self) -> Option<(u32, u32)> {
        self.screen_size.lock().ok().and_then(|size| *size)
    }
    /// Registers a snapshot listener (the HUD and the recorder window).
    pub fn subscribe(&mut self, listener: impl FnMut(&RecordingSnapshot) + Send + 'static) {
        self.listeners.push(Box::new(listener));
    }
    /// Opens the capture source, then arms the session and runs the countdown.
    pub fn start(&mut self, options: &RecordingOptions) -> Result<(), CaptureError> {
        if self.phase != RecorderPhase::Idle {
            return Err(CaptureError::state(
                "a take is already in progress.".to_owned(),
            ));
        }
        if self.config.encoder.is_none() {
            return Err(CaptureError::start("video encoding is unavailable. Install the platform capture backend and try again.".to_owned()));
        }
        if is_phone_camera_id(options.cam_device_id.as_deref())
            && self.config.phone_camera.is_none()
        {
            return Err(CaptureError::start("the phone camera server is not running. Pick \"Phone (Wi-Fi / QR)\" again and scan the QR code before recording.".to_owned()));
        }
        if options.mic
            && is_phone_mic_id(options.mic_device_id.as_deref())
            && self.config.phone_camera.is_none()
        {
            return Err(CaptureError::start("the phone microphone server is not running. Pick \"Phone microphone (Wi-Fi / QR)\" again and scan the QR code before recording.".to_owned()));
        }
        self.options = options.clone();
        self.surface = options.prefer_surface.unwrap_or(CaptureSurface::Unknown);
        self.panel_mode = if options.floating_panel.unwrap_or(true) {
            PanelMode::Pip
        } else {
            PanelMode::None
        };
        self.clock = RecorderClock::idle();
        self.countdown_started_at = 0.0;
        self.started_at_epoch = 0;
        self.mic_started = false;
        self.hud_mask_rect
            .lock()
            .map(|mut rect| *rect = None)
            .unwrap_or(());
        self.warnings
            .lock()
            .map(|mut warnings| warnings.clear())
            .unwrap_or(());
        self.transition(RecorderPhase::Preparing)?;
        self.emit();
        if let Err(error) = self.backend.prepare(&self.capture_request()) {
            self.phase = if matches!(error, CaptureError::Cancelled) {
                RecorderPhase::Idle
            } else {
                RecorderPhase::Cancelled
            };
            let _ = self.backend.stop();
            self.emit();
            return Err(error);
        }
        self.countdown_started_at = self.config.clock.now();
        self.transition(RecorderPhase::Countdown)?;
        self.emit();
        if self.countdown_seconds() <= 0.0 {
            self.begin()?;
        }
        Ok(())
    }
    fn capture_request(&self) -> CaptureRequest {
        CaptureRequest {
            surface_id: self.options.surface_id.clone(),
            include_webcam: self.options.webcam
                && !is_phone_camera_id(self.options.cam_device_id.as_deref()),
            include_system_audio: self.options.system_audio,
            system_audio_device_id: self.options.system_audio_device_id.clone(),
            frame_rate: self.frame_rate(),
        }
    }
    /// Advances countdowns and refreshes the elapsed clock.
    pub fn tick(&mut self) -> Result<(), CaptureError> {
        if self.phase == RecorderPhase::Countdown && self.countdown_remaining() == 0 {
            self.begin()?;
        }
        self.sync_gate_bookkeeping();
        if matches!(
            self.phase,
            RecorderPhase::Recording | RecorderPhase::Paused | RecorderPhase::Stopping
        ) && let Some((width, height)) = self.screen_size()
            && let Some(telemetry) = self.telemetry.as_mut()
        {
            telemetry.set_surface_size(width, height);
        }
        self.emit();
        Ok(())
    }
    /// Pauses active recording, freezing the elapsed clock.
    pub fn pause(&mut self) {
        self.set_paused(true);
    }
    /// Resumes a paused recording.
    pub fn resume(&mut self) {
        self.set_paused(false);
    }
    fn set_paused(&mut self, paused: bool) {
        let (from, to) = if paused {
            (RecorderPhase::Recording, RecorderPhase::Paused)
        } else {
            (RecorderPhase::Paused, RecorderPhase::Recording)
        };
        if self.phase != from {
            return;
        }
        if let Err(error) = self.transition(to) {
            tracing::warn!(%error, "recorder {} was rejected", if paused { "pause" } else { "resume" });
            return;
        }
        if paused {
            self.clock.pause(self.config.clock.now());
        } else {
            self.clock.resume(self.config.clock.now());
        }
        self.set_timeline_paused(paused);
        if let Some(telemetry) = self.telemetry.as_mut() {
            telemetry.set_phase(self.phase);
        }
        self.emit();
    }
    /// Toggles pause and returns the new paused state.
    pub fn toggle_pause(&mut self) -> bool {
        if self.phase == RecorderPhase::Paused {
            self.resume();
            return false;
        }
        if self.phase == RecorderPhase::Recording {
            self.pause();
            return true;
        }
        false
    }
    pub(crate) fn sample_hud(&mut self, mut rect: HudRect) {
        if rect.t <= 0.0 {
            rect.t = self.clock.elapsed(self.config.clock.now());
        }
        if rect.space == HudRectSpace::Screen
            && let Ok(mut mask) = self.hud_mask_rect.lock()
        {
            *mask = Some(rect);
        }
        if let Some(telemetry) = self.telemetry.as_mut() {
            telemetry.sample_hud(rect);
        }
    }
    /// Records the floating HUD's screen-space rectangle during a take.
    pub fn record_hud_rect(&mut self, rect: HudRect) {
        self.sample_hud(rect);
    }
    /// Finalises files and returns the take.
    pub fn stop(&mut self) -> Result<Option<RecordingResult>, CaptureError> {
        match self.phase {
            RecorderPhase::Idle | RecorderPhase::Preparing | RecorderPhase::Countdown => {
                self.cancel()?;
                return Ok(None);
            }
            RecorderPhase::Stopping | RecorderPhase::Stopped | RecorderPhase::Cancelled => {
                return Ok(None);
            }
            RecorderPhase::Recording | RecorderPhase::Paused => {}
        }
        self.transition(RecorderPhase::Stopping)?;
        self.sync_gate_bookkeeping();
        self.shutdown_sources();
        let (frozen, duration) = self.clock.freeze(self.config.clock.now());
        self.clock = frozen;
        if let Err(error) = self.backend.stop() {
            self.warn(format!(
                "The capture source could not be shut down cleanly: {error}"
            ));
        }
        let closed = match self.finish_worker() {
            Ok(closed) => closed,
            Err(error) => {
                self.phase = RecorderPhase::Cancelled;
                self.emit();
                return Err(error);
            }
        };
        let screen = closed
            .iter()
            .find(|entry| entry.kind == AssetKind::Screen)
            .map(|entry| entry.asset.clone())
            .filter(|asset| asset.bytes > 0);
        let Some(screen) = screen else {
            self.phase = RecorderPhase::Cancelled;
            self.emit();
            return Err(missing_screen_error());
        };
        if self.panel_mode == PanelMode::Pip
            && self.options.hud_capture_excluded == Some(false)
            && self.surface != CaptureSurface::Window
            && let Some(rect) = self.hud_mask_rect.lock().ok().and_then(|rect| *rect)
            && let Some(telemetry) = self.telemetry.as_mut()
            && telemetry.pip_rects().is_empty()
        {
            telemetry.sample_hud(rect);
        }
        let pip_rects = if self.panel_mode == PanelMode::Pip {
            self.telemetry
                .as_ref()
                .map(TelemetryRecorder::pip_rects)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let telemetry = self.finish_telemetry();
        let telemetry_file = self.write_telemetry(&telemetry, &screen.id);
        let mut result = RecordingResult {
            id: self.session_id.clone(),
            started_at: self.started_at_epoch,
            duration,
            surface: self.surface,
            panel_mode: self.panel_mode,
            screen,
            webcam: None,
            mic: None,
            system_audio: None,
            telemetry,
            telemetry_file,
            pip_rects,
            warnings: self.take_warnings(),
        };
        for entry in closed {
            match entry.kind {
                AssetKind::Webcam => result.webcam = Some(entry.asset),
                AssetKind::Mic => result.mic = Some(entry.asset),
                AssetKind::SystemAudio => result.system_audio = Some(entry.asset),
                AssetKind::Screen => {}
            }
        }
        self.phase = RecorderPhase::Stopped;
        self.emit();
        Ok(Some(result))
    }
    /// Discards files and returns to idle.
    pub fn cancel(&mut self) -> Result<(), CaptureError> {
        if matches!(
            self.phase,
            RecorderPhase::Stopped | RecorderPhase::Cancelled
        ) {
            return Ok(());
        }
        self.phase = RecorderPhase::Cancelled;
        self.clock = RecorderClock::idle();
        self.shutdown_sources();
        let backend_error = self.backend.stop().err();
        self.abort_worker();
        if let Some(telemetry) = self.telemetry.take() {
            let _ = telemetry.finish();
        }
        self.emit();
        backend_error.map_or(Ok(()), Err)
    }
    /// Returns the current snapshot.
    pub fn snapshot(&self) -> &RecordingSnapshot {
        &self.snapshot
    }
    fn begin(&mut self) -> Result<(), CaptureError> {
        if self.phase != RecorderPhase::Countdown {
            return Ok(());
        }
        self.transition(RecorderPhase::Recording)?;
        let Some(encoder) = self.config.encoder.clone() else {
            self.phase = RecorderPhase::Cancelled;
            self.emit();
            return Err(CaptureError::start("video encoding is unavailable. Install the platform capture backend and try again.".to_owned()));
        };
        encoder.prewarm();
        let now = self.config.clock.now();
        self.clock = RecorderClock::begin(now);
        self.started_at_epoch = epoch_millis();
        self.gate_synced = false;
        self.telemetry_started = false;
        let flags = [
            (self.options.webcam, AssetKind::Webcam),
            (self.options.system_audio, AssetKind::SystemAudio),
            (
                self.options.mic && (self.config.mic.is_some() || self.phone_mic_selected()),
                AssetKind::Mic,
            ),
        ];
        let mut gate_required = vec![AssetKind::Screen];
        gate_required.extend(flags.into_iter().filter_map(|(on, k)| on.then_some(k)));
        let clock = Arc::clone(&self.config.clock);
        self.timeline = Some(Arc::new(Mutex::new(Timeline::new(
            now,
            clock,
            gate_required,
        ))));
        let media_dir = self.config.media_dir.clone();
        let session_id = self.session_id.clone();
        let warnings = Arc::clone(&self.warnings);
        let screen_size = Arc::clone(&self.screen_size);
        let hud_mask_rect = Arc::clone(&self.hud_mask_rect);
        let mask_hud = self.panel_mode == PanelMode::Pip
            && self.options.hud_capture_excluded == Some(false)
            && self.surface != CaptureSurface::Window;
        let frame_rate = self.frame_rate();
        let (tx, rx) = sync_channel::<MediaMessage>(MEDIA_CHANNEL_CAPACITY);
        let backpressure = Arc::new(VideoBackpressure::new());
        let worker_backpressure = Arc::clone(&backpressure);
        let join = std::thread::Builder::new()
            .name("ezdit-capture-writer".to_owned())
            .spawn(move || {
                worker_loop(
                    rx,
                    encoder,
                    media_dir,
                    session_id,
                    frame_rate,
                    warnings,
                    screen_size,
                    mask_hud,
                    hud_mask_rect,
                    worker_backpressure,
                );
            })
            .map_err(|error| {
                CaptureError::start(format!("the recording worker could not start: {error}"))
            })?;
        self.worker = Some(WorkerHandle {
            tx: tx.clone(),
            join: Some(join),
        });
        let (tw, th) = self
            .screen_size
            .lock()
            .ok()
            .and_then(|s| *s)
            .unwrap_or((1920, 1080));
        let telemetry = TelemetryRecorder::new(
            self.config.telemetry.take(),
            self.surface,
            tw,
            th,
            screen_mapping(1920, 1080),
        );
        self.telemetry = Some(telemetry);
        let timeline = self.timeline.clone();
        let sink_backpressure = Arc::clone(&backpressure);
        let sink: FrameSink = Box::new(move |frame| {
            let Some(timeline) = timeline.as_ref() else {
                return;
            };
            let Ok(mut timeline) = timeline.lock() else {
                return;
            };
            if !timeline.active || !timeline.gate_observe(frame.kind, frame.timestamp) {
                return;
            }
            let mut frame = frame;
            frame.timestamp = timeline.adjust(frame.timestamp);
            try_send_video_frame(&tx, frame, &sink_backpressure);
        });
        let shared_sink = crate::platform::common::shared_sink(sink);
        let backend_sink = crate::platform::common::forwarding_sink(&shared_sink);
        let request = self.capture_request();
        if let Err(error) = self.backend.start(&request, backend_sink) {
            self.warn(format!("Screen capture could not start: {error}"));
            self.fail_start();
            return Err(error);
        }
        if self.phone_mode()
            && let Some(server) = self.config.phone_camera.clone()
        {
            let mode = self.phone_session_mode();
            let frame_sink = mode
                .cam
                .then(|| crate::platform::common::forwarding_sink(&shared_sink));
            let mic_sink = if mode.mic {
                Some(self.audio_sink(AssetKind::Mic))
            } else {
                None
            };
            server.attach_session(frame_sink, mic_sink, mode, Arc::clone(&self.config.clock));
            let status = server.status();
            if mode.cam && !status.connected {
                self.warn(
                    "The phone camera is not connected yet; connect the phone before the countdown ends or the take records the screen only.",
                );
            }
            if mode.mic {
                self.mic_started = true;
                if !status.mic_connected && !status.connected {
                    self.warn(
                        "The phone microphone is not connected yet; connect the phone before the countdown ends or the take records the screen only.",
                    );
                }
            }
        }
        if self.options.system_audio {
            let audio_sink = self.audio_sink(AssetKind::SystemAudio);
            if let Err(error) = self.backend.start_audio(audio_sink) {
                self.warn(format!(
                    "System audio could not be recorded: {error}. The video keeps recording without it."
                ));
                self.disarm_gate(AssetKind::SystemAudio);
            }
        }
        if self.options.mic && self.phone_mic_selected() {
            // The phone microphone was attached above through the shared phone relay;
            // never open the local microphone for the same take.
            self.config.mic.take();
        } else if self.options.mic {
            if let Some(mut mic) = self.config.mic.take() {
                let sink = self.audio_sink(AssetKind::Mic);
                match mic.start(sink) {
                    Ok(()) => {
                        self.mic = Some(mic);
                        self.mic_started = true;
                    }
                    Err(error) => {
                        self.warn(device_error_message("microphone", &error.to_string()));
                        self.disarm_gate(AssetKind::Mic);
                    }
                }
            } else {
                self.warn("Microphone capture is unavailable. The take records the screen only.");
            }
        }
        self.sync_gate_bookkeeping();
        self.emit();
        Ok(())
    }
    fn phone_mode(&self) -> bool {
        self.phone_session_mode().any()
    }
    fn phone_mic_selected(&self) -> bool {
        self.options.mic && is_phone_mic_id(self.options.mic_device_id.as_deref())
    }
    fn phone_session_mode(&self) -> PhoneSessionMode {
        PhoneSessionMode {
            cam: self.options.webcam && is_phone_camera_id(self.options.cam_device_id.as_deref()),
            mic: self.phone_mic_selected(),
        }
    }
    fn detach_phone_camera(&self) {
        if let Some(server) = &self.config.phone_camera {
            server.detach();
        }
    }
    fn audio_sink(&self, kind: AssetKind) -> AudioSink {
        let Some(worker) = self.worker.as_ref() else {
            return Box::new(|_| {});
        };
        let tx = worker.tx.clone();
        let timeline = self.timeline.clone();
        let clock = Arc::clone(&self.config.clock);
        Box::new(move |mut chunk| {
            let Some(timeline) = timeline.as_ref() else {
                return;
            };
            let adjusted = {
                let Ok(mut timeline) = timeline.lock() else {
                    return;
                };
                if !timeline.active {
                    return;
                }
                let source = resolve_audio_source_timestamp(&chunk, clock.now());
                if !timeline.gate_observe(kind, source) {
                    return;
                }
                timeline.adjust(source)
            };
            chunk.timestamp = adjusted;
            let _ = tx.send(MediaMessage::Audio { kind, chunk });
        })
    }
    fn finish_worker(&mut self) -> Result<Vec<ClosedAsset>, CaptureError> {
        let Some(worker) = self.worker.take() else {
            return Ok(Vec::new());
        };
        let (tx, rx) = channel();
        if worker.tx.send(MediaMessage::Finish(tx)).is_err() {
            return Err(CaptureError::write(
                "the recording worker stopped before the take was saved.".to_owned(),
            ));
        }
        let result = rx
            .recv_timeout(std::time::Duration::from_secs(15))
            .map_err(|_| {
                CaptureError::write(
                    "saving the recording timed out. Check the library folder and try again."
                        .to_owned(),
                )
            })?;
        if let Some(join) = worker.join {
            let _ = join.join();
        }
        result
    }
    fn abort_worker(&mut self) {
        let Some(worker) = self.worker.take() else {
            return;
        };
        let (tx, rx) = channel();
        let _ = worker.tx.send(MediaMessage::Abort(tx));
        let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
        if let Some(join) = worker.join {
            let _ = join.join();
        }
    }
    fn finish_telemetry(&mut self) -> crate::TelemetryTrack {
        let size = self.screen_size.lock().ok().and_then(|size| *size);
        let Some(telemetry) = self.telemetry.take() else {
            let (width, height) = size.unwrap_or((1920, 1080));
            return crate::TelemetryTrack::new(ezdit_core::TelemetrySource::Tab, width, height);
        };
        let mut telemetry = telemetry;
        if let Some((width, height)) = size {
            telemetry.set_surface_size(width, height);
        }
        telemetry.finish()
    }
    fn write_telemetry(
        &self,
        track: &crate::TelemetryTrack,
        screen_asset_id: &str,
    ) -> Option<String> {
        let file_name = format!("{}-telemetry.json", self.session_id);
        let path = self.config.media_dir.join(&file_name);
        let bytes = match serde_json::to_vec(track) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.warn(format!("The telemetry data could not be encoded: {error}"));
                return None;
            }
        };
        if let Err(error) = std::fs::write(&path, &bytes) {
            self.warn(format!("The telemetry file could not be saved: {error}. Input data stays with the take in memory."));
            return None;
        }
        if let Some(canonical) = canonical_telemetry_path(&self.config.media_dir, screen_asset_id)
            && let Some(parent) = canonical.parent()
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            tracing::warn!(%error, "could not create the telemetry directory");
        } else if let Some(canonical) =
            canonical_telemetry_path(&self.config.media_dir, screen_asset_id)
            && let Err(error) = std::fs::write(&canonical, &bytes)
        {
            tracing::warn!(%error, "could not save the canonical telemetry sidecar");
        }
        Some(file_name)
    }
    fn shutdown_sources(&mut self) {
        // Drain the phone relay into the worker while the timeline is still active so
        // queued microphone packets land in the take; then deactivate everything.
        self.detach_phone_camera();
        self.set_timeline_active(false);
        if let Some(telemetry) = self.telemetry.as_mut() {
            telemetry.set_phase(RecorderPhase::Stopping);
        }
        self.stop_mic();
    }
    fn stop_mic(&mut self) {
        if let Some(mut mic) = self.mic.take()
            && let Err(error) = mic.stop()
        {
            self.warn(format!("The microphone could not be released: {error}"));
        }
        self.mic_started = false;
    }
    fn disarm_gate(&self, kind: AssetKind) {
        if let Some(timeline) = self.timeline.as_ref()
            && let Ok(mut timeline) = timeline.lock()
        {
            timeline.gate_disarm(kind);
        }
    }
    fn sync_gate_bookkeeping(&mut self) {
        if self.gate_synced {
            return;
        }
        let Some(timeline) = self.timeline.clone() else {
            return;
        };
        let Ok(mut timeline) = timeline.lock() else {
            return;
        };
        let opened_at = match timeline.gate_opened_at() {
            Some(opened) => Some((opened, Vec::new())),
            None => timeline
                .gate_open_timeout(self.config.clock.now())
                .map(|opened| (opened, timeline.gate_missing())),
        };
        let Some((opened_at, missing)) = opened_at else {
            return;
        };
        drop(timeline);
        self.gate_synced = true;
        if self.clock.started_at.is_some() {
            self.clock.started_at = Some(opened_at);
        }
        if !missing.is_empty() {
            let labels: Vec<&str> = missing.iter().map(|kind| kind_label(*kind)).collect();
            self.warn(format!(
                "{} did not start in time; the take keeps recording without it.",
                labels.join(" and ")
            ));
        }
        if self.options.telemetry && !self.telemetry_started {
            self.telemetry_started = true;
            let origin = self.config.clock.instant_at(opened_at);
            let started = self
                .telemetry
                .as_mut()
                .map(|telemetry| telemetry.start(self.started_at_epoch, origin));
            match started {
                Some(Err(error)) => {
                    if cfg!(target_os = "linux") {
                        tracing::debug!(%error, "global input telemetry unavailable; recording without it");
                    } else {
                        self.warn(format!(
                            "Global input telemetry could not start: {error}. Clicks and keystrokes will be missing from this take."
                        ));
                    }
                }
                _ => {
                    if let Some(telemetry) = self.telemetry.as_mut() {
                        telemetry.set_phase(self.phase);
                    }
                }
            }
        }
    }
    fn fail_start(&mut self) {
        self.phase = RecorderPhase::Cancelled;
        self.shutdown_sources();
        let _ = self.backend.stop();
        self.abort_worker();
        if let Some(telemetry) = self.telemetry.take() {
            let _ = telemetry.finish();
        }
        self.emit();
    }
    fn set_timeline_paused(&self, paused: bool) {
        if let Some(timeline) = self.timeline.as_ref()
            && let Ok(mut timeline) = timeline.lock()
        {
            if paused {
                timeline.pause();
            } else {
                timeline.resume();
            }
        }
    }
    fn set_timeline_active(&self, active: bool) {
        if let Some(timeline) = self.timeline.as_ref()
            && let Ok(mut timeline) = timeline.lock()
        {
            if active {
                timeline.active = true;
            } else {
                timeline.deactivate();
            }
        }
    }
    fn transition(&mut self, to: RecorderPhase) -> Result<(), CaptureError> {
        assert_transition(self.phase, to).map_err(transition_error)?;
        self.phase = to;
        Ok(())
    }
    fn warn(&self, message: impl Into<String>) {
        let message = message.into();
        if message.trim().is_empty() {
            return;
        }
        if let Ok(mut warnings) = self.warnings.lock()
            && !warnings.iter().any(|existing| existing == &message)
        {
            warnings.push(message);
        }
    }
    fn take_warnings(&self) -> Vec<String> {
        self.warnings
            .lock()
            .map(|warnings| warnings.clone())
            .unwrap_or_default()
    }
    fn countdown_seconds(&self) -> f64 {
        self.options
            .countdown_seconds
            .filter(|seconds| seconds.is_finite())
            .unwrap_or(3.0)
            .max(0.0)
    }
    fn countdown_remaining(&self) -> u32 {
        if self.phase != RecorderPhase::Countdown {
            return 0;
        }
        countdown_remaining(
            self.countdown_started_at,
            self.config.clock.now(),
            self.countdown_seconds(),
        )
    }
    fn frame_rate(&self) -> f64 {
        self.options
            .frame_rate
            .filter(|rate| rate.is_finite())
            .map(|rate| rate.clamp(1.0, 120.0))
            .unwrap_or(60.0)
    }
    fn emit(&mut self) {
        self.snapshot = self.build_snapshot();
        for listener in &mut self.listeners {
            listener(&self.snapshot);
        }
    }
    fn build_snapshot(&self) -> RecordingSnapshot {
        let now = self.config.clock.now();
        let elapsed = match self.phase {
            RecorderPhase::Recording | RecorderPhase::Paused | RecorderPhase::Stopping => {
                self.clock.elapsed(now)
            }
            _ => 0.0,
        };
        RecordingSnapshot {
            phase: self.phase,
            elapsed,
            countdown: self.countdown_remaining(),
            surface: self.surface,
            panel_mode: self.panel_mode,
            mic_enabled: self.options.mic && self.mic_started,
            cam_enabled: self.options.webcam,
            has_mic: self.mic_started,
            has_webcam: self.options.webcam,
            warnings: self.take_warnings(),
        }
    }
}
fn closed_asset(
    session_id: &str,
    kind: AssetKind,
    written: WrittenAsset,
    mime_type: &str,
    has_audio: bool,
) -> ClosedAsset {
    ClosedAsset {
        kind,
        asset: RecordedAsset {
            id: format!("{session_id}-{}", kind_slug(kind)),
            kind,
            mime_type: mime_type.to_owned(),
            file_name: written.file_name,
            bytes: written.bytes,
            duration: written.duration,
            start_offset: written.start_offset,
            width: written.width,
            height: written.height,
            has_audio,
        },
    }
}
#[allow(clippy::map_entry, clippy::too_many_arguments)]
fn worker_loop(
    rx: Receiver<MediaMessage>,
    encoder: Arc<dyn EncoderFactory>,
    media_dir: PathBuf,
    session_id: String,
    frame_rate: f64,
    warnings: Arc<Mutex<Vec<String>>>,
    screen_size: Arc<Mutex<Option<(u32, u32)>>>,
    mask_hud: bool,
    hud_mask_rect: Arc<Mutex<Option<HudRect>>>,
    backpressure: Arc<VideoBackpressure>,
) {
    let mut videos: HashMap<AssetKind, VideoPipeline> = HashMap::new();
    let mut audio: HashMap<AssetKind, WavAssetWriter> = HashMap::new();
    let mut audio_specs: HashMap<AssetKind, (u32, u16)> = HashMap::new();
    let warn = |message: String| {
        if let Ok(mut slot) = warnings.lock()
            && !slot.iter().any(|e| e == &message)
        {
            slot.push(message);
        }
    };
    let write_encoded = |pipeline: &mut VideoPipeline,
                         kind: AssetKind,
                         encoded: Result<Vec<EncodedSample>, CaptureError>,
                         verb: &str,
                         stop: bool| {
        match encoded {
            Ok(samples) => {
                for sample in samples {
                    if let Err(error) = pipeline.writer.write(sample) {
                        warn(format!("{} could not be saved: {error}", kind_label(kind)));
                        if stop {
                            break;
                        }
                    }
                }
            }
            Err(error) => warn(format!("{} {verb}: {error}", kind_label(kind))),
        }
    };
    loop {
        match rx.recv() {
            Ok(MediaMessage::Video(mut frame)) => {
                let _inflight = InflightGuard(Arc::clone(&backpressure), frame.rgba.len() as u64);
                let kind = frame.kind;
                if kind == AssetKind::Screen
                    && let Ok(mut size) = screen_size.lock()
                {
                    *size = Some((frame.width, frame.height));
                }
                if mask_hud && kind == AssetKind::Screen {
                    apply_hud_mask(&mut frame, &hud_mask_rect);
                }
                if !videos.contains_key(&kind) {
                    let created = encoder
                        .video(kind, frame.width, frame.height, frame_rate)
                        .map_err(|e| format!("{} encoder could not start: {e}", kind_label(kind)))
                        .and_then(|encoded| {
                            let file_name = format!("{session_id}-{}.mp4", kind_slug(kind));
                            Mp4AssetWriter::create(&media_dir, &file_name, encoded.spec().clone())
                                .map(|writer| VideoPipeline {
                                    encoder: encoded,
                                    writer,
                                })
                                .map_err(|e| {
                                    format!("{} could not be saved: {e}", kind_label(kind))
                                })
                        });
                    match created {
                        Ok(pipeline) => {
                            videos.insert(kind, pipeline);
                        }
                        Err(message) => {
                            warn(message);
                            continue;
                        }
                    }
                }
                let Some(pipeline) = videos.get_mut(&kind) else {
                    continue;
                };
                let encoded = pipeline.encoder.encode(&frame, frame.timestamp);
                write_encoded(pipeline, kind, encoded, "hit an encoder error", true);
            }
            Ok(MediaMessage::Audio { kind, chunk }) => {
                if !audio.contains_key(&kind) {
                    let sample_rate = chunk.sample_rate.max(1);
                    let channels = chunk.channels.max(1);
                    let file_name = format!("{session_id}-{}.wav", kind_slug(kind));
                    match WavAssetWriter::create(&media_dir, &file_name, sample_rate, channels) {
                        Ok(writer) => {
                            audio.insert(kind, writer);
                            audio_specs.insert(kind, (sample_rate, channels));
                        }
                        Err(error) => {
                            warn(format!("{} could not be saved: {error}", kind_label(kind)));
                            continue;
                        }
                    }
                }
                if let Some(writer) = audio.get_mut(&kind)
                    && let Some((sample_rate, channels)) = audio_specs.get(&kind)
                {
                    if chunk.sample_rate != *sample_rate || chunk.channels != *channels {
                        warn(format!(
                            "{} changed format mid-take; the rest of this source is skipped.",
                            kind_label(kind)
                        ));
                        audio.remove(&kind);
                        audio_specs.remove(&kind);
                        continue;
                    }
                    if let Err(error) = writer.write_at(chunk.timestamp, &chunk.samples) {
                        warn(storage_error_message(Some(&error.to_string())));
                        audio.remove(&kind);
                        audio_specs.remove(&kind);
                    }
                }
            }
            Ok(MediaMessage::Finish(reply)) => {
                let mut closed = Vec::new();
                for (kind, mut pipeline) in videos.drain() {
                    let encoded = pipeline.encoder.flush();
                    write_encoded(&mut pipeline, kind, encoded, "could not flush", false);
                    match pipeline.writer.finish() {
                        Ok(written) => closed.push(closed_asset(
                            &session_id,
                            kind,
                            written,
                            "video/mp4",
                            false,
                        )),
                        Err(error) => warn(format!(
                            "{} could not be finalised: {error}",
                            kind_label(kind)
                        )),
                    }
                }
                for (kind, writer) in audio.drain() {
                    match writer.finish() {
                        Ok(written) => {
                            closed.push(closed_asset(&session_id, kind, written, "audio/wav", true))
                        }
                        Err(error) => warn(format!(
                            "{} could not be finalised: {error}",
                            kind_label(kind)
                        )),
                    }
                }
                let _ = reply.send(Ok(closed));
                break;
            }
            Ok(MediaMessage::Abort(reply)) => {
                for (_, mut pipeline) in videos.drain() {
                    pipeline.writer.abort();
                }
                for (_, mut writer) in audio.drain() {
                    writer.abort();
                }
                let _ = reply.send(());
                break;
            }
            Err(_) => break,
        }
    }
}
fn resolve_audio_source_timestamp(chunk: &CapturedAudio, receipt: f64) -> f64 {
    if chunk.timestamp.is_finite() && chunk.timestamp > 0.0 {
        return chunk.timestamp;
    }
    let frames = if chunk.sample_rate > 0 && chunk.channels > 0 {
        (chunk.samples.len() / usize::from(chunk.channels)) as f64
    } else {
        0.0
    };
    receipt - frames / f64::from(chunk.sample_rate.max(1))
}
#[cfg(any(target_os = "linux", test))]
pub(crate) enum PrevFrame<'a> {
    None,
    Bbox(&'a [u8], usize, usize, usize, usize, usize, usize),
}
#[cfg(any(target_os = "linux", test))]
impl<'a> PrevFrame<'a> {
    fn pixel(&self, x: usize, y: usize, fw: usize) -> Option<&'a [u8; 4]> {
        let Self::Bbox(rgba, x0, y0, bw, bh, width, _) = self else {
            return None;
        };
        if *width != fw || x < *x0 || y < *y0 || x - *x0 >= *bw || y - *y0 >= *bh {
            return None;
        }
        let index = (y - *y0) * *bw + (x - *x0);
        rgba.get(index * 4..index * 4 + 4)?.first_chunk::<4>()
    }
    fn usable(&self, fw: usize, fh: usize) -> bool {
        let Self::Bbox(rgba, _, _, bw, bh, width, height) = self else {
            return false;
        };
        *width == fw && *height == fh && rgba.len() >= *bw * *bh * 4
    }
}
#[cfg(any(target_os = "linux", test))]
pub(crate) enum EraseGlyph<'a> {
    Shape(ezdit_core::CursorShape),
    Mask(&'a [u8], usize, usize),
}
#[cfg(any(target_os = "linux", test))]
pub(crate) struct EraseSpec<'a>(
    pub(crate) PrevFrame<'a>,
    pub(crate) EraseGlyph<'a>,
    pub(crate) f64,
    pub(crate) f64,
    pub(crate) f64,
    pub(crate) f64,
    pub(crate) f64,
    pub(crate) f64,
);
#[cfg(any(target_os = "linux", test))]
pub(crate) struct ErasePlacement(f64, f64, f64, f64, f64, f64);
#[cfg(any(target_os = "linux", test))]
impl ErasePlacement {
    pub(crate) fn new(
        tip_x: f64,
        tip_y: f64,
        hotspot_x: f64,
        hotspot_y: f64,
        sprite_w: f64,
        sprite_h: f64,
    ) -> Self {
        Self(tip_x, tip_y, hotspot_x, hotspot_y, sprite_w, sprite_h)
    }
    pub(crate) fn square(
        tip_x: f64,
        tip_y: f64,
        hotspot_x: f64,
        hotspot_y: f64,
        sprite_px: f64,
    ) -> Self {
        Self::new(tip_x, tip_y, hotspot_x, hotspot_y, sprite_px, sprite_px)
    }
}
#[cfg(any(target_os = "linux", test))]
pub(crate) struct GlyphMask<'a>(pub(crate) &'a [u8], pub(crate) usize, pub(crate) usize);
#[cfg(any(target_os = "linux", test))]
impl<'a> EraseSpec<'a> {
    fn placed(prev: PrevFrame<'a>, glyph: EraseGlyph<'a>, p: ErasePlacement) -> Self {
        Self(prev, glyph, p.0, p.1, p.2, p.3, p.4, p.5)
    }
    pub(crate) fn shape(
        prev: PrevFrame<'a>,
        shape: ezdit_core::CursorShape,
        p: ErasePlacement,
    ) -> Self {
        Self::placed(prev, EraseGlyph::Shape(shape), p)
    }
    pub(crate) fn mask(prev: PrevFrame<'a>, glyph: GlyphMask<'a>, p: ErasePlacement) -> Self {
        Self::placed(prev, EraseGlyph::Mask(glyph.0, glyph.1, glyph.2), p)
    }
    pub(crate) fn arrow(prev: PrevFrame<'a>, tip_x: f64, tip_y: f64) -> Self {
        Self::shape(
            prev,
            ezdit_core::CursorShape::Arrow,
            ErasePlacement::square(tip_x, tip_y, 0.04, 0.04, 32.0),
        )
    }
}
#[cfg(any(target_os = "linux", test))]
#[derive(Default)]
struct EraseScratch {
    mask: Vec<bool>,
    filled: Vec<bool>,
    work: Vec<u8>,
    updates: Vec<(usize, [u8; 4])>,
}
#[cfg(any(target_os = "linux", test))]
thread_local! {
    static ERASE_SCRATCH: std::cell::RefCell<EraseScratch> =
        const { std::cell::RefCell::new(EraseScratch { mask: Vec::new(), filled: Vec::new(), work: Vec::new(), updates: Vec::new() }) };
}
#[cfg(any(target_os = "linux", test))]
pub(crate) fn erase_native_cursor(
    rgba: &mut [u8],
    frame_width: u32,
    frame_height: u32,
    spec: EraseSpec<'_>,
) -> Option<(usize, usize, usize, usize)> {
    let mut scratch = ERASE_SCRATCH.with(|cell| std::mem::take(&mut *cell.borrow_mut()));
    let result = erase_with_glyph(rgba, frame_width, frame_height, spec, &mut scratch);
    ERASE_SCRATCH.with(|cell| {
        if let Ok(mut cell) = cell.try_borrow_mut() {
            *cell = scratch;
        }
    });
    result
}
#[cfg(any(target_os = "linux", test))]
fn erase_with_glyph(
    rgba: &mut [u8],
    fw_in: u32,
    fh_in: u32,
    spec: EraseSpec<'_>,
    scratch: &mut EraseScratch,
) -> Option<(usize, usize, usize, usize)> {
    const DILATE: i64 = 2;
    let EraseSpec(prev, glyph_kind, tip_x, tip_y, hotspot_x, hotspot_y, raw_w, raw_h) = spec;
    if ![tip_x, tip_y, raw_w, raw_h, hotspot_x, hotspot_y]
        .iter()
        .all(|v| v.is_finite())
    {
        return None;
    }
    let owned_mask: Vec<u8>;
    let (glyph, glyph_w, glyph_h): (&[u8], usize, usize) = match glyph_kind {
        EraseGlyph::Mask(mask, w, h) => (mask, w, h),
        EraseGlyph::Shape(shape) => {
            let size = raw_w.clamp(8.0, 160.0).round() as usize;
            owned_mask = ezdit_telemetry::build_cursor_mask(shape, size);
            (&owned_mask, size, size)
        }
    };
    if glyph_w == 0 || glyph_h == 0 || glyph.len() < glyph_w * glyph_h {
        return None;
    }
    let (fw, fh) = (fw_in as usize, fh_in as usize);
    if fw == 0 || fh == 0 || rgba.len() < fw * fh * 4 {
        return None;
    }
    let sprite_w = raw_w.clamp(8.0, 160.0);
    let sprite_h = raw_h.clamp(8.0, 160.0);
    let origin_x = tip_x - hotspot_x * sprite_w;
    let origin_y = tip_y - hotspot_y * sprite_h;
    let bx0 = (origin_x.floor() as i64 - DILATE).clamp(0, fw as i64) as usize;
    let by0 = (origin_y.floor() as i64 - DILATE).clamp(0, fh as i64) as usize;
    let bx1 =
        (origin_x.ceil() as i64 + sprite_w.round() as i64 + DILATE).clamp(0, fw as i64) as usize;
    let by1 =
        (origin_y.ceil() as i64 + sprite_h.round() as i64 + DILATE).clamp(0, fh as i64) as usize;
    if bx0 >= bx1 || by0 >= by1 {
        return None;
    }
    let (bw, bh) = (bx1 - bx0, by1 - by0);
    let mask = &mut scratch.mask;
    mask.clear();
    mask.resize(bw * bh, false);
    let (ox, oy) = (origin_x.round() as i64, origin_y.round() as i64);
    for (index, &value) in glyph.iter().enumerate() {
        if value == 0 {
            continue;
        }
        let (sx, sy) = ((index % glyph_w) as i64, (index / glyph_w) as i64);
        for dy in -DILATE..=DILATE {
            for dx in -DILATE..=DILATE {
                let (px, py) = (ox + sx + dx, oy + sy + dy);
                if (bx0 as i64..bx1 as i64).contains(&px) && (by0 as i64..by1 as i64).contains(&py)
                {
                    mask[(py as usize - by0) * bw + (px as usize - bx0)] = true;
                }
            }
        }
    }
    if !mask.iter().any(|inside| *inside) {
        return None;
    }
    if prev.usable(fw, fh) {
        let (mut ring, mut mismatch, mut masked_missing) = (0_usize, 0_usize, 0_usize);
        for py in by0..by1 {
            for px in bx0..bx1 {
                let prev_pixel = prev.pixel(px, py, fw);
                if mask[(py - by0) * bw + (px - bx0)] {
                    if prev_pixel.is_none() {
                        masked_missing += 1;
                    }
                    continue;
                }
                ring += 1;
                let index = (py * fw + px) * 4;
                let drift = prev_pixel.map_or(9, |prev| {
                    (0..4)
                        .map(|c| rgba[index + c].abs_diff(prev[c]))
                        .max()
                        .unwrap_or(0)
                });
                if drift > 8 {
                    mismatch += 1;
                }
            }
        }
        if ring > 0 && mismatch * 50 <= ring && masked_missing == 0 {
            for py in by0..by1 {
                for px in bx0..bx1 {
                    if mask[(py - by0) * bw + (px - bx0)] {
                        let index = (py * fw + px) * 4;
                        if let Some(prev) = prev.pixel(px, py, fw) {
                            rgba[index..index + 4].copy_from_slice(prev);
                        }
                    }
                }
            }
            return Some((bx0, by0, bw, bh));
        }
    }
    let (work, filled) = (&mut scratch.work, &mut scratch.filled);
    work.clear();
    work.resize(bw * bh * 4, 0);
    for py in by0..by1 {
        let src = (py * fw + bx0) * 4;
        let dst = (py - by0) * bw * 4;
        work[dst..dst + bw * 4].copy_from_slice(&rgba[src..src + bw * 4]);
    }
    filled.clear();
    filled.extend(mask.iter().map(|inside| !*inside));
    let mut remaining = mask.iter().filter(|inside| **inside).count();
    while remaining > 0 {
        scratch.updates.clear();
        for py in 0..bh {
            for px in 0..bw {
                let index = py * bw + px;
                if filled[index] {
                    continue;
                }
                let (mut acc, mut neighbours) = ([0_u32; 4], 0_u32);
                for (nx, ny) in [
                    (px.wrapping_sub(1), py),
                    (px + 1, py),
                    (px, py.wrapping_sub(1)),
                    (px, py + 1),
                ] {
                    if nx >= bw || ny >= bh || !filled[ny * bw + nx] {
                        continue;
                    }
                    neighbours += 1;
                    (0..4).for_each(|c| acc[c] += u32::from(work[(ny * bw + nx) * 4 + c]));
                }
                if neighbours > 0 {
                    let pixel = acc.map(|v| v.checked_div(neighbours).unwrap_or(0) as u8);
                    scratch.updates.push((index, pixel));
                }
            }
        }
        if scratch.updates.is_empty() {
            break;
        }
        remaining -= scratch.updates.len();
        for (index, pixel) in scratch.updates.drain(..) {
            work[index * 4..index * 4 + 4].copy_from_slice(&pixel);
            filled[index] = true;
        }
    }
    for py in by0..by1 {
        for px in bx0..bx1 {
            if mask[(py - by0) * bw + (px - bx0)] {
                let dst = (py * fw + px) * 4;
                let src = ((py - by0) * bw + (px - bx0)) * 4;
                rgba[dst..dst + 4].copy_from_slice(&work[src..src + 4]);
            }
        }
    }
    Some((bx0, by0, bw, bh))
}
fn kind_slug(kind: AssetKind) -> &'static str {
    ["screen", "webcam", "mic", "system-audio"][kind as usize]
}
fn kind_label(kind: AssetKind) -> &'static str {
    [
        "Screen recording",
        "Camera recording",
        "Microphone recording",
        "System audio recording",
    ][kind as usize]
}
fn epoch_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
fn make_session_id(prefix: &str) -> String {
    let sanitized: String = prefix
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let prefix = if sanitized.is_empty() {
        "rec".to_owned()
    } else {
        sanitized
    };
    let stamp = epoch_millis();
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{prefix}-{stamp:x}-{counter:04x}")
}
fn screen_mapping(width: u32, height: u32) -> HudRectMapping {
    HudRectMapping {
        origin_x: 0.0,
        origin_y: 0.0,
        width: f64::from(width),
        height: f64::from(height),
    }
}
fn apply_hud_mask(frame: &mut CapturedFrame, hud_mask_rect: &Arc<Mutex<Option<HudRect>>>) {
    let mapping = screen_mapping(frame.width, frame.height);
    let rect = match hud_mask_rect.lock() {
        Ok(mut slot) => {
            if let Some(existing) = *slot {
                existing
            } else {
                let (x, y) = hud_position(HUD_WIDTH, HUD_HEIGHT, mapping, 24.0);
                let derived = HudRect {
                    t: frame.timestamp,
                    x,
                    y,
                    w: HUD_WIDTH,
                    h: HUD_HEIGHT,
                    space: HudRectSpace::Screen,
                    collapsed: false,
                };
                *slot = Some(derived);
                derived
            }
        }
        Err(_) => return,
    };
    if !is_plausible_hud_rect(rect.w, rect.h, mapping) {
        return;
    }
    mask_hud_rect_rgba(
        &mut frame.rgba,
        frame.width,
        frame.height,
        rect.x,
        rect.y,
        rect.w,
        rect.h,
    );
}
pub(crate) fn mask_hud_rect_rgba(
    rgba: &mut [u8],
    frame_width: u32,
    frame_height: u32,
    rect_x: f64,
    rect_y: f64,
    rect_w: f64,
    rect_h: f64,
) {
    let fw = frame_width as usize;
    let fh = frame_height as usize;
    if fw == 0 || fh == 0 || rgba.len() < fw * fh * 4 {
        return;
    }
    if ![rect_x, rect_y, rect_w, rect_h]
        .iter()
        .all(|v| v.is_finite())
        || rect_w <= 0.0
        || rect_h <= 0.0
    {
        return;
    }
    let x0 = (rect_x.floor().max(0.0) as usize).min(fw);
    let y0 = (rect_y.floor().max(0.0) as usize).min(fh);
    let x1 = ((rect_x + rect_w).ceil().max(0.0) as usize).min(fw);
    let y1 = ((rect_y + rect_h).ceil().max(0.0) as usize).min(fh);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let has_top = y0 > 0;
    let has_bottom = y1 < fh;
    let has_left = x0 > 0;
    let has_right = x1 < fw;
    if !has_top && !has_bottom && !has_left && !has_right {
        return;
    }
    let rw = (x1 - x0) as u32;
    let rh = (y1 - y0) as u32;
    let top_row = if has_top { y0 - 1 } else { 0 };
    let bottom_row = if has_bottom { y1 } else { 0 };
    let left_col = if has_left { x0 - 1 } else { 0 };
    let right_col = if has_right { x1 } else { 0 };
    for py in y0..y1 {
        let dy = (py - y0) as u32;
        let wt = if has_top { (rh - dy) * rw } else { 0 };
        let wb = if has_bottom { (dy + 1) * rw } else { 0 };
        let left_idx = (py * fw + left_col) * 4;
        let right_idx = (py * fw + right_col) * 4;
        for px in x0..x1 {
            let dx = (px - x0) as u32;
            let wl = if has_left { (rw - dx) * rh } else { 0 };
            let wr = if has_right { (dx + 1) * rh } else { 0 };
            let w_sum = wt + wb + wl + wr;
            if w_sum == 0 {
                continue;
            }
            let top_idx = (top_row * fw + px) * 4;
            let bottom_idx = (bottom_row * fw + px) * 4;
            let dst_idx = (py * fw + px) * 4;
            for c in 0..4 {
                let acc = [
                    (has_top, wt, top_idx),
                    (has_bottom, wb, bottom_idx),
                    (has_left, wl, left_idx),
                    (has_right, wr, right_idx),
                ]
                .iter()
                .fold(0_u32, |acc, &(on, w, idx)| {
                    if on {
                        acc + u32::from(rgba[idx + c]) * w
                    } else {
                        acc
                    }
                });
                rgba[dst_idx + c] = ((acc + w_sum / 2) / w_sum) as u8;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ManualClock;
    use crate::{CaptureSurfaceInfo, TelemetryTrack};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn frame(kind: AssetKind, at: f64, width: u32, height: u32) -> CapturedFrame {
        CapturedFrame {
            timestamp: at,
            kind,
            width,
            height,
            rgba: vec![1, 2, 3, 4],
        }
    }
    fn captured_frame(timestamp: f64) -> CapturedFrame {
        frame(AssetKind::Screen, timestamp, 2, 2)
    }
    #[derive(Clone, Default)]
    struct FakeBackend {
        started: Arc<AtomicBool>,
        prepared: Arc<AtomicBool>,
        stopped: Arc<AtomicBool>,
        sink: Arc<Mutex<Option<FrameSink>>>,
        audio: Arc<Mutex<Option<AudioSink>>>,
        fail: bool,
        cancel_prepare: bool,
    }
    impl CaptureBackend for FakeBackend {
        fn surfaces(&self) -> Result<Vec<CaptureSurfaceInfo>, CaptureError> {
            Ok(Vec::new())
        }
        fn prepare(&mut self, _: &CaptureRequest) -> Result<(), CaptureError> {
            if self.cancel_prepare {
                return Err(CaptureError::Cancelled);
            }
            self.prepared.store(true, Ordering::SeqCst);
            Ok(())
        }
        fn start(&mut self, _: &CaptureRequest, sink: FrameSink) -> Result<(), CaptureError> {
            if self.fail {
                return Err(CaptureError::permission(
                    "screen recording was blocked.".to_owned(),
                ));
            }
            self.started.store(true, Ordering::SeqCst);
            *self.sink.lock().expect("sink lock") = Some(sink);
            Ok(())
        }
        fn stop(&mut self) -> Result<(), CaptureError> {
            self.stopped.store(true, Ordering::SeqCst);
            *self.sink.lock().expect("sink lock") = None;
            *self.audio.lock().expect("audio lock") = None;
            Ok(())
        }
        fn start_audio(&mut self, sink: AudioSink) -> Result<(), CaptureError> {
            *self.audio.lock().expect("audio lock") = Some(sink);
            Ok(())
        }
    }
    type VR = Result<Box<dyn VideoEncoder>, CaptureError>;
    struct FakeEncoder {
        spec: VideoSpec,
    }
    impl VideoEncoder for FakeEncoder {
        fn spec(&self) -> &VideoSpec {
            &self.spec
        }
        fn encode(
            &mut self,
            f: &CapturedFrame,
            pts: f64,
        ) -> Result<Vec<EncodedSample>, CaptureError> {
            Ok(vec![EncodedSample {
                timestamp: pts,
                duration: 1.0 / 30.0,
                keyframe: true,
                data: f.rgba.iter().take(4).copied().collect(),
            }])
        }
    }
    #[derive(Default)]
    struct FakeFactory {
        prewarm_log: Option<Arc<Mutex<Vec<bool>>>>,
        backend_started: Option<Arc<AtomicBool>>,
    }
    impl EncoderFactory for FakeFactory {
        fn prewarm(&self) {
            if let (Some(log), Some(started)) = (&self.prewarm_log, &self.backend_started) {
                log.lock()
                    .expect("prewarm log")
                    .push(started.load(Ordering::SeqCst));
            }
        }
        fn video(&self, _: AssetKind, width: u32, height: u32, fps: f64) -> VR {
            let spec = VideoSpec::new(
                width.max(2),
                height.max(2),
                fps,
                vec![1, 0x42, 0, 0x1E, 0xFF, 0xE1, 0, 0],
            )
            .map_err(|e| CaptureError::start(e.to_string()))?;
            Ok(Box::new(FakeEncoder { spec }))
        }
    }
    struct FakeProvider {
        started: Arc<AtomicBool>,
        stopped: Arc<AtomicBool>,
        active: Arc<AtomicBool>,
    }
    impl TelemetryProvider for FakeProvider {
        fn start(&mut self, _: &crate::TelemetryProviderContext) -> Result<(), CaptureError> {
            self.started.store(true, Ordering::SeqCst);
            Ok(())
        }
        fn set_active(&mut self, active: bool) {
            self.active.store(active, Ordering::SeqCst);
        }
        fn stop(&mut self) -> Result<Option<TelemetryTrack>, CaptureError> {
            self.stopped.store(true, Ordering::SeqCst);
            let track: TelemetryTrack = serde_json::from_value(serde_json::json!({"version": 1, "source": "companion", "width": 1920, "height": 1080, "events": [{"kind": "move", "t": 0.5, "x": 0.25, "y": 0.75}]})).expect("track");
            Ok(Some(track))
        }
    }
    struct Env {
        dir: PathBuf,
        clock: Arc<ManualClock>,
        backend: FakeBackend,
        provider_started: Arc<AtomicBool>,
        provider_stopped: Arc<AtomicBool>,
        provider_active: Arc<AtomicBool>,
    }
    fn new_env(label: &str) -> Env {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Env {
            dir: std::env::temp_dir().join(format!("ezdit-session-{label}-{stamp}")),
            clock: Arc::new(ManualClock::new(100.0)),
            backend: FakeBackend::default(),
            provider_started: Arc::new(AtomicBool::new(false)),
            provider_stopped: Arc::new(AtomicBool::new(false)),
            provider_active: Arc::new(AtomicBool::new(true)),
        }
    }
    fn session_inner(
        env: &Env,
        fail_backend: bool,
        cancel_prepare: bool,
        factory: Option<Arc<dyn EncoderFactory>>,
    ) -> RecordingSession {
        let provider = FakeProvider {
            started: Arc::clone(&env.provider_started),
            stopped: Arc::clone(&env.provider_stopped),
            active: Arc::clone(&env.provider_active),
        };
        let mut config = SessionConfig::new(&env.dir)
            .with_clock(Arc::clone(&env.clock) as Arc<dyn Clock>)
            .with_encoder(factory.unwrap_or_else(|| Arc::new(FakeFactory::default())))
            .with_telemetry(Box::new(provider));
        config.session_id = Some("rec-test".to_owned());
        let mut backend = env.backend.clone();
        backend.fail = fail_backend;
        backend.cancel_prepare = cancel_prepare;
        RecordingSession::new(Box::new(backend), config)
    }
    fn new_session(env: &Env) -> RecordingSession {
        session_inner(env, false, false, None)
    }
    fn options(countdown: f64) -> RecordingOptions {
        serde_json::from_value(serde_json::json!({"webcam": false, "mic": false, "systemAudio": false, "countdownSeconds": countdown, "floatingPanel": false})).expect("options")
    }
    fn push_frame_sized(env: &Env, kind: AssetKind, at: f64, width: u32, height: u32) {
        if let Some(sink) = env.backend.sink.lock().expect("sink lock").as_mut() {
            sink(frame(kind, at, width, height));
        }
    }
    fn push_frame(env: &Env, kind: AssetKind, at: f64) {
        push_frame_sized(env, kind, at, 64, 36);
    }
    fn push_audio(slot: &Arc<Mutex<Option<AudioSink>>>, chunk: CapturedAudio) {
        if let Some(sink) = slot.lock().expect("audio lock").as_mut() {
            sink(chunk);
        }
    }
    fn audio_chunk(timestamp: f64, samples: Vec<f32>) -> CapturedAudio {
        CapturedAudio {
            timestamp,
            sample_rate: 48_000,
            channels: 2,
            samples,
        }
    }

    #[test]
    fn channel_gate_audio_and_timeline_helpers() {
        let bp = VideoBackpressure::new();
        assert!(bp.reserve(VIDEO_BYTE_BUDGET) && !bp.reserve(1));
        bp.release(VIDEO_BYTE_BUDGET);
        let (tx, rx) = sync_channel::<MediaMessage>(MEDIA_CHANNEL_CAPACITY);
        for index in 0..MEDIA_CHANNEL_CAPACITY {
            assert!(try_send_video_frame(&tx, captured_frame(index as f64), &bp));
        }
        for index in 0..7 {
            assert!(!try_send_video_frame(
                &tx,
                captured_frame((MEDIA_CHANNEL_CAPACITY + index) as f64),
                &bp
            ));
        }
        assert_eq!(bp.dropped_frames.load(Ordering::Relaxed), 7);
        assert!(matches!(rx.recv(), Ok(MediaMessage::Video(_))));
        drop(rx);
        assert!(!try_send_video_frame(&tx, captured_frame(100.0), &bp));
        for (chunk, receipt, expected) in [
            (
                CapturedAudio {
                    channels: 1,
                    ..audio_chunk(0.0, vec![0.0; 480])
                },
                10.0,
                9.99,
            ),
            (audio_chunk(12.5, vec![0.0; 4]), 99.0, 12.5),
        ] {
            assert!((resolve_audio_source_timestamp(&chunk, receipt) - expected).abs() < 1e-9);
        }
        let bundle = PathBuf::from("/tmp/Project.ezdit");
        let canonical = canonical_telemetry_path(&bundle.join("media"), "rec-1-screen");
        assert_eq!(
            canonical,
            Some(bundle.join("telemetry").join("rec-1-screen.json"))
        );
        assert!(canonical_telemetry_path(&bundle.join("elsewhere"), "x").is_none());
        assert_eq!(
            canonical_telemetry_path(Path::new("media"), "x"),
            Some(PathBuf::from("telemetry").join("x.json"))
        );
        let clock = || Arc::new(ManualClock::new(10.0)) as Arc<dyn Clock>;
        let mut timeline = Timeline::new(10.0, clock(), vec![AssetKind::Screen, AssetKind::Webcam]);
        assert!(
            !timeline.gate_observe(AssetKind::Screen, 10.1)
                && !timeline.gate_observe(AssetKind::Screen, 10.2)
        );
        assert!(timeline.gate_observe(AssetKind::Webcam, 10.9));
        assert_eq!(timeline.gate_opened_at(), Some(10.9));
        assert!(timeline.adjust(10.9).abs() < 1e-9 && (timeline.adjust(11.9) - 1.0).abs() < 1e-9);
        let mut timeline = Timeline::new(10.0, clock(), vec![AssetKind::Screen, AssetKind::Webcam]);
        assert!(!timeline.gate_observe(AssetKind::Screen, 10.1));
        assert_eq!(timeline.gate_open_timeout(12.9), None);
        assert_eq!(timeline.gate_open_timeout(13.05), Some(10.1));
        assert_eq!(timeline.gate_missing(), vec![AssetKind::Webcam]);
        let mut timeline = Timeline::new(10.0, clock(), vec![AssetKind::Screen, AssetKind::Mic]);
        assert!(!timeline.gate_observe(AssetKind::Screen, 10.1));
        timeline.gate_disarm(AssetKind::Mic);
        assert_eq!(timeline.gate_opened_at(), Some(10.1));
    }

    #[test]
    fn session_lifecycle_covers_failures_assets_and_prewarm() {
        let env = new_env("states");
        let mut session = new_session(&env);
        assert_eq!(session.snapshot().phase, RecorderPhase::Idle);
        session.start(&options(3.0)).expect("start");
        assert_eq!(session.snapshot().countdown, 3);
        assert!(
            env.backend.prepared.load(Ordering::SeqCst)
                && !env.backend.started.load(Ordering::SeqCst)
        );
        env.clock.advance(3.1);
        session.tick().expect("tick");
        assert_eq!(session.snapshot().phase, RecorderPhase::Recording);
        assert!(
            env.backend.started.load(Ordering::SeqCst)
                && !env.provider_started.load(Ordering::SeqCst)
        );
        push_frame(&env, AssetKind::Screen, env.clock.now());
        session.tick().expect("tick");
        assert!(env.provider_started.load(Ordering::SeqCst));
        env.clock.advance(2.0);
        assert!(session.toggle_pause());
        assert!(!env.provider_active.load(Ordering::SeqCst));
        env.clock.advance(10.0);
        session.resume();
        env.clock.advance(1.0);
        session.tick().expect("tick");
        assert!(
            (session.snapshot().elapsed - 3.0).abs() < 1e-6,
            "pause excluded"
        );
        session.cancel().expect("cancel");
        assert_eq!(session.snapshot().phase, RecorderPhase::Cancelled);
        assert!(
            env.backend.stopped.load(Ordering::SeqCst)
                && env.provider_stopped.load(Ordering::SeqCst)
        );

        let env = new_env("picker-cancel");
        let error = session_inner(&env, false, true, None)
            .start(&options(3.0))
            .expect_err("cancelled");
        assert!(matches!(error, CaptureError::Cancelled));
        let env = new_env("denied");
        let mut session = session_inner(&env, true, false, None);
        assert!(matches!(
            session.start(&options(0.0)),
            Err(CaptureError::Permission { .. })
        ));
        assert_eq!(session.snapshot().phase, RecorderPhase::Cancelled);
        assert!(env.backend.stopped.load(Ordering::SeqCst));

        let env = new_env("prewarm");
        let log = Arc::new(Mutex::new(Vec::new()));
        let factory = FakeFactory {
            prewarm_log: Some(Arc::clone(&log)),
            backend_started: Some(Arc::clone(&env.backend.started)),
        };
        let mut session = session_inner(&env, false, false, Some(Arc::new(factory)));
        session.start(&options(0.0)).expect("start");
        assert_eq!(log.lock().expect("prewarm log").as_slice(), [false]);
        assert!(env.backend.started.load(Ordering::SeqCst));
        session.cancel().expect("cancel");

        let env = new_env("full-take");
        let mut session = new_session(&env);
        let take_opts: RecordingOptions = serde_json::from_value(serde_json::json!({"webcam": true, "mic": true, "systemAudio": true, "countdownSeconds": 0.0, "frameRate": 30.0, "floatingPanel": true})).expect("options");
        session.start(&take_opts).expect("start");
        let at = env.clock.now();
        for offset in [0.0, 0.1] {
            push_frame_sized(&env, AssetKind::Screen, at + offset, 1920, 1080);
            push_frame_sized(&env, AssetKind::Webcam, at + offset, 1280, 720);
        }
        push_audio(
            &env.backend.audio,
            audio_chunk(0.0, vec![0.0, 0.1, 0.2, 0.3]),
        );
        push_frame_sized(&env, AssetKind::Screen, at + 0.2, 1920, 1080);
        push_frame_sized(&env, AssetKind::Webcam, at + 0.2, 1280, 720);
        let hud: HudRect = serde_json::from_value(serde_json::json!({"t": 0.0, "x": 100.0, "y": 200.0, "w": 300.0, "h": 44.0, "space": "screen", "collapsed": true})).expect("hud");
        session.sample_hud(hud);
        env.clock.advance(1.0);
        session.tick().expect("tick");
        let result = session.stop().expect("stop").expect("take");
        assert!(
            env.backend.stopped.load(Ordering::SeqCst)
                && env.provider_stopped.load(Ordering::SeqCst)
        );
        assert_eq!(
            (result.id.as_str(), result.surface, result.panel_mode),
            ("rec-test", CaptureSurface::Unknown, PanelMode::Pip)
        );
        assert!(result.duration > 0.9 && result.duration < 1.1);
        assert_eq!(result.screen.width, Some(1920));
        assert!(
            result
                .webcam
                .as_ref()
                .is_some_and(|a| a.width == Some(1280))
        );
        assert!(result.system_audio.as_ref().is_some_and(|a| a.bytes > 44));
        assert_eq!(result.telemetry.events.len(), 1);
        assert_eq!(result.telemetry.hud_rects.as_ref().map(Vec::len), Some(1));
        assert_eq!(result.pip_rects.len(), 1);
        assert_eq!(
            result.telemetry_file.as_deref(),
            Some("rec-test-telemetry.json")
        );
        for asset in [
            &result.screen,
            result.webcam.as_ref().unwrap(),
            result.system_audio.as_ref().unwrap(),
        ] {
            let len = std::fs::metadata(env.dir.join(&asset.file_name))
                .expect("metadata")
                .len();
            assert_eq!(len, asset.bytes);
        }
        let parsed: TelemetryTrack = serde_json::from_slice(
            &std::fs::read(env.dir.join("rec-test-telemetry.json")).expect("telemetry"),
        )
        .expect("parse");
        assert_eq!(parsed.events.len(), 1);
        let _ = std::fs::remove_dir_all(&env.dir);
    }

    #[test]
    fn phone_microphone_only_take_records_screen_and_phone_audio() {
        // Without the shared phone server a phone-mic pick fails fast with a fix.
        let env = new_env("phone-mic-noserver");
        let mut bare = new_session(&env);
        let no_server: RecordingOptions = serde_json::from_value(serde_json::json!({
            "webcam": false, "mic": true, "systemAudio": false,
            "countdownSeconds": 0.0, "floatingPanel": false,
            "micDeviceId": crate::PHONE_MIC_DEVICE_ID,
        }))
        .expect("options");
        let error = bare
            .start(&no_server)
            .expect_err("phone mic needs the server");
        assert!(error.to_string().contains("phone microphone"), "{error}");

        let env = new_env("phone-mic");
        let phone = crate::phone_camera::PhoneCameraServer::detached(
            "tok".to_owned(),
            std::net::Ipv4Addr::LOCALHOST,
            47471,
        );
        let provider = FakeProvider {
            started: Arc::clone(&env.provider_started),
            stopped: Arc::clone(&env.provider_stopped),
            active: Arc::clone(&env.provider_active),
        };
        let mut config = SessionConfig::new(&env.dir)
            .with_clock(Arc::clone(&env.clock) as Arc<dyn Clock>)
            .with_encoder(Arc::new(FakeFactory::default()))
            .with_telemetry(Box::new(provider))
            .with_phone_camera(Arc::clone(&phone));
        config.session_id = Some("rec-phone-mic".to_owned());
        let mut session = RecordingSession::new(Box::new(env.backend.clone()), config);
        let opts: RecordingOptions = serde_json::from_value(serde_json::json!({
            "webcam": false, "mic": true, "systemAudio": false,
            "countdownSeconds": 0.0, "frameRate": 30.0, "floatingPanel": false,
            "micDeviceId": crate::PHONE_MIC_DEVICE_ID,
        }))
        .expect("options");
        session.start(&opts).expect("start");
        assert_eq!(session.snapshot().phase, RecorderPhase::Recording);
        assert!(
            session.snapshot().mic_enabled,
            "phone mic counts as started"
        );
        assert!(!session.snapshot().cam_enabled);
        let at = env.clock.now();
        // Screen first (gate holds it), then a phone PCM packet opens the gate, then
        // screen again so both synced sources land in the take.
        push_frame_sized(&env, AssetKind::Screen, at, 1920, 1080);
        let mut packet = vec![0xA1_u8];
        packet.extend_from_slice(&48_000_u32.to_le_bytes());
        packet.push(1);
        for sample in [0_i16, 16_384, -16_384, 8_192] {
            packet.extend_from_slice(&sample.to_le_bytes());
        }
        assert!(phone.ingest_audio_packet_at(&packet, at));
        // The relay thread delivers asynchronously; give it a moment before sampling more.
        std::thread::sleep(std::time::Duration::from_millis(100));
        push_frame_sized(&env, AssetKind::Screen, at + 0.2, 1920, 1080);
        env.clock.advance(1.0);
        session.tick().expect("tick");
        let result = session.stop().expect("stop").expect("take");
        let mic = result.mic.expect("phone mic asset");
        assert!(mic.bytes > 44, "wav header plus samples: {}", mic.bytes);
        assert!(result.webcam.is_none(), "mic-only mode records no webcam");
        let status = phone.status();
        assert_eq!(status.mode, PhoneSessionMode::MIC_ONLY);
        assert!(status.audio_packets_received >= 1);
        let _ = std::fs::remove_dir_all(&env.dir);
    }

    fn phone_test_jpeg(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbImage::from_pixel(width, height, image::Rgb([200, 40, 90]));
        let mut bytes = Vec::new();
        use image::ImageEncoder;
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .write_image(
                image.as_raw(),
                width,
                height,
                image::ExtendedColorType::Rgb8,
            )
            .expect("encode test jpeg");
        bytes
    }

    fn phone_audio_packet(sample_rate: u32, channels: u8, frames: usize) -> Vec<u8> {
        let mut packet = vec![0xA1_u8];
        packet.extend_from_slice(&sample_rate.to_le_bytes());
        packet.push(channels);
        for index in 0..frames * usize::from(channels) {
            let sample = if index % 2 == 0 { 4096_i16 } else { -4096_i16 };
            packet.extend_from_slice(&sample.to_le_bytes());
        }
        packet
    }

    fn read_wav_format(path: &std::path::Path) -> (u16, u16, u32, u32) {
        let bytes = std::fs::read(path).expect("read wav");
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        let format = u16::from_le_bytes(bytes[20..22].try_into().unwrap());
        let channels = u16::from_le_bytes(bytes[22..24].try_into().unwrap());
        let sample_rate = u32::from_le_bytes(bytes[24..28].try_into().unwrap());
        let data_bytes = u32::from_le_bytes(bytes[40..44].try_into().unwrap());
        (format, channels, sample_rate, data_bytes)
    }

    #[test]
    fn phone_microphone_44100hz_mono_take_writes_matching_wav() {
        let env = new_env("phone-mic-44k");
        let phone = crate::phone_camera::PhoneCameraServer::detached(
            "tok".to_owned(),
            std::net::Ipv4Addr::LOCALHOST,
            47471,
        );
        let provider = FakeProvider {
            started: Arc::clone(&env.provider_started),
            stopped: Arc::clone(&env.provider_stopped),
            active: Arc::clone(&env.provider_active),
        };
        let mut config = SessionConfig::new(&env.dir)
            .with_clock(Arc::clone(&env.clock) as Arc<dyn Clock>)
            .with_encoder(Arc::new(FakeFactory::default()))
            .with_telemetry(Box::new(provider))
            .with_phone_camera(Arc::clone(&phone));
        config.session_id = Some("rec-phone-44k".to_owned());
        let mut session = RecordingSession::new(Box::new(env.backend.clone()), config);
        let opts: RecordingOptions = serde_json::from_value(serde_json::json!({
            "webcam": false, "mic": true, "systemAudio": false,
            "countdownSeconds": 0.0, "frameRate": 30.0, "floatingPanel": false,
            "micDeviceId": crate::PHONE_MIC_DEVICE_ID,
        }))
        .expect("options");
        session.start(&opts).expect("start");
        let at = env.clock.now();
        push_frame_sized(&env, AssetKind::Screen, at, 1920, 1080);
        let packet = phone_audio_packet(44_100, 1, 441);
        assert!(phone.ingest_audio_packet_at(&packet, at));
        std::thread::sleep(std::time::Duration::from_millis(120));
        push_frame_sized(&env, AssetKind::Screen, at + 0.2, 1920, 1080);
        env.clock.advance(1.0);
        session.tick().expect("tick");
        let result = session.stop().expect("stop").expect("take");
        let mic = result.mic.expect("phone mic asset");
        let (format, channels, sample_rate, data_bytes) =
            read_wav_format(&env.dir.join(&mic.file_name));
        assert_eq!((format, channels, sample_rate), (3, 1, 44_100));
        assert_eq!(data_bytes, 441 * 4);
        assert!((mic.duration - 441.0 / 44_100.0).abs() < 1e-9);
        assert!(
            mic.duration <= result.duration + 1e-9,
            "mic {} exceeds take {}",
            mic.duration,
            result.duration
        );
        assert_eq!(phone.status().audio_sample_rate, 44_100);
        let _ = std::fs::remove_dir_all(&env.dir);
    }

    #[test]
    fn phone_camera_and_mic_take_keeps_audio_within_video_duration() {
        let env = new_env("phone-cam-mic");
        let phone = crate::phone_camera::PhoneCameraServer::detached(
            "tok".to_owned(),
            std::net::Ipv4Addr::LOCALHOST,
            47471,
        );
        let provider = FakeProvider {
            started: Arc::clone(&env.provider_started),
            stopped: Arc::clone(&env.provider_stopped),
            active: Arc::clone(&env.provider_active),
        };
        let mut config = SessionConfig::new(&env.dir)
            .with_clock(Arc::clone(&env.clock) as Arc<dyn Clock>)
            .with_encoder(Arc::new(FakeFactory::default()))
            .with_telemetry(Box::new(provider))
            .with_phone_camera(Arc::clone(&phone));
        config.session_id = Some("rec-phone-cam-mic".to_owned());
        let mut session = RecordingSession::new(Box::new(env.backend.clone()), config);
        let opts: RecordingOptions = serde_json::from_value(serde_json::json!({
            "webcam": true, "mic": true, "systemAudio": false,
            "countdownSeconds": 0.0, "frameRate": 60.0, "floatingPanel": false,
            "camDeviceId": crate::PHONE_CAMERA_DEVICE_ID,
            "micDeviceId": crate::PHONE_MIC_DEVICE_ID,
        }))
        .expect("options");
        session.start(&opts).expect("start");
        assert_eq!(session.snapshot().phase, RecorderPhase::Recording);
        assert!(session.snapshot().cam_enabled && session.snapshot().mic_enabled);
        let jpeg = phone_test_jpeg(8, 6);
        let packet = phone_audio_packet(44_100, 1, 441);
        let at = env.clock.now();
        push_frame_sized(&env, AssetKind::Screen, at, 1920, 1080);
        phone.ingest_jpeg_at(&jpeg, at).expect("phone frame");
        assert!(phone.ingest_audio_packet_at(&packet, at));
        std::thread::sleep(std::time::Duration::from_millis(120));
        let at2 = at + 0.2;
        push_frame_sized(&env, AssetKind::Screen, at2, 1920, 1080);
        phone.ingest_jpeg_at(&jpeg, at2).expect("phone frame");
        assert!(phone.ingest_audio_packet_at(&packet, at2));
        std::thread::sleep(std::time::Duration::from_millis(120));
        env.clock.advance(1.0);
        session.tick().expect("tick");
        let result = session.stop().expect("stop").expect("take");
        let webcam = result.webcam.expect("phone webcam asset");
        let mic = result.mic.expect("phone mic asset");
        let (format, channels, sample_rate, data_bytes) =
            read_wav_format(&env.dir.join(&mic.file_name));
        assert_eq!((format, channels, sample_rate), (3, 1, 44_100));
        assert_eq!(data_bytes, 882 * 4);
        assert!((mic.duration - 882.0 / 44_100.0).abs() < 1e-9);
        assert!(
            mic.duration <= webcam.duration + 0.02,
            "mic {} outlasts webcam {}",
            mic.duration,
            webcam.duration
        );
        assert!(
            mic.duration <= result.duration + 1e-9,
            "mic {} outlasts take {}",
            mic.duration,
            result.duration
        );
        let _ = std::fs::remove_dir_all(&env.dir);
    }
}
