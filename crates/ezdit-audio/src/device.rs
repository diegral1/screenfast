//! cpal output device setup; all allocation happens here, before the stream starts.
use crate::AudioError;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, SupportedStreamConfig};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tracing::{debug, error, warn};
const MAX_STAGING_FRAMES: usize = 65_536;
const PREFERRED_BUFFER_FRAMES: u32 = 512;
const STREAM_TIMEOUT: Duration = Duration::from_secs(2);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OutputFormat {
    pub(crate) sample_rate: u32,
    pub(crate) channels: u16,
}
/// An open output stream; dropping it stops playback.
pub struct OutputDevice {
    _stream: cpal::Stream,
}
/// Picks the default output device and its preferred configuration.
pub fn default_output() -> Result<(cpal::Device, SupportedStreamConfig), AudioError> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or(AudioError::NoOutputDevice)?;
    let supported = device
        .default_output_config()
        .map_err(|error| AudioError::Start {
            message: format!("could not query the default output format: {error}"),
        })?;
    Ok((device, supported))
}
/// Builds and starts an output stream that calls `fill` with an interleaved f32 block.
pub fn open_stream(
    device: &cpal::Device,
    supported: SupportedStreamConfig,
    fill: impl FnMut(&mut [f32]) + Send + 'static,
) -> Result<OutputDevice, AudioError> {
    let format = OutputFormat {
        sample_rate: supported.sample_rate(),
        channels: supported.channels(),
    };
    let mut config: cpal::StreamConfig = supported.config();
    config.buffer_size = preferred_buffer_size(&supported);
    let channels = usize::from(format.channels.max(1));
    let error_callback = |error: cpal::Error| {
        error!(%error, "audio output stream error");
        warn!("Audio output stopped unexpectedly; playback may be silent.");
    };
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(device, &config, channels, fill, error_callback),
        SampleFormat::I16 => build::<i16>(device, &config, channels, fill, error_callback),
        SampleFormat::U16 => build::<u16>(device, &config, channels, fill, error_callback),
        SampleFormat::I32 => build::<i32>(device, &config, channels, fill, error_callback),
        other => {
            return Err(AudioError::Start {
                message: format!(
                    "the output device uses an unsupported sample format ({other:?}); choose a device with 16-bit or float audio."
                ),
            });
        }
    }?;
    stream.play().map_err(|error| AudioError::Start {
        message: format!("the output stream could not start: {error}"),
    })?;
    Ok(OutputDevice { _stream: stream })
}
/// Plays mono `samples` once on a background thread; never blocks the caller or surfaces errors.
pub fn spawn_one_shot(samples: Arc<[f32]>, sample_rate: u32) {
    if samples.is_empty() || sample_rate == 0 {
        debug!("one-shot sound skipped: no samples to play");
        return;
    }
    if let Err(error) = std::thread::Builder::new()
        .name("ezdit-sfx-one-shot".to_owned())
        .spawn(move || play_one_shot_blocking(samples, sample_rate))
    {
        debug!("one-shot sound skipped: player thread could not start: {error}");
    }
}
fn play_one_shot_blocking(samples: Arc<[f32]>, sample_rate: u32) {
    let (device, supported) = match default_output() {
        Ok(found) => found,
        Err(error) => {
            debug!("one-shot sound skipped: {error}");
            return;
        }
    };
    let device_rate = supported.sample_rate();
    let channels = usize::from(supported.channels().max(1));
    // Equal rates share the caller's `Arc` (no resample/copy at all); only a rate change copies.
    let (frames_arc, total): (Arc<[f32]>, usize) = if device_rate == sample_rate {
        let total = samples.len();
        (samples, total)
    } else {
        let frames = resample_mono(&samples, sample_rate, device_rate);
        let total = frames.len();
        (Arc::from(frames), total)
    };
    let position = Arc::new(AtomicUsize::new(0));
    let cursor = Arc::clone(&position);
    let stream = match open_stream(&device, supported, move |block| {
        let start = cursor.load(Ordering::Relaxed);
        let block_frames = block.len() / channels.max(1);
        for (index, chunk) in block.chunks_mut(channels.max(1)).enumerate() {
            chunk.fill(frames_arc.get(start + index).copied().unwrap_or(0.0));
        }
        cursor.store((start + block_frames).min(total), Ordering::Relaxed);
    }) {
        Ok(stream) => stream,
        Err(error) => {
            debug!("one-shot sound skipped: {error}");
            return;
        }
    };
    let budget = Duration::from_secs((total as u64) / u64::from(device_rate.max(1)) + 3);
    let deadline = std::time::Instant::now() + budget;
    while position.load(Ordering::Relaxed) < total && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(50));
    drop(stream);
}
fn resample_mono(samples: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    let out_len =
        ((samples.len() as f64 * f64::from(to_rate) / f64::from(from_rate.max(1))).round()
            as usize)
            .max(1);
    (0..out_len)
        .map(|index| {
            let position = index as f64 * f64::from(from_rate) / f64::from(to_rate.max(1));
            let first = position.floor() as usize;
            let second = (first + 1).min(samples.len() - 1);
            let a = samples[first.min(samples.len() - 1)];
            a + (samples[second] - a) * (position - first as f64) as f32
        })
        .collect()
}
fn preferred_buffer_size(supported: &SupportedStreamConfig) -> cpal::BufferSize {
    if let cpal::SupportedBufferSize::Range { min, max } = supported.buffer_size() {
        return cpal::BufferSize::Fixed(PREFERRED_BUFFER_FRAMES.clamp(*min, *max));
    }
    cpal::BufferSize::Default
}
fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    mut fill: impl FnMut(&mut [f32]) + Send + 'static,
    error_callback: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, AudioError>
where
    T: SizedSample + FromSample<f32>,
{
    let mut staging = vec![0.0_f32; MAX_STAGING_FRAMES * channels.max(1)];
    let data_callback = move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
        let length = data.len().min(staging.len());
        fill(&mut staging[..length]);
        let tail = std::iter::repeat_n(&0.0_f32, data.len());
        for (target, source) in data.iter_mut().zip(staging[..length].iter().chain(tail)) {
            *target = T::from_sample(*source);
        }
    };
    device
        .build_output_stream(*config, data_callback, error_callback, Some(STREAM_TIMEOUT))
        .map_err(|error| AudioError::Start {
            message: format!("the output stream could not be opened: {error}"),
        })
}
