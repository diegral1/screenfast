//! Pure filmstrip planning: where to sample thumbnails along the source.

/// Default thumbnail width in pixels.
pub const DEFAULT_FILMSTRIP_WIDTH: u32 = 160;
/// Default seconds between thumbnails.
pub const DEFAULT_FILMSTRIP_INTERVAL: f64 = 1.0;
/// Cap so a long recording cannot spawn thousands of decodes.
pub const MAX_FILMSTRIP_FRAMES: usize = 120;

/// Evenly spaced sample times inside `[0, duration)`, one per second by default.
#[must_use]
pub fn plan_filmstrip_times(
    duration: f64,
    count: Option<usize>,
    interval: Option<f64>,
) -> Vec<f64> {
    if duration.is_nan() || duration <= 0.0 {
        return vec![0.0];
    }
    let interval = interval
        .filter(|value| *value > 0.0)
        .unwrap_or(DEFAULT_FILMSTRIP_INTERVAL);
    let requested = count
        .filter(|value| *value > 0)
        .unwrap_or_else(|| (duration / interval).ceil() as usize)
        .max(1);
    let total = requested.min(MAX_FILMSTRIP_FRAMES);
    let step = duration / total as f64;

    (0..total)
        .map(|index| {
            let time = ((index as f64 + 0.5) * step).min(duration - 1e-4);
            (time * 1e6).round() / 1e6
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn still_images_sample_time_zero() {
        assert_eq!(plan_filmstrip_times(0.0, None, None), vec![0.0]);
    }

    #[test]
    fn duration_one_produces_one_centred_thumbnail() {
        let times = plan_filmstrip_times(1.0, None, None);
        assert_eq!(times.len(), 1);
        assert!((times[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn long_recording_is_capped() {
        let times = plan_filmstrip_times(3_600.0, None, None);
        assert_eq!(times.len(), MAX_FILMSTRIP_FRAMES);
        assert!(times.iter().all(|time| *time < 3_600.0));
        assert!(times.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn explicit_count_wins() {
        assert_eq!(plan_filmstrip_times(10.0, Some(4), None).len(), 4);
    }
}
