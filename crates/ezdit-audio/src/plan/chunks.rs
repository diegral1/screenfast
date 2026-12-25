//! Streaming offline mixdown: decode in windows, mix into chunks, borrow source slices (no clones).
use super::envelope::{
    AudioRange, collect_audio_placements, normalize_audio_range, placement_source_range,
};
use super::mix::{PcmView, audio_frame_count, mix_window_view, normalize_chunk_frames};
use super::{clamp, is_greater};
use ezdit_core::AssetId;
use ezdit_model::Project;
use serde::Serialize;
use std::collections::HashSet;
use thiserror::Error;
/// The structural part of a decoded audio buffer the mixdown needs.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedAudio {
    /// Sample rate in Hz.
    pub sample_rate: f64,
    /// Planar channel data.
    pub channels: Vec<Vec<f32>>,
}
/// Errors the mixdown planner can return.
#[derive(Debug, Error)]
pub enum MixdownError {
    /// The caller cancelled the mixdown.
    #[error("Audio mixdown was cancelled.")]
    Cancelled,
}
/// One bounded, resampled output chunk.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioChunk {
    /// Chunk index within the export.
    pub index: u32,
    /// First output frame.
    pub start_frame: u64,
    /// Exclusive end frame.
    pub end_frame: u64,
    /// Frames in the chunk.
    pub frames: u64,
    /// Seconds from the start of the export range.
    pub timestamp: f64,
    /// Chunk duration in seconds.
    pub duration: f64,
    /// Output sample rate in Hz.
    pub sample_rate: u32,
    /// Planar float PCM, one vector per channel.
    pub channels: Vec<Vec<f32>>,
}
pub(crate) type HasAudio = Box<dyn Fn(&AssetId) -> bool>;
/// Cancellation probe polled between decode windows and chunks.
pub type Cancelled = Box<dyn Fn() -> bool>;
pub(crate) type MixdownLoader<'a> =
    dyn FnMut(&AssetId, f64, f64) -> Result<Option<DecodedAudio>, String> + 'a;
/// Mixdown settings; unset fields use the export defaults.
#[derive(Default)]
pub struct MixdownSettings {
    /// Export range; `None` renders the whole project.
    pub range: Option<AudioRange>,
    /// Output sample rate in Hz.
    pub sample_rate: Option<f64>,
    /// Output channel count.
    pub channels: Option<u32>,
    /// Encoder chunk length in seconds (default 0.5).
    pub chunk_seconds: Option<f64>,
    /// Decode-window length in seconds (default 8).
    pub decode_seconds: Option<f64>,
    /// Project master gain.
    pub master_volume: Option<f64>,
    /// Returns `false` for assets known to be silent.
    pub has_audio: Option<HasAudio>,
    /// Returns `true` once the caller wants to abort.
    pub cancelled: Option<Cancelled>,
}
/// What a completed mixdown planned, including deduplicated warnings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MixdownReport {
    /// Chunks emitted.
    pub chunks: u32,
    /// Deduplicated decode warnings.
    pub warnings: Vec<String>,
}
fn describe_audio_error(clip_name: &str, error: &str) -> String {
    let detail = if error.is_empty() {
        String::new()
    } else {
        format!(" {error}")
    };
    format!("Could not mix audio from \"{clip_name}\".{detail}").replace("..", ".")
}
/// Streams a bounded, resampled mixdown; `load` must anchor its first sample at `floor(start·rate)/rate`.
pub fn render_mixdown_chunks<F>(
    project: &Project,
    settings: &MixdownSettings,
    load: &mut MixdownLoader<'_>,
    emit: &mut F,
) -> Result<MixdownReport, MixdownError>
where
    F: FnMut(AudioChunk),
{
    let range = normalize_audio_range(project, settings.range);
    let sample_rate = clamp(settings.sample_rate.unwrap_or(48_000.0), 8_000.0, 192_000.0).round();
    let channels = clamp(settings.channels.unwrap_or(2) as f64, 1.0, 8.0).round() as u32;
    let total_frames = audio_frame_count(range.end - range.start, sample_rate);
    let mut report = MixdownReport::default();
    let mut placements = collect_audio_placements(project, Some(range));
    if let Some(has_audio) = settings.has_audio.as_ref() {
        placements.retain(|placement| has_audio(&placement.asset_id));
    }
    if total_frames == 0 || placements.is_empty() {
        return Ok(report);
    }
    let chunk_arg = settings.chunk_seconds.unwrap_or(0.5) * sample_rate;
    let chunk_frames = total_frames.min(normalize_chunk_frames(chunk_arg, sample_rate));
    let decode_arg = settings.decode_seconds.unwrap_or(8.0) * sample_rate;
    let decode_frames = chunk_frames.max(normalize_chunk_frames(decode_arg, sample_rate));
    let master_gain = settings.master_volume.unwrap_or(1.0);
    let cancelled = |settings: &MixdownSettings| settings.cancelled.as_ref().is_some_and(|c| c());
    let mut warnings = HashSet::new();
    let mut output_index = 0_u32;
    let mut window_start = 0_u64;
    while window_start < total_frames {
        if cancelled(settings) {
            return Err(MixdownError::Cancelled);
        }
        let window_end = total_frames.min(window_start.saturating_add(decode_frames));
        let timeline_start = range.start + window_start as f64 / sample_rate;
        let timeline_end = range.start + window_end as f64 / sample_rate;
        // Decoded sources are moved in once per window and borrowed per chunk: no channel clones.
        let mut sources: Vec<Option<(DecodedAudio, f64)>> = vec![None; placements.len()];
        for (index, placement) in placements.iter().enumerate() {
            if placement.end <= timeline_start || placement.start >= timeline_end {
                continue;
            }
            let Some((span_start, span_end)) =
                placement_source_range(placement, timeline_start, timeline_end)
            else {
                continue;
            };
            match load(&placement.asset_id, span_start, span_end) {
                Ok(Some(decoded))
                    if is_greater(decoded.sample_rate, 0.0)
                        && decoded.channels.first().is_some_and(|c| !c.is_empty()) =>
                {
                    let start = (span_start * decoded.sample_rate).floor() / decoded.sample_rate;
                    sources[index] = Some((decoded, start));
                }
                Ok(_) => {}
                Err(error) => {
                    let message = describe_audio_error(&placement.clip_name, &error);
                    if warnings.insert(message.clone()) {
                        report.warnings.push(message);
                    }
                }
            }
        }
        let mut chunk_start = window_start;
        while chunk_start < window_end {
            if cancelled(settings) {
                return Err(MixdownError::Cancelled);
            }
            let frames = chunk_frames.min(total_frames - chunk_start);
            if frames == 0 {
                break;
            }
            let mut out = vec![vec![0.0_f32; frames as usize]; channels as usize];
            for (index, placement) in placements.iter().enumerate() {
                let Some((decoded, start)) = sources[index].as_ref() else {
                    continue;
                };
                // Borrow up to `channels` source slices on the stack; extra output channels
                // reuse the last source channel inside the mixer, as before.
                let count = decoded.channels.len().min(channels as usize).max(1);
                let mut refs: [&[f32]; 8] = [&[]; 8];
                for (slot, channel) in refs[..count].iter_mut().zip(&decoded.channels) {
                    *slot = channel;
                }
                mix_window_view(
                    &mut out,
                    chunk_start as f64,
                    sample_rate,
                    range.start,
                    placement,
                    &PcmView {
                        channels: &refs[..count],
                        sample_rate: decoded.sample_rate,
                        start: *start,
                    },
                    master_gain,
                );
            }
            emit(AudioChunk {
                index: output_index,
                start_frame: chunk_start,
                end_frame: chunk_start + frames,
                frames,
                timestamp: chunk_start as f64 / sample_rate,
                duration: frames as f64 / sample_rate,
                sample_rate: sample_rate as u32,
                channels: out,
            });
            output_index = output_index.saturating_add(1);
            report.chunks = output_index;
            chunk_start += chunk_frames;
        }
        window_start += decode_frames;
    }
    Ok(report)
}
