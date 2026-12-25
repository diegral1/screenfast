//! Pure preview-audio planning: audible clips in a window with piecewise-linear gain envelopes.
use super::envelope::{
    AudioPlacement, AudioRange, clip_gain_at, collect_audio_placements, placement_source_range,
};
use super::{clamp, cmp_f64, finite, interp_envelope, is_greater};
use ezdit_core::ClipId;
use ezdit_model::{Clip, ClipKind, Project, Track, TrackKind};
use serde::Serialize;
use serde_json::Value;
const ENVELOPE_TOLERANCE: f64 = 0.003;
const ENVELOPE_MAX_DEPTH: u32 = 9;
const MIN_ENVELOPE_STEP: f64 = 0.004;
const GAIN_EPSILON: f64 = 1e-6;
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
/// One point on a linear gain ramp, `time` relative to the planned segment.
pub struct GainPoint {
    /// Seconds relative to the segment start.
    pub time: f64,
    /// Linear gain.
    pub gain: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// One clip scheduled inside a playback window.
pub struct PlannedAudioClip {
    pub(crate) clip_id: ClipId,
    pub(crate) clip_name: String,
    pub(crate) track_id: ezdit_core::TrackId,
    pub(crate) asset_id: ezdit_core::AssetId,
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) duration: f64,
    pub(crate) source_start: f64,
    pub(crate) source_end: f64,
    pub(crate) source_duration: f64,
    pub(crate) gain: f64,
    pub(crate) envelope: Vec<GainPoint>,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
/// The clips audible over a timeline window.
pub struct AudioPlan {
    pub(crate) from: f64,
    pub(crate) to: f64,
    /// Scheduled clips.
    pub clips: Vec<PlannedAudioClip>,
}
pub(crate) fn track_volume(track: Option<&Track>) -> f64 {
    track
        .and_then(|track| track.extra.get("volume"))
        .and_then(Value::as_f64)
        .map_or(1.0, |value| clamp(value, 0.0, 2.0))
}
pub(crate) fn track_soloed(track: &Track) -> bool {
    track.extra.get("solo").and_then(Value::as_bool) == Some(true)
}
fn contributes_audio(track: &Track, clip: &Clip) -> bool {
    clip.media_id.is_some()
        && clip.kind != ClipKind::Image
        && (clip.kind == ClipKind::Audio || track.kind == TrackKind::Video)
}
pub(crate) fn build_clip_envelope(
    placement: &AudioPlacement,
    volume: f64,
    start: f64,
    end: f64,
) -> Vec<GainPoint> {
    if !is_greater(end, start) {
        return Vec::new();
    }
    // At the exact end, `clip_gain_at` is 0 for summing; the envelope wants the left-hand limit.
    let sample = |time: f64| {
        let sampled = if time >= placement.end {
            placement.end - GAIN_EPSILON
        } else {
            time
        };
        let gain = clip_gain_at(placement, sampled.max(placement.start)) * volume;
        if gain < 1e-6 { 0.0 } else { gain }
    };
    let mut absolute: Vec<(f64, f64)> = vec![(start, sample(start))];
    let mut boundaries = vec![start, end];
    boundaries.extend(
        [
            placement.start,
            placement.end,
            placement.start + placement.fade_in,
            placement.end - placement.fade_out,
            placement.start + placement.crossfade_in,
            placement.end - placement.crossfade_out,
        ]
        .into_iter()
        .filter(|&time| {
            time.is_finite() && time > start + GAIN_EPSILON && time < end - GAIN_EPSILON
        }),
    );
    boundaries.sort_by(|left, right| cmp_f64(*left, *right));
    boundaries.dedup_by(|left, right| *left == *right);
    let mut pending: Vec<(f64, f64, u32)> = Vec::new();
    let emit =
        |from: f64, to: f64, absolute: &mut Vec<(f64, f64)>, pending: &mut Vec<(f64, f64, u32)>| {
            pending.push((from, to, 0));
            while let Some((from, to, depth)) = pending.pop() {
                let right = sample(to);
                let previous_gain = absolute.last().map_or(0.0, |&(_, gain)| gain);
                let middle_time = (from + to) / 2.0;
                let chord = (previous_gain + right) / 2.0;
                if depth < ENVELOPE_MAX_DEPTH
                    && to - from > MIN_ENVELOPE_STEP
                    && (sample(middle_time) - chord).abs() > ENVELOPE_TOLERANCE
                {
                    pending.push((middle_time, to, depth + 1));
                    pending.push((from, middle_time, depth + 1));
                } else {
                    absolute.push((to, right));
                }
            }
        };
    for &time in &boundaries {
        let previous = absolute.last().copied().unwrap_or((start, 0.0));
        if time > previous.0 + GAIN_EPSILON {
            emit(previous.0, time, &mut absolute, &mut pending);
        }
    }
    if let Some(&last) = absolute.last()
        && last.0 < end - GAIN_EPSILON
    {
        emit(last.0, end, &mut absolute, &mut pending);
    }
    absolute
        .into_iter()
        .map(|(time, gain)| GainPoint {
            time: time - start,
            gain,
        })
        .collect()
}
/// Samples a gain envelope at `time` (seconds relative to the segment start); empty gives `0`.
pub fn sample_gain_envelope(points: &[GainPoint], time: f64) -> f64 {
    interp_envelope(points, time, 0.0, |point| (point.time, point.gain))
}
struct PlannedContext<'a> {
    project: &'a Project,
    soloed: bool,
}
fn plan_placement(
    context: &PlannedContext<'_>,
    placement: &AudioPlacement,
    from: f64,
    to: f64,
) -> Option<PlannedAudioClip> {
    let track = context
        .project
        .tracks
        .iter()
        .find(|track| track.id == placement.track_id)?;
    if context.soloed && !track_soloed(track) {
        return None;
    }
    let start = placement.start.max(from);
    let end = placement.end.min(to);
    if !is_greater(end, start) {
        return None;
    }
    let (source_start, source_end) = placement_source_range(placement, start, end)?;
    let volume = track_volume(Some(track));
    Some(PlannedAudioClip {
        clip_id: placement.clip_id.clone(),
        clip_name: placement.clip_name.clone(),
        track_id: placement.track_id.clone(),
        asset_id: placement.asset_id.clone(),
        start,
        end,
        duration: end - start,
        source_start,
        source_end,
        source_duration: (source_end - source_start).max(0.0),
        gain: placement.volume * volume,
        envelope: build_clip_envelope(placement, volume, start, end),
    })
}
/// Returns the clips audible in `[from, from + horizon)`, clipped to the window on both sides.
pub fn plan_audio_window(project: &Project, from: f64, horizon: f64) -> AudioPlan {
    let start = finite(from, 0.0).max(0.0);
    let span = finite(horizon, 0.0).max(0.0);
    let end = start + span;
    if !is_greater(span, 0.0) {
        return AudioPlan {
            from: start,
            to: start,
            clips: Vec::new(),
        };
    }
    let placements = collect_audio_placements(project, Some(AudioRange { start, end }));
    let context = PlannedContext {
        project,
        soloed: project.tracks.iter().any(track_soloed),
    };
    let mut clips: Vec<PlannedAudioClip> = placements
        .iter()
        .filter_map(|placement| plan_placement(&context, placement, start, end))
        .collect();
    clips.sort_by(|left, right| {
        cmp_f64(left.start, right.start)
            .then_with(|| left.track_id.as_str().cmp(right.track_id.as_str()))
            .then_with(|| left.clip_id.as_str().cmp(right.clip_id.as_str()))
    });
    AudioPlan {
        from: start,
        to: end,
        clips,
    }
}
pub(crate) fn plan_audio_segment(
    project: &Project,
    clip_id: &ClipId,
    from: f64,
    to: f64,
) -> Option<PlannedAudioClip> {
    if !is_greater(to, from) {
        return None;
    }
    let placements = collect_audio_placements(
        project,
        Some(AudioRange {
            start: from,
            end: to,
        }),
    );
    let placement = placements
        .iter()
        .find(|candidate| candidate.clip_id == *clip_id)?;
    let context = PlannedContext {
        project,
        soloed: project.tracks.iter().any(track_soloed),
    };
    plan_placement(&context, placement, from, to)
}
fn clip_kind_name(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Screen => "screen",
        ClipKind::Webcam => "webcam",
        ClipKind::Video => "video",
        ClipKind::Image => "image",
        ClipKind::Audio => "audio",
    }
}
fn track_kind_name(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Video => "video",
        TrackKind::Audio => "audio",
    }
}
fn js(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_default()
}
fn jn(value: f64) -> String {
    let int = value.is_finite()
        && value.fract() == 0.0
        && (i64::MIN as f64..=i64::MAX as f64).contains(&value);
    if int {
        format!("{}", value as i64)
    } else {
        serde_json::Number::from_f64(value).map_or_else(|| "null".to_owned(), |n| n.to_string())
    }
}
fn jb(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}
fn jarr(parts: &[String]) -> String {
    format!("[{}]", parts.join(","))
}
fn clip_rows(project: &Project, row: impl Fn(&Track, &Clip) -> String) -> Vec<String> {
    let mut rows = Vec::new();
    for track in &project.tracks {
        for clip in track
            .clips
            .iter()
            .filter(|clip| contributes_audio(track, clip))
        {
            rows.push(row(track, clip));
        }
    }
    rows
}
pub(crate) fn audio_structure_key(project: &Project) -> String {
    jarr(&clip_rows(project, |track, clip| {
        let media = clip.media_id.as_ref().map_or("", |id| id.as_str());
        jarr(&[
            js(track.id.as_str()),
            js(track_kind_name(track.kind)),
            js(clip.id.as_str()),
            js(clip_kind_name(clip.kind)),
            jn(clip.start),
            jn(clip.duration),
            jn(clip.source_in),
            js(media),
        ])
    }))
}
fn two_part_key(
    project: &Project,
    track_row: impl Fn(&Track) -> String,
    clip_row: impl Fn(&Track, &Clip) -> String,
) -> String {
    let tracks: Vec<String> = project.tracks.iter().map(track_row).collect();
    format!(
        "[{},{}]",
        jarr(&tracks),
        jarr(&clip_rows(project, &clip_row))
    )
}
pub(crate) fn audio_audibility_key(project: &Project) -> String {
    two_part_key(
        project,
        |track| {
            jarr(&[
                js(track.id.as_str()),
                jb(track.muted).to_owned(),
                jb(track_soloed(track)).to_owned(),
                jb(track_volume(Some(track)) <= 0.0).to_owned(),
            ])
        },
        |_track, clip| {
            jarr(&[
                js(clip.id.as_str()),
                jb(clip.muted).to_owned(),
                jb(clip.volume <= 0.0).to_owned(),
            ])
        },
    )
}
pub(crate) fn audio_gain_key(project: &Project) -> String {
    two_part_key(
        project,
        |track| jarr(&[js(track.id.as_str()), jn(track_volume(Some(track)))]),
        |_track, clip| {
            jarr(&[
                js(clip.id.as_str()),
                jn(clip.volume),
                jn(clip.fade_in),
                jn(clip.fade_out),
                jn(clip.crossfade.unwrap_or(0.0)),
            ])
        },
    )
}
