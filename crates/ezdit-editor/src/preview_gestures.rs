//! Pure geometry for direct manipulation in the preview (project pixels).
use crate::util::{clamp, finite};
use ezdit_core::{Point, Rect, Size};
use ezdit_model::{
    Clip, Project, TrackKind, Transform, ZOOM_EDGE_OVERSCAN_DEFAULT, ZoomFocus, ZoomFocusMode,
    ZoomSegment,
};
use serde::{Deserialize, Serialize};
const DEG: f64 = std::f64::consts::PI / 180.0;
const EPSILON: f64 = 1e-4;
pub(crate) const MIN_SIZE: f64 = 32.0;
pub(crate) const MIN_ZOOM: f64 = 1.0;
pub(crate) const MAX_ZOOM: f64 = 4.0;
/// Default inset for webcam bubble presets.
pub const BUBBLE_MARGIN: f64 = 48.0;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// One of the eight resize handles.
pub enum ResizeHandle {
    /// North-west handle.
    Nw,
    /// North handle.
    N,
    /// North-east handle.
    Ne,
    /// East handle.
    E,
    /// South-east handle.
    Se,
    /// South handle.
    S,
    /// South-west handle.
    Sw,
    /// West handle.
    W,
}
/// Handles in clockwise order.
pub const RESIZE_HANDLES: [ResizeHandle; 8] = [
    ResizeHandle::Nw,
    ResizeHandle::N,
    ResizeHandle::Ne,
    ResizeHandle::E,
    ResizeHandle::Se,
    ResizeHandle::S,
    ResizeHandle::Sw,
    ResizeHandle::W,
];
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A clip the overlay can hit-test and draw.
pub struct SelectableClip {
    /// Clip identifier.
    pub id: String,
    /// Current transform in project pixels.
    pub transform: Transform,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
/// Options for [`resize_transform`].
pub struct ResizeOptions {
    /// Keep the aspect ratio while resizing.
    pub keep_aspect: bool,
    /// Resize symmetrically from the centre.
    pub from_center: bool,
    /// Minimum edge length override, when set.
    pub min_size: Option<f64>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
/// Options for [`rotate_transform`].
pub struct RotateOptions {
    /// Snap rotation to discrete steps.
    pub snap: bool,
    /// Snap step in degrees, when set.
    pub snap_step: Option<f64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A snap guide to draw.
pub struct SnapGuide {
    /// Axis the guide runs along.
    pub axis: SnapAxis,
    /// Guide position on that axis.
    pub position: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Guide axis.
pub enum SnapAxis {
    /// Guide along the X axis.
    X,
    /// Guide along the Y axis.
    Y,
}
#[derive(Clone, Debug, PartialEq)]
/// Snapping constraints.
pub struct SnapOptions {
    /// Canvas bounds to snap inside.
    pub canvas: Size,
    /// Rects whose edges attract the drag.
    pub targets: Vec<Rect>,
    /// Optional safe-area rect to snap to.
    pub safe_area: Option<Rect>,
    /// Snap distance threshold in pixels.
    pub threshold: f64,
}
/// Snap correction plus guides to draw.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapOutcome {
    /// The `dx`.
    pub dx: f64,
    /// The `dy`.
    pub dy: f64,
    /// The `guides`.
    pub guides: Vec<SnapGuide>,
}
#[derive(Clone, Debug, PartialEq)]
/// Resize plus the guides it produced.
pub struct SnappedResize {
    /// Resized transform after snapping.
    pub transform: Transform,
    /// Guides produced by the snap.
    pub guides: Vec<SnapGuide>,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// The preview camera, serialised with the same field names as the TS renderer.
pub struct Camera {
    /// Zoom scale (1.0 = fit).
    pub scale: f64,
    /// Centre x in project pixels.
    pub center_x: f64,
    /// Centre y in project pixels.
    pub center_y: f64,
    /// Inertia velocity on x.
    pub velocity_x: f64,
    /// Inertia velocity on y.
    pub velocity_y: f64,
    /// Inertia velocity on scale.
    pub velocity_scale: f64,
}
impl Camera {
    /// Neutral 1× camera centred on the canvas.
    pub fn centered(width: f64, height: f64) -> Self {
        Self {
            scale: 1.0,
            center_x: width / 2.0,
            center_y: height / 2.0,
            velocity_x: 0.0,
            velocity_y: 0.0,
            velocity_scale: 0.0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Corner used by webcam bubble presets.
pub enum BubbleCorner {
    /// North-west corner.
    Nw,
    /// North-east corner.
    Ne,
    /// South-west corner.
    Sw,
    /// South-east corner.
    Se,
}
pub(crate) const BUBBLE_CORNERS: [BubbleCorner; 4] = [
    BubbleCorner::Nw,
    BubbleCorner::Ne,
    BubbleCorner::Sw,
    BubbleCorner::Se,
];
fn safe_scale(t: &Transform) -> f64 {
    if t.scale.is_finite() && t.scale > 0.0 {
        t.scale
    } else {
        1.0
    }
}
fn is_finite_rect(r: Rect) -> bool {
    r.x.is_finite() && r.y.is_finite() && r.width.is_finite() && r.height.is_finite()
}
/// The transform's centre point.
pub fn clip_center(t: &Transform) -> Point {
    Point::new(t.x + t.width / 2.0, t.y + t.height / 2.0)
}
/// Rendered rectangle before rotation.
pub fn effective_rect(t: &Transform) -> Rect {
    let c = clip_center(t);
    let (w, h) = (t.width * safe_scale(t), t.height * safe_scale(t));
    Rect::new(c.x - w / 2.0, c.y - h / 2.0, w, h)
}
/// Corners in world space: top-left, top-right, bottom-right, bottom-left.
pub fn clip_corners(t: &Transform) -> [Point; 4] {
    let c = clip_center(t);
    let r = effective_rect(t);
    let (hw, hh, rad) = (r.width / 2.0, r.height / 2.0, t.rotation * DEG);
    let (cos, sin) = (rad.cos(), rad.sin());
    let corner = |x: f64, y: f64| Point::new(c.x + x * cos - y * sin, c.y + x * sin + y * cos);
    [
        corner(-hw, -hh),
        corner(hw, -hh),
        corner(hw, hh),
        corner(-hw, hh),
    ]
}
/// Axis-aligned bounding box of a rotated, scaled clip.
pub fn bounds_of(t: &Transform) -> Rect {
    if t.rotation == 0.0 {
        return effective_rect(t);
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for c in clip_corners(t) {
        min_x = min_x.min(c.x);
        min_y = min_y.min(c.y);
        max_x = max_x.max(c.x);
        max_y = max_y.max(c.y);
    }
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}
/// Union of every transform's bounds, or `None` for an empty slice.
pub fn union_bounds(transforms: &[Transform]) -> Option<Rect> {
    transforms.iter().map(bounds_of).reduce(|a, b| {
        let (min_x, min_y) = (a.x.min(b.x), a.y.min(b.y));
        Rect::new(
            min_x,
            min_y,
            (a.x + a.width).max(b.x + b.width) - min_x,
            (a.y + a.height).max(b.y + b.height) - min_y,
        )
    })
}
/// Hit test against a rotated clip.
pub fn point_in_clip(t: &Transform, point: Point) -> bool {
    let c = clip_center(t);
    let rad = -t.rotation * DEG;
    let dx = point.x - c.x;
    let dy = point.y - c.y;
    let (lx, ly) = (
        dx * rad.cos() - dy * rad.sin(),
        dx * rad.sin() + dy * rad.cos(),
    );
    let r = effective_rect(t);
    lx.abs() <= r.width / 2.0 && ly.abs() <= r.height / 2.0
}
/// First clip under the point. Callers pass clips in top-most-first order.
pub fn hit_test_clips(clips: &[SelectableClip], point: Point) -> Option<&SelectableClip> {
    clips.iter().find(|c| point_in_clip(&c.transform, point))
}
fn normalize_rotation(rotation: f64) -> f64 {
    ((rotation + 180.0) % 360.0 + 360.0) % 360.0 - 180.0
}
/// Drops NaN/Infinity and clamps a transform into renderable values.
pub fn sanitize_transform(t: &Transform) -> Transform {
    let mut t = *t;
    t.x = finite(t.x, 0.0);
    t.y = finite(t.y, 0.0);
    t.width = finite(t.width, 1.0).max(1.0);
    t.height = finite(t.height, 1.0).max(1.0);
    t.scale = finite(t.scale, 1.0).max(0.01);
    t.rotation = normalize_rotation(finite(t.rotation, 0.0));
    t.opacity = clamp(finite(t.opacity, 1.0), 0.0, 1.0);
    t.radius = finite(t.radius, 0.0).max(0.0);
    t
}
/// Translates while ignoring non-finite deltas.
pub fn translate_transform(t: &Transform, dx: f64, dy: f64) -> Transform {
    let mut t = *t;
    t.x = finite(t.x, 0.0) + finite(dx, 0.0);
    t.y = finite(t.y, 0.0) + finite(dy, 0.0);
    t
}
/// Keeps a moved clip reachable by limiting how far its centre may leave the canvas.
pub fn clamp_transform_to_canvas(t: &Transform, canvas: Size, overshoot: f64) -> Transform {
    let mut safe = sanitize_transform(t);
    let o = finite(overshoot, 0.2).max(0.0);
    let c = clip_center(&safe);
    safe.x += clamp(
        c.x,
        -o * safe.width * safe.scale,
        canvas.width + o * safe.width * safe.scale,
    ) - c.x;
    safe.y += clamp(
        c.y,
        -o * safe.height * safe.scale,
        canvas.height + o * safe.height * safe.scale,
    ) - c.y;
    safe
}
/// Correction that keeps a group's bounding box reachable.
pub fn clamp_bounds_to_canvas(bounds: Rect, canvas: Size, overshoot: f64) -> Point {
    if !is_finite_rect(bounds) {
        return Point::new(0.0, 0.0);
    }
    let o = finite(overshoot, 0.2).max(0.0);
    let (cx, cy) = (
        bounds.x + bounds.width / 2.0,
        bounds.y + bounds.height / 2.0,
    );
    Point::new(
        clamp(cx, -o * bounds.width, canvas.width + o * bounds.width) - cx,
        clamp(cy, -o * bounds.height, canvas.height + o * bounds.height) - cy,
    )
}
fn handle_axes(h: ResizeHandle) -> (f64, f64) {
    use ResizeHandle::*;
    match h {
        N => (0.0, -1.0),
        S => (0.0, 1.0),
        E => (1.0, 0.0),
        W => (-1.0, 0.0),
        Ne => (1.0, -1.0),
        Nw => (-1.0, -1.0),
        Se => (1.0, 1.0),
        Sw => (-1.0, 1.0),
    }
}
/// Resizes from one of eight handles. `delta` is pointer movement in world pixels.
pub fn resize_transform(
    original: &Transform,
    handle: ResizeHandle,
    delta: Point,
    options: ResizeOptions,
) -> Transform {
    let scale = safe_scale(original);
    let rad = original.rotation * DEG;
    let (ux, uy, vx, vy) = (rad.cos(), rad.sin(), -rad.sin(), rad.cos());
    let du = delta.x * ux + delta.y * uy;
    let dv = delta.x * vx + delta.y * vy;
    let (sx, sy) = handle_axes(handle);
    let min = options.min_size.unwrap_or(MIN_SIZE);
    let factor = if options.from_center { 2.0 } else { 1.0 };
    let (bw, bh) = (
        (original.width * scale).max(1.0),
        (original.height * scale).max(1.0),
    );
    let (mut width, mut height) = (bw + sx * du * factor, bh + sy * dv * factor);
    if sx == 0.0 {
        width = bw;
    }
    if sy == 0.0 {
        height = bh;
    }
    if options.keep_aspect {
        if sx != 0.0 && sy != 0.0 {
            let (kx, ky) = (width / bw, height / bh);
            let k = if (kx - 1.0).abs() >= (ky - 1.0).abs() {
                kx
            } else {
                ky
            };
            width = bw * k;
            height = bh * k;
        } else if sx != 0.0 {
            height = width * (bh / bw);
        } else if sy != 0.0 {
            width = height / (bh / bw);
        }
        let k = (width / bw)
            .max(height / bh)
            .max(min / bw)
            .max(min / bh)
            .max(0.01);
        width = bw * k;
        height = bh * k;
    } else {
        width = width.max(min);
        height = height.max(min);
    }
    let (su, sv) = if options.from_center {
        (0.0, 0.0)
    } else {
        (sx * (width - bw) / 2.0, sy * (height - bh) / 2.0)
    };
    let c = clip_center(original);
    let (cx, cy) = (c.x + su * ux + sv * vx, c.y + su * uy + sv * vy);
    sanitize_transform(&Transform {
        x: cx - width / 2.0 / scale,
        y: cy - height / 2.0 / scale,
        width: width / scale,
        height: height / scale,
        ..*original
    })
}
fn moving_probe(bounds: Rect, handle: ResizeHandle) -> Rect {
    let (sx, sy) = handle_axes(handle);
    let x = if sx > 0.0 {
        bounds.x + bounds.width
    } else if sx < 0.0 {
        bounds.x
    } else {
        bounds.x + bounds.width / 2.0
    };
    let y = if sy > 0.0 {
        bounds.y + bounds.height
    } else if sy < 0.0 {
        bounds.y
    } else {
        bounds.y + bounds.height / 2.0
    };
    Rect::new(x, y, 0.0, 0.0)
}
/// Resizes and snaps the moving edge/corner to canvas or neighbour guides.
pub fn resize_transform_snapped(
    original: &Transform,
    handle: ResizeHandle,
    delta: Point,
    options: ResizeOptions,
    snap: Option<&SnapOptions>,
) -> SnappedResize {
    let draft = resize_transform(original, handle, delta, options);
    let Some(snap) = snap.filter(|_| !options.from_center) else {
        return SnappedResize {
            transform: draft,
            guides: Vec::new(),
        };
    };
    let (sx, sy) = handle_axes(handle);
    let result = snap_bounds(moving_probe(bounds_of(&draft), handle), snap);
    let (dx, dy) = (
        if sx == 0.0 { 0.0 } else { result.dx },
        if sy == 0.0 { 0.0 } else { result.dy },
    );
    if dx == 0.0 && dy == 0.0 {
        return SnappedResize {
            transform: draft,
            guides: Vec::new(),
        };
    }
    SnappedResize {
        transform: resize_transform(
            original,
            handle,
            Point::new(delta.x + dx, delta.y + dy),
            options,
        ),
        guides: result
            .guides
            .into_iter()
            .filter(|g| match g.axis {
                SnapAxis::X => sx != 0.0 && dx != 0.0,
                SnapAxis::Y => sy != 0.0 && dy != 0.0,
            })
            .collect(),
    }
}
/// Angle from `center` to `point`, in degrees.
pub fn pointer_angle(center: Point, point: Point) -> f64 {
    (point.y - center.y).atan2(point.x - center.x) / DEG
}
/// Rotation follows the pointer around the clip centre; Shift snaps to 15° by default.
pub fn rotate_transform(
    original: &Transform,
    start: Point,
    current: Point,
    options: RotateOptions,
) -> Transform {
    let c = clip_center(original);
    let mut rotation = original.rotation + pointer_angle(c, current) - pointer_angle(c, start);
    if options.snap {
        let step = options.snap_step.unwrap_or(15.0);
        rotation = (rotation / step).round() * step;
    }
    sanitize_transform(&Transform {
        rotation: normalize_rotation(rotation),
        ..*original
    })
}
fn edges(start: f64, len: f64) -> [f64; 3] {
    [start, start + len / 2.0, start + len]
}
fn nearest(values: &[f64; 3], start: f64, len: f64, threshold: f64, best: &mut Option<(f64, f64)>) {
    for &v in values {
        for &t in &edges(start, len) {
            let d = t - v;
            if d.abs() <= threshold && best.is_none_or(|(bd, _)| d.abs() < bd.abs()) {
                *best = Some((d, t));
            }
        }
    }
}
/// Snaps a moving box to canvas edges/centres and to other clips' (stack values, no Vec churn).
pub fn snap_bounds(bounds: Rect, options: &SnapOptions) -> SnapOutcome {
    if !is_finite_rect(bounds) {
        return SnapOutcome {
            dx: 0.0,
            dy: 0.0,
            guides: Vec::new(),
        };
    }
    let xs = edges(bounds.x, bounds.width);
    let ys = edges(bounds.y, bounds.height);
    let (mut bx, mut by) = (None, None);
    nearest(&xs, 0.0, options.canvas.width, options.threshold, &mut bx);
    nearest(&ys, 0.0, options.canvas.height, options.threshold, &mut by);
    if let Some(s) = options.safe_area.filter(|r| is_finite_rect(*r)) {
        nearest(&xs, s.x, s.width, options.threshold, &mut bx);
        nearest(&ys, s.y, s.height, options.threshold, &mut by);
    }
    for t in &options.targets {
        nearest(&xs, t.x, t.width, options.threshold, &mut bx);
        nearest(&ys, t.y, t.height, options.threshold, &mut by);
    }
    let mut guides = Vec::new();
    for (best, axis) in [(bx, SnapAxis::X), (by, SnapAxis::Y)] {
        if let Some((_, position)) = best {
            guides.push(SnapGuide { axis, position });
        }
    }
    SnapOutcome {
        dx: bx.map_or(0.0, |(d, _)| d),
        dy: by.map_or(0.0, |(d, _)| d),
        guides,
    }
}
/// Rectangle spanned by two points.
pub fn rect_from_points(a: Point, b: Point) -> Rect {
    Rect::new(
        a.x.min(b.x),
        a.y.min(b.y),
        (a.x - b.x).abs(),
        (a.y - b.y).abs(),
    )
}
/// The four corners of a rectangle.
pub fn rect_corners(rect: Rect) -> [Point; 4] {
    [
        Point::new(rect.x, rect.y),
        Point::new(rect.x + rect.width, rect.y),
        Point::new(rect.x + rect.width, rect.y + rect.height),
        Point::new(rect.x, rect.y + rect.height),
    ]
}
fn separated(a: &[Point], b: &[Point]) -> bool {
    for i in 0..a.len() {
        let (c, n) = (a[i], a[(i + 1) % a.len()]);
        let (ex, ey) = (n.x - c.x, n.y - c.y);
        let len = ex.hypot(ey);
        if len < 1e-6 {
            continue;
        }
        let (ax, ay) = (-ey / len, ex / len);
        let proj = |p: &[Point]| {
            p.iter()
                .map(|pt| pt.x * ax + pt.y * ay)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                    (lo.min(v), hi.max(v))
                })
        };
        let (alo, ahi) = proj(a);
        let (blo, bhi) = proj(b);
        if ahi < blo || bhi < alo {
            return true;
        }
    }
    false
}
/// Separating-axis test for two convex polygons (allocation-free: axes computed on the fly).
pub fn polygons_intersect(a: &[Point], b: &[Point]) -> bool {
    !separated(a, b) && !separated(b, a)
}
/// Clip ids whose rotated footprint overlaps the marquee.
pub fn marquee_selection(clips: &[SelectableClip], marquee: Rect) -> Vec<String> {
    if marquee.width < 0.5 && marquee.height < 0.5 {
        return Vec::new();
    }
    let frame = rect_corners(marquee);
    clips
        .iter()
        .filter(|c| polygons_intersect(&clip_corners(&c.transform), &frame))
        .map(|c| c.id.clone())
        .collect()
}
/// Visible, editable video clips at `time`, top-most first.
pub fn visible_clips(project: &Project, time: f64) -> Vec<Clip> {
    project
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video && !t.locked && !t.muted)
        .flat_map(|t| &t.clips)
        .filter(|c| time >= c.start && time < c.start + c.duration)
        .cloned()
        .collect()
}
fn clamp_scale(scale: f64) -> f64 {
    clamp(scale, MIN_ZOOM, MAX_ZOOM)
}
/// Reads `project.zooms` defensively and normalises the editable fields.
pub fn read_zooms(project: &Project) -> Vec<ZoomSegment> {
    project
        .zooms
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|z| ZoomSegment {
            scale: clamp_scale(finite(z.scale, 1.0)),
            focus: read_focus(&z.focus),
            ..z.clone()
        })
        .collect()
}
fn sample_keyframes(frames: &[ezdit_model::Keyframe], time: f64) -> Option<f64> {
    let index = frames.iter().position(|f| f.time >= time)?;
    let f = &frames[index];
    if f.time == time || index == 0 {
        return Some(f.value);
    }
    let prev = &frames[index - 1];
    let span = f.time - prev.time;
    Some(if span <= 0.0 {
        f.value
    } else {
        prev.value + (f.value - prev.value) * (time - prev.time) / span
    })
}
/// The camera at `time`: zoom segments win, otherwise the top active clip's transform keyframes.
pub fn preview_camera(project: &Project, time: f64) -> Camera {
    let (w, h) = (
        project.canvas.width.max(1) as f64,
        project.canvas.height.max(1) as f64,
    );
    if let Some(z) = project
        .zooms
        .as_deref()
        .unwrap_or_default()
        .iter()
        .find(|z| time >= z.start && time < z.end)
    {
        let f = read_focus(&z.focus);
        return Camera {
            scale: clamp_scale(finite(z.scale, 1.0)),
            center_x: f.x * w,
            center_y: f.y * h,
            velocity_x: 0.0,
            velocity_y: 0.0,
            velocity_scale: 0.0,
        };
    }
    let has_kf = |c: &Clip| {
        [&c.keyframes.scale, &c.keyframes.x, &c.keyframes.y]
            .iter()
            .any(|k| k.as_deref().is_some_and(|f| !f.is_empty()))
    };
    let clip = project
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video && !t.muted)
        .find_map(|t| {
            t.clips
                .iter()
                .find(|c| time >= c.start && time < c.start + c.duration && has_kf(c))
        });
    let mut camera = Camera::centered(w, h);
    if let Some(c) = clip {
        if let Some(f) = c.keyframes.scale.as_deref() {
            camera.scale = clamp_scale(sample_keyframes(f, time).unwrap_or(1.0));
        }
        if let Some(f) = c.keyframes.x.as_deref() {
            camera.center_x = sample_keyframes(f, time).unwrap_or(w / 2.0);
        }
        if let Some(f) = c.keyframes.y.as_deref() {
            camera.center_y = sample_keyframes(f, time).unwrap_or(h / 2.0);
        }
    }
    camera
}
fn camera_scale(c: &Camera) -> f64 {
    finite(c.scale, 1.0).max(1e-4)
}
/// Project pixels → camera-space pixels.
pub fn project_point_to_camera(point: Point, camera: &Camera, canvas: Size) -> Point {
    let s = camera_scale(camera);
    Point::new(
        canvas.width.max(1.0) / 2.0 + (point.x - camera.center_x) * s,
        canvas.height.max(1.0) / 2.0 + (point.y - camera.center_y) * s,
    )
}
/// Camera-space pixels → project pixels.
pub fn camera_point_to_project(point: Point, camera: &Camera, canvas: Size) -> Point {
    let s = camera_scale(camera);
    Point::new(
        finite(camera.center_x, 0.0) + (point.x - canvas.width.max(1.0) / 2.0) / s,
        finite(camera.center_y, 0.0) + (point.y - canvas.height.max(1.0) / 2.0) / s,
    )
}
/// Transforms a project rectangle into camera space.
pub fn camera_rect(rect: Rect, camera: &Camera, canvas: Size) -> Rect {
    let s = camera_scale(camera);
    let c = project_point_to_camera(
        Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0),
        camera,
        canvas,
    );
    Rect::new(
        c.x - rect.width * s / 2.0,
        c.y - rect.height * s / 2.0,
        rect.width * s,
        rect.height * s,
    )
}
pub(crate) fn read_focus(focus: &ZoomFocus) -> ZoomFocus {
    ZoomFocus {
        mode: focus.mode,
        x: clamp(finite(focus.x, 0.5), 0.0, 1.0),
        y: clamp(finite(focus.y, 0.5), 0.0, 1.0),
    }
}
/// The active zoom block at `time`, if any.
pub fn active_zoom(zooms: &[ZoomSegment], time: f64) -> Option<ZoomSegment> {
    zooms
        .iter()
        .find(|z| time >= z.start && time < z.end)
        .cloned()
}
/// World rectangle that the zoomed camera shows.
pub fn zoomed_area(zoom: &ZoomSegment, canvas: Size) -> Rect {
    let (w, h) = (canvas.width.max(1.0), canvas.height.max(1.0));
    let s = finite(zoom.scale, 1.0).max(MIN_ZOOM);
    Rect::new(
        zoom.focus.x * w - w / s / 2.0,
        zoom.focus.y * h - h / s / 2.0,
        w / s,
        h / s,
    )
}
/// Keeps the framed area inside the canvas.
pub fn clamp_zoom_focus(focus: Point, scale: f64, canvas: Size) -> Point {
    clamp_zoom_focus_with_overscan(focus, scale, canvas, ZOOM_EDGE_OVERSCAN_DEFAULT)
}
/// Keeps the framed area inside the canvas with bounded edge overscan.
///
/// `edge_overscan == 0` reproduces the legacy `[0.5/scale, 1-0.5/scale]` clamp exactly.
pub fn clamp_zoom_focus_with_overscan(
    focus: Point,
    scale: f64,
    _canvas: Size,
    edge_overscan: f64,
) -> Point {
    let f = finite(scale, 1.0).max(MIN_ZOOM);
    let overscan = if edge_overscan.is_finite() {
        clamp(edge_overscan, 0.0, 0.5)
    } else {
        0.0
    };
    let margin = (0.5 - overscan) / f;
    let axis = |value: f64| {
        let min = margin;
        let max = 1.0 - margin;
        if min > max {
            0.5
        } else {
            clamp(finite(value, 0.5), min, max)
        }
    };
    Point::new(axis(focus.x), axis(focus.y))
}
/// Points the camera at a world position, switching the segment to `fixed` focus.
pub fn set_zoom_focus(zoom: &ZoomSegment, focus: Point, canvas: Size) -> ZoomSegment {
    let p = clamp_zoom_focus(focus, zoom.scale, canvas);
    if zoom.focus.mode == ZoomFocusMode::Fixed
        && (zoom.focus.x - p.x).abs() < EPSILON
        && (zoom.focus.y - p.y).abs() < EPSILON
    {
        return zoom.clone();
    }
    ZoomSegment {
        focus: ZoomFocus {
            mode: ZoomFocusMode::Fixed,
            x: p.x,
            y: p.y,
        },
        ..zoom.clone()
    }
}
/// Sets the zoom factor, keeping the framed area inside the canvas.
pub fn set_zoom_scale(zoom: &ZoomSegment, scale: f64, canvas: Size) -> ZoomSegment {
    let next = clamp(finite(scale, zoom.scale), MIN_ZOOM, MAX_ZOOM);
    let p = clamp_zoom_focus(Point::new(zoom.focus.x, zoom.focus.y), next, canvas);
    if (zoom.scale - next).abs() < EPSILON && p.x == zoom.focus.x && p.y == zoom.focus.y {
        return zoom.clone();
    }
    ZoomSegment {
        scale: next,
        focus: ZoomFocus {
            x: p.x,
            y: p.y,
            ..zoom.focus
        },
        ..zoom.clone()
    }
}
/// Wheel over the zoom rectangle: up (negative delta) zooms in, clamped to 1×–4×.
pub fn zoom_scale_from_wheel(scale: f64, delta_y: f64) -> f64 {
    let next = finite(scale, 1.0) * (-finite(delta_y, 0.0) * 0.0015).exp();
    clamp((next * 100.0).round() / 100.0, MIN_ZOOM, MAX_ZOOM)
}
/// Rectangle for a webcam bubble corner preset.
pub fn bubble_preset(canvas: Size, size: Size, corner: BubbleCorner, margin: f64) -> Rect {
    let x = match corner {
        BubbleCorner::Nw | BubbleCorner::Sw => margin,
        _ => canvas.width - size.width - margin,
    };
    let y = match corner {
        BubbleCorner::Nw | BubbleCorner::Ne => margin,
        _ => canvas.height - size.height - margin,
    };
    Rect::new(x, y, size.width, size.height)
}
/// A bubble corner snap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BubbleSnap {
    /// The `dx`.
    pub dx: f64,
    /// The `dy`.
    pub dy: f64,
    /// The `corner`.
    pub corner: BubbleCorner,
}
/// Snaps a dragged bubble to the nearest inset corner when it gets close.
pub fn snap_bubble_corner(
    bounds: Rect,
    canvas: Size,
    threshold: f64,
    margin: f64,
) -> Option<BubbleSnap> {
    BUBBLE_CORNERS
        .iter()
        .filter_map(|&corner| {
            let p = bubble_preset(
                canvas,
                Size::new(bounds.width, bounds.height),
                corner,
                margin,
            );
            let (dx, dy) = (p.x - bounds.x, p.y - bounds.y);
            (dx.abs() <= threshold && dy.abs() <= threshold)
                .then_some((dx.abs() + dy.abs(), BubbleSnap { dx, dy, corner }))
        })
        .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(_, s)| s)
}
/// Moves a bubble to a corner preset, keeping its current size and rotation.
pub fn place_bubble(t: &Transform, canvas: Size, corner: BubbleCorner, margin: f64) -> Transform {
    let r = effective_rect(t);
    let p = bubble_preset(canvas, Size::new(r.width, r.height), corner, margin);
    let mut t = *t;
    t.x = p.x + p.width / 2.0 - t.width / 2.0;
    t.y = p.y + p.height / 2.0 - t.height / 2.0;
    t
}
/// Quick-resize a bubble around its centre.
pub fn resize_bubble(t: &Transform, factor: f64) -> Transform {
    let s = safe_scale(t);
    let c = clip_center(t);
    let r = effective_rect(t);
    let (w, h) = (
        (r.width * factor).max(MIN_SIZE),
        (r.height * factor).max(MIN_SIZE),
    );
    let mut t = *t;
    t.x = c.x - w / 2.0 / s;
    t.y = c.y - h / 2.0 / s;
    t.width = w / s;
    t.height = h / s;
    t
}
/// Builds the padded content rectangle for a canvas.
pub fn content_rect(canvas: Size, padding: f64) -> Rect {
    let (w, h) = (
        finite(canvas.width, 1.0).max(1.0),
        finite(canvas.height, 1.0).max(1.0),
    );
    let f = 1.0 - (clamp(finite(padding, 0.0), 0.0, 100.0) / 100.0) * 0.4;
    Rect::new(
        (w - w * f) / 2.0,
        (h - h * f) / 2.0,
        (w * f).max(1.0),
        (h * f).max(1.0),
    )
}
