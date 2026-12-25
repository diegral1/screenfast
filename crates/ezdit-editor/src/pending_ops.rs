//! Pending timeline gestures as pure project edits (one clone per batch gesture).
use crate::util::{
    EPSILON, apply_edit, clamp, extra_bool, extra_number, js_round, new_uuid, via_model,
};
use ezdit_core::{CameraFocusId, CaptionId, ClipId, TrackId, ZoomId};
use ezdit_model::{
    CameraFocusPatch, CameraFocusSegment, Caption, CaptionWord, Clip, ClipKeyframes, Project,
    Track, ZoomEase, ZoomFocusMode, ZoomSegment, ZoomSpotlight,
};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
fn by_start(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}
fn sort_clips(clips: &mut [Clip]) {
    clips.sort_by(|a, b| by_start(a.start, b.start));
}
fn reconcile(clips: &mut [Clip]) {
    for i in 0..clips.len() {
        let Some(cf) = clips[i].crossfade.filter(|cf| *cf != 0.0 && !cf.is_nan()) else {
            continue;
        };
        if !(i > 0
            && (clips[i].start - (clips[i - 1].start + clips[i - 1].duration) + cf).abs()
                <= EPSILON)
        {
            clips[i].crossfade = None;
        }
    }
}
fn clip_loc(p: &Project, id: &ClipId) -> Option<(usize, usize)> {
    p.tracks
        .iter()
        .enumerate()
        .find_map(|(ti, t)| t.clips.iter().position(|c| &c.id == id).map(|ci| (ti, ci)))
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Optional track flags kept in the extra map.
pub struct TrackExtras {
    /// Solo override, when set.
    pub solo: Option<bool>,
    /// Hidden override, when set.
    pub hidden: Option<bool>,
    /// Volume override, when set.
    pub volume: Option<f64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Resolved track flags and gain.
pub struct ResolvedTrackExtras {
    /// Whether the track is soloed.
    pub solo: bool,
    /// Whether the track is hidden.
    pub hidden: bool,
    /// Track gain (1.0 = unity).
    pub volume: f64,
}
/// Reads the timeline extras with their schema defaults.
pub fn read_track_extras(track: &Track) -> ResolvedTrackExtras {
    ResolvedTrackExtras {
        solo: extra_bool(&track.extra, "solo").unwrap_or(false),
        hidden: extra_bool(&track.extra, "hidden").unwrap_or(false),
        volume: extra_number(&track.extra, "volume").unwrap_or(1.0),
    }
}
/// Updates one track's solo/hidden/volume extras (input unchanged when identical).
pub fn set_track_extras(project: &Project, track_id: &TrackId, patch: TrackExtras) -> Project {
    apply_edit(project, |p| {
        let Some(track) = p.tracks.iter_mut().find(|t| &t.id == track_id) else {
            return false;
        };
        let cur = read_track_extras(track);
        let vol = patch.volume.unwrap_or(cur.volume);
        let next = ResolvedTrackExtras {
            solo: patch.solo.unwrap_or(cur.solo),
            hidden: patch.hidden.unwrap_or(cur.hidden),
            volume: if vol.is_finite() {
                clamp(vol, 0.0, 2.0)
            } else {
                1.0
            },
        };
        if next == cur {
            return false;
        }
        track.extra.insert("solo".into(), next.solo.into());
        track.extra.insert("hidden".into(), next.hidden.into());
        track.extra.insert(
            "volume".into(),
            serde_json::Number::from_f64(next.volume)
                .map_or(serde_json::Value::Null, serde_json::Value::Number),
        );
        true
    })
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// One clip move in a multi-clip gesture.
pub struct ClipMove {
    /// Clip being moved.
    pub clip_id: ClipId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Destination track, or its current track when `None`.
    pub track_id: Option<TrackId>,
    /// New start time in seconds.
    pub start: f64,
}
/// Moves several clips on a single project clone.
pub fn move_clips(project: &Project, moves: &[ClipMove]) -> Project {
    apply_edit(project, |p| {
        let mut changed = false;
        for m in moves {
            let Some((si, ci)) = clip_loc(p, &m.clip_id) else {
                continue;
            };
            let target = m
                .track_id
                .clone()
                .unwrap_or_else(|| p.tracks[si].id.clone());
            let Some(ti) = p.tracks.iter().position(|t| t.id == target) else {
                continue;
            };
            if p.tracks[si].kind != p.tracks[ti].kind || p.tracks[si].locked || p.tracks[ti].locked
            {
                continue;
            }
            let next_start = if m.start.is_finite() {
                m.start
            } else {
                p.tracks[si].clips[ci].start
            }
            .max(0.0);
            if si == ti && (next_start - p.tracks[si].clips[ci].start).abs() < EPSILON {
                continue;
            }
            if si == ti {
                let c = &mut p.tracks[si].clips[ci];
                c.start = next_start;
                c.crossfade = None;
                reconcile(&mut p.tracks[si].clips);
                sort_clips(&mut p.tracks[si].clips);
            } else {
                let mut moved = p.tracks[si].clips.remove(ci);
                moved.start = next_start;
                moved.crossfade = None;
                reconcile(&mut p.tracks[si].clips);
                p.tracks[ti].clips.push(moved);
                reconcile(&mut p.tracks[ti].clips);
                sort_clips(&mut p.tracks[ti].clips);
            }
            changed = true;
        }
        changed
    })
}
/// Removes several clips on a single project clone.
pub fn remove_clips(project: &Project, clip_ids: &[ClipId]) -> Project {
    apply_edit(project, |p| {
        let mut changed = false;
        for track in &mut p.tracks {
            let n = track.clips.len();
            track.clips.retain(|c| !clip_ids.contains(&c.id));
            if track.clips.len() != n {
                reconcile(&mut track.clips);
                changed = true;
            }
        }
        changed
    })
}
/// Removes a track and every clip on it. Locked tracks are protected.
pub fn remove_track(project: &Project, track_id: &TrackId) -> Project {
    apply_edit(project, |p| {
        match p.tracks.iter().find(|t| &t.id == track_id) {
            Some(t) if !t.locked => {
                p.tracks.retain(|t| &t.id != track_id);
                true
            }
            _ => false,
        }
    })
}
/// Moves a track `delta` slots inside its own kind group.
pub fn move_track(project: &Project, track_id: &TrackId, delta: i32) -> Project {
    apply_edit(project, |p| {
        let Some(track) = p.tracks.iter().find(|t| &t.id == track_id) else {
            return false;
        };
        let group: Vec<usize> = p
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.kind == track.kind)
            .map(|(i, _)| i)
            .collect();
        let Some(pos) = group.iter().position(|&i| p.tracks[i].id == *track_id) else {
            return false;
        };
        let Some(&neighbor) = pos
            .checked_add_signed(delta as isize)
            .and_then(|j| group.get(j))
        else {
            return false;
        };
        p.tracks.swap(group[pos], neighbor);
        true
    })
}
fn clamp_clip_fades(c: &mut Clip) {
    let max = c.duration.max(0.0);
    for f in [
        &mut c.fade_in,
        &mut c.fade_out,
        &mut c.video_fade_in,
        &mut c.video_fade_out,
    ] {
        *f = clamp(*f, 0.0, max);
    }
}
fn slice_keyframes(k: &ClipKeyframes, start: f64, end: f64) -> ClipKeyframes {
    let slice = |frames: &Option<Vec<ezdit_model::Keyframe>>| {
        let kept: Vec<_> = frames
            .as_ref()?
            .iter()
            .filter(|f| f.time >= start - EPSILON && f.time <= end + EPSILON)
            .cloned()
            .collect();
        (!kept.is_empty()).then_some(kept)
    };
    ClipKeyframes {
        scale: slice(&k.scale),
        x: slice(&k.x),
        y: slice(&k.y),
    }
}
fn split_one(p: &mut Project, clip_id: &ClipId, time: f64) -> bool {
    let Some((ti, ci)) = clip_loc(p, clip_id) else {
        return false;
    };
    let orig = p.tracks[ti].clips[ci].clone();
    let local = time - orig.start;
    if !time.is_finite() || local <= 0.05 || local >= orig.duration - 0.05 {
        return false;
    }
    let (lk, rk) = (
        slice_keyframes(&orig.keyframes, orig.start, time),
        slice_keyframes(&orig.keyframes, time, orig.start + orig.duration),
    );
    let mut left = orig.clone();
    left.duration = local;
    left.fade_out = 0.0;
    left.video_fade_out = 0.0;
    left.keyframes = lk;
    clamp_clip_fades(&mut left);
    let mut right = orig;
    right.id = ClipId::from(new_uuid());
    right.start = time;
    right.duration -= local;
    right.source_in += local;
    right.fade_in = 0.0;
    right.video_fade_in = 0.0;
    right.crossfade = None;
    right.keyframes = rk;
    clamp_clip_fades(&mut right);
    p.tracks[ti].clips[ci] = left;
    p.tracks[ti].clips.push(right);
    reconcile(&mut p.tracks[ti].clips);
    sort_clips(&mut p.tracks[ti].clips);
    true
}
fn ripple_one(p: &mut Project, clip_id: &ClipId) -> bool {
    let Some((ti, ci)) = clip_loc(p, clip_id) else {
        return false;
    };
    let (rs, rd) = (
        p.tracks[ti].clips[ci].start,
        p.tracks[ti].clips[ci].duration,
    );
    p.tracks[ti].clips.retain(|c| &c.id != clip_id);
    for c in &mut p.tracks[ti].clips {
        if c.start >= rs + rd - EPSILON {
            c.start = (c.start - rd).max(0.0);
        }
    }
    reconcile(&mut p.tracks[ti].clips);
    sort_clips(&mut p.tracks[ti].clips);
    true
}
/// Splits every selected clip containing `time`, on a single project clone.
pub fn split_clips_at_time(project: &Project, clip_ids: &[ClipId], time: f64) -> Project {
    apply_edit(project, |p| {
        let mut changed = false;
        for id in clip_ids {
            changed |= split_one(p, id, time);
        }
        changed
    })
}
/// Ripple-deletes several clips on a single project clone.
pub fn ripple_delete_many(project: &Project, clip_ids: &[ClipId]) -> Project {
    apply_edit(project, |p| {
        let mut changed = false;
        for id in clip_ids {
            changed |= ripple_one(p, id);
        }
        changed
    })
}
/// Clips that can be split at `time` (decides whether the S key is a no-op).
pub fn splittable_clips_at_time(project: &Project, clip_ids: &[ClipId], time: f64) -> Vec<ClipId> {
    project
        .tracks
        .iter()
        .filter(|t| !t.locked)
        .flat_map(|t| &t.clips)
        .filter(|c| {
            clip_ids.contains(&c.id) && time - c.start > 0.05 && time - c.start < c.duration - 0.05
        })
        .map(|c| c.id.clone())
        .collect()
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Patch applied to an editable zoom block.
pub struct ZoomPatch {
    /// New start time, when changing it.
    pub start: Option<f64>,
    /// New end time, when changing it.
    pub end: Option<f64>,
    /// New zoom scale, when changing it.
    pub scale: Option<f64>,
    /// New focus patch, when changing it.
    pub focus: Option<ZoomFocusPatch>,
    /// New spotlight patch, when changing it.
    pub spotlight: Option<ZoomSpotlightPatch>,
    /// New easing, when changing it.
    pub ease: Option<ZoomEase>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Partial zoom focus.
pub struct ZoomFocusPatch {
    /// New focus mode, when changing it.
    pub mode: Option<ZoomFocusMode>,
    /// New focus x, when changing it.
    pub x: Option<f64>,
    /// New focus y, when changing it.
    pub y: Option<f64>,
}
/// Partial zoom spotlight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoomSpotlightPatch {
    /// The `enabled`.
    pub enabled: Option<bool>,
    /// The `dim`.
    pub dim: Option<f64>,
    /// The `radius`.
    pub radius: Option<f64>,
    /// The `feather`.
    pub feather: Option<f64>,
}
const MIN_ZOOM_DURATION: f64 = 0.2;
pub(crate) fn default_zoom_spotlight() -> ZoomSpotlight {
    ZoomSpotlight {
        enabled: false,
        dim: 0.35,
        radius: 0.28,
        feather: 0.35,
    }
}
/// Returns the project's zoom blocks.
pub fn read_zooms(project: &Project) -> Vec<ZoomSegment> {
    project.zooms.clone().unwrap_or_default()
}
fn with_zooms(project: &Project, mut zooms: Vec<ZoomSegment>) -> Project {
    zooms.sort_by(|a, b| by_start(a.start, b.start));
    via_model(project, |a| ezdit_model::ops::set_project_zooms(a, zooms))
}
fn edit_zoom(
    project: &Project,
    id: &ZoomId,
    f: impl FnOnce(&ZoomSegment) -> Option<ZoomSegment>,
) -> Project {
    let mut zooms = read_zooms(project);
    let Some(i) = zooms.iter().position(|z| &z.id == id) else {
        return project.clone();
    };
    let Some(next) = f(&zooms[i]) else {
        return project.clone();
    };
    zooms[i] = next;
    with_zooms(project, zooms)
}
/// Creates a zoom block with the editor defaults.
pub fn create_zoom_segment(id: ZoomId, start: f64, duration: f64) -> ZoomSegment {
    let start = start.max(0.0);
    ZoomSegment {
        id,
        start,
        end: start + MIN_ZOOM_DURATION.max(duration),
        scale: 1.5,
        spotlight: Some(default_zoom_spotlight()),
        ease: Some(ZoomEase::Spring),
        ..ZoomSegment::default()
    }
}
/// Adds a zoom block and keeps the lane sorted by start.
pub fn add_zoom(project: &Project, zoom: ZoomSegment) -> Project {
    let mut zooms = read_zooms(project);
    zooms.push(zoom);
    with_zooms(project, zooms)
}
/// Removes a zoom block.
pub fn remove_zoom(project: &Project, zoom_id: &ZoomId) -> Project {
    if read_zooms(project).iter().any(|z| &z.id == zoom_id) {
        with_zooms(
            project,
            read_zooms(project)
                .into_iter()
                .filter(|z| &z.id != zoom_id)
                .collect(),
        )
    } else {
        project.clone()
    }
}
fn retimed(z: &ZoomSegment, start: f64, end: f64) -> Option<ZoomSegment> {
    ((start - z.start).abs() >= 1e-9 || (end - z.end).abs() >= 1e-9).then(|| ZoomSegment {
        start,
        end,
        ..z.clone()
    })
}
/// Moves a zoom block, keeping its duration.
pub fn move_zoom(project: &Project, zoom_id: &ZoomId, start: f64) -> Project {
    edit_zoom(project, zoom_id, |z| {
        let s = start.max(0.0);
        retimed(z, s, s + (z.end - z.start))
    })
}
/// Trims one edge of a zoom block.
pub fn trim_zoom(project: &Project, zoom_id: &ZoomId, edge: &str, time: f64) -> Project {
    edit_zoom(project, zoom_id, |z| {
        let (start, end) = if edge == "start" {
            (time.min(z.end - MIN_ZOOM_DURATION).max(0.0), z.end)
        } else {
            (z.start, (z.start + MIN_ZOOM_DURATION).max(time))
        };
        retimed(z, start, end)
    })
}
/// Applies an editable-field patch to a zoom block.
pub fn update_zoom(project: &Project, zoom_id: &ZoomId, patch: &ZoomPatch) -> Project {
    edit_zoom(project, zoom_id, |z| {
        let mut z = z.clone();
        if let Some(v) = patch.start {
            z.start = v.max(0.0);
        }
        if let Some(v) = patch.end {
            z.end = v.max(z.start + MIN_ZOOM_DURATION);
        }
        if let Some(v) = patch.scale {
            z.scale = v.max(1.0);
        }
        if let Some(f) = patch.focus {
            z.focus.mode = f.mode.unwrap_or(z.focus.mode);
            z.focus.x = f.x.unwrap_or(z.focus.x);
            z.focus.y = f.y.unwrap_or(z.focus.y);
        }
        if let Some(s) = patch.spotlight {
            let b = z.spotlight.unwrap_or_else(default_zoom_spotlight);
            z.spotlight = Some(ZoomSpotlight {
                enabled: s.enabled.unwrap_or(b.enabled),
                dim: s.dim.unwrap_or(b.dim),
                radius: s.radius.unwrap_or(b.radius),
                feather: s.feather.unwrap_or(b.feather),
            });
        }
        if patch.ease.is_some() {
            z.ease = patch.ease;
        }
        Some(z)
    })
}
/// Creates a camera fullscreen segment with the default 0.85s ramps.
pub fn create_camera_focus_segment(
    id: CameraFocusId,
    start: f64,
    duration: f64,
) -> CameraFocusSegment {
    let start = start.max(0.0);
    CameraFocusSegment {
        id,
        start,
        end: start + ezdit_model::MIN_CAMERA_FOCUS_DURATION.max(duration),
        transition_in: ezdit_model::DEFAULT_CAMERA_FOCUS_TRANSITION,
        transition_out: ezdit_model::DEFAULT_CAMERA_FOCUS_TRANSITION,
        extra: Default::default(),
    }
}
/// Adds a camera fullscreen segment and keeps the lane sorted by start.
pub fn add_camera_focus(project: &Project, segment: CameraFocusSegment) -> Project {
    via_model(project, |a| ezdit_model::ops::add_camera_focus(a, segment))
}
/// Removes a camera fullscreen segment.
pub fn remove_camera_focus(project: &Project, id: &CameraFocusId) -> Project {
    via_model(project, |a| ezdit_model::ops::remove_camera_focus(a, id))
}
/// Moves a camera fullscreen segment, keeping its duration and ramps.
pub fn move_camera_focus(project: &Project, id: &CameraFocusId, start: f64) -> Project {
    let Some(seg) = project.camera_focus.iter().find(|s| &s.id == id) else {
        return project.clone();
    };
    let (dur, start) = (
        (seg.end - seg.start).max(ezdit_model::MIN_CAMERA_FOCUS_DURATION),
        start.max(0.0),
    );
    via_model(project, |a| {
        ezdit_model::ops::edit_camera_focus(
            a,
            id,
            CameraFocusPatch {
                start: Some(start),
                end: Some(start + dur),
                ..Default::default()
            },
        )
    })
}
/// Trims one edge (`"start"` / `"end"`) of a camera fullscreen segment.
pub fn trim_camera_focus(project: &Project, id: &CameraFocusId, edge: &str, time: f64) -> Project {
    let patch = if edge == "start" {
        CameraFocusPatch {
            start: Some(time),
            ..Default::default()
        }
    } else {
        CameraFocusPatch {
            end: Some(time),
            ..Default::default()
        }
    };
    via_model(project, |a| {
        ezdit_model::ops::edit_camera_focus(a, id, patch)
    })
}
const MIN_CAPTION_DURATION: f64 = 0.1;
fn words_to_text(words: &[CaptionWord]) -> String {
    words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}
fn with_captions(project: &Project, captions: Vec<Caption>) -> Project {
    via_model(project, |a| {
        ezdit_model::ops::set_project_captions(a, captions)
    })
}
fn map_caption(
    project: &Project,
    id: &CaptionId,
    f: impl FnOnce(&Caption) -> Option<Caption>,
) -> Project {
    let Some(i) = project.captions.iter().position(|c| &c.id == id) else {
        return project.clone();
    };
    let Some(next) = f(&project.captions[i]) else {
        return project.clone();
    };
    let mut caps = project.captions.clone();
    caps[i] = next;
    with_captions(project, caps)
}
/// Creates a caption block with the editor defaults.
pub fn create_caption(id: CaptionId, start: f64, duration: f64, text: &str) -> Caption {
    let start = start.max(0.0);
    Caption {
        id,
        start,
        end: start + MIN_CAPTION_DURATION.max(duration),
        text: text.to_owned(),
        ..Caption::default()
    }
}
/// Adds a caption and keeps the lane sorted.
pub fn add_caption(project: &Project, caption: Caption) -> Project {
    let mut caps = project.captions.clone();
    caps.push(caption);
    with_captions(project, caps)
}
/// Removes a caption.
pub fn remove_caption(project: &Project, caption_id: &CaptionId) -> Project {
    if project.captions.iter().any(|c| &c.id == caption_id) {
        with_captions(
            project,
            project
                .captions
                .iter()
                .filter(|c| &c.id != caption_id)
                .cloned()
                .collect(),
        )
    } else {
        project.clone()
    }
}
/// Rewrites caption text, preserving word timing when the token count is unchanged.
pub fn update_caption_text(project: &Project, caption_id: &CaptionId, text: &str) -> Project {
    map_caption(project, caption_id, |cap| {
        let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let tokens: Vec<&str> = clean.split_whitespace().collect();
        let same = cap.words.is_empty()
            || (cap.words.len() == tokens.len()
                && cap.words.iter().zip(&tokens).all(|(w, t)| w.text == **t));
        if cap.text == clean && same {
            return None;
        }
        let words = (!same).then(|| {
            if cap.words.len() == tokens.len() {
                cap.words
                    .iter()
                    .zip(&tokens)
                    .map(|(w, t)| CaptionWord {
                        text: (**t).to_owned(),
                        ..w.clone()
                    })
                    .collect()
            } else {
                Vec::new()
            }
        });
        let mut cap = cap.clone();
        cap.text = clean;
        if let Some(words) = words {
            cap.words = words;
        }
        Some(cap)
    })
}
/// Moves a caption and its word timings.
pub fn move_caption(project: &Project, caption_id: &CaptionId, start: f64) -> Project {
    map_caption(project, caption_id, |cap| {
        let next = start.max(0.0);
        let delta = next - cap.start;
        (delta.abs() >= 1e-9).then(|| {
            let mut cap = cap.clone();
            cap.start = next;
            cap.end += delta;
            for w in &mut cap.words {
                w.start += delta;
                w.end += delta;
            }
            cap
        })
    })
}
/// Trims one edge of a caption, dropping words outside the new range.
pub fn trim_caption(project: &Project, caption_id: &CaptionId, edge: &str, time: f64) -> Project {
    map_caption(project, caption_id, |cap| {
        let start = if edge == "start" {
            time.min(cap.end - MIN_CAPTION_DURATION).max(0.0)
        } else {
            cap.start
        };
        let end = if edge == "end" {
            (cap.start + MIN_CAPTION_DURATION).max(time)
        } else {
            cap.end
        };
        if (start - cap.start).abs() < 1e-9 && (end - cap.end).abs() < 1e-9 {
            return None;
        }
        let mut cap = cap.clone();
        cap.start = start;
        cap.end = end;
        cap.words
            .retain(|w| w.end > start + 1e-6 && w.start < end - 1e-6);
        if !cap.words.is_empty() {
            cap.text = words_to_text(&cap.words)
        }
        Some(cap)
    })
}
/// Splits a caption at a timeline time.
pub fn split_caption(project: &Project, caption_id: &CaptionId, time: f64) -> Project {
    let Some(cap) = project
        .captions
        .iter()
        .find(|c| &c.id == caption_id)
        .cloned()
    else {
        return project.clone();
    };
    if time <= cap.start + MIN_CAPTION_DURATION || time >= cap.end - MIN_CAPTION_DURATION {
        return project.clone();
    }
    let mut left_words: Vec<CaptionWord> = cap
        .words
        .iter()
        .filter(|w| w.start < time)
        .cloned()
        .collect();
    let mut right_words: Vec<CaptionWord> = cap
        .words
        .iter()
        .filter(|w| w.start >= time)
        .cloned()
        .collect();
    let (mut left_text, mut right_text) = (String::new(), String::new());
    if !left_words.is_empty() && !right_words.is_empty() {
        left_text = words_to_text(&left_words);
        right_text = words_to_text(&right_words);
    }
    if left_text.is_empty() || right_text.is_empty() {
        let ratio = (time - cap.start) / (cap.end - cap.start);
        let tokens: Vec<&str> = cap.text.split_whitespace().collect();
        if tokens.len() >= 2 {
            let i = (js_round(tokens.len() as f64 * ratio) as usize).clamp(1, tokens.len() - 1);
            left_text = tokens[..i].join(" ");
            right_text = tokens[i..].join(" ");
        } else {
            let chars: Vec<char> = cap.text.chars().collect();
            if chars.len() < 2 {
                return project.clone();
            }
            let i = (js_round(chars.len() as f64 * ratio) as usize).clamp(1, chars.len() - 1);
            left_text = chars[..i].iter().collect::<String>().trim().to_owned();
            right_text = chars[i..].iter().collect::<String>().trim().to_owned();
        }
        left_words.clear();
        right_words.clear();
        if left_text.is_empty() || right_text.is_empty() {
            return project.clone();
        }
    }
    let mut left = cap.clone();
    left.end = time;
    left.text = left_text;
    left.words = left_words;
    let mut right = cap;
    right.id = CaptionId::from(new_uuid());
    right.start = time;
    right.text = right_text;
    right.words = right_words;
    let mut caps: Vec<Caption> = project
        .captions
        .iter()
        .filter(|c| &c.id != caption_id)
        .cloned()
        .collect();
    caps.push(left);
    caps.push(right);
    with_captions(project, caps)
}
/// Merges a caption with an explicit neighbour or the next/previous caption.
pub fn merge_caption(
    project: &Project,
    caption_id: &CaptionId,
    neighbor_id: Option<&CaptionId>,
) -> Project {
    let mut sorted = project.captions.clone();
    sorted.sort_by(|a, b| by_start(a.start, b.start));
    let Some(i) = sorted.iter().position(|c| &c.id == caption_id) else {
        return project.clone();
    };
    let selected = sorted[i].clone();
    let neighbor = match neighbor_id {
        Some(id) => sorted.iter().find(|c| &c.id == id).cloned(),
        None => sorted
            .get(i + 1)
            .or_else(|| i.checked_sub(1).and_then(|j| sorted.get(j)))
            .cloned(),
    };
    let Some(neighbor) = neighbor.filter(|n| n.id != selected.id) else {
        return project.clone();
    };
    let (earlier, later) = if selected.start <= neighbor.start {
        (selected, neighbor)
    } else {
        (neighbor, selected)
    };
    let mut words = earlier.words.clone();
    words.extend(later.words.clone());
    words.sort_by(|a, b| by_start(a.start, b.start));
    let text = format!("{} {}", earlier.text, later.text).trim().to_owned();
    let (earlier_id, later_id) = (earlier.id.clone(), later.id.clone());
    let mut merged = earlier;
    merged.end = merged.end.max(later.end);
    merged.text = text;
    merged.words = words;
    let mut caps: Vec<Caption> = project
        .captions
        .iter()
        .filter(|c| c.id != earlier_id && c.id != later_id)
        .cloned()
        .collect();
    caps.push(merged);
    with_captions(project, caps)
}
