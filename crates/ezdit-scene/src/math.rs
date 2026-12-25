//! Pure render math shared by the scene builder and the compositor.
use crate::Camera;
use ezdit_model::{ClipKeyframes, Easing, Keyframe};
/// Smallest value used for log-space interpolation and scale clamps.
pub const EPSILON: f64 = 1e-6;
pub(crate) fn anchored_x(canvas_width: f64, width: f64, align: f64, inset: f64) -> f64 {
    let x = if align < 0.25 {
        inset
    } else if align > 0.75 {
        canvas_width - inset - width
    } else {
        (canvas_width - width) / 2.0
    };
    x.max(0.0).min((canvas_width - width).max(0.0))
}
/// Clamps `value` into `min..=max`.
pub fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}
/// Linear interpolation from `a` to `b`.
pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}
/// Interpolates a positive quantity (zoom scale) in log space.
pub fn log_lerp(a: f64, b: f64, t: f64) -> f64 {
    lerp(a.max(EPSILON).ln(), b.max(EPSILON).ln(), t).exp()
}
/// Hermite smoothstep between two edges.
pub fn smoothstep(edge0: f64, edge1: f64, value: f64) -> f64 {
    if edge0 == edge1 {
        return if value < edge0 { 0.0 } else { 1.0 };
    }
    let t = clamp((value - edge0) / (edge1 - edge0), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// Smooth ease-in-out in `0..=1`.
pub fn ease_in_out(t: f64) -> f64 {
    let t = clamp(t, 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
pub(crate) fn apply_easing(easing: Option<Easing>, t: f64) -> f64 {
    match easing {
        Some(Easing::EaseInOut) => ease_in_out(t),
        _ => clamp(t, 0.0, 1.0),
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
/// How a keyframe segment interpolates its values.
pub enum Interpolation {
    #[default]
    /// Straight linear interpolation.
    Linear,
    /// Log-space interpolation for positive quantities such as zoom scale.
    Log,
}
/// Samples a keyframe track (binary search, linear fallback on unsorted/NaN input), clamping outside the first/last keyframe; each segment uses its left keyframe's easing.
pub fn evaluate_keyframes(
    keyframes: Option<&[Keyframe]>,
    time: f64,
    fallback: f64,
    interpolation: Interpolation,
) -> f64 {
    let Some(keyframes) = keyframes.filter(|keys| !keys.is_empty()) else {
        return fallback;
    };
    if time.is_nan() {
        return evaluate_linear(keyframes, time, interpolation);
    }
    let index = keyframes.partition_point(|key| key.time < time);
    if index == 0 {
        return keyframes[0].value;
    }
    if index == keyframes.len() {
        return keyframes[keyframes.len() - 1].value;
    }
    let (previous, current) = (&keyframes[index - 1], &keyframes[index]);
    let sorted = previous.time <= current.time
        && (index < 2 || keyframes[index - 2].time <= previous.time)
        && (index + 1 >= keyframes.len() || current.time <= keyframes[index + 1].time);
    if !sorted {
        return evaluate_linear(keyframes, time, interpolation);
    }
    segment_value(previous, current, time, interpolation)
}
fn segment_value(
    previous: &Keyframe,
    current: &Keyframe,
    time: f64,
    interpolation: Interpolation,
) -> f64 {
    let span = current.time - previous.time;
    let raw = if span <= EPSILON {
        1.0
    } else {
        (time - previous.time) / span
    };
    let t = apply_easing(previous.easing, raw);
    match interpolation {
        Interpolation::Log => log_lerp(previous.value, current.value, t),
        Interpolation::Linear => lerp(previous.value, current.value, t),
    }
}
fn evaluate_linear(keyframes: &[Keyframe], time: f64, interpolation: Interpolation) -> f64 {
    let first = &keyframes[0];
    if time <= first.time {
        return first.value;
    }
    let mut previous = first;
    for current in &keyframes[1..] {
        if time <= current.time {
            return segment_value(previous, current, time, interpolation);
        }
        previous = current;
    }
    previous.value
}
/// Writes the camera state at `time` into `target` (log scale, linear centre, finite-difference velocity from `previous_time`).
pub fn write_camera(
    target: &mut Camera,
    keyframes: Option<&ClipKeyframes>,
    time: f64,
    width: f64,
    height: f64,
    previous_time: Option<f64>,
) {
    let evaluate = |at: f64| {
        let track = |take: &dyn Fn(&ClipKeyframes) -> &Option<Vec<Keyframe>>,
                     fallback: f64,
                     interpolation: Interpolation| {
            keyframes
                .and_then(|keys| take(keys).as_deref())
                .map_or(fallback, |keys| {
                    evaluate_keyframes(Some(keys), at, fallback, interpolation)
                })
        };
        (
            track(&|keys| &keys.scale, 1.0, Interpolation::Log).max(EPSILON),
            track(&|keys| &keys.x, width * 0.5, Interpolation::Linear),
            track(&|keys| &keys.y, height * 0.5, Interpolation::Linear),
        )
    };
    let (scale, center_x, center_y) = evaluate(time);
    *target = Camera {
        scale,
        center_x,
        center_y,
        ..Camera::identity()
    };
    if let Some(previous) = previous_time.filter(|previous| *previous < time) {
        let (previous_scale, previous_x, previous_y) = evaluate(previous);
        let dt = time - previous;
        target.velocity_x = (center_x - previous_x) / dt;
        target.velocity_y = (center_y - previous_y) / dt;
        target.velocity_scale = (scale.ln() - previous_scale.ln()) / dt;
    }
}
/// One-off convenience around [`write_camera`].
pub fn camera_from_keyframes(
    keyframes: Option<&ClipKeyframes>,
    time: f64,
    width: f64,
    height: f64,
    previous_time: Option<f64>,
) -> Camera {
    let mut camera = Camera::centered(width, height);
    write_camera(&mut camera, keyframes, time, width, height, previous_time);
    camera
}
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
/// A directional motion-blur sample in normalized UV space.
pub struct MotionBlurSample {
    pub u: f64,
    pub v: f64,
    pub strength: f64,
}
#[allow(clippy::too_many_arguments)]
/// Writes a motion-blur sample for a moving camera into `out`.
pub fn write_motion_blur_sample(
    out: &mut MotionBlurSample,
    camera: &Camera,
    frame_seconds: f64,
    project_to_pixels_x: f64,
    project_to_pixels_y: f64,
    output_width: f64,
    output_height: f64,
    gain: f64,
) {
    let dx = -camera.velocity_x * camera.scale * frame_seconds * project_to_pixels_x;
    let dy = -camera.velocity_y * camera.scale * frame_seconds * project_to_pixels_y;
    let pixels = dx.hypot(dy);
    let strength = clamp((pixels - 0.5) / 10.0, 0.0, 1.0) * clamp(gain, 0.0, 1.0);
    if strength <= 0.0 || pixels <= EPSILON {
        *out = MotionBlurSample::default();
        return;
    }
    let scale = (16.0 / pixels).min(1.0) * strength;
    out.u = (dx / output_width.max(1.0)) * scale;
    out.v = (dy / output_height.max(1.0)) * scale;
    out.strength = strength;
}
#[allow(clippy::too_many_arguments)]
/// Convenience wrapper around [`write_motion_blur_sample`].
pub fn motion_blur_sample(
    camera: &Camera,
    frame_seconds: f64,
    project_to_pixels_x: f64,
    project_to_pixels_y: f64,
    output_width: f64,
    output_height: f64,
    gain: f64,
) -> MotionBlurSample {
    let mut out = MotionBlurSample::default();
    write_motion_blur_sample(
        &mut out,
        camera,
        frame_seconds,
        project_to_pixels_x,
        project_to_pixels_y,
        output_width,
        output_height,
        gain,
    );
    out
}
