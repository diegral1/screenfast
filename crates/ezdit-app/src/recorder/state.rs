//! Recorder setup state: sources, devices, toggles, countdown and preferences.
use crate::recorder::hotkeys::HotkeyMap;
use ezdit_capture::{
    CaptureSurface, DeviceCatalog, PHONE_CAMERA_DEVICE_ID, PHONE_CAMERA_LABEL, PHONE_MIC_DEVICE_ID,
    PHONE_MIC_LABEL, PhoneCameraStatus, PhoneSessionMode, RecorderPhase, RecordingOptions,
    RecordingResult, format_elapsed, is_phone_camera_id, is_phone_mic_id,
};
use serde::{Deserialize, Serialize};
pub(crate) const COUNTDOWNS: [u32; 3] = [0, 3, 5];
pub(crate) const FRAME_RATES: [u32; 2] = [30, 60];
fn default_frame_rate() -> u32 {
    60
}
#[derive(Clone, Debug, PartialEq, Eq)]
/// One screen-capture source reported by the backend.
pub struct SurfaceItem {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) app: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) kind: CaptureSurface,
}
impl SurfaceItem {
    /// A monitor entry.
    pub fn screen(
        id: impl Into<String>,
        title: impl Into<String>,
        width: u32,
        height: u32,
    ) -> Self {
        let mut item = Self::window(id, title, String::new(), width, height);
        item.kind = CaptureSurface::Monitor;
        item
    }
    pub(crate) fn window(
        id: impl Into<String>,
        title: impl Into<String>,
        app: impl Into<String>,
        width: u32,
        height: u32,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            app: app.into(),
            width,
            height,
            kind: CaptureSurface::Window,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// A camera, microphone or loopback choice.
pub enum SourceChoice {
    #[default]
    /// The source is off.
    Off,
    /// The platform default device.
    Default,
    /// The Device (a variant).
    Device {
        /// Stable backend id.
        id: String,
        /// The label (a struct field).
        label: String,
    },
}
impl SourceChoice {
    pub(crate) fn from_device(id: &str, label: &str) -> Self {
        if id.is_empty() || id == "default" {
            Self::Default
        } else {
            Self::Device {
                id: id.to_owned(),
                label: label.to_owned(),
            }
        }
    }
    pub(crate) fn device_id(&self) -> Option<&str> {
        match self {
            Self::Device { id, .. } => Some(id),
            Self::Off | Self::Default => None,
        }
    }
    pub(crate) fn is_on(&self) -> bool {
        !matches!(self, Self::Off)
    }
    pub(crate) fn label(&self, default_label: &'static str) -> String {
        match self {
            Self::Off => "Off".to_owned(),
            Self::Default => default_label.to_owned(),
            Self::Device { label, .. } => label.clone(),
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
/// Device lists from the capture crate, ready for the picker.
pub struct Devices {
    pub(crate) cameras: Vec<(String, String)>,
    pub(crate) microphones: Vec<(String, String)>,
    pub(crate) system_audio: Vec<(String, String)>,
}
impl Devices {
    pub(crate) fn from_catalog(catalog: &DeviceCatalog) -> Self {
        let pairs = |items: &[ezdit_capture::DeviceOption]| {
            items
                .iter()
                .map(|i| (i.id.clone(), i.label.clone()))
                .collect::<Vec<_>>()
        };
        Self {
            cameras: pairs(&catalog.cameras),
            microphones: pairs(&catalog.microphones),
            system_audio: pairs(&catalog.system_audio),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeviceKind {
    Camera,
    Microphone,
}
fn default_label(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Camera => "Default camera",
        DeviceKind::Microphone => "Default microphone",
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KeysPreferences {
    pub(crate) overlay: bool,
    pub(crate) sfx: bool,
}
impl Default for KeysPreferences {
    fn default() -> Self {
        Self {
            overlay: true,
            sfx: true,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Preferences persisted between launches.
pub struct RecorderPreferences {
    /// Camera choice.
    pub camera: SourceChoice,
    /// Microphone choice.
    pub microphone: SourceChoice,
    pub(crate) system_audio: bool,
    pub(crate) system_audio_device: Option<String>,
    pub(crate) countdown: u32,
    #[serde(default = "default_frame_rate")]
    pub(crate) frame_rate: u32,
    pub(crate) auto_zoom: bool,
    pub(crate) keys: KeysPreferences,
    pub(crate) telemetry: bool,
    pub(crate) hotkeys: bool,
    pub(crate) floating_hud: bool,
}
impl Default for RecorderPreferences {
    fn default() -> Self {
        Self {
            camera: SourceChoice::Off,
            microphone: SourceChoice::Default,
            system_audio: true,
            system_audio_device: None,
            countdown: 3,
            frame_rate: default_frame_rate(),
            auto_zoom: true,
            keys: KeysPreferences::default(),
            telemetry: true,
            hotkeys: true,
            floating_hud: true,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// The desktop family, which decides HUD placement and shortcut labels.
pub enum Platform {
    /// Windows.
    Windows,
    /// macOS.
    MacOs,
    /// Linux under X11.
    LinuxX11,
    /// Linux under a Wayland compositor.
    LinuxWayland,
}
impl Platform {
    pub(crate) fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            Self::LinuxWayland
        } else {
            Self::LinuxX11
        }
    }
    /// Whether the OS can exclude a window from screen capture.
    pub fn excludes_hud_from_capture(self) -> bool {
        matches!(self, Self::Windows | Self::MacOs)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// How the floating HUD presents itself.
pub enum HudMode {
    /// A separate always-on-top window, excluded from capture on Windows and macOS.
    Floating,
    /// A small dot window on Linux, where placement and exclusion are compositor-controlled.
    CollapsedDot,
    /// Drawn inside the main window when the user turned the floating HUD off.
    InApp,
}
impl HudMode {
    /// Human-readable explanation shown in the settings panel.
    pub fn explanation(self) -> &'static str {
        match self {
            Self::Floating => {
                "The HUD floats above other windows and is excluded from the recording."
            }
            Self::CollapsedDot => {
                "The compositor places the HUD; it collapses to a dot and its rect is masked in the editor."
            }
            Self::InApp => {
                "The HUD stays inside the editor and may appear in a full-screen capture."
            }
        }
    }
}
/// Picks the HUD presentation for a platform and the user's preference.
pub fn hud_mode(platform: Platform, floating_enabled: bool) -> HudMode {
    if !floating_enabled {
        return HudMode::InApp;
    }
    match platform {
        Platform::Windows | Platform::MacOs => HudMode::Floating,
        Platform::LinuxX11 | Platform::LinuxWayland => HudMode::CollapsedDot,
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
/// A finished take shown in the saved badge.
pub struct SavedTake {
    pub(crate) duration: f64,
    pub(crate) bytes: u64,
}
impl SavedTake {
    pub(crate) fn from_result(result: &RecordingResult) -> Self {
        Self {
            duration: result.duration,
            bytes: result_bytes(result),
        }
    }
    pub(crate) fn summary(&self) -> String {
        format!(
            "Saved {} · {}",
            format_elapsed(self.duration),
            format_bytes(self.bytes)
        )
    }
}
pub(crate) fn result_bytes(result: &RecordingResult) -> u64 {
    result.screen.bytes
        + result.webcam.as_ref().map_or(0, |asset| asset.bytes)
        + result.mic.as_ref().map_or(0, |asset| asset.bytes)
        + result.system_audio.as_ref().map_or(0, |asset| asset.bytes)
}
pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return "0 MB".to_owned();
    }
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb < 0.1 {
        "<0.1 MB".to_owned()
    } else if mb < 10.0 {
        format!("{mb:.1} MB")
    } else if mb < 1000.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.1} GB", mb / 1024.0)
    }
}
#[derive(Clone, Debug, PartialEq)]
/// The phone pairing panel's data: the QR payload URL plus the live server status.
pub struct PhoneCameraUi {
    pub(crate) url: String,
    pub(crate) status: PhoneCameraStatus,
    pub(crate) qr: Vec<Vec<bool>>,
}
impl PhoneCameraUi {
    pub(crate) fn new(url: String, status: PhoneCameraStatus) -> Self {
        let qr = qr_modules(&url);
        Self { url, status, qr }
    }
    pub(crate) fn status_label(&self) -> String {
        self.status.label()
    }
}
pub(crate) fn qr_modules(payload: &str) -> Vec<Vec<bool>> {
    let Ok(code) = qrcode::QrCode::new(payload.as_bytes()) else {
        return Vec::new();
    };
    let width = code.width();
    let colors = code.to_colors();
    let dark = |y: usize, x: usize| colors.get(y * width + x) == Some(&qrcode::Color::Dark);
    (0..width)
        .map(|y| (0..width).map(|x| dark(y, x)).collect())
        .collect()
}
#[derive(Clone, Debug, PartialEq)]
/// Messages the recorder UI sends to its owner.
pub enum Msg {
    /// Pick a surface by id.
    SelectSurface(String),
    /// Ask the capture backend to refresh surfaces and devices.
    RefreshSources,
    /// Replace the surface list.
    SetSurfaces(Vec<SurfaceItem>),
    /// Replace the device list.
    SetDevices(Devices),
    /// Choose a camera.
    SetCamera(SourceChoice),
    /// The phone pairing server's live panel data (`None` when it is not running).
    SetPhoneCamera(Option<PhoneCameraUi>),
    /// Choose a microphone.
    SetMicrophone(SourceChoice),
    /// Toggle system audio.
    ToggleSystemAudio(bool),
    /// Choose a loopback device.
    SetSystemAudioDevice(Option<String>),
    /// Toggle pointer telemetry.
    ToggleTelemetry(bool),
    /// Toggle auto-zoom blocks.
    ToggleAutoZoom(bool),
    /// Toggle the keystroke overlay.
    ToggleKeysOverlay(bool),
    /// Toggle the click SFX generated when a take lands.
    ToggleKeysSfx(bool),
    /// Toggle global hotkeys.
    ToggleHotkeys(bool),
    /// Toggle the floating HUD.
    ToggleFloatingHud(bool),
    /// Set the countdown length.
    SetCountdown(u32),
    /// Set the capture frame rate.
    SetFrameRate(u32),
    /// Open a dropdown by id, or close it when `None`.
    OpenSelect(Option<&'static str>),
    /// Expand or collapse the setup card's Advanced disclosure.
    ToggleAdvanced,
    /// Start a take.
    Start,
    /// Pause or resume.
    TogglePause,
    /// Stop and save.
    Stop,
    /// Discard the countdown or take.
    Cancel,
    /// The session entered a new phase.
    SetPhase(RecorderPhase),
    /// The session clock advanced.
    Tick {
        /// Seconds since the take started.
        elapsed: f64,
        /// Countdown seconds (one of [`COUNTDOWNS`]).
        countdown: u32,
    },
    /// The countdown reached zero and recording began.
    Started,
    /// A take finished.
    Saved(SavedTake),
    /// Show a recoverable warning.
    Warn(String),
    /// Show an actionable error.
    Error(String),
    /// Dismiss the error toast.
    DismissError,
    /// Dismiss the warning toast.
    DismissWarning,
    /// Dismiss the saved badge.
    DismissSaved,
    /// Dismiss the permission onboarding cards.
    DismissOnboarding,
}
/// The recorder setup panel, countdown and HUD state.
pub struct Recorder {
    /// Surfaces reported by the backend.
    pub surfaces: Vec<SurfaceItem>,
    pub(crate) devices: Devices,
    pub(crate) phone_camera: Option<PhoneCameraUi>,
    /// Selected surface id.
    pub selected_surface: Option<String>,
    /// Saved preferences, including sources and toggles.
    pub preferences: RecorderPreferences,
    pub(crate) phase: RecorderPhase,
    pub(crate) elapsed: f64,
    pub(crate) countdown: u32,
    pub(crate) starting: bool,
    pub(crate) platform: Platform,
    /// Picks the HUD presentation for a platform and the user's preference.
    pub hud_mode: HudMode,
    pub(crate) hotkeys: HotkeyMap,
    pub(crate) open_select: Option<&'static str>,
    pub(crate) advanced_open: bool,
    pub(crate) onboarding_dismissed: bool,
    pub(crate) hud_collapsed: bool,
    pub(crate) error: Option<String>,
    pub(crate) warning: Option<String>,
    pub(crate) saved: Option<SavedTake>,
}
impl Default for Recorder {
    fn default() -> Self {
        Self::new(RecorderPreferences::default(), Platform::current())
    }
}
impl Recorder {
    /// An empty store.
    pub fn new(preferences: RecorderPreferences, platform: Platform) -> Self {
        let hud_mode = hud_mode(platform, preferences.floating_hud);
        Self {
            surfaces: Vec::new(),
            devices: Devices::default(),
            phone_camera: None,
            selected_surface: None,
            preferences,
            phase: RecorderPhase::Idle,
            elapsed: 0.0,
            countdown: 0,
            starting: false,
            platform,
            hud_mode,
            hotkeys: HotkeyMap::default(),
            open_select: None,
            advanced_open: false,
            onboarding_dismissed: true,
            hud_collapsed: false,
            error: None,
            warning: None,
            saved: None,
        }
    }
    pub(crate) fn is_active(&self) -> bool {
        use RecorderPhase::{Countdown, Paused, Preparing, Recording, Stopping};
        matches!(
            self.phase,
            Preparing | Countdown | Recording | Paused | Stopping
        )
    }
    pub(crate) fn is_preparing(&self) -> bool {
        self.phase == RecorderPhase::Preparing
    }
    pub(crate) fn is_counting(&self) -> bool {
        self.phase == RecorderPhase::Countdown
    }
    pub(crate) fn is_paused(&self) -> bool {
        self.phase == RecorderPhase::Paused
    }
    pub(crate) fn surface(&self) -> Option<&SurfaceItem> {
        let id = self.selected_surface.as_deref()?;
        self.surfaces.iter().find(|surface| surface.id == id)
    }
    /// Whether the start button can begin a take.
    pub fn can_start(&self) -> bool {
        !self.starting && !self.is_active()
    }
    pub(crate) fn countdown_label(&self) -> String {
        match self.countdown {
            0 => "GO".to_owned(),
            n => n.to_string(),
        }
    }
    pub(crate) fn hud(&self) -> crate::recorder::hud::HudState {
        crate::recorder::hud::HudState {
            phase: self.phase,
            elapsed: self.elapsed,
            countdown: self.countdown,
            mic: self.preferences.microphone.is_on(),
            camera: self.preferences.camera.is_on(),
            mode: self.hud_mode,
            collapsed: self.hud_collapsed,
            mic_level: if self.phone_mic_selected() {
                self.phone_camera
                    .as_ref()
                    .map_or(0.0, |ui| ui.status.mic_level)
            } else {
                0.0
            },
        }
    }
    pub(crate) fn phone_camera_selected(&self) -> bool {
        is_phone_camera_id(self.preferences.camera.device_id())
    }
    pub(crate) fn phone_mic_selected(&self) -> bool {
        is_phone_mic_id(self.preferences.microphone.device_id())
    }
    /// Whether either phone source is picked; both share the one phone pairing server.
    pub(crate) fn phone_selected(&self) -> bool {
        self.phone_camera_selected() || self.phone_mic_selected()
    }
    /// The phone mode implied by the current camera/microphone picks (cam only, mic only,
    /// or cam + mic together over the same connection).
    pub(crate) fn phone_mode(&self) -> PhoneSessionMode {
        PhoneSessionMode {
            cam: self.phone_camera_selected(),
            mic: self.phone_mic_selected(),
        }
    }
    pub(crate) fn phone_status_label(&self) -> String {
        match &self.phone_camera {
            Some(ui) => ui.status_label(),
            None if self.phone_selected() => "Starting phone…".to_owned(),
            None => "Phone is off".to_owned(),
        }
    }
    pub(crate) fn camera_rows(&self) -> Vec<(String, String)> {
        let mut rows = source_rows(&self.devices.cameras, DeviceKind::Camera);
        if !rows.iter().any(|(id, _)| id == PHONE_CAMERA_DEVICE_ID) {
            rows.push((
                PHONE_CAMERA_DEVICE_ID.to_owned(),
                PHONE_CAMERA_LABEL.to_owned(),
            ));
        }
        rows
    }
    pub(crate) fn microphone_rows(&self) -> Vec<(String, String)> {
        let mut rows = source_rows(&self.devices.microphones, DeviceKind::Microphone);
        if !rows.iter().any(|(id, _)| id == PHONE_MIC_DEVICE_ID) {
            rows.push((PHONE_MIC_DEVICE_ID.to_owned(), PHONE_MIC_LABEL.to_owned()));
        }
        rows
    }
    pub(crate) fn system_audio_rows(&self) -> Vec<(String, String)> {
        let mut rows = vec![(String::new(), "From shared device".to_owned())];
        rows.extend(self.devices.system_audio.iter().cloned());
        rows
    }
    /// Options handed to `ezdit-capture`.
    pub fn recording_options(&self) -> RecordingOptions {
        RecordingOptions {
            webcam: self.preferences.camera.is_on(),
            mic: self.preferences.microphone.is_on(),
            system_audio: self.preferences.system_audio,
            telemetry: self.preferences.telemetry
                || self.preferences.keys.overlay
                || self.preferences.keys.sfx,
            prefer_surface: self.surface().map(|surface| surface.kind),
            surface_id: self.selected_surface.clone(),
            frame_rate: Some(f64::from(self.preferences.frame_rate)),
            countdown_seconds: Some(f64::from(self.preferences.countdown)),
            cam_device_id: self.preferences.camera.device_id().map(str::to_owned),
            mic_device_id: self.preferences.microphone.device_id().map(str::to_owned),
            system_audio_device_id: self.preferences.system_audio_device.clone(),
            floating_panel: Some(self.hud_mode != HudMode::InApp),
            hud_capture_excluded: Some(self.hud().capture_excluded()),
            shortcuts: Some(self.preferences.hotkeys),
        }
    }
    /// Applies one message. Pure: the owner performs the I/O that `Start`, `Stop` and
    pub fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::SelectSurface(id) => {
                self.selected_surface = Some(id);
                self.starting = false;
                self.error = None;
            }
            Msg::RefreshSources => self.starting = true,
            Msg::SetSurfaces(surfaces) => {
                self.starting = false;
                let selected = self
                    .selected_surface
                    .as_deref()
                    .is_some_and(|id| surfaces.iter().any(|s| s.id == id));
                if !selected {
                    self.selected_surface = surfaces.first().map(|surface| surface.id.clone());
                }
                self.surfaces = surfaces;
            }
            Msg::SetDevices(devices) => self.devices = devices,
            Msg::SetCamera(camera) => {
                self.preferences.camera = camera;
                if !self.phone_selected() {
                    self.phone_camera = None;
                }
            }
            Msg::SetPhoneCamera(ui) => {
                self.phone_camera = match (self.phone_camera.take(), ui) {
                    (Some(old), Some(new)) if old.url == new.url => {
                        Some(PhoneCameraUi { qr: old.qr, ..new })
                    }
                    (_, new) => new,
                };
            }
            Msg::SetMicrophone(microphone) => {
                self.preferences.microphone = microphone;
                if !self.phone_selected() {
                    self.phone_camera = None;
                }
            }
            Msg::ToggleSystemAudio(on) => {
                self.preferences.system_audio = on;
                if !on {
                    self.preferences.system_audio_device = None;
                }
            }
            Msg::SetSystemAudioDevice(device) => {
                self.preferences.system_audio_device = device.filter(|id| !id.is_empty())
            }
            Msg::ToggleTelemetry(on) => self.preferences.telemetry = on,
            Msg::ToggleAutoZoom(on) => self.preferences.auto_zoom = on,
            Msg::ToggleKeysOverlay(on) => self.preferences.keys.overlay = on,
            Msg::ToggleKeysSfx(on) => self.preferences.keys.sfx = on,
            Msg::ToggleHotkeys(on) => {
                self.preferences.hotkeys = on;
                if !on {
                    self.error = None;
                }
            }
            Msg::ToggleFloatingHud(on) => {
                self.preferences.floating_hud = on;
                self.hud_mode = hud_mode(self.platform, on);
                self.hud_collapsed = false;
            }
            Msg::SetCountdown(seconds) => {
                if COUNTDOWNS.contains(&seconds) {
                    self.preferences.countdown = seconds;
                }
            }
            Msg::SetFrameRate(fps) => {
                if FRAME_RATES.contains(&fps) {
                    self.preferences.frame_rate = fps;
                }
            }
            Msg::OpenSelect(id) => self.open_select = id,
            Msg::ToggleAdvanced => self.advanced_open = !self.advanced_open,
            Msg::Start => {
                self.starting = true;
                self.error = None;
                self.warning = None;
                self.saved = None;
            }
            Msg::TogglePause => {
                self.phase = match self.phase {
                    RecorderPhase::Recording => RecorderPhase::Paused,
                    RecorderPhase::Paused => RecorderPhase::Recording,
                    other => other,
                };
            }
            Msg::Stop => self.phase = RecorderPhase::Stopping,
            Msg::Cancel => {
                self.phase = RecorderPhase::Cancelled;
                self.countdown = 0;
                self.elapsed = 0.0;
                self.starting = false;
            }
            Msg::SetPhase(phase) => {
                self.phase = phase;
                self.starting = false;
                if phase == RecorderPhase::Idle {
                    self.countdown = 0;
                    self.elapsed = 0.0;
                }
            }
            Msg::Tick { elapsed, countdown } => {
                self.elapsed = elapsed;
                self.countdown = countdown;
            }
            Msg::Started => {
                self.starting = false;
                self.phase = RecorderPhase::Recording;
                self.countdown = 0;
                self.elapsed = 0.0;
            }
            Msg::Saved(take) => {
                self.saved = Some(take);
                self.phase = RecorderPhase::Stopped;
                self.starting = false;
                self.countdown = 0;
                self.elapsed = 0.0;
            }
            Msg::Warn(message) => self.warning = Some(message),
            Msg::Error(message) => {
                self.starting = false;
                self.error = Some(message);
            }
            Msg::DismissError => self.error = None,
            Msg::DismissWarning => self.warning = None,
            Msg::DismissSaved => self.saved = None,
            Msg::DismissOnboarding => self.onboarding_dismissed = true,
        }
    }
}
fn source_rows(devices: &[(String, String)], kind: DeviceKind) -> Vec<(String, String)> {
    let mut rows = vec![
        (String::new(), "Off".to_owned()),
        (String::new(), default_label(kind).to_owned()),
    ];
    rows.extend(
        devices
            .iter()
            .filter(|(id, _)| !id.is_empty() && id != "default")
            .cloned(),
    );
    rows
}
