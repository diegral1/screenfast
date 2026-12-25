//! Pure audio window math shared by the decoder and tests.
use super::{finite, is_greater};
use serde::Serialize;
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// A clamped decode range and its frame bounds.
pub struct AudioRangePlan {
    /// Clamped start in seconds.
    pub start: f64,
    /// Clamped end in seconds.
    pub end: f64,
    /// First decoded frame.
    pub frame_start: u64,
    /// End frame (exclusive).
    pub frame_end: u64,
    /// Frames in the destination buffer.
    pub length: u64,
}
/// Plans a clamped decode range.
pub fn plan_audio_range(
    duration: f64,
    sample_rate: f64,
    start: Option<f64>,
    end: Option<f64>,
) -> AudioRangePlan {
    let safe_duration = finite(duration, 0.0).max(0.0);
    let rate = finite(sample_rate, 0.0);
    let safe_rate = if rate > 0.0 { rate } else { 48_000.0 };
    let clamp_t = |value: Option<f64>, fallback: f64| {
        value
            .filter(|v| v.is_finite())
            .unwrap_or(fallback)
            .clamp(0.0, safe_duration)
    };
    let from = clamp_t(start, 0.0);
    let to = clamp_t(end, safe_duration).max(from);
    let frame_start = (from * safe_rate).floor() as u64;
    let frame_end = ((to * safe_rate).ceil() as u64).max(frame_start);
    AudioRangePlan {
        start: from,
        end: to,
        frame_start,
        frame_end,
        length: frame_end - frame_start,
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// Where a decoded chunk lands in a destination buffer.
pub struct ChunkPlacement {
    /// First frame to copy from the decoded chunk.
    pub source_start: u64,
    /// End frame (exclusive) to copy from the decoded chunk.
    pub source_end: u64,
    /// First frame in the destination buffer.
    pub destination_start: u64,
}
/// Places a decoded chunk starting at `timestamp`; `None` when fully outside the destination.
pub fn place_audio_chunk(
    timestamp: f64,
    frame_count: u64,
    sample_rate: f64,
    frame_start: u64,
    frame_end: u64,
) -> Option<ChunkPlacement> {
    if !is_greater(sample_rate, 0.0)
        || frame_count == 0
        || frame_end <= frame_start
        || !timestamp.is_finite()
    {
        return None;
    }
    let chunk_start = (timestamp * sample_rate).round() as i64;
    let source_start = (frame_start as i64 - chunk_start).max(0);
    let source_end = frame_count.min((frame_end as i64 - chunk_start).max(0) as u64) as i64;
    if source_end <= source_start {
        return None;
    }
    Some(ChunkPlacement {
        source_start: source_start as u64,
        source_end: source_end as u64,
        destination_start: (chunk_start + source_start - frame_start as i64) as u64,
    })
}
/// Decoded PCM size in bytes, for budgeting before a full decode.
pub fn estimate_audio_bytes(duration: f64, channels: f64, sample_rate: f64) -> u64 {
    if !duration.is_finite() || !channels.is_finite() || !sample_rate.is_finite() {
        return 0;
    }
    (duration * channels * sample_rate * 4.0).ceil().max(0.0) as u64
}
