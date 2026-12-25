//! Timecode and duration labels.
use crate::util::clamp;
pub(crate) const DEFAULT_TIMECODE_FPS: f64 = 60.0;
fn safe_fps(fps: f64) -> i64 {
    if fps.is_finite() && fps > 0.0 {
        clamp(fps.round(), 1.0, 240.0) as i64
    } else {
        DEFAULT_TIMECODE_FPS as i64
    }
}
/// Formats seconds as editor timecode `HH:MM:SS:FF` (`fps=None` falls back to 60).
pub fn format_timecode(seconds: f64, fps: Option<f64>) -> String {
    let fps = safe_fps(fps.unwrap_or(DEFAULT_TIMECODE_FPS));
    let safe = if seconds.is_finite() {
        seconds.max(0.0)
    } else {
        0.0
    };
    let total_frames = (safe * fps as f64 + 1e-6).floor() as i64;
    format!(
        "{:02}:{:02}:{:02}:{:02}",
        total_frames / fps / 3600,
        total_frames / fps / 60 % 60,
        total_frames / fps % 60,
        total_frames % fps
    )
}
/// Formats seconds for the ruler, with optional sub-second digits.
pub fn format_ruler_time(seconds: f64, fraction_digits: u32) -> String {
    let safe = seconds.max(0.0);
    let base = format!(
        "{}:{:02}",
        (safe / 60.0).floor() as i64,
        (safe % 60.0).floor() as i64
    );
    if fraction_digits == 0 {
        return base;
    }
    let scale = 10_f64.powi(fraction_digits as i32);
    format!(
        "{base}.{:0width$}",
        ((safe % 1.0) * scale).floor() as i64,
        width = fraction_digits as usize
    )
}
/// Compact duration label for clip headers.
pub fn format_duration(seconds: f64) -> String {
    let safe = seconds.max(0.0);
    if safe >= 60.0 {
        format_ruler_time(safe, if safe < 600.0 { 1 } else { 0 })
    } else {
        format!("{safe:.1}s")
    }
}
