//! Pure document edits: take the project by [`Arc`], return it unchanged (`Arc::ptr_eq`)
use crate::schema::{
    BlurBlock, CameraFocusSegment, Caption, CaptionPosition, CaptionPreset, CaptionStyle, Clip,
    ClipEffects, ClipKeyframes, CropRect, DeviceFrame, Keyframe, KeystrokeChip, KeystrokePosition,
    MAX_EDGE_MARGIN, MaskStyle, Project, Shadow, Track, TrackKind, Transform, ZoomSegment,
};
use crate::time;
use crate::{AssetId, CameraFocusId, ClipId, TrackId};
use std::sync::Arc;
/// Shortest clip allowed after a split or trim, in seconds.
pub const MIN_CLIP_DURATION: f64 = 0.05;
/// Shortest camera fullscreen segment allowed, in seconds.
pub const MIN_CAMERA_FOCUS_DURATION: f64 = 0.1;
const EPSILON: f64 = 1e-4;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Which edge of a clip a trim drags.
pub enum TrimEdge {
    /// The left edge: moves `start` and `sourceIn` together.
    Start,
    /// The right edge: moves `duration` only.
    End,
}
macro_rules! patch_struct {
    ($doc:literal #[derive($($d:meta),+)] $name:ident { $( $f:ident: $t:ty ),+ $(,)? }) => {
        #[doc = $doc]
        #[derive($($d),+)]
        pub struct $name { $( #[doc = stringify!($f)] pub $f: $t),+ }
    };
}
patch_struct! { "Partial [`Transform`] update. Absent fields keep their current value." #[derive(Clone, Copy, Debug, Default, PartialEq)] TransformPatch { x: Option<f64>, y: Option<f64>, width: Option<f64>, height: Option<f64>, scale: Option<f64>, rotation: Option<f64>, opacity: Option<f64>, radius: Option<f64> } }
patch_struct! { "Partial fade update. Absent fields keep their current value." #[derive(Clone, Copy, Debug, Default, PartialEq)] ClipFades { fade_in: Option<f64>, fade_out: Option<f64> } }
patch_struct! { "Partial [`Track`] metadata update." #[derive(Clone, Debug, Default, PartialEq)] TrackPatch { name: Option<String>, muted: Option<bool>, locked: Option<bool> } }
patch_struct! { "Partial [`Clip`] update; nullable fields use `Option<Option<T>>` (set/clear/leave)." #[derive(Clone, Debug, Default, PartialEq)] ClipPatch { name: Option<String>, kind: Option<crate::schema::ClipKind>, start: Option<f64>, duration: Option<f64>, source_in: Option<f64>, media_id: Option<Option<AssetId>>, transform: Option<Transform>, keyframes: Option<ClipKeyframes>, volume: Option<f64>, fade_in: Option<f64>, fade_out: Option<f64>, video_fade_in: Option<f64>, video_fade_out: Option<f64>, crossfade: Option<Option<f64>>, muted: Option<bool>, effects: Option<ClipEffects>, shadow: Option<Option<Shadow>>, crop: Option<Option<CropRect>>, mask: Option<Option<MaskStyle>>, frame: Option<Option<DeviceFrame>> } }
patch_struct! { "Partial [`Caption`] update." #[derive(Clone, Debug, Default, PartialEq)] CaptionPatch { start: Option<f64>, end: Option<f64>, text: Option<String>, words: Option<Vec<crate::schema::CaptionWord>>, style: Option<Option<CaptionStyle>> } }
patch_struct! { "Partial keystroke overlay style update." #[derive(Clone, Debug, Default, PartialEq)] KeystrokeStylePatch { enabled: Option<bool>, position: Option<KeystrokePosition>, size: Option<f64>, opacity: Option<f64>, margin: Option<f64> } }
patch_struct! { "Partial [`CameraFocusSegment`] update. Absent fields keep their current value." #[derive(Clone, Copy, Debug, Default, PartialEq)] CameraFocusPatch { start: Option<f64>, end: Option<f64>, transition_in: Option<f64>, transition_out: Option<f64> } }
macro_rules! is_empty_impl {
    ($t:ty) => {
        impl $t {
            /// Returns `true` when the patch changes nothing.
            pub fn is_empty(&self) -> bool {
                self == &Self::default()
            }
        }
    };
}
is_empty_impl!(ClipPatch);
is_empty_impl!(CaptionPatch);
is_empty_impl!(KeystrokeStylePatch);
is_empty_impl!(CameraFocusPatch);
/// Applies present patch fields to a mutable target, reporting whether anything changed.
macro_rules! apply_patch {
    ($patch:ident, $target:ident, $changed:ident, $($f:ident),+ $(,)?) => {
        $( if let Some(v) = $patch.$f { if $target.$f != v { $target.$f = v; $changed = true; } } )+
    };
}
impl ClipPatch {
    fn apply(self, clip: &mut Clip) -> bool {
        let mut changed = false;
        apply_patch!(
            self,
            clip,
            changed,
            name,
            kind,
            start,
            duration,
            source_in,
            media_id,
            transform,
            keyframes,
            volume,
            fade_in,
            fade_out,
            video_fade_in,
            video_fade_out,
            crossfade,
            muted,
            effects,
            shadow,
            crop,
            mask,
            frame
        );
        changed
    }
}
impl CaptionPatch {
    fn apply(self, caption: &mut Caption) -> bool {
        let mut changed = false;
        apply_patch!(self, caption, changed, start, end, text, words, style);
        changed
    }
}
/// Copies clips into starting-time order. The sort is stable, matching `Array.prototype.sort`.
pub fn sorted_clips(mut clips: Vec<Clip>) -> Vec<Clip> {
    sort_clips(&mut clips);
    clips
}
/// Returns the track kind a clip kind belongs to.
pub fn track_kind_for_clip(kind: crate::schema::ClipKind) -> TrackKind {
    if kind == crate::schema::ClipKind::Audio {
        TrackKind::Audio
    } else {
        TrackKind::Video
    }
}
fn finish(mut project: Project) -> Arc<Project> {
    project.updated_at = time::now_iso8601();
    Arc::new(project)
}
fn edit_project(project: &Arc<Project>, f: impl FnOnce(&mut Project) -> bool) -> Arc<Project> {
    let mut next = (**project).clone();
    if !f(&mut next) {
        return Arc::clone(project);
    }
    finish(next)
}
fn track_index(project: &Project, track_id: &TrackId) -> Option<usize> {
    project.tracks.iter().position(|t| &t.id == track_id)
}
fn clip_loc(project: &Project, clip_id: &ClipId) -> Option<(usize, usize)> {
    project.tracks.iter().enumerate().find_map(|(ti, t)| {
        t.clips
            .iter()
            .position(|c| &c.id == clip_id)
            .map(|ci| (ti, ci))
    })
}
fn with_track(
    project: &Arc<Project>,
    track_id: &TrackId,
    f: impl FnOnce(&mut Track) -> bool,
) -> Arc<Project> {
    let Some(index) = track_index(project, track_id) else {
        return Arc::clone(project);
    };
    let mut probe = project.tracks[index].clone();
    if !f(&mut probe) {
        return Arc::clone(project);
    }
    edit_project(project, |p| {
        p.tracks[index] = probe;
        true
    })
}
fn map_clip(
    project: &Arc<Project>,
    clip_id: &ClipId,
    f: impl FnOnce(&mut Clip) -> bool,
) -> Arc<Project> {
    let Some((ti, ci)) = clip_loc(project, clip_id) else {
        return Arc::clone(project);
    };
    let mut probe = project.tracks[ti].clips[ci].clone();
    if !f(&mut probe) {
        return Arc::clone(project);
    }
    edit_project(project, |p| {
        p.tracks[ti].clips[ci] = probe;
        reconcile_crossfades(&mut p.tracks[ti].clips);
        sort_clips(&mut p.tracks[ti].clips);
        true
    })
}
fn sort_clips(clips: &mut [Clip]) {
    clips.sort_by(|a, b| a.start.total_cmp(&b.start));
}
fn reconcile_crossfades(clips: &mut [Clip]) {
    for index in 0..clips.len() {
        let Some(crossfade) = clips[index].crossfade else {
            continue;
        };
        if crossfade == 0.0 || crossfade.is_nan() {
            continue;
        }
        let keep = index > 0
            && (clips[index].start - (clips[index - 1].start + clips[index - 1].duration)
                + crossfade)
                .abs()
                <= EPSILON;
        if !keep {
            clips[index].crossfade = None;
        }
    }
}
fn clamp_fades(mut clip: Clip) -> Clip {
    let max = clip.duration.max(0.0);
    for f in [
        &mut clip.fade_in,
        &mut clip.fade_out,
        &mut clip.video_fade_in,
        &mut clip.video_fade_out,
    ] {
        *f = clamp(*f, 0.0, max);
    }
    clip
}
fn slice_keyframes(keyframes: &ClipKeyframes, start: f64, end: f64) -> ClipKeyframes {
    let slice = |frames: &Option<Vec<Keyframe>>| -> Option<Vec<Keyframe>> {
        let kept: Vec<Keyframe> = frames
            .as_ref()?
            .iter()
            .filter(|f| f.time >= start - EPSILON && f.time <= end + EPSILON)
            .cloned()
            .collect();
        if kept.is_empty() { None } else { Some(kept) }
    };
    ClipKeyframes {
        scale: slice(&keyframes.scale),
        x: slice(&keyframes.x),
        y: slice(&keyframes.y),
    }
}
fn transform_epsilon_eq(a: &Transform, b: &Transform) -> bool {
    (a.x - b.x).abs() < EPSILON
        && (a.y - b.y).abs() < EPSILON
        && (a.width - b.width).abs() < EPSILON
        && (a.height - b.height).abs() < EPSILON
        && (a.scale - b.scale).abs() < EPSILON
        && (a.rotation - b.rotation).abs() < EPSILON
        && (a.opacity - b.opacity).abs() < EPSILON
        && (a.radius - b.radius).abs() < EPSILON
}
fn shift_tail(
    clips: &[Clip],
    at: usize,
    delta: f64,
    xf: Option<Option<f64>>,
    clamp_zero: bool,
) -> Vec<Clip> {
    let adj = |start: f64| {
        if clamp_zero {
            (start + delta).max(0.0)
        } else {
            start + delta
        }
    };
    clips
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut c = c.clone();
            if i == at {
                if let Some(x) = xf {
                    c.crossfade = x;
                }
                c.start = adj(c.start);
            } else if i > at {
                c.start = adj(c.start);
            }
            c
        })
        .collect()
}
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}
fn finite(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}
/// Adds a track. `position` is 0-based inside the kind's group; video stays above audio.
pub fn add_track(project: &Arc<Project>, kind: TrackKind, position: Option<i32>) -> Arc<Project> {
    let same_kind = project.tracks.iter().filter(|t| t.kind == kind).count();
    let insert_base = project
        .tracks
        .iter()
        .position(|t| t.kind == kind)
        .unwrap_or(if kind == TrackKind::Video {
            0
        } else {
            project.tracks.len()
        });
    let requested = position.unwrap_or(if kind == TrackKind::Video {
        0
    } else {
        same_kind as i32
    });
    let offset = requested.clamp(0, same_kind as i32) as usize;
    let label = if kind == TrackKind::Video {
        "Video"
    } else {
        "Audio"
    };
    let track = Track {
        id: TrackId::from(crate::factory::fresh_id()),
        kind,
        name: format!("{label} {}", same_kind + 1),
        muted: false,
        locked: false,
        clips: Vec::new(),
        extra: crate::Extra::new(),
    };
    edit_project(project, |p| {
        let index = (insert_base + offset).min(p.tracks.len());
        p.tracks.insert(index, track);
        true
    })
}
/// Inserts a fully built clip on an unlocked track of the matching kind; ids stay unique.
pub fn add_clip(project: &Arc<Project>, track_id: &TrackId, clip: Clip) -> Arc<Project> {
    let Some(track) = project.tracks.iter().find(|t| &t.id == track_id) else {
        return Arc::clone(project);
    };
    if track.locked
        || track.kind != track_kind_for_clip(clip.kind)
        || !clip.start.is_finite()
        || !clip.duration.is_finite()
        || clip.start < 0.0
        || clip.duration < MIN_CLIP_DURATION
        || clip_loc(project, &clip.id).is_some()
    {
        return Arc::clone(project);
    }
    with_track(project, track_id, |track| {
        track.clips.push(clip);
        sort_clips(&mut track.clips);
        true
    })
}
/// Moves a clip to another track of the same kind and/or a new start; clears its crossfade.
pub fn move_clip(
    project: &Arc<Project>,
    clip_id: &ClipId,
    target_track_id: &TrackId,
    start: f64,
) -> Arc<Project> {
    let Some((si, ci)) = clip_loc(project, clip_id) else {
        return Arc::clone(project);
    };
    let Some(ti) = track_index(project, target_track_id) else {
        return Arc::clone(project);
    };
    let (source, target, clip) = (
        &project.tracks[si],
        &project.tracks[ti],
        &project.tracks[si].clips[ci],
    );
    if source.kind != target.kind || source.locked || target.locked {
        return Arc::clone(project);
    }
    let next_start = finite(start, clip.start).max(0.0);
    if (next_start - clip.start).abs() < EPSILON && si == ti {
        return Arc::clone(project);
    }
    edit_project(project, |p| {
        if si == ti {
            let c = &mut p.tracks[si].clips[ci];
            c.start = next_start;
            c.crossfade = None;
            reconcile_crossfades(&mut p.tracks[si].clips);
            sort_clips(&mut p.tracks[si].clips);
        } else {
            let mut moved = p.tracks[si].clips.remove(ci);
            moved.start = next_start;
            moved.crossfade = None;
            reconcile_crossfades(&mut p.tracks[si].clips);
            p.tracks[ti].clips.push(moved);
            reconcile_crossfades(&mut p.tracks[ti].clips);
            sort_clips(&mut p.tracks[ti].clips);
        }
        true
    })
}
/// Applies a partial clip update. Keyframes are replaced, not merged.
pub fn update_clip(project: &Arc<Project>, clip_id: &ClipId, patch: ClipPatch) -> Arc<Project> {
    if patch.is_empty() {
        return Arc::clone(project);
    }
    map_clip(project, clip_id, |clip| patch.apply(clip))
}
/// Patches a track's name, mute and lock state.
pub fn update_track(project: &Arc<Project>, track_id: &TrackId, patch: TrackPatch) -> Arc<Project> {
    if patch.name.is_none() && patch.muted.is_none() && patch.locked.is_none() {
        return Arc::clone(project);
    }
    with_track(project, track_id, |track| {
        let mut changed = false;
        apply_patch!(patch, track, changed, name, muted, locked);
        changed
    })
}
/// Removes a clip without closing the gap.
pub fn remove_clip(project: &Arc<Project>, clip_id: &ClipId) -> Arc<Project> {
    let Some((ti, _)) = clip_loc(project, clip_id) else {
        return Arc::clone(project);
    };
    let track_id = project.tracks[ti].id.clone();
    with_track(project, &track_id, |track| {
        track.clips.retain(|c| &c.id != clip_id);
        reconcile_crossfades(&mut track.clips);
        true
    })
}
/// Splits a clip at a timeline time, keeping source continuity across the cut.
pub fn split_clip(project: &Arc<Project>, clip_id: &ClipId, time: f64) -> Arc<Project> {
    let Some((ti, ci)) = clip_loc(project, clip_id) else {
        return Arc::clone(project);
    };
    let clip = &project.tracks[ti].clips[ci];
    if !time.is_finite() {
        return Arc::clone(project);
    }
    let local = time - clip.start;
    if local <= MIN_CLIP_DURATION || local >= clip.duration - MIN_CLIP_DURATION {
        return Arc::clone(project);
    }
    let end = clip.start + clip.duration;
    let mut left = clip.clone();
    left.duration = local;
    left.fade_out = 0.0;
    left.video_fade_out = 0.0;
    left.keyframes = slice_keyframes(&clip.keyframes, clip.start, time);
    let left = clamp_fades(left);
    let mut right = clip.clone();
    right.id = ClipId::from(crate::factory::fresh_id());
    right.start = time;
    right.duration = clip.duration - local;
    right.source_in = clip.source_in + local;
    right.fade_in = 0.0;
    right.video_fade_in = 0.0;
    right.crossfade = None;
    right.keyframes = slice_keyframes(&clip.keyframes, time, end);
    let right = clamp_fades(right);
    let track_id = project.tracks[ti].id.clone();
    with_track(project, &track_id, |track| {
        track.clips.retain(|c| &c.id != clip_id);
        track.clips.push(left);
        track.clips.push(right);
        reconcile_crossfades(&mut track.clips);
        sort_clips(&mut track.clips);
        true
    })
}
/// Trims one edge to a timeline time. The source stays locked to the timeline.
pub fn trim_clip(
    project: &Arc<Project>,
    clip_id: &ClipId,
    edge: TrimEdge,
    time: f64,
) -> Arc<Project> {
    if !time.is_finite() {
        return Arc::clone(project);
    }
    map_clip(project, clip_id, |clip| match edge {
        TrimEdge::Start => {
            let end = clip.start + clip.duration;
            let start = clamp(time, 0.0, end - MIN_CLIP_DURATION);
            let delta = start - clip.start;
            if delta.abs() < EPSILON {
                return false;
            }
            clip.start = start;
            clip.duration -= delta;
            clip.source_in = (clip.source_in + delta).max(0.0);
            clip.crossfade = None;
            true
        }
        TrimEdge::End => {
            let duration = (time - clip.start).max(MIN_CLIP_DURATION);
            if (duration - clip.duration).abs() < EPSILON {
                return false;
            }
            clip.duration = duration;
            true
        }
    })
}
/// Sets clip gain, clamped to `0..1`.
pub fn set_clip_volume(project: &Arc<Project>, clip_id: &ClipId, volume: f64) -> Arc<Project> {
    let next_volume = clamp(finite(volume, 1.0), 0.0, 1.0);
    map_clip(project, clip_id, |clip| {
        if (clip.volume - next_volume).abs() < EPSILON {
            return false;
        }
        clip.volume = next_volume;
        true
    })
}
/// Sets fade lengths, clamped into the clip (audio gain vs video-against-black).
pub fn set_clip_fades(project: &Arc<Project>, clip_id: &ClipId, fades: ClipFades) -> Arc<Project> {
    map_clip(project, clip_id, |clip| {
        let max = clip.duration.max(0.0);
        let audio = clip.kind == crate::schema::ClipKind::Audio;
        let (cur_in, cur_out) = if audio {
            (clip.fade_in, clip.fade_out)
        } else {
            (clip.video_fade_in, clip.video_fade_out)
        };
        let fade_in = clamp(finite(fades.fade_in.unwrap_or(cur_in), 0.0), 0.0, max);
        let fade_out = clamp(finite(fades.fade_out.unwrap_or(cur_out), 0.0), 0.0, max);
        if (cur_in - fade_in).abs() < EPSILON && (cur_out - fade_out).abs() < EPSILON {
            return false;
        }
        if audio {
            clip.fade_in = fade_in;
            clip.fade_out = fade_out;
        } else {
            clip.video_fade_in = fade_in;
            clip.video_fade_out = fade_out;
        }
        true
    })
}
/// Merges a partial transform and keeps every value inside sensible ranges.
pub fn set_clip_transform(
    project: &Arc<Project>,
    clip_id: &ClipId,
    patch: TransformPatch,
) -> Arc<Project> {
    map_clip(project, clip_id, |clip| {
        let mut next = clip.transform;
        let mut _changed = false;
        apply_patch!(
            patch, next, _changed, x, y, width, height, scale, rotation, opacity, radius
        );
        next.opacity = clamp(finite(next.opacity, 1.0), 0.0, 1.0);
        next.scale = finite(next.scale, 1.0).max(0.01);
        next.width = finite(next.width, clip.transform.width).max(1.0);
        next.height = finite(next.height, clip.transform.height).max(1.0);
        next.radius = finite(next.radius, 0.0).max(0.0);
        next.x = finite(next.x, 0.0);
        next.y = finite(next.y, 0.0);
        next.rotation = finite(next.rotation, 0.0);
        if transform_epsilon_eq(&next, &clip.transform) {
            return false;
        }
        clip.transform = next;
        true
    })
}
/// Creates a smooth crossfade between two adjacent clips; later clips ripple with it.
pub fn add_crossfade(
    project: &Arc<Project>,
    track_id: &TrackId,
    left_id: &ClipId,
    right_id: &ClipId,
    duration: f64,
) -> Arc<Project> {
    let Some(track) = project.tracks.iter().find(|t| &t.id == track_id) else {
        return Arc::clone(project);
    };
    if track.locked {
        return Arc::clone(project);
    }
    let clips = sorted_clips(track.clips.clone());
    let left_index = clips.iter().position(|c| &c.id == left_id);
    let right_index = clips.iter().position(|c| &c.id == right_id);
    let (Some(li), Some(ri)) = (left_index, right_index) else {
        return Arc::clone(project);
    };
    if ri != li + 1 {
        return Arc::clone(project);
    }
    let (left, right) = (&clips[li], &clips[ri]);
    let requested = finite(duration, 0.0);
    if requested <= 0.0 {
        return remove_crossfade(project, right_id);
    }
    let existing = right.crossfade.unwrap_or(0.0);
    if (right.start - (left.start + left.duration) + existing).abs() > EPSILON {
        return Arc::clone(project);
    }
    let limit = left.duration.min(right.duration);
    if limit <= MIN_CLIP_DURATION {
        return Arc::clone(project);
    }
    let next_duration = clamp(requested, MIN_CLIP_DURATION, limit);
    let delta = next_duration - existing;
    if delta.abs() < EPSILON {
        return Arc::clone(project);
    }
    let next_start = right.start - delta;
    if next_start < -EPSILON {
        return Arc::clone(project);
    }
    let updated = shift_tail(&clips, ri, -delta, Some(Some(next_duration)), true);
    with_track(project, track_id, |track| {
        track.clips = updated;
        true
    })
}
/// Removes the crossfade on the incoming clip, restoring the original spacing.
pub fn remove_crossfade(project: &Arc<Project>, clip_id: &ClipId) -> Arc<Project> {
    let Some((ti, _)) = clip_loc(project, clip_id) else {
        return Arc::clone(project);
    };
    let clips = sorted_clips(project.tracks[ti].clips.clone());
    let Some(index) = clips.iter().position(|c| &c.id == clip_id) else {
        return Arc::clone(project);
    };
    let duration = clips[index].crossfade.unwrap_or(0.0);
    if duration <= 0.0 {
        return Arc::clone(project);
    }
    let updated = shift_tail(&clips, index, duration, Some(None), false);
    let track_id = project.tracks[ti].id.clone();
    with_track(project, &track_id, |track| {
        track.clips = updated;
        true
    })
}
/// Deletes a clip and closes the gap it leaves on its own track.
pub fn ripple_delete(project: &Arc<Project>, clip_id: &ClipId) -> Arc<Project> {
    let Some((ti, ci)) = clip_loc(project, clip_id) else {
        return Arc::clone(project);
    };
    let (removed_start, removed_duration) = {
        let c = &project.tracks[ti].clips[ci];
        (c.start, c.duration)
    };
    let track_id = project.tracks[ti].id.clone();
    with_track(project, &track_id, |track| {
        let clips = std::mem::take(&mut track.clips);
        track.clips = clips
            .into_iter()
            .filter(|c| &c.id != clip_id)
            .map(|mut c| {
                if c.start >= removed_start + removed_duration - EPSILON {
                    c.start = (c.start - removed_duration).max(0.0);
                }
                c
            })
            .collect();
        reconcile_crossfades(&mut track.clips);
        sort_clips(&mut track.clips);
        true
    })
}
/// Duplicates a clip directly after itself on the same track.
pub fn duplicate_clip(project: &Arc<Project>, clip_id: &ClipId) -> Arc<Project> {
    let Some((ti, ci)) = clip_loc(project, clip_id) else {
        return Arc::clone(project);
    };
    let mut copy = project.tracks[ti].clips[ci].clone();
    copy.id = ClipId::from(crate::factory::fresh_id());
    copy.name = format!("{} copy", copy.name);
    copy.start += copy.duration;
    copy.crossfade = None;
    let track_id = project.tracks[ti].id.clone();
    with_track(project, &track_id, |track| {
        track.clips.push(copy);
        reconcile_crossfades(&mut track.clips);
        sort_clips(&mut track.clips);
        true
    })
}
macro_rules! replace_all {
    ($name:ident, $doc:literal, $field:ident, $ty:ty) => {
        #[doc = $doc]
        pub fn $name(project: &Arc<Project>, values: Vec<$ty>) -> Arc<Project> {
            if project.$field.as_deref() == Some(values.as_slice()) {
                return Arc::clone(project);
            }
            edit_project(project, |p| {
                p.$field = Some(values);
                true
            })
        }
    };
}
replace_all!(
    set_project_zooms,
    "Replaces the Effects-lane zoom blocks.",
    zooms,
    ZoomSegment
);
replace_all!(
    set_project_blurs,
    "Replaces the timeline blur/redaction blocks.",
    blurs,
    BlurBlock
);
fn camera_focus_transition(value: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        fallback
    }
}
fn sort_camera_focus(segments: &mut [CameraFocusSegment]) {
    segments.sort_by(|a, b| a.start.total_cmp(&b.start));
}
/// Adds a camera fullscreen segment, keeping the lane sorted by start.
pub fn add_camera_focus(project: &Arc<Project>, segment: CameraFocusSegment) -> Arc<Project> {
    if !segment.start.is_finite()
        || !segment.end.is_finite()
        || project.camera_focus.iter().any(|s| s.id == segment.id)
    {
        return Arc::clone(project);
    }
    let start = segment.start.max(0.0);
    let normalized = CameraFocusSegment {
        start,
        end: segment.end.max(start + MIN_CAMERA_FOCUS_DURATION),
        transition_in: camera_focus_transition(
            segment.transition_in,
            crate::schema::DEFAULT_CAMERA_FOCUS_TRANSITION,
        ),
        transition_out: camera_focus_transition(
            segment.transition_out,
            crate::schema::DEFAULT_CAMERA_FOCUS_TRANSITION,
        ),
        ..segment
    };
    edit_project(project, |p| {
        p.camera_focus.push(normalized);
        sort_camera_focus(&mut p.camera_focus);
        true
    })
}
/// Patches one camera fullscreen segment.
pub fn edit_camera_focus(
    project: &Arc<Project>,
    id: &CameraFocusId,
    patch: CameraFocusPatch,
) -> Arc<Project> {
    if patch.is_empty() {
        return Arc::clone(project);
    }
    let Some(index) = project.camera_focus.iter().position(|s| &s.id == id) else {
        return Arc::clone(project);
    };
    let current = &project.camera_focus[index];
    let start = patch
        .start
        .filter(|v| v.is_finite())
        .map_or(current.start, |v| v.max(0.0));
    let end = patch
        .end
        .filter(|v| v.is_finite())
        .map_or(current.end, |v| v.max(start + MIN_CAMERA_FOCUS_DURATION))
        .max(start + MIN_CAMERA_FOCUS_DURATION);
    let mut next_segment = current.clone();
    next_segment.start = start;
    next_segment.end = end;
    if let Some(v) = patch.transition_in {
        next_segment.transition_in = camera_focus_transition(v, current.transition_in);
    }
    if let Some(v) = patch.transition_out {
        next_segment.transition_out = camera_focus_transition(v, current.transition_out);
    }
    if next_segment == *current {
        return Arc::clone(project);
    }
    edit_project(project, |p| {
        p.camera_focus[index] = next_segment;
        sort_camera_focus(&mut p.camera_focus);
        true
    })
}
/// Removes a camera fullscreen segment.
pub fn remove_camera_focus(project: &Arc<Project>, id: &CameraFocusId) -> Arc<Project> {
    if !project.camera_focus.iter().any(|s| &s.id == id) {
        return Arc::clone(project);
    }
    edit_project(project, |p| {
        p.camera_focus.retain(|s| &s.id != id);
        true
    })
}
/// Replaces the editable keystroke overlay blocks, sorted by start time.
pub fn set_project_keystrokes(
    project: &Arc<Project>,
    mut keystrokes: Vec<KeystrokeChip>,
) -> Arc<Project> {
    keystrokes.sort_by(|a, b| a.start.total_cmp(&b.start));
    if project.keystrokes.as_deref() == Some(keystrokes.as_slice()) {
        return Arc::clone(project);
    }
    edit_project(project, |p| {
        p.keystrokes = Some(keystrokes);
        true
    })
}
/// Patches the keystroke overlay presentation without touching the blocks.
pub fn update_keystroke_style(project: &Arc<Project>, patch: KeystrokeStylePatch) -> Arc<Project> {
    if patch.is_empty() {
        return Arc::clone(project);
    }
    let mut style = project.keystroke_style.clone().unwrap_or_default();
    let mut _changed = false;
    apply_patch!(patch, style, _changed, enabled, position, size, opacity);
    if let Some(v) = patch.margin {
        style.margin = Some(clamp(finite(v, 0.0), 0.0, MAX_EDGE_MARGIN));
    }
    if project.keystroke_style.as_ref() == Some(&style) {
        return Arc::clone(project);
    }
    edit_project(project, |p| {
        p.keystroke_style = Some(style);
        true
    })
}
/// Replaces the whole caption track, sorted by start time.
pub fn set_project_captions(project: &Arc<Project>, mut captions: Vec<Caption>) -> Arc<Project> {
    captions.sort_by(|a, b| a.start.total_cmp(&b.start));
    if project.captions == captions {
        return Arc::clone(project);
    }
    edit_project(project, |p| {
        p.captions = captions;
        true
    })
}
/// Patches one caption in place, preserving word timings supplied by the editor.
pub fn update_caption(
    project: &Arc<Project>,
    caption_id: &crate::CaptionId,
    patch: CaptionPatch,
) -> Arc<Project> {
    if patch.is_empty() {
        return Arc::clone(project);
    }
    let Some(index) = project.captions.iter().position(|c| &c.id == caption_id) else {
        return Arc::clone(project);
    };
    let mut probe = project.captions[index].clone();
    if !patch.apply(&mut probe) {
        return Arc::clone(project);
    }
    edit_project(project, |p| {
        p.captions[index] = probe;
        true
    })
}
/// Moves every caption to a global 9-point anchor, clearing placement overrides and
pub fn set_all_caption_positions(
    project: &Arc<Project>,
    position: CaptionPosition,
) -> Arc<Project> {
    edit_project(project, |p| {
        let mut changed = false;
        for caption in &mut p.captions {
            let mut style = caption.style.clone().unwrap_or_default();
            style.position = position;
            if caption.style.as_ref() != Some(&style) {
                caption.style = Some(style);
                changed = true;
            }
            if caption.placement().is_some() {
                *caption = caption.clone().with_placement(None);
                changed = true;
            }
        }
        let next_default = match p.caption_style() {
            Some(mut d) => {
                d.position = position;
                d
            }
            None => p
                .captions
                .first()
                .and_then(|c| c.style.clone())
                .map_or_else(
                    || CaptionStyle {
                        position,
                        ..CaptionStyle::default()
                    },
                    |mut s| {
                        s.position = position;
                        s
                    },
                ),
        };
        if p.caption_style().as_ref() != Some(&next_default) {
            p.set_caption_style(Some(next_default));
            changed = true;
        }
        changed
    })
}
/// Applies one caption style to every caption (keeping each anchor) and the project default.
pub fn set_all_caption_style(project: &Arc<Project>, style: CaptionStyle) -> Arc<Project> {
    edit_project(project, |p| {
        let mut changed = p.caption_style().as_ref() != Some(&style);
        for caption in &mut p.captions {
            let mut next_style = style.clone();
            next_style.position = caption
                .style
                .as_ref()
                .map_or(CaptionPosition::Bottom, |s| s.position);
            if caption.style.as_ref() != Some(&next_style) {
                caption.style = Some(next_style);
                changed = true;
            }
        }
        if changed {
            p.set_caption_style(Some(style));
        }
        changed
    })
}
/// Applies one [`CaptionPreset`] look to every caption and the project default,
pub fn apply_caption_preset_to_all(project: &Arc<Project>, preset: &CaptionPreset) -> Arc<Project> {
    edit_project(project, |p| {
        let mut changed = false;
        for caption in &mut p.captions {
            let own = caption.style.clone().unwrap_or_default();
            let mut next_style = preset.style(own.position);
            next_style.margin = own.margin;
            if caption.style.as_ref() != Some(&next_style) {
                caption.style = Some(next_style);
                changed = true;
            }
        }
        let current = p.caption_style();
        let mut next_default = match &current {
            Some(d) => preset.style(d.position),
            None => preset.style(
                p.captions
                    .first()
                    .and_then(|c| c.style.as_ref())
                    .map_or(CaptionPosition::Bottom, |s| s.position),
            ),
        };
        next_default.margin = current.as_ref().and_then(|d| d.margin);
        if current.as_ref() != Some(&next_default) {
            p.set_caption_style(Some(next_default));
            changed = true;
        }
        changed
    })
}
/// Moves every keystroke chip to a global 9-point anchor and clears placement overrides.
pub fn set_all_keystroke_positions(
    project: &Arc<Project>,
    position: KeystrokePosition,
) -> Arc<Project> {
    edit_project(project, |p| {
        let mut changed = false;
        if let Some(chips) = p.keystrokes.as_deref_mut() {
            for chip in chips {
                if chip.placement().is_some() {
                    *chip = chip.clone().with_placement(None);
                    changed = true;
                }
            }
        }
        let mut style = p.keystroke_style.clone().unwrap_or_default();
        if style.position != position {
            style.position = position;
            changed = true;
        }
        if changed {
            p.keystroke_style = Some(style);
        }
        changed
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::create_demo_project;
    fn demo() -> Arc<Project> {
        Arc::new(create_demo_project())
    }
    fn clip<'a>(project: &'a Arc<Project>, id: &str) -> &'a Clip {
        project.find_clip(&ClipId::from(id)).expect("clip")
    }
    fn same(a: &Arc<Project>, b: &Arc<Project>) {
        assert!(Arc::ptr_eq(a, b), "expected no-op");
    }
    #[test]
    fn edits_are_real_and_no_ops_keep_the_arc() {
        let project = demo();
        let next = set_clip_volume(&project, &ClipId::from("clip-mic"), 0.5);
        assert!(!Arc::ptr_eq(&project, &next));
        assert_eq!(clip(&next, "clip-mic").volume, 0.5);
        let (scr, track) = (ClipId::from("clip-screen"), TrackId::from("track-screen"));
        for noop in [
            set_clip_volume(&project, &ClipId::from("clip-mic"), 1.0),
            split_clip(&project, &scr, 0.01),
            trim_clip(&project, &scr, TrimEdge::End, 27.00001),
            move_clip(&project, &scr, &track, 0.0),
            remove_clip(&project, &ClipId::from("missing")),
        ] {
            same(&project, &noop);
        }
    }
    #[test]
    fn split_keeps_source_continuity_and_sorts() {
        let next = split_clip(&demo(), &ClipId::from("clip-screen"), 10.0);
        let track = next
            .tracks
            .iter()
            .find(|t| t.id.as_str() == "track-screen")
            .expect("track");
        assert_eq!(track.clips.len(), 2);
        assert!(track.clips.windows(2).all(|p| p[0].start <= p[1].start));
        let (l, r) = (&track.clips[0], &track.clips[1]);
        assert_eq!((l.duration, l.source_in), (10.0, 0.0));
        assert_eq!((r.start, r.source_in, r.duration), (10.0, 10.0, 17.0));
        assert_eq!((l.fade_out, r.fade_in), (0.0, 0.0));
    }
    #[test]
    fn transforms_clamp_and_tracks_stack_by_kind() {
        let patch = TransformPatch {
            opacity: Some(2.0),
            scale: Some(0.0),
            width: Some(0.0),
            ..Default::default()
        };
        let t = clip(
            &set_clip_transform(&demo(), &ClipId::from("clip-screen"), patch),
            "clip-screen",
        )
        .transform;
        assert_eq!((t.opacity, t.scale, t.width), (1.0, 0.01, 1.0));
        let project = demo();
        let video = add_track(&project, TrackKind::Video, None);
        assert_eq!(
            (video.tracks[0].kind, video.tracks[0].name.as_str()),
            (TrackKind::Video, "Video 3")
        );
        let audio = add_track(&project, TrackKind::Audio, None);
        let last = audio.tracks.last().expect("track");
        assert_eq!(
            (last.kind, last.name.as_str()),
            (TrackKind::Audio, "Audio 3")
        );
    }
}
