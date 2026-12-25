//! The macOS [`CaptureBackend`]: ScreenCaptureKit for screen and system audio, nokhwa for the
use crate::platform::common::WorkerHandle;
use crate::platform::macos::content;
use crate::platform::macos::output::{CaptureOutput, SharedAudioSlot};
use crate::platform::macos::permissions::{Permission, camera_permission};
use crate::platform::macos::{plan::CapturePlan, stream};
use crate::state::{Clock, SystemClock};
use crate::{
    AudioSink, CaptureBackend, CaptureError, CaptureRequest, CaptureSurfaceInfo, FrameSink,
};
use objc2::rc::Retained;
use objc2_screen_capture_kit::SCStream;
use std::sync::{Arc, Mutex};
struct SendStream(Retained<SCStream>);
// SAFETY: the wrapper only carries the stream to the session thread so `stop` can be called there;
unsafe impl Send for SendStream {}
struct Running {
    stream: SendStream,
    output: Retained<CaptureOutput>,
    audio_enabled: bool,
    webcam: Option<WorkerHandle>,
}
pub struct MacCaptureBackend {
    clock: Arc<dyn Clock>,
    running: Option<Running>,
}
impl MacCaptureBackend {
    pub fn new() -> Self {
        Self {
            clock: Arc::new(SystemClock::new()),
            running: None,
        }
    }
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }
    pub fn camera_permission(&self) -> Permission {
        camera_permission()
    }
    fn warn(&self, message: impl Into<String>) {
        let message = message.into();
        tracing::warn!(%message, "macOS capture warning");
    }
}
impl Default for MacCaptureBackend {
    fn default() -> Self {
        Self::new()
    }
}
impl CaptureBackend for MacCaptureBackend {
    fn surfaces(&self) -> Result<Vec<CaptureSurfaceInfo>, CaptureError> {
        content::surfaces()
    }
    fn start(&mut self, request: &CaptureRequest, sink: FrameSink) -> Result<(), CaptureError> {
        if self.running.is_some() {
            return Err(CaptureError::state(
                "a screen capture is already running. Stop it before starting another.".to_owned(),
            ));
        }
        for warning in content::permission_warnings(request.include_webcam) {
            self.warn(warning);
        }
        let content = content::shareable_content()?;
        let resolved = content::resolve_surface(&content, request.surface_id.as_deref())?;
        let plan = CapturePlan::new(resolved.width, resolved.height, request.frame_rate)?;
        let frames = crate::platform::common::shared_sink(sink);
        let audio_slot: SharedAudioSlot = Arc::new(Mutex::new(None));
        let output = CaptureOutput::new(
            Arc::clone(&frames),
            Arc::clone(&audio_slot),
            self.clock.now(),
        );
        let audio_enabled = request.include_system_audio && content::system_audio_supported();
        if request.include_system_audio && !audio_enabled {
            self.warn(
                "System audio needs macOS 13 or newer. This take records the screen without it.",
            );
        }
        let configuration = stream::configuration(&plan, audio_enabled)?;
        let stream = stream::make_stream(&resolved.filter, &configuration, &output, audio_enabled)?;
        stream::start(&stream)?;
        let webcam = if request.include_webcam {
            let clock = Arc::clone(&self.clock);
            let timestamp: Arc<dyn Fn() -> f64 + Send + Sync> = Arc::new(move || clock.now());
            match crate::platform::webcam::start_webcam(
                crate::platform::webcam::WebcamParams::stills(0),
                crate::platform::webcam::WebcamPixel::Rgb,
                timestamp,
                Arc::clone(&frames),
            ) {
                Ok(handle) => Some(handle),
                Err(error) => {
                    self.warn(format!(
                        "The webcam could not start ({error}); the take records the screen only."
                    ));
                    None
                }
            }
        } else {
            None
        };
        self.running = Some(Running {
            stream: SendStream(stream),
            output,
            audio_enabled,
            webcam,
        });
        Ok(())
    }
    fn start_audio(&mut self, sink: AudioSink) -> Result<(), CaptureError> {
        let Some(running) = self.running.as_ref() else {
            return Err(CaptureError::state(
                "system audio was requested before the screen started; start the take first."
                    .to_owned(),
            ));
        };
        if !running.audio_enabled {
            return Err(CaptureError::start(if content::system_audio_supported() {
                "this take was started without system audio. Start a new take with desktop audio enabled." .to_owned()
            } else {
                "system audio needs macOS 13 or newer. Update macOS, or record the microphone instead." .to_owned()
            }));
        }
        if running.output.has_audio() {
            return Ok(());
        }
        running.output.attach_audio(sink);
        Ok(())
    }
    fn stop(&mut self) -> Result<(), CaptureError> {
        let Some(running) = self.running.take() else {
            return Ok(());
        };
        let stop_result = stream::stop(&running.stream.0);
        if let Some(mut webcam) = running.webcam {
            webcam.stop();
        }
        drop(running.output);
        stop_result
    }
}
pub fn backend() -> Box<dyn CaptureBackend> {
    Box::new(MacCaptureBackend::new())
}
