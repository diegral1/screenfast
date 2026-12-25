//! Range audio decode to interleaved f32 and waveform peak extraction.
use crate::ff;
use crate::waveform_math::{PeakAccumulator, default_peak_buckets, normalize_peak_range};
use crate::{AudioBuffer, AudioDecodeOptions, MediaError, Waveform, WaveformOptions};
use ffmpeg_next as ffmpeg;
use ffmpeg_next::ChannelLayout;
use ffmpeg_next::format::Sample;
use ffmpeg_next::frame;
use ffmpeg_next::software::resampling::Context as Resampler;
use ffmpeg_next::util::format::sample::Type as SampleType;
use std::path::Path;
pub(crate) fn decode_audio(
    path: &Path,
    options: &AudioDecodeOptions,
    duration: f64,
) -> Result<AudioBuffer, MediaError> {
    let start = options.start.unwrap_or(0.0).max(0.0);
    let end = options.end.unwrap_or(duration).max(start);
    let (mut samples, mut rate0, mut channels) = (Vec::new(), 0_u32, 0_u16);
    stream_audio(path, start, end, |ts, chunk, nch, rate| {
        if rate0 == 0 {
            rate0 = rate;
            channels = nch as u16;
            let frames = ((end - start).max(0.0) * f64::from(rate)).ceil() as usize;
            samples = vec![0.0; frames.saturating_mul(nch)];
        }
        let frame_count = chunk.len() / nch.max(1);
        if frame_count == 0 || rate0 == 0 {
            return;
        }
        let rel = ts - start;
        let (src_off, dst_frame) = if rel < 0.0 {
            ((rel.abs() * f64::from(rate)).round() as usize, 0_usize)
        } else {
            (0_usize, (rel * f64::from(rate)).round() as usize)
        };
        let dst_frames = samples.len() / usize::from(channels.max(1));
        let frames = frame_count
            .saturating_sub(src_off)
            .min(dst_frames.saturating_sub(dst_frame));
        if frames == 0 {
            return;
        }
        let (s, d, len) = (src_off * nch, dst_frame * nch, frames * nch);
        if let (Some(src), Some(dst)) = (chunk.get(s..s + len), samples.get_mut(d..d + len)) {
            dst.copy_from_slice(src);
        }
    })?;
    Ok(AudioBuffer {
        sample_rate: rate0,
        channels,
        samples,
    })
}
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
        .clamp(1, crate::waveform_math::MAX_PEAK_BUCKETS);
    let (mut acc, mut rate0, mut channels) = (None::<PeakAccumulator>, 0_u32, 0_u16);
    stream_audio(path, range.start, range.end, |ts, chunk, nch, rate| {
        let a =
            acc.get_or_insert_with(|| PeakAccumulator::new(range.start, range.end, rate, buckets));
        rate0 = rate;
        channels = nch as u16;
        a.push_interleaved(chunk, nch, ts);
    })?;
    let peaks = acc
        .map(|a| a.finish())
        .unwrap_or_else(|| vec![0.0; buckets * 2]);
    Ok(Waveform {
        sample_rate: rate0,
        channels,
        duration: range.duration,
        start: range.start,
        buckets,
        peaks,
    })
}
fn make_resampler(
    fmt: Sample,
    layout: ChannelLayout,
    in_rate: u32,
    out_rate: u32,
) -> Result<Resampler, ffmpeg::Error> {
    Resampler::get(
        fmt,
        layout,
        in_rate,
        Sample::F32(SampleType::Packed),
        layout,
        out_rate,
    )
}
fn stream_audio(
    path: &Path,
    start: f64,
    end: f64,
    mut on_chunk: impl FnMut(f64, &[f32], usize, u32),
) -> Result<(), MediaError> {
    let (mut input, best) = ff::open_input(path, ffmpeg::media::Type::Audio)?;
    let mut decoder = ffmpeg::codec::context::Context::from_parameters(best.parameters)
        .map_err(|e| MediaError::open(path, e))?
        .decoder()
        .audio()
        .map_err(|e| MediaError::open(path, e))?;
    let rate = decoder.rate().max(1);
    let channels = usize::from(decoder.channels().max(1));
    let layout = match decoder.channel_layout() {
        l if l.bits() == 0 => ChannelLayout::default(channels as i32),
        l => l,
    };
    let mut resampler = make_resampler(decoder.format(), layout, rate, rate)
        .map_err(|e| MediaError::open(path, e))?;
    if start > 0.0 {
        let ts = ((start + best.start_offset) * 1_000_000.0).round() as i64;
        input
            .seek(ts, ..ts.max(1))
            .map_err(|e| MediaError::decode(start, e))?;
        decoder.flush();
    }
    let mut decoded = frame::Audio::empty();
    let (mut eof, mut tracker) = (false, Tracker::new(best.time_base, best.start_offset, rate));
    loop {
        match decoder.receive_frame(&mut decoded) {
            Ok(()) => {
                let ts = tracker.take(decoded.pts(), decoded.samples());
                emit_resampled(
                    &mut resampler,
                    &mut decoded,
                    ts,
                    channels,
                    rate,
                    &mut on_chunk,
                )?;
                if ts > end + 1.0 {
                    break;
                }
            }
            Err(ffmpeg::Error::Eof) => {
                emit_flush(&mut resampler, tracker.next, channels, rate, &mut on_chunk)?;
                break;
            }
            Err(e) if ff::is_again(&e) => {
                if eof {
                    emit_flush(&mut resampler, tracker.next, channels, rate, &mut on_chunk)?;
                    break;
                }
                match input.packets().next() {
                    Some((s, p)) if s.index() == best.index => decoder
                        .send_packet(&p)
                        .map_err(|e| MediaError::decode(0.0, e))?,
                    Some(_) => {}
                    None => {
                        decoder.send_eof().map_err(|e| MediaError::decode(0.0, e))?;
                        eof = true;
                    }
                }
            }
            Err(e) => return Err(MediaError::decode(0.0, e)),
        }
    }
    Ok(())
}
fn emit_resampled(
    r: &mut Resampler,
    d: &mut frame::Audio,
    ts: f64,
    ch: usize,
    rate: u32,
    cb: &mut impl FnMut(f64, &[f32], usize, u32),
) -> Result<(), MediaError> {
    if d.channel_layout().bits() == 0 {
        d.set_channel_layout(ChannelLayout::default(d.channels().max(1) as i32));
    }
    let layout = d.channel_layout();
    let def = r.input();
    if def.format != d.format() || def.rate != d.rate() || def.channel_layout != layout {
        *r = make_resampler(d.format(), layout, d.rate().max(1), rate.max(1))
            .map_err(|e| MediaError::decode(ts, e))?;
    }
    let mut out = frame::Audio::empty();
    r.run(d, &mut out).map_err(|e| MediaError::decode(ts, e))?;
    emit_samples(&out, ts, ch, rate, cb);
    Ok(())
}
fn emit_flush(
    r: &mut Resampler,
    ts: f64,
    ch: usize,
    rate: u32,
    cb: &mut impl FnMut(f64, &[f32], usize, u32),
) -> Result<(), MediaError> {
    let layout = ChannelLayout::default(ch.max(1) as i32);
    loop {
        let mut out = frame::Audio::new(Sample::F32(SampleType::Packed), 4096, layout);
        let delay = r.flush(&mut out).map_err(|e| MediaError::decode(ts, e))?;
        let frames = out.samples();
        if frames > 0 {
            emit_samples(&out, ts, ch, rate, cb);
        }
        if frames == 0 || delay.is_none() {
            break;
        }
    }
    Ok(())
}
fn emit_samples(
    out: &frame::Audio,
    ts: f64,
    ch: usize,
    rate: u32,
    cb: &mut impl FnMut(f64, &[f32], usize, u32),
) {
    let frames = out.samples();
    if frames == 0 {
        return;
    }
    if let Some(s) = out.plane::<f32>(0).get(..frames.saturating_mul(ch)) {
        cb(ts, s, ch, rate);
    }
}
struct Tracker {
    tb: f64,
    offset: f64,
    rate: u32,
    next: f64,
}
impl Tracker {
    fn new(tb: f64, offset: f64, rate: u32) -> Self {
        Self {
            tb,
            offset,
            rate: rate.max(1),
            next: 0.0,
        }
    }
    fn take(&mut self, pts: Option<i64>, samples: usize) -> f64 {
        let ts = match pts {
            Some(p) => p as f64 * self.tb - self.offset,
            None => self.next,
        };
        self.next = (ts + samples as f64 / f64::from(self.rate)).max(0.0);
        ts.max(0.0)
    }
}
