//! Windows capture backend: Windows Graphics Capture, WASAPI loopback and nokhwa webcam.
#![allow(unsafe_code)]
mod protocol;
mod surfaces;
mod wasapi;
mod wgc;
pub(crate) use crate::platform::common::SharedSink;
use crate::{
    AudioSink, CaptureBackend, CaptureError, CaptureRequest, CaptureSurfaceInfo, FrameSink,
};
use protocol::parse_surface_id;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::Graphics::Capture::GraphicsCaptureItem;
pub struct WindowsCaptureBackend {
    origin_qpc: f64,
    video_stop: Arc<AtomicBool>,
    audio_stop: Arc<AtomicBool>,
    video: Option<crate::platform::common::WorkerHandle>,
    webcam: Option<crate::platform::common::WorkerHandle>,
    audio: Option<crate::platform::common::WorkerHandle>,
    picked_item: Option<GraphicsCaptureItem>,
}
impl WindowsCaptureBackend {
    pub fn new() -> Self {
        Self {
            origin_qpc: qpc_seconds().unwrap_or(0.0),
            video_stop: Arc::new(AtomicBool::new(false)),
            audio_stop: Arc::new(AtomicBool::new(false)),
            video: None,
            webcam: None,
            audio: None,
            picked_item: None,
        }
    }
    fn stop_video(&mut self) {
        self.video_stop.store(true, Ordering::SeqCst);
        for mut handle in [self.video.take(), self.webcam.take()]
            .into_iter()
            .flatten()
        {
            handle.stop();
        }
    }
    fn stop_audio(&mut self) {
        self.audio_stop.store(true, Ordering::SeqCst);
        if let Some(mut handle) = self.audio.take() {
            handle.stop();
        }
    }
}
impl Default for WindowsCaptureBackend {
    fn default() -> Self {
        Self::new()
    }
}
impl CaptureBackend for WindowsCaptureBackend {
    fn surfaces(&self) -> Result<Vec<CaptureSurfaceInfo>, CaptureError> {
        Ok(vec![surfaces::picker_surface()])
    }
    fn prepare(&mut self, request: &CaptureRequest) -> Result<(), CaptureError> {
        self.picked_item = None;
        if !protocol::wants_system_picker(request.surface_id.as_deref()) {
            return Ok(());
        }
        let item = wgc::pick_item_blocking()?;
        tracing::info!("Windows capture picker selected a screen or window");
        self.picked_item = Some(item);
        Ok(())
    }
    fn start(&mut self, request: &CaptureRequest, sink: FrameSink) -> Result<(), CaptureError> {
        self.stop_video();
        self.video_stop = Arc::new(AtomicBool::new(false));
        let source = if let Some(item) = self.picked_item.take() {
            wgc::CaptureSource::Item(item)
        } else if protocol::wants_system_picker(request.surface_id.as_deref()) {
            wgc::CaptureSource::Item(wgc::pick_item_blocking()?)
        } else {
            wgc::CaptureSource::Target(parse_surface_id(request.surface_id.as_deref())?)
        };
        let stop = Arc::clone(&self.video_stop);
        let origin = self.origin_qpc;
        let frame_rate = request.frame_rate;
        let sink: SharedSink = crate::platform::common::shared_sink(sink);
        let screen_sink = Arc::clone(&sink);
        let video = match crate::platform::common::spawn_ready(
            "ezdit-wgc",
            Duration::from_secs(10),
            "screen capture",
            move |ready_tx| wgc::run(source, frame_rate, origin, screen_sink, stop, ready_tx),
        ) {
            Ok(handle) => handle,
            Err(error) => {
                self.video_stop.store(true, Ordering::SeqCst);
                return Err(error);
            }
        };
        self.video = Some(crate::platform::common::WorkerHandle::new(
            Arc::clone(&self.video_stop),
            video,
        ));
        if request.include_webcam {
            let origin = self.origin_qpc;
            let timestamp: Arc<dyn Fn() -> f64 + Send + Sync> =
                Arc::new(move || (qpc_seconds().unwrap_or(origin) - origin).max(0.0));
            match crate::platform::webcam::start_webcam(
                crate::platform::webcam::WebcamParams::paced(0, frame_rate),
                crate::platform::webcam::WebcamPixel::Rgba,
                timestamp,
                Arc::clone(&sink),
            ) {
                Ok(handle) => self.webcam = Some(handle),
                Err(error) => tracing::warn!(%error, "webcam capture did not start"),
            }
        }
        Ok(())
    }
    fn start_audio(&mut self, sink: AudioSink) -> Result<(), CaptureError> {
        self.stop_audio();
        self.audio_stop = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&self.audio_stop);
        let origin = self.origin_qpc;
        let handle = match crate::platform::common::spawn_ready(
            "ezdit-wasapi",
            Duration::from_secs(10),
            "system audio",
            move |ready_tx| wasapi::run(sink, stop, origin, ready_tx),
        ) {
            Ok(handle) => handle,
            Err(error) => {
                self.audio_stop.store(true, Ordering::SeqCst);
                return Err(error);
            }
        };
        self.audio = Some(crate::platform::common::WorkerHandle::new(
            Arc::clone(&self.audio_stop),
            handle,
        ));
        Ok(())
    }
    fn stop(&mut self) -> Result<(), CaptureError> {
        self.stop_video();
        self.stop_audio();
        self.picked_item = None;
        Ok(())
    }
}
pub(crate) fn qpc_seconds() -> Option<f64> {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    let mut counter = 0_i64;
    let mut frequency = 0_i64;
    // SAFETY: both out-parameters are valid stack slots.
    unsafe {
        QueryPerformanceCounter(&mut counter).ok()?;
        QueryPerformanceFrequency(&mut frequency).ok()?;
    }
    if frequency <= 0 {
        return None;
    }
    Some(counter as f64 / frequency as f64)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qpc_is_monotonic() {
        let first = qpc_seconds().expect("QPC is available on Windows");
        let second = qpc_seconds().expect("QPC is available on Windows");
        assert!(second >= first);
        assert!(first > 0.0);
    }
}
