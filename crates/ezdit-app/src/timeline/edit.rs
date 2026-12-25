use super::state::{Edge, SegmentRef};
use ezdit_editor::keys_lane::{
    add_keystroke_block, create_keystroke_block, move_keystroke_block, remove_keystroke_block,
    trim_keystroke_block,
};
use ezdit_editor::{
    TimelineSelection, add_camera_focus, add_caption, add_zoom, create_caption, move_camera_focus,
    move_caption, move_zoom, remove_camera_focus, remove_caption, remove_clips, remove_zoom,
    trim_camera_focus, trim_caption, trim_zoom,
};
use ezdit_model::{
    BlurBlock, BlurBlockId, CameraFocusId, CaptionId, ClipId, KeystrokeId, KeystrokeKind, Project,
    TrackId, ZoomId, now_iso8601,
};
const MIN_CLIP: f64 = 0.1;
const MIN_BLUR: f64 = 0.1;
fn touch(project: &Project, tracks: Vec<ezdit_model::Track>) -> Project {
    Project {
        tracks,
        updated_at: now_iso8601(),
        ..project.clone()
    }
}
fn clip_slot(project: &Project, clip_id: &ClipId) -> Option<(usize, usize)> {
    let track_index = project
        .tracks
        .iter()
        .position(|track| !track.locked && track.clips.iter().any(|clip| &clip.id == clip_id))?;
    let clip_index = project.tracks[track_index]
        .clips
        .iter()
        .position(|clip| &clip.id == clip_id)?;
    Some((track_index, clip_index))
}
pub(crate) fn trim_clip(project: &Project, clip_id: &ClipId, edge: Edge, time: f64) -> Project {
    let Some((track_index, clip_index)) = clip_slot(project, clip_id) else {
        return project.clone();
    };
    let clip = &project.tracks[track_index].clips[clip_index];
    let end = clip.start + clip.duration;
    let mut next = clip.clone();
    match edge {
        Edge::Start => {
            let start = time.clamp(0.0, end - MIN_CLIP);
            let delta = start - clip.start;
            if delta.abs() < 1e-9 {
                return project.clone();
            }
            next.start = start;
            next.duration = end - start;
            next.source_in = (clip.source_in + delta).max(0.0);
        }
        Edge::End => {
            let duration = (time - clip.start).max(MIN_CLIP);
            if (duration - clip.duration).abs() < 1e-9 {
                return project.clone();
            }
            next.duration = duration;
        }
    }
    next.crossfade = None;
    let mut project = project.clone();
    project.tracks[track_index].clips[clip_index] = next;
    project.updated_at = now_iso8601();
    project
}
pub(crate) fn clip_fades(clip: &ezdit_model::Clip) -> (f64, f64) {
    if clip.kind == ezdit_model::ClipKind::Audio {
        (clip.fade_in, clip.fade_out)
    } else {
        (clip.video_fade_in, clip.video_fade_out)
    }
}
pub(crate) fn set_clip_fade(
    project: &Project,
    clip_id: &ClipId,
    edge: Edge,
    value: f64,
) -> Project {
    let Some((track_index, clip_index)) = clip_slot(project, clip_id) else {
        return project.clone();
    };
    let clip = &project.tracks[track_index].clips[clip_index];
    let (fade_in, fade_out) = clip_fades(clip);
    let (current, other) = match edge {
        Edge::Start => (fade_in, fade_out),
        Edge::End => (fade_out, fade_in),
    };
    let clamped = ezdit_editor::clamp_fade(value, clip.duration, other);
    if (clamped - current).abs() < 1e-9 {
        return project.clone();
    }
    let mut next = project.clone();
    let target = &mut next.tracks[track_index].clips[clip_index];
    match (edge, target.kind == ezdit_model::ClipKind::Audio) {
        (Edge::Start, true) => target.fade_in = clamped,
        (Edge::End, true) => target.fade_out = clamped,
        (Edge::Start, false) => target.video_fade_in = clamped,
        (Edge::End, false) => target.video_fade_out = clamped,
    }
    next
}
pub(crate) fn move_segment(project: &Project, target: &SegmentRef, start: f64) -> Project {
    match target {
        SegmentRef::Zoom(id) => move_zoom(project, id, start.max(0.0)),
        SegmentRef::Caption(id) => move_caption(project, id, start.max(0.0)),
        SegmentRef::Keystroke(id) => move_keystroke_block(project, id, start.max(0.0)),
        SegmentRef::Blur(id) => update_blur(project, id, |blur| {
            blur.start = start.max(0.0);
        }),
        SegmentRef::CameraFocus(id) => move_camera_focus(project, id, start),
    }
}
pub(crate) fn trim_segment(
    project: &Project,
    target: &SegmentRef,
    edge: Edge,
    time: f64,
) -> Project {
    let edge_name = match edge {
        Edge::Start => "start",
        Edge::End => "end",
    };
    match target {
        SegmentRef::Zoom(id) => trim_zoom(project, id, edge_name, time),
        SegmentRef::Caption(id) => trim_caption(project, id, edge_name, time),
        SegmentRef::Keystroke(id) => trim_keystroke_block(project, id, edge_name, time),
        SegmentRef::Blur(id) => update_blur(project, id, |blur| match edge {
            Edge::Start => {
                let end = blur.start + blur.duration;
                let start = time.clamp(0.0, end - MIN_BLUR);
                blur.start = start;
                blur.duration = (end - start).max(MIN_BLUR);
            }
            Edge::End => blur.duration = (time - blur.start).max(MIN_BLUR),
        }),
        SegmentRef::CameraFocus(id) => trim_camera_focus(project, id, edge_name, time),
    }
}
fn update_blur(
    project: &Project,
    id: &BlurBlockId,
    mut edit: impl FnMut(&mut BlurBlock),
) -> Project {
    let mut next = project.clone();
    let Some(block) = next
        .blurs
        .as_mut()
        .and_then(|blocks| blocks.iter_mut().find(|block| &block.id == id))
    else {
        return project.clone();
    };
    let before = block.clone();
    edit(block);
    if *block == before {
        return project.clone();
    }
    next.updated_at = now_iso8601();
    next
}
fn find_bounds<T>(
    list: &[T],
    hit: impl Fn(&T) -> bool,
    range: impl Fn(&T) -> (f64, f64),
) -> Option<(f64, f64)> {
    list.iter().find(|item| hit(item)).map(range)
}
pub(crate) fn segment_bounds(project: &Project, target: &SegmentRef) -> Option<(f64, f64)> {
    match target {
        SegmentRef::Zoom(id) => find_bounds(
            project.zooms.as_deref().unwrap_or_default(),
            |z| &z.id == id,
            |z| (z.start, z.end),
        ),
        SegmentRef::Caption(id) => {
            find_bounds(&project.captions, |c| &c.id == id, |c| (c.start, c.end))
        }
        SegmentRef::Keystroke(id) => find_bounds(
            project.keystrokes.as_deref().unwrap_or_default(),
            |c| &c.id == id,
            |c| (c.start, c.end),
        ),
        SegmentRef::Blur(id) => find_bounds(
            project.blurs.as_deref().unwrap_or_default(),
            |b| &b.id == id,
            |b| (b.start, b.start + b.duration),
        ),
        SegmentRef::CameraFocus(id) => {
            find_bounds(&project.camera_focus, |s| &s.id == id, |s| (s.start, s.end))
        }
    }
}
pub(crate) fn delete_selection(project: &Project, selection: &TimelineSelection) -> Project {
    match selection {
        TimelineSelection::Clip(id) => remove_clips(project, &[ClipId::from(id.clone())]),
        TimelineSelection::Zoom(id) => remove_zoom(project, &ZoomId::from(id.clone())),
        TimelineSelection::Caption(id) => remove_caption(project, &CaptionId::from(id.clone())),
        TimelineSelection::Keystroke(id) => {
            remove_keystroke_block(project, &KeystrokeId::from(id.clone()))
        }
        TimelineSelection::CameraFocus(id) => {
            remove_camera_focus(project, &CameraFocusId::from(id.clone()))
        }
        TimelineSelection::Blur(id) => delete_blur(project, &BlurBlockId::from(id.clone())),
    }
}
fn retain_ids<T, I: std::cmp::Eq + std::hash::Hash>(
    list: &mut Vec<T>,
    removed: &std::collections::HashSet<I>,
    id_of: impl Fn(&T) -> &I,
    changed: &mut bool,
) {
    let before = list.len();
    list.retain(|item| !removed.contains(id_of(item)));
    *changed |= list.len() != before;
}
pub(crate) fn delete_segments(project: &Project, segments: &[SegmentRef]) -> Project {
    use std::collections::HashSet;
    fn ids<I: Eq + std::hash::Hash + Clone>(
        segments: &[SegmentRef],
        pick: fn(&SegmentRef) -> Option<&I>,
    ) -> HashSet<I> {
        segments.iter().filter_map(|s| pick(s).cloned()).collect()
    }
    let zooms = ids(segments, |s| match s {
        SegmentRef::Zoom(id) => Some(id),
        _ => None,
    });
    let captions = ids(segments, |s| match s {
        SegmentRef::Caption(id) => Some(id),
        _ => None,
    });
    let keys = ids(segments, |s| match s {
        SegmentRef::Keystroke(id) => Some(id),
        _ => None,
    });
    let blurs = ids(segments, |s| match s {
        SegmentRef::Blur(id) => Some(id),
        _ => None,
    });
    let foci = ids(segments, |s| match s {
        SegmentRef::CameraFocus(id) => Some(id),
        _ => None,
    });
    let mut next = project.clone();
    let mut changed = false;
    if let Some(list) = next.zooms.as_mut() {
        retain_ids(list, &zooms, |zoom| &zoom.id, &mut changed);
    }
    retain_ids(&mut next.captions, &captions, |c| &c.id, &mut changed);
    if let Some(list) = next.keystrokes.as_mut() {
        retain_ids(list, &keys, |chip| &chip.id, &mut changed);
    }
    if let Some(list) = next.blurs.as_mut() {
        retain_ids(list, &blurs, |blur| &blur.id, &mut changed);
    }
    retain_ids(&mut next.camera_focus, &foci, |s| &s.id, &mut changed);
    if changed {
        next.updated_at = now_iso8601();
    }
    next
}
pub(crate) fn delete_items(
    project: &Project,
    clips: &[ClipId],
    segments: &[SegmentRef],
) -> Project {
    let next = if clips.is_empty() {
        project.clone()
    } else {
        remove_clips(project, clips)
    };
    delete_segments(&next, segments)
}
pub(crate) fn delete_blur(project: &Project, id: &BlurBlockId) -> Project {
    let mut next = project.clone();
    let Some(blocks) = next.blurs.as_mut() else {
        return project.clone();
    };
    let before = blocks.len();
    blocks.retain(|block| &block.id != id);
    if blocks.len() == before {
        return project.clone();
    }
    next.updated_at = now_iso8601();
    next
}
pub(crate) fn insert_zoom_at(project: &Project, time: f64) -> (Project, ZoomId) {
    let zoom = crate::inspector::pure::create_zoom_segment(
        time.max(0.0),
        crate::inspector::pure::ZOOM_DEFAULT_DURATION,
        crate::inspector::pure::ZOOM_DEFAULT_SCALE,
    );
    let id = zoom.id.clone();
    (add_zoom(project, zoom), id)
}
pub(crate) fn insert_caption_at(project: &Project, time: f64) -> (Project, CaptionId) {
    let id = CaptionId::from(ezdit_model::fresh_id());
    let caption = create_caption(id.clone(), time.max(0.0), 2.0, "New caption");
    (add_caption(project, caption), id)
}
pub(crate) fn insert_keystroke_at(project: &Project, time: f64) -> (Project, KeystrokeId) {
    let id = KeystrokeId::from(ezdit_model::fresh_id());
    let chip = create_keystroke_block(id.clone(), time.max(0.0), "Enter", KeystrokeKind::Key);
    (add_keystroke_block(project, chip), id)
}
pub(crate) fn insert_blur_at(project: &Project, time: f64) -> (Project, BlurBlockId) {
    let block = crate::inspector::pure::create_blur_block(time.max(0.0));
    let id = block.id.clone();
    let mut blocks = project.blurs.clone().unwrap_or_default();
    blocks.push(block);
    blocks.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut next = project.clone();
    next.blurs = Some(blocks);
    next.updated_at = now_iso8601();
    (next, id)
}
pub(crate) fn insert_camera_focus_at(project: &Project, time: f64) -> (Project, CameraFocusId) {
    let segment = crate::inspector::pure::create_camera_focus_segment(time.max(0.0));
    let id = segment.id.clone();
    (add_camera_focus(project, segment), id)
}
pub(crate) fn set_track_muted(project: &Project, track_id: &TrackId, muted: bool) -> Project {
    set_track(project, track_id, |track| track.muted = muted)
}
pub(crate) fn set_track_locked(project: &Project, track_id: &TrackId, locked: bool) -> Project {
    set_track(project, track_id, |track| track.locked = locked)
}
pub(crate) fn set_sfx_muted(project: &Project, muted: bool) -> Project {
    set_sfx(project, |track| track.muted = muted)
}
pub(crate) fn set_sfx_locked(project: &Project, locked: bool) -> Project {
    set_sfx(project, |track| track.locked = locked)
}
fn edit_tracks(
    project: &Project,
    mut edit: impl FnMut(&mut ezdit_model::Track) -> bool,
) -> Project {
    let mut changed = false;
    let tracks: Vec<ezdit_model::Track> = project
        .tracks
        .iter()
        .map(|track| {
            let mut next = track.clone();
            if edit(&mut next) && next != *track {
                changed = true;
            }
            next
        })
        .collect();
    if changed {
        touch(project, tracks)
    } else {
        project.clone()
    }
}
fn set_sfx(project: &Project, mut edit: impl FnMut(&mut ezdit_model::Track)) -> Project {
    edit_tracks(project, |track| {
        if super::geometry::is_sfx_track(track) {
            edit(track);
            true
        } else {
            false
        }
    })
}
fn set_track(
    project: &Project,
    track_id: &TrackId,
    mut edit: impl FnMut(&mut ezdit_model::Track),
) -> Project {
    edit_tracks(project, |track| {
        if &track.id == track_id {
            edit(track);
            true
        } else {
            false
        }
    })
}
