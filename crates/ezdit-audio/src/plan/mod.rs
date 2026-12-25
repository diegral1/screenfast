//! Pure audio planning: placements, fades, crossfades, windows and mixdown chunks.
pub mod audio_math;
pub mod chunks;
pub mod envelope;
pub mod mix;
pub mod schedule;
pub use audio_math::{
    AudioRangePlan, ChunkPlacement, estimate_audio_bytes, place_audio_chunk, plan_audio_range,
};
pub use chunks::{
    AudioChunk, DecodedAudio, MixdownError, MixdownReport, MixdownSettings, render_mixdown_chunks,
};
pub use envelope::AudioRange;
pub use mix::{
    AudioWindow, MixWindowOptions, PcmWindow, audio_frame_count, mix_audio_window,
    plan_audio_windows, source_window_frames,
};
pub use schedule::{
    AudioPlan, GainPoint, PlannedAudioClip, plan_audio_window, sample_gain_envelope,
};
#[cfg(test)]
mod golden;
use std::cmp::Ordering;
pub(crate) fn is_greater(left: f64, right: f64) -> bool {
    matches!(left.partial_cmp(&right), Some(Ordering::Greater))
}
pub(crate) fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}
pub(crate) fn finite(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}
pub(crate) fn clamp01(value: f64) -> f64 {
    value.clamp(0.0, 1.0)
}
pub(crate) fn cmp_f64(left: f64, right: f64) -> Ordering {
    left.partial_cmp(&right).unwrap_or(Ordering::Equal)
}
pub(crate) fn interp_envelope<T>(
    points: &[T],
    time: f64,
    empty: f64,
    xy: impl Fn(&T) -> (f64, f64),
) -> f64 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return empty;
    };
    let (first_time, first_gain) = xy(first);
    if time <= first_time {
        return first_gain;
    }
    let (last_time, last_gain) = xy(last);
    if time >= last_time {
        return last_gain;
    }
    let right_index = points.partition_point(|point| xy(point).0 < time);
    let (right_time, right_gain) = xy(&points[right_index]);
    let (left_time, left_gain) = xy(&points[right_index - 1]);
    let span = right_time - left_time;
    if span <= 0.0 {
        return right_gain;
    }
    left_gain + (right_gain - left_gain) * ((time - left_time) / span)
}
