//! Auto-zoom: clicks cluster into [`ZoomSegment`]s plus a sampled camera track.
use crate::camera::{build_camera_keyframes, track_duration};
use crate::cursor::{CursorOptions, build_cursor_path, sample_cursor};
use crate::types::{
    Bounds, CursorPath, CursorSample, button_index, clamp, clamp01, finite_or, is_modifier_key,
    strip_by_prefixes,
};
use ezdit_core::{ClipId, CursorShape, MouseButton, TelemetryEvent, TelemetryTrack};
use ezdit_model::{
    Clip, Project, ZOOM_EDGE_OVERSCAN_DEFAULT, ZoomEase, ZoomFocus, ZoomFocusMode, ZoomSegment,
    ZoomSpotlight,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
value_struct! {
    NormRect; "A normalized rectangle in canvas fractions (`0..1` maps the full canvas).";
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Left edge." x: f64; "Top edge." y: f64; "Width." width: f64; "Height." height: f64;
}
impl Default for NormRect {
    fn default() -> Self {
        Self::FULL
    }
}
impl NormRect {
    /// The full canvas `[0, 0, 1, 1]`.
    pub const FULL: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };
    /// Maps a source-normalized point into canvas-normalized space.
    pub fn map(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.x + finite_or(x, 0.5) * self.width,
            self.y + finite_or(y, 0.5) * self.height,
        )
    }
    /// Resolves non-finite fields to the full canvas.
    pub(crate) fn resolved(self) -> Self {
        Self {
            x: finite_or(self.x, 0.0),
            y: finite_or(self.y, 0.0),
            width: finite_or(self.width, 1.0),
            height: finite_or(self.height, 1.0),
        }
    }
}
/// Pre-camera screen rect of `clip` in canvas fractions, mirroring the scene layout.
pub fn screen_rect_for_clip(
    clip: &Clip,
    canvas_w: f64,
    canvas_h: f64,
    padding: Option<f64>,
) -> NormRect {
    let cw = if canvas_w.is_finite() && canvas_w > 0.0 {
        canvas_w
    } else {
        1920.0
    };
    let ch = if canvas_h.is_finite() && canvas_h > 0.0 {
        canvas_h
    } else {
        1080.0
    };
    let t = &clip.transform;
    let transform_scale = if t.scale.is_finite() { t.scale } else { 1.0 };
    let mut width = (t.width * transform_scale).max(1.0);
    let mut height = (t.height * transform_scale).max(1.0);
    let mut x = t.x + t.width / 2.0 - width / 2.0;
    let mut y = t.y + t.height / 2.0 - height / 2.0;
    let pad = match padding {
        Some(p) if p.is_finite() => 1.0 - (clamp(p, 0.0, 100.0) / 100.0) * 0.4,
        _ => 1.0,
    };
    if pad != 1.0 {
        let (pivot_x, pivot_y) = (cw / 2.0, ch / 2.0);
        x = pivot_x + (x - pivot_x) * pad;
        y = pivot_y + (y - pivot_y) * pad;
        width *= pad;
        height *= pad;
    }
    NormRect {
        x: x / cw,
        y: y / ch,
        width: width / cw,
        height: height / ch,
    }
}
value_struct! {
    AutoZoomOptions; "Options for auto-zoom planning.\n\nScores clicks by how deliberately the cursor arrived (settled or decelerating at the press, or pausing after it) instead of requiring a long pre-click dwell, caps shot/chain spans, ramps in slowly (1.2 s) and holds long enough to read, fits zoom continuously, and allows bounded edge overscan."; default;
    #[derive(Clone, Debug, Serialize, Deserialize)]
    #[serde(default, rename_all = "camelCase")];
    "Maximum gap between clicks in one shot, seconds." cluster_gap: f64 = 3.0;
    "Fraction of the zoomed viewport reserved as breathing room." margin: f64 = 0.12;
    "Smallest automatic zoom." min_scale: f64 = 1.3;
    "Middle automatic zoom (kept for compatibility; scale fit is continuous)." mid_scale: f64 = 1.5;
    "Deepest automatic zoom." max_scale: f64 = 2.0;
    "Lead-in before the first click, seconds." lead_in: f64 = 1.2;
    "Tail after the last click, seconds." tail: f64 = 1.5;
    "Minimum full-zoom hold after the first click, seconds." min_hold: f64 = 0.8;
    "Minimum wide shot between two zooms before they merge into a pan." wide_gap: f64 = 1.5;
    "Maximum focus distance (canvas fractions) where fast clicks may share a pan or merge." far_jump_distance: f64 = 0.34;
    "Minimum time between clicks (seconds) before far-apart clicks earn distinct zooms." far_jump_min_gap: f64 = 3.5;
    "Ramp-out after the hold ends, seconds." ramp_out: f64 = 1.4;
    "Minimum clicks for a shot to be kept even with a low score." min_clicks: usize = 2;
    "Minimum click score (single or summed) for a shot to be kept." min_score: f64 = 2.5;
    "Maximum click span inside one shot, seconds." max_shot_span: f64 = 8.0;
    "Maximum click span after chaining adjacent shots, seconds." max_chain_span: f64 = 12.0;
    "Edge overscan as a fraction of the viewport; `0` matches legacy hard clamping." edge_overscan: f64 = ZOOM_EDGE_OVERSCAN_DEFAULT;
    "Pre-camera screen rect used to map source-normalized cursor points into canvas space." screen_rect: NormRect = NormRect::FULL;
    "Clicks this close to an explicit recording end are ignored." stop_guard: f64 = 0.5;
    "A press that moves farther than this is a drag, not a click." drag_distance: f64 = 0.03;
    "A press held longer than this is not a click." press_duration: f64 = 0.6;
    "Buttons that count as zoom triggers." buttons: Vec<MouseButton> = vec![MouseButton::Left, MouseButton::Right];
    "Recording duration; trailing Stop-button clicks are dropped when set." end_time: Option<f64> = None;
    "Camera keyframes per second." sample_rate: f64 = 120.0;
    "Extra keyframes before the first zoom." pre_roll: f64 = 1.0;
    "Extra keyframes after the last zoom." post_roll: f64 = 0.5;
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
/// How generated blocks treat the spotlight.
pub enum AutoZoomSpotlight {
    #[default]
    /// Keep the planner's spotlight state (disabled by default).
    Planner,
    /// Force the default spotlight on.
    Default,
    /// Force the spotlight off.
    Off,
    /// Use explicit values.
    Custom(ZoomSpotlight),
}
value_struct! {
    ApplyAutoZoomOptions; "Options for applying an auto-zoom plan to a project.";
    #[derive(Clone, Debug, Default)];
    "Spotlight handling for generated blocks." spotlight: AutoZoomSpotlight;
    "Ease override for generated blocks." ease: Option<ZoomEase>;
    "Replace this clip's previously generated blocks instead of appending." replace_existing: bool;
}
value_struct! {
    AutoZoomApplyResult; "A project with the generated blocks applied.";
    #[derive(Clone, Debug)];
    "The project with the new blocks, or the unchanged input." project: Project;
    "Number of blocks appended in this call." added: usize;
}
#[derive(Clone, Debug, PartialEq, Eq)]
/// Error returned when a requested clip does not exist.
pub enum AutoZoomError {
    /// The clip id was not found in the project.
    UnknownClip(String),
}
impl std::fmt::Display for AutoZoomError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownClip(id) => write!(
                formatter,
                "Auto-zoom: the clip \"{id}\" is not in this project. Pick another clip and try again."
            ),
        }
    }
}
impl std::error::Error for AutoZoomError {}
const DEFAULT_SPOTLIGHT: ZoomSpotlight = ZoomSpotlight {
    enabled: true,
    dim: 0.55,
    radius: 0.55,
    feather: 0.35,
};
/// Context padding added to the click bounding box before fitting the zoom scale.
const CLICK_CONTEXT_PAD: f64 = 0.05;
/// Target fraction of viewport width/height that a click cluster may occupy.
const VIEWPORT_WIDTH_FIT: f64 = 0.60;
const VIEWPORT_HEIGHT_FIT: f64 = 0.70;
/// Quantization step for auto-zoom scales.
const SCALE_STEP: f64 = 0.05;
#[derive(Clone, Copy, Debug)]
struct RawClick {
    t: f64,
    x: f64,
    y: f64,
}
#[derive(Clone, Copy, Debug)]
struct ScoredClick {
    t: f64,
    x: f64,
    y: f64,
    score: f64,
    typing_follows: bool,
}
#[derive(Clone, Debug)]
struct ClickShot {
    clicks: Vec<ScoredClick>,
    bounds: Bounds,
}
impl ClickShot {
    fn score_sum(&self) -> f64 {
        self.clicks.iter().map(|click| click.score).sum()
    }
    fn score_max(&self) -> f64 {
        self.clicks
            .iter()
            .map(|click| click.score)
            .fold(f64::NEG_INFINITY, f64::max)
    }
    fn has_typing(&self) -> bool {
        self.clicks.iter().any(|click| click.typing_follows)
    }
}
struct Draft {
    segment: ZoomSegment,
    first_t: f64,
    last_t: f64,
}
fn point_bounds(x: f64, y: f64) -> Bounds {
    Bounds {
        x,
        y,
        w: 0.0,
        h: 0.0,
    }
}
fn union_bounds(a: Bounds, b: Bounds) -> Bounds {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    let right = (a.x + a.w).max(b.x + b.w);
    let bottom = (a.y + a.h).max(b.y + b.h);
    Bounds {
        x,
        y,
        w: right - x,
        h: bottom - y,
    }
}
fn padded_bounds(bounds: Bounds) -> Bounds {
    Bounds {
        x: bounds.x - CLICK_CONTEXT_PAD,
        y: bounds.y - CLICK_CONTEXT_PAD,
        w: bounds.w + 2.0 * CLICK_CONTEXT_PAD,
        h: bounds.h + 2.0 * CLICK_CONTEXT_PAD,
    }
}
fn resolved_range(options: &AutoZoomOptions) -> (f64, f64) {
    let min_scale = clamp(finite_or(options.min_scale, 1.3), 1.0, 8.0);
    let max_scale = clamp(finite_or(options.max_scale, 2.0), min_scale, 8.0);
    (min_scale, max_scale)
}
fn fit_scale(bounds: Bounds, options: &AutoZoomOptions) -> f64 {
    let (min_scale, max_scale) = resolved_range(options);
    let padded = padded_bounds(bounds);
    let fit_width = if padded.w > 1e-9 {
        VIEWPORT_WIDTH_FIT / padded.w
    } else {
        f64::INFINITY
    };
    let fit_height = if padded.h > 1e-9 {
        VIEWPORT_HEIGHT_FIT / padded.h
    } else {
        f64::INFINITY
    };
    let raw = fit_width.min(fit_height);
    let clamped = clamp(raw, min_scale, max_scale);
    let quantized = (clamped / SCALE_STEP).round() * SCALE_STEP;
    clamp(quantized, min_scale, max_scale)
}
fn fits_at(bounds: Bounds, scale: f64) -> bool {
    let padded = padded_bounds(bounds);
    padded.w * scale <= VIEWPORT_WIDTH_FIT + 1e-9 && padded.h * scale <= VIEWPORT_HEIGHT_FIT + 1e-9
}
/// Clamps a camera centre to a rect with bounded edge overscan.
///
/// With `edge_overscan == 0` and a full rect this is exactly the legacy `[0.5/scale, 1-0.5/scale]`
/// clamp; a non-zero overscan lets the viewport pan that fraction past the screen content.
pub fn clamp_focus_to_rect(
    x: f64,
    y: f64,
    scale: f64,
    rect: NormRect,
    edge_overscan: f64,
) -> (f64, f64) {
    let scale = scale.max(1.0);
    let rect = rect.resolved();
    let overscan = clamp(finite_or(edge_overscan, 0.0), 0.0, 0.5);
    let margin = (0.5 - overscan) / scale;
    let axis = |value: f64, origin: f64, extent: f64| {
        let min = origin + margin;
        let max = origin + extent - margin;
        if min > max {
            origin + extent * 0.5
        } else {
            clamp(finite_or(value, 0.5), min, max)
        }
    };
    (axis(x, rect.x, rect.width), axis(y, rect.y, rect.height))
}
fn is_in_hud(rects: &[ezdit_core::TelemetryRect], t: f64, x: f64, y: f64) -> bool {
    // Rects are time-sorted: the active one is the last stamped at or before `t + 0.35`.
    let count = rects.partition_point(|rect| rect.t.is_finite() && rect.t <= t + 0.35);
    let Some(rect) = rects[..count].last() else {
        return false;
    };
    let padding = 0.005;
    x >= rect.x - padding
        && x <= rect.x + rect.w + padding
        && y >= rect.y - padding
        && y <= rect.y + rect.h + padding
}
fn extract_clicks(track: &TelemetryTrack, options: &AutoZoomOptions) -> Vec<RawClick> {
    let hud_rects = track.hud_rects.as_deref().unwrap_or(&[]);
    let end_time = track_duration(track, options.end_time);
    // Without an explicit duration, a trailing click is a real click, not a Stop press.
    let stop_at = options
        .end_time
        .map_or(f64::INFINITY, |_| end_time - options.stop_guard.max(0.0));
    let press_duration = options.press_duration.max(0.05);
    let drag_distance = options.drag_distance.max(0.0);
    let mut pending: [Option<RawClick>; 3] = [None; 3];
    let mut clicks = Vec::new();
    for event in &track.events {
        match event {
            TelemetryEvent::Down { t, x, y, button } => {
                if options.buttons.contains(button)
                    && t.is_finite()
                    && x.is_finite()
                    && y.is_finite()
                {
                    pending[button_index(*button)] = Some(RawClick {
                        t: *t,
                        x: *x,
                        y: *y,
                    });
                }
            }
            TelemetryEvent::Up { t, x, y, button } => {
                let Some(press) = pending[button_index(*button)].take() else {
                    continue;
                };
                let held = t - press.t;
                let moved = ((x - press.x).powi(2) + (y - press.y).powi(2)).sqrt();
                if held > press_duration
                    || moved > drag_distance
                    || press.t > stop_at
                    || is_in_hud(hud_rects, press.t, press.x, press.y)
                {
                    continue;
                }
                clicks.push(press);
            }
            _ => {}
        }
    }
    clicks.sort_by(|a, b| a.t.total_cmp(&b.t));
    clicks
}
fn key_press_times(track: &TelemetryTrack) -> Vec<f64> {
    let mut times: Vec<f64> = track
        .events
        .iter()
        .filter_map(|event| match event {
            TelemetryEvent::Key { t, key, down, .. }
                if *down && t.is_finite() && !is_modifier_key(key) =>
            {
                Some(*t)
            }
            _ => None,
        })
        .collect();
    times.sort_by(|a, b| a.total_cmp(b));
    times
}
fn wheel_times(track: &TelemetryTrack) -> Vec<f64> {
    let mut times: Vec<f64> = track
        .events
        .iter()
        .filter_map(|event| match event {
            TelemetryEvent::Wheel { t, .. } if t.is_finite() => Some(*t),
            _ => None,
        })
        .collect();
    times.sort_by(|a, b| a.total_cmp(b));
    times
}
fn count_in_window(times: &[f64], from: f64, to: f64) -> usize {
    let lo = times.partition_point(|t| *t <= from);
    let hi = times.partition_point(|t| *t <= to);
    hi.saturating_sub(lo)
}
fn cursor_covers(cursor: &CursorPath, from: f64, to: f64) -> bool {
    cursor.count() > 0 && cursor.start <= from + 1e-9 && cursor.end() + 1e-9 >= to
}
fn cursor_speed_at(cursor: &CursorPath, t: f64) -> f64 {
    let mut sample = CursorSample::default();
    sample_cursor(cursor, t, &mut sample);
    if sample.vx.is_finite() && sample.vy.is_finite() {
        sample.vx.hypot(sample.vy)
    } else {
        0.0
    }
}
fn cursor_dwell_before(cursor: &CursorPath, t: f64) -> bool {
    let from = t - 0.4;
    if !cursor_covers(cursor, from, t) {
        return false;
    }
    const STEPS: usize = 8;
    for index in 0..=STEPS {
        let sample_t = from + 0.4 * index as f64 / STEPS as f64;
        if cursor_speed_at(cursor, sample_t) >= 0.08 {
            return false;
        }
    }
    true
}
fn cursor_pathlen(cursor: &CursorPath, from: f64, to: f64, steps: usize) -> f64 {
    if !cursor_covers(cursor, from, to) {
        return 0.0;
    }
    let mut sample = CursorSample::default();
    let mut distance = 0.0;
    let mut previous: Option<(f64, f64)> = None;
    for index in 0..=steps {
        let sample_t = from + (to - from) * index as f64 / steps as f64;
        sample_cursor(cursor, sample_t, &mut sample);
        let point = (finite_or(sample.x, 0.5), finite_or(sample.y, 0.5));
        if let Some((px, py)) = previous {
            distance += (point.0 - px).hypot(point.1 - py);
        }
        previous = Some(point);
    }
    distance
}
fn cursor_distance_before(cursor: &CursorPath, t: f64) -> f64 {
    cursor_pathlen(cursor, t - 1.0, t, 30)
}
fn cursor_displacement_between(cursor: &CursorPath, from: f64, to: f64) -> f64 {
    if !cursor_covers(cursor, from, to) {
        return f64::INFINITY;
    }
    let mut a = CursorSample::default();
    let mut b = CursorSample::default();
    sample_cursor(cursor, from, &mut a);
    sample_cursor(cursor, to, &mut b);
    (finite_or(b.x, 0.5) - finite_or(a.x, 0.5)).hypot(finite_or(b.y, 0.5) - finite_or(a.y, 0.5))
}
fn score_clicks(
    clicks: &[RawClick],
    cursor: &CursorPath,
    options: &AutoZoomOptions,
    track: &TelemetryTrack,
) -> Vec<ScoredClick> {
    let rect = options.screen_rect.resolved();
    let keys = key_press_times(track);
    let wheels = wheel_times(track);
    let click_at = |index: usize| clicks.get(index).copied();
    let mut scored = Vec::with_capacity(clicks.len());
    let mut has_typing = Vec::with_capacity(clicks.len());
    let mut scores = Vec::with_capacity(clicks.len());
    for (index, click) in clicks.iter().enumerate() {
        let double_click = click_at(index.wrapping_sub(1)).is_some_and(|prev| {
            index > 0 && click.t - prev.t < 0.4 && (click.x - prev.x).hypot(click.y - prev.y) < 0.03
        }) || click_at(index + 1).is_some_and(|next| {
            next.t - click.t < 0.4 && (click.x - next.x).hypot(click.y - next.y) < 0.03
        });
        let dwell = cursor_dwell_before(cursor, click.t);
        let speed = cursor_speed_at(cursor, click.t);
        // Real demo clicks rarely dwell: the cursor decelerates into the press and is
        // nearly stopped by the time it lands. Credit that settle (or a short pause
        // just after the press) instead of only a 0.4 s pre-click dwell. Both signals
        // require cursor coverage around the click, so a bare press with no approach
        // context earns neither.
        let settled = cursor_covers(cursor, click.t - 0.25, click.t)
            && speed <= 0.35
            && (cursor_pathlen(cursor, click.t - 0.25, click.t, 15) <= 0.09
                || (speed <= 0.30
                    && cursor_displacement_between(cursor, click.t - 0.25, click.t) <= 0.02));
        let post_settled = cursor_covers(cursor, click.t - 0.1, click.t + 0.35)
            && cursor_displacement_between(cursor, click.t, click.t + 0.3) <= 0.05;
        let approach = cursor_distance_before(cursor, click.t) > 0.35;
        let typing = count_in_window(&keys, click.t, click.t + 1.5) >= 3;
        let wheel = wheels
            .iter()
            .any(|wheel_t| (wheel_t - click.t).abs() <= 1.0);
        let mut shape = CursorSample::default();
        sample_cursor(cursor, click.t, &mut shape);
        let deliberate_shape = matches!(
            shape.shape,
            CursorShape::Pointer | CursorShape::Grab | CursorShape::Text
        );
        let mut score = 1.0;
        if double_click {
            score += 2.0;
        }
        if dwell || settled {
            score += 1.5;
        }
        if post_settled {
            score += 0.5;
        }
        if deliberate_shape {
            score += 0.5;
        }
        if approach {
            score += 0.5;
        }
        if typing {
            score += 1.5;
        }
        if wheel {
            score += 0.5;
        }
        if speed > 0.9 {
            score -= 1.5;
        }
        scores.push(score);
        has_typing.push(typing);
    }
    for (index, click) in clicks.iter().enumerate() {
        let (x, y) = rect.map(click.x, click.y);
        scored.push(ScoredClick {
            t: click.t,
            x,
            y,
            score: scores.get(index).copied().unwrap_or(1.0),
            typing_follows: has_typing.get(index).copied().unwrap_or(false),
        });
    }
    scored
}
fn cluster_clicks(clicks: &[ScoredClick], options: &AutoZoomOptions) -> Vec<ClickShot> {
    let cluster_gap = finite_or(options.cluster_gap, 3.0).max(0.1);
    let max_span = finite_or(options.max_shot_span, 8.0).max(0.1);
    let (min_scale, _) = resolved_range(options);
    let mut shots: Vec<ClickShot> = Vec::new();
    for click in clicks {
        let last = shots.last();
        let gap = last
            .and_then(|shot| shot.clicks.last())
            .map_or(f64::INFINITY, |prev| click.t - prev.t);
        let span = last
            .and_then(|shot| shot.clicks.first())
            .map_or(0.0, |first| click.t - first.t);
        let union = last.map(|shot| union_bounds(shot.bounds, point_bounds(click.x, click.y)));
        if gap <= cluster_gap
            && span <= max_span + 1e-9
            && let (Some(current), Some(union)) = (shots.last_mut(), union)
            && fits_at(union, min_scale)
        {
            current.clicks.push(*click);
            current.bounds = union;
        } else {
            shots.push(ClickShot {
                clicks: vec![*click],
                bounds: point_bounds(click.x, click.y),
            });
        }
    }
    shots
}
fn keep_shot(shot: &ClickShot, options: &AutoZoomOptions) -> bool {
    let min_clicks = options.min_clicks.max(1);
    let min_score = finite_or(options.min_score, 2.5);
    shot.clicks.len() >= min_clicks
        || shot.score_max() >= min_score
        || shot.score_sum() >= min_score
        || shot.has_typing()
}
fn merge_adjacent_shots(shots: Vec<ClickShot>, options: &AutoZoomOptions) -> Vec<ClickShot> {
    let wide_gap = finite_or(options.wide_gap, 1.5).max(0.0);
    let max_chain = finite_or(options.max_chain_span, 12.0).max(0.1);
    let (min_scale, _) = resolved_range(options);
    let mut merged: Vec<ClickShot> = Vec::with_capacity(shots.len());
    for shot in shots {
        let Some(previous) = merged.last_mut() else {
            merged.push(shot);
            continue;
        };
        let previous_last = previous
            .clicks
            .last()
            .map_or(f64::NEG_INFINITY, |click| click.t);
        let next_first = shot.clicks.first().map_or(f64::INFINITY, |click| click.t);
        let gap = next_first - previous_last;
        let union = union_bounds(previous.bounds, shot.bounds);
        let chain_start = previous.clicks.first().map_or(next_first, |click| click.t);
        let chain_end = shot.clicks.last().map_or(previous_last, |click| click.t);
        if gap <= wide_gap + 1e-9
            && fits_at(union, min_scale)
            && chain_end - chain_start <= max_chain + 1e-9
        {
            previous.clicks.extend(shot.clicks);
            previous.bounds = union;
        } else {
            merged.push(shot);
        }
    }
    merged
}
fn shot_outranks(a: &ClickShot, b: &ClickShot) -> bool {
    let a_clicks = a.clicks.len();
    let b_clicks = b.clicks.len();
    if a_clicks != b_clicks {
        return a_clicks > b_clicks;
    }
    let a_score = a.score_sum();
    let b_score = b.score_sum();
    if (a_score - b_score).abs() > 1e-9 {
        return a_score > b_score;
    }
    let a_span = a
        .clicks
        .last()
        .zip(a.clicks.first())
        .map_or(0.0, |(last, first)| last.t - first.t);
    let b_span = b
        .clicks
        .last()
        .zip(b.clicks.first())
        .map_or(0.0, |(last, first)| last.t - first.t);
    if (a_span - b_span).abs() > 1e-9 {
        return a_span > b_span;
    }
    // Exact ties keep the earlier shot so a rapid alternating sequence keeps
    // its established context instead of collapsing into the final click.
    a.clicks
        .first()
        .zip(b.clicks.first())
        .is_none_or(|(first_a, first_b)| first_a.t <= first_b.t)
}

fn fast_far_jump(a: &ClickShot, b: &ClickShot, distance: f64, min_gap: f64) -> bool {
    let (Some(a_last), Some(b_first)) = (a.clicks.last(), b.clicks.first()) else {
        return false;
    };
    if b_first.t - a_last.t >= min_gap - 1e-9 {
        return false;
    }
    let (ax, ay) = weighted_centroid(&a.clicks, a.bounds);
    let (bx, by) = weighted_centroid(&b.clicks, b.bounds);
    (bx - ax).hypot(by - ay) > distance + 1e-9
}

fn prune_far_fast_jumps(shots: Vec<ClickShot>, options: &AutoZoomOptions) -> Vec<ClickShot> {
    let distance = finite_or(options.far_jump_distance, 0.34).max(0.0);
    let min_gap = finite_or(options.far_jump_min_gap, 3.5).max(0.0);
    if distance <= 0.0 && min_gap <= 0.0 {
        return shots;
    }
    let mut shots = shots;
    let mut index = 0_usize;
    while index + 1 < shots.len() {
        if !fast_far_jump(&shots[index], &shots[index + 1], distance, min_gap) {
            index += 1;
            continue;
        }
        let drop = if shot_outranks(&shots[index], &shots[index + 1]) {
            index + 1
        } else {
            index
        };
        shots.remove(drop);
        index = index.saturating_sub(1);
    }
    shots
}
fn weighted_centroid(clicks: &[ScoredClick], bounds: Bounds) -> (f64, f64) {
    let mut weight_sum = 0.0;
    let mut x_sum = 0.0;
    let mut y_sum = 0.0;
    for click in clicks {
        let weight = click.score.max(0.05);
        weight_sum += weight;
        x_sum += click.x * weight;
        y_sum += click.y * weight;
    }
    if weight_sum > 0.0 {
        (x_sum / weight_sum, y_sum / weight_sum)
    } else {
        (bounds.x + bounds.w / 2.0, bounds.y + bounds.h / 2.0)
    }
}
fn draft_from_shot(shot: &ClickShot, options: &AutoZoomOptions) -> Draft {
    // Shots always hold at least one click; the fallback only guards the empty case.
    let fallback = ScoredClick {
        t: 0.0,
        x: 0.5,
        y: 0.5,
        score: 1.0,
        typing_follows: false,
    };
    let first = shot.clicks.first().copied().unwrap_or(fallback);
    let last = shot.clicks.last().copied().unwrap_or(first);
    let scale = fit_scale(shot.bounds, options);
    let rect = options.screen_rect.resolved();
    let overscan = finite_or(options.edge_overscan, ZOOM_EDGE_OVERSCAN_DEFAULT);
    let (raw_x, raw_y) = weighted_centroid(&shot.clicks, shot.bounds);
    let (cx, cy) = clamp_focus_to_rect(raw_x, raw_y, scale, rect, overscan);
    let lead_in = finite_or(options.lead_in, 1.2).max(0.0);
    let tail = finite_or(options.tail, 1.5).max(0.05);
    let min_hold = finite_or(options.min_hold, 0.8).max(0.0);
    let ramp_out_limit = finite_or(options.ramp_out, 1.4).max(0.0);
    let start = (first.t - lead_in).max(0.0);
    let ramp_in = (first.t - start).max(0.0);
    let hold_end = (last.t + tail).max(first.t + min_hold);
    let mut end = hold_end + ramp_out_limit;
    if let Some(limit) = options.end_time.filter(|limit| limit.is_finite()) {
        end = end.min(limit.max(0.0)).max(start);
    }
    let ramp_out = (end - hold_end).clamp(0.0, ramp_out_limit);
    let segment = ZoomSegment {
        id: String::new().into(),
        start,
        end,
        scale,
        focus: ZoomFocus {
            mode: ZoomFocusMode::Auto,
            x: cx,
            y: cy,
        },
        spotlight: Some(ZoomSpotlight {
            enabled: false,
            ..DEFAULT_SPOTLIGHT
        }),
        ease: Some(ZoomEase::Spring),
        effect: None,
        ramp_in: Some(ramp_in),
        ramp_out: Some(ramp_out),
        clicks: Some(shot.clicks.len() as u32),
        focus_width: Some(shot.bounds.w),
        focus_height: Some(shot.bounds.h),
        extra: serde_json::Map::new(),
    };
    Draft {
        segment,
        first_t: first.t,
        last_t: last.t,
    }
}
fn enforce_wide_gaps(mut drafts: Vec<Draft>, wide_gap: f64, min_hold: f64) -> Vec<Draft> {
    if wide_gap <= 0.0 || drafts.len() < 2 {
        return drafts;
    }
    let mut index = 0_usize;
    while index + 1 < drafts.len() {
        let gap = drafts[index + 1].segment.start - drafts[index].segment.end;
        if gap >= wide_gap - 1e-9 {
            index += 1;
            continue;
        }
        let deficit = wide_gap - gap;
        let min_prev_end = drafts[index]
            .last_t
            .max(drafts[index].first_t + min_hold)
            .min(drafts[index].segment.end);
        // Trim only down to floors that keep the previous hold and both ramps
        // readable: never keep less than half of either (now slower) ramp. If
        // the deficit cannot be met above those floors the segments stay
        // untrimmed and blend into a pan instead of collapsing.
        let prev_ramp_floor = drafts[index].segment.ramp_out.unwrap_or(0.0).max(0.0) * 0.5;
        let prev_available = (drafts[index].segment.end - min_prev_end - prev_ramp_floor).max(0.0);
        let next_ramp_floor = drafts[index + 1].segment.ramp_in.unwrap_or(0.0).max(0.0) * 0.5;
        let next_start_ceiling = drafts[index + 1].first_t - next_ramp_floor;
        let next_available = (next_start_ceiling - drafts[index + 1].segment.start).max(0.0);
        if prev_available + next_available + 1e-9 < deficit {
            // Too close for a full wide gap: instead of leaving arbitrary partial
            // overlap (which dips toward neutral between ramps), align seg1's
            // ramp-out and seg2's ramp-in on one full cross-fade ending at seg2's
            // first click. Equal ramps with the same ease keep `w1 + w2 >= 1`
            // across the handoff, so the zoom stays full while panning smoothly.
            let prev_ramp_out = drafts[index].segment.ramp_out.unwrap_or(0.0).max(0.0);
            let next_ramp_in = drafts[index + 1].segment.ramp_in.unwrap_or(0.0).max(0.0);
            let preferred = prev_ramp_out.max(next_ramp_in);
            let next_first = drafts[index + 1].first_t;
            let max_span = (next_first - min_prev_end).max(0.0);
            let crossfade = preferred.min(max_span);
            if crossfade > 1e-9 {
                let start = next_first - crossfade;
                {
                    let previous = &mut drafts[index];
                    previous.segment.end = next_first;
                    previous.segment.ramp_out = Some(crossfade);
                }
                {
                    let next = &mut drafts[index + 1];
                    next.segment.start = start;
                    next.segment.ramp_in = Some(crossfade);
                }
            }
            index += 1;
            continue;
        }
        let trim_prev = deficit.min(prev_available);
        let trim_next = deficit - trim_prev;
        {
            let previous = &mut drafts[index];
            let new_end = previous.segment.end - trim_prev;
            let original_ramp = previous.segment.ramp_out.unwrap_or(0.0);
            let new_hold_end = (new_end - original_ramp).max(min_prev_end).min(new_end);
            previous.segment.ramp_out = Some((new_end - new_hold_end).clamp(0.0, original_ramp));
            previous.segment.end = new_end;
        }
        {
            let next = &mut drafts[index + 1];
            let new_start = next.segment.start + trim_next;
            next.segment.start = new_start;
            next.segment.ramp_in = Some((next.first_t - new_start).max(0.0));
        }
        index += 1;
    }
    drafts
}
fn build_zoom_segments_with_cursor(
    track: &TelemetryTrack,
    options: &AutoZoomOptions,
    cursor: &CursorPath,
) -> Vec<ZoomSegment> {
    let clicks = extract_clicks(track, options);
    if clicks.is_empty() {
        return Vec::new();
    }
    let scored = score_clicks(&clicks, cursor, options, track);
    let shots = cluster_clicks(&scored, options);
    let kept: Vec<ClickShot> = shots
        .into_iter()
        .filter(|shot| keep_shot(shot, options))
        .collect();
    if kept.is_empty() {
        return Vec::new();
    }
    let merged = merge_adjacent_shots(kept, options);
    let merged = prune_far_fast_jumps(merged, options);
    let drafts: Vec<Draft> = merged
        .iter()
        .map(|shot| draft_from_shot(shot, options))
        .collect();
    let gaps = finite_or(options.wide_gap, 1.5).max(0.0);
    let min_hold = finite_or(options.min_hold, 0.8).max(0.0);
    let mut drafts = enforce_wide_gaps(drafts, gaps, min_hold);
    for (index, draft) in drafts.iter_mut().enumerate() {
        draft.segment.id = format!("zoom-{index}").into();
    }
    drafts.into_iter().map(|draft| draft.segment).collect()
}
fn cursor_options(options: &AutoZoomOptions) -> CursorOptions {
    let rate = clamp(finite_or(options.sample_rate, 120.0), 24.0, 480.0);
    CursorOptions {
        sample_rate: rate.max(120.0),
        ..CursorOptions::default()
    }
}
/// Detects clicks, groups them into shots and returns editable zoom regions. No camera sampling.
pub fn build_zoom_segments(track: &TelemetryTrack, options: &AutoZoomOptions) -> Vec<ZoomSegment> {
    let cursor = build_cursor_path(track, &cursor_options(options));
    build_zoom_segments_with_cursor(track, options, &cursor)
}
/// Plans zoom blocks and a sampled camera from input telemetry.
pub fn plan_auto_zoom(track: &TelemetryTrack, options: &AutoZoomOptions) -> crate::types::ZoomPlan {
    let cursor = build_cursor_path(track, &cursor_options(options));
    let segments = build_zoom_segments_with_cursor(track, options, &cursor);
    let keyframes = build_camera_keyframes(track, &segments, options, &cursor);
    crate::types::ZoomPlan {
        default_effect: ezdit_model::ZoomEffect::Classic,
        segments,
        keyframes,
        duration: track_duration(track, options.end_time),
        cursor,
    }
}
fn block_prefix(clip_id: &ClipId) -> String {
    format!("zoom-{}-{}-", clip_id.as_str().len(), clip_id.as_str())
}
fn block_id(clip_id: &ClipId, index: usize) -> String {
    format!("{}{index}", block_prefix(clip_id))
}
fn resolve_spotlight(option: AutoZoomSpotlight) -> Option<ZoomSpotlight> {
    match option {
        AutoZoomSpotlight::Planner => None,
        AutoZoomSpotlight::Default => Some(DEFAULT_SPOTLIGHT),
        AutoZoomSpotlight::Off => Some(ZoomSpotlight {
            enabled: false,
            ..DEFAULT_SPOTLIGHT
        }),
        AutoZoomSpotlight::Custom(spotlight) => Some(ZoomSpotlight {
            enabled: spotlight.enabled,
            dim: clamp01(spotlight.dim),
            radius: clamp(spotlight.radius, 0.0, 1.0),
            feather: clamp01(spotlight.feather),
        }),
    }
}
fn same_block(a: &ZoomSegment, b: &ZoomSegment) -> bool {
    a.start == b.start
        && a.end == b.end
        && a.scale == b.scale
        && a.focus == b.focus
        && a.ease == b.ease
        && a.ramp_in == b.ramp_in
        && a.ramp_out == b.ramp_out
        && a.clicks == b.clicks
        && a.focus_width == b.focus_width
        && a.focus_height == b.focus_height
        && a.spotlight == b.spotlight
}
/// Remaps zoom blocks authored in recording time onto one timeline clip.
pub fn zoom_segments_for_clip(segments: &[ZoomSegment], clip: &Clip) -> Vec<ZoomSegment> {
    zoom_segments_for_clip_with_options(segments, clip, &ApplyAutoZoomOptions::default())
}
pub(crate) fn zoom_segments_for_clip_with_options(
    segments: &[ZoomSegment],
    clip: &Clip,
    options: &ApplyAutoZoomOptions,
) -> Vec<ZoomSegment> {
    let duration = clip.duration;
    let window_start = clip.start;
    let window_end = clip.start + duration;
    if !window_start.is_finite()
        || !duration.is_finite()
        || duration <= 0.0
        || !window_end.is_finite()
    {
        return Vec::new();
    }
    let source_in = finite_or(clip.source_in, 0.0);
    let offset = window_start - source_in;
    let spotlight = resolve_spotlight(options.spotlight);
    let mut result = Vec::with_capacity(segments.len());
    for (index, segment) in segments.iter().enumerate() {
        let start = segment.start + offset;
        let end = segment.end + offset;
        if !start.is_finite() || !end.is_finite() {
            continue;
        }
        let visible_start = start.max(window_start);
        let visible_end = end.min(window_end);
        if visible_end <= visible_start {
            continue;
        }
        // Keep the camera envelope aligned to the original click time when a clip trims into a
        // block: the visible portion of the ramp is all that remains.
        let trimmed_start = visible_start - start;
        let trimmed_end = end - visible_end;
        let ramp_in = segment.ramp_in.map(|ramp| (ramp - trimmed_start).max(0.0));
        let ramp_out = segment.ramp_out.map(|ramp| (ramp - trimmed_end).max(0.0));
        let mut block = segment.clone();
        block.id = block_id(&clip.id, index).into();
        block.start = visible_start;
        block.end = visible_end;
        block.spotlight = spotlight.or(segment.spotlight);
        block.ease = Some(options.ease.or(segment.ease).unwrap_or(ZoomEase::Spring));
        block.ramp_in = ramp_in;
        block.ramp_out = ramp_out;
        result.push(block);
    }
    result.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.end.total_cmp(&b.end)));
    result
}
/// Generates auto-zoom for one clip; existing equal blocks are not added twice.
pub fn apply_auto_zoom_with_options(
    project: &Project,
    clip_id: &ClipId,
    plan: &crate::types::ZoomPlan,
    options: &ApplyAutoZoomOptions,
) -> Result<AutoZoomApplyResult, AutoZoomError> {
    let clip = project
        .find_clip(clip_id)
        .ok_or_else(|| AutoZoomError::UnknownClip(clip_id.as_str().to_owned()))?;
    let generated = zoom_segments_for_clip_with_options(&plan.segments, clip, options);
    let mut kept = project.zooms.clone().unwrap_or_default();
    let removed = options.replace_existing && {
        let prefix = block_prefix(clip_id);
        strip_by_prefixes(&mut kept, &[prefix.as_str()], |block| block.id.as_str()) > 0
    };
    let mut taken: HashSet<String> = kept.iter().map(|block| block.id.to_string()).collect();
    // Dedupe by binary search over kept indices sorted by start (`same_block` needs equal starts).
    let mut by_start: Vec<usize> = (0..kept.len()).collect();
    by_start.sort_by(|&a, &b| kept[a].start.total_cmp(&kept[b].start));
    let mut added = 0_usize;
    for segment in generated {
        let lo = by_start.partition_point(|&index| kept[index].start < segment.start);
        let hi = by_start.partition_point(|&index| kept[index].start <= segment.start);
        if by_start[lo..hi]
            .iter()
            .any(|&index| same_block(&kept[index], &segment))
        {
            continue;
        }
        let mut id = segment.id.to_string();
        if taken.contains(&id) {
            let base = id.clone();
            let mut suffix = 1_u32;
            while taken.contains(&id) {
                suffix += 1;
                id = format!("{base}-{suffix}");
            }
        }
        taken.insert(id.clone());
        let insert_at = by_start.partition_point(|&index| kept[index].start <= segment.start);
        let mut block = segment;
        block.id = id.into();
        kept.push(block);
        by_start.insert(insert_at, kept.len() - 1);
        added += 1;
    }
    if added == 0 && !removed {
        return Ok(AutoZoomApplyResult {
            project: project.clone(),
            added: 0,
        });
    }
    kept.sort_by(|a, b| a.start.total_cmp(&b.start));
    Ok(AutoZoomApplyResult {
        project: Project {
            zooms: Some(kept),
            ..project.clone()
        },
        added,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::test_support::{
        achk, assert_case, case, cases, click, clip_with_window, key_event, move_event, press,
        screen_track, telemetry, value_of,
    };
    use ezdit_core::MouseButton;
    use serde_json::{Value, json};
    fn plan_summary(plan: &crate::types::ZoomPlan, keyframes: bool) -> Value {
        if !keyframes {
            return json!({
                "segments": value_of(&plan.segments),
                "keyframes": value_of(&plan.keyframes),
                "duration": plan.duration,
            });
        }
        let count = plan.keyframes.len();
        let first = plan.keyframes.iter().take(5).copied().collect::<Vec<_>>();
        let last = plan
            .keyframes
            .iter()
            .skip(count.saturating_sub(5))
            .copied()
            .collect::<Vec<_>>();
        json!({
            "duration": plan.duration,
            "segments": value_of(&plan.segments),
            "keyframeCount": count,
            "firstKeyframes": value_of(&first),
            "lastKeyframes": value_of(&last),
        })
    }
    #[test]
    fn golden_auto_zoom() {
        let fixture = cases("autoedit-autoZoom");
        let check =
            |actual: &Value, name: &str| achk! { actual, &case(&fixture, name)["output"], name };
        let track = double_click_track(2.0, 0.5, 0.5);
        let reference_options = AutoZoomOptions {
            min_scale: 1.25,
            mid_scale: 1.5,
            max_scale: 1.8,
            ..AutoZoomOptions::default()
        };
        let plan = plan_auto_zoom(&track, &reference_options);
        check(&plan_summary(&plan, true), "planAutoZoom");
        let custom_options = AutoZoomOptions {
            lead_in: 0.5,
            tail: 2.0,
            ..reference_options.clone()
        };
        let custom = plan_auto_zoom(&double_click_track(4.0, 0.5, 0.5), &custom_options);
        let mut far_events = click(2.0, 0.3, 0.4);
        far_events.extend(click(2.2, 0.3, 0.4));
        far_events.extend(click(12.0, 0.7, 0.6));
        far_events.extend(click(12.2, 0.7, 0.6));
        let far_options = AutoZoomOptions {
            end_time: Some(20.0),
            ..reference_options.clone()
        };
        let far_apart = plan_auto_zoom(&telemetry(far_events), &far_options);
        let empty = plan_auto_zoom(&telemetry(Vec::<TelemetryEvent>::new()), &reference_options);
        check(
            &json!({
                "customSegments": value_of(&custom.segments),
                "farApartSegments": value_of(&far_apart.segments),
                "empty": plan_summary(&empty, false),
            }),
            "options",
        );
        let times = [0.0, 1.0, 2.0, 3.0, 4.0];
        let states: Vec<Value> = times
            .iter()
            .map(|&time| {
                let mut state = crate::types::CameraState::default();
                crate::camera_at(&plan, time, &mut state);
                value_of(&state)
            })
            .collect();
        let sweep_track = telemetry(crate::types::test_support::sweep(0.1, 0.9, 0.0, 3.0));
        check(
            &json!({
                "camera": states,
                "sampled": times.iter().map(|t| value_of(&crate::sample_camera_at(&plan.keyframes, *t))).collect::<Vec<_>>(),
                "keyframes": value_of(&plan.keyframes),
                "durations": [track_duration(&track, None), track_duration(&sweep_track, None)],
            }),
            "cameraAt",
        );
        let clip = clip_with_window(0.0, 0.0, 27.0);
        let segments_for_clip = zoom_segments_for_clip(&plan.segments, &clip);
        let mut project = Project::blank("project".into(), "Project");
        project.tracks.push(screen_track(clip));
        let applied = apply_auto_zoom_with_options(
            &project,
            &ClipId::from("clip-screen"),
            &plan,
            &ApplyAutoZoomOptions::default(),
        );
        let expected = &case(&fixture, "applyToProject")["output"];
        achk! { value_of(&segments_for_clip), &expected["segmentsForClip"], "segmentsForClip" };
        let applied = applied.unwrap_or(AutoZoomApplyResult {
            project: project.clone(),
            added: 0,
        });
        let applied_json = json!({
            "zooms": value_of(&applied.project.zooms),
            "added": applied.added,
        });
        println!(
            "@@@CASE applied\n{}",
            serde_json::to_string_pretty(&applied_json).unwrap_or_default()
        );
        achk! { applied_json, &json!({
            "zooms": expected["applied"]["project"]["zooms"].clone(),
            "added": expected["applied"]["added"].clone(),
        }), "applied" };
    }
    #[test]
    fn stray_click_is_rejected() {
        let track = telemetry(click(2.0, 0.5, 0.5));
        let plan = plan_auto_zoom(&track, &AutoZoomOptions::default());
        assert!(plan.segments.is_empty());
    }
    #[test]
    fn double_click_is_kept() {
        let mut events = click(2.0, 0.5, 0.5);
        events.extend(click(2.25, 0.502, 0.5));
        let plan = plan_auto_zoom(&telemetry(events), &AutoZoomOptions::default());
        assert_eq!(plan.segments.len(), 1);
        let segment = &plan.segments[0];
        assert_eq!(segment.clicks, Some(2));
        assert!((segment.scale - 2.0).abs() < 1e-9);
    }
    #[test]
    fn dwell_click_is_kept() {
        let mut events = vec![
            move_event(0.0, 0.1, 0.5),
            move_event(1.0, 0.1, 0.5),
            move_event(1.3, 0.5, 0.5),
        ];
        events.extend(click(2.0, 0.5, 0.5));
        let plan = plan_auto_zoom(&telemetry(events), &AutoZoomOptions::default());
        assert_eq!(plan.segments.len(), 1);
        assert!(plan.segments[0].clicks.unwrap_or(0) >= 1);
    }
    #[test]
    fn move_and_click_without_a_long_dwell_is_kept() {
        // The cursor arrives and decelerates into the press, then rests: no 0.4 s
        // pre-click dwell, but a deliberate single click still earns a zoom.
        let mut events = vec![
            move_event(0.0, 0.1, 0.5),
            move_event(1.2, 0.42, 0.5),
            move_event(1.75, 0.5, 0.5),
        ];
        events.extend(click(2.0, 0.5, 0.5));
        events.push(move_event(2.8, 0.5, 0.5));
        let plan = plan_auto_zoom(&telemetry(events), &AutoZoomOptions::default());
        assert_eq!(plan.segments.len(), 1);
        assert_eq!(plan.segments[0].clicks, Some(1));
    }
    #[test]
    fn fly_by_click_is_rejected() {
        // A press mid-sweep, with the cursor still travelling through the point,
        // is a passing click, not a zoom trigger.
        let mut events: Vec<TelemetryEvent> = (0..=20)
            .map(|index| move_event(1.0 + index as f64 * 0.05, 0.1 + index as f64 * 0.04, 0.5))
            .collect();
        events.extend(click(1.5, 0.5, 0.5));
        let plan = plan_auto_zoom(&telemetry(events), &AutoZoomOptions::default());
        assert!(plan.segments.is_empty());
    }
    #[test]
    fn drag_press_is_rejected() {
        let events = vec![
            move_event(0.0, 0.1, 0.5),
            move_event(1.2, 0.42, 0.5),
            move_event(1.75, 0.5, 0.5),
            press(2.0, 0.5, 0.5, MouseButton::Left, true),
            press(2.08, 0.58, 0.5, MouseButton::Left, false),
            move_event(2.8, 0.58, 0.5),
        ];
        let plan = plan_auto_zoom(&telemetry(events), &AutoZoomOptions::default());
        assert!(plan.segments.is_empty());
    }
    fn deliberate_click(t: f64, x: f64, y: f64) -> Vec<TelemetryEvent> {
        let mut events = vec![
            move_event((t - 0.7).max(0.0), (x - 0.05).clamp(0.0, 1.0), y),
            move_event((t - 0.05).max(0.0), x, y),
        ];
        events.extend(click(t, x, y));
        events.push(move_event(t + 0.6, x, y));
        events
    }
    #[test]
    fn close_shots_are_not_dropped_for_the_wide_gap() {
        // Three deliberate clicks 1.4 s apart at nearby points cluster into one
        // shot; the planner keeps all three clicks instead of dropping any for
        // the wide gap.
        let mut events = Vec::new();
        for &(t, y) in &[(2.0, 0.45), (3.4, 0.5), (4.8, 0.55)] {
            events.extend(deliberate_click(t, 0.5, y));
        }
        let plan = plan_auto_zoom(&telemetry(events), &AutoZoomOptions::default());
        assert_eq!(plan.segments.len(), 1);
        let clicks: u32 = plan.segments.iter().map(|s| s.clicks.unwrap_or(0)).sum();
        assert_eq!(clicks, 3);
    }
    #[test]
    fn fast_far_clicks_keep_only_the_winner() {
        // Top-left then bottom-right 1.5 s later: too fast and far apart, so
        // only the later/tied shot survives instead of whipping across the screen.
        let mut events = deliberate_click(2.0, 0.1, 0.1);
        events.extend(deliberate_click(3.5, 0.9, 0.9));
        let plan = plan_auto_zoom(&telemetry(events), &AutoZoomOptions::default());
        assert_eq!(plan.segments.len(), 1);
        let segment = &plan.segments[0];
        assert!(
            segment.focus.x > 0.5 && segment.focus.y > 0.5,
            "later corner should win the tie: {:?}",
            segment.focus
        );
        // A multi-click cluster outranks a faster single click even when it is
        // the earlier, far-away shot.
        let mut multi = deliberate_click(2.0, 0.1, 0.1);
        multi.extend(click(2.15, 0.1, 0.1));
        multi.extend(deliberate_click(3.5, 0.9, 0.9));
        let plan = plan_auto_zoom(&telemetry(multi), &AutoZoomOptions::default());
        assert_eq!(plan.segments.len(), 1);
        let segment = &plan.segments[0];
        assert_eq!(segment.clicks, Some(2));
        assert!(
            segment.focus.x < 0.5 && segment.focus.y < 0.5,
            "multi-click cluster should win: {:?}",
            segment.focus
        );
    }
    #[test]
    fn slow_far_clicks_keep_both_zooms() {
        // Opposite corners 5.5 s apart leave time to hold, zoom out and breathe:
        // both deliberate clicks earn clean zooms.
        let mut events = deliberate_click(2.0, 0.1, 0.1);
        events.extend(deliberate_click(7.5, 0.9, 0.9));
        let plan = plan_auto_zoom(&telemetry(events), &AutoZoomOptions::default());
        assert_eq!(plan.segments.len(), 2);
        assert!(plan.segments[0].focus.x < 0.5 && plan.segments[0].focus.y < 0.5);
        assert!(plan.segments[1].focus.x > 0.5 && plan.segments[1].focus.y > 0.5);
    }
    #[test]
    fn fast_nearby_clicks_merge_without_dropping() {
        // Nearby corners 1.5 s apart belong to one region and merge cleanly.
        let mut events = deliberate_click(2.0, 0.4, 0.4);
        events.extend(deliberate_click(3.5, 0.55, 0.45));
        let plan = plan_auto_zoom(&telemetry(events), &AutoZoomOptions::default());
        assert_eq!(plan.segments.len(), 1);
        let segment = &plan.segments[0];
        assert_eq!(segment.clicks, Some(2));
        assert!(
            (segment.focus.x - 0.475).abs() < 0.1 && (segment.focus.y - 0.425).abs() < 0.1,
            "merged focus should sit between the two clicks: {:?}",
            segment.focus
        );
    }
    #[test]
    fn close_pan_shots_crossfade_without_dipping() {
        // Two clicks just under the spacing needed for a full 1.5 s wide gap:
        // the segments must share one aligned full cross-fade ramp instead of
        // leaving partial overlap that dips the camera toward wide.
        let mut events = Vec::new();
        for &(t, y) in &[(2.0, 0.05), (5.5, 0.95)] {
            events.push(move_event(t - 0.7, 0.5, y));
            events.push(move_event(t - 0.05, 0.5, y));
            events.extend(click(t, 0.5, y));
            events.push(move_event(t + 0.6, 0.5, y));
        }
        let plan = plan_auto_zoom(&telemetry(events), &AutoZoomOptions::default());
        assert_eq!(plan.segments.len(), 2);
        let first = &plan.segments[0];
        let second = &plan.segments[1];
        let first_ramp_out = first.ramp_out.unwrap_or(0.0);
        let second_ramp_in = second.ramp_in.unwrap_or(0.0);
        assert!(
            (first_ramp_out - second_ramp_in).abs() < 1e-6,
            "pan ramps must be equal: {first_ramp_out} vs {second_ramp_in}"
        );
        assert!(
            ((first.end - first_ramp_out) - second.start).abs() < 1e-6,
            "pan ramps must share one cross-fade window: first ends {}, second starts {} with ramps {first_ramp_out}/{second_ramp_in}",
            first.end,
            second.start
        );
        let min_scale = first.scale.min(second.scale);
        let steps = 4000;
        for index in 0..=steps {
            let t = 2.0 + (5.5 - 2.0) * index as f64 / steps as f64;
            let mut state = crate::types::CameraState::default();
            crate::camera_at(&plan, t, &mut state);
            assert!(
                state.scale >= min_scale - 0.005,
                "pan dipped toward wide at t={t}: {}",
                state.scale
            );
        }
    }
    #[test]
    fn typing_burst_after_click_is_kept() {
        let mut events = click(2.0, 0.5, 0.5);
        for (index, letter) in ["a", "b", "c"].iter().enumerate() {
            events.push(key_event(
                2.2 + index as f64 * 0.15,
                letter,
                &format!("Key{}", letter.to_uppercase()),
            ));
        }
        let plan = plan_auto_zoom(&telemetry(events), &AutoZoomOptions::default());
        assert_eq!(plan.segments.len(), 1);
    }
    fn repeated_click_track(count: usize, gap: f64, positions: &[(f64, f64)]) -> TelemetryTrack {
        let mut events = Vec::new();
        for index in 0..count {
            let (x, y) = positions[index % positions.len()];
            events.extend(click(index as f64 * gap, x, y));
        }
        telemetry(events)
    }
    fn double_click_track(t: f64, x: f64, y: f64) -> TelemetryTrack {
        let mut events = click(t, x, y);
        events.extend(click(t + 0.2, x, y));
        telemetry(events)
    }
    #[test]
    fn shot_span_caps_minute_long_chains() {
        let track = repeated_click_track(25, 2.5, &[(0.5, 0.5)]);
        let options = AutoZoomOptions::default();
        let plan = plan_auto_zoom(&track, &options);
        assert!(!plan.segments.is_empty());
        for segment in &plan.segments {
            let first_click = segment.start + segment.ramp_in.unwrap_or(0.0);
            let last_click = segment.end.min(first_click + 1.0).max(first_click);
            let _ = last_click;
            let span = segment.end - segment.start;
            assert!(
                span <= 1.2 + 8.0 + 1.5 + 1.4 + 1e-9,
                "segment span {span} exceeds the bounded tail"
            );
            let clicks = segment.clicks.unwrap_or(0);
            assert!(clicks <= 4, "too many clicks in one shot: {clicks}");
        }
    }
    #[test]
    fn alternating_corners_do_not_chain() {
        let track = repeated_click_track(13, 2.5, &[(0.1, 0.1), (0.9, 0.9)]);
        let plan = plan_auto_zoom(&track, &AutoZoomOptions::default());
        assert!(plan.segments.len() >= 2);
        for segment in &plan.segments {
            let clicks = segment.clicks.unwrap_or(0);
            assert!(clicks <= 4);
            assert!(segment.end - segment.start < 10.0);
        }
        let first = &plan.segments[0];
        let last = &plan.segments[plan.segments.len() - 1];
        assert!(last.start - first.start > 8.0);
    }
    #[test]
    fn camera_holds_zoom_after_click() {
        let track = double_click_track(2.0, 0.5, 0.5);
        let plan = plan_auto_zoom(&track, &AutoZoomOptions::default());
        let mut state = crate::CameraState::default();
        crate::camera_at(&plan, 2.0, &mut state);
        assert!(state.scale > 1.5, "click frame should be fully zoomed");
        crate::camera_at(&plan, 2.8, &mut state);
        assert!(state.scale > 1.5, "holds for min_hold after the click");
        crate::camera_at(&plan, 3.4, &mut state);
        assert!(state.scale > 1.5, "holds for tail after the click");
    }
    #[test]
    fn overscan_and_legacy_clamping() {
        let legacy = clamp_focus_to_rect(0.0, 1.0, 2.0, NormRect::FULL, 0.0);
        assert!((legacy.0 - 0.25).abs() < 1e-9);
        assert!((legacy.1 - 0.75).abs() < 1e-9);
        let screen = NormRect {
            x: 0.1,
            y: 0.1,
            width: 0.8,
            height: 0.8,
        };
        let clamped = clamp_focus_to_rect(0.0, 0.0, 2.0, screen, 0.18);
        assert!((clamped.0 - 0.26).abs() < 1e-9);
        assert!((clamped.1 - 0.26).abs() < 1e-9);
        let centered = clamp_focus_to_rect(0.0, 0.0, 1.0, screen, 0.0);
        assert!((centered.0 - 0.5).abs() < 1e-9);
        assert!((centered.1 - 0.5).abs() < 1e-9);
    }
    #[test]
    fn screen_rect_mirrors_layout_padding() {
        let mut clip = clip_with_window(0.0, 0.0, 10.0);
        clip.transform = ezdit_model::Transform {
            x: 120.0,
            y: 80.0,
            width: 1680.0,
            height: 920.0,
            scale: 1.0,
            ..ezdit_model::Transform::default()
        };
        let rect = screen_rect_for_clip(&clip, 1920.0, 1080.0, None);
        assert!((rect.x - 0.0625).abs() < 1e-9);
        assert!((rect.width - 0.875).abs() < 1e-9);
        let padded = screen_rect_for_clip(&clip, 1920.0, 1080.0, Some(50.0));
        assert!((padded.width - rect.width * 0.8).abs() < 1e-9);
        let (x, y) = NormRect::FULL.map(0.25, 0.75);
        assert!((x - 0.25).abs() < 1e-9 && (y - 0.75).abs() < 1e-9);
        let (x, y) = rect.map(0.0, 0.0);
        assert!((x - rect.x).abs() < 1e-9 && (y - rect.y).abs() < 1e-9);
    }
}
