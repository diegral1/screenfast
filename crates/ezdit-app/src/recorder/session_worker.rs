use super::encode::FfmpegEncoderFactory;
use super::hud::{HudState, overlay_rect};
use super::state::{Devices, HudMode, SurfaceItem};
use ezdit_capture::{
    CaptureBackend, CaptureError, CaptureSurface, Clock, CpalMicCapture, InputTelemetryProvider,
    RecorderPhase, RecordingOptions, RecordingResult, RecordingSession, RecordingSnapshot,
    SessionConfig, SystemClock, list_devices,
};
use rune::Waker;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;
use std::{path::PathBuf, sync::Arc};
pub(crate) enum RecorderCommand {
    RefreshSources,
    Start {
        options: Box<RecordingOptions>,
        media_dir: PathBuf,
        phone_camera: Option<Arc<ezdit_capture::PhoneCameraServer>>,
    },
    TogglePause,
    Stop,
    Cancel,
}
pub(crate) enum RecorderEvent {
    Catalog {
        surfaces: Vec<SurfaceItem>,
        devices: Devices,
    },
    Snapshot(Box<RecordingSnapshot>),
    Finished(Box<RecordingResult>),
    Cancelled,
    Failed(String),
}
#[cfg(target_os = "linux")]
type CursorHandle = Option<ezdit_capture::CursorTelemetry>;
#[cfg(not(target_os = "linux"))]
type CursorHandle = Option<()>;
fn send(events: &Sender<RecorderEvent>, wake: Option<&Waker>, event: RecorderEvent) {
    let _ = events.send(event);
    if let Some(wake) = wake {
        wake();
    }
}
pub(crate) fn run(
    commands: Receiver<RecorderCommand>,
    events: Sender<RecorderEvent>,
    wake: Option<Waker>,
) {
    let mut session: Option<RecordingSession> = None;
    let mut cursor_handle: CursorHandle = None;
    let mut current_media_dir: Option<PathBuf> = None;
    let mut hud_mask_enabled = false;
    let mut last_key = String::new();
    let emit = |session: &RecordingSession, last_key: &mut String| {
        let snapshot = session.snapshot().clone();
        let key = format!(
            "{:?}|{}|{:.1}|{}",
            snapshot.phase,
            snapshot.countdown,
            snapshot.elapsed,
            snapshot.warnings.len()
        );
        if key != *last_key {
            *last_key = key;
            send(
                &events,
                wake.as_ref(),
                RecorderEvent::Snapshot(Box::new(snapshot)),
            );
        }
    };
    let fail = |error: String| send(&events, wake.as_ref(), RecorderEvent::Failed(error));
    loop {
        let timeout = Duration::from_millis(if session.is_some() { 100 } else { 1000 });
        match commands.recv_timeout(timeout) {
            Ok(RecorderCommand::RefreshSources) => {
                let backend = platform_backend();
                match backend.surfaces() {
                    Ok(infos) => {
                        let surfaces: Vec<SurfaceItem> = infos
                            .iter()
                            .map(|info| match info.kind {
                                CaptureSurface::Monitor => SurfaceItem::screen(
                                    info.id.clone(),
                                    info.name.clone(),
                                    info.width,
                                    info.height,
                                ),
                                _ => SurfaceItem::window(
                                    info.id.clone(),
                                    info.name.clone(),
                                    String::new(),
                                    info.width,
                                    info.height,
                                ),
                            })
                            .collect();
                        let sizes: Vec<(u32, u32)> = surfaces
                            .iter()
                            .filter(|s| s.kind == CaptureSurface::Monitor)
                            .map(|s| (s.width, s.height))
                            .collect();
                        let devices = Devices::from_catalog(&list_devices());
                        send(
                            &events,
                            wake.as_ref(),
                            RecorderEvent::Catalog { surfaces, devices },
                        );
                        super::encode::prewarm_encoder();
                        let mut seen = std::collections::HashSet::new();
                        for (width, height) in sizes {
                            if (width, height) != (0, 0) && seen.insert((width, height)) {
                                super::encode::prewarm_encoder_for(width, height, 60.0);
                            }
                        }
                    }
                    Err(error) => fail(error.to_string()),
                }
            }
            Ok(RecorderCommand::Start {
                options,
                media_dir,
                phone_camera,
            }) => {
                if let Some(mut old) = session.take() {
                    let _ = old.cancel();
                }
                last_key.clear();
                let next_hud_mask = options.floating_panel == Some(true)
                    && options.hud_capture_excluded == Some(false);
                current_media_dir = Some(media_dir.clone());
                super::encode::prewarm_encoder();
                match start_session(
                    *options,
                    media_dir,
                    phone_camera,
                    events.clone(),
                    wake.clone(),
                ) {
                    Ok((mut fresh, handle)) => {
                        cursor_handle = handle;
                        hud_mask_enabled = next_hud_mask;
                        record_hud_if_needed(&mut fresh, hud_mask_enabled);
                        emit(&fresh, &mut last_key);
                        session = Some(fresh);
                    }
                    Err(CaptureError::Cancelled) => {
                        send(&events, wake.as_ref(), RecorderEvent::Cancelled)
                    }
                    Err(error) => fail(error.to_string()),
                }
            }
            Ok(RecorderCommand::TogglePause) => {
                if let Some(active) = session.as_mut() {
                    active.toggle_pause();
                    emit(active, &mut last_key);
                }
            }
            Ok(RecorderCommand::Stop) => {
                if let Some(mut active) = session.take() {
                    match active.stop() {
                        Ok(Some(mut result)) => {
                            #[cfg(target_os = "linux")]
                            if let Some(cursor) = cursor_handle.take() {
                                apply_cursor_samples(&mut result.telemetry, &cursor);
                                if let Some(media_dir) = current_media_dir.as_ref() {
                                    rewrite_telemetry_sidecars(media_dir, &result);
                                }
                            }
                            #[cfg(not(target_os = "linux"))]
                            let _ = &cursor_handle;
                            if let Some(media_dir) = current_media_dir.as_ref() {
                                let outcome = super::encode::mux_take_audio(&mut result, media_dir);
                                if outcome.screen_embedded || outcome.webcam_embedded {
                                    tracing::info!(
                                        screen_embedded = outcome.screen_embedded,
                                        webcam_embedded = outcome.webcam_embedded,
                                        "recording audio embedded into video clips"
                                    );
                                }
                            }
                            send(
                                &events,
                                wake.as_ref(),
                                RecorderEvent::Finished(Box::new(result)),
                            );
                        }
                        Ok(None) => {
                            fail("The take ended before any frames were recorded.".to_owned())
                        }
                        Err(error) => fail(error.to_string()),
                    }
                    last_key.clear();
                    hud_mask_enabled = false;
                    cursor_handle = None;
                    current_media_dir = None;
                }
            }
            Ok(RecorderCommand::Cancel) => {
                if let Some(mut active) = session.take() {
                    let _ = active.cancel();
                    last_key.clear();
                    hud_mask_enabled = false;
                    cursor_handle = None;
                    current_media_dir = None;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some(active) = session.as_mut() {
                    let _ = active.tick();
                    record_hud_if_needed(active, hud_mask_enabled);
                    emit(active, &mut last_key);
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(mut active) = session.take() {
                    let _ = active.cancel();
                }
                return;
            }
        }
    }
}
fn record_hud_if_needed(session: &mut RecordingSession, hud_mask_enabled: bool) {
    if !hud_mask_enabled {
        return;
    }
    let snapshot = session.snapshot();
    if snapshot.phase != RecorderPhase::Recording {
        return;
    }
    let Some(size) = session.screen_size() else {
        return;
    };
    let hud_state = HudState {
        phase: snapshot.phase,
        elapsed: snapshot.elapsed,
        countdown: snapshot.countdown,
        mic: snapshot.mic_enabled,
        camera: snapshot.cam_enabled,
        mode: HudMode::CollapsedDot,
        collapsed: false,
        mic_level: 0.0,
    };
    session.record_hud_rect(overlay_rect(size, &hud_state));
}
fn start_session(
    options: RecordingOptions,
    media_dir: PathBuf,
    phone_camera: Option<Arc<ezdit_capture::PhoneCameraServer>>,
    events: Sender<RecorderEvent>,
    wake: Option<Waker>,
) -> Result<(RecordingSession, CursorHandle), CaptureError> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let mut config = SessionConfig::new(media_dir)
        .with_encoder(Arc::new(FfmpegEncoderFactory))
        .with_clock(clock.clone());
    if let Some(server) = phone_camera {
        config = config.with_phone_camera(server);
    }
    // The phone microphone arrives through the shared phone server (which may also be
    // the webcam); a local cpal input is opened only for a real microphone device.
    if options.mic && !ezdit_capture::is_phone_mic_id(options.mic_device_id.as_deref()) {
        config = config.with_mic(Box::new(CpalMicCapture::new(options.mic_device_id.clone())));
    }
    if options.telemetry
        && let Some(backend) = ezdit_input::platform_backend()
    {
        config = config.with_telemetry(Box::new(InputTelemetryProvider::new(
            backend,
            clock.clone(),
        )));
    }
    let (backend, cursor_handle) = platform_backend_for(
        Arc::clone(&clock),
        options.cam_device_id.clone(),
        options.system_audio_device_id.clone(),
    );
    let mut session = RecordingSession::new(backend, config);
    let listening = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let gate = Arc::clone(&listening);
    let listener_wake = wake.clone();
    session.subscribe(move |snapshot| {
        if gate.load(std::sync::atomic::Ordering::Relaxed) {
            send(
                &events,
                listener_wake.as_ref(),
                RecorderEvent::Snapshot(Box::new(snapshot.clone())),
            );
        }
    });
    let started = session.start(&options);
    listening.store(false, std::sync::atomic::Ordering::Relaxed);
    started?;
    Ok((session, cursor_handle))
}
fn platform_backend_for(
    clock: Arc<dyn Clock>,
    camera: Option<String>,
    system_audio: Option<String>,
) -> (Box<dyn CaptureBackend>, CursorHandle) {
    #[cfg(target_os = "linux")]
    {
        let backend = ezdit_capture::LinuxCaptureBackend::with_clock(clock)
            .with_webcam_device(camera)
            .with_system_audio_device(system_audio);
        let handle = Some(backend.cursor_telemetry());
        (Box::new(backend), handle)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (clock, camera, system_audio);
        (new_backend(), None)
    }
}
#[cfg(target_os = "linux")]
fn consistent_vision_samples(
    track: &ezdit_core::TelemetryTrack,
    samples: &[ezdit_capture::CursorSample],
) -> Vec<ezdit_telemetry::AbsoluteSample> {
    use ezdit_core::TelemetryEvent;
    let mut pointer: Vec<(f64, f64, f64)> = track
        .events
        .iter()
        .filter_map(|e| match e {
            TelemetryEvent::Move { t, x, y }
            | TelemetryEvent::Down { t, x, y, .. }
            | TelemetryEvent::Up { t, x, y, .. }
            | TelemetryEvent::Wheel { t, x, y, .. } => Some((*t, *x, *y)),
            _ => None,
        })
        .collect();
    if pointer.is_empty() || samples.is_empty() {
        return Vec::new();
    }
    pointer.sort_by(|a, b| a.0.total_cmp(&b.0));
    let dead_at = |t: f64| -> (f64, f64) {
        match pointer.binary_search_by(|probe| probe.0.total_cmp(&t)) {
            Ok(index) => (pointer[index].1, pointer[index].2),
            Err(0) => (pointer[0].1, pointer[0].2),
            Err(index) => (pointer[index - 1].1, pointer[index - 1].2),
        }
    };
    let to_absolute = |s: &ezdit_capture::CursorSample| ezdit_telemetry::AbsoluteSample {
        t: s.t,
        x: s.x,
        y: s.y,
        confidence: 0.8,
        shape: s.shape,
    };
    let mut accepted: Vec<ezdit_telemetry::AbsoluteSample> = Vec::new();
    for sample in samples {
        let Some(last) = accepted.last() else {
            accepted.push(to_absolute(sample));
            continue;
        };
        let pointer_gap = match pointer.binary_search_by(|probe| probe.0.total_cmp(&sample.t)) {
            Ok(at) => sample.t - pointer[at].0,
            Err(0) => f64::INFINITY,
            Err(at) => sample.t - pointer[at - 1].0,
        };
        if pointer_gap > 0.5 {
            accepted.push(to_absolute(sample));
            continue;
        }
        let (dead_from_x, dead_from_y) = dead_at(last.t);
        let (dead_to_x, dead_to_y) = dead_at(sample.t);
        let dead_delta = (dead_to_x - dead_from_x, dead_to_y - dead_from_y);
        let sample_delta = (sample.x - last.x, sample.y - last.y);
        let dead_mag = dead_delta.0.hypot(dead_delta.1);
        let sample_mag = sample_delta.0.hypot(sample_delta.1);
        let agrees = if dead_mag < 0.01 {
            sample_mag < 0.02
        } else if sample_mag < 0.005 {
            false
        } else {
            let dot = (dead_delta.0 * sample_delta.0 + dead_delta.1 * sample_delta.1)
                / (dead_mag * sample_mag);
            let ratio = sample_mag / dead_mag;
            dot > 0.5 && (0.2..=5.0).contains(&ratio)
        };
        if agrees {
            accepted.push(to_absolute(sample));
        }
    }
    accepted
}
#[cfg(target_os = "linux")]
fn apply_cursor_samples(
    track: &mut ezdit_core::TelemetryTrack,
    cursor: &ezdit_capture::CursorTelemetry,
) {
    let spa = cursor.samples();
    if spa.is_empty() {
        let absolute = consistent_vision_samples(track, &cursor.vision_samples());
        if absolute.len() < 3 {
            tracing::info!(
                mode = ?cursor.mode(),
                consistent = absolute.len(),
                "no trusted absolute cursor measurements; keeping the relative track"
            );
            return;
        }
        tracing::info!(
            mode = ?cursor.mode(),
            samples = absolute.len(),
            "re-anchoring telemetry onto cursor-vision measurements"
        );
        *track = ezdit_telemetry::reanchor_track(track, &absolute);
        return;
    }
    let absolute: Vec<ezdit_telemetry::AbsoluteSample> = spa
        .iter()
        .map(|s| ezdit_telemetry::AbsoluteSample {
            t: s.t,
            x: s.x,
            y: s.y,
            confidence: [0.65, 1.0][s.visible as usize],
            shape: s.shape,
        })
        .collect();
    tracing::info!(
        mode = ?cursor.mode(),
        samples = absolute.len(),
        "re-anchoring telemetry onto SPA cursor metadata"
    );
    *track = ezdit_telemetry::reanchor_track(track, &absolute);
}
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn rewrite_telemetry_sidecars(media_dir: &std::path::Path, result: &RecordingResult) {
    let Ok(bytes) = serde_json::to_vec(&result.telemetry) else {
        return;
    };
    if let Some(file_name) = result.telemetry_file.as_ref() {
        let _ = std::fs::write(media_dir.join(file_name), &bytes);
    }
    let canonical = media_dir.parent().map(|root| root.join("telemetry"));
    if media_dir.file_name().is_some_and(|n| n == "media")
        && let Some(dir) = canonical
        && std::fs::create_dir_all(&dir).is_ok()
    {
        let _ = std::fs::write(dir.join(format!("{}.json", result.screen.id)), &bytes);
    }
}
pub(crate) fn platform_backend() -> Box<dyn CaptureBackend> {
    platform_backend_for(Arc::new(SystemClock::new()), None, None).0
}
#[cfg(not(target_os = "linux"))]
fn new_backend() -> Box<dyn CaptureBackend> {
    #[cfg(target_os = "linux")]
    {
        Box::new(ezdit_capture::LinuxCaptureBackend::new())
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(ezdit_capture::MacCaptureBackend::new())
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(ezdit_capture::WindowsCaptureBackend::new())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        Box::new(UnsupportedBackend)
    }
}
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
struct UnsupportedBackend;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
impl CaptureBackend for UnsupportedBackend {
    fn surfaces(&self) -> Result<Vec<ezdit_capture::CaptureSurfaceInfo>, CaptureError> {
        Err(CaptureError::Start {
            message: "screen recording is not available on this platform yet.".to_owned(),
        })
    }
    fn start(
        &mut self,
        _request: &ezdit_capture::CaptureRequest,
        _sink: ezdit_capture::FrameSink,
    ) -> Result<(), CaptureError> {
        Err(CaptureError::Start {
            message: "screen recording is not available on this platform yet.".to_owned(),
        })
    }
    fn stop(&mut self) -> Result<(), CaptureError> {
        Ok(())
    }
}
