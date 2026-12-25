//! The one nokhwa webcam loop for every platform.
use crate::platform::common::{SharedSink, WorkerHandle, deliver, wait_ready};
use crate::platform::pixel::rgb_to_rgba;
use crate::{AssetKind, CaptureError, CapturedFrame};
use nokhwa::Camera;
#[cfg(target_os = "macos")]
use nokhwa::pixel_format::RgbFormat;
use nokhwa::pixel_format::{FormatDecoder, RgbAFormat};
use nokhwa::utils::{
    CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebcamPixel {
    Rgba,
    #[cfg(target_os = "macos")]
    Rgb,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct WebcamParams {
    pub(crate) device_index: u32,
    pub(crate) frame_rate: f64,
    pub(crate) closest_720p: bool,
    pub(crate) min_interval: Duration,
    pub(crate) max_frame_errors: u32,
    pub(crate) error_retry: Duration,
    pub(crate) break_on_decode_error: bool,
    pub(crate) open_timeout: Duration,
}
impl WebcamParams {
    pub(crate) fn linux(device_index: u32, frame_rate: f64) -> Self {
        Self {
            device_index,
            frame_rate,
            closest_720p: true,
            min_interval: Duration::ZERO,
            max_frame_errors: 30,
            error_retry: Duration::from_millis(33),
            break_on_decode_error: true,
            open_timeout: Duration::from_secs(5),
        }
    }
    #[cfg(any(target_os = "windows", test))]
    pub(crate) fn paced(device_index: u32, frame_rate: f64) -> Self {
        Self {
            device_index,
            frame_rate,
            closest_720p: false,
            min_interval: Duration::from_secs_f64(1.0 / frame_rate.clamp(1.0, 120.0)),
            max_frame_errors: u32::MAX,
            error_retry: Duration::from_millis(10),
            break_on_decode_error: false,
            open_timeout: Duration::from_secs(10),
        }
    }
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn stills(device_index: u32) -> Self {
        Self {
            device_index,
            frame_rate: 30.0,
            closest_720p: false,
            min_interval: Duration::from_millis(1_000 / 30),
            max_frame_errors: 1,
            error_retry: Duration::ZERO,
            break_on_decode_error: true,
            open_timeout: Duration::from_secs(5),
        }
    }
}
pub(crate) fn camera_index(device_id: Option<&str>) -> u32 {
    device_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .and_then(|id| id.parse::<u32>().ok())
        .unwrap_or(0)
}
pub(crate) fn start_webcam(
    params: WebcamParams,
    pixel: WebcamPixel,
    timestamp: Arc<dyn Fn() -> f64 + Send + Sync>,
    sink: SharedSink,
) -> Result<WorkerHandle, CaptureError> {
    let stop = WorkerHandle::stop_flag();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let thread_stop = Arc::clone(&stop);
    let thread = std::thread::Builder::new()
        .name("ezdit-webcam".to_owned())
        .spawn(move || {
            let run = |ready: Sender<Result<(), CaptureError>>| match pixel {
                WebcamPixel::Rgba => {
                    run_typed::<RgbAFormat>(params, false, timestamp, sink, thread_stop, ready)
                }
                #[cfg(target_os = "macos")]
                WebcamPixel::Rgb => {
                    run_typed::<RgbFormat>(params, true, timestamp, sink, thread_stop, ready)
                }
            };
            run(ready_tx);
        })
        .map_err(|error| {
            CaptureError::start(format!("the webcam worker could not start: {error}"))
        })?;
    match wait_ready(ready_rx, "webcam", params.open_timeout) {
        Ok(()) => Ok(WorkerHandle::new(stop, thread)),
        Err(error) => {
            stop.store(true, Ordering::SeqCst);
            let _ = thread.join();
            Err(error)
        }
    }
}
fn requested<F: FormatDecoder>(params: &WebcamParams) -> RequestedFormat<'_> {
    if params.closest_720p {
        let fps = params.frame_rate.clamp(1.0, 60.0).round() as u32;
        RequestedFormat::new::<F>(RequestedFormatType::Closest(CameraFormat::new(
            Resolution::new(1280, 720),
            FrameFormat::YUYV,
            fps,
        )))
    } else {
        RequestedFormat::new::<F>(RequestedFormatType::AbsoluteHighestFrameRate)
    }
}
fn run_typed<F: FormatDecoder>(
    params: WebcamParams,
    convert_rgb: bool,
    timestamp: Arc<dyn Fn() -> f64 + Send + Sync>,
    sink: SharedSink,
    stop: Arc<std::sync::atomic::AtomicBool>,
    ready: Sender<Result<(), CaptureError>>,
) {
    let mut camera = match Camera::new(
        CameraIndex::Index(params.device_index),
        requested::<F>(&params),
    ) {
        Ok(camera) => camera,
        Err(error) => {
            let _ = ready.send(Err(CaptureError::start(format!(
                    "the webcam could not be opened: {error}. Close other apps using the camera, or record without the webcam."
                ))));
            return;
        }
    };
    if let Err(error) = camera.open_stream() {
        let _ = ready.send(Err(CaptureError::start(format!(
            "the webcam stream could not start: {error}. Reconnect the camera or record without it."
        ))));
        return;
    }
    tracing::info!(
        resolution = ?camera.resolution(),
        frame_rate = camera.frame_rate(),
        "webcam opened"
    );
    let _ = ready.send(Ok(()));
    let mut errors = 0_u32;
    let mut last_sent: Option<Instant> = None;
    while !stop.load(Ordering::Relaxed) {
        let buffer = match camera.frame() {
            Ok(buffer) => {
                errors = 0;
                buffer
            }
            Err(error) => {
                errors += 1;
                if errors >= params.max_frame_errors {
                    tracing::warn!(%error, "the webcam stopped delivering frames");
                    break;
                }
                tracing::debug!(%error, "webcam frame read failed; retrying");
                if !params.error_retry.is_zero() {
                    std::thread::sleep(params.error_retry);
                }
                continue;
            }
        };
        if !params.min_interval.is_zero()
            && last_sent.is_some_and(|last| last.elapsed() < params.min_interval)
        {
            continue;
        }
        let image = match buffer.decode_image::<F>() {
            Ok(image) => image,
            Err(error) => {
                tracing::warn!(%error, "the webcam frame could not be converted to RGBA");
                if params.break_on_decode_error {
                    break;
                }
                continue;
            }
        };
        last_sent = Some(Instant::now());
        let (width, height) = (image.width(), image.height());
        if width == 0 || height == 0 {
            continue;
        }
        let raw = image.into_raw();
        let rgba = if convert_rgb {
            let mut out = Vec::new();
            match rgb_to_rgba(&raw, &mut out) {
                Ok(()) => out,
                Err(_) => continue,
            }
        } else {
            raw
        };
        deliver(
            &sink,
            CapturedFrame {
                timestamp: timestamp(),
                kind: AssetKind::Webcam,
                width,
                height,
                rgba,
            },
        );
    }
    let _ = camera.stop_stream();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_ids_fall_back_and_platform_policies_keep_pacing() {
        assert_eq!(camera_index(None), 0);
        assert_eq!(camera_index(Some("  ")), 0);
        assert_eq!(camera_index(Some("not-a-number")), 0);
        assert_eq!(camera_index(Some("2")), 2);
        let linux = WebcamParams::linux(1, 30.0);
        assert!(linux.closest_720p && linux.min_interval.is_zero());
        assert_eq!(linux.max_frame_errors, 30);
        let paced = WebcamParams::paced(0, 60.0);
        assert!(!paced.closest_720p && !paced.break_on_decode_error);
        assert!((paced.min_interval.as_secs_f64() - 1.0 / 60.0).abs() < 1e-6);
        assert_eq!(WebcamParams::stills(0).max_frame_errors, 1);
    }
}
