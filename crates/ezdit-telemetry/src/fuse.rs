//! Fusion of Wayland-relative pointer deltas with cursor positions detected in captured video.
use crate::screen_map::{MonitorGeometry, normalize_point};
use ezdit_core::{CursorShape, KeyModifiers, MouseButton, TelemetryEvent, TelemetryTrack};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// One absolute cursor position recovered from the captured frames.
pub struct VisionSample {
    /// Seconds from recording start.
    pub t: f64,
    /// Normalized horizontal position.
    pub x: f64,
    /// Normalized vertical position.
    pub y: f64,
    /// Detector confidence in `0..=1`.
    pub confidence: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Cursor shape reported by the detector, if any.
    pub shape: Option<CursorShape>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
/// One raw input event as delivered by the desktop hooks.
pub enum CompanionEvent {
    /// Absolute pointer position, in companion units.
    Move {
        /// Seconds from recording start.
        t: f64,
        /// Normalized horizontal position.
        x: f64,
        /// Normalized vertical position.
        y: f64,
    },
    /// Relative pointer delta, in evdev units.
    Rel {
        /// Seconds from recording start.
        t: f64,
        /// Horizontal delta.
        dx: f64,
        /// Vertical delta.
        dy: f64,
    },
    /// Mouse button pressed.
    Down {
        /// Seconds from recording start.
        t: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        /// Optional absolute horizontal position.
        x: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        /// Optional absolute vertical position.
        y: Option<f64>,
        /// Button that was pressed.
        button: MouseButton,
    },
    /// Mouse button released.
    Up {
        /// Seconds from recording start.
        t: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        /// Optional absolute horizontal position.
        x: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        /// Optional absolute vertical position.
        y: Option<f64>,
        /// Button that was pressed.
        button: MouseButton,
    },
    /// Wheel / trackpad scroll.
    Wheel {
        /// Seconds from recording start.
        t: f64,
        /// Horizontal delta.
        dx: f64,
        /// Vertical delta.
        dy: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        /// Optional absolute horizontal position.
        x: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        /// Optional absolute vertical position.
        y: Option<f64>,
    },
    /// Keyboard event.
    Key {
        /// Seconds from recording start.
        t: f64,
        /// Key label, e.g. `Enter` or `a`.
        key: String,
        /// Physical key code, e.g. `KeyA`.
        code: String,
        /// Modifier state at the time of the event.
        modifiers: KeyModifiers,
        /// `true` for press, `false` for release.
        down: bool,
    },
}
impl CompanionEvent {
    /// Returns the event time in seconds.
    pub fn time(&self) -> f64 {
        match self {
            Self::Move { t, .. }
            | Self::Rel { t, .. }
            | Self::Down { t, .. }
            | Self::Up { t, .. }
            | Self::Wheel { t, .. }
            | Self::Key { t, .. } => *t,
        }
    }
    fn absolute_point(&self, opts: &FusionOptions) -> Option<(f64, f64)> {
        let (x, y) = match self {
            Self::Move { x, y, .. } => (*x, *y),
            Self::Down { x, y, .. } | Self::Up { x, y, .. } | Self::Wheel { x, y, .. } => {
                ((*x)?, (*y)?)
            }
            Self::Rel { .. } | Self::Key { .. } => return None,
        };
        absolute_point_with(x, y, opts)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
/// Tuning for [`fuse_track`]. Fill the rest with [`Default`].
pub struct FusionOptions {
    /// Captured surface width in physical pixels.
    pub width: u32,
    /// Captured surface height in physical pixels.
    pub height: u32,
    /// Captured monitor in companion units for absolute backends.
    pub monitor: Option<MonitorGeometry>,
    /// evdev delta units to captured pixels.
    pub pointer_scale: f64,
    /// How strongly vision pulls the estimate (`0..=1`).
    pub vision_gain: f64,
    /// Vision older than this does not refine clicks, in seconds.
    pub max_vision_gap: f64,
    /// Clicks look this far before/after for a vision measurement, in seconds.
    pub click_snap_window: f64,
    /// Maximum emitted cursor move rate in Hz.
    pub move_hz: f64,
    /// Ignore vision samples below this confidence.
    pub confidence_floor: f64,
}
impl Default for FusionOptions {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            monitor: None,
            pointer_scale: 1.0,
            vision_gain: 0.45,
            max_vision_gap: 0.3,
            click_snap_window: 0.25,
            move_hz: 120.0,
            confidence_floor: 0.3,
        }
    }
}
/// Counters describing how much each source contributed to a fusion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FusionStats {
    /// Emitted move events.
    pub moves: usize,
    /// Emitted click (down/up) events.
    pub clicks: usize,
    /// Vision samples that passed the confidence floor.
    pub vision_samples: usize,
    /// Clicks refined by a vision measurement.
    pub vision_clicks: usize,
    /// Relative pointer events that were fused.
    pub relative_events: usize,
    /// Fraction of click events that had a recent vision measurement.
    pub vision_coverage: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Fused events plus fusion counters.
pub struct FusionResult {
    /// Normalized telemetry events, sorted by time.
    pub events: Vec<TelemetryEvent>,
    /// Fusion counters.
    pub stats: FusionStats,
}
fn clamp01(value: f64) -> f64 {
    value.clamp(0.0, 1.0)
}
/// Computes `absolute_point`.
pub fn absolute_point(x: f64, y: f64, options: &FusionOptions) -> Option<(f64, f64)> {
    absolute_point_with(x, y, options)
}
fn absolute_point_with(x: f64, y: f64, opts: &FusionOptions) -> Option<(f64, f64)> {
    let monitor = opts.monitor.or_else(|| {
        (opts.width > 0 && opts.height > 0).then_some(MonitorGeometry {
            x: 0.0,
            y: 0.0,
            width: f64::from(opts.width),
            height: f64::from(opts.height),
        })
    })?;
    normalize_point(x, y, &monitor).map(|point| (point.x, point.y))
}
fn nearest<T>(slice: &[T], t: f64, window: f64, time: impl Fn(&T) -> f64) -> Option<&T> {
    let index = slice.partition_point(|item| time(item) < t);
    // Earlier of the two neighbours wins ties (strict `<` in the fold).
    let before =
        (index > 0).then(|| &slice[slice.partition_point(|x| time(x) < time(&slice[index - 1]))]);
    [before, slice.get(index)]
        .into_iter()
        .flatten()
        .filter(|c| (time(c) - t).abs() <= window)
        .fold(None, |best, c| {
            if best.is_none_or(|b| (time(c) - t).abs() < (time(b) - t).abs()) {
                Some(c)
            } else {
                best
            }
        })
}
fn prev_at<T>(slice: &[T], t: f64, time: impl Fn(&T) -> f64) -> &T {
    let index = slice.partition_point(|item| time(item) <= t);
    &slice[index.saturating_sub(1)]
}
fn is_sorted_times<T>(slice: &[T], time: impl Fn(&T) -> f64) -> bool {
    slice
        .windows(2)
        .all(|pair| time(&pair[0]) <= time(&pair[1]))
}
#[derive(Clone, Copy)]
struct TimelineItem<'a> {
    t: f64,
    order: usize,
    input: Option<usize>,
    vision: Option<&'a VisionSample>,
}
fn build_timeline<'a>(
    inputs: &[CompanionEvent],
    vision: &'a [VisionSample],
) -> Vec<TimelineItem<'a>> {
    // Order only breaks time ties (inputs in order, then vision in order);
    // enumerate indices preserve that relative order.
    let mut items: Vec<TimelineItem<'a>> = inputs
        .iter()
        .enumerate()
        .filter(|&(_, input)| input.time().is_finite())
        .map(|(i, input)| TimelineItem {
            t: input.time(),
            order: i,
            input: Some(i),
            vision: None,
        })
        .collect();
    items.extend(
        vision
            .iter()
            .enumerate()
            .filter(|&(_, sample)| sample.t.is_finite())
            .map(|(i, sample)| TimelineItem {
                t: sample.t,
                order: inputs.len() + i,
                input: None,
                vision: Some(sample),
            }),
    );
    items.sort_by(|a, b| a.t.total_cmp(&b.t).then(a.order.cmp(&b.order)));
    items
}
#[derive(Default)]
struct Fuser<'a> {
    opts: FusionOptions,
    usable_vision: &'a [VisionSample],
    outputs: Vec<TelemetryEvent>,
    stats: FusionStats,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    last_t: f64,
    last_emit: f64,
    last_shape: Option<CursorShape>,
    initialized: bool,
    emitted_initial: bool,
    last_vision: Option<(f64, f64)>,
    last_pointer_t: Option<f64>,
}
impl<'a> Fuser<'a> {
    fn new(opts: FusionOptions, usable_vision: &'a [VisionSample]) -> Self {
        Self {
            opts,
            usable_vision,
            x: 0.5,
            y: 0.5,
            last_emit: f64::NEG_INFINITY,
            ..Default::default()
        }
    }
    fn emit_move(&mut self, t: f64, force: bool) {
        if !force && t - self.last_emit < 1.0 / self.opts.move_hz.max(1.0) {
            return;
        }
        let (x, y) = (clamp01(self.x), clamp01(self.y));
        self.outputs.push(TelemetryEvent::Move {
            t: t.max(0.0),
            x,
            y,
        });
        self.last_emit = t;
        self.stats.moves += 1;
    }
    fn emit_cursor(&mut self, t: f64, shape: CursorShape) {
        if self.last_shape == Some(shape) {
            return;
        }
        self.last_shape = Some(shape);
        self.outputs.push(TelemetryEvent::Cursor {
            t: t.max(0.0),
            shape,
        });
    }
    fn predict(&mut self, t: f64) {
        let dt = (t - self.last_t).clamp(0.0, 0.2);
        if dt == 0.0 {
            return;
        }
        self.x = clamp01(self.x + self.vx * dt * 0.92);
        self.y = clamp01(self.y + self.vy * dt * 0.92);
        self.vx *= 0.92;
        self.vy *= 0.92;
        self.last_t = t;
    }
    fn measure(&mut self, sample: &VisionSample, t: f64, dt: f64) {
        self.predict(t);
        let error = (sample.x - self.x, sample.y - self.y);
        // Warp resync: snap fully for a high-confidence fix that moved against the
        // previous vision fix or follows a >0.5 s pointer gap; never for a static
        // false positive while events flow normally.
        let resync = sample.confidence >= 0.8
            && error.0.hypot(error.1) > 0.02
            && (self
                .last_vision
                .is_some_and(|(lx, ly)| (sample.x - lx).hypot(sample.y - ly) > 0.005)
                || self.last_pointer_t.is_none_or(|last| t - last > 0.5));
        self.last_vision = Some((sample.x, sample.y));
        if resync {
            self.x = clamp01(sample.x);
            self.y = clamp01(sample.y);
            (self.vx, self.vy) = (0.0, 0.0);
            self.last_t = t;
            self.emit_move(t, true);
            return;
        }
        let alpha = (self.opts.vision_gain * (0.5 + 0.5 * sample.confidence)).min(0.9);
        self.x = clamp01(self.x + error.0 * alpha);
        self.y = clamp01(self.y + error.1 * alpha);
        self.vx = self.vx * 0.6 + (error.0 / dt) * 0.4 * alpha;
        self.vy = self.vy * 0.6 + (error.1 / dt) * 0.4 * alpha;
        self.last_t = t;
    }
    fn event_point(&mut self, input: &CompanionEvent, snap: bool) -> Option<(f64, f64)> {
        let (x, y) = match input {
            CompanionEvent::Down { x, y, .. }
            | CompanionEvent::Up { x, y, .. }
            | CompanionEvent::Wheel { x, y, .. } => (*x, *y),
            _ => return None,
        };
        if x.is_some() && y.is_some() {
            return input.absolute_point(&self.opts);
        }
        if snap
            && let Some(sample) = nearest(
                self.usable_vision,
                input.time(),
                self.opts.click_snap_window,
                |s| s.t,
            )
            && (input.time() - sample.t).abs() <= self.opts.max_vision_gap
        {
            let weight = (0.55 + 0.45 * sample.confidence).min(0.9);
            self.x = clamp01(self.x + (sample.x - self.x) * weight);
            self.y = clamp01(self.y + (sample.y - self.y) * weight);
            self.stats.vision_clicks += 1;
        }
        Some((self.x, self.y))
    }
    fn step(&mut self, item: &TimelineItem<'_>, inputs: &mut [CompanionEvent]) {
        let dt = (item.t - self.last_t).clamp(1e-3, 0.2);
        if !self.emitted_initial && self.initialized {
            self.emit_move(0.0, true);
            self.emitted_initial = true;
        }
        if let Some(sample) = item.vision {
            self.measure(sample, sample.t, dt);
            if let Some(shape) = sample.shape {
                self.emit_cursor(sample.t, shape);
            }
            self.emit_move(sample.t, false);
            return;
        }
        let Some(index) = item.input else { return };
        if !matches!(inputs[index], CompanionEvent::Key { .. }) {
            self.last_pointer_t = Some(inputs[index].time());
        }
        self.predict(inputs[index].time());
        // Move Key strings out of the owned input instead of cloning them.
        if let CompanionEvent::Key {
            t,
            key,
            code,
            modifiers,
            down,
        } = &mut inputs[index]
        {
            self.outputs.push(TelemetryEvent::Key {
                t: t.max(0.0),
                key: std::mem::take(key),
                code: std::mem::take(code),
                modifiers: *modifiers,
                down: *down,
            });
            return;
        }
        match &inputs[index] {
            CompanionEvent::Move { t, .. } => {
                let Some((x, y)) = inputs[index].absolute_point(&self.opts) else {
                    return;
                };
                (self.x, self.y, self.vx, self.vy) = (x, y, 0.0, 0.0);
                self.emit_move(*t, true);
            }
            CompanionEvent::Rel { t, dx, dy } => {
                self.stats.relative_events += 1;
                let dx = dx * self.opts.pointer_scale / f64::from(self.opts.width).max(1.0);
                let dy = dy * self.opts.pointer_scale / f64::from(self.opts.height).max(1.0);
                self.x = clamp01(self.x + dx);
                self.y = clamp01(self.y + dy);
                self.vx = self.vx * 0.7 + (dx / dt) * 0.3;
                self.vy = self.vy * 0.7 + (dy / dt) * 0.3;
                self.last_t = *t;
                self.emit_move(*t, false);
            }
            CompanionEvent::Down { t, .. }
            | CompanionEvent::Up { t, .. }
            | CompanionEvent::Wheel { t, .. } => {
                let is_click = !matches!(inputs[index], CompanionEvent::Wheel { .. });
                if is_click {
                    self.stats.clicks += 1;
                }
                let Some(point) = self.event_point(&inputs[index], is_click) else {
                    return;
                };
                let (x, y) = (clamp01(point.0), clamp01(point.1));
                let event = match &inputs[index] {
                    CompanionEvent::Down { button, .. } => TelemetryEvent::Down {
                        t: t.max(0.0),
                        x,
                        y,
                        button: *button,
                    },
                    CompanionEvent::Up { button, .. } => TelemetryEvent::Up {
                        t: t.max(0.0),
                        x,
                        y,
                        button: *button,
                    },
                    CompanionEvent::Wheel { dx, dy, .. } => TelemetryEvent::Wheel {
                        t: t.max(0.0),
                        x,
                        y,
                        dx: *dx,
                        dy: *dy,
                    },
                    _ => return,
                };
                self.outputs.push(event);
            }
            CompanionEvent::Key { .. } => {}
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// One absolute cursor position measured outside the raw input stream.
pub struct AbsoluteSample {
    /// Seconds from recording start.
    pub t: f64,
    /// Normalized horizontal position on the captured surface.
    pub x: f64,
    /// Normalized vertical position on the captured surface.
    pub y: f64,
    /// Measurement confidence in `0..=1`.
    pub confidence: f64,
    /// Measured cursor shape, if the source knew it.
    pub shape: Option<CursorShape>,
}
/// Re-anchors a dead-reckoned relative track onto absolute cursor measurements.
pub fn reanchor_track(track: &TelemetryTrack, samples: &[AbsoluteSample]) -> TelemetryTrack {
    let mut usable: Vec<AbsoluteSample> = samples
        .iter()
        .copied()
        .filter(|s| s.t.is_finite() && s.x.is_finite() && s.y.is_finite() && s.confidence >= 0.3)
        .collect();
    for s in &mut usable {
        s.confidence = s.confidence.clamp(0.0, 1.0);
    }
    if usable.is_empty() {
        return track.clone();
    }
    if !is_sorted_times(&usable, |s| s.t) {
        usable.sort_by(|a, b| a.t.total_cmp(&b.t));
    }
    let mut pointer: Vec<(f64, f64, f64)> = Vec::new();
    for event in &track.events {
        match event {
            TelemetryEvent::Move { t, x, y }
            | TelemetryEvent::Down { t, x, y, .. }
            | TelemetryEvent::Up { t, x, y, .. }
            | TelemetryEvent::Wheel { t, x, y, .. } => pointer.push((*t, *x, *y)),
            TelemetryEvent::Key { .. } | TelemetryEvent::Cursor { .. } => {}
        }
    }
    if pointer.is_empty() {
        return track.clone();
    }
    if !is_sorted_times(&pointer, |p| p.0) {
        pointer.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let mut offsets: Vec<(f64, f64)> = Vec::with_capacity(usable.len());
    let mut resyncs: Vec<bool> = Vec::with_capacity(usable.len());
    for (index, sample) in usable.iter().enumerate() {
        let dead = prev_at(&pointer, sample.t, |p| p.0);
        let raw = (sample.x - dead.1, sample.y - dead.2);
        let vision_motion = index
            .checked_sub(1)
            .and_then(|i| usable.get(i))
            .map_or(0.0, |p| (sample.x - p.x).hypot(sample.y - p.y));
        let gi = pointer.partition_point(|p| p.0 <= sample.t);
        let pointer_gap = if gi == 0 {
            f64::INFINITY
        } else {
            sample.t - pointer[gi - 1].0
        };
        let resync = sample.confidence >= 0.8
            && raw.0.hypot(raw.1) > 0.02
            && (vision_motion > 0.005 || pointer_gap > 0.5);
        resyncs.push(resync);
        offsets.push(match (offsets.last(), resync) {
            (Some(current), false) => {
                let gain = (0.55 + 0.45 * sample.confidence).min(0.95);
                (
                    current.0 + (raw.0 - current.0) * gain,
                    current.1 + (raw.1 - current.1) * gain,
                )
            }
            _ => raw,
        });
    }
    let offset_at = |t: f64| offsets[usable.partition_point(|s| s.t <= t).saturating_sub(1)];
    let shift = |t: f64, x: f64, y: f64| {
        let (ox, oy) = offset_at(t);
        (clamp01(x + ox), clamp01(y + oy))
    };
    let mut anchored = track.clone();
    for event in &mut anchored.events {
        match event {
            TelemetryEvent::Move { t, x, y } | TelemetryEvent::Wheel { t, x, y, .. } => {
                (*x, *y) = shift(*t, *x, *y)
            }
            TelemetryEvent::Down { t, x, y, .. } | TelemetryEvent::Up { t, x, y, .. } => {
                let shifted = shift(*t, *x, *y);
                (*x, *y) = match nearest(&usable, *t, 0.25, |s| s.t) {
                    Some(sample) => {
                        let weight = (0.55 + 0.45 * sample.confidence).min(0.95);
                        (
                            clamp01(shifted.0 + (sample.x - shifted.0) * weight),
                            clamp01(shifted.1 + (sample.y - shifted.1) * weight),
                        )
                    }
                    None => shifted,
                };
            }
            TelemetryEvent::Key { .. } | TelemetryEvent::Cursor { .. } => {}
        }
    }
    // Sorted timestamp indexes so the inserted-event checks below are binary
    // searches (log E), not an O(V*E) scan per resync / shape sample.
    let (mut moves, mut cursor_times): (Vec<(f64, f64, f64)>, Vec<f64>) = (Vec::new(), Vec::new());
    for event in &anchored.events {
        match event {
            TelemetryEvent::Move { t, x, y } => moves.push((*t, *x, *y)),
            TelemetryEvent::Cursor { t, .. } => cursor_times.push(*t),
            _ => {}
        }
    }
    if !is_sorted_times(&moves, |m| m.0) {
        moves.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    if !cursor_times.is_sorted() {
        cursor_times.sort_by(f64::total_cmp);
    }
    let mut inserted: Vec<TelemetryEvent> = Vec::new();
    for (sample, resync) in usable.iter().zip(&resyncs) {
        if !resync {
            continue;
        }
        let lo = moves.partition_point(|m| m.0 < sample.t - 1e-6);
        let there = moves[lo..]
            .iter()
            .take_while(|m| m.0 <= sample.t + 1e-6)
            .any(|m| {
                (m.0 - sample.t).abs() < 1e-6 && (m.1 - sample.x).hypot(m.2 - sample.y) < 0.005
            });
        if !there {
            inserted.push(TelemetryEvent::Move {
                t: sample.t.max(0.0),
                x: clamp01(sample.x),
                y: clamp01(sample.y),
            });
        }
    }
    let mut last_shape: Option<CursorShape> = None;
    for sample in &usable {
        let Some(shape) = sample.shape else { continue };
        if last_shape == Some(shape) {
            continue;
        }
        last_shape = Some(shape);
        let lo = cursor_times.partition_point(|&t| t <= sample.t - 0.25);
        if !cursor_times
            .get(lo)
            .is_some_and(|t| (t - sample.t).abs() < 0.25)
        {
            inserted.push(TelemetryEvent::Cursor {
                t: sample.t.max(0.0),
                shape,
            });
        }
    }
    if !inserted.is_empty() {
        anchored.events.extend(inserted);
        if !is_sorted_times(&anchored.events, TelemetryEvent::time) {
            anchored
                .events
                .sort_by(|a, b| a.time().total_cmp(&b.time()));
        }
    }
    anchored
}
/// Fuses input events and vision samples into one normalized telemetry track.
pub fn fuse_track(
    inputs: &[CompanionEvent],
    vision: &[VisionSample],
    options: FusionOptions,
) -> FusionResult {
    let mut owned = inputs.to_vec();
    fuse_track_owned(&mut owned, vision, options)
}
pub(crate) fn fuse_track_owned(
    inputs: &mut [CompanionEvent],
    vision: &[VisionSample],
    options: FusionOptions,
) -> FusionResult {
    let floor = options.confidence_floor;
    let mut usable_vision: Vec<VisionSample> = vision
        .iter()
        .copied()
        .filter(|s| s.t.is_finite() && s.x.is_finite() && s.y.is_finite() && s.confidence >= floor)
        .collect();
    if !is_sorted_times(&usable_vision, |s| s.t) {
        usable_vision.sort_by(|a, b| a.t.total_cmp(&b.t));
    }
    let timeline = build_timeline(inputs, &usable_vision);
    let mut fuser = Fuser::new(options, &usable_vision);
    fuser.stats.vision_samples = usable_vision.len();
    let mut initialized = false;
    for input in inputs.iter() {
        if let Some((x, y)) = input.absolute_point(&options) {
            (fuser.x, fuser.y) = (x, y);
            initialized = true;
            break;
        }
    }
    if !initialized && let Some(first) = usable_vision.first() {
        (fuser.x, fuser.y) = (first.x, first.y);
        initialized = true;
    }
    fuser.initialized = initialized;
    for item in &timeline {
        fuser.step(item, inputs);
    }
    if fuser.stats.clicks > 0 {
        fuser.stats.vision_coverage = fuser.stats.vision_clicks as f64 / fuser.stats.clicks as f64;
    }
    // Outputs arrive in timeline order; only sort when that invariant broke
    // (e.g. a negative-time first event vs. the emitted initial move at 0).
    if !is_sorted_times(&fuser.outputs, TelemetryEvent::time) {
        fuser.outputs.sort_by(|a, b| a.time().total_cmp(&b.time()));
    }
    FusionResult {
        events: fuser.outputs,
        stats: fuser.stats,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use ezdit_core::TelemetrySource;
    fn vs(t: f64, x: f64, y: f64, c: f64) -> VisionSample {
        VisionSample {
            t,
            x,
            y,
            confidence: c,
            shape: None,
        }
    }
    fn abs(t: f64, x: f64, y: f64, shape: Option<CursorShape>) -> AbsoluteSample {
        AbsoluteSample {
            t,
            x,
            y,
            confidence: 1.0,
            shape,
        }
    }
    fn mv(t: f64, x: f64, y: f64) -> TelemetryEvent {
        TelemetryEvent::Move { t, x, y }
    }
    fn down(t: f64, x: f64, y: f64) -> TelemetryEvent {
        TelemetryEvent::Down {
            t,
            x,
            y,
            button: MouseButton::Left,
        }
    }
    fn mk_track(events: Vec<TelemetryEvent>) -> TelemetryTrack {
        let mut t = TelemetryTrack::new(TelemetrySource::Companion, 1920, 1080);
        t.events = events;
        t
    }
    fn key_a(t: f64) -> TelemetryEvent {
        TelemetryEvent::Key {
            t,
            key: "a".to_owned(),
            code: "KeyA".to_owned(),
            modifiers: KeyModifiers::default(),
            down: true,
        }
    }
    fn move_at(events: &[TelemetryEvent], t: f64) -> Option<(f64, f64)> {
        events.iter().find_map(|e| match e {
            TelemetryEvent::Move { t: et, x, y } if (*et - t).abs() < 1e-9 => Some((*x, *y)),
            _ => None,
        })
    }
    fn fuse(inputs: &[CompanionEvent], vision: &[VisionSample]) -> FusionResult {
        fuse_track(
            inputs,
            vision,
            FusionOptions {
                width: 1280,
                height: 720,
                ..Default::default()
            },
        )
    }
    #[test]
    fn fusion_cases() {
        let o = FusionOptions::default();
        assert_eq!(o.pointer_scale, 1.0);
        assert_eq!(o.vision_gain, 0.45);
        assert_eq!(o.click_snap_window, 0.25);
        assert_eq!(o.move_hz, 120.0);
        let o = FusionOptions {
            width: 1000,
            height: 500,
            monitor: Some(MonitorGeometry {
                x: 100.0,
                y: 50.0,
                width: 1000.0,
                height: 500.0,
            }),
            ..Default::default()
        };
        assert_eq!(absolute_point(600.0, 300.0, &o), Some((0.5, 0.5)));
        assert_eq!(absolute_point(4000.0, 100.0, &o), None);
        let r = fuse(
            &[CompanionEvent::Rel {
                t: 0.01,
                dx: 6.0,
                dy: 3.0,
            }],
            &[],
        );
        assert_eq!(r.events.len(), 1);
        assert_eq!(r.stats.relative_events, 1);
        assert_eq!(r.stats.vision_samples, 0);
        let inputs = [CompanionEvent::Down {
            t: 1.0,
            x: None,
            y: None,
            button: MouseButton::Left,
        }];
        let r = fuse(&inputs, &[vs(1.01, 0.8, 0.2, 1.0)]);
        assert_eq!(r.stats.vision_clicks, 1);
        assert_eq!(r.stats.vision_coverage, 1.0);
        let down_x = r.events.iter().find_map(|e| match e {
            TelemetryEvent::Down { x, .. } => Some(*x),
            _ => None,
        });
        assert!(down_x.is_some_and(|x| x > 0.5));
        let track = mk_track(vec![
            mv(0.0, 0.5, 0.5),
            mv(0.5, 0.6, 0.5),
            down(0.5, 0.6, 0.5),
            key_a(0.6),
        ]);
        let a = reanchor_track(
            &track,
            &[abs(0.0, 0.1, 0.2, None), abs(0.5, 0.3, 0.2, None)],
        );
        let at = |i: usize| match &a.events[i] {
            TelemetryEvent::Move { x, y, .. } | TelemetryEvent::Down { x, y, .. } => (*x, *y),
            o => panic!("{o:?}"),
        };
        assert!((at(0).0 - 0.1).abs() < 1e-9 && (at(0).1 - 0.2).abs() < 1e-9);
        for i in [1, 2] {
            assert!((at(i).0 - 0.3).abs() < 0.02 && (at(i).1 - 0.2).abs() < 0.02);
        }
        assert!(matches!(&a.events[3], TelemetryEvent::Key { key, .. } if key == "a"));
        let backfilled = reanchor_track(
            &mk_track(vec![mv(0.1, 0.5, 0.5)]),
            &[abs(1.0, 0.25, 0.75, None)],
        );
        assert_eq!(move_at(&backfilled.events, 0.1), Some((0.25, 0.75)));
        use CursorShape::{Arrow, Text};
        let track = mk_track(vec![
            mv(0.1, 0.5, 0.5),
            mv(1.1, 0.5, 0.5),
            mv(2.1, 0.5, 0.5),
        ]);
        let samples = [
            abs(0.0, 0.5, 0.5, Some(Arrow)),
            abs(0.5, 0.5, 0.5, Some(Arrow)),
            abs(1.0, 0.5, 0.5, Some(Text)),
            abs(2.0, 0.5, 0.5, Some(Arrow)),
        ];
        let a = reanchor_track(&track, &samples);
        let shapes: Vec<(f64, CursorShape)> = a
            .events
            .iter()
            .filter_map(|e| match e {
                TelemetryEvent::Cursor { t, shape } => Some((*t, *shape)),
                _ => None,
            })
            .collect();
        assert_eq!(shapes, [(0.0, Arrow), (1.0, Text), (2.0, Arrow)]);
        assert!(is_sorted_times(&a.events, TelemetryEvent::time));
        let r = fuse_track(
            &[],
            &[VisionSample {
                shape: Some(CursorShape::Arrow),
                ..vs(0.0, 0.1, 0.1, 0.1)
            }],
            FusionOptions::default(),
        );
        assert!(r.events.is_empty());
        assert_eq!(r.stats.vision_samples, 0);
    }
}
