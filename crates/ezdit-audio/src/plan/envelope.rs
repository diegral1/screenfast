//! Audible placement collection, clip gain envelopes and source ranges.
use super::{clamp, clamp01, cmp_f64, finite, is_greater};
use ezdit_core::{AssetId, ClipId, TrackId};
use ezdit_model::{Clip, ClipKind, Project, Track, TrackKind};
use serde::Serialize;
const EPSILON: f64 = 1e-9;
/// A timeline window in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioRange {
    /// Inclusive start.
    pub start: f64,
    /// Exclusive end.
    pub end: f64,
}
/// The kind of source a placement carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PlacementKind {
    /// Audio track.
    Audio,
    /// Audio belonging to a video clip.
    Video,
}
/// One clip that contributes PCM to the mixdown.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioPlacement {
    /// The `clip_id`.
    pub clip_id: ClipId,
    /// The `clip_name`.
    pub clip_name: String,
    /// The `track_id`.
    pub track_id: TrackId,
    /// The `asset_id`.
    pub asset_id: AssetId,
    /// The `kind`.
    pub kind: PlacementKind,
    /// Inclusive start.
    pub start: f64,
    /// Exclusive end.
    pub end: f64,
    /// The `source_in`.
    pub source_in: f64,
    /// The `volume`.
    pub volume: f64,
    /// Seconds of gain ramp at the start, from the schema.
    pub fade_in: f64,
    /// Seconds of gain ramp at the end, from the schema.
    pub fade_out: f64,
    /// Equal-power ramp caused by the overlap with the previous clip.
    pub crossfade_in: f64,
    /// Equal-power ramp caused by the overlap with the next clip.
    pub crossfade_out: f64,
    /// The `muted`.
    pub muted: bool,
}
pub(crate) fn audio_crossfade_seconds(previous: &Clip, next: &Clip) -> f64 {
    let overlap = previous.start + previous.duration - next.start;
    let declared = next.crossfade.unwrap_or(0.0);
    if !is_greater(declared, EPSILON) || !is_greater(overlap, EPSILON) {
        return 0.0;
    }
    declared
        .min(overlap)
        .min(previous.duration)
        .min(next.duration)
}
fn placement_for(
    clip: &Clip,
    track: &Track,
    crossfade_in: f64,
    crossfade_out: f64,
) -> Option<AudioPlacement> {
    let asset_id = clip.media_id.clone()?;
    let audible_kind = clip.kind == ClipKind::Audio || track.kind == TrackKind::Video;
    if clip.muted
        || clip.volume <= 0.0
        || clip.duration <= 0.0
        || clip.kind == ClipKind::Image
        || !audible_kind
    {
        return None;
    }
    let ramp = |value: f64| value.clamp(0.0, clip.duration).max(0.0);
    Some(AudioPlacement {
        clip_id: clip.id.clone(),
        clip_name: clip.name.clone(),
        track_id: track.id.clone(),
        asset_id,
        kind: if track.kind == TrackKind::Audio {
            PlacementKind::Audio
        } else {
            PlacementKind::Video
        },
        start: clip.start,
        end: clip.start + clip.duration,
        source_in: clip.source_in,
        volume: clip.volume.max(0.0),
        fade_in: ramp(clip.fade_in),
        fade_out: ramp(clip.fade_out),
        crossfade_in: ramp(crossfade_in),
        crossfade_out: ramp(crossfade_out),
        muted: clip.muted,
    })
}
pub(crate) fn collect_audio_placements(
    project: &Project,
    range: Option<AudioRange>,
) -> Vec<AudioPlacement> {
    let mut placements = Vec::new();
    for track in &project.tracks {
        if track.muted {
            continue;
        }
        let mut crossfade_in = 0.0;
        for (index, clip) in track.clips.iter().enumerate() {
            let next = track.clips.get(index + 1);
            let crossfade_out = next.map_or(0.0, |next| audio_crossfade_seconds(clip, next));
            let placement = placement_for(clip, track, crossfade_in, crossfade_out);
            crossfade_in = crossfade_out;
            let Some(placement) = placement else {
                continue;
            };
            let inside = range
                .is_none_or(|range| placement.end > range.start && placement.start < range.end);
            if inside {
                placements.push(placement);
            }
        }
    }
    placements.sort_by(|left, right| cmp_f64(left.start, right.start));
    placements
}
pub(crate) fn clip_gain_at(placement: &AudioPlacement, t: f64) -> f64 {
    if !(t >= placement.start && t < placement.end) || placement.muted || placement.volume <= 0.0 {
        return 0.0;
    }
    let elapsed = t - placement.start;
    let remaining = placement.end - t;
    let fade = |gain: f64, span: f64, ratio: f64| {
        if span > 0.0 {
            gain * clamp01(ratio / span)
        } else {
            gain
        }
    };
    let cross = |gain: f64, span: f64, x: f64, fun: fn(f64) -> f64| {
        if span > 0.0 && x < span {
            let angle = std::f64::consts::FRAC_PI_2 * clamp01(x / span);
            gain * fun(angle)
        } else {
            gain
        }
    };
    let (fi, fo, ci, co) = (
        placement.fade_in,
        placement.fade_out,
        placement.crossfade_in,
        placement.crossfade_out,
    );
    let gain = fade(placement.volume, fi, elapsed);
    let gain = fade(gain, fo, remaining);
    let gain = cross(gain, ci, elapsed, f64::sin);
    cross(gain, co, co - remaining, f64::cos)
}
pub(crate) fn placement_source_range(
    placement: &AudioPlacement,
    timeline_start: f64,
    timeline_end: f64,
) -> Option<(f64, f64)> {
    let from = placement.start.max(timeline_start);
    let to = placement.end.min(timeline_end);
    if !is_greater(to, from) {
        return None;
    }
    let start = (placement.source_in + (from - placement.start)).max(0.0);
    let end = placement.source_in + (to - placement.start);
    if !is_greater(end, start) {
        return None;
    }
    Some((start, end))
}
pub(crate) fn normalize_audio_range(project: &Project, range: Option<AudioRange>) -> AudioRange {
    let clips = project.tracks.iter().flat_map(|track| track.clips.iter());
    let duration = clips.fold(1.0_f64, |d, clip| d.max(clip.start + clip.duration));
    let start = clamp(finite(range.map_or(0.0, |r| r.start), 0.0), 0.0, duration);
    let end = clamp(
        finite(range.map_or(duration, |r| r.end), duration),
        0.0,
        duration,
    );
    let (start, end) = if end > start {
        (start, end)
    } else {
        (0.0, duration)
    };
    AudioRange { start, end }
}
