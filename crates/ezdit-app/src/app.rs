//! The application: state, view, transport wiring and shell overlays.
use crate::command_palette::{self, Command, Palette};
use crate::flows::matte::{MatteClipStatus, MatteController, MatteEvent, MatteFrameSource};
use crate::media::{self, MediaLibrary};
use crate::projects::{self, ProjectMenu, ProjectSummary};
use crate::recorder::{self, Recorder};
use crate::shortcuts::{self, Action};
use crate::theme::{metrics, palette};
use crate::work::{self, ProjectCommand, WorkerEvent};
use crate::{dialogs, engines};
use crate::{fonts, shell, ui};
use crate::{icons, inspector};
use crate::{toasts::Toasts, ui::ElExt};
use ezdit_core::{TelemetryTrack, Transport};
use ezdit_export::CancelToken;
use ezdit_media::MediaEngine;
use ezdit_ml::ProjectMattes;
use ezdit_model::{
    AssetId, AssetMetadata, BackgroundType, Clip, ClipId, ClipKind, MediaKind, Project,
    ProjectAsset, Store,
};
use ezdit_storage::{Autosave, Bundle, ProjectBundle, SaveStatus, StorageError};
use rune::edit::TextEdit;
use rune::native_surface::{ByteFrame, ColorInfo, Format};
use rune::{AppSpec, Cx, El, KeyEvent, NativeSurface, Phase, Tx, Waker, col, el};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
#[cfg(test)]
use std::time::Instant;
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Collapse {
    pub(crate) media: bool,
    pub(crate) inspector: bool,
    pub(crate) timeline: bool,
}
#[derive(Clone, Debug)]
pub(crate) struct Settings {
    pub(crate) safe_margins: bool,
    pub(crate) motion_blur: bool,
    pub(crate) quality: f32,
    pub(crate) burn_captions: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            safe_margins: false,
            motion_blur: false,
            quality: 80.0,
            burn_captions: true,
        }
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Perf {
    pub(crate) fps: f32,
    pub(crate) frame_ms: f32,
    pub(crate) open: bool,
    pub(crate) last_refresh: f64,
}
pub(crate) const PERF_REFRESH_SECS: f64 = 0.25;
pub(crate) const IDLE_TRIM_SECS: f64 = 20.0;
pub(crate) fn perf_due(open: bool, last_refresh: f64, clock: f64) -> bool {
    open && clock - last_refresh >= PERF_REFRESH_SECS
}
fn waveform_peaks_for_asset(engine: &MediaEngine, asset: &AssetId) -> Vec<f64> {
    use ezdit_media::MediaProvider as _;
    match engine.waveform(asset, &ezdit_media::WaveformOptions::default()) {
        Ok(waveform) => {
            let interleaved: Vec<f64> =
                waveform.peaks.iter().map(|peak| f64::from(*peak)).collect();
            ezdit_editor::media::from_engine_waveform(&interleaved).peaks
        }
        Err(error) => {
            tracing::debug!(asset = %asset, %error, "timeline waveform unavailable");
            Vec::new()
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Resize {
    None,
    Media,
    Timeline,
}
/// The application state.
pub struct App {
    /// The document store.
    pub store: Store,
    pub(crate) transport: Transport,
    pub(crate) surface: NativeSurface,
    pub(crate) preview: crate::preview::Preview,
    pub(crate) collapse: Collapse,
    pub(crate) media_w: f32,
    media_w_auto: bool,
    pub(crate) timeline_h: f32,
    pub(crate) timeline_h_auto: bool,
    window_height: f32,
    pub(crate) settings: Settings,
    pub(crate) perf: Perf,
    pub(crate) timeline: crate::timeline::TimelineState,
    pub(crate) project_menu_open: bool,
    /// The export dialog is open.
    pub export_open: bool,
    pub(crate) cheatsheet_open: bool,
    pub(crate) open_select: Option<&'static str>,
    /// Command palette state.
    pub palette: Palette,
    pub(crate) toasts: Toasts,
    pub(crate) commands: Vec<Command<App>>,
    pub(crate) recording: bool,
    pub(crate) media_library: MediaLibrary,
    pub(crate) media_engine: Arc<MediaEngine>,
    pub(crate) inspector_ui: inspector::InspectorUi,
    pub(crate) project_menu_state: ProjectMenu,
    /// Export dialog state.
    pub export_state: dialogs::export::ExportState,
    pub(crate) captions_state: dialogs::captions::CaptionsState,
    pub(crate) voiceover_state: dialogs::voiceover::VoiceoverState,
    pub(crate) youtube_state: dialogs::youtube::YoutubeState,
    pub(crate) settings_state: dialogs::settings::SettingsState,
    pub(crate) recorder: Recorder,
    pub(crate) hud_bridge: Option<Arc<Mutex<recorder::hud::HudBridge>>>,
    hud_messages: Option<Receiver<recorder::HudMsg>>,
    pub(crate) countdown_bridge: Option<Arc<Mutex<recorder::hud::CountdownBridge>>>,
    countdown_messages: Option<Receiver<recorder::hud::CountdownMsg>>,
    app_wake: Option<Waker>,
    pub(crate) onboarding: recorder::Onboarding,
    pub(crate) recorder_setup_open: bool,
    pub(crate) app_data: PathBuf,
    events_tx: Sender<WorkerEvent>,
    events_rx: Receiver<WorkerEvent>,
    project_commands: Option<Sender<ProjectCommand>>,
    recorder_commands: Option<Sender<recorder::session_worker::RecorderCommand>>,
    recorder_events_rx: Option<Receiver<recorder::session_worker::RecorderEvent>>,
    recorder_events_tx: Sender<recorder::session_worker::RecorderEvent>,
    audio_engine: Option<Box<ezdit_audio::PlaybackEngine>>,
    pub(crate) audio_starting: bool,
    audio_warned: bool,
    autosave: Option<Arc<Autosave>>,
    save_enabled: bool,
    pub(crate) save_label: String,
    last_project_arc: Arc<Project>,
    last_transport_time: f64,
    bundle_path: Arc<Mutex<PathBuf>>,
    export_generation: u64,
    export_cancel: CancelToken,
    export_workers: Vec<std::thread::JoinHandle<()>>,
    captions_generation: u64,
    captions_cancel: Arc<AtomicBool>,
    youtube_generation: u64,
    youtube_cancel: Option<Sender<()>>,
    voiceover_stop: Option<Sender<()>>,
    voiceover_started_at: f64,
    voiceover_clock_tenth: i64,
    pending_voiceover_take: Option<Box<work::VoiceoverTake>>,
    telemetry_by_clip: HashMap<String, Arc<TelemetryTrack>>,
    pending_import_paths: Vec<PathBuf>,
    import_in_flight: bool,
    pending_background_upload: Option<BackgroundType>,
    recorder_media_dir: PathBuf,
    recorder_warnings_seen: usize,
    phone_camera: Option<Arc<ezdit_capture::PhoneCameraServer>>,
    phone_status_rx: Option<std::sync::mpsc::Receiver<ezdit_capture::PhoneCameraStatus>>,
    pub(crate) matte: MatteController,
    matte_frames: Arc<engines::EngineMatteFrames>,
    pub(crate) matte_snapshot: ProjectMattes,
    pub(crate) matte_revision: u64,
    matte_project_epoch: usize,
    matte_dirty: bool,
    matte_error_shown: Option<String>,
    matte_download_generation: u64,
    matte_download_cancel: Option<Arc<AtomicBool>>,
    matte_download_progress: Option<f64>,
    matte_progress_percent_shown: i32,
    waveforms: HashMap<AssetId, Arc<Vec<f64>>>,
    waveform_pending: HashSet<AssetId>,
    waveform_rx: Receiver<(AssetId, Vec<f64>)>,
    waveform_tx: Sender<AssetId>,
    waveform_scanned: Option<Arc<Project>>,
    resize: Resize,
    resize_origin: f32,
    last_clock: f64,
    last_activity_clock: f64,
    idle_trimmed: bool,
}
fn plural_suffix(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}
impl App {
    /// Builds the shell with a clean, empty project and a first preview frame.
    pub fn new() -> Self {
        #[cfg(test)]
        let project = demo_project();
        #[cfg(not(test))]
        let project = ezdit_model::factory::create_empty_project("Untitled project");
        Self::with_project(project)
    }
    fn with_project(project: Project) -> Self {
        let transport = Transport::new(project.duration());
        let surface = NativeSurface::new();
        let app_data = engines::app_data_dir();
        let media_engine = Arc::new(MediaEngine::new(ezdit_media::MediaEngineOptions::default()));
        let mut preview = crate::preview::Preview::new(
            f64::from(project.canvas.width),
            f64::from(project.canvas.height),
        );
        preview.set_media_engine(Arc::clone(&media_engine));
        engines::spawn_bundled_assets_materialisation(Arc::clone(&media_engine), app_data.clone());
        let settings = load_settings(&app_data);
        let save_enabled = settings.0;
        let shell_settings = settings.1;
        let bundle_path = Arc::new(Mutex::new(engines::default_bundle_path(
            &app_data, &project,
        )));
        let autosave = make_autosave(Arc::clone(&bundle_path));
        let (events_tx, events_rx) = channel::<WorkerEvent>();
        let (waveform_tx, waveform_rx) = channel::<(AssetId, Vec<f64>)>();
        let (waveform_req_tx, waveform_req_rx) = channel::<AssetId>();
        {
            let engine = Arc::clone(&media_engine);
            let result_tx = waveform_tx.clone();
            let spawned = std::thread::Builder::new()
                .name("ezdit-waveform".to_owned())
                .spawn(move || {
                    for asset in waveform_req_rx {
                        let peaks = waveform_peaks_for_asset(&engine, &asset);
                        if result_tx.send((asset, peaks)).is_err() {
                            break;
                        }
                    }
                });
            if let Err(error) = spawned {
                tracing::warn!(%error, "waveform worker could not start");
            }
        }
        let (recorder_events_tx, recorder_events_rx) = channel();
        let recorder = Recorder::default();
        let onboarding = recorder::Onboarding::for_platform(recorder.platform);
        let store = Store::new(project);
        let project_arc = store.project_arc();
        let mut export_state = dialogs::export::ExportState::new(
            &project_arc.name,
            project_arc.duration(),
            dialogs::export::Capabilities::default(),
        );
        export_state.output_dir = app_data.join("exports").display().to_string();
        let matte_frames = Arc::new(engines::EngineMatteFrames::new(Arc::clone(&media_engine)));
        let matte = MatteController::new(crate::flows::matte::resolve_matte_settings(
            &app_data.join("models"),
        ));
        let mut app = Self {
            store,
            transport,
            surface,
            preview,
            collapse: Collapse::default(),
            media_w: metrics::MEDIA_W,
            media_w_auto: true,
            timeline_h: metrics::TIMELINE_H,
            timeline_h_auto: true,
            window_height: 0.0,
            settings: shell_settings,
            perf: Perf::default(),
            timeline: crate::timeline::TimelineState::new(),
            project_menu_open: false,
            export_open: false,
            cheatsheet_open: false,
            open_select: None,
            palette: Palette::new(),
            toasts: Toasts::default(),
            commands: Vec::new(),
            recording: false,
            media_library: {
                let mut library = build_media_library(&project_arc, None);
                library.set_media_engine(Arc::clone(&media_engine));
                library
            },
            media_engine,
            inspector_ui: inspector::InspectorUi::new(),
            project_menu_state: ProjectMenu::default(),
            export_state,
            captions_state: dialogs::captions::CaptionsState::new(None, 0, None),
            voiceover_state: dialogs::voiceover::VoiceoverState::new(),
            youtube_state: dialogs::youtube::YoutubeState::new(),
            settings_state: dialogs::settings::SettingsState::default(),
            recorder,
            hud_bridge: None,
            hud_messages: None,
            countdown_bridge: None,
            countdown_messages: None,
            app_wake: None,
            onboarding,
            recorder_setup_open: false,
            app_data: app_data.clone(),
            events_tx,
            events_rx,
            project_commands: None,
            recorder_commands: None,
            recorder_events_rx: Some(recorder_events_rx),
            recorder_events_tx,
            audio_engine: None,
            audio_starting: false,
            audio_warned: false,
            autosave,
            save_enabled,
            save_label: "Saved locally".to_string(),
            last_project_arc: Arc::clone(&project_arc),
            last_transport_time: 0.0,
            bundle_path,
            export_generation: 0,
            export_cancel: CancelToken::new(),
            export_workers: Vec::new(),
            captions_generation: 0,
            captions_cancel: Arc::new(AtomicBool::new(false)),
            youtube_generation: 0,
            youtube_cancel: None,
            voiceover_stop: None,
            voiceover_started_at: 0.0,
            voiceover_clock_tenth: -1,
            pending_voiceover_take: None,
            telemetry_by_clip: HashMap::new(),
            pending_import_paths: Vec::new(),
            import_in_flight: false,
            pending_background_upload: None,
            recorder_media_dir: app_data.join("recordings"),
            recorder_warnings_seen: 0,
            phone_camera: None,
            phone_status_rx: None,
            matte,
            matte_frames,
            matte_snapshot: ProjectMattes::default(),
            matte_revision: 0,
            matte_project_epoch: 0,
            matte_dirty: true,
            matte_error_shown: None,
            matte_download_generation: 0,
            matte_download_cancel: None,
            matte_download_progress: None,
            matte_progress_percent_shown: -1,
            waveforms: HashMap::new(),
            waveform_pending: HashSet::new(),
            waveform_rx,
            waveform_tx: waveform_req_tx,
            waveform_scanned: None,
            resize: Resize::None,
            resize_origin: 0.0,
            last_clock: 0.0,
            last_activity_clock: 0.0,
            idle_trimmed: false,
        };
        app.timeline_h = crate::timeline::auto_timeline_height(&app, 0.0);
        app.commands = commands();
        app.refresh_captions_summary();
        app.sync_settings_state_from_app();
        if let Err(error) = push_placeholder_frame(&app.surface) {
            tracing::error!(%error, "could not upload the preview placeholder");
            app.toasts.error("Preview unavailable", Some(error), 0.0);
        }
        app
    }
    fn project_duration(&self) -> f64 {
        self.store.project().duration()
    }
    /// Toggles the media panel.
    pub fn toggle_media(&mut self) {
        self.collapse.media = !self.collapse.media;
    }
    /// Toggles the inspector.
    pub fn toggle_inspector(&mut self) {
        self.collapse.inspector = !self.collapse.inspector;
    }
    pub(crate) fn activate_left_tab(&mut self, tab: inspector::LeftTab) {
        self.inspector_ui.close_context();
        if self.inspector_ui.left_tab == tab {
            self.collapse.media = !self.collapse.media;
        } else {
            self.inspector_ui.left_tab = tab;
            self.collapse.media = false;
        }
    }
    pub(crate) fn focus_left_tab(&mut self) {
        use inspector::{ContextPanel, LeftTab};
        let ui = &self.inspector_ui;
        let context = [
            ui.selected_blur.clone().map(ContextPanel::Blur),
            ui.selected_camera_focus
                .clone()
                .map(ContextPanel::CameraFocus),
            ui.selected_zoom.clone().map(ContextPanel::Zoom),
            ui.selected_caption.clone().map(ContextPanel::Caption),
            ui.selected_keystroke.clone().map(ContextPanel::Keystroke),
            self.store.selected_clip().cloned().map(ContextPanel::Clip),
        ]
        .into_iter()
        .flatten()
        .next();
        let Some(context) = context else {
            self.inspector_ui.close_context();
            return;
        };
        self.inspector_ui.left_tab = match &context {
            ContextPanel::Clip(id) => {
                match self.store.project().find_clip(id).map(|clip| clip.kind) {
                    Some(ClipKind::Audio) => LeftTab::Audio,
                    Some(_) => LeftTab::Canvas,
                    None => self.inspector_ui.left_tab,
                }
            }
            ContextPanel::Zoom(_) | ContextPanel::Blur(_) | ContextPanel::CameraFocus(_) => {
                LeftTab::Effects
            }
            ContextPanel::Caption(_) | ContextPanel::Keystroke(_) => LeftTab::Text,
        };
        self.inspector_ui.open_context(context);
        self.collapse.media = false;
    }
    pub(crate) fn responsive_window(&mut self, window_width: f32, window_height: f32) {
        self.window_height = window_height;
        self.responsive_panel_width(window_width);
        self.refit_timeline_height();
    }
    pub(crate) fn refit_timeline_height(&mut self) {
        if !self.timeline_h_auto || self.collapse.timeline {
            return;
        }
        let target = crate::timeline::auto_timeline_height(self, self.window_height);
        if (target - self.timeline_h).abs() > 0.5 {
            self.timeline_h = target;
        }
    }
    pub(crate) fn responsive_panel_width(&mut self, window_width: f32) {
        if !self.media_w_auto {
            return;
        }
        let target = (window_width * 0.25).clamp(metrics::MEDIA_MIN, metrics::MEDIA_W);
        if (target - self.media_w).abs() > 0.5 {
            self.media_w = target;
        }
    }
    pub(crate) fn waveform_peaks(&self, asset: &AssetId) -> Option<Arc<Vec<f64>>> {
        self.waveforms.get(asset).cloned()
    }
    fn request_waveforms(&mut self) {
        let current = self.store.project_arc();
        if self
            .waveform_scanned
            .as_ref()
            .is_some_and(|prev| Arc::ptr_eq(prev, &current))
        {
            return;
        }
        self.waveform_scanned = Some(Arc::clone(&current));
        let project = self.store.project();
        let audio_assets: HashSet<&AssetId> = project
            .assets
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|asset| asset.metadata.has_audio)
            .map(|asset| &asset.id)
            .collect();
        let mut needed: Vec<AssetId> = Vec::new();
        for clip in project.clips() {
            if matches!(clip.kind, ClipKind::Image) {
                continue;
            }
            let Some(media_id) = clip.media_id.as_ref() else {
                continue;
            };
            if audio_assets.contains(media_id)
                && !self.waveforms.contains_key(media_id)
                && !self.waveform_pending.contains(media_id)
                && !needed.contains(media_id)
            {
                needed.push(media_id.clone());
            }
        }
        for asset in needed {
            self.waveform_pending.insert(asset.clone());
            if self.waveform_tx.send(asset.clone()).is_err() {
                tracing::warn!(asset = %asset, "waveform worker is unavailable");
                self.waveform_pending.remove(&asset);
                self.waveforms.insert(asset, Arc::new(Vec::new()));
            }
        }
    }
    fn drain_waveforms(&mut self) -> bool {
        let mut changed = false;
        while let Ok((asset, peaks)) = self.waveform_rx.try_recv() {
            self.waveform_pending.remove(&asset);
            self.waveforms.insert(asset, Arc::new(peaks));
            changed = true;
        }
        changed
    }
    pub(crate) fn preview_fill(&mut self) {
        let time = self.transport.time();
        crate::preview::actions::fill_canvas(&mut self.store, time);
        self.preview.request_render();
    }
    pub(crate) fn preview_center(&mut self) {
        let time = self.transport.time();
        crate::preview::actions::center_canvas(&mut self.store, time);
        self.preview.request_render();
    }
    pub(crate) fn toggle_timeline(&mut self) {
        self.collapse.timeline = !self.collapse.timeline;
    }
    /// Opens the export dialog and probes this machine's encoders.
    pub fn open_export(&mut self) {
        if self.store.project().clips().next().is_none() {
            self.toast_info(
                "Nothing to export",
                "Import or record a clip first, then export.",
            );
            return;
        }
        self.export_open = true;
        self.export_state.duration = self.store.project().duration();
        self.export_state
            .set_has_captions(!self.store.project().captions.is_empty());
        self.export_state.open();
        self.export_generation = self.export_generation.wrapping_add(1);
        let generation = self.export_generation;
        let (width, height) = self.export_state.size();
        let options = ezdit_export::CapabilityOptions {
            width: Some(width),
            height: Some(height),
            fps: Some(f64::from(self.export_state.preset.fps())),
            format: Some(ezdit_export::ExportFormat::Mp4),
            quality: Some(export_quality(self.export_state.quality)),
            ..Default::default()
        };
        let worker = work::spawn_export_probe(self.events_tx.clone(), generation, options);
        self.track_export_worker(worker);
    }
    pub(crate) fn open_cheatsheet(&mut self) {
        self.cheatsheet_open = true;
    }
    pub(crate) fn open_captions_dialog(&mut self) {
        self.refresh_captions_summary();
        self.captions_state.open();
        work::spawn_captions_hex_status(self.events_tx.clone());
    }
    pub(crate) fn open_voiceover(&mut self) {
        self.voiceover_state.open();
    }
    pub(crate) fn open_youtube_dialog(&mut self) {
        self.collapse.media = false;
        match self.youtube_state.phase {
            dialogs::youtube::Phase::Downloading => {
                self.toast_info(
                    "Download already in progress",
                    "Cancel the download in the corner card before starting another.",
                );
            }
            dialogs::youtube::Phase::Error => self.youtube_state.open = true,
            _ => self.youtube_state.open(),
        }
    }
    fn cancel_youtube_download(&mut self) {
        if let Some(cancel) = self.youtube_cancel.take() {
            let _ = cancel.send(());
        }
        self.youtube_generation = self.youtube_generation.wrapping_add(1);
    }
    pub(crate) fn open_settings_dialog(&mut self) {
        self.sync_settings_state_from_app();
        self.settings_state.open();
    }
    fn refresh_captions_summary(&mut self) {
        let project = self.store.project();
        let summary = crate::flows::captions::audible_span(project).map(|(start, end)| {
            dialogs::captions::AudioSummary {
                clips: ezdit_audio::plan_mixdown(project).segments.len(),
                duration: (end - start).max(0.0),
            }
        });
        self.captions_state.summary = summary;
        self.captions_state.existing = project.captions.len();
    }
    fn sync_settings_state_from_app(&mut self) {
        self.copy_settings(true);
    }
    fn apply_settings_preferences(&mut self) {
        self.copy_settings(false);
        let preferences = self.settings_state.preferences;
        persist_settings(&self.app_data, &preferences);
    }
    fn copy_settings(&mut self, to_dialog: bool) {
        let preferences = &mut self.settings_state.preferences;
        if to_dialog {
            preferences.autosave = self.save_enabled;
            preferences.safe_margins = self.settings.safe_margins;
            preferences.motion_blur = self.settings.motion_blur;
            preferences.burn_captions = self.settings.burn_captions;
            preferences.quality = self.settings.quality;
        } else {
            self.save_enabled = preferences.autosave;
            self.settings.safe_margins = preferences.safe_margins;
            self.settings.motion_blur = preferences.motion_blur;
            self.settings.burn_captions = preferences.burn_captions;
            self.settings.quality = preferences.quality;
        }
    }
    pub(crate) fn toggle_project_menu(&mut self) {
        if self.project_menu_state.open {
            self.project_menu_state.close();
            self.project_menu_open = false;
            return;
        }
        self.ensure_project_worker();
        let current_id = self.store.project().id.clone();
        let mut recent = self.project_menu_state.recent.clone();
        if !recent.iter().any(|entry| entry.id == current_id) {
            recent.insert(
                0,
                ProjectSummary {
                    id: current_id.clone(),
                    name: self.store.project().name.clone(),
                    path: self.bundle_path(),
                    updated_at: self.store.project().updated_at.clone(),
                },
            );
        }
        self.project_menu_state.open_with(recent, Some(current_id));
        self.project_menu_open = true;
    }
    fn bundle_path(&self) -> PathBuf {
        self.bundle_path
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
    fn set_bundle_path(&self, path: PathBuf) {
        if let Ok(mut guard) = self.bundle_path.lock() {
            *guard = path;
        }
    }
    fn ensure_project_worker(&mut self) {
        if self.project_commands.is_some() {
            return;
        }
        let sender = work::spawn_project_worker(
            self.app_data.clone(),
            engines::projects_root(&self.app_data),
            self.events_tx.clone(),
        );
        let _ = sender.send(ProjectCommand::Ensure(Box::new(
            self.store.project().clone(),
        )));
        self.project_commands = Some(sender);
    }
    fn send_project_command(&mut self, command: ProjectCommand) {
        self.ensure_project_worker();
        if let Some(sender) = &self.project_commands {
            let _ = sender.send(command);
        }
    }
    pub(crate) fn open_recorder_setup(&mut self) {
        self.recorder_setup_open = true;
        self.onboarding = recorder::Onboarding::for_platform(self.recorder.platform);
        if self.recorder.phone_selected() {
            self.ensure_phone_camera();
        }
        self.ensure_recorder_worker();
        self.send_recorder(recorder::session_worker::RecorderCommand::RefreshSources);
    }
    fn ensure_recorder_worker(&mut self) {
        if self.recorder_commands.is_some() {
            return;
        }
        let Some(events_rx) = self.recorder_events_rx.take() else {
            return;
        };
        let (commands_tx, commands_rx) = channel();
        let events_tx = self.recorder_events_tx.clone();
        let wake = self.app_wake.clone();
        if std::thread::Builder::new()
            .name("ezdit-recorder".to_owned())
            .spawn(move || recorder::session_worker::run(commands_rx, events_tx, wake))
            .is_err()
        {
            self.toasts.error(
                "Recorder unavailable",
                Some("The recording thread could not start.".to_string()),
                self.last_clock,
            );
            self.recorder_events_rx = Some(events_rx);
            return;
        }
        self.recorder_commands = Some(commands_tx);
        self.recorder_events_rx = Some(events_rx);
    }
    fn send_recorder(&mut self, command: recorder::session_worker::RecorderCommand) {
        self.ensure_recorder_worker();
        if let Some(sender) = &self.recorder_commands {
            let _ = sender.send(command);
        }
    }
    fn ensure_phone_camera(&mut self) {
        if self.phone_camera.is_none() {
            let cert_dir = self.app_data.join("phone-camera");
            match ezdit_capture::PhoneCameraServer::start(cert_dir) {
                Ok(server) => {
                    self.phone_status_rx = Some(server.subscribe());
                    if let Some(wake) = self.app_wake.clone() {
                        server.set_wake_callback(move || {
                            wake();
                        });
                    }
                    self.phone_camera = Some(server);
                }
                Err(error) => {
                    self.recorder.apply(recorder::Msg::Error(error.to_string()));
                    self.toasts.error(
                        "Phone unavailable",
                        Some(error.to_string()),
                        self.last_clock,
                    );
                    return;
                }
            }
        }
        // One shared phone server for camera and/or microphone: advertise the mode the
        // current picks imply so the QR payload and phone page request the right sources.
        if let Some(server) = &self.phone_camera {
            server.set_mode(self.recorder.phone_mode());
        }
        self.drain_phone_status();
    }
    fn stop_phone_camera(&mut self) {
        self.phone_status_rx = None;
        if let Some(server) = self.phone_camera.take() {
            server.stop();
        }
        if self.recorder.phone_camera.is_some() {
            self.recorder.apply(recorder::Msg::SetPhoneCamera(None));
        }
    }
    fn drain_phone_status(&mut self) -> bool {
        let Some(rx) = self.phone_status_rx.take() else {
            return false;
        };
        let mut latest: Option<ezdit_capture::PhoneCameraStatus> = None;
        while let Ok(status) = rx.try_recv() {
            latest = Some(status);
        }
        self.phone_status_rx = Some(rx);
        let Some(status) = latest else {
            return false;
        };
        let url = status.url.clone().unwrap_or_default();
        let unchanged = self.recorder.phone_camera.as_ref().is_some_and(|ui| {
            ui.url == url
                && ui.status.connected == status.connected
                && ui.status.width == status.width
                && ui.status.height == status.height
                && (ui.status.fps.round() - status.fps.round()).abs() < f64::EPSILON
                && ui.status.running == status.running
                && ui.status.mode == status.mode
                && ui.status.mic_connected == status.mic_connected
                && (ui.status.mic_level * 10.0).round() == (status.mic_level * 10.0).round()
                && ui.status.audio_sample_rate == status.audio_sample_rate
        });
        if unchanged {
            return false;
        }
        let ui = match &self.recorder.phone_camera {
            Some(old) if old.url == url => recorder::PhoneCameraUi {
                url: url.clone(),
                status,
                qr: old.qr.clone(),
            },
            _ => recorder::PhoneCameraUi::new(url, status),
        };
        self.recorder.apply(recorder::Msg::SetPhoneCamera(Some(ui)));
        true
    }
    pub(crate) fn handle_recorder_msg(&mut self, msg: recorder::Msg) {
        use recorder::session_worker::RecorderCommand;
        match &msg {
            recorder::Msg::SetCamera(_) => {
                self.recorder.apply(msg);
                if self.recorder.phone_selected() {
                    self.ensure_phone_camera();
                } else {
                    self.stop_phone_camera();
                }
            }
            recorder::Msg::SetMicrophone(_) => {
                self.recorder.apply(msg);
                if self.recorder.phone_selected() {
                    self.ensure_phone_camera();
                } else {
                    self.stop_phone_camera();
                }
            }
            recorder::Msg::Start => {
                self.recorder.apply(msg);
                self.recorder_setup_open = false;
                let options = self.recorder.recording_options();
                let media_dir = self.bundle_media_dir();
                self.recorder_media_dir = media_dir.clone();
                let phone_camera = if self.recorder.phone_selected() {
                    self.ensure_phone_camera();
                    self.phone_camera.clone()
                } else {
                    None
                };
                self.send_recorder(RecorderCommand::Start {
                    options: Box::new(options),
                    media_dir,
                    phone_camera,
                });
                self.recording = true;
            }
            recorder::Msg::TogglePause => {
                self.recorder.apply(msg);
                self.send_recorder(RecorderCommand::TogglePause);
            }
            recorder::Msg::Stop => {
                self.recorder.apply(msg);
                self.send_recorder(RecorderCommand::Stop);
            }
            recorder::Msg::Cancel => {
                self.recorder.apply(msg);
                self.recorder_setup_open = false;
                self.recording = false;
                self.stop_phone_camera();
                self.send_recorder(RecorderCommand::Cancel);
            }
            recorder::Msg::RefreshSources => {
                self.recorder.apply(msg);
                self.send_recorder(RecorderCommand::RefreshSources);
            }
            _ => self.recorder.apply(msg),
        }
    }
    fn bundle_media_dir(&self) -> PathBuf {
        let bundle = self.bundle_path();
        if bundle.as_os_str().is_empty() {
            self.app_data.join("recordings")
        } else {
            bundle.join("media")
        }
    }
    pub(crate) fn presentation_time(&self) -> f64 {
        match &self.audio_engine {
            Some(engine)
                if !self.timeline.is_scrubbing()
                    && self.transport.is_playing()
                    && engine.clock().is_running() =>
            {
                ezdit_audio::presentation_time(
                    engine.clock(),
                    &self.transport,
                    self.last_transport_time,
                )
            }
            _ => self.transport.time(),
        }
    }
    pub(crate) fn toggle_play(&mut self) {
        self.transport.toggle();
        if self.transport.is_playing() {
            self.start_playback();
        } else {
            self.pause_audio();
        }
    }
    fn start_playback(&mut self) {
        self.timeline.auto_follow_playhead = true;
        if let Some(engine) = &self.audio_engine {
            engine.set_project(self.store.project_arc());
            engine.seek(self.transport.time());
            engine.play();
        } else if !self.audio_starting {
            self.audio_starting = true;
            work::spawn_audio_engine(self.events_tx.clone(), Arc::clone(&self.media_engine));
        }
    }
    fn pause_audio(&mut self) {
        if let Some(engine) = &self.audio_engine {
            engine.pause();
        }
    }
    /// Pauses the audio engine while a playhead scrub drag owns the playhead.
    /// The transport itself is paused by `TimelineState::begin_scrub`.
    pub(crate) fn pause_audio_for_scrub(&mut self) {
        self.pause_audio();
    }
    /// Seeks cleanly to the final scrubbed time and resumes playback after a
    /// scrub that started while playing.
    pub(crate) fn resume_playback_after_scrub(&mut self, time: f64) {
        self.transport.seek(time);
        self.transport.play();
        self.start_playback();
    }
    pub(crate) fn save_now(&mut self) {
        let Some(autosave) = self.autosave.clone() else {
            self.toast_info("Saved locally", "Autosave is on.");
            return;
        };
        let events = self.events_tx.clone();
        if std::thread::Builder::new()
            .name("ezdit-save-flush".to_owned())
            .spawn(move || {
                let result = autosave.flush().map_err(|error| error.to_string());
                let _ = events.send(WorkerEvent::SaveFlushed(result));
            })
            .is_err()
        {
            self.toasts.error(
                "Save failed",
                Some("The save thread could not start.".to_string()),
                self.last_clock,
            );
        }
    }
    pub(crate) fn undo(&mut self) {
        if !self.store.undo() {
            self.toast_info("Nothing to undo", "");
        }
    }
    pub(crate) fn redo(&mut self) {
        if !self.store.redo() {
            self.toast_info("Nothing to redo", "");
        }
    }
    pub(crate) fn import_media(&mut self) {
        self.collapse.media = false;
        self.media_library.request_import();
    }
    pub(crate) fn queue_import_paths(&mut self, paths: Vec<PathBuf>) {
        self.collapse.media = false;
        self.media_library.set_dragging(false);
        self.pending_import_paths.extend(paths);
    }
    pub(crate) fn toast_info(&mut self, title: impl Into<String>, body: impl Into<String>) {
        let now = self.last_clock;
        let body = body.into();
        self.toasts
            .info(title, (!body.is_empty()).then_some(body), now);
    }
    pub(crate) fn toast_error(&mut self, title: impl Into<String>, body: impl Into<String>) {
        let now = self.last_clock;
        self.toasts.error(title, Some(body.into()), now);
    }
    fn toast_matte_error(&mut self, message: &str) -> bool {
        if self.matte_error_shown.as_deref() == Some(message) {
            return false;
        }
        tracing::warn!(%message, "background blur unavailable");
        self.matte_error_shown = Some(message.to_owned());
        self.toasts
            .error("Background blur", Some(message.to_owned()), self.last_clock);
        true
    }
    fn refresh_matte_snapshot(&mut self) {
        self.matte_snapshot = self.matte.source();
        self.matte_revision = self.matte_revision.wrapping_add(1);
        self.preview
            .set_matte_source(Some(self.matte_snapshot.clone()));
        self.preview.request_render();
    }
    fn sync_mattes(&mut self) -> bool {
        let mut changed = false;
        let project = self.store.project_arc();
        let epoch = Arc::as_ptr(&project) as usize;
        if self.matte_dirty || epoch != self.matte_project_epoch {
            self.matte_dirty = false;
            self.matte_project_epoch = epoch;
            let frames: Arc<dyn MatteFrameSource> = self.matte_frames.clone();
            let plan = self.matte.reconcile(&project, frames.clone());
            if !plan.dropped.is_empty() {
                self.refresh_matte_snapshot();
                changed = true;
            }
            changed |= self.toast_matte_error_if_new();
            // Only prewarm when at least one clip actually wants a matte
            // (blur enabled); otherwise skip the decode work entirely.
            if project.clips().any(crate::flows::matte::needs_matte) {
                self.matte.prewarm(&project, frames);
            }
        }
        for event in self.matte.poll() {
            match event {
                MatteEvent::Ready(_) => {
                    self.matte_error_shown = None;
                    self.refresh_matte_snapshot();
                    changed = true;
                }
                MatteEvent::Failed { message, .. } => changed |= self.toast_matte_error(&message),
                MatteEvent::Progress(progress) => {
                    let percent = (progress.progress * 100.0).round() as i32;
                    if percent != self.matte_progress_percent_shown {
                        self.matte_progress_percent_shown = percent;
                        changed = true;
                    }
                }
            }
        }
        changed |= self.toast_matte_error_if_new();
        changed
    }
    fn toast_matte_error_if_new(&mut self) -> bool {
        let is_new = self
            .matte
            .last_error()
            .is_some_and(|error| self.matte_error_shown.as_deref() != Some(error));
        if is_new {
            let error = self.matte.last_error().unwrap_or_default().to_owned();
            self.toast_matte_error(&error)
        } else {
            false
        }
    }
    fn place_media(
        &mut self,
        items: Vec<(ProjectAsset, ezdit_editor::placement::PlacementAsset)>,
        label: &'static str,
    ) -> usize {
        if items.is_empty() {
            return 0;
        }
        let mut next = (*self.store.project_arc()).clone();
        let assets = next.assets.get_or_insert_with(Vec::new);
        for (project_asset, _) in &items {
            if let Some(existing) = assets.iter_mut().find(|entry| entry.id == project_asset.id) {
                *existing = project_asset.clone();
            } else {
                assets.push(project_asset.clone());
            }
        }
        let placements: Vec<ezdit_editor::placement::PlacementAsset> =
            items.into_iter().map(|(_, placement)| placement).collect();
        let at = self.transport.time();
        let placed = ezdit_editor::placement::insert_media_assets(
            &next,
            &placements,
            &ezdit_editor::placement::PlacementOptions {
                at,
                canvas: next.canvas,
                track_id: None,
            },
        );
        let count = placed.clips.len();
        self.store.replace(label, Arc::new(placed.project));
        if let Some(first) = placed.clips.first() {
            self.store.select_clip(Some(first.clip_id.clone()));
        }
        let first_frames: Vec<(AssetId, f64)> = placed
            .clips
            .iter()
            .filter_map(|placed_clip| {
                let clip = self.store.project().find_clip(&placed_clip.clip_id)?;
                if !matches!(
                    clip.kind,
                    ClipKind::Screen | ClipKind::Video | ClipKind::Webcam
                ) {
                    return None;
                }
                clip.media_id
                    .as_ref()
                    .map(|media_id| (media_id.clone(), clip.source_in))
            })
            .collect();
        for (media_id, source_in) in &first_frames {
            let _ = self.media_engine.preview_frame(media_id, *source_in);
        }
        count
    }
    pub(crate) fn insert_selected_media_asset(&mut self) {
        let Some(selected) = self.media_library.selected_asset().cloned() else {
            self.toast_info("Nothing selected", "Pick a media file first.");
            return;
        };
        let project = self.store.project();
        if let Some(clip_id) =
            ezdit_editor::placement::find_clip_id_for_media(project, &selected.id)
        {
            self.store.select_clip(Some(clip_id));
            self.toast_info("Already on the timeline", "That media is already placed.");
            return;
        }
        let assets = project.assets.as_deref().unwrap_or_default();
        let Some(project_asset) = assets.iter().find(|a| a.id == selected.id).cloned() else {
            self.toast_error(
                "Could not insert",
                "That media is not part of this project anymore.",
            );
            return;
        };
        let placement = placement_for_asset(&selected, &project_asset);
        let name = selected.name.clone();
        let placed = self.place_media(vec![(project_asset, placement)], "Insert media");
        if placed > 0 {
            self.toast_info("Inserted", format!("{name} is on the timeline."));
        } else {
            self.toast_error("Could not insert", "There was no room for that clip.");
        }
    }
    fn apply_loaded_project(&mut self, project: Project, summary: Option<ProjectSummary>) {
        let bundle_root = summary
            .as_ref()
            .map(|e| e.path.clone())
            .unwrap_or_else(|| self.bundle_path());
        if let Some(entry) = &summary {
            self.set_bundle_path(entry.path.clone());
        }
        let name = project.name.clone();
        self.media_library = build_media_library(&project, Some(&bundle_root));
        self.media_library
            .set_media_engine(Arc::clone(&self.media_engine));
        self.telemetry_by_clip.clear();
        self.waveforms.clear();
        self.waveform_pending.clear();
        self.waveform_scanned = None;
        self.store.load_project(project);
        self.transport.set_duration(self.store.project().duration());
        self.transport.seek(0.0);
        self.last_transport_time = 0.0;
        self.preview
            .set_media_engine(Arc::clone(&self.media_engine));
        self.refresh_captions_summary();
        let removed =
            engines::release_stale_project_assets(&self.media_engine, self.store.project());
        if !removed.is_empty() {
            tracing::info!(
                removed = removed.len(),
                "released stale media assets on project switch"
            );
        }
        self.register_project_assets();
        self.toast_info("Opened project", name);
    }
    fn register_project_assets(&mut self) {
        let bundle = self.bundle_path();
        let assets = self.store.project().assets.as_deref().unwrap_or_default();
        let mut to_register = Vec::new();
        for asset in assets {
            let path = asset
                .abs_path
                .as_deref()
                .map(PathBuf::from)
                .or_else(|| asset.rel_path.as_deref().map(|rel| bundle.join(rel)));
            if let Some(path) = path
                && path.is_file()
            {
                to_register.push((asset.id.clone(), path, asset.metadata.clone()));
            }
        }
        if !to_register.is_empty() {
            work::spawn_register_assets(
                self.events_tx.clone(),
                Arc::clone(&self.media_engine),
                to_register,
            );
        }
    }
    fn track_export_worker(&mut self, worker: Option<std::thread::JoinHandle<()>>) {
        self.export_workers.retain(|worker| !worker.is_finished());
        if let Some(worker) = worker {
            self.export_workers.push(worker);
        }
    }
    fn start_export(&mut self) {
        self.export_generation = self.export_generation.wrapping_add(1);
        let generation = self.export_generation;
        let (width, height) = self.export_state.size();
        let filename = self.export_state.filename.text.trim().to_owned();
        let filename = if filename.is_empty() {
            dialogs::export::default_filename(&self.store.project().name)
        } else {
            filename
        };
        let format = [
            ezdit_export::ExportFormat::Mp4,
            ezdit_export::ExportFormat::Gif,
        ][self.export_state.is_gif() as usize];
        let settings = ezdit_export::ExportSettings {
            width: Some(width),
            height: Some(height),
            fps: Some(f64::from(self.export_state.preset.fps())),
            format: Some(format),
            quality: Some(export_quality(self.export_state.quality)),
            hardware_acceleration: Some(ezdit_export::ExportHardwarePreference::Auto),
            filename: Some(filename.clone()),
            target: Some(ezdit_export::ExportTarget::File {
                path: PathBuf::from(self.export_state.output_path()),
            }),
            export_captions: Some(self.export_state.wants_subtitles()),
            ..Default::default()
        };
        let worker = work::spawn_export(
            self.events_tx.clone(),
            generation,
            Arc::clone(&self.media_engine),
            self.store.project_arc(),
            settings,
            self.export_cancel.clone(),
            self.app_data.join("models"),
        );
        self.track_export_worker(worker);
    }
    fn confirm_voiceover(&mut self) {
        let Some(take) = self.pending_voiceover_take.take() else {
            self.toast_error(
                "No take yet",
                "Record a take first, then choose Use voiceover.",
            );
            return;
        };
        let name = self.voiceover_state.take_name();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let asset_id = AssetId::from(format!("voiceover-{stamp}"));
        let metadata = AssetMetadata {
            kind: MediaKind::Audio,
            duration: take.duration,
            audio_codec: Some("pcm_f32le".to_owned()),
            has_video: false,
            has_audio: true,
            sample_rate: Some(take.sample_rate),
            channels: Some(u32::from(take.channels)),
            file_size: take.bytes,
            ..AssetMetadata::image(0, 0, "audio/wav")
        };
        let project_asset = ProjectAsset {
            id: asset_id.clone(),
            name: format!("{name}.wav"),
            rel_path: None,
            abs_path: Some(take.path.to_string_lossy().into_owned()),
            fingerprint: ezdit_storage::fingerprint_file(&take.path).unwrap_or_default(),
            metadata: metadata.clone(),
            extra: Default::default(),
        };
        let bin = media::BinAsset {
            source: media::AssetSource::Voiceover,
            ..media::BinAsset::from_project_asset(&project_asset, Some(take.path.clone()))
        };
        let placement = ezdit_editor::placement::PlacementAsset {
            start_offset: 0.0,
            id: asset_id.clone(),
            name: name.clone(),
            kind: MediaKind::Audio,
            clip_kind: Some(ClipKind::Audio),
            duration: (take.duration > 0.0).then_some(take.duration),
            width: None,
            height: None,
            volume: Some(ezdit_editor::placement::VOICE_VOLUME),
        };
        self.media_library.assets.retain(|asset| asset.id != bin.id);
        self.media_library.assets.push(bin);
        self.media_library.status = media::LibraryStatus::Ready;
        work::spawn_register_assets(
            self.events_tx.clone(),
            Arc::clone(&self.media_engine),
            vec![(asset_id, take.path.clone(), metadata)],
        );
        let placed = self.place_media(vec![(project_asset, placement)], "Add voiceover");
        self.voiceover_state.open = false;
        if placed > 0 {
            self.toasts
                .success("Voiceover added", Some(name), self.last_clock);
        } else {
            self.toast_error(
                "Could not add voiceover",
                "There was no room for that clip.",
            );
        }
    }
    fn handle_worker_event(&mut self, event: WorkerEvent) {
        let stale = match &event {
            WorkerEvent::YoutubeProgress { generation, .. }
            | WorkerEvent::YoutubeDone { generation }
            | WorkerEvent::YoutubeFailed { generation, .. } => {
                *generation != self.youtube_generation
            }
            WorkerEvent::ExportCapabilitiesReady { generation, .. }
            | WorkerEvent::ExportProgress { generation, .. }
            | WorkerEvent::ExportDone { generation, .. }
            | WorkerEvent::ExportFailed { generation, .. } => *generation != self.export_generation,
            WorkerEvent::CaptionsProgress { generation, .. }
            | WorkerEvent::CaptionsDone { generation, .. }
            | WorkerEvent::CaptionsFailed { generation, .. } => {
                *generation != self.captions_generation
            }
            WorkerEvent::MatteModelProgress { generation, .. }
            | WorkerEvent::MatteModelDone { generation, .. }
            | WorkerEvent::MatteModelFailed { generation, .. } => {
                *generation != self.matte_download_generation
            }
            _ => false,
        };
        if stale {
            return;
        }
        match event {
            WorkerEvent::Imported {
                imported,
                skipped,
                error,
            } => {
                self.import_in_flight = false;
                let background_upload = self.pending_background_upload.take();
                let mut items = Vec::new();
                for media in &imported {
                    self.media_library
                        .assets
                        .retain(|asset| asset.id != media.bin.id);
                    self.media_library.assets.push(media.bin.clone());
                    items.push((
                        media.project_asset.clone(),
                        placement_for_asset(&media.bin, &media.project_asset),
                    ));
                }
                self.media_library.status = if self.media_library.assets.is_empty() {
                    media::LibraryStatus::Empty
                } else {
                    media::LibraryStatus::Ready
                };
                if let Some(first) = imported.first() {
                    self.media_library.select(Some(first.bin.id.clone()));
                }
                let placed = if let Some(kind) = background_upload {
                    let expected = [MediaKind::Image, MediaKind::Video]
                        [(kind == BackgroundType::Video) as usize];
                    if let Some(media) = imported.iter().find(|media| media.bin.kind == expected) {
                        let asset_id = media.bin.id.clone();
                        let url = media
                            .project_asset
                            .abs_path
                            .clone()
                            .or_else(|| media.project_asset.rel_path.clone());
                        let duration = media.project_asset.metadata.duration;
                        let project_asset = media.project_asset.clone();
                        let name = media.bin.name.clone();
                        inspector::Host::edit_project(self, "Background media", move |project| {
                            let assets = project.assets.get_or_insert_with(Vec::new);
                            if let Some(existing) =
                                assets.iter_mut().find(|entry| entry.id == project_asset.id)
                            {
                                *existing = project_asset;
                            } else {
                                assets.push(project_asset);
                            }
                            project.background.kind = kind;
                            project.background.asset_id = Some(asset_id);
                            if url.is_some() {
                                project.background.url = url;
                            }
                            project.background.duration = (duration > 0.0).then_some(duration);
                            true
                        });
                        self.toasts
                            .success("Background updated", Some(name), self.last_clock);
                    }
                    0
                } else {
                    self.place_media(items, "Import media")
                };
                if placed > 0 {
                    let body = format!("{placed} clip{} on the timeline.", plural_suffix(placed));
                    self.toasts
                        .success("Media imported", Some(body), self.last_clock);
                }
                if skipped > 0 {
                    let body = format!(
                        "{skipped} unsupported file{} skipped.",
                        plural_suffix(skipped)
                    );
                    self.toasts
                        .warning("Some files skipped", Some(body), self.last_clock);
                }
                if let Some(error) = error {
                    self.toast_error("Import failed", error);
                }
            }
            WorkerEvent::YoutubeProgress {
                ratio,
                message,
                stage,
                speed_bps,
                eta_seconds,
                downloaded_bytes,
                total_bytes,
                ..
            } => {
                self.youtube_state
                    .tick_progress(&dialogs::youtube::ProgressUpdate {
                        ratio,
                        stage,
                        message,
                        speed_bps,
                        eta_seconds,
                        downloaded_bytes,
                        total_bytes,
                    });
            }
            WorkerEvent::YoutubeDone { generation: _ } => {
                self.youtube_state.complete();
                self.youtube_state.open = false;
                self.youtube_cancel = None;
            }
            WorkerEvent::YoutubeFailed {
                generation: _,
                message,
            } => {
                self.youtube_state.fail(message.clone());
                self.youtube_cancel = None;
                self.toast_error("YouTube import failed", message);
            }
            WorkerEvent::AssetsRegistered(count) => {
                tracing::info!(count, "project media registered with the engine")
            }
            WorkerEvent::ProjectList(list) => {
                let current = list.iter().find(|e| e.id == self.store.project().id);
                if let Some(current) = current {
                    self.set_bundle_path(current.path.clone());
                }
                let current = self.project_menu_state.current.clone();
                self.project_menu_state.set_recent(list, current);
            }
            WorkerEvent::ProjectLoaded { project, summary } => {
                self.apply_loaded_project(*project, summary);
                self.send_project_command(ProjectCommand::List);
            }
            WorkerEvent::ProjectRenamed(summary) => {
                let is_current = summary.id == self.store.project().id;
                let name = summary.name.clone();
                self.project_menu_state.renamed(summary);
                if is_current {
                    self.store.execute(
                        "Rename project",
                        Box::new(move |project| {
                            if project.name == name {
                                return false;
                            }
                            project.name = name;
                            true
                        }),
                    );
                }
            }
            WorkerEvent::ProjectDeleted(id) => {
                self.project_menu_state.deleted(&id);
                if id == self.store.project().id {
                    let next = self.project_menu_state.recent.first().map(|e| e.id.clone());
                    let action =
                        next.map_or(projects::ProjectAction::New, projects::ProjectAction::Open);
                    self.send_project_command(ProjectCommand::Action(action));
                }
            }
            WorkerEvent::ProjectError(message) => {
                self.project_menu_state.error = Some(message.clone());
                self.project_menu_state.busy = false;
                self.toast_error("Project", message);
            }
            WorkerEvent::ExportCapabilitiesReady { capabilities, .. } => {
                self.export_state.capabilities = capabilities;
                if !capabilities.supports(self.export_state.codec) {
                    self.export_state.codec = capabilities.preferred();
                }
            }
            WorkerEvent::ExportProgress {
                ratio,
                eta,
                done,
                total,
                fps,
                phase,
                ..
            } => {
                self.export_state.apply(dialogs::export::Msg::Tick {
                    ratio,
                    eta,
                    done,
                    total,
                    fps,
                    stage: phase.map(export_stage),
                });
            }
            WorkerEvent::ExportDone { summary, .. } => {
                let filename = summary.filename.clone();
                self.export_state
                    .apply(dialogs::export::Msg::Complete(summary));
                self.toasts
                    .success("Export complete", Some(filename), self.last_clock);
            }
            WorkerEvent::ExportFailed { message, .. } => {
                if self.export_state.phase != dialogs::export::Phase::Exporting {
                    return;
                }
                self.export_state
                    .apply(dialogs::export::Msg::Fail(message.clone()));
                self.toast_error("Export failed", message);
            }
            WorkerEvent::ExportDirChosen(Some(dir)) => {
                self.export_state.output_dir = dir.display().to_string()
            }
            WorkerEvent::ExportDirChosen(None) => {}
            WorkerEvent::CaptionsHexStatus(status) => self.captions_state.status = Some(status),
            WorkerEvent::CaptionsProgress { ratio, message, .. } => {
                self.captions_state.tick(ratio, message)
            }
            WorkerEvent::CaptionsDone { generated, .. } => {
                let count = generated.captions.len();
                let words = generated.words();
                let duration = generated.duration;
                let language = generated
                    .transcript
                    .language
                    .clone()
                    .unwrap_or_else(|| "auto".to_owned());
                crate::flows::captions::apply_to_store(&mut self.store, generated.captions.clone());
                self.captions_state.complete(dialogs::captions::Result {
                    count,
                    words,
                    duration,
                    language,
                    warnings: Vec::new(),
                });
                self.refresh_captions_summary();
                let body = format!("{count} caption{} added.", plural_suffix(count));
                self.toasts
                    .success("Captions ready", Some(body), self.last_clock);
            }
            WorkerEvent::CaptionsFailed { message, .. } => {
                self.captions_state.fail(message.clone());
                self.captions_state.status = None;
                work::spawn_captions_hex_status(self.events_tx.clone());
                self.toast_error("Captions failed", message);
            }
            WorkerEvent::VoiceoverStarted => {
                self.voiceover_started_at = self.last_clock;
                self.voiceover_clock_tenth = -1;
                if self.voiceover_state.phase != dialogs::voiceover::Phase::Recording {
                    self.voiceover_state.recording();
                }
            }
            WorkerEvent::VoiceoverStopped(take) => {
                self.voiceover_stop = None;
                if self.voiceover_state.open {
                    self.voiceover_state.stop();
                    self.voiceover_state.take = Some(dialogs::voiceover::Take {
                        duration: take.duration,
                        bytes: take.bytes,
                    });
                    self.pending_voiceover_take = Some(take);
                }
            }
            WorkerEvent::VoiceoverFailed(message) => {
                self.voiceover_stop = None;
                self.voiceover_state.mic_error(message.clone());
                self.toast_error("Voiceover", message);
            }
            WorkerEvent::SaveFlushed(Ok(())) => self.toast_info("Saved locally", ""),
            WorkerEvent::SaveFlushed(Err(message)) => self.toast_error("Save failed", message),
            WorkerEvent::MatteModelProgress { ratio, .. } => {
                self.matte_download_progress = Some(ratio)
            }
            WorkerEvent::MatteModelDone { bytes, .. } => {
                self.matte_download_cancel = None;
                self.matte_download_progress = None;
                self.matte = MatteController::new(crate::flows::matte::resolve_matte_settings(
                    &self.app_data.join("models"),
                ));
                self.matte_error_shown = None;
                self.matte_dirty = true;
                let body = format!(
                    "Background blur downloaded ({} KB); clips prepare in the background.",
                    bytes.div_ceil(1024)
                );
                self.toasts
                    .success("Webcam model ready", Some(body), self.last_clock);
            }
            WorkerEvent::MatteModelFailed { message, .. } => {
                self.matte_download_cancel = None;
                self.matte_download_progress = None;
                tracing::warn!(%message, "webcam matte model download failed");
                self.toasts.error(
                    "Webcam model download failed",
                    Some(message),
                    self.last_clock,
                );
            }
            WorkerEvent::AudioEngineReady { engine, error } => {
                self.audio_starting = false;
                match engine {
                    Some(engine) => {
                        engine.attach_transport(self.transport.clone());
                        engine.set_project(self.store.project_arc());
                        if self.transport.is_playing() {
                            engine.play();
                        }
                        self.audio_engine = Some(engine);
                    }
                    None => {
                        if !self.audio_warned {
                            self.audio_warned = true;
                            self.toasts
                                .warning("Audio unavailable", error, self.last_clock);
                        }
                    }
                }
            }
        }
    }
    fn handle_recorder_event(&mut self, event: recorder::session_worker::RecorderEvent) {
        use recorder::session_worker::RecorderEvent;
        match event {
            RecorderEvent::Catalog { surfaces, devices } => {
                self.recorder.apply(recorder::Msg::SetSurfaces(surfaces));
                self.recorder.apply(recorder::Msg::SetDevices(devices));
            }
            RecorderEvent::Snapshot(snapshot) => {
                if snapshot.warnings.len() > self.recorder_warnings_seen {
                    if let Some(warning) = snapshot.warnings.last() {
                        self.toasts
                            .warning("Recording", Some(warning.clone()), self.last_clock);
                    }
                    self.recorder_warnings_seen = snapshot.warnings.len();
                }
                let previous_phase = self.recorder.phase;
                let previous_countdown = self.recorder.countdown;
                self.recorder.apply(recorder::Msg::SetPhase(snapshot.phase));
                self.recorder.apply(recorder::Msg::Tick {
                    elapsed: snapshot.elapsed,
                    countdown: snapshot.countdown,
                });
                let cue = recorder::sfx::cue_for_transition(
                    previous_phase,
                    previous_countdown,
                    self.recorder.phase,
                    self.recorder.countdown,
                );
                use recorder::sfx::CountdownCue;
                match cue {
                    CountdownCue::Tick => recorder::sfx::play_tick(),
                    CountdownCue::Go => recorder::sfx::play_go(),
                    CountdownCue::None => {}
                }
                self.recording = self.recorder.is_active();
            }
            RecorderEvent::Finished(result) => {
                self.stop_phone_camera();
                self.recording = false;
                self.recorder_warnings_seen = 0;
                let saved = recorder::SavedTake::from_result(&result);
                let media_dir = self.recorder_media_dir.clone();
                let take = crate::media::recording_import::import_recording(&result, |asset| {
                    let path = media_dir.join(&asset.file_name);
                    if path.is_file() {
                        crate::media::recording_import::TakeFile::Ready {
                            fingerprint: ezdit_storage::fingerprint_file(&path).unwrap_or_default(),
                            path,
                        }
                    } else {
                        crate::media::recording_import::TakeFile::Missing
                    }
                });
                let options = crate::flows::recording::RecordingFlowOptions {
                    at: self.transport.time(),
                    canvas: self.store.project().canvas,
                    auto_edit: crate::flows::recording::AutoEditOptions {
                        auto_zoom: self.recorder.preferences.auto_zoom,
                        keystrokes: self.recorder.preferences.keys.overlay,
                        sfx: self.recorder.preferences.keys.sfx,
                        ..Default::default()
                    },
                };
                let flow =
                    crate::flows::recording::commit_recording(&mut self.store, &take, &options);
                let mut registrations = Vec::new();
                for source in &take.ready {
                    self.media_library
                        .assets
                        .retain(|a| a.id != source.asset_id());
                    self.media_library.assets.push(source.to_bin_asset());
                    registrations.push((
                        source.asset_id(),
                        source.path.clone(),
                        source.to_project_asset().metadata,
                    ));
                }
                if !registrations.is_empty() {
                    self.media_library.status = media::LibraryStatus::Ready;
                    work::spawn_register_assets(
                        self.events_tx.clone(),
                        Arc::clone(&self.media_engine),
                        registrations,
                    );
                }
                if let Some(screen_clip) = &flow.screen_clip_id {
                    self.telemetry_by_clip
                        .insert(screen_clip.as_str().to_owned(), Arc::new(take.telemetry));
                }
                self.recorder.apply(recorder::Msg::Saved(saved));
                if let Some(warning) = &flow.warning {
                    self.toasts
                        .warning("Recording saved", Some(warning.clone()), self.last_clock);
                } else {
                    let body = format!(
                        "{} clips · {} zooms · {} keys · {} SFX",
                        flow.clips.len(),
                        flow.auto_zoom_added,
                        flow.keystrokes_added,
                        flow.sfx_clicks + flow.sfx_bursts
                    );
                    self.toasts
                        .success("Recording added", Some(body), self.last_clock);
                    if let Some(notice) = &flow.notice {
                        self.toast_info("Auto-edit", notice.clone());
                    }
                }
            }
            RecorderEvent::Cancelled => {
                self.stop_phone_camera();
                self.recording = false;
                self.recorder_warnings_seen = 0;
                self.recorder
                    .apply(recorder::Msg::SetPhase(ezdit_capture::RecorderPhase::Idle));
            }
            RecorderEvent::Failed(message) => {
                self.stop_phone_camera();
                self.recording = false;
                self.recorder.apply(recorder::Msg::Error(message.clone()));
                self.toast_error("Recording failed", message);
            }
        }
    }
    fn sync_hud(&mut self) -> bool {
        fn drive<W>(
            overlay: &Option<rune::OverlayHandle<W>>,
            active: bool,
            was_active: bool,
            state_changed: bool,
        ) -> bool {
            let became_active = active && !was_active;
            let became_idle = !active && was_active;
            if let Some(overlay) = overlay {
                if became_active {
                    overlay.show();
                } else if became_idle {
                    overlay.hide();
                }
                if state_changed || became_active || became_idle {
                    overlay.update(|_, _| {});
                }
            }
            state_changed || became_active || became_idle
        }
        let mut changed = false;
        if let Some(receiver) = self.countdown_messages.take() {
            while let Ok(msg) = receiver.try_recv() {
                match msg {
                    recorder::hud::CountdownMsg::Cancel => {
                        self.handle_recorder_msg(recorder::Msg::Cancel)
                    }
                }
                changed = true;
            }
            self.countdown_messages = Some(receiver);
        }
        if let Some(receiver) = self.hud_messages.take() {
            while let Ok(msg) = receiver.try_recv() {
                on_hud_msg(self, msg);
                changed = true;
            }
            self.hud_messages = Some(receiver);
        }
        let countdown_state = recorder::hud::CountdownState {
            phase: self.recorder.phase,
            countdown: self.recorder.countdown,
        };
        let countdown_active = self.recorder.phase == ezdit_capture::RecorderPhase::Countdown;
        if let Some(bridge) = self.countdown_bridge.as_ref()
            && let Ok(mut bridge) = bridge.lock()
        {
            let was_active = bridge.active;
            let state_changed = bridge.state != countdown_state;
            bridge.state = countdown_state;
            bridge.active = countdown_active;
            changed |= drive(&bridge.overlay, countdown_active, was_active, state_changed);
        }
        let Some(bridge) = self.hud_bridge.as_ref() else {
            return changed;
        };
        let hud = {
            let mut hud = self.recorder.hud();
            hud.elapsed = (hud.elapsed * 10.0).round() / 10.0;
            hud
        };
        let active = matches!(
            self.recorder.phase,
            ezdit_capture::RecorderPhase::Recording | ezdit_capture::RecorderPhase::Paused
        );
        let Ok(mut bridge) = bridge.lock() else {
            return changed;
        };
        let was_active = bridge.active;
        let became_active = active && !was_active;
        let state_changed = bridge.state != hud;
        let size = hud.window_size();
        if active
            && (became_active || bridge.size != size)
            && let Some(overlay) = &bridge.overlay
        {
            overlay.resize((size.0 as f32, size.1 as f32));
            bridge.size = size;
        }
        bridge.state = hud;
        bridge.active = active;
        changed |= drive(&bridge.overlay, active, was_active, state_changed);
        changed
    }
    pub(crate) fn resize_panel(&mut self, panel: shell::Panel, phase: Phase, travel: f32) {
        let target = match panel {
            shell::Panel::Media => Resize::Media,
            shell::Panel::Timeline => Resize::Timeline,
        };
        match phase {
            Phase::Down => {
                self.resize = target;
                if target == Resize::Media {
                    self.media_w_auto = false;
                } else {
                    self.timeline_h_auto = false;
                }
                self.resize_origin = match target {
                    Resize::Media => self.media_w,
                    _ => self.timeline_h,
                };
            }
            Phase::Move => {
                if self.resize != target {
                    return;
                }
                let (min, max, sign) = match target {
                    Resize::Media => (metrics::MEDIA_MIN, metrics::MEDIA_MAX, 1.0),
                    _ => (metrics::TIMELINE_MIN, metrics::TIMELINE_MAX, -1.0),
                };
                let value = (self.resize_origin + sign * travel).clamp(min, max);
                if target == Resize::Media {
                    self.media_w = value;
                } else {
                    self.timeline_h = value;
                }
            }
            Phase::Up => self.resize = Resize::None,
        }
    }
    fn palette_edit(&mut self) -> &mut TextEdit {
        &mut self.palette.query
    }
    fn move_palette_selection(&mut self, delta: i32) {
        let len = self.palette.filtered(&self.commands).len();
        self.palette.move_selection(delta, len);
        self.palette.clamp(len);
    }
    fn activate_palette(&mut self, position: usize) {
        let filtered = self.palette.filtered(&self.commands);
        if let Some(index) = filtered.get(position) {
            let run = self.commands[*index].run;
            run(self);
        }
    }
}
impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}
impl Drop for App {
    fn drop(&mut self) {
        if let Some(cancel) = &self.matte_download_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        self.export_cancel.cancel();
        for worker in self.export_workers.drain(..) {
            if worker.join().is_err() {
                tracing::debug!("an export worker panicked during shutdown");
            }
        }
    }
}
impl inspector::Host for App {
    fn project(&self) -> &Project {
        self.store.project()
    }
    fn project_arc(&self) -> Arc<Project> {
        self.store.project_arc()
    }
    fn playhead(&self) -> f64 {
        self.transport.time()
    }
    fn selected_clip(&self) -> Option<ClipId> {
        self.store.selected_clip().cloned()
    }
    fn ui(&self) -> &inspector::InspectorUi {
        &self.inspector_ui
    }
    fn ui_mut(&mut self) -> &mut inspector::InspectorUi {
        &mut self.inspector_ui
    }
    fn commit(&mut self, label: &'static str, next: Arc<Project>) {
        self.store.replace(label, next);
    }
    fn begin_gesture(&mut self, label: &'static str) {
        self.store.begin_transaction(label);
    }
    fn end_gesture(&mut self) {
        self.store.commit_transaction();
    }
    fn can_regenerate_auto_edit(&self, clip: &ClipId) -> bool {
        self.telemetry_by_clip.contains_key(clip.as_str())
    }
    fn regenerate_auto_edit(&mut self, clip: &ClipId) {
        let Some(telemetry) = self.telemetry_by_clip.get(clip.as_str()).cloned() else {
            self.toast_info(
                "No recording telemetry",
                "Record this clip with ezdit to regenerate from its input.",
            );
            return;
        };
        let result = crate::flows::recording::commit_regenerated_auto_edit(
            &mut self.store,
            clip,
            &telemetry,
            &crate::flows::recording::AutoEditOptions::default(),
        );
        if let Some(warning) = &result.warning {
            self.toasts
                .warning("Auto-edit", Some(warning.clone()), self.last_clock);
        } else if let Some(notice) = &result.notice {
            self.toast_info("Auto-edit", notice.clone());
        } else {
            let body = format!(
                "{} zooms · {} keys · {} click SFX",
                result.auto_zoom_added, result.keystrokes_added, result.sfx_clicks
            );
            self.toasts
                .success("Auto-edit regenerated", Some(body), self.last_clock);
        }
    }
    fn open_captions(&mut self) {
        self.open_captions_dialog();
    }
    fn upload_background(&mut self, kind: BackgroundType) {
        if self.import_in_flight {
            self.toast_info(
                "Import in progress",
                "Wait for the current import to finish, then upload again.",
            );
            return;
        }
        self.pending_background_upload = Some(kind);
        self.import_in_flight = true;
        work::spawn_background_picker(self.events_tx.clone(), Arc::clone(&self.media_engine), kind);
    }
    fn background_blur_status(&self, clip: &Clip) -> inspector::BlurStatus {
        if let Some(progress) = self.matte_download_progress {
            return inspector::BlurStatus::Downloading(progress);
        }
        match self.matte.clip_status(&clip.id) {
            MatteClipStatus::Ready => inspector::BlurStatus::Ready,
            MatteClipStatus::Preparing(p) => inspector::BlurStatus::Preparing(p.unwrap_or(0.0)),
            MatteClipStatus::MissingModel => inspector::BlurStatus::MissingModel,
            MatteClipStatus::Failed(message) => inspector::BlurStatus::Failed(message),
            MatteClipStatus::Idle => {
                if crate::flows::matte::needs_matte(clip) {
                    inspector::BlurStatus::Preparing(0.0)
                } else {
                    inspector::BlurStatus::Ready
                }
            }
        }
    }
    fn download_matte_model(&mut self) {
        if self.matte_download_cancel.is_some() {
            self.toast_info(
                "Downloading webcam model",
                "Wait for it to finish, or cancel it in the Webcam card.",
            );
            return;
        }
        if self.matte.model_path().is_some() {
            self.matte_error_shown = None;
            self.matte_dirty = true;
            self.toast_info(
                "Preparing background blur",
                "Segmenting the webcam clip in the background.",
            );
            return;
        }
        self.matte_download_generation = self.matte_download_generation.wrapping_add(1);
        let generation = self.matte_download_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        self.matte_download_cancel = Some(Arc::clone(&cancel));
        self.matte_download_progress = Some(0.0);
        let worker = work::spawn_matte_model_download(
            self.events_tx.clone(),
            generation,
            self.app_data.join("models"),
            cancel,
        );
        if worker.is_none() {
            self.matte_download_cancel = None;
            self.matte_download_progress = None;
            tracing::warn!("webcam matte model download thread could not start");
            self.toasts.error(
                "Background blur",
                Some("Could not start the webcam model download.".to_owned()),
                self.last_clock,
            );
        }
    }
    fn cancel_matte_download(&mut self) {
        if let Some(cancel) = &self.matte_download_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}
impl media::MediaHost for App {
    fn media(&self) -> &MediaLibrary {
        &self.media_library
    }
    fn media_mut(&mut self) -> &mut MediaLibrary {
        &mut self.media_library
    }
    fn close_relink(&mut self) {
        self.media_library.close_relink();
    }
    fn open_youtube_import(&mut self) {
        self.open_youtube_dialog();
    }
    fn insert_selected_media(&mut self) {
        self.insert_selected_media_asset();
    }
    fn delete_selected_media(&mut self) {
        let Some(id) = self.media_library.selected.clone() else {
            return;
        };
        inspector::Host::edit_project(self, "Delete media", |project| {
            let mut changed = false;
            for track in &mut project.tracks {
                let before = track.clips.len();
                track
                    .clips
                    .retain(|clip| clip.media_id.as_ref() != Some(&id));
                changed |= track.clips.len() != before;
            }
            if let Some(assets) = project.assets.as_mut() {
                let before = assets.len();
                assets.retain(|asset| asset.id != id);
                changed |= assets.len() != before;
                if assets.is_empty() {
                    project.assets = None;
                }
            }
            changed
        });
        self.media_library.remove(&id);
    }
}
impl projects::ProjectHost for App {
    fn menu(&self) -> &ProjectMenu {
        &self.project_menu_state
    }
    fn menu_mut(&mut self) -> &mut ProjectMenu {
        &mut self.project_menu_state
    }
    fn name_edit(&mut self) -> &mut TextEdit {
        &mut self.project_menu_state.draft
    }
    fn close_menu(&mut self) {
        self.project_menu_state.close();
        self.project_menu_open = false;
    }
}
fn commands() -> Vec<Command<App>> {
    macro_rules! cmd {
        {$id:literal, $title:literal, $hint:literal, $keys:expr, $glyph:ident, $run:expr} => {
            Command { id: $id, title: $title, hint: $hint, keys: $keys, glyph: &icons::$glyph, run: $run }
        };
    }
    vec![
        cmd! {"play", "Play / pause", "Transport", "Space".to_string(), Play, |s| s.toggle_play()},
        cmd! {"export", "Export MP4", "File", shortcuts::label(&["Mod", "E"]), Download, |s| s.open_export()},
        cmd! {"import", "Import media", "File", shortcuts::label(&["Mod", "O"]), Upload, |s| s.import_media()},
        cmd! {"youtube-import", "Import from YouTube", "File", shortcuts::label(&["Mod", "Shift", "Y"]), Youtube, |s| s.open_youtube_dialog()},
        cmd! {"media", "Toggle media panel", "View", shortcuts::label(&["Mod", "B"]), PanelLeft, |s| s.toggle_media()},
        cmd! {"inspector", "Toggle inspector", "View", shortcuts::label(&["Mod", "I"]), PanelRight, |s| s.toggle_inspector()},
        cmd! {"timeline", "Toggle timeline", "View", shortcuts::label(&["Mod", "J"]), Rows, |s| s.toggle_timeline()},
        cmd! {"shortcuts", "Keyboard shortcuts", "Help", shortcuts::label(&["Mod", "/"]), Keyboard, |s| s.open_cheatsheet()},
        cmd! {"perf", "Toggle performance overlay", "Developer", "F12".to_string(), Gauge, |s| s.perf.open = !s.perf.open},
        cmd! {"undo", "Undo", "Edit", shortcuts::label(&["Mod", "Z"]), Undo, |s| s.undo()},
        cmd! {"redo", "Redo", "Edit", shortcuts::label(&["Mod", "Shift", "Z"]), Redo, |s| s.redo()},
        cmd! {"captions", "Generate captions", "ML", shortcuts::label(&["Mod", "Shift", "C"]), Captions, |s| s.open_captions_dialog()},
        cmd! {"voiceover", "Record voiceover", "Audio", shortcuts::label(&["Mod", "Shift", "V"]), Mic, |s| s.open_voiceover()},
        cmd! {"record", "Record screen", "Capture", "REC".to_string(), Video, |s| s.open_recorder_setup()},
        cmd! {"settings", "Settings", "App", shortcuts::label(&["Mod", ","]), Settings, |s| s.open_settings_dialog()},
        cmd! {"save", "Save project now", "File", shortcuts::label(&["Mod", "S"]), Check, |s| s.save_now()},
    ]
}
fn dismiss_toast(app: &mut App, id: u64) {
    app.toasts.dismiss(id);
}
fn close_export(app: &mut App) {
    app.export_open = false;
    app.export_state.open = false;
}
fn close_cheatsheet(app: &mut App) {
    app.cheatsheet_open = false;
}
fn close_palette(app: &mut App) {
    app.palette.close();
}
fn close_captions(app: &mut App) {
    app.captions_state.open = false;
}
fn close_settings(app: &mut App) {
    app.settings_state.open = false;
}
fn close_captions_language(app: &mut App) {
    app.captions_state
        .apply(dialogs::captions::Msg::CloseLanguage);
}
fn close_youtube(app: &mut App) {
    if app.youtube_state.open && app.youtube_state.phase == dialogs::youtube::Phase::Downloading {
        app.cancel_youtube_download();
    }
    app.youtube_state.open = false;
}
fn close_voiceover(app: &mut App) {
    if app.voiceover_state.phase == dialogs::voiceover::Phase::Recording
        && let Some(stop) = app.voiceover_stop.take()
    {
        let _ = stop.send(());
    }
    app.voiceover_state.open = false;
}
fn close_recorder_setup(app: &mut App) {
    app.recorder_setup_open = false;
    if !app.recorder.is_active() {
        app.stop_phone_camera();
    }
}
fn export_filename_edit(app: &mut App) -> &mut TextEdit {
    &mut app.export_state.filename
}
fn voiceover_name_edit(app: &mut App) -> &mut TextEdit {
    &mut app.voiceover_state.name
}
fn youtube_url_edit(app: &mut App) -> &mut TextEdit {
    &mut app.youtube_state.url
}
fn on_export_msg(app: &mut App, msg: dialogs::export::Msg) {
    use dialogs::export::Msg;
    match msg {
        Msg::Start | Msg::Retry => {
            app.export_state.apply(msg);
            app.start_export();
        }
        Msg::Cancel => {
            app.export_cancel.cancel();
            app.export_generation = app.export_generation.wrapping_add(1);
            app.export_state.apply(msg);
            app.export_cancel = CancelToken::new();
        }
        Msg::ChooseOutput => {
            app.export_state.apply(msg);
            work::spawn_export_dir_picker(app.events_tx.clone());
        }
        Msg::Reveal => {
            let path = PathBuf::from(app.export_state.output_path());
            let done = app.export_state.phase == dialogs::export::Phase::Done;
            let parent = path.parent().map_or_else(
                || PathBuf::from(app.export_state.output_dir.clone()),
                Path::to_path_buf,
            );
            work::spawn_reveal(if done { path } else { parent });
        }
        other => app.export_state.apply(other),
    }
}
fn on_captions_msg(app: &mut App, msg: dialogs::captions::Msg) {
    use dialogs::captions::Msg;
    match msg {
        Msg::Refresh => {
            app.captions_state.apply(msg);
            work::spawn_captions_hex_status(app.events_tx.clone());
        }
        Msg::StartHex => {
            app.captions_state.apply(msg);
            work::spawn_captions_hex_start(app.events_tx.clone());
        }
        Msg::OpenHexDownload => {
            app.captions_state.apply(msg);
            work::spawn_open_url(ezdit_ml::HEX_DOWNLOAD_URL);
        }
        Msg::Generate | Msg::Retry => {
            app.captions_state.apply(msg);
            app.captions_generation = app.captions_generation.wrapping_add(1);
            let generation = app.captions_generation;
            app.captions_cancel = Arc::new(AtomicBool::new(false));
            let code = app.captions_state.language_code();
            let language = (code != "auto").then(|| code.to_owned());
            work::spawn_captions_generate(
                app.events_tx.clone(),
                generation,
                Arc::clone(&app.media_engine),
                app.store.project_arc(),
                language,
                Arc::clone(&app.captions_cancel),
            );
        }
        Msg::Cancel => {
            app.captions_cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
            app.captions_generation = app.captions_generation.wrapping_add(1);
            app.captions_state.apply(msg);
        }
        other => app.captions_state.apply(other),
    }
}
fn on_voiceover_msg(app: &mut App, msg: dialogs::voiceover::Msg) {
    use dialogs::voiceover::Msg;
    match msg {
        Msg::Start => {
            app.voiceover_state.apply(msg);
            let (stop_tx, stop_rx) = channel::<()>();
            app.voiceover_stop = Some(stop_tx);
            let name = app.voiceover_state.take_name();
            work::spawn_voiceover(app.events_tx.clone(), stop_rx, app.bundle_media_dir(), name);
        }
        Msg::Stop => {
            app.voiceover_state.apply(msg);
            if let Some(stop) = app.voiceover_stop.take() {
                let _ = stop.send(());
            }
        }
        Msg::Retake => {
            if let Some(stop) = app.voiceover_stop.take() {
                let _ = stop.send(());
            }
            app.pending_voiceover_take = None;
            app.voiceover_state.apply(msg);
        }
        Msg::Confirm => app.confirm_voiceover(),
    }
}
fn on_youtube_msg(app: &mut App, msg: dialogs::youtube::Msg) {
    use dialogs::youtube::Msg;
    match msg {
        Msg::Import => {
            if let Some((url, mode)) = app.youtube_state.try_start() {
                app.youtube_generation = app.youtube_generation.wrapping_add(1);
                let generation = app.youtube_generation;
                let (cancel_tx, cancel_rx) = channel::<()>();
                app.youtube_cancel = Some(cancel_tx);
                work::spawn_youtube_download(
                    app.events_tx.clone(),
                    generation,
                    url,
                    mode,
                    app.bundle_media_dir(),
                    Arc::clone(&app.media_engine),
                    cancel_rx,
                );
                app.youtube_state.open = false;
            }
        }
        Msg::Cancel => {
            app.cancel_youtube_download();
            app.youtube_state.apply(dialogs::youtube::Msg::Cancel);
            app.youtube_state.open = false;
        }
        Msg::Dismiss => {
            if app.youtube_state.phase != dialogs::youtube::Phase::Downloading {
                app.youtube_state.apply(dialogs::youtube::Msg::Dismiss);
                app.youtube_state.open = false;
            }
        }
        other => app.youtube_state.apply(other),
    }
}
fn on_settings_msg(app: &mut App, msg: dialogs::settings::Msg) {
    app.settings_state.apply(msg);
    app.apply_settings_preferences();
}
fn on_recorder_msg(app: &mut App, msg: recorder::Msg) {
    app.handle_recorder_msg(msg);
}
fn on_hud_msg(app: &mut App, msg: recorder::HudMsg) {
    match msg {
        recorder::HudMsg::TogglePause => app.handle_recorder_msg(recorder::Msg::TogglePause),
        recorder::HudMsg::Stop => app.handle_recorder_msg(recorder::Msg::Stop),
        recorder::HudMsg::ToggleCollapsed => {
            app.recorder.hud_collapsed = !app.recorder.hud_collapsed
        }
    }
}
fn on_permission(app: &mut App, permission: recorder::Permission) {
    let fix = permission.fix(app.recorder.platform);
    app.toast_info(permission.title(), fix.to_owned());
    recorder::onboarding::open_settings(permission, app.recorder.platform);
    app.onboarding.granted(permission);
}
fn export_stage(phase: ezdit_export::ExportPhase) -> dialogs::export::Stage {
    use dialogs::export::Stage;
    match phase {
        ezdit_export::ExportPhase::Preparing => Stage::Preparing,
        ezdit_export::ExportPhase::Audio => Stage::Audio,
        ezdit_export::ExportPhase::Video => Stage::Video,
        ezdit_export::ExportPhase::Finalizing => Stage::Finalizing,
        ezdit_export::ExportPhase::Done => Stage::Done,
    }
}
fn export_quality(quality: dialogs::export::Quality) -> ezdit_export::ExportQuality {
    use dialogs::export::Quality;
    match quality {
        Quality::Compact => ezdit_export::ExportQuality::Low,
        Quality::Balanced => ezdit_export::ExportQuality::High,
        Quality::Best => ezdit_export::ExportQuality::VeryHigh,
    }
}
fn build_media_library(project: &Project, bundle: Option<&Path>) -> MediaLibrary {
    let assets = project
        .assets
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|asset| {
            let path = asset.abs_path.as_deref().map(PathBuf::from).or_else(|| {
                asset
                    .rel_path
                    .as_deref()
                    .map(|rel| bundle.map_or_else(|| PathBuf::from(rel), |root| root.join(rel)))
            });
            let missing = bundle.is_some_and(|_| path.as_ref().is_none_or(|p| !p.is_file()));
            media::BinAsset {
                missing,
                ..media::BinAsset::from_project_asset(asset, path)
            }
        })
        .collect();
    MediaLibrary::demo(assets)
}
fn placement_for_asset(
    bin: &media::BinAsset,
    project_asset: &ProjectAsset,
) -> ezdit_editor::placement::PlacementAsset {
    ezdit_editor::placement::PlacementAsset {
        start_offset: 0.0,
        id: bin.id.clone(),
        name: bin.name.clone(),
        kind: project_asset.metadata.kind,
        clip_kind: None,
        duration: (project_asset.metadata.duration > 0.0)
            .then_some(project_asset.metadata.duration),
        width: (bin.width > 0).then_some(bin.width),
        height: (bin.height > 0).then_some(bin.height),
        volume: (bin.source == media::AssetSource::Voiceover)
            .then_some(ezdit_editor::placement::VOICE_VOLUME),
    }
}
fn load_settings(app_data: &Path) -> (bool, Settings) {
    let mut settings = Settings::default();
    let mut autosave = true;
    let path = app_data.join("settings.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
    {
        autosave = value["autosave"].as_bool().unwrap_or(true);
        settings.safe_margins = value["safeMargins"].as_bool().unwrap_or(false);
        settings.motion_blur = value["motionBlur"].as_bool().unwrap_or(false);
        settings.burn_captions = value["burnCaptions"].as_bool().unwrap_or(true);
        settings.quality = value["quality"].as_f64().map_or(80.0, |v| v as f32);
    }
    (autosave, settings)
}
fn persist_settings(app_data: &Path, preferences: &dialogs::settings::Preferences) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static GENERATION: AtomicU64 = AtomicU64::new(0);
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    let root = app_data.to_path_buf();
    let prefs = *preferences;
    let (autosave, safe_margins, motion_blur, burn_captions, quality) = (
        prefs.autosave,
        prefs.safe_margins,
        prefs.motion_blur,
        prefs.burn_captions,
        prefs.quality,
    );
    if std::thread::Builder::new()
        .name("ezdit-save-settings".to_owned())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if GENERATION.load(Ordering::Relaxed) != generation {
                return;
            }
            let _ = std::fs::create_dir_all(&root);
            let value = serde_json::json!({
                "autosave": autosave,
                "safeMargins": safe_margins,
                "motionBlur": motion_blur,
                "burnCaptions": burn_captions,
                "quality": quality,
            });
            if let Ok(text) = serde_json::to_string_pretty(&value) {
                let _ = std::fs::write(root.join("settings.json"), text);
            }
        })
        .is_err()
    {
        tracing::warn!("could not start the settings writer thread");
    }
}
fn make_autosave(bundle_path: Arc<Mutex<PathBuf>>) -> Option<Arc<Autosave>> {
    let save = move |project: &Project| -> Result<(), StorageError> {
        let path = bundle_path.lock().map(|g| g.clone()).unwrap_or_default();
        if path.as_os_str().is_empty() {
            return Err(StorageError::InvalidProject {
                message: "No project folder is open to save into.".to_owned(),
            });
        }
        match Bundle::open(&path) {
            Ok(bundle) => bundle.save(project),
            Err(StorageError::AlreadyExists { .. }) => Bundle::open(&path)?.save(project),
            Err(_) => {
                let bundle = Bundle::create(&path, project)?;
                bundle.save(project)
            }
        }
    };
    match Autosave::with_default_delay(save) {
        Ok(autosave) => Some(Arc::new(autosave)),
        Err(error) => {
            tracing::error!(%error, "autosave could not start");
            None
        }
    }
}
#[cfg(test)]
fn demo_project() -> Project {
    serde_json::from_str(concat!(
        r##"{"id":"demo-ship-faster","name":"Demo — Ship faster","tracks":["##,
        r##"{"id":"track-webcam","kind":"video","name":"Webcam","clips":[{"id":"clip-webcam","name":"Webcam","kind":"webcam","start":0,"duration":27,"transform":{"x":1360,"y":660,"width":480,"height":360,"scale":1,"rotation":0,"opacity":1,"radius":0}}]},"##,
        r##"{"id":"track-screen","kind":"video","name":"Screen","clips":[{"id":"clip-screen","name":"Screen recording","kind":"screen","start":0,"duration":27,"transform":{"x":0,"y":0,"width":1920,"height":1080,"scale":1,"rotation":0,"opacity":1,"radius":0}}]},"##,
        r##"{"id":"track-narration","kind":"audio","name":"Microphone","clips":[{"id":"clip-narration","name":"Narration","kind":"audio","start":0,"duration":27}]} ],"assets":["##,
        r##"{"id":"asset-webcam","name":"Webcam.mov","relPath":"media/webcam.mov","fingerprint":"demo-webcam","metadata":{"kind":"video","duration":27,"width":1280,"height":720,"fps":60,"videoCodec":"h264","hasVideo":true,"mimeType":"video/quicktime"}},"##,
        r##"{"id":"asset-screen","name":"Screen 2026-12-04.mov","relPath":"media/screen.mov","fingerprint":"demo-screen","metadata":{"kind":"video","duration":27,"width":1920,"height":1080,"fps":60,"videoCodec":"h264","hasVideo":true,"mimeType":"video/quicktime"}},"##,
        r##"{"id":"asset-voice","name":"Narration.wav","relPath":"media/narration.wav","fingerprint":"demo-voice","metadata":{"kind":"audio","duration":27,"hasVideo":false,"hasAudio":true,"audioCodec":"pcm_s16le","sampleRate":48000,"channels":2,"mimeType":"audio/wav"}}]}"##
    ))
    .expect("demo project")
}
fn push_placeholder_frame(surface: &NativeSurface) -> Result<(), String> {
    const W: u32 = 960;
    const H: u32 = 540;
    let px: Vec<u8> = [12, 12, 11, 255].repeat((W * H) as usize);
    present_bgra(surface, W, H, px, 1)
}
pub(crate) fn present_bgra(
    surface: &NativeSurface,
    width: u32,
    height: u32,
    bgra: Vec<u8>,
    frame_id: u64,
) -> Result<(), String> {
    if width == 0 || height == 0 {
        let error = ezdit_render::RenderError::InvalidTarget { width, height };
        return Err(error.to_string());
    }
    let expected = width as usize * height as usize * 4;
    if bgra.len() != expected {
        return Err(format!(
            "The preview frame is {} bytes; a {width}×{height} BGRA frame needs {expected}.",
            bgra.len()
        ));
    }
    surface.push_bytes(
        ByteFrame {
            width,
            height,
            format: Format::Bgra,
            color: ColorInfo::default(),
            planes: [bgra, Vec::new()],
        },
        frame_id,
    )
}
fn recorder_setup_overlay(app: &App) -> Option<El> {
    if !app.recorder_setup_open {
        return None;
    }
    let card = recorder::pickers::setup(
        &app.recorder,
        &app.onboarding,
        on_recorder_msg,
        on_permission,
        |s: &mut App| s.onboarding.dismiss(),
    );
    Some(
        el().key("recorder/setup-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .centered()
            .fill(palette().scrim)
            .modal(true, close_recorder_setup)
            .child(el().w_full().h_full().centered().child(card)),
    )
}
fn progress_stack(app: &App) -> Option<El> {
    let floating = dialogs::youtube::floating_view(&app.youtube_state, on_youtube_msg);
    let toasts = app.toasts.stack(dismiss_toast);
    match (floating, toasts) {
        (None, None) => None,
        (floating, toasts) => Some(
            col()
                .key("progress-stack")
                .pin(
                    None,
                    None,
                    Some(12.0),
                    Some(crate::theme::metrics::STATUS_H + 10.0),
                )
                .w(320.0)
                .gap(8.0)
                .items_end()
                .children(floating)
                .children(toasts),
        ),
    }
}
/// Rune's view function: a pure tree from [`App`].
pub fn view(app: &App, _cx: &mut Cx<App>) -> El {
    let (mut root, popups) = ui::with_popup_layer(|| view_body(app));
    for popup in popups {
        root = root.child(popup);
    }
    root
}
fn view_body(app: &App) -> El {
    let p = palette();
    let mut root = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(p.canvas)
        .clip_rounded(0.0)
        .on_layout(|s: &mut App, rect: [f32; 4]| s.responsive_window(rect[2], rect[3]))
        .on_drop_files(|s: &mut App, files, _tx| s.queue_import_paths(files.to_vec()))
        .on_drop_hover(|s: &mut App, over, _tx| s.media_library.set_dragging(over))
        .children([shell::header(app), shell::body(app)])
        .child(shell::timeline(app));
    if let Some(menu) = shell::project_menu(app) {
        root = root.child(menu);
    }
    root = root
        .children(progress_stack(app))
        .children(command_palette::view(
            &app.palette,
            &app.commands,
            App::palette_edit,
            close_palette,
            App::activate_palette,
            App::move_palette_selection,
        ))
        .children(dialogs::export::view(
            &app.export_state,
            close_export,
            export_filename_edit,
            on_export_msg,
        ))
        .children(dialogs::captions::view(
            &app.captions_state,
            close_captions,
            close_captions_language,
            on_captions_msg,
        ))
        .children(dialogs::voiceover::view(
            &app.voiceover_state,
            close_voiceover,
            voiceover_name_edit,
            on_voiceover_msg,
        ))
        .children(dialogs::youtube::view(
            &app.youtube_state,
            close_youtube,
            youtube_url_edit,
            on_youtube_msg,
        ))
        .children(dialogs::settings::view(
            &app.settings_state,
            close_settings,
            on_settings_msg,
        ))
        .children(dialogs::cheatsheet::view(
            app.cheatsheet_open,
            close_cheatsheet,
        ))
        .children(recorder_setup_overlay(app));
    if app.recorder.is_preparing() {
        root = root.child(recorder::countdown::preparing_view());
    }
    if app.perf.open {
        root = root.child(shell::perf_overlay(app));
    }
    root
}
pub(crate) fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let dt = (clock - app.last_clock).max(0.0);
    app.last_clock = clock;
    if dt > 0.0 {
        app.perf.frame_ms = (dt * 1000.0) as f32;
        let instant = (1.0 / dt) as f32;
        app.perf.fps = if app.perf.fps > 0.0 {
            app.perf.fps * 0.9 + instant * 0.1
        } else {
            instant
        };
    }
    let mut changed = false;
    let mut activity = false;
    if app.export_open && !app.export_state.open {
        app.export_state.open = true;
    }
    if !app.import_in_flight {
        let picker = app.media_library.take_import_request();
        let paths = if picker {
            Vec::new()
        } else {
            std::mem::take(&mut app.pending_import_paths)
        };
        if picker || !paths.is_empty() {
            app.import_in_flight = true;
            app.media_library.status = media::LibraryStatus::Importing;
            if picker {
                work::spawn_import_picker(app.events_tx.clone(), Arc::clone(&app.media_engine));
            } else {
                work::spawn_import_paths(
                    paths,
                    app.events_tx.clone(),
                    Arc::clone(&app.media_engine),
                );
            }
            changed = true;
        }
    }
    if app.media_library.tick(clock) {
        changed = true;
        activity = true;
    }
    if let Some(action) = app.project_menu_state.take() {
        app.send_project_command(ProjectCommand::Action(action));
        app.project_menu_open = false;
    }
    while let Ok(event) = app.events_rx.try_recv() {
        app.handle_worker_event(event);
        changed = true;
        activity = true;
    }
    if app.drain_waveforms() {
        changed = true;
        activity = true;
    }
    app.request_waveforms();
    if let Some(receiver) = app.recorder_events_rx.take() {
        while let Ok(event) = receiver.try_recv() {
            app.handle_recorder_event(event);
            changed = true;
            activity = true;
        }
        app.recorder_events_rx = Some(receiver);
    }
    if app.drain_phone_status() {
        changed = true;
    }
    if app.sync_hud() {
        changed = true;
    }
    if app.voiceover_state.phase == dialogs::voiceover::Phase::Recording {
        let elapsed = (clock - app.voiceover_started_at).max(0.0);
        let tenth = (elapsed * 10.0).round() as i64;
        if tenth != app.voiceover_clock_tenth {
            app.voiceover_clock_tenth = tenth;
            app.voiceover_state.tick(elapsed);
            changed = true;
        }
    }
    let arc = app.store.project_arc();
    if !Arc::ptr_eq(&arc, &app.last_project_arc) {
        activity = true;
        app.last_project_arc = Arc::clone(&arc);
        app.refit_timeline_height();
        if app.save_enabled
            && let Some(autosave) = &app.autosave
        {
            autosave.schedule(Arc::clone(&arc));
        }
        if let Some(engine) = &app.audio_engine {
            engine.set_project(arc);
        }
    }
    if let Some(autosave) = &app.autosave {
        let truncated;
        let target: &str = match autosave.status() {
            SaveStatus::Idle | SaveStatus::Saved => "Saved locally",
            SaveStatus::Saving => "Saving…",
            SaveStatus::Error(message) => {
                truncated = if message.chars().count() > 48 {
                    message.chars().take(47).collect::<String>() + "…"
                } else {
                    message
                };
                &truncated
            }
        };
        if app.save_label != target {
            app.save_label = target.to_owned();
            changed = true;
        }
    }
    if app.sync_mattes() {
        changed = true;
    }
    // A scrub drag owns the playhead: never let the clock advance it.
    let playing = app.transport.is_playing() && !app.timeline.is_scrubbing();
    let mut now = app.transport.time();
    if playing {
        let duration = app.project_duration();
        if (app.transport.duration() - duration).abs() > 1e-9 {
            app.transport.set_duration(duration);
        }
        let clock_running = app
            .audio_engine
            .as_ref()
            .is_some_and(|e| e.clock().is_running());
        if clock_running {
            if (now - app.last_transport_time).abs() > dt + 0.5 {
                if let Some(engine) = &app.audio_engine {
                    engine.seek(now);
                }
            } else {
                now = app.presentation_time();
                app.transport.set_time(now);
            }
        } else {
            app.transport.advance(dt);
            now = app.transport.time();
        }
        if app.timeline.follow_playhead(now) {
            changed = true;
        }
        tx.request_poll();
    } else if let Some(engine) = &app.audio_engine
        && (now - app.last_transport_time).abs() > dt + 0.5
    {
        engine.seek(now);
    }
    if (now - app.last_transport_time).abs() > 1e-9 {
        activity = true;
    }
    app.last_transport_time = now;
    let duration = app.project_duration();
    if app.timeline.poll(now, dt, duration) {
        changed = true;
        activity = true;
    }
    if app.toasts.tick(clock) {
        changed = true;
    }
    if perf_due(app.perf.open, app.perf.last_refresh, clock) {
        app.perf.last_refresh = clock;
        tx.wake_after(std::time::Duration::from_secs_f64(PERF_REFRESH_SECS));
        changed = true;
    }
    let dpr = f64::from(tx.scale());
    let time = now;
    if app.preview.tick(time, &app.store, &app.surface, dpr) {
        changed = true;
    }
    if activity || playing {
        app.last_activity_clock = clock;
        app.idle_trimmed = false;
    } else if !app.idle_trimmed {
        let idle_for = (clock - app.last_activity_clock).max(0.0);
        if idle_for >= IDLE_TRIM_SECS {
            let freed = app.media_engine.trim_idle_cache();
            if freed > 0 {
                tracing::debug!(freed_bytes = freed, "trimmed idle frame cache");
            }
            app.idle_trimmed = true;
        } else {
            let remaining = (IDLE_TRIM_SECS - idle_for).clamp(0.05, IDLE_TRIM_SECS);
            tx.wake_after(std::time::Duration::from_secs_f64(remaining));
        }
    }
    changed
}
pub(crate) fn setup(app: &mut App, wake: Waker) {
    app.surface.set_waker(wake.clone());
    app.app_wake = Some(wake.clone());
    app.preview.request_render();
    if let Some(bridge) = app.hud_bridge.as_ref()
        && let Ok(mut bridge) = bridge.lock()
    {
        bridge.main_wake = Some(wake.clone());
    }
    if let Some(bridge) = app.countdown_bridge.as_ref()
        && let Ok(mut bridge) = bridge.lock()
    {
        bridge.main_wake = Some(wake);
    }
    app.sync_hud();
}
pub(crate) fn on_key(app: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    let overlay = app.palette.open
        || app.export_open
        || app.export_state.open
        || app.captions_state.open
        || app.youtube_state.open
        || app.voiceover_state.open
        || app.settings_state.open
        || app.recorder_setup_open
        || app.cheatsheet_open
        || app.project_menu_open
        || app.project_menu_state.open
        || app.open_select.is_some();
    let text_focused = tx.text_focused();
    if !overlay && !text_focused && app.preview.handle_key(event, &mut app.store) {
        tx.request_poll();
        return true;
    }
    let Some(action) = shortcuts::action_for(event) else {
        return false;
    };
    if text_focused
        && (action == Action::TogglePlay
            || (action == Action::Cheatsheet && matches!(event.key, rune::Key::Text(_))))
    {
        return false;
    }
    if overlay && !matches!(action, Action::Dismiss | Action::Palette) {
        return false;
    }
    if action == Action::Palette && overlay && !app.palette.open {
        return false;
    }
    match action {
        Action::Palette => {
            if app.palette.open {
                app.palette.close();
            } else {
                app.palette.open();
            }
            tx.request_poll();
        }
        Action::TogglePlay => app.toggle_play(),
        Action::Export => app.open_export(),
        Action::Cheatsheet => app.open_cheatsheet(),
        Action::ToggleMedia => app.toggle_media(),
        Action::ToggleInspector => app.toggle_inspector(),
        Action::ToggleTimeline => app.toggle_timeline(),
        Action::TogglePerf => {
            app.perf.open = !app.perf.open;
            app.perf.last_refresh = app.last_clock;
            if app.perf.open {
                tx.wake_after(std::time::Duration::from_secs_f64(PERF_REFRESH_SECS));
            }
        }
        Action::Save => app.save_now(),
        Action::Undo => app.undo(),
        Action::Redo => app.redo(),
        Action::Import => app.import_media(),
        Action::Captions => app.open_captions_dialog(),
        Action::Voiceover => app.open_voiceover(),
        Action::Settings => app.open_settings_dialog(),
        Action::Dismiss => {
            close_palette(app);
            close_export(app);
            close_captions(app);
            close_youtube(app);
            close_settings(app);
            close_recorder_setup(app);
            close_cheatsheet(app);
            projects::ProjectHost::close_menu(app);
            app.open_select = None;
        }
    }
    true
}
fn scene(app: &mut App) {
    app.collapse.inspector = true;
}
pub(crate) fn spec() -> AppSpec<App> {
    AppSpec {
        fonts: fonts::FONTS,
        families: fonts::FAMILIES,
        scenes: &[("inspector-collapsed", scene)],
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("ScreenFast", (1440.0, 900.0), App::new, view)
    }
}
/// Runs the desktop app with the editor and the real floating HUD as a native overlay.
pub fn run() {
    let (hud_tx, hud_rx) = channel();
    let bridge = Arc::new(Mutex::new(recorder::hud::HudBridge::new(hud_tx)));
    let state_bridge = Arc::clone(&bridge);
    let (countdown_tx, countdown_rx) = channel();
    let countdown_bridge = Arc::new(Mutex::new(recorder::hud::CountdownBridge::new(
        countdown_tx,
    )));
    let state_countdown_bridge = Arc::clone(&countdown_bridge);
    let mut app = rune::App::new(spec())
        .compositor(crate::preview::PreviewCompositor::new())
        .init(move || {
            let mut state = App::new();
            state.hud_bridge = Some(state_bridge);
            state.hud_messages = Some(hud_rx);
            state.countdown_bridge = Some(state_countdown_bridge);
            state.countdown_messages = Some(countdown_rx);
            state
        });
    let overlay = app.overlay(
        recorder::hud::overlay_spec(),
        recorder::hud::HudWindow::new(Arc::clone(&bridge)),
    );
    if let Ok(mut bridge) = bridge.lock() {
        bridge.overlay = Some(overlay);
    }
    let countdown_overlay = app.overlay(
        recorder::hud::countdown_overlay_spec(),
        recorder::hud::CountdownWindow::new(Arc::clone(&countdown_bridge)),
    );
    if let Ok(mut bridge) = countdown_bridge.lock() {
        bridge.overlay = Some(countdown_overlay);
    }
    app.run();
}
#[cfg(test)]
pub(crate) fn cold_start() -> (App, f64) {
    let started = Instant::now();
    let app = App::new();
    (app, started.elapsed().as_secs_f64() * 1000.0)
}
#[cfg(test)]
mod tests {
    use super::*;
    use rune::Runtime;
    fn runtime(width: f32, height: f32) -> Runtime<App> {
        crate::testkit::runtime(App::new(), view, (width, height))
    }
    #[test]
    fn shell_mounts_at_both_sizes_and_the_palette_collapses_the_media_panel() {
        assert!(!perf_due(false, 0.0, 10.0), "closed overlay never redraws");
        for (last, clock, due) in [(1.0, 1.1, false), (1.0, 1.24, false), (1.0, 1.25, true)] {
            assert_eq!(perf_due(true, last, clock), due, "{clock}");
        }
        let (_, millis) = cold_start();
        assert!(millis < 500.0, "{millis:.1} ms");
        for (w, h, keys) in [
            (
                1440.0,
                900.0,
                "header media-panel options-rail left-panel stage stage/preview transport timeline timeline/ruler",
            ),
            (
                1280.0,
                800.0,
                "header media-panel options-rail left-panel stage timeline",
            ),
        ] {
            let rt = runtime(w, h);
            for key in keys.split(' ') {
                assert!(rt.find(key).is_some(), "{w}x{h}: {key}");
            }
            assert!(rt.find("statusbar").is_none());
            let (preview, _) = rt.presented("stage/preview").expect("preview");
            assert!(preview[2] > 400.0);
        }
        let rt = runtime(1440.0, 900.0);
        assert!(rt.find("transport/play").is_some() && rt.find("timeline/toolbar/play").is_none());
        let (media, _) = rt.presented("media-panel").expect("media panel");
        assert!((metrics::MEDIA_MIN..=metrics::MEDIA_MAX).contains(&media[2]));
        for key in ["media", "canvas", "effects", "cursor", "audio", "text"] {
            assert!(rt.find(&format!("options-rail/{key}")).is_some(), "{key}");
        }
        for key in ["preview/fill", "preview/center"] {
            assert!(rt.find(key).is_some(), "{key}");
        }
        let mut rt = runtime(1440.0, 900.0);
        rt.update(|s, _| s.palette.open());
        rt.frame(0.05);
        assert!(rt.find("palette/input").is_some());
        rt.update(|s, _| s.palette.query = rune::edit::TextEdit::new("export"));
        rt.frame(0.1);
        assert!(rt.find("palette/row/export").is_some());
        assert!(rt.find("palette/row/play").is_none());
        rt.update(|s, _| {
            s.palette.close();
            s.toggle_media();
        });
        rt.frame(0.2);
        assert!(rt.find("media-panel").is_none() && rt.find("left-panel").is_none());
        assert!(rt.find("options-rail").is_some());
    }
}
