//! Range audio decode to interleaved f32 and waveform peak extraction.

use crate::waveform_math::{PeakAccumulator, default_peak_buckets, normalize_peak_range};
use crate::{AudioBuffer, AudioDecodeOptions, MediaError, Waveform, WaveformOptions};
use ffmpeg_next as ffmpeg;
use ffmpeg_next::ChannelLayout;
use ffmpeg_next::format::Sample;
use ffmpeg_next::frame;
use ffmpeg_next::software::resampling::Context as Resampler;
use ffmpeg_next::util::format::sample::Type as SampleType;
use std::path::Path;

/// Decodes a source window into an interleaved f32 buffer.
pub(crate) fn decode_audio(
    path: &Path,
    options: &AudioDecodeOptions,
    duration: f64,
) -> Result<AudioBuffer, MediaError> {
    let start = options.start.unwrap_or(0.0).max(0.0);
    let end = options.end.unwrap_or(duration).max(start);
    let mut samples: Vec<f32> = Vec::new();
    let mut sample_rate = 0_u32;
    let mut channels = 0_u16;

    stream_audio(
        path,
        start,
        end,
        |timestamp, chunk, chunk_channels, rate| {
            if sample_rate == 0 {
                sample_rate = rate;
                channels = chunk_channels as u16;
                let frames = ((end - start).max(0.0) * f64::from(rate)).ceil() as usize;
                samples = vec![0.0; frames.saturating_mul(chunk_channels)];
            }
            let frame_count = chunk.len() / chunk_channels.max(1);
            if frame_count == 0 || sample_rate == 0 {
                return;
            }
            let relative = timestamp - start;
            let (source_offset, destination_frame) = if relative < 0.0 {
                ((relative.abs() * f64::from(rate)).round() as usize, 0_usize)
            } else {
                (0_usize, (relative * f64::from(rate)).round() as usize)
            };
            let destination_frames = samples.len() / usize::from(channels.max(1));
            let available = frame_count.saturating_sub(source_offset);
            let frames = available.min(destination_frames.saturating_sub(destination_frame));
            if frames == 0 {
                return;
            }
            let source_start = source_offset * chunk_channels;
            let destination_start = destination_frame * chunk_channels;
            let length = frames * chunk_channels;
            if let (Some(source), Some(destination)) = (
                chunk.get(source_start..source_start + length),
                samples.get_mut(destination_start..destination_start + length),
            ) {
                destination.copy_from_slice(source);
            }
        },
    )?;

    Ok(AudioBuffer {
        sample_rate,
        channels,
        samples,
    })
}

/// Decodes a window and reduces it to min/max peaks.
pub(crate) fn waveform(
    path: &Path,
    options: &WaveformOptions,
    duration: f64,
) -> Result<Waveform, MediaError> {
    let range = normalize_peak_range(duration, options.start, options.end);
    if range.duration.is_nan() || range.duration <= 0.0 {
        return Err(MediaError::NoAudio {
            name: path.display().to_string(),
        });
    }
    let buckets = options
        .buckets
        .unwrap_or_else(|| default_peak_buckets(range.duration))
        .clamp(1, crate::MAX_PEAK_BUCKETS);
    let mut accumulator: Option<PeakAccumulator> = None;
    let mut sample_rate = 0_u32;
    let mut channels = 0_u16;

    stream_audio(
        path,
        range.start,
        range.end,
        |timestamp, chunk, chunk_channels, rate| {
            let accumulator = accumulator
                .get_or_insert_with(|| PeakAccumulator::new(range.start, range.end, rate, buckets));
            sample_rate = rate;
            channels = chunk_channels as u16;
            accumulator.push_interleaved(chunk, chunk_channels, timestamp);
        },
    )?;

    let peaks = accumulator
        .map(|accumulator| accumulator.finish())
        .unwrap_or_else(|| vec![0.0; buckets * 2]);

    Ok(Waveform {
        sample_rate,
        channels,
        duration: range.duration,
        start: range.start,
        buckets,
        peaks,
    })
}

fn stream_audio(
    path: &Path,
    start: f64,
    end: f64,
    mut on_chunk: impl FnMut(f64, &[f32], usize, u32),
) -> Result<(), MediaError> {
    ffmpeg::init().map_err(|error| MediaError::open(path, error))?;
    let mut input = ffmpeg::format::input(path).map_err(|error| MediaError::open(path, error))?;

    let (stream_index, time_base, start_offset, parameters) = {
        let stream = input
            .streams()
            .best(ffmpeg_next::media::Type::Audio)
            .ok_or_else(|| MediaError::NoAudio {
                name: path.display().to_string(),
            })?;
        (
            stream.index(),
            f64::from(stream.time_base()),
            (stream.start_time().max(0) as f64) * f64::from(stream.time_base()),
            stream.parameters(),
        )
    };

    let mut decoder = ffmpeg_next::codec::context::Context::from_parameters(parameters)
        .map_err(|error| MediaError::open(path, error))?
        .decoder()
        .audio()
        .map_err(|error| MediaError::open(path, error))?;
    let sample_rate = decoder.rate().max(1);
    let channels = usize::from(decoder.channels().max(1));
    let source_layout = decoder.channel_layout();
    let layout = if source_layout.bits() == 0 {
        ChannelLayout::default(channels as i32)
    } else {
        source_layout
    };
    let mut resampler = Resampler::get(
        decoder.format(),
        layout,
        sample_rate,
        Sample::F32(SampleType::Packed),
        layout,
        sample_rate,
    )
    .map_err(|error| MediaError::open(path, error))?;

    if start > 0.0 {
        let ts = ((start + start_offset) * 1_000_000.0).round() as i64;
        input
            .seek(ts, ..ts.max(1))
            .map_err(|error| MediaError::decode(start, error))?;
        decoder.flush();
    }

    let mut decoded = frame::Audio::empty();
    let mut eof = false;
    let mut timestamps = TimestampTracker::new(time_base, start_offset, sample_rate);
    loop {
        match decoder.receive_frame(&mut decoded) {
            Ok(()) => {
                let timestamp = timestamps.take(decoded.pts(), decoded.samples());
                emit_resampled(
                    &mut resampler,
                    &mut decoded,
                    timestamp,
                    channels,
                    sample_rate,
                    &mut on_chunk,
                )?;
                if timestamp > end + 1.0 {
                    break;
                }
            }
            Err(ffmpeg::Error::Eof) => {
                emit_flush(
                    &mut resampler,
                    timestamps.next_timestamp(),
                    channels,
                    sample_rate,
                    &mut on_chunk,
                )?;
                break;
            }
            Err(error) if is_again(&error) => {
                if eof {
                    emit_flush(
                        &mut resampler,
                        timestamps.next_timestamp(),
                        channels,
                        sample_rate,
                        &mut on_chunk,
                    )?;
                    break;
                }
                match input.packets().next() {
                    Some((stream, packet)) => {
                        if stream.index() == stream_index {
                            decoder
                                .send_packet(&packet)
                                .map_err(|error| MediaError::decode(0.0, error))?;
                        }
                    }
                    None => {
                        decoder
                            .send_eof()
                            .map_err(|error| MediaError::decode(0.0, error))?;
                        eof = true;
                    }
                }
            }
            Err(error) => return Err(MediaError::decode(0.0, error)),
        }
    }

    Ok(())
}

fn emit_resampled(
    resampler: &mut Resampler,
    decoded: &mut frame::Audio,
    timestamp: f64,
    channels: usize,
    sample_rate: u32,
    on_chunk: &mut impl FnMut(f64, &[f32], usize, u32),
) -> Result<(), MediaError> {
    let fallback_layout = ChannelLayout::default(decoded.channels().max(1) as i32);
    if decoded.channel_layout().bits() == 0 {
        decoded.set_channel_layout(fallback_layout);
    }
    let layout = decoded.channel_layout();
    let definition = resampler.input();
    if definition.format != decoded.format()
        || definition.rate != decoded.rate()
        || definition.channel_layout != layout
    {
        *resampler = Resampler::get(
            decoded.format(),
            layout,
            decoded.rate().max(1),
            Sample::F32(SampleType::Packed),
            layout,
            sample_rate.max(1),
        )
        .map_err(|error| MediaError::decode(timestamp, error))?;
    }
    let mut output = frame::Audio::empty();
    resampler
        .run(decoded, &mut output)
        .map_err(|error| MediaError::decode(timestamp, error))?;
    let frames = output.samples();
    if frames == 0 {
        return Ok(());
    }
    let length = frames.saturating_mul(channels);
    let samples = output.plane::<f32>(0);
    if let Some(slice) = samples.get(..length) {
        on_chunk(timestamp, slice, channels, sample_rate);
    }
    Ok(())
}

fn emit_flush(
    resampler: &mut Resampler,
    timestamp: f64,
    channels: usize,
    sample_rate: u32,
    on_chunk: &mut impl FnMut(f64, &[f32], usize, u32),
) -> Result<(), MediaError> {
    let layout = ChannelLayout::default(channels.max(1) as i32);
    loop {
        let mut output = frame::Audio::new(Sample::F32(SampleType::Packed), 4096, layout);
        let delay = resampler
            .flush(&mut output)
            .map_err(|error| MediaError::decode(timestamp, error))?;
        let frames = output.samples();
        if frames > 0 {
            let length = frames.saturating_mul(channels);
            let samples = output.plane::<f32>(0);
            if let Some(slice) = samples.get(..length) {
                on_chunk(timestamp, slice, channels, sample_rate);
            }
        }
        if frames == 0 || delay.is_none() {
            break;
        }
    }
    Ok(())
}

fn is_again(error: &ffmpeg::Error) -> bool {
    matches!(error, ffmpeg::Error::Other { errno } if *errno == ffmpeg_next::util::error::EAGAIN)
}

struct TimestampTracker {
    time_base: f64,
    start_offset: f64,
    sample_rate: u32,
    last: f64,
}

impl TimestampTracker {
    fn new(time_base: f64, start_offset: f64, sample_rate: u32) -> Self {
        Self {
            time_base,
            start_offset,
            sample_rate: sample_rate.max(1),
            last: 0.0,
        }
    }

    fn take(&mut self, pts: Option<i64>, samples: usize) -> f64 {
        let timestamp = match pts {
            Some(pts) => pts as f64 * self.time_base - self.start_offset,
            None => self.last,
        };
        self.last = (timestamp + samples as f64 / f64::from(self.sample_rate)).max(0.0);
        timestamp.max(0.0)
    }

    fn next_timestamp(&self) -> f64 {
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_fall_back_to_frame_counts() {
        let mut tracker = TimestampTracker::new(1.0 / 48_000.0, 0.0, 48_000);
        assert_eq!(tracker.take(None, 480), 0.0);
        assert!((tracker.next_timestamp() - 0.01).abs() < 1e-9);
    }
}
