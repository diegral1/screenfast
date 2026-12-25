//! Layout math: cover mapping, padding, masks, device frames, crossfades and placement.
use crate::math::{
    EPSILON, Interpolation, clamp, evaluate_keyframes, lerp, smoothstep, write_camera,
};
use crate::{Camera, ClipPlacement, Scene, SceneLayer, SceneLens, SceneSpotlight};
use ezdit_core::ClipId;
use ezdit_model::{
    CameraFocusSegment, Clip, ClipKind, CropRect, DeviceFrameKind, MaskShape, MaskStyle, Project,
    Track, TrackKind,
};
use serde::Serialize;
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// A normalized texture rectangle.
pub struct UvRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
pub(crate) fn write_cover_uv(
    out: &mut UvRect,
    texture_width: f64,
    texture_height: f64,
    box_width: f64,
    box_height: f64,
    crop: Option<&CropRect>,
) -> UvRect {
    if !texture_width.is_finite()
        || !texture_height.is_finite()
        || texture_width <= 0.0
        || texture_height <= 0.0
        || box_width <= 0.0
        || box_height <= 0.0
    {
        *out = UvRect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        return *out;
    }
    let (box_aspect, texture_aspect) = (box_width / box_height, texture_width / texture_height);
    let (mut visible_width, mut visible_height) = (1.0, 1.0);
    if box_aspect > texture_aspect {
        visible_height = texture_aspect / box_aspect;
    } else if box_aspect < texture_aspect {
        visible_width = box_aspect / texture_aspect;
    }
    let (mut x, mut y, mut width, mut height) = (
        (1.0 - visible_width) / 2.0,
        (1.0 - visible_height) / 2.0,
        visible_width,
        visible_height,
    );
    if let Some(crop) = crop {
        let (cx, cy) = (clamp(crop.x, 0.0, 1.0), clamp(crop.y, 0.0, 1.0));
        let (cw, ch) = (
            clamp(crop.width, 0.0, 1.0 - cx),
            clamp(crop.height, 0.0, 1.0 - cy),
        );
        if cw > EPSILON && ch > EPSILON {
            x = cx + x * cw;
            y = cy + y * ch;
            width *= cw;
            height *= ch;
        }
    }
    *out = UvRect {
        x,
        y,
        width,
        height,
    };
    *out
}
/// Allocating convenience wrapper around [`write_cover_uv`].
pub fn fit_cover_uv(
    texture_width: f64,
    texture_height: f64,
    box_width: f64,
    box_height: f64,
    crop: Option<&CropRect>,
) -> UvRect {
    let mut out = UvRect::default();
    write_cover_uv(
        &mut out,
        texture_width,
        texture_height,
        box_width,
        box_height,
        crop,
    )
}
/// Composition padding: `50` leaves 80 % of each axis.
pub fn padding_scale(padding: Option<f64>) -> f64 {
    match padding {
        Some(p) if p.is_finite() => 1.0 - (clamp(p, 0.0, 100.0) / 100.0) * 0.4,
        _ => 1.0,
    }
}
pub(crate) fn background_preset_index(preset: Option<ezdit_model::GradientPreset>) -> i32 {
    preset.map_or(-1, |preset| preset as i32)
}
/// Numeric shader id for a mask shape.
pub fn mask_kind_index(shape: MaskShape) -> u8 {
    shape as u8
}
/// Numeric shader id for a device frame, `0` when the clip has none.
pub fn device_frame_index(kind: Option<DeviceFrameKind>) -> u8 {
    kind.map_or(0, |kind| kind as u8 + 1)
}
/// Dominant frame allocation in project pixels, proportional to the layer size.
pub fn frame_pad_for(kind: Option<DeviceFrameKind>, width: f64, height: f64) -> f64 {
    let Some(kind) = kind else {
        return 0.0;
    };
    let factor = [0.028, 0.034, 0.03, 0.032][kind as usize];
    (width.min(height) * factor).max(6.0)
}
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// A current/previous mask shape pair plus a morph blend in `0..=1`.
pub struct MaskResolution {
    pub shape: MaskShape,
    pub previous: MaskShape,
    pub morph: f64,
}
impl Default for MaskResolution {
    fn default() -> Self {
        Self {
            shape: MaskShape::Rounded,
            previous: MaskShape::Rounded,
            morph: 0.0,
        }
    }
}
/// Resolves the static mask shape into a current/previous pair (authored shape always wins; morph stays `0`).
pub fn write_mask_resolution(
    out: &mut MaskResolution,
    style: Option<&MaskStyle>,
    _time: f64,
) -> MaskResolution {
    let shape = style.map_or(MaskShape::Rounded, |style| style.shape);
    *out = MaskResolution {
        shape,
        previous: shape,
        morph: 0.0,
    };
    *out
}
pub(crate) const CAMERA_FOCUS_SCREEN_SCALE: f64 = 0.96;
pub(crate) const CAMERA_FOCUS_FALLBACK_RADIUS: f64 = 18.0;
pub(crate) fn camera_focus_weight(segment: &CameraFocusSegment, time: f64) -> f64 {
    let (start, end) = (segment.start, segment.end);
    if !start.is_finite()
        || !end.is_finite()
        || !time.is_finite()
        || end <= start
        || time < start
        || time >= end
    {
        return 0.0;
    }
    let duration = end - start;
    let ramp = |value: f64| {
        if value.is_finite() {
            value.max(0.0)
        } else {
            0.0
        }
    };
    let (mut transition_in, mut transition_out) =
        (ramp(segment.transition_in), ramp(segment.transition_out));
    let total = transition_in + transition_out;
    if total > duration && total > EPSILON {
        let scale = duration / total;
        transition_in *= scale;
        transition_out *= scale;
    }
    if transition_in > EPSILON && time < start + transition_in {
        return smoothstep(start, start + transition_in, time);
    }
    if transition_out > EPSILON && time >= end - transition_out {
        return 1.0 - smoothstep(end - transition_out, end, time);
    }
    1.0
}
/// The strongest camera fullscreen envelope across `segments` at `time`
pub fn camera_focus_weight_at(segments: &[CameraFocusSegment], time: f64) -> f64 {
    segments
        .iter()
        .map(|segment| camera_focus_weight(segment, time))
        .fold(0.0_f64, f64::max)
}
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
/// The exact rect, corner radius and mask a webcam layer morphs into while
pub struct CameraFocusTarget {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub radius: f64,
    pub mask_kind: u8,
    pub mask_radius: f64,
    pub shadow_opacity: f64,
    pub shadow_blur: f64,
    pub shadow_offset_x: f64,
    pub shadow_offset_y: f64,
    pub shadow_lift: f64,
}
pub(crate) fn resolve_camera_focus_target(
    project: &Project,
    time: f64,
    source_clip_id: Option<&ClipId>,
    camera: &Camera,
    scratch: &mut SceneLayer,
    mask_scratch: &mut MaskResolution,
) -> CameraFocusTarget {
    let canvas_width = f64::from(project.canvas.width.max(1));
    let canvas_height = f64::from(project.canvas.height.max(1));
    for track in &project.tracks {
        if track.kind != TrackKind::Video || track.muted {
            continue;
        }
        for (index, clip) in track.clips.iter().enumerate() {
            if !matches!(clip.kind, ClipKind::Screen | ClipKind::Video)
                || clip.transform.opacity <= 0.0
            {
                continue;
            }
            let (previous, next) = prev_next(&track.clips, index);
            if clip_alpha_at_idx(clip, previous, next, time) <= 0.0 {
                continue;
            }
            let layer_time = held_end_sample_time(clip, next, time).unwrap_or(time);
            let use_keyframes = source_clip_id.is_none_or(|id| id != &clip.id);
            write_layer(
                scratch,
                clip,
                layer_time,
                use_keyframes,
                project.background.padding,
                camera,
                canvas_width,
                canvas_height,
                mask_scratch,
                true,
            );
            return CameraFocusTarget {
                x: scratch.x,
                y: scratch.y,
                width: scratch.width,
                height: scratch.height,
                radius: scratch.radius,
                mask_kind: scratch.mask_kind,
                mask_radius: scratch.mask_radius,
                shadow_opacity: scratch.shadow_opacity,
                shadow_blur: scratch.shadow_blur,
                shadow_offset_x: scratch.shadow_offset_x,
                shadow_offset_y: scratch.shadow_offset_y,
                shadow_lift: scratch.shadow_lift,
            };
        }
    }
    let scale = padding_scale(project.background.padding);
    let (width, height) = (canvas_width * scale, canvas_height * scale);
    let short_side = width.min(height);
    CameraFocusTarget {
        x: (canvas_width - width) / 2.0,
        y: (canvas_height - height) / 2.0,
        width,
        height,
        radius: CAMERA_FOCUS_FALLBACK_RADIUS,
        mask_radius: CAMERA_FOCUS_FALLBACK_RADIUS,
        mask_kind: mask_kind_index(MaskShape::Rounded),
        shadow_opacity: 0.35,
        shadow_blur: (short_side * 0.06).min(80.0),
        shadow_offset_x: 0.0,
        shadow_offset_y: short_side * 0.02,
        shadow_lift: 0.0,
    }
}
/// Applies the camera fullscreen envelope `p` to one placed layer.
pub fn apply_camera_focus(
    layer: &mut SceneLayer,
    is_webcam: bool,
    weight: f64,
    canvas_width: f64,
    canvas_height: f64,
    target: &CameraFocusTarget,
) {
    if !weight.is_finite() || weight <= 0.0 {
        return;
    }
    let p = clamp(weight, 0.0, 1.0);
    if is_webcam {
        layer.x = lerp(layer.x, target.x, p);
        layer.y = lerp(layer.y, target.y, p);
        layer.width = lerp(layer.width, target.width, p);
        layer.height = lerp(layer.height, target.height, p);
        layer.radius = lerp(layer.radius, target.radius, p);
        layer.mask_radius = lerp(layer.mask_radius, target.mask_radius, p);
        layer.mask_next_kind = target.mask_kind;
        layer.mask_morph = p;
        layer.shadow_opacity = clamp(layer.shadow_opacity * (1.0 - p), 0.0, 1.0);
        layer.shadow_lift = clamp(layer.shadow_lift * (1.0 - p), 0.0, 1.0);
        layer.border_width = 0.0;
    } else {
        let scale = lerp(1.0, CAMERA_FOCUS_SCREEN_SCALE, p);
        let (center_x, center_y) = (canvas_width / 2.0, canvas_height / 2.0);
        layer.x = center_x + (layer.x - center_x) * scale;
        layer.y = center_y + (layer.y - center_y) * scale;
        layer.width *= scale;
        layer.height *= scale;
        layer.radius *= scale;
        layer.mask_radius *= scale;
        layer.opacity = clamp(layer.opacity * (1.0 - p), 0.0, 1.0);
    }
}
#[allow(clippy::too_many_arguments)]
/// Screen-space spotlight derived from the active zoom segment.
pub fn write_spotlight(
    target: &mut SceneSpotlight,
    spotlight: Option<&ZoomSpotlightSample>,
    camera: &Camera,
    canvas_width: f64,
    canvas_height: f64,
    focus_x: f64,
    focus_y: f64,
) {
    *target = SceneSpotlight {
        center_x: canvas_width / 2.0,
        center_y: canvas_height / 2.0,
        ..SceneSpotlight::default()
    };
    let Some(spotlight) = spotlight else {
        return;
    };
    let dim = clamp(spotlight.intensity, 0.0, 1.0);
    if dim <= 0.001 {
        return;
    }
    let radius = clamp(spotlight.radius, 0.0, 1.0) * canvas_width.min(canvas_height);
    if radius <= 0.5 {
        return;
    }
    target.enabled = true;
    target.center_x = canvas_width / 2.0 + (focus_x - camera.center_x) * camera.scale;
    target.center_y = canvas_height / 2.0 + (focus_y - camera.center_y) * camera.scale;
    target.radius = radius;
    target.feather = (clamp(spotlight.feather, 0.0, 1.0) * radius).max(0.5);
    target.dim = dim;
}
/// Projects a layer-plane offset through the 3D perspective tilt about the layer centre.
pub fn project_tilt_point(
    center_x: f64,
    center_y: f64,
    dx: f64,
    dy: f64,
    pitch: f64,
    yaw: f64,
    perspective: f64,
) -> (f64, f64) {
    project_tilt_point_with_roll(center_x, center_y, dx, dy, pitch, yaw, 0.0, perspective)
}
#[allow(clippy::too_many_arguments)]
/// [`project_tilt_point`] plus an in-plane Z-roll applied before yaw/pitch.
pub fn project_tilt_point_with_roll(
    center_x: f64,
    center_y: f64,
    dx: f64,
    dy: f64,
    pitch: f64,
    yaw: f64,
    roll: f64,
    perspective: f64,
) -> (f64, f64) {
    let (dx, dy) = if roll != 0.0 {
        let (sin_roll, cos_roll) = roll.sin_cos();
        (dx * cos_roll - dy * sin_roll, dx * sin_roll + dy * cos_roll)
    } else {
        (dx, dy)
    };
    if pitch == 0.0 && yaw == 0.0 {
        return (center_x + dx, center_y + dy);
    }
    let (sin_yaw, cos_yaw) = yaw.sin_cos();
    let (sin_pitch, cos_pitch) = pitch.sin_cos();
    let x1 = dx * cos_yaw;
    let z1 = -dx * sin_yaw;
    let y2 = dy * cos_pitch - z1 * sin_pitch;
    let z2 = dy * sin_pitch + z1 * cos_pitch;
    let w = if perspective > EPSILON {
        (1.0 - z2 / perspective).max(0.2)
    } else {
        1.0
    };
    (center_x + x1 / w, center_y + y2 / w)
}
/// Resolves the optical lens warp for one frame into `target`, centred on the zoom focus mapped through the camera.
pub fn write_lens(
    target: &mut SceneLens,
    camera: &Camera,
    canvas_width: f64,
    canvas_height: f64,
    focus_x: f64,
    focus_y: f64,
) {
    let finite_clamp = |value: f64, max: f64| {
        if value.is_finite() {
            clamp(value, 0.0, max)
        } else {
            0.0
        }
    };
    target.distortion = finite_clamp(camera.lens_distortion, 0.5);
    target.vignette = finite_clamp(camera.lens_vignette, 1.0);
    target.center_x = canvas_width / 2.0 + (focus_x - camera.center_x) * camera.scale;
    target.center_y = canvas_height / 2.0 + (focus_y - camera.center_y) * camera.scale;
}
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
/// Minimal spotlight input resolved from a zoom segment.
pub struct ZoomSpotlightSample {
    pub intensity: f64,
    pub radius: f64,
    pub feather: f64,
}
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// A crossfade window between two neighbouring clips.
pub struct CrossfadeWindow {
    pub start: f64,
    pub end: f64,
    pub duration: f64,
}
/// Resolves the crossfade between two neighbours (explicit overlap, or legacy centred window from matching video fades when clips touch).
pub fn crossfade_window(previous: &Clip, next: &Clip) -> Option<CrossfadeWindow> {
    let overlap = previous.start + previous.duration - next.start;
    let declared = next.crossfade.unwrap_or(0.0);
    if declared > EPSILON && overlap > EPSILON {
        let duration = declared
            .min(overlap)
            .min(previous.duration)
            .min(next.duration);
        if duration > EPSILON {
            let end = previous.start + previous.duration;
            return Some(CrossfadeWindow {
                start: end - duration,
                end,
                duration,
            });
        }
    }
    if overlap.abs() <= 1e-4 {
        let duration = previous
            .video_fade_out
            .min(next.video_fade_in)
            .min(previous.duration * 0.5)
            .min(next.duration * 0.5);
        if duration > EPSILON {
            let cut = next.start;
            return Some(CrossfadeWindow {
                start: cut - duration / 2.0,
                end: cut + duration / 2.0,
                duration,
            });
        }
    }
    None
}
/// Length of the crossfade between two neighbours, `0` when they hard-cut.
pub fn crossfade_duration(previous: &Clip, next: &Clip) -> f64 {
    crossfade_window(previous, next).map_or(0.0, |window| window.duration)
}
#[inline]
pub(crate) fn prev_next(clips: &[Clip], index: usize) -> (Option<&Clip>, Option<&Clip>) {
    (
        index.checked_sub(1).and_then(|i| clips.get(i)),
        clips.get(index + 1),
    )
}
fn neighbours_of<'a>(track: &'a Track, clip: &Clip) -> (Option<&'a Clip>, Option<&'a Clip>) {
    track
        .clips
        .iter()
        .position(|candidate| candidate.id == clip.id)
        .map_or((None, None), |index| prev_next(&track.clips, index))
}
pub(crate) const END_HOLD_TOLERANCE: f64 = 1e-4;
#[inline]
pub(crate) fn is_held_at_end(clip: &Clip, next: Option<&Clip>, time: f64) -> bool {
    clip.duration > 0.0
        && next.is_none()
        && (time - (clip.start + clip.duration)).abs() <= END_HOLD_TOLERANCE
}
#[inline]
pub(crate) fn held_end_sample_time(clip: &Clip, next: Option<&Clip>, time: f64) -> Option<f64> {
    if !is_held_at_end(clip, next, time) {
        return None;
    }
    let end = clip.start + clip.duration;
    Some(if time >= end {
        (end - END_HOLD_TOLERANCE).max(clip.start)
    } else {
        time
    })
}
pub(crate) fn clip_fades_at_idx(
    clip: &Clip,
    previous: Option<&Clip>,
    next: Option<&Clip>,
    time: f64,
) -> (f64, f64) {
    let (start, end) = (clip.start, clip.start + clip.duration);
    let held = is_held_at_end(clip, next, time);
    let mut alpha = 1.0;
    let mut visible = (time >= start - EPSILON && time < end) || held;
    let previous_window = previous.and_then(|previous| crossfade_window(previous, clip));
    if let Some(window) = previous_window {
        if time >= window.start && time < window.end {
            alpha *= smoothstep(window.start, window.end, time);
            visible = true;
        } else if time < start {
            visible = false;
        }
    }
    let next_window = next.and_then(|next| crossfade_window(clip, next));
    match next_window {
        Some(window) => {
            if time >= window.start && time < window.end {
                alpha *= 1.0 - smoothstep(window.start, window.end, time);
                visible = true;
            } else if time >= end {
                visible = false;
            }
        }
        None => {
            if next.is_some() && time >= end {
                visible = false;
            }
        }
    }
    let alpha = if visible { clamp(alpha, 0.0, 1.0) } else { 0.0 };
    let blackout = if time < start || (time >= end && !held) {
        0.0
    } else {
        let time = time.clamp(start, end);
        let mut blackout: f64 = 0.0;
        if previous_window.is_none() && clip.video_fade_in > EPSILON {
            blackout = blackout.max(1.0 - smoothstep(start, start + clip.video_fade_in, time));
        }
        if next_window.is_none() && clip.video_fade_out > EPSILON {
            blackout = blackout.max(smoothstep(end - clip.video_fade_out, end, time));
        }
        blackout
    };
    (alpha, blackout)
}
#[inline]
pub(crate) fn clip_alpha_at_idx(
    clip: &Clip,
    previous: Option<&Clip>,
    next: Option<&Clip>,
    time: f64,
) -> f64 {
    clip_fades_at_idx(clip, previous, next, time).0
}
#[inline]
pub(crate) fn clip_blackout_at_idx(
    clip: &Clip,
    previous: Option<&Clip>,
    next: Option<&Clip>,
    time: f64,
) -> f64 {
    clip_fades_at_idx(clip, previous, next, time).1
}
/// Opacity of a clip at `time`, including shared crossfade windows and the held final frame at the track end.
pub fn clip_alpha_at(track: &Track, clip: &Clip, time: f64) -> f64 {
    let (previous, next) = neighbours_of(track, clip);
    clip_alpha_at_idx(clip, previous, next, time)
}
/// Full-frame fade from/to black contributed by a clip (crossfades excluded).
pub fn clip_blackout_at(track: &Track, clip: &Clip, time: f64) -> f64 {
    let (previous, next) = neighbours_of(track, clip);
    clip_blackout_at_idx(clip, previous, next, time)
}
/// Top-most active clip whose keyframes drive the screen camera.
pub fn select_camera_clip(project: &Project, time: f64) -> Option<&Clip> {
    for track in &project.tracks {
        if track.kind != TrackKind::Video || track.muted {
            continue;
        }
        for (index, clip) in track.clips.iter().enumerate() {
            if clip.kind == ClipKind::Webcam {
                continue;
            }
            let keys = &clip.keyframes;
            if keys.scale.is_none() && keys.x.is_none() && keys.y.is_none() {
                continue;
            }
            let (previous, next) = prev_next(&track.clips, index);
            if clip_alpha_at_idx(clip, previous, next, time) > 0.0 {
                return Some(clip);
            }
        }
    }
    None
}
pub(crate) fn write_background(scene: &mut Scene, project: &Project, time: f64) {
    let (background, target) = (&project.background, &mut scene.background);
    target.kind = background.kind;
    crate::assign_string(&mut target.from, &background.from);
    crate::assign_string(&mut target.to, &background.to);
    target.angle = background.angle * std::f64::consts::PI / 180.0;
    target.preset = background_preset_index(background.preset);
    target.radial = background.gradient == Some(ezdit_model::GradientMode::Radial);
    let is_media = matches!(
        background.kind,
        ezdit_model::BackgroundType::Image | ezdit_model::BackgroundType::Video
    );
    if is_media {
        let asset = background
            .asset_id
            .as_ref()
            .map(|id| id.as_str())
            .or(background.url.as_deref());
        assign_option_asset(&mut target.asset_id, asset);
    } else if target.asset_id.is_some() {
        target.asset_id = None;
    }
    target.source_time = match (background.kind, background.duration) {
        (ezdit_model::BackgroundType::Video, Some(duration)) if duration > 0.0 => time % duration,
        _ => 0.0,
    };
    let camera = &scene.camera;
    let finite = |value: f64| if value.is_finite() { value } else { 0.0 };
    target.parallax_x = clamp(finite(camera.bg_offset_x), -0.25, 0.25);
    target.parallax_y = clamp(finite(camera.bg_offset_y), -0.25, 0.25);
    target.parallax_scale = if camera.bg_scale.is_finite() && camera.bg_scale > EPSILON {
        clamp(camera.bg_scale, 0.5, 1.5)
    } else {
        1.0
    };
    target.blur_boost = clamp(finite(camera.bg_blur_boost), 0.0, 1.0);
    target.blur = clamp(
        clamp(background.blur, 0.0, 100.0) + target.blur_boost * 20.0,
        0.0,
        100.0,
    );
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_placement(
    out: &mut ClipPlacement,
    clip: &Clip,
    time: f64,
    use_keyframes: bool,
    padding: Option<f64>,
    camera: &Camera,
    canvas_width: f64,
    canvas_height: f64,
    apply_camera: bool,
) -> f64 {
    let transform = &clip.transform;
    let evaluate =
        |keys: &Option<Vec<ezdit_model::Keyframe>>, fallback: f64, interpolation: Interpolation| {
            if use_keyframes && keys.is_some() {
                evaluate_keyframes(keys.as_deref(), time, fallback, interpolation)
            } else {
                fallback
            }
        };
    let base_scale = evaluate(&clip.keyframes.scale, transform.scale, Interpolation::Log);
    let base_scale = if use_keyframes && clip.keyframes.scale.is_some() {
        base_scale.max(EPSILON)
    } else {
        base_scale
    };
    let top_left_x = evaluate(&clip.keyframes.x, transform.x, Interpolation::Linear);
    let top_left_y = evaluate(&clip.keyframes.y, transform.y, Interpolation::Linear);
    let width = (transform.width * base_scale).max(1.0);
    let height = (transform.height * base_scale).max(1.0);
    out.x = top_left_x + transform.width / 2.0 - width / 2.0;
    out.y = top_left_y + transform.height / 2.0 - height / 2.0;
    out.width = width;
    out.height = height;
    out.rotation = transform.rotation * std::f64::consts::PI / 180.0;
    out.opacity = clamp(transform.opacity, 0.0, 1.0);
    out.radius = (transform.radius * base_scale).max(0.0);
    let pad = padding_scale(padding);
    if pad != 1.0 {
        let (pivot_x, pivot_y) = (canvas_width / 2.0, canvas_height / 2.0);
        out.x = pivot_x + (out.x - pivot_x) * pad;
        out.y = pivot_y + (out.y - pivot_y) * pad;
        out.width *= pad;
        out.height *= pad;
        out.radius *= pad;
    }
    if !apply_camera {
        return base_scale * pad;
    }
    let camera_scale = camera.scale;
    let mapped_x = canvas_width / 2.0 + (out.x + out.width / 2.0 - camera.center_x) * camera_scale;
    let mapped_y =
        canvas_height / 2.0 + (out.y + out.height / 2.0 - camera.center_y) * camera_scale;
    out.x = mapped_x - out.width * camera_scale / 2.0;
    out.y = mapped_y - out.height * camera_scale / 2.0;
    out.width *= camera_scale;
    out.height *= camera_scale;
    out.radius *= camera_scale;
    if camera.window_offset_x.is_finite() {
        out.x += camera.window_offset_x * canvas_width;
    }
    if camera.window_offset_y.is_finite() {
        out.y += camera.window_offset_y * canvas_height;
    }
    base_scale * pad * camera_scale
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_layer(
    layer: &mut SceneLayer,
    clip: &Clip,
    time: f64,
    use_keyframes: bool,
    padding: Option<f64>,
    camera: &Camera,
    canvas_width: f64,
    canvas_height: f64,
    mask_scratch: &mut MaskResolution,
    apply_camera: bool,
) {
    let mut placement = ClipPlacement::default();
    let (cw, ch) = (canvas_width, canvas_height);
    let transform_scale = write_placement(
        &mut placement,
        clip,
        time,
        use_keyframes,
        padding,
        camera,
        cw,
        ch,
        apply_camera,
    );
    layer.x = placement.x;
    layer.y = placement.y;
    layer.width = placement.width;
    layer.height = placement.height;
    layer.rotation = placement.rotation;
    layer.radius = placement.radius;
    layer.opacity = placement.opacity;
    assign_clip_id(&mut layer.id, &clip.id);
    assign_asset_id(
        &mut layer.asset_id,
        clip.media_id
            .as_ref()
            .map_or(clip.id.as_str(), |id| id.as_str()),
    );
    layer.source_time = if clip.kind == ClipKind::Image {
        0.0
    } else {
        ezdit_model::Project::timeline_to_source(clip, time).max(0.0)
    };
    let (crop_x, crop_y, crop_width, crop_height) =
        clip.crop.as_ref().map_or((0.0, 0.0, 1.0, 1.0), |crop| {
            (
                clamp(crop.x, 0.0, 1.0),
                clamp(crop.y, 0.0, 1.0),
                clamp(crop.width, 0.0, 1.0),
                clamp(crop.height, 0.0, 1.0),
            )
        });
    layer.crop_x = crop_x;
    layer.crop_y = crop_y;
    layer.crop_width = crop_width;
    layer.crop_height = crop_height;
    let short_side = layer.width.min(layer.height);
    layer.shadow_opacity = clamp(
        clip.shadow.and_then(|s| s.opacity).unwrap_or(0.35),
        0.0,
        1.0,
    );
    layer.shadow_blur = clip
        .shadow
        .and_then(|s| s.blur)
        .unwrap_or_else(|| (short_side * 0.06).min(80.0))
        .max(0.0);
    layer.shadow_offset_y = clip
        .shadow
        .and_then(|s| s.offset_y)
        .unwrap_or(short_side * 0.02);
    if apply_camera {
        let finite = |value: f64| if value.is_finite() { value } else { 0.0 };
        layer.shadow_offset_x = finite(camera.shadow_offset_x) * short_side;
        layer.shadow_offset_y += finite(camera.shadow_offset_y) * short_side;
        layer.shadow_lift = clamp(
            finite(camera.shadow_lift).max(finite(camera.window_lift) * 0.5),
            0.0,
            1.0,
        );
    } else {
        layer.shadow_offset_x = 0.0;
        layer.shadow_lift = 0.0;
    }
    let mask = clip.mask.as_ref();
    let resolution = write_mask_resolution(mask_scratch, mask, time);
    layer.mask_kind = mask_kind_index(resolution.shape);
    layer.mask_next_kind = mask_kind_index(resolution.previous);
    layer.mask_morph = resolution.morph;
    layer.mask_radius = match mask.and_then(|mask| mask.radius) {
        Some(radius) => radius * transform_scale,
        None if resolution.shape == MaskShape::Square => short_side * 0.18,
        None => layer.radius,
    };
    layer.mask_feather =
        (mask.and_then(|mask| mask.feather).unwrap_or(1.5) * transform_scale).max(0.75);
    layer.border_width = if clip.kind == ClipKind::Webcam {
        0.0
    } else {
        (mask.and_then(|mask| mask.border_width).unwrap_or(0.0) * transform_scale).max(0.0)
    };
    crate::assign_string(
        &mut layer.border_color,
        mask.and_then(|mask| mask.border_color.as_deref())
            .unwrap_or("#ffffff"),
    );
    let frame_kind = clip.frame.as_ref().map(|frame| frame.kind);
    layer.frame = device_frame_index(frame_kind);
    layer.frame_pad = frame_pad_for(frame_kind, layer.width, layer.height);
    crate::assign_string(
        &mut layer.frame_color,
        clip.frame
            .as_ref()
            .and_then(|frame| frame.color.as_deref())
            .unwrap_or("#0b0f14"),
    );
    let blur = clip.kind == ClipKind::Webcam && clip.effects.background_blur_enabled();
    layer.matte = blur;
    layer.background_blur = blur;
    layer.is_webcam = clip.kind == ClipKind::Webcam;
    layer.background_blur_strength = clamp(clip.effects.background_blur_strength_value(), 0.0, 1.0);
    layer.matte_softness = clamp(clip.effects.matte_softness.unwrap_or(0.35), 0.0, 1.0);
    layer.cursor_style = clip.effects.cursor_style.unwrap_or_default();
    layer.cursor_size = clamp(clip.effects.cursor_size.unwrap_or(1.0), 0.2, 4.0);
    if apply_camera {
        layer.tilt_x = camera.tilt_x;
        layer.tilt_y = camera.tilt_y;
        layer.tilt_z = camera.tilt_z;
        let long_side = layer.width.max(layer.height);
        layer.perspective = if camera.perspective > EPSILON && long_side > EPSILON {
            camera.perspective * long_side
        } else {
            0.0
        };
    } else {
        layer.tilt_x = 0.0;
        layer.tilt_y = 0.0;
        layer.tilt_z = 0.0;
        layer.perspective = 0.0;
    }
}
fn assign_clip_id(target: &mut ClipId, source: &ClipId) {
    if target != source {
        *target = source.clone();
    }
}
fn assign_asset_id(target: &mut ezdit_core::AssetId, source: &str) {
    if target.as_str() != source {
        *target = ezdit_core::AssetId::from(source);
    }
}
fn assign_option_asset(target: &mut Option<ezdit_core::AssetId>, source: Option<&str>) {
    match (target.as_mut(), source) {
        (Some(slot), Some(source)) => assign_asset_id(slot, source),
        (Some(_), None) => *target = None,
        (None, Some(source)) => *target = Some(ezdit_core::AssetId::from(source)),
        (None, None) => {}
    }
}
/// Copies the placed rectangle out of a rendered layer, for selection handles and snapping.
pub fn write_scene_layer_placement(out: &mut ClipPlacement, layer: &SceneLayer) {
    out.x = layer.x;
    out.y = layer.y;
    out.width = layer.width;
    out.height = layer.height;
    out.rotation = layer.rotation;
    out.radius = layer.radius;
    out.opacity = layer.opacity;
}
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CameraResolution {
    pub(crate) focus_x: f64,
    pub(crate) focus_y: f64,
}
pub(crate) fn resolve_camera(
    camera: &mut Camera,
    project: &Project,
    time: f64,
    options: &crate::BuildSceneOptions,
    source: Option<&Clip>,
    canvas_width: f64,
    canvas_height: f64,
) -> CameraResolution {
    if let Some(explicit) = options.camera {
        *camera = explicit;
        camera.scale = explicit.scale.max(EPSILON);
        return CameraResolution {
            focus_x: explicit.center_x,
            focus_y: explicit.center_y,
        };
    }
    if !options.use_keyframe_camera {
        write_camera(camera, None, time, canvas_width, canvas_height, None);
    } else {
        let frame_seconds = 1.0 / project.canvas.fps.max(1.0);
        let previous_time = (time > 0.0).then_some((time - frame_seconds).max(0.0));
        write_camera(
            camera,
            source.map(|clip| &clip.keyframes),
            time,
            canvas_width,
            canvas_height,
            previous_time,
        );
    }
    CameraResolution {
        focus_x: camera.center_x,
        focus_y: camera.center_y,
    }
}
