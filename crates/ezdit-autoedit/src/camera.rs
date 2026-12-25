//! Camera sampling from zoom plans; allocation-free per frame.
use crate::auto_zoom::{NormRect, clamp_focus_to_rect};
use crate::cursor;
use crate::types::{
    CameraKeyframe, CameraState, CursorSample, ZoomPlan, clamp, clamp01, finite_or,
    last_index_at_or_before, lerp, log_lerp, smoothstep,
};
use ezdit_core::TelemetryTrack;
use ezdit_model::{ZOOM_EDGE_OVERSCAN_DEFAULT, ZoomEase, ZoomEffect, ZoomFocusMode, ZoomSegment};
/// Last telemetry timestamp, or an explicit recording duration.
pub fn track_duration(track: &TelemetryTrack, end_time: Option<f64>) -> f64 {
    if let Some(end) = end_time.filter(|end| end.is_finite()) {
        return end.max(0.0);
    }
    track
        .events
        .iter()
        .map(ezdit_core::TelemetryEvent::time)
        .filter(|t| t.is_finite())
        .fold(0.0, f64::max)
}
fn ease_weight(progress: f64, ease: ZoomEase) -> f64 {
    let x = clamp01(progress);
    match ease {
        ZoomEase::Linear => x,
        ZoomEase::EaseInOut => smoothstep(x),
        ZoomEase::Spring => {
            // Normalized critically damped step: 1 − (1 + 7x)e^(−7x), exactly 0→1.
            let value = 1.0 - (1.0 + 7.0 * x) * (-7.0 * x).exp();
            let end = 1.0 - 8.0 * (-7.0_f64).exp();
            clamp01(value / end)
        }
    }
}
/// Gaussian low-pass offsets around the anticipated cursor time. Sampling a
/// position window instead of a velocity gate keeps the camera glide smooth
/// through fast cursor whips and stops (no snap back to the anchor).
const CURSOR_SMOOTH_OFFSETS: [f64; 7] = [-0.12, -0.08, -0.04, 0.0, 0.04, 0.08, 0.12];
const CURSOR_SMOOTH_WEIGHTS: [f64; 7] = [
    0.018_315_6,
    0.169_013,
    0.641_180,
    1.0,
    0.641_180,
    0.169_013,
    0.018_315_6,
];
/// One overlapping segment's contribution to the sampled camera.
struct Contribution {
    weight: f64,
    scale: f64,
    cx: f64,
    cy: f64,
    velocity: f64,
    effect: ZoomEffect,
    spotlight: Option<ezdit_model::ZoomSpotlight>,
}
fn contribution_at(
    segment: &ZoomSegment,
    default_effect: ZoomEffect,
    cursor_path: &crate::types::CursorPath,
    time: f64,
    screen_rect: NormRect,
    edge_overscan: f64,
) -> Option<Contribution> {
    if !segment.start.is_finite() || !segment.end.is_finite() {
        return None;
    }
    let start = segment.start.min(segment.end).max(0.0);
    let end = start.max(segment.end);
    let span = end - start;
    let target_scale = clamp(finite_or(segment.scale, 1.0), 1.0, 8.0);
    if span <= 0.0 || target_scale <= 1.0001 || time < start || time >= end {
        return None;
    }
    let ramp_in = clamp(
        segment
            .ramp_in
            .unwrap_or_else(|| (0.85 + 0.5 * target_scale.ln()).min(span * 0.48)),
        0.0,
        span,
    );
    let ramp_out = clamp(
        segment.ramp_out.unwrap_or_else(|| 1.4_f64.min(span * 0.48)),
        0.0,
        span,
    );
    let in_progress = if ramp_in > 0.0 {
        clamp01((time - start) / ramp_in)
    } else {
        1.0
    };
    let out_progress = if ramp_out > 0.0 {
        clamp01((end - time) / ramp_out)
    } else {
        1.0
    };
    let weight = ease_weight(
        in_progress.min(out_progress),
        segment.ease.unwrap_or(ZoomEase::Spring),
    );
    if weight <= 0.0 {
        return None;
    }
    let (anchor_x, anchor_y) = clamp_focus_to_rect(
        finite_or(segment.focus.x, 0.5),
        finite_or(segment.focus.y, 0.5),
        target_scale,
        screen_rect,
        edge_overscan,
    );
    let mut cx = anchor_x;
    let mut cy = anchor_y;
    let mut velocity = 0.0;
    let sample_time = time + ANTICIPATION;
    if segment.focus.mode == ZoomFocusMode::Auto
        && cursor_path.count() > 0
        && sample_time >= cursor_path.start
    {
        let mut smoothed_x = 0.0;
        let mut smoothed_y = 0.0;
        let mut smoothed_speed = 0.0;
        let mut weight_sum = 0.0;
        for (offset, weight) in CURSOR_SMOOTH_OFFSETS.iter().zip(CURSOR_SMOOTH_WEIGHTS) {
            let mut sample = CursorSample::default();
            cursor::sample_cursor(cursor_path, sample_time + offset, &mut sample);
            let speed = if sample.speed.is_finite() {
                sample.speed
            } else {
                sample.vx.hypot(sample.vy)
            };
            smoothed_x += sample.x * weight;
            smoothed_y += sample.y * weight;
            smoothed_speed += speed * weight;
            weight_sum += weight;
        }
        let smoothed_x = smoothed_x / weight_sum;
        let smoothed_y = smoothed_y / weight_sum;
        let smoothed_speed = smoothed_speed / weight_sum;
        let sample_x = screen_rect.x + smoothed_x * screen_rect.width;
        let sample_y = screen_rect.y + smoothed_y * screen_rect.height;
        let deadzone = 0.30 / target_scale;
        let follow_x = deadzone_axis(sample_x, anchor_x, deadzone);
        let follow_y = deadzone_axis(sample_y, anchor_y, deadzone);
        let settle = (ramp_in * 0.5).max(0.25);
        let follow = smoothstep((time - (start + ramp_in)) / settle);
        cx = lerp(anchor_x, follow_x, follow);
        cy = lerp(anchor_y, follow_y, follow);
        velocity = smoothed_speed * follow;
    }
    let (cx, cy) = clamp_focus_to_rect(cx, cy, target_scale, screen_rect, edge_overscan);
    Some(Contribution {
        weight,
        scale: target_scale,
        cx,
        cy,
        velocity,
        effect: segment.resolved_effect(default_effect),
        spotlight: segment.spotlight,
    })
}
/// Deadzone follow: stay on the anchor until the cursor leaves the box, then trail the edge.
fn deadzone_axis(cursor: f64, anchor: f64, deadzone: f64) -> f64 {
    let delta = cursor - anchor;
    if delta.abs() <= deadzone {
        anchor
    } else {
        cursor - delta.signum() * deadzone
    }
}
const ANTICIPATION: f64 = 0.15;
/// Smooth cap for overlapping zoom weights.
///
/// For a single segment `weight_sum <= 1` this is the identity, so solo
/// ramps keep their exact eased curve. Past `1` it approaches `1` with a
/// continuous first derivative (`d/ds = 1` at `s = 1`) instead of the hard
/// kink of `min(sum, 1)`, keeping chained ramps C1-smooth. The maximum
/// overshoot is `1 / (100 e) ≈ 0.0037`, confined to `sum ≈ 1.01`.
fn blend_envelope(weight_sum: f64) -> f64 {
    if weight_sum <= 1.0 {
        weight_sum
    } else {
        let excess = weight_sum - 1.0;
        1.0 + excess * (-100.0 * excess).exp()
    }
}
fn camera_at_parts(
    segments: &[ZoomSegment],
    default_effect: ezdit_model::ZoomEffect,
    cursor: &crate::types::CursorPath,
    time: f64,
    screen_rect: NormRect,
    edge_overscan: f64,
    out: &mut CameraState,
) {
    *out = CameraState::default();
    if !time.is_finite() {
        return;
    }
    let rect = screen_rect.resolved();
    let mut weight_sum = 0.0;
    let mut log_scale_sum = 0.0;
    let mut cx_sum = 0.0;
    let mut cy_sum = 0.0;
    let mut velocity_sum = 0.0;
    for segment in segments {
        let Some(contribution) =
            contribution_at(segment, default_effect, cursor, time, rect, edge_overscan)
        else {
            continue;
        };
        let weight = contribution.weight;
        weight_sum += weight;
        log_scale_sum += weight * contribution.scale.ln();
        cx_sum += weight * contribution.cx;
        cy_sum += weight * contribution.cy;
        velocity_sum += weight * contribution.velocity;
    }
    if weight_sum <= 0.0 || !weight_sum.is_finite() {
        return;
    }
    let combined_weight = blend_envelope(weight_sum);
    let target_scale = (log_scale_sum / weight_sum).exp();
    let scale = log_lerp(1.0, target_scale, combined_weight);
    // Blend the centre from neutral (0.5, 0.5) by weight and scale the overscan
    // by weight too: as weight -> 0 the pose converges exactly to the default
    // wide pose instead of snapping from a still-shifted edge pose at scale 1.
    let blended_cx = lerp(0.5, cx_sum / weight_sum, combined_weight);
    let blended_cy = lerp(0.5, cy_sum / weight_sum, combined_weight);
    let effective_overscan = edge_overscan * combined_weight;
    let (cx, cy) = clamp_focus_to_rect(blended_cx, blended_cy, scale, rect, effective_overscan);
    out.scale = scale;
    out.cx = cx;
    out.cy = cy;
    out.velocity = (velocity_sum / weight_sum) * combined_weight;
    out.weight = combined_weight;
    // Blend every continuous effect channel by each segment's share instead of
    // taking the single "best" segment: at `w1 == w2` the dominant segment
    // flips and unblended tilt/effect/spotlight fields would jump.
    let mut tilt = ezdit_model::ZoomTilt::IDENTITY;
    let mut spot_intensity = 0.0;
    let mut spot_radius = 0.0;
    let mut spot_feather = 0.0;
    let mut dominant_weight = -1.0;
    for segment in segments {
        let Some(contribution) =
            contribution_at(segment, default_effect, cursor, time, rect, edge_overscan)
        else {
            continue;
        };
        let share = contribution.weight / weight_sum;
        if contribution.weight > dominant_weight {
            dominant_weight = contribution.weight;
            out.effect = contribution.effect;
        }
        let part = contribution.effect.tilt(combined_weight, cx, cy, time);
        // `ZoomTilt::scaled` leaves perspective constant; scale it here so all
        // channels are identity at weight 0 and continuous through ramps.
        let perspective = part.perspective * combined_weight;
        tilt.pitch += part.pitch * share;
        tilt.yaw += part.yaw * share;
        tilt.roll += part.roll * share;
        tilt.perspective += perspective * share;
        tilt.window_offset_x += part.window_offset_x * share;
        tilt.window_offset_y += part.window_offset_y * share;
        tilt.window_lift += part.window_lift * share;
        tilt.shadow_offset_x += part.shadow_offset_x * share;
        tilt.shadow_offset_y += part.shadow_offset_y * share;
        tilt.shadow_lift += part.shadow_lift * share;
        tilt.bg_offset_x += part.bg_offset_x * share;
        tilt.bg_offset_y += part.bg_offset_y * share;
        tilt.bg_scale += (part.bg_scale - 1.0) * share;
        tilt.bg_blur_boost += part.bg_blur_boost * share;
        tilt.lens_distortion += part.lens_distortion * share;
        tilt.lens_vignette += part.lens_vignette * share;
        if let Some(spotlight) = contribution.spotlight.as_ref()
            && spotlight.enabled
        {
            spot_intensity += share * clamp01(spotlight.dim);
            spot_radius += share * clamp(spotlight.radius, 0.0, 1.0);
            spot_feather += share * clamp01(spotlight.feather);
        }
    }
    out.tilt_x = tilt.pitch;
    out.tilt_y = tilt.yaw;
    out.perspective = tilt.perspective;
    out.tilt_z = tilt.roll;
    out.window_offset_x = tilt.window_offset_x;
    out.window_offset_y = tilt.window_offset_y;
    out.window_lift = tilt.window_lift;
    out.shadow_offset_x = tilt.shadow_offset_x;
    out.shadow_offset_y = tilt.shadow_offset_y;
    out.shadow_lift = tilt.shadow_lift;
    out.bg_offset_x = tilt.bg_offset_x;
    out.bg_offset_y = tilt.bg_offset_y;
    out.bg_scale = tilt.bg_scale;
    out.bg_blur_boost = tilt.bg_blur_boost;
    out.lens_distortion = tilt.lens_distortion;
    out.lens_vignette = tilt.lens_vignette;
    if spot_intensity > 0.0 {
        out.spotlight.intensity = spot_intensity * combined_weight;
        out.spotlight.radius = spot_radius * combined_weight;
        out.spotlight.feather = spot_feather * combined_weight;
    }
}
/// Samples the camera at a source time into `out` (fully overwritten, no allocation).
pub fn camera_at(plan: &ZoomPlan, time: f64, out: &mut CameraState) {
    camera_at_parts(
        &plan.segments,
        plan.default_effect,
        &plan.cursor,
        time,
        NormRect::FULL,
        ZOOM_EDGE_OVERSCAN_DEFAULT,
        out,
    );
}
/// Samples a precomputed camera track at any time.
pub fn sample_camera_at(keyframes: &[CameraKeyframe], time: f64) -> crate::types::CameraPose {
    let mut out = crate::types::CameraPose::default();
    sample_camera_into(keyframes, time, &mut out);
    out
}
/// Allocation-free variant of [`sample_camera_at`].
pub fn sample_camera_into(
    keyframes: &[CameraKeyframe],
    time: f64,
    out: &mut crate::types::CameraPose,
) {
    *out = crate::types::CameraPose::default();
    let Some(first) = keyframes.first() else {
        return;
    };
    let Some(last) = keyframes.last() else {
        return;
    };
    if time <= first.t || time >= last.t {
        let frame = if time <= first.t { first } else { last };
        out.scale = frame.scale;
        out.cx = frame.cx;
        out.cy = frame.cy;
        return;
    }
    let index = last_index_at_or_before(keyframes.len(), time, |slot| keyframes[slot].t);
    let before = index.map_or(first, |slot| &keyframes[slot]);
    let after = index.map_or(first, |slot| {
        &keyframes[(slot + 1).min(keyframes.len() - 1)]
    });
    let span = after.t - before.t;
    let alpha = if span > 0.0 {
        clamp01((time - before.t) / span)
    } else {
        0.0
    };
    out.scale = log_lerp(before.scale, after.scale, alpha);
    out.cx = lerp(before.cx, after.cx, alpha);
    out.cy = lerp(before.cy, after.cy, alpha);
}
/// Builds sampled camera keyframes across `segments`.
pub fn build_camera_keyframes(
    track: &TelemetryTrack,
    segments: &[ZoomSegment],
    options: &crate::AutoZoomOptions,
    cursor_path: &crate::types::CursorPath,
) -> Vec<CameraKeyframe> {
    if segments.is_empty() {
        return Vec::new();
    }
    let (first_start, last_end) = segments
        .iter()
        .filter(|s| s.start.is_finite() && s.end.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), s| {
            (lo.min(s.start), hi.max(s.end))
        });
    if !first_start.is_finite() || !last_end.is_finite() {
        return Vec::new();
    }
    let rate = clamp(options.sample_rate, 24.0, 480.0);
    let pre_roll = options.pre_roll.max(0.0);
    let post_roll = options.post_roll.max(0.0);
    let duration = track_duration(track, options.end_time).max(last_end + post_roll);
    let from = (first_start - pre_roll).max(0.0);
    let to = duration.min((last_end + post_roll).max(from + 1.0 / rate));
    let count = (f64::floor((to - from) * rate) as usize + 1).max(2);
    let dt = 1.0 / rate;
    let mut camera = CameraState::default();
    let mut frames = Vec::with_capacity(count);
    let rect = options.screen_rect.resolved();
    let overscan = finite_or(options.edge_overscan, ZOOM_EDGE_OVERSCAN_DEFAULT);
    for frame in 0..count {
        let t = from + frame as f64 * dt;
        camera_at_parts(
            segments,
            ZoomEffect::Classic,
            cursor_path,
            t,
            rect,
            overscan,
            &mut camera,
        );
        let (scale, cx, cy) = (camera.scale, camera.cx, camera.cy);
        frames.push(CameraKeyframe { t, scale, cx, cy });
    }
    frames
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{CursorPath, ZoomPlan};
    use ezdit_model::{ZoomEffect, ZoomFocus, ZoomFocusMode, ZoomSegment, ZoomSpotlight};
    fn cursor_path(jump_t: f64, before: f64, after: f64, speed: f32) -> CursorPath {
        let rate = 240.0;
        let frames = 600;
        let mut path = CursorPath {
            start: 0.0,
            rate,
            width: 1920,
            height: 1080,
            last_input: 2.5,
            idle_hide: 2.0,
            shapes: Vec::new(),
            x: Vec::with_capacity(frames),
            y: Vec::with_capacity(frames),
            vx: Vec::with_capacity(frames),
            vy: Vec::with_capacity(frames),
            visible: Vec::with_capacity(frames),
        };
        for frame in 0..frames {
            let t = frame as f64 / rate;
            let x = if t >= jump_t { after } else { before };
            path.x.push(x as f32);
            path.y.push(0.5);
            path.vx.push(speed);
            path.vy.push(0.0);
            path.visible.push(1);
        }
        path
    }
    fn zoom(start: f64, end: f64, ramp_in: f64, ramp_out: f64) -> ZoomSegment {
        ZoomSegment {
            id: "zoom".into(),
            start,
            end,
            scale: 2.0,
            focus: ZoomFocus {
                mode: ZoomFocusMode::Auto,
                x: 0.5,
                y: 0.5,
            },
            spotlight: None,
            ease: Some(ZoomEase::Linear),
            effect: None,
            ramp_in: Some(ramp_in),
            ramp_out: Some(ramp_out),
            clicks: Some(1),
            focus_width: Some(0.0),
            focus_height: Some(0.0),
            extra: serde_json::Map::new(),
        }
    }
    fn plan_with(segments: Vec<ZoomSegment>, cursor: CursorPath) -> ZoomPlan {
        ZoomPlan {
            segments,
            cursor,
            ..ZoomPlan::default()
        }
    }
    #[test]
    fn deadzone_ignores_small_jitter() {
        let cursor = cursor_path(0.0, 0.52, 0.52, 0.0);
        let plan = plan_with(vec![zoom(0.0, 3.0, 0.0, 0.0)], cursor);
        let mut state = CameraState::default();
        camera_at(&plan, 1.0, &mut state);
        assert!((state.cx - 0.5).abs() < 1e-9);
        assert!((state.cy - 0.5).abs() < 1e-9);
    }
    #[test]
    fn fast_pointer_move_glides_without_snapping_to_anchor() {
        // The pointer is offset from the anchor and moving at high speed. The
        // camera must settle on the deadzone-follow position instead of gating
        // back to the anchor while `speed` is high.
        let cursor = cursor_path(0.0, 0.7, 0.7, 2.0);
        let plan = plan_with(vec![zoom(0.0, 3.0, 0.0, 0.0)], cursor);
        let mut state = CameraState::default();
        camera_at(&plan, 1.0, &mut state);
        assert!(
            (state.cx - 0.55).abs() < 0.01,
            "fast transit should hold the damped follow offset: {}",
            state.cx
        );
        assert!(
            (state.cx - 0.5).abs() > 0.03,
            "fast transit must not yank the camera back to the anchor: {}",
            state.cx
        );
    }
    #[test]
    fn fast_move_away_from_anchor_is_monotonic_and_smooth() {
        let cursor = cursor_path(0.5, 0.7, 0.9, 2.0);
        let plan = plan_with(vec![zoom(0.0, 3.0, 0.0, 0.0)], cursor);
        let mut previous = 0.5;
        let mut max_step = 0.0_f64;
        for index in 1..=1000 {
            let t = index as f64 * 0.002;
            let mut state = CameraState::default();
            camera_at(&plan, t, &mut state);
            let step = (state.cx - previous).abs();
            assert!(
                state.cx + 1e-9 >= previous,
                "camera reversed direction at t={t}: {} -> {}",
                previous,
                state.cx
            );
            if t >= 0.3 {
                assert!(
                    state.cx > 0.5,
                    "camera snapped back to the anchor at t={t}: {}",
                    state.cx
                );
            }
            max_step = max_step.max(step);
            previous = state.cx;
        }
        assert!(max_step < 0.05, "camera step too abrupt: {max_step}");
        assert!(
            previous > 0.7,
            "camera should finish following the moved pointer: {previous}"
        );
    }
    #[test]
    fn anticipation_samples_before_the_cursor_moves() {
        let cursor = cursor_path(1.0, 0.5, 0.9, 0.0);
        let plan = plan_with(vec![zoom(0.0, 3.0, 0.0, 0.0)], cursor);
        let mut state = CameraState::default();
        camera_at(&plan, 0.9, &mut state);
        assert!(
            state.cx > 0.7,
            "camera should already move toward the upcoming cursor position: {}",
            state.cx
        );
    }
    fn corner_zoom(
        start: f64,
        end: f64,
        ramp_in: f64,
        ramp_out: f64,
        ease: ZoomEase,
    ) -> ZoomSegment {
        ZoomSegment {
            id: "zoom-corner".into(),
            start,
            end,
            scale: 2.0,
            focus: ZoomFocus {
                mode: ZoomFocusMode::Fixed,
                x: 0.02,
                y: 0.02,
            },
            spotlight: None,
            ease: Some(ease),
            effect: None,
            ramp_in: Some(ramp_in),
            ramp_out: Some(ramp_out),
            clicks: Some(1),
            focus_width: Some(0.0),
            focus_height: Some(0.0),
            extra: serde_json::Map::new(),
        }
    }
    #[test]
    fn edge_zoom_returns_to_neutral_without_snap() {
        let plan = plan_with(
            vec![corner_zoom(1.0, 6.0, 1.2, 1.2, ZoomEase::Linear)],
            CursorPath::default(),
        );
        let mut state = CameraState::default();
        // Fully zoomed hold sits at the overscanned corner clamp, not the centre.
        camera_at(&plan, 2.2, &mut state);
        assert!(
            (state.scale - 2.0).abs() < 1e-9,
            "hold scale: {}",
            state.scale
        );
        assert!((state.cx - 0.16).abs() < 1e-9, "hold cx: {}", state.cx);
        assert!((state.cy - 0.16).abs() < 1e-9, "hold cy: {}", state.cy);
        // Just inside both boundaries the pose must already be the neutral wide
        // pose, so crossing `start`/`end` cannot snap or cut.
        for t in [1.0 + 1e-4, 6.0 - 1e-4] {
            camera_at(&plan, t, &mut state);
            assert!(
                (state.cx - 0.5).abs() < 0.005 && (state.cy - 0.5).abs() < 0.005,
                "near-boundary centre at {t}: ({}, {})",
                state.cx,
                state.cy
            );
            assert!(
                (state.scale - 1.0).abs() < 0.005,
                "near-boundary scale at {t}: {}",
                state.scale
            );
        }
        // Exactly at/outside the boundaries is the default pose, matching the limit.
        for t in [1.0, 6.0, 0.5, 6.5] {
            camera_at(&plan, t, &mut state);
            assert!(
                (state.cx - 0.5).abs() < 0.005
                    && (state.cy - 0.5).abs() < 0.005
                    && (state.scale - 1.0).abs() < 0.005,
                "boundary/outside pose at {t}: ({}, {}, {})",
                state.cx,
                state.cy,
                state.scale
            );
        }
    }
    #[test]
    fn edge_zoom_ramp_in_and_out_trace_the_same_path() {
        for ease in [ZoomEase::Linear, ZoomEase::Spring, ZoomEase::EaseInOut] {
            let plan = plan_with(
                vec![corner_zoom(1.0, 6.0, 1.2, 1.2, ease)],
                CursorPath::default(),
            );
            let mut in_state = CameraState::default();
            let mut out_state = CameraState::default();
            for p in [0.0, 0.25, 0.5, 0.75, 1.0] {
                camera_at(&plan, 1.0 + p * 1.2, &mut in_state);
                camera_at(&plan, 6.0 - p * 1.2, &mut out_state);
                assert!(
                    (in_state.cx - out_state.cx).abs() < 1e-9
                        && (in_state.cy - out_state.cy).abs() < 1e-9
                        && (in_state.scale - out_state.scale).abs() < 1e-9,
                    "asymmetric {ease:?} at p={p}: in ({}, {}, {}) out ({}, {}, {})",
                    in_state.cx,
                    in_state.cy,
                    in_state.scale,
                    out_state.cx,
                    out_state.cy,
                    out_state.scale
                );
            }
        }
    }
    #[test]
    fn overlapping_segments_do_not_dip_to_wide() {
        let cursor = cursor_path(0.0, 0.5, 0.5, 0.0);
        let plan = plan_with(
            vec![zoom(0.0, 2.0, 0.0, 1.0), zoom(1.0, 3.0, 1.0, 0.0)],
            cursor,
        );
        let mut state = CameraState::default();
        camera_at(&plan, 1.5, &mut state);
        assert!(
            state.scale > 1.9,
            "chained zooms should not dip to wide: {}",
            state.scale
        );
    }
    #[allow(clippy::too_many_arguments)]
    fn effect_zoom(
        id: &str,
        start: f64,
        end: f64,
        ramp_in: f64,
        ramp_out: f64,
        scale: f64,
        focus: (f64, f64),
        ease: ZoomEase,
        effect: ZoomEffect,
        spotlight: Option<ZoomSpotlight>,
    ) -> ZoomSegment {
        ZoomSegment {
            id: id.into(),
            start,
            end,
            scale,
            focus: ZoomFocus {
                mode: ZoomFocusMode::Fixed,
                x: focus.0,
                y: focus.1,
            },
            spotlight,
            ease: Some(ease),
            effect: Some(effect),
            ramp_in: Some(ramp_in),
            ramp_out: Some(ramp_out),
            clicks: Some(1),
            focus_width: Some(0.0),
            focus_height: Some(0.0),
            extra: serde_json::Map::new(),
        }
    }
    fn assert_smooth_over(plan: &ZoomPlan, from: f64, to: f64, label: &str) {
        let step = 0.001;
        let count = ((to - from) / step).round() as usize;
        let mut previous: Option<CameraState> = None;
        for index in 0..=count {
            let t = from + index as f64 * step;
            let mut state = CameraState::default();
            camera_at(plan, t, &mut state);
            if let Some(prev) = previous {
                let deltas = [
                    ("cx", (state.cx - prev.cx).abs()),
                    ("cy", (state.cy - prev.cy).abs()),
                    ("scale", (state.scale - prev.scale).abs()),
                    ("tilt_x", (state.tilt_x - prev.tilt_x).abs()),
                    ("tilt_y", (state.tilt_y - prev.tilt_y).abs()),
                    ("perspective", (state.perspective - prev.perspective).abs()),
                    (
                        "spot_intensity",
                        (state.spotlight.intensity - prev.spotlight.intensity).abs(),
                    ),
                    (
                        "spot_radius",
                        (state.spotlight.radius - prev.spotlight.radius).abs(),
                    ),
                    (
                        "spot_feather",
                        (state.spotlight.feather - prev.spotlight.feather).abs(),
                    ),
                ];
                for (name, delta) in deltas {
                    let limit = match name {
                        "cx" | "cy" | "scale" | "tilt_x" | "tilt_y" => 0.005,
                        _ => 0.01,
                    };
                    assert!(
                        delta < limit,
                        "{label}: abrupt {name} delta {delta} at t={t} (1 ms step)"
                    );
                }
            }
            previous = Some(state);
        }
    }
    #[test]
    fn chained_overlapping_zooms_are_smooth_and_do_not_dip() {
        let spot_a = ZoomSpotlight {
            enabled: true,
            dim: 0.55,
            radius: 0.55,
            feather: 0.35,
        };
        let spot_b = ZoomSpotlight {
            enabled: true,
            dim: 0.25,
            radius: 0.3,
            feather: 0.6,
        };
        for ease in [ZoomEase::Linear, ZoomEase::Spring, ZoomEase::EaseInOut] {
            for (label, s1, s2, e1, e2, sp1, sp2) in [
                (
                    "edge-to-edge",
                    2.0,
                    1.8,
                    ZoomEffect::Tilt3d,
                    ZoomEffect::Dynamic3d,
                    Some(spot_a),
                    Some(spot_b),
                ),
                (
                    "same-scale",
                    2.0,
                    2.0,
                    ZoomEffect::Float,
                    ZoomEffect::Lens,
                    Some(spot_a),
                    None,
                ),
            ] {
                // Both ramps occupy [2, 3]: a full cross-fade handoff from the
                // left-edge zoom to the right-edge zoom.
                let plan = plan_with(
                    vec![
                        effect_zoom("left", 0.0, 3.0, 1.0, 1.0, s1, (0.05, 0.05), ease, e1, sp1),
                        effect_zoom("right", 2.0, 5.0, 1.0, 1.0, s2, (0.95, 0.95), ease, e2, sp2),
                    ],
                    CursorPath::default(),
                );
                assert_smooth_over(&plan, 0.0, 5.5, &format!("{label}/{ease:?}"));
                let low = s1.min(s2);
                let mut min_scale = f64::INFINITY;
                let mut max_scale = 0.0_f64;
                for index in 0..=1000 {
                    let t = 2.0 + index as f64 * 0.001;
                    let mut state = CameraState::default();
                    camera_at(&plan, t, &mut state);
                    min_scale = min_scale.min(state.scale);
                    max_scale = max_scale.max(state.scale);
                }
                assert!(
                    min_scale >= low - 0.005,
                    "{label}/{ease:?}: chained zoom dipped below target: {min_scale}"
                );
                if (s1 - s2).abs() < 1e-9 {
                    assert!(
                        min_scale > s1 - 0.01 && max_scale < s1 + 0.02,
                        "{label}/{ease:?}: same-scale chain wobbled: {min_scale}..{max_scale}"
                    );
                }
            }
        }
    }
    #[test]
    fn partial_and_touching_zooms_stay_continuous() {
        let spot = Some(ZoomSpotlight {
            enabled: true,
            dim: 0.4,
            radius: 0.5,
            feather: 0.3,
        });
        let partial = plan_with(
            vec![
                effect_zoom(
                    "a",
                    0.0,
                    3.0,
                    1.0,
                    1.0,
                    2.0,
                    (0.05, 0.95),
                    ZoomEase::Spring,
                    ZoomEffect::Tilt3d,
                    spot,
                ),
                effect_zoom(
                    "b",
                    2.8,
                    6.0,
                    1.0,
                    1.0,
                    1.8,
                    (0.95, 0.05),
                    ZoomEase::Spring,
                    ZoomEffect::Lens,
                    None,
                ),
            ],
            CursorPath::default(),
        );
        assert_smooth_over(&partial, 0.0, 6.5, "partial-overlap");
        let touching = plan_with(
            vec![
                effect_zoom(
                    "a",
                    0.0,
                    2.5,
                    1.0,
                    1.0,
                    1.8,
                    (0.05, 0.05),
                    ZoomEase::EaseInOut,
                    ZoomEffect::Dynamic3d,
                    spot,
                ),
                effect_zoom(
                    "b",
                    2.5,
                    5.5,
                    1.0,
                    1.0,
                    2.0,
                    (0.95, 0.95),
                    ZoomEase::EaseInOut,
                    ZoomEffect::Dolly,
                    None,
                ),
            ],
            CursorPath::default(),
        );
        assert_smooth_over(&touching, 0.0, 6.0, "touching");
    }
}
