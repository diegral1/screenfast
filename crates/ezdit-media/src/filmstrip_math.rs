//! Pure filmstrip planning: where to sample thumbnails along the source.
pub(crate) const DEFAULT_FILMSTRIP_INTERVAL: f64 = 1.0;
pub(crate) const MAX_FILMSTRIP_FRAMES: usize = 120;
/// Evenly spaced sample times inside `[0, duration)`, one per second by default.
pub fn plan_filmstrip_times(
    duration: f64,
    count: Option<usize>,
    interval: Option<f64>,
) -> Vec<f64> {
    if duration.is_nan() || duration <= 0.0 {
        return vec![0.0];
    }
    let interval = interval
        .filter(|v| *v > 0.0)
        .unwrap_or(DEFAULT_FILMSTRIP_INTERVAL);
    let requested = count
        .filter(|v| *v > 0)
        .unwrap_or_else(|| (duration / interval).ceil() as usize)
        .max(1);
    let total = requested.min(MAX_FILMSTRIP_FRAMES);
    let step = duration / total as f64;
    (0..total)
        .map(|i| (((i as f64 + 0.5) * step).min(duration - 1e-4) * 1e6).round() / 1e6)
        .collect()
}
