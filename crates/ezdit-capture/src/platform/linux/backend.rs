//! The Linux [`CaptureBackend`]: portal ScreenCast, PipeWire video, system audio and webcam.
use crate::platform::common::{SharedSink, WorkerHandle, forwarding_sink, shared_sink};
use crate::platform::linux::cursor::{CursorTelemetry, load_system_cursor_bank};
use crate::platform::linux::pipewire_capture::{CaptureControl, CaptureOptions};
use crate::platform::linux::portal::PortalSource;
use crate::platform::linux::system_audio::SystemAudioCapture;
use crate::platform::webcam::{WebcamParams, WebcamPixel, camera_index, start_webcam};
use crate::{
    AssetKind, AudioCapture, AudioSink, CaptureBackend, CaptureError, CaptureRequest,
    CaptureSurface, CaptureSurfaceInfo, Clock, FrameSink, SystemClock,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tracing::{info, warn};
/// Screen, system audio and webcam capture on Linux.
pub struct LinuxCaptureBackend {
    clock: Arc<dyn Clock>,
    cursor: CursorTelemetry,
    webcam_device: Option<String>,
    cursor_bank: Option<Arc<ezdit_telemetry::TemplateBank>>,
    screen: Option<CaptureControl>,
    screen_sink: Option<Arc<Mutex<FrameSink>>>,
    audio: Option<SystemAudioCapture>,
    system_audio_device: Option<String>,
    webcam: Option<WorkerHandle>,
}
impl LinuxCaptureBackend {
    /// Creates a backend that timestamps frames with a fresh system clock.
    pub fn new() -> Self {
        Self::with_clock(Arc::new(SystemClock::new()))
    }
    /// Creates a backend that stamps frames with `clock`.
    pub fn with_clock(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            cursor: CursorTelemetry::new(),
            webcam_device: None,
            cursor_bank: None,
            screen: None,
            screen_sink: None,
            audio: None,
            system_audio_device: None,
            webcam: None,
        }
    }
    /// Chooses the camera id used when the take asks for the webcam.
    pub fn with_webcam_device(mut self, device_id: Option<String>) -> Self {
        self.webcam_device = device_id;
        self
    }
    /// Chooses a loopback input, or `None` to auto-select the default sink's monitor.
    pub fn with_system_audio_device(mut self, device_id: Option<String>) -> Self {
        self.system_audio_device = device_id.filter(|id| !id.trim().is_empty());
        self
    }
    /// Returns the cursor samples collected by the screen stream.
    pub fn cursor_telemetry(&self) -> CursorTelemetry {
        self.cursor.clone()
    }
}
impl Default for LinuxCaptureBackend {
    fn default() -> Self {
        Self::new()
    }
}
impl CaptureBackend for LinuxCaptureBackend {
    fn surfaces(&self) -> Result<Vec<CaptureSurfaceInfo>, CaptureError> {
        Ok(vec![CaptureSurfaceInfo {
            id: "portal:any".to_owned(),
            name: "Share a screen or window (system picker)".to_owned(),
            kind: CaptureSurface::Monitor,
            width: 0,
            height: 0,
        }])
    }
    fn prepare(&mut self, request: &CaptureRequest) -> Result<(), CaptureError> {
        if let Some(mut previous) = self.screen.take() {
            info!("closing the previous screen capture stream before preparing a new take");
            previous.stop();
        }
        self.screen_sink = None;
        self.cursor.reset();
        self.system_audio_device = request
            .system_audio_device_id
            .clone()
            .filter(|id| !id.trim().is_empty());
        let shared: SharedSink = shared_sink(Box::new(|_| {}));
        if self.cursor_bank.is_none() {
            self.cursor_bank = load_system_cursor_bank();
        }
        let options = CaptureOptions {
            source: portal_source(request.surface_id.as_deref()),
            frame_rate: request.frame_rate.clamp(1.0, 120.0),
            clock: Arc::clone(&self.clock),
            cursor: self.cursor.clone(),
            erase_native_cursor: true,
            cursor_bank: self.cursor_bank.clone(),
        };
        let control = CaptureControl::spawn(options, forwarding_sink(&shared))?;
        self.screen = Some(control);
        self.screen_sink = Some(shared);
        info!("screen picker accepted; capture stream ready");
        Ok(())
    }
    fn start(&mut self, request: &CaptureRequest, sink: FrameSink) -> Result<(), CaptureError> {
        if self.screen.is_none() {
            self.prepare(request)?;
        }
        let Some(shared) = self.screen_sink.as_ref().cloned() else {
            return Err(CaptureError::state(
                "the screen capture stream was not prepared for this take.".to_owned(),
            ));
        };
        let begin_on_webcam = request.include_webcam;
        let sink = if begin_on_webcam
            && let Some(begin_tx) = self.screen.as_ref().map(|c| c.begin_sender())
        {
            let fired = Arc::new(AtomicBool::new(false));
            let mut inner = sink;
            let wrapped: FrameSink = Box::new(move |frame| {
                if frame.kind == AssetKind::Webcam && !fired.swap(true, Ordering::SeqCst) {
                    let _ = begin_tx.send(());
                }
                inner(frame);
            });
            wrapped
        } else {
            sink
        };
        match shared.lock() {
            Ok(mut slot) => *slot = sink,
            Err(_) => {
                return Err(CaptureError::state(
                    "the screen capture stream is unavailable.",
                ));
            }
        }
        if !begin_on_webcam && let Some(control) = self.screen.as_ref() {
            control.begin_recording();
        }
        info!("screen capture started");
        if request.include_webcam {
            let clock = Arc::clone(&self.clock);
            let timestamp: Arc<dyn Fn() -> f64 + Send + Sync> = Arc::new(move || clock.now());
            match start_webcam(
                WebcamParams::linux(
                    camera_index(self.webcam_device.as_deref()),
                    request.frame_rate,
                ),
                WebcamPixel::Rgba,
                timestamp,
                Arc::clone(&shared),
            ) {
                Ok(handle) => {
                    self.webcam = Some(handle);
                    info!("webcam capture started");
                }
                Err(error) => {
                    warn!(%error, "webcam capture could not start; recording the screen only");
                    if let Some(control) = self.screen.as_ref() {
                        control.begin_recording();
                    }
                }
            }
        }
        Ok(())
    }
    fn start_audio(&mut self, sink: AudioSink) -> Result<(), CaptureError> {
        if self.audio.is_some() {
            return Ok(());
        }
        let mut capture =
            SystemAudioCapture::open(self.system_audio_device.as_deref(), Arc::clone(&self.clock))?;
        capture.start(sink)?;
        self.audio = Some(capture);
        info!("system audio capture started");
        Ok(())
    }
    fn stop(&mut self) -> Result<(), CaptureError> {
        if let Some(mut webcam) = self.webcam.take() {
            webcam.stop();
        }
        let audio = match self.audio.take() {
            Some(mut audio) => audio.stop(),
            None => Ok(()),
        };
        self.screen_sink = None;
        if let Some(mut screen) = self.screen.take() {
            screen.stop();
        }
        audio
    }
}
fn portal_source(surface_id: Option<&str>) -> PortalSource {
    match surface_id.map(str::trim) {
        Some("portal:window") => PortalSource::Window,
        Some("portal:monitor") => PortalSource::Monitor,
        _ => PortalSource::Any,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_surface_ids_choose_the_portal_source() {
        assert_eq!(portal_source(Some("portal:monitor")), PortalSource::Monitor);
        assert_eq!(portal_source(Some("portal:window")), PortalSource::Window);
        assert_eq!(portal_source(Some("legacy-monitor-id")), PortalSource::Any);
        assert_eq!(portal_source(None), PortalSource::Any);
        let surfaces = LinuxCaptureBackend::new()
            .surfaces()
            .expect("surfaces are static");
        assert_eq!(surfaces.len(), 1, "the system dialog is the only picker");
        assert_eq!(surfaces[0].id, "portal:any");
    }
}
