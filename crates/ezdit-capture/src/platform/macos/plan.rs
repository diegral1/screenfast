//! Derives the ScreenCaptureKit / encoder shape from the captured surface.
use crate::CaptureError;
/// Frame rate used when the recorder UI does not ask for one.
pub const DEFAULT_FPS: f64 = 60.0;
/// ScreenCaptureKit accepts at most 240 frames per second.
pub const MAX_FPS: f64 = 240.0;
const MIN_DIMENSION: u32 = 2;
const MAX_BITRATE: u64 = 80_000_000;
const MIN_BITRATE: u64 = 6_000_000;
const BITS_PER_PIXEL_PER_FRAME: f64 = 0.10;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Everything the capture and encode paths must agree on.
pub struct CapturePlan {
    /// Captured width in pixels, always even.
    pub width: u32,
    /// Captured height in pixels, always even.
    pub height: u32,
    /// Frame rate requested from ScreenCaptureKit.
    pub fps: u32,
    /// Target H.264 bitrate in bits per second.
    pub video_bitrate: u32,
    /// Sample rate requested for system audio.
    pub audio_sample_rate: u32,
    /// Channel count requested for system audio.
    pub audio_channels: u16,
}
impl CapturePlan {
    /// Builds a plan for a surface of `width` x `height` pixels.
    pub fn new(width: u32, height: u32, fps: f64) -> Result<Self, CaptureError> {
        if width == 0 || height == 0 {
            return Err(CaptureError::start("the selected screen or window reports a 0×0 size. Wake the Mac and pick the source again." .to_owned()));
        }
        let width = even(width).max(MIN_DIMENSION);
        let height = even(height).max(MIN_DIMENSION);
        let fps = normalize_fps(fps);
        let bitrate = target_bitrate(width, height, fps);
        Ok(Self {
            width,
            height,
            fps,
            video_bitrate: bitrate,
            audio_sample_rate: 48_000,
            audio_channels: 2,
        })
    }
}
fn even(value: u32) -> u32 {
    value + (value % 2)
}
fn normalize_fps(fps: f64) -> u32 {
    let fps = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        DEFAULT_FPS
    };
    fps.round().clamp(1.0, MAX_FPS) as u32
}
fn target_bitrate(width: u32, height: u32, fps: u32) -> u32 {
    let pixels = u64::from(width) * u64::from(height);
    let raw = (pixels as f64 * f64::from(fps) * BITS_PER_PIXEL_PER_FRAME) as u64;
    u32::try_from(raw.clamp(MIN_BITRATE, MAX_BITRATE)).unwrap_or(u32::MAX)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plans_round_up_clamp_and_bound_their_outputs() {
        let plan = CapturePlan::new(1919, 1081, 60.0).expect("valid plan");
        assert_eq!((plan.width, plan.height), (1920, 1082));
        assert_eq!(CapturePlan::new(1, 1, 60.0).expect("valid").width, 2);
        let error = CapturePlan::new(0, 1080, 60.0).expect_err("empty display must fail");
        let message = error.to_string();
        assert!(message.contains("0×0") && message.contains("pick the source again"));
        assert_eq!(normalize_fps(59.94), 60);
        assert_eq!(normalize_fps(0.0), 60);
        assert_eq!(normalize_fps(1_000.0), 240);
        assert_eq!(normalize_fps(0.4), 1);
        let small = CapturePlan::new(640, 480, 30.0).expect("valid plan");
        let large = CapturePlan::new(6016, 3384, 60.0).expect("valid plan");
        assert_eq!(small.video_bitrate, MIN_BITRATE as u32);
        assert_eq!(large.video_bitrate, MAX_BITRATE as u32);
        let mid = CapturePlan::new(1920, 1080, 60.0).expect("valid plan");
        assert!(mid.video_bitrate > 12_000_000 && mid.video_bitrate < 13_000_000);
        assert_eq!((mid.audio_sample_rate, mid.audio_channels), (48_000, 2));
    }
}
