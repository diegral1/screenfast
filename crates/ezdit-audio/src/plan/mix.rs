//! Encoder chunk planning, linear resampling and per-window mixing over borrowed channel slices.
use super::envelope::{AudioPlacement, clip_gain_at};
use super::is_greater;
use serde::Serialize;
#[derive(Clone, Debug, PartialEq)]
/// Decoded PCM window. `start` is the exact source time of frame 0.
pub struct PcmWindow {
    /// Planar samples, one vector per channel.
    pub channels: Vec<Vec<f32>>,
    /// Source sample rate in Hz.
    pub sample_rate: f64,
    /// Source time of frame 0.
    pub start: f64,
}
pub(crate) struct PcmView<'a> {
    pub channels: &'a [&'a [f32]],
    pub sample_rate: f64,
    pub start: f64,
}
impl PcmView<'_> {
    fn frames(&self) -> usize {
        self.channels.first().map_or(0, |channel| channel.len())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// One bounded slice of the mixdown that can be handed to the encoder.
pub struct AudioWindow {
    /// Window index.
    pub index: u32,
    /// First output frame.
    pub start_frame: u64,
    /// Exclusive end frame.
    pub end_frame: u64,
    /// Frames in the window.
    pub frames: u64,
    /// Output timestamp in seconds, relative to the export range.
    pub timestamp: f64,
    /// Window duration in seconds.
    pub duration: f64,
}
/// Splits a total frame count into encoder-friendly chunks.
pub fn plan_audio_windows(
    total_frames: f64,
    sample_rate: f64,
    chunk_frames: f64,
) -> Vec<AudioWindow> {
    let frames = if total_frames.is_finite() {
        total_frames.max(0.0).floor() as u64
    } else {
        0
    };
    let size = if chunk_frames.is_finite() && chunk_frames > 0.0 {
        (chunk_frames.floor() as u64).max(1)
    } else {
        1
    };
    let rate = if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate
    } else {
        48_000.0
    };
    (0..frames)
        .step_by(size as usize)
        .enumerate()
        .map(|(index, start_frame)| {
            let end_frame = frames.min(start_frame + size);
            AudioWindow {
                index: index as u32,
                start_frame,
                end_frame,
                frames: end_frame - start_frame,
                timestamp: start_frame as f64 / rate,
                duration: (end_frame - start_frame) as f64 / rate,
            }
        })
        .collect()
}
#[derive(Clone, Debug)]
/// Options for mixing one placement into one output window.
pub struct MixWindowOptions<'a> {
    /// First output frame represented by `out[0]`.
    pub out_start_frame: f64,
    /// Output sample rate in Hz.
    pub sample_rate: f64,
    /// Timeline time that maps to output frame 0 (the export range start).
    pub timeline_start: f64,
    /// Placement being mixed.
    pub placement: &'a AudioPlacement,
    /// Decoded source window.
    pub source: &'a PcmWindow,
    /// Gain on top of the placement volume; defaults to 1.
    pub master_gain: Option<f64>,
}
/// Adds one placement into a zeroed planar output window, resampling linearly when rates differ.
pub fn mix_audio_window(out: &mut [Vec<f32>], options: &MixWindowOptions<'_>) {
    let refs: Vec<&[f32]> = options.source.channels.iter().map(Vec::as_slice).collect();
    mix_window_view(
        out,
        options.out_start_frame,
        options.sample_rate,
        options.timeline_start,
        options.placement,
        &PcmView {
            channels: &refs,
            sample_rate: options.source.sample_rate,
            start: options.source.start,
        },
        options.master_gain.unwrap_or(1.0),
    );
}
pub(crate) fn mix_window_view(
    out: &mut [Vec<f32>],
    out_start_frame: f64,
    sample_rate: f64,
    timeline_start: f64,
    placement: &AudioPlacement,
    source: &PcmView<'_>,
    master_gain: f64,
) {
    let Some(out_frames) = out.first().map(Vec::len) else {
        return;
    };
    let source_frames = source.frames();
    if out_frames == 0
        || source_frames == 0
        || !is_greater(source.sample_rate, 0.0)
        || !is_greater(sample_rate, 0.0)
        || !is_greater(master_gain, 0.0)
    {
        return;
    }
    let dest_start = out_start_frame.max(0.0).floor();
    // Clip the scan to the placement span (one frame of margin; exact checks stay in the loop).
    let to_frame = |time: f64| (time - timeline_start) * sample_rate - dest_start;
    let lo = (to_frame(placement.start).floor() as i64 - 1).clamp(0, out_frames as i64) as usize;
    let hi = (to_frame(placement.end).ceil() as i64 + 1).clamp(0, out_frames as i64) as usize;
    if lo >= hi {
        return;
    }
    let inv_rate = 1.0 / sample_rate;
    let dest_channels = out.len();
    let source_channels = source.channels.len();
    // Fast path when every source channel has the full frame count (the decoded-audio norm).
    let uniform = source.channels.iter().all(|c| c.len() == source_frames);
    for frame in lo..hi {
        let t = timeline_start + (dest_start + frame as f64) * inv_rate;
        if t < placement.start || t >= placement.end {
            continue;
        }
        let gain = clip_gain_at(placement, t) * master_gain;
        if !is_greater(gain, 0.0) {
            continue;
        }
        let position =
            (placement.source_in + (t - placement.start) - source.start) * source.sample_rate;
        if position < 0.0 || position.is_nan() || position >= source_frames as f64 {
            continue;
        }
        let index0 = position.floor() as usize;
        let index1 = (index0 + 1).min(source_frames - 1);
        let fraction = (position - index0 as f64) as f32;
        let gain = gain as f32;
        if uniform && dest_channels == 2 && source_channels >= 2 {
            for slot in 0..2 {
                let channel = source.channels[slot];
                let a = channel[index0];
                let b = if index1 != index0 { channel[index1] } else { a };
                out[slot][frame] += (a + (b - a) * fraction) * gain;
            }
            continue;
        }
        for (channel, destination) in out.iter_mut().enumerate() {
            let src = &source.channels[channel.min(source_channels - 1)];
            let Some(&a) = src.get(index0) else {
                continue;
            };
            let b = if index1 != index0 {
                src.get(index1).copied().unwrap_or(a)
            } else {
                a
            };
            if let Some(dst) = destination.get_mut(frame) {
                *dst += (a + (b - a) * fraction) * gain;
            }
        }
    }
}
/// Number of output frames for a time range (ceiling keeps the tail sample).
pub fn audio_frame_count(duration: f64, sample_rate: f64) -> u64 {
    if !is_greater(duration, 0.0) || !is_greater(sample_rate, 0.0) {
        return 0;
    }
    ((duration * sample_rate - 1e-9).ceil() as u64).max(1)
}
/// Frames a decoder must return for a source window, aligned to its own rate.
pub fn source_window_frames(start: f64, end: f64, sample_rate: f64) -> u64 {
    if !is_greater(end, start) || !is_greater(sample_rate, 0.0) {
        return 0;
    }
    let first = (start * sample_rate).floor();
    let last = (end * sample_rate).ceil();
    if !first.is_finite() || !last.is_finite() {
        return 0;
    }
    (last - first).max(0.0) as u64
}
pub(crate) fn normalize_chunk_frames(frames: f64, sample_rate: f64) -> u64 {
    let fallback = (sample_rate * 0.5).round();
    if !frames.is_finite() || frames <= 0.0 {
        if !fallback.is_finite() {
            return 128;
        }
        return (fallback as u64).max(128);
    }
    (frames.floor() as u64).max(128)
}
