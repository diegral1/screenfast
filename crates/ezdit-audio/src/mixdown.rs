//! Offline mixdown for export: interleaved 48 kHz stereo f32 via the shared streaming planner.
use crate::plan::{
    AudioRange, DecodedAudio, MixdownSettings, audio_frame_count, render_mixdown_chunks,
};
use crate::{AudioBuffer, AudioError, AudioSource};
use ezdit_core::AssetId;
use ezdit_model::Project;
use tracing::warn;
pub(crate) const MIXDOWN_SAMPLE_RATE: u32 = 48_000;
pub(crate) const MIXDOWN_CHANNELS: u16 = 2;
/// Options for [`render_mixdown`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MixdownOptions {
    /// Output sample rate in Hz (default 48 kHz).
    pub sample_rate: u32,
    /// Output channel count (default stereo).
    pub channels: u16,
    /// Master gain on top of clip/track levels (default unity).
    pub master_volume: f64,
    /// Optional timeline range; `None` renders the whole project.
    pub range: Option<(f64, f64)>,
}
impl Default for MixdownOptions {
    fn default() -> Self {
        Self {
            sample_rate: MIXDOWN_SAMPLE_RATE,
            channels: MIXDOWN_CHANNELS,
            master_volume: 1.0,
            range: None,
        }
    }
}
/// Renders a project to interleaved f32 PCM; decode failures become warnings and silent holes.
pub fn render_mixdown(
    project: &Project,
    source: &dyn AudioSource,
    options: &MixdownOptions,
) -> Result<AudioBuffer, AudioError> {
    let sample_rate = options
        .sample_rate
        .clamp(crate::clock::MIN_SAMPLE_RATE, crate::clock::MAX_SAMPLE_RATE);
    let channels = options.channels.clamp(1, 8);
    let range = options.range.map(|(start, end)| AudioRange {
        start: start.max(0.0),
        end: end.max(start.max(0.0)),
    });
    let start = range.map_or(0.0, |range| range.start);
    let duration = (range.map_or_else(|| project.duration(), |range| range.end) - start).max(0.0);
    let total_frames = audio_frame_count(duration, f64::from(sample_rate));
    let mut samples = vec![0.0_f32; total_frames as usize * usize::from(channels)];
    let settings = MixdownSettings {
        range,
        sample_rate: Some(f64::from(sample_rate)),
        channels: Some(u32::from(channels)),
        master_volume: Some(options.master_volume),
        ..MixdownSettings::default()
    };
    let mut loader = |asset: &AssetId, from: f64, to: f64| {
        source
            .decode(asset, from, to)
            .map(|buffer| Some(to_planar(buffer)))
            .map_err(|error| error.to_string())
    };
    let channels_usize = usize::from(channels);
    let mut write_chunk = |chunk: crate::plan::AudioChunk| {
        let offset = chunk.start_frame as usize * channels_usize;
        for (channel, row) in chunk.channels.iter().enumerate() {
            for (frame, &value) in row.iter().enumerate() {
                if let Some(dst) = samples.get_mut(offset + frame * channels_usize + channel) {
                    *dst = value;
                }
            }
        }
    };
    let report = render_mixdown_chunks(project, &settings, &mut loader, &mut write_chunk).map_err(
        |error| AudioError::Decode {
            message: error.to_string(),
        },
    )?;
    for warning in report.warnings {
        warn!(%warning, "audio mixdown warning");
    }
    Ok(AudioBuffer {
        sample_rate,
        channels,
        samples,
    })
}
fn to_planar(buffer: AudioBuffer) -> DecodedAudio {
    let channels = usize::from(buffer.channels.max(1));
    let frames = buffer.samples.len() / channels;
    let mut planar = vec![Vec::with_capacity(frames); channels];
    for row in buffer.samples.chunks_exact(channels) {
        for (channel, &value) in row.iter().enumerate() {
            planar[channel].push(value);
        }
    }
    DecodedAudio {
        sample_rate: f64::from(buffer.sample_rate),
        channels: planar,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{clip, project, track};
    use ezdit_model::{ClipKind, TrackKind};
    struct StubSource {
        rate: u32,
        channels: u16,
        value: f32,
    }
    impl AudioSource for StubSource {
        fn decode(&self, _a: &AssetId, start: f64, end: f64) -> Result<AudioBuffer, AudioError> {
            let frames = (((end - start) * f64::from(self.rate)).ceil() as usize).max(1);
            let n = frames * usize::from(self.channels);
            Ok(AudioBuffer {
                sample_rate: self.rate,
                channels: self.channels,
                samples: vec![self.value; n],
            })
        }
    }
    fn stub(channels: u16, value: f32) -> StubSource {
        StubSource {
            rate: 48_000,
            channels,
            value,
        }
    }
    fn project_with(clips: Vec<ezdit_model::Clip>) -> Project {
        project(vec![track("audio", TrackKind::Audio, clips)])
    }
    #[test]
    fn mixdown_table_formats_and_gains() {
        let cases = [(1.0_f64, 1.0_f64, 2_u16, 0.5_f32, 0.5_f32, 2.0_f64)];
        for (volume, master, src_channels, src_value, expected, seconds) in cases {
            let mut voice = clip("voice", ClipKind::Audio);
            voice.duration = seconds;
            voice.volume = volume;
            let options = MixdownOptions {
                master_volume: master,
                ..MixdownOptions::default()
            };
            let rendered = render_mixdown(
                &project_with(vec![voice]),
                &stub(src_channels, src_value),
                &options,
            )
            .expect("mixdown renders");
            assert_eq!(rendered.sample_rate, MIXDOWN_SAMPLE_RATE);
            assert_eq!(rendered.channels, MIXDOWN_CHANNELS);
            assert_eq!(rendered.samples.len(), (seconds * 48_000.0) as usize * 2);
            assert!(
                rendered
                    .samples
                    .iter()
                    .all(|s| (*s - expected).abs() < 1e-5)
            );
        }
    }
}
