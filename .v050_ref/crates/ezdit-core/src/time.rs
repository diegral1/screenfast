//! Timeline time helpers. Time on the timeline is always `f64` seconds.

/// Shortest duration the editor accepts for a clip or block.
pub const MIN_DURATION: f64 = 0.01;

/// Default project canvas size used by the demo project.
pub const DEFAULT_CANVAS_WIDTH: u32 = 1920;

/// Default project canvas height used by the demo project.
pub const DEFAULT_CANVAS_HEIGHT: u32 = 1080;

/// Default project frame rate.
pub const DEFAULT_FPS: f64 = 60.0;

/// Clamps a playhead time into `0..=duration`.
#[must_use]
pub fn clamp_time(time: f64, duration: f64) -> f64 {
    if duration.is_finite() && duration > 0.0 {
        time.clamp(0.0, duration)
    } else {
        time.max(0.0)
    }
}

/// Clamps a duration to a usable positive value.
#[must_use]
pub fn sanitize_duration(duration: f64) -> f64 {
    if duration.is_finite() && duration > MIN_DURATION {
        duration
    } else {
        MIN_DURATION
    }
}

/// Converts a frame index to seconds at `fps`.
#[must_use]
pub fn frame_to_time(frame: u64, fps: f64) -> f64 {
    if fps <= 0.0 { 0.0 } else { frame as f64 / fps }
}

/// Converts seconds to the nearest frame index at `fps`.
#[must_use]
pub fn time_to_frame(time: f64, fps: f64) -> u64 {
    if fps <= 0.0 {
        0
    } else {
        (time * fps).round().max(0.0) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_playhead() {
        assert_eq!(clamp_time(-1.0, 10.0), 0.0);
        assert_eq!(clamp_time(12.0, 10.0), 10.0);
        assert_eq!(clamp_time(4.0, 10.0), 4.0);
    }

    #[test]
    fn frames_round_trip() {
        assert!((frame_to_time(120, 60.0) - 2.0).abs() < 1e-12);
        assert_eq!(time_to_frame(2.0, 60.0), 120);
    }

    #[test]
    fn duration_stays_positive() {
        assert_eq!(sanitize_duration(-4.0), MIN_DURATION);
        assert_eq!(sanitize_duration(3.0), 3.0);
    }
}
