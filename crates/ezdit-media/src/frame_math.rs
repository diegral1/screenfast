//! Pure frame math shared by the provider, the cache and tests.
use ezdit_core::AssetId;
pub(crate) const DEFAULT_FRAME_CACHE_BYTES: usize = 48 * 1024 * 1024;
pub(crate) const DEFAULT_FRAME_CACHE_ENTRIES: usize = 96;
pub(crate) const DEFAULT_LOOK_AHEAD_FRAMES: usize = 6;
pub(crate) const MAX_PREVIEW_LEAD_SECS: f64 = 1.15;
/// Behind-playhead frames are already played; protect only ~3–4 frames of slack.
pub(crate) const PROTECTED_SLACK_SECS: f64 = 0.06;
const EPSILON: f64 = 1e-4;
pub(crate) fn preview_lead_secs(fps: f64, look_ahead_frames: usize) -> f64 {
    let step = if fps.is_finite() && fps > 0.0 {
        1.0 / fps
    } else {
        1.0 / 30.0
    };
    (step * look_ahead_frames as f64).min(MAX_PREVIEW_LEAD_SECS)
}
pub(crate) fn protected_window(playhead: f64, lead_secs: f64) -> (f64, f64) {
    if !playhead.is_finite() {
        return (0.0, 0.0);
    }
    let lead = if lead_secs.is_finite() {
        lead_secs.max(0.0)
    } else {
        0.0
    };
    ((playhead - PROTECTED_SLACK_SECS).max(0.0), playhead + lead)
}
/// A decoded frame's span on the source timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameSpan {
    /// Presentation timestamp in seconds.
    pub timestamp: f64,
    /// Frame duration in seconds.
    pub duration: f64,
}
/// Approximate decoded size: YUV 4:2:0 is 1.5 bytes per pixel.
pub fn estimate_frame_bytes(width: u32, height: u32) -> usize {
    let pixels = u64::from(width) * u64::from(height);
    usize::try_from(pixels.saturating_mul(3) / 2)
        .unwrap_or(usize::MAX)
        .max(1)
}
/// Cache key for an asset frame at a presentation timestamp (microsecond-rounded).
pub fn frame_key(asset: &AssetId, timestamp: f64) -> String {
    format!(
        "{}#{}",
        asset.as_str(),
        (timestamp.max(0.0) * 1e6).round() as i64
    )
}
/// Clamps a requested time into `[0, duration)`.
pub fn clamp_time(time: f64, duration: f64) -> f64 {
    if !time.is_finite() || duration.is_nan() || duration <= 0.0 {
        return 0.0;
    }
    time.clamp(0.0, (duration - EPSILON).max(0.0))
}
/// Does the decoded frame cover `time`?
pub fn frame_covers(frame: FrameSpan, time: f64) -> bool {
    time >= frame.timestamp - EPSILON && time < frame.timestamp + frame.duration.max(0.0) + EPSILON
}
/// Timestamps for look-ahead decoding, starting at the next frame boundary.
pub fn plan_prefetch_times(from_time: f64, fps: f64, count: usize) -> Vec<f64> {
    if !fps.is_finite() || fps <= 0.0 || count == 0 {
        return Vec::new();
    }
    let first = (from_time.max(0.0) * fps + 1e-6).ceil() / fps;
    (0..count)
        .map(|i| ((first + i as f64 / fps) * 1e6).round() / 1e6)
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_lead_window_and_key() {
        for fps in [10.19, f64::NAN] {
            assert!(
                (preview_lead_secs(fps, 48) - MAX_PREVIEW_LEAD_SECS).abs() < 1e-9,
                "fps {fps}"
            );
        }
        for (fps, frames, expected) in [
            (60.0, 0, 0.0),
            (60.0, 48, 0.8),
            (60.0, 6, 0.1),
            (30.0, 12, 0.4),
            (10.0, 12, 1.15),
        ] {
            assert!(
                (preview_lead_secs(fps, frames) - expected).abs() < 1e-9,
                "{fps}x{frames}"
            );
        }
        assert_eq!(protected_window(5.0, 1.15), (4.94, 6.15));
        assert_eq!(protected_window(f64::NAN, 1.15), (0.0, 0.0));
        assert_eq!(
            frame_key(&AssetId::from("asset-1"), 1.234_567_89),
            "asset-1#1234568"
        );
    }
}
