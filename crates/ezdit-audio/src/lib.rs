//! Audio engine: planning, realtime playback and offline mixdown sharing one planner.
#![forbid(unsafe_code)]
pub mod clock;
pub mod device;
pub mod mixdown;
pub mod mixer;
pub mod plan;
pub mod playback;
pub use crate::clock::{AudioClock, presentation_time};
pub use crate::device::spawn_one_shot;
pub use crate::mixdown::{MixdownOptions, render_mixdown};
pub use crate::mixer::{MasterGain, Mixer, MixerCommand, MixerSegment};
pub use crate::playback::PlaybackEngine;
pub use crate::playback::PlaybackOptions;
use ezdit_core::AssetId;
pub use ezdit_media::AudioBuffer;
use ezdit_model::Project;
use thiserror::Error;
/// Audio engine errors.
#[derive(Debug, Error)]
pub enum AudioError {
    /// No output device is available.
    #[error("No audio output device is available; connect speakers or headphones.")]
    NoOutputDevice,
    /// The output stream could not start.
    #[error("Could not start audio playback: {message}")]
    Start {
        /// Underlying reason.
        message: String,
    },
    /// A decode failed.
    #[error("Could not decode audio: {message}")]
    Decode {
        /// Underlying reason.
        message: String,
    },
}
/// The audio ← media seam: decoded interleaved f32 for a clip range, first sample exactly at `start`.
pub trait AudioSource: Send + Sync {
    /// Decodes `[start, end)` source seconds.
    fn decode(&self, asset: &AssetId, start: f64, end: f64) -> Result<AudioBuffer, AudioError>;
}
/// One gain point on the automation curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnvelopePoint {
    /// Seconds on the timeline.
    pub time: f64,
    /// Linear gain.
    pub gain: f64,
}
/// One clip as the mixer sees it, with its resolved gain envelope.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioSegment {
    /// The `asset_id`.
    pub asset_id: AssetId,
    /// The `timeline_start`.
    pub timeline_start: f64,
    /// The `timeline_end`.
    pub timeline_end: f64,
    /// The `source_start`.
    pub source_start: f64,
    /// The `source_end`.
    pub source_end: f64,
    /// Linear gain.
    pub gain: f64,
    /// Piecewise-linear gain including fades and crossfades, in absolute timeline seconds.
    pub envelope: Vec<EnvelopePoint>,
}
/// The set of segments audible inside a playback window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaybackWindow {
    /// The `start`.
    pub start: f64,
    /// The `end`.
    pub end: f64,
    /// The `segments`.
    pub segments: Vec<AudioSegment>,
    /// The `master_gain`.
    pub master_gain: f64,
}
pub(crate) fn plan_window(project: &Project, start: f64, end: f64) -> PlaybackWindow {
    let plan = plan::plan_audio_window(project, start, (end - start).max(0.0));
    let segments = plan
        .clips
        .iter()
        .map(|planned| AudioSegment {
            asset_id: planned.asset_id.clone(),
            timeline_start: planned.start,
            timeline_end: planned.end,
            source_start: planned.source_start,
            source_end: planned.source_end,
            gain: planned.gain,
            envelope: planned
                .envelope
                .iter()
                .map(|point| EnvelopePoint {
                    time: planned.start + point.time,
                    gain: point.gain,
                })
                .collect(),
        })
        .collect();
    PlaybackWindow {
        start,
        end,
        segments,
        master_gain: 1.0,
    }
}
/// Plans the whole timeline for offline export mixdown.
pub fn plan_mixdown(project: &Project) -> PlaybackWindow {
    plan_window(project, 0.0, project.duration())
}
/// Returns the crossfade overlap between two adjacent clips, or `0`.
pub fn crossfade_seconds(left: &ezdit_model::Clip, right: &ezdit_model::Clip) -> f64 {
    plan::envelope::audio_crossfade_seconds(left, right)
}
#[cfg(test)]
pub(crate) mod test_support {
    //! Shared clip/track/project builders for in-crate tests (serde defaults fill the rest).
    use ezdit_core::ProjectId;
    use ezdit_media::AudioBuffer;
    use ezdit_model::{Clip, ClipKind, Project, Track, TrackKind};
    use serde_json::json;
    pub(crate) fn clip(id: &str, kind: ClipKind) -> Clip {
        serde_json::from_value(json!({
            "id": id, "name": id, "kind": kind, "start": 0.0, "duration": 2.0,
            "mediaId": format!("asset-{id}"),
        }))
        .expect("test clip deserializes")
    }
    pub(crate) fn track(id: &str, kind: TrackKind, clips: Vec<Clip>) -> Track {
        Track {
            id: ezdit_core::TrackId::from(id),
            kind,
            name: id.to_owned(),
            clips,
            ..Track::default()
        }
    }
    pub(crate) fn project(tracks: Vec<Track>) -> Project {
        let mut project = Project::blank(ProjectId::from("project"), "Project");
        project.tracks = tracks;
        project
    }
    pub(crate) fn audio_buffer(sample_rate: u32, channels: u16, samples: Vec<f32>) -> AudioBuffer {
        AudioBuffer {
            sample_rate,
            channels,
            samples,
        }
    }
    pub(crate) fn placed(
        id: &str,
        kind: ClipKind,
        asset: &str,
        start: f64,
        duration: f64,
        source_in: f64,
    ) -> Clip {
        let mut clip = clip(id, kind);
        clip.media_id = Some(ezdit_core::AssetId::from(asset));
        clip.start = start;
        clip.duration = duration;
        clip.source_in = source_in;
        clip
    }
}
