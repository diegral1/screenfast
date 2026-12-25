//! Reframing: smooth crop path for vertical/square exports, following cursor or zoom camera.
use crate::types::{
    SpringConfig, clamp, clamp01, last_index_at_or_before, lerp, positive_or, spring_state,
    spring_step,
};
use crate::{Bounds, CameraKeyframe, CameraPose, CursorOptions, CursorSample, ReframeKeyframe};
use ezdit_core::TelemetryTrack;
pub(crate) const REFRAME_STIFFNESS: f64 = 120.0;
pub(crate) const REFRAME_DAMPING: f64 = 22.0;
pub(crate) const REFRAME_MASS: f64 = 1.0;
value_struct! {
    ReframeOptions; "Tuning for [`plan_reframe`]."; default;
    #[derive(Clone, Debug, PartialEq)];
    "Target aspect ratio, width / height. Default `9 / 16`." target_aspect: f64 = 9.0 / 16.0;
    "Keyframes per second." sample_rate: f64 = 60.0;
    "Fraction of the crop kept clear around the subject." safe: f64 = 0.06;
    "Fraction of the crop the subject may roam before the crop pans." dead_zone: f64 = 0.6;
    "Spring stiffness." stiffness: f64 = REFRAME_STIFFNESS;
    "Spring damping." damping: f64 = REFRAME_DAMPING; "Spring mass." mass: f64 = REFRAME_MASS;
    "Optional zoom camera; used as the focus while zoomed." camera: Option<Vec<CameraKeyframe>> = None;
    "Explicit recording duration, seconds." end_time: Option<f64> = None;
}
/// Crop size for a target aspect, in normalized source coordinates.
pub fn reframe_size(source_width: f64, source_height: f64, target_aspect: f64) -> (f64, f64) {
    let (w, h) = (
        positive_or(source_width, 1920.0),
        positive_or(source_height, 1080.0),
    );
    let source_aspect = w / h;
    let target = if target_aspect.is_finite() {
        target_aspect.max(0.01)
    } else {
        9.0 / 16.0
    };
    if source_aspect >= target {
        (target / source_aspect, 1.0)
    } else {
        (1.0, source_aspect / target)
    }
}
fn safe_range(size: f64, safe: f64) -> (f64, f64) {
    let (min, max) = (size / 2.0 + safe * size, 1.0 - size / 2.0 - safe * size);
    if min <= max {
        (min, max)
    } else {
        (size / 2.0, 1.0 - size / 2.0)
    }
}
/// Builds the crop path. Returns one keyframe per sample from `0` to the recording duration.
pub fn plan_reframe(track: &TelemetryTrack, options: &ReframeOptions) -> Vec<ReframeKeyframe> {
    let duration = crate::track_duration(track, options.end_time);
    if duration <= 0.0 {
        return Vec::new();
    }
    let rate = clamp(options.sample_rate, 10.0, 240.0);
    let count = ((duration * rate).floor() as usize + 1).max(2);
    let dt = 1.0 / rate;
    let (w, h) = reframe_size(
        f64::from(track.width),
        f64::from(track.height),
        options.target_aspect,
    );
    let (safe_x_min, safe_x_max) = safe_range(w, clamp01(options.safe));
    let (safe_y_min, safe_y_max) = safe_range(h, clamp01(options.safe));
    let dead_x = options.dead_zone.max(0.0) * w * 0.5;
    let dead_y = options.dead_zone.max(0.0) * h * 0.5;
    let path = crate::build_cursor_path(track, &CursorOptions::default());
    let mut cursor = CursorSample::default();
    let mut zoom = CameraPose::default();
    let (mut centre_x, mut centre_y) = (spring_state(0.5), spring_state(0.5));
    let spring = SpringConfig {
        stiffness: options.stiffness,
        damping: options.damping,
        mass: options.mass,
    };
    let (mut target_x, mut target_y) = (0.5_f64, 0.5_f64);
    let nudge = |focus: f64, target: f64, dead: f64| {
        if focus > target + dead {
            focus - dead
        } else if focus < target - dead {
            focus + dead
        } else {
            target
        }
    };
    let mut frames = Vec::with_capacity(count);
    for frame in 0..count {
        let t = frame as f64 * dt;
        let (mut focus_x, mut focus_y) = (target_x, target_y);
        crate::sample_cursor(&path, t, &mut cursor);
        if cursor.visible {
            focus_x = cursor.x;
            focus_y = cursor.y;
        }
        if let Some(camera) = options.camera.as_deref() {
            crate::sample_camera_into(camera, t, &mut zoom);
            if zoom.scale > 1.02 {
                focus_x = zoom.cx;
                focus_y = zoom.cy;
            }
        }
        target_x = clamp(nudge(focus_x, target_x, dead_x), safe_x_min, safe_x_max);
        target_y = clamp(nudge(focus_y, target_y, dead_y), safe_y_min, safe_y_max);
        spring_step(&mut centre_x, target_x, dt, &spring);
        spring_step(&mut centre_y, target_y, dt, &spring);
        let cx = clamp(centre_x.value, w / 2.0, 1.0 - w / 2.0);
        let cy = clamp(centre_y.value, h / 2.0, 1.0 - h / 2.0);
        frames.push(ReframeKeyframe { t, cx, cy, w, h });
    }
    frames
}
/// Samples a crop path at any time.
pub fn sample_reframe(keyframes: &[ReframeKeyframe], t: f64) -> ReframeKeyframe {
    let Some(first) = keyframes.first() else {
        return ReframeKeyframe {
            t,
            cx: 0.5,
            cy: 0.5,
            w: 1.0,
            h: 1.0,
        };
    };
    let last = keyframes.last().unwrap_or(first);
    if t <= first.t {
        return ReframeKeyframe { t, ..*first };
    }
    if t >= last.t {
        return ReframeKeyframe { t, ..*last };
    }
    let index = last_index_at_or_before(keyframes.len(), t, |slot| keyframes[slot].t).unwrap_or(0);
    let before = &keyframes[index];
    let after = &keyframes[(index + 1).min(keyframes.len() - 1)];
    let span = after.t - before.t;
    let alpha = if span > 0.0 {
        clamp01((t - before.t) / span)
    } else {
        0.0
    };
    ReframeKeyframe {
        t,
        cx: lerp(before.cx, after.cx, alpha),
        cy: lerp(before.cy, after.cy, alpha),
        w: lerp(before.w, after.w, alpha),
        h: lerp(before.h, after.h, alpha),
    }
}
/// Crop rectangle in normalized source coordinates, ready for the compositor.
pub fn reframe_rect(keyframe: &ReframeKeyframe) -> Bounds {
    Bounds {
        x: keyframe.cx - keyframe.w / 2.0,
        y: keyframe.cy - keyframe.h / 2.0,
        w: keyframe.w,
        h: keyframe.h,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::test_support::{achk, assert_case, case, cases, sweep, telemetry, value_of};
    use serde_json::{Value, json};
    fn sweep_track() -> TelemetryTrack {
        telemetry(sweep(0.1, 0.9, 0.0, 3.0))
    }
    fn frame(t: f64, cx: f64, cy: f64, w: f64, h: f64) -> ReframeKeyframe {
        ReframeKeyframe { t, cx, cy, w, h }
    }
    #[test]
    fn golden_size_plan_and_sampling() {
        let fixture = cases("autoedit-reframe");
        let sizes = &case(&fixture, "size")["output"];
        for (args, key) in [
            ((1920.0, 1080.0, 9.0 / 16.0), "nineBySixteen"),
            ((1920.0, 1080.0, 1.0), "square"),
            ((1000.0, 1000.0, 9.0 / 16.0), "small"),
        ] {
            let (w, h) = reframe_size(args.0, args.1, args.2);
            achk! { json!({ "w": w, "h": h }), &sizes[key], key };
        }
        let expected = &case(&fixture, "plan")["output"];
        let options = ReframeOptions {
            end_time: Some(3.0),
            ..ReframeOptions::default()
        };
        let frames = plan_reframe(&sweep_track(), &options);
        let slice = |fs: &[ReframeKeyframe]| Value::Array(fs.iter().map(value_of).collect());
        achk! { value_of(&frames.len()), &expected["count"], "count" };
        achk! { slice(&frames[..3]), &expected["first"], "first" };
        let mid = frames.len() / 2;
        achk! { slice(&frames[mid..mid + 3]), &expected["middle"], "middle" };
        achk! { slice(&frames[frames.len() - 3..]), &expected["last"], "last" };
        let sampled: Vec<Value> = [0.0, 1.0, 2.0, 3.0]
            .iter()
            .map(|t| value_of(&sample_reframe(&frames, *t)))
            .collect();
        achk! { Value::Array(sampled), &expected["sampled"], "sampled" };
        achk! { value_of(&reframe_rect(&frames[0])), &expected["rect"], "rect" };
        let square_options = ReframeOptions {
            target_aspect: 1.0,
            ..options
        };
        let square = plan_reframe(&sweep_track(), &square_options);
        achk! { slice(&square[..2]), &expected["square"], "square" };
        let empty = plan_reframe(&telemetry(Vec::new()), &ReframeOptions::default());
        assert!(empty.is_empty());
        let sampled = sample_reframe(&empty, 1.0);
        assert_eq!((sampled.cx, sampled.w), (0.5, 1.0));
        let pair = [
            frame(0.0, 0.25, 0.5, 0.5, 1.0),
            frame(1.0, 0.75, 0.5, 0.5, 1.0),
        ];
        achk! { value_of(&sample_reframe(&pair, 0.25)),
        &json!({ "t": 0.25, "cx": 0.375, "cy": 0.5, "w": 0.5, "h": 1.0 }), "sample" };
        achk! { value_of(&reframe_rect(&pair[0])),
        &json!({ "x": 0.0, "y": 0.0, "w": 0.5, "h": 1.0 }), "rect" };
    }
}
