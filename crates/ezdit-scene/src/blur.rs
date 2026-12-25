//! Blur/redaction block math; allocation-free in the render loop.
use ezdit_core::Point;
use ezdit_model::{BlurBlock, BlurBlockId, BlurFollowMode};
use serde::Serialize;
/// Upper bound on blur passes per rendered frame; excess blocks are skipped.
pub const MAX_BLUR_BLOCKS: usize = 8;
pub(crate) const DEFAULT_BLUR_FEATHER: f64 = 0.08;
/// Default corner radius as a fraction of the block's short side.
pub const DEFAULT_BLUR_RADIUS: f64 = 0.22;
pub(crate) const DEFAULT_BLUR_FADE: f64 = 0.0;
/// Smallest authored block extent, as a fraction of the canvas.
pub const MIN_BLUR_SIZE: f64 = 0.005;
/// Largest authored block extent, as a fraction of the canvas.
pub const MAX_BLUR_SIZE: f64 = 2.0;
#[allow(missing_docs)]
#[derive(Clone, Debug, Default)]
/// Fields used to create or normalise a blur block; missing fields fall back to defaults.
pub struct BlurBlockInit {
    pub id: Option<String>,
    pub start: Option<f64>,
    pub duration: Option<f64>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub rotation: Option<f64>,
    pub strength: Option<f64>,
    pub feather: Option<f64>,
    pub radius: Option<f64>,
    pub follow: Option<BlurFollowMode>,
    pub fade: Option<f64>,
}
impl BlurBlockInit {
    /// Starts from an existing block so callers can patch single fields.
    pub fn from_block(block: &BlurBlock) -> Self {
        Self {
            id: Some(block.id.to_string()),
            start: Some(block.start),
            duration: Some(block.duration),
            x: Some(block.x),
            y: Some(block.y),
            width: Some(block.width),
            height: Some(block.height),
            rotation: Some(block.rotation),
            strength: Some(block.strength),
            feather: Some(block.feather),
            radius: block.radius,
            follow: Some(block.follow),
            fade: block.fade,
        }
    }
}
fn finite(value: Option<f64>, fallback: f64) -> f64 {
    value.filter(|value| value.is_finite()).unwrap_or(fallback)
}
fn finite_value(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}
/// Creates a fully populated block; unknown/NaN fields fall back to defaults (id fallback `"blur"`).
pub fn create_blur_block(init: &BlurBlockInit) -> BlurBlock {
    let clamp = crate::math::clamp;
    BlurBlock {
        id: BlurBlockId::from(
            init.id
                .as_deref()
                .filter(|id| !id.is_empty())
                .unwrap_or("blur"),
        ),
        start: finite(init.start, 0.0).max(0.0),
        duration: finite(init.duration, 3.0).max(0.1),
        x: clamp(finite(init.x, 0.5), 0.0, 1.0),
        y: clamp(finite(init.y, 0.5), 0.0, 1.0),
        width: clamp(finite(init.width, 0.28), MIN_BLUR_SIZE, MAX_BLUR_SIZE),
        height: clamp(finite(init.height, 0.22), MIN_BLUR_SIZE, MAX_BLUR_SIZE),
        rotation: finite(init.rotation, 0.0),
        strength: clamp(finite(init.strength, 0.85), 0.0, 1.0),
        feather: clamp(finite(init.feather, DEFAULT_BLUR_FEATHER), 0.0, 0.5),
        radius: Some(clamp(finite(init.radius, DEFAULT_BLUR_RADIUS), 0.0, 0.5)),
        follow: init.follow.unwrap_or_default(),
        fade: Some(clamp(finite(init.fade, DEFAULT_BLUR_FADE), 0.0, 1.0)),
        extra: serde_json::Map::new(),
    }
}
/// Clamps every field of an existing block without changing its identity.
pub fn normalize_blur_block(block: &BlurBlock) -> BlurBlock {
    create_blur_block(&BlurBlockInit::from_block(block))
}
/// Fade envelope of a block at `time` (active in `[start, start+duration)`, easing over `fade`).
pub fn blur_weight_at(block: &BlurBlock, time: f64) -> f64 {
    use crate::math::{clamp, smoothstep};
    if !time.is_finite() {
        return 0.0;
    }
    let start = finite_value(block.start, 0.0).max(0.0);
    let duration = finite_value(block.duration, 0.0).max(0.0);
    let end = start + duration;
    if duration <= 0.0 || time < start || time >= end {
        return 0.0;
    }
    let fade = clamp(finite(block.fade, DEFAULT_BLUR_FADE), 0.0, duration / 2.0);
    if fade <= 1e-4 {
        return 1.0;
    }
    clamp(
        smoothstep(start, start + fade, time).min(1.0 - smoothstep(end - fade, end, time)),
        0.0,
        1.0,
    )
}
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default)]
/// Where a blur block pulls its centre from.
pub struct BlurContext {
    pub width: f64,
    pub height: f64,
    pub cursor: Option<Point>,
    pub zoom_focus: Option<Point>,
}
/// Centre in normalized canvas coordinates (anchor unless follow data is present and finite).
pub fn resolve_blur_follow(block: &BlurBlock, context: &BlurContext) -> Point {
    let anchor = Point::new(
        crate::math::clamp(finite_value(block.x, 0.5), 0.0, 1.0),
        crate::math::clamp(finite_value(block.y, 0.5), 0.0, 1.0),
    );
    let focus = match block.follow {
        BlurFollowMode::Zoom => context.zoom_focus,
        BlurFollowMode::Cursor => context.cursor,
        BlurFollowMode::Fixed => None,
    };
    match focus {
        Some(point) if point.x.is_finite() && point.y.is_finite() => point,
        _ => anchor,
    }
}
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// One resolved blur block in project-space geometry.
pub struct BlurSample {
    pub active: bool,
    pub opacity: f64,
    pub center_x: f64,
    pub center_y: f64,
    pub half_width: f64,
    pub half_height: f64,
    pub rotation: f64,
    pub radius: f64,
    pub feather: f64,
    pub strength: f64,
}
/// Resolves one block at `time` into project-space geometry, reusing `out`.
pub fn write_blur_sample(
    out: &mut BlurSample,
    block: &BlurBlock,
    time: f64,
    context: &BlurContext,
) {
    use crate::math::clamp;
    *out = BlurSample::default();
    let opacity = blur_weight_at(block, time);
    let strength = clamp(finite_value(block.strength, 0.0), 0.0, 1.0);
    if opacity <= 1e-4 || strength <= 1e-4 {
        return;
    }
    let canvas_width = finite_value(context.width, 1920.0).max(1.0);
    let canvas_height = finite_value(context.height, 1080.0).max(1.0);
    let dim = |value: f64, fallback: f64, canvas: f64| {
        clamp(finite_value(value, fallback), MIN_BLUR_SIZE, MAX_BLUR_SIZE) * canvas
    };
    let width = dim(block.width, 0.28, canvas_width);
    let height = dim(block.height, 0.22, canvas_height);
    if width < 1.0 || height < 1.0 {
        return;
    }
    let follow = resolve_blur_follow(block, context);
    let short_side = width.min(height);
    out.active = true;
    out.opacity = opacity;
    out.strength = strength;
    out.center_x = follow.x * canvas_width;
    out.center_y = follow.y * canvas_height;
    out.half_width = width / 2.0;
    out.half_height = height / 2.0;
    out.rotation = finite_value(block.rotation, 0.0) * std::f64::consts::PI / 180.0;
    out.radius = clamp(finite(block.radius, DEFAULT_BLUR_RADIUS), 0.0, 0.5) * short_side;
    out.feather = clamp(finite_value(block.feather, DEFAULT_BLUR_FEATHER), 0.0, 0.5) * short_side;
}
/// Convenience wrapper around [`write_blur_sample`].
pub fn sample_blur_at(block: &BlurBlock, time: f64, context: &BlurContext) -> BlurSample {
    let mut out = BlurSample::default();
    write_blur_sample(&mut out, block, time, context);
    out
}
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// Axis-aligned bounds of a rotated block, expanded by `padding` pixels.
pub struct BlurBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
/// Writes the axis-aligned bounds of a rotated block, expanded by `padding` pixels.
pub fn write_blur_bounds(
    out: &mut BlurBounds,
    center_x: f64,
    center_y: f64,
    half_width: f64,
    half_height: f64,
    rotation: f64,
    padding: f64,
) {
    let (cos, sin) = (rotation.cos().abs(), rotation.sin().abs());
    let pad = if padding.is_finite() {
        padding.max(0.0)
    } else {
        0.0
    };
    let extent_x = half_width.abs() * cos + half_height.abs() * sin + pad;
    let extent_y = half_width.abs() * sin + half_height.abs() * cos + pad;
    out.x = center_x - extent_x;
    out.y = center_y - extent_y;
    out.width = extent_x * 2.0;
    out.height = extent_y * 2.0;
}
pub(crate) type FollowSampler<'a> = dyn Fn(f64, &mut Point) + 'a;
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug)]
/// Options for [`smooth_follow_point`].
pub struct SmoothFollowOptions {
    pub step: f64,
    pub smoothing: f64,
    pub taps: usize,
}
impl Default for SmoothFollowOptions {
    fn default() -> Self {
        Self {
            step: 1.0 / 60.0,
            smoothing: 0.18,
            taps: 8,
        }
    }
}
/// Deterministic critically-damped approximation of a follow path (weighted average over recent frames).
pub fn smooth_follow_point(
    sample_target: &FollowSampler<'_>,
    time: f64,
    options: SmoothFollowOptions,
) -> Point {
    let step = crate::math::clamp(finite_value(options.step, 1.0 / 60.0), 1.0 / 240.0, 1.0);
    let smoothing = finite_value(options.smoothing, 0.18).max(0.0);
    let taps = options.taps.clamp(1, 16);
    let mut out = Point::default();
    if smoothing <= 1e-4 || taps <= 1 {
        sample_target(time, &mut out);
        return out;
    }
    let mut total = 0.0;
    for index in 0..taps {
        let weight = (-((index as f64) * step) / smoothing).exp();
        let mut target = Point::default();
        sample_target(time - index as f64 * step, &mut target);
        out.x += target.x * weight;
        out.y += target.y * weight;
        total += weight;
    }
    if total > 0.0 {
        out.x /= total;
        out.y /= total;
    }
    out
}
