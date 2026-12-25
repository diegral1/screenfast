//! Telemetry recording: global input events, HUD rectangles and the finished track.
use crate::state::Clock;
use crate::{
    CaptureError, CaptureSurface, PipRectSample, RecorderPhase, TelemetryProvider,
    TelemetryProviderContext,
};
use ezdit_core::{TelemetryEvent, TelemetryRect, TelemetrySource, TelemetryTrack};
use ezdit_input::{InputBackend, InputEvent};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
/// Requested HUD window width.
pub const HUD_WIDTH: f64 = 184.0;
/// Requested HUD window height.
pub const HUD_HEIGHT: f64 = 44.0;
/// Collapsed HUD width.
pub const HUD_COLLAPSED_WIDTH: f64 = 288.0;
/// Collapsed HUD height.
pub const HUD_COLLAPSED_HEIGHT: f64 = 40.0;
/// Dot mode width.
pub const HUD_DOT_WIDTH: f64 = 64.0;
/// Dot mode height.
pub const HUD_DOT_HEIGHT: f64 = 64.0;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// The coordinate space of a raw HUD rectangle.
pub enum HudRectSpace {
    /// Virtual-desktop physical pixels.
    Screen,
    /// Viewport pixels.
    Viewport,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A HUD window position sample before normalisation.
pub struct HudRect {
    /// Sample time in take seconds.
    pub t: f64,
    /// Left edge in `space`.
    pub x: f64,
    /// Top edge in `space`.
    pub y: f64,
    /// Width in `space`.
    pub w: f64,
    /// Height in `space`.
    pub h: f64,
    /// Coordinate space the rect was sampled in.
    pub space: HudRectSpace,
    /// Whether the compact HUD was shown.
    pub collapsed: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
/// Origin and size of the captured surface in a rectangle's own space.
pub struct HudRectMapping {
    /// Captured surface origin on the X axis, in the rect's space.
    pub origin_x: f64,
    /// Captured surface origin on the Y axis.
    pub origin_y: f64,
    /// Surface width in the rect's space.
    pub width: f64,
    /// Surface height in the rect's space.
    pub height: f64,
}
#[derive(Clone, Debug)]
struct HudRectTracker {
    rects: Vec<HudRect>,
    last: Option<HudRect>,
    heartbeat: f64,
    min_delta: f64,
}
impl HudRectTracker {
    fn sample(&mut self, rect: HudRect) -> bool {
        let changed = self.last.is_none_or(|last| {
            last.space != rect.space
                || last.collapsed != rect.collapsed
                || [
                    (rect.x, last.x),
                    (rect.y, last.y),
                    (rect.w, last.w),
                    (rect.h, last.h),
                ]
                .iter()
                .any(|(now, before)| (now - before).abs() >= self.min_delta)
        });
        let due = self
            .last
            .is_none_or(|last| rect.t - last.t >= self.heartbeat);
        if !changed && !due {
            return false;
        }
        self.rects.push(rect);
        self.last = Some(rect);
        true
    }
    fn samples(&self) -> &[HudRect] {
        &self.rects
    }
}
impl Default for HudRectTracker {
    fn default() -> Self {
        Self {
            rects: Vec::new(),
            last: None,
            heartbeat: 1.0,
            min_delta: 2.0,
        }
    }
}
/// Bottom-right placement inside a monitor.
pub fn hud_position(width: f64, height: f64, screen: HudRectMapping, margin: f64) -> (f64, f64) {
    (
        (screen.origin_x + screen.width - width - margin).max(screen.origin_x),
        (screen.origin_y + screen.height - height - margin).max(screen.origin_y),
    )
}
pub(crate) fn is_plausible_hud_rect(width: f64, height: f64, screen: HudRectMapping) -> bool {
    if width <= 0.0 || height <= 0.0 {
        return false;
    }
    if screen.width <= 0.0 || screen.height <= 0.0 {
        return true;
    }
    !(width > screen.width * 0.6 && height > screen.height * 0.6)
}
fn normalize_hud_rects(rects: &[HudRect], mapping: HudRectMapping) -> Vec<TelemetryRect> {
    let width = mapping.width.max(1.0);
    let height = mapping.height.max(1.0);
    rects
        .iter()
        .map(|rect| TelemetryRect {
            t: rect.t,
            x: (rect.x - mapping.origin_x) / width,
            y: (rect.y - mapping.origin_y) / height,
            w: rect.w / width,
            h: rect.h / height,
        })
        .collect()
}
fn pip_rects_from_samples(rects: &[HudRect]) -> Vec<PipRectSample> {
    rects
        .iter()
        .filter(|rect| rect.space == HudRectSpace::Screen)
        .map(|rect| PipRectSample {
            t: rect.t,
            screen_x: rect.x,
            screen_y: rect.y,
            width: rect.w,
            height: rect.h,
            collapsed: rect.collapsed,
        })
        .collect()
}
const COALESCE_MAX_PX: f64 = 2.0;
const COALESCE_WINDOW_SECS: f64 = 0.05;
struct InputCollector {
    width: f64,
    height: f64,
    paused_total: f64,
    last: (f64, f64),
    last_kept_move: Option<(f64, f64, f64)>,
    pending_move: bool,
    events: Vec<TelemetryEvent>,
}
impl InputCollector {
    fn new(width: u32, height: u32) -> Self {
        Self {
            width: f64::from(width.max(1)),
            height: f64::from(height.max(1)),
            paused_total: 0.0,
            last: (0.5, 0.5),
            last_kept_move: None,
            pending_move: false,
            events: Vec::new(),
        }
    }
    fn resize(&mut self, width: u32, height: u32) {
        let new_width = f64::from(width.max(1));
        let new_height = f64::from(height.max(1));
        if new_width == self.width && new_height == self.height {
            return;
        }
        let (scale_x, scale_y) = (self.width / new_width, self.height / new_height);
        let scaled = |value: f64, scale: f64| (value * scale).clamp(0.0, 1.0);
        self.last = (scaled(self.last.0, scale_x), scaled(self.last.1, scale_y));
        self.last_kept_move = self
            .last_kept_move
            .map(|(t, x, y)| (t, scaled(x, scale_x), scaled(y, scale_y)));
        for event in &mut self.events {
            match event {
                TelemetryEvent::Move { x, y, .. }
                | TelemetryEvent::Down { x, y, .. }
                | TelemetryEvent::Up { x, y, .. }
                | TelemetryEvent::Wheel { x, y, .. } => {
                    *x = scaled(*x, scale_x);
                    *y = scaled(*y, scale_y);
                }
                TelemetryEvent::Key { .. } | TelemetryEvent::Cursor { .. } => {}
            }
        }
        self.width = new_width;
        self.height = new_height;
    }
    fn rebase(&self, t: f64) -> f64 {
        (t - self.paused_total).max(0.0)
    }
    fn push_move(&mut self, t: f64, point: (f64, f64)) {
        self.last = point;
        if let Some((kept_t, kept_x, kept_y)) = self.last_kept_move {
            let dt = t - kept_t;
            let within = (point.0 - kept_x).abs() * self.width <= COALESCE_MAX_PX
                && (point.1 - kept_y).abs() * self.height <= COALESCE_MAX_PX;
            if (0.0..=COALESCE_WINDOW_SECS).contains(&dt) && within {
                self.pending_move = true;
                return;
            }
        }
        self.record_move(t, point);
    }
    fn record_move(&mut self, t: f64, point: (f64, f64)) {
        self.events.push(TelemetryEvent::Move {
            t,
            x: point.0,
            y: point.1,
        });
        self.last_kept_move = Some((t, point.0, point.1));
        self.pending_move = false;
    }
    fn flush_move(&mut self, t: f64) {
        if self.pending_move {
            self.record_move(t, self.last);
        }
    }
    fn push(&mut self, event: InputEvent) {
        let t = self.rebase(event.time());
        match event {
            InputEvent::MoveAbs { x, y, .. } => self.push_move(
                t,
                (
                    (x / self.width).clamp(0.0, 1.0),
                    (y / self.height).clamp(0.0, 1.0),
                ),
            ),
            InputEvent::MoveRel { dx, dy, .. } => self.push_move(
                t,
                (
                    (self.last.0 + dx / self.width).clamp(0.0, 1.0),
                    (self.last.1 + dy / self.height).clamp(0.0, 1.0),
                ),
            ),
            rest => {
                self.flush_move(t);
                self.events.push(match rest {
                    InputEvent::Down { button, .. } => TelemetryEvent::Down {
                        t,
                        x: self.last.0,
                        y: self.last.1,
                        button,
                    },
                    InputEvent::Up { button, .. } => TelemetryEvent::Up {
                        t,
                        x: self.last.0,
                        y: self.last.1,
                        button,
                    },
                    InputEvent::Wheel { dx, dy, .. } => TelemetryEvent::Wheel {
                        t,
                        x: self.last.0,
                        y: self.last.1,
                        dx,
                        dy,
                    },
                    InputEvent::Key {
                        key,
                        code,
                        modifiers,
                        down,
                        ..
                    } => TelemetryEvent::Key {
                        t,
                        key,
                        code,
                        modifiers,
                        down,
                    },
                    InputEvent::Cursor { shape, .. } => TelemetryEvent::Cursor { t, shape },
                    InputEvent::MoveAbs { .. } | InputEvent::MoveRel { .. } => {
                        unreachable!("moves handled above")
                    }
                });
            }
        }
    }
}
/// A [`TelemetryProvider`] backed by the platform input hooks.
pub struct InputTelemetryProvider {
    backend: Box<dyn InputBackend>,
    clock: Arc<dyn Clock>,
    collector: Arc<Mutex<InputCollector>>,
    active: Arc<AtomicBool>,
    width: u32,
    height: u32,
    started: bool,
    paused_at: Option<f64>,
}
impl InputTelemetryProvider {
    /// Wraps a platform input backend.
    pub fn new(backend: Box<dyn InputBackend>, clock: Arc<dyn Clock>) -> Self {
        Self {
            backend,
            clock,
            collector: Arc::new(Mutex::new(InputCollector::new(1, 1))),
            active: Arc::new(AtomicBool::new(false)),
            width: 1,
            height: 1,
            started: false,
            paused_at: None,
        }
    }
}
impl TelemetryProvider for InputTelemetryProvider {
    fn start(&mut self, context: &TelemetryProviderContext) -> Result<(), CaptureError> {
        if self.started {
            return Ok(());
        }
        self.width = context.width.max(1);
        self.height = context.height.max(1);
        let mut collector = self.collector.lock().map_err(|_| {
            CaptureError::start(
                "the input recorder could not be prepared. Restart ezdit and try again.".to_owned(),
            )
        })?;
        *collector = InputCollector::new(context.width, context.height);
        self.paused_at = None;
        drop(collector);
        self.active.store(true, Ordering::SeqCst);
        let events = Arc::clone(&self.collector);
        let active = Arc::clone(&self.active);
        let sink: ezdit_input::InputSink = Box::new(move |event| {
            if active.load(Ordering::Relaxed)
                && let Ok(mut collector) = events.lock()
            {
                collector.push(event);
            }
        });
        self.backend
            .start_at(context.origin, sink)
            .map_err(|error| {
                CaptureError::permission(format!(
                    "{error} Allow input monitoring, then start the take again."
                ))
            })?;
        self.started = true;
        Ok(())
    }
    fn set_active(&mut self, active: bool) {
        let was_active = self.active.swap(active, Ordering::SeqCst);
        if was_active && !active {
            self.paused_at = Some(self.clock.now());
        } else if active
            && !was_active
            && let Some(paused_at) = self.paused_at.take()
            && let Ok(mut collector) = self.collector.lock()
        {
            collector.paused_total += (self.clock.now() - paused_at).max(0.0);
        }
    }
    fn set_surface_size(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
        if let Ok(mut collector) = self.collector.lock() {
            collector.resize(width, height);
        }
    }
    fn stop(&mut self) -> Result<Option<TelemetryTrack>, CaptureError> {
        self.active.store(false, Ordering::SeqCst);
        if !self.started {
            return Ok(None);
        }
        self.started = false;
        self.backend.stop().map_err(|error| {
            CaptureError::start(format!("input monitoring could not be stopped: {error}"))
        })?;
        let collector = std::mem::replace(
            &mut self.collector,
            Arc::new(Mutex::new(InputCollector::new(1, 1))),
        );
        let Ok(collector) = Arc::try_unwrap(collector) else {
            return Ok(None);
        };
        let mut collector = collector.into_inner().map_err(|_| {
            CaptureError::start("the recorded input events could not be read back.")
        })?;
        if collector.events.is_empty() {
            return Ok(None);
        }
        let last_t = collector.events.last().map_or(0.0, TelemetryEvent::time);
        collector.flush_move(last_t);
        collector
            .events
            .sort_by(|a, b| a.time().total_cmp(&b.time()));
        let mut track = TelemetryTrack::new(TelemetrySource::Companion, self.width, self.height);
        track.events = collector.events;
        Ok(Some(track))
    }
}
pub(crate) struct TelemetryRecorder {
    provider: Option<Box<dyn TelemetryProvider>>,
    hud: HudRectTracker,
    surface: CaptureSurface,
    width: u32,
    height: u32,
    started: bool,
    mapping: HudRectMapping,
}
impl TelemetryRecorder {
    pub(crate) fn new(
        provider: Option<Box<dyn TelemetryProvider>>,
        surface: CaptureSurface,
        width: u32,
        height: u32,
        mapping: HudRectMapping,
    ) -> Self {
        Self {
            provider,
            hud: HudRectTracker::default(),
            surface,
            width: width.max(1),
            height: height.max(1),
            started: false,
            mapping,
        }
    }
    pub(crate) fn start(
        &mut self,
        started_at: u64,
        origin: std::time::Instant,
    ) -> Result<(), CaptureError> {
        let Some(provider) = self.provider.as_mut() else {
            return Ok(());
        };
        provider.start(&TelemetryProviderContext {
            surface: self.surface,
            started_at,
            origin,
            width: self.width,
            height: self.height,
        })?;
        self.started = true;
        Ok(())
    }
    pub(crate) fn set_phase(&mut self, phase: RecorderPhase) {
        if let Some(provider) = self.provider.as_mut() {
            provider.set_active(phase == RecorderPhase::Recording);
        }
    }
    pub(crate) fn set_surface_size(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
        self.mapping.width = f64::from(self.width);
        self.mapping.height = f64::from(self.height);
        if let Some(provider) = self.provider.as_mut() {
            provider.set_surface_size(width, height);
        }
    }
    pub(crate) fn sample_hud(&mut self, rect: HudRect) -> bool {
        self.hud.sample(rect)
    }
    pub(crate) fn finish(mut self) -> TelemetryTrack {
        let mut track = match self.provider.as_mut() {
            Some(provider) if self.started => provider.stop().ok().flatten(),
            _ => None,
        }
        .unwrap_or_else(|| TelemetryTrack::new(TelemetrySource::Tab, self.width, self.height));
        let rects = normalize_hud_rects(self.hud.samples(), self.mapping);
        if !rects.is_empty() {
            track.hud_rects = Some(rects);
        }
        track
    }
    pub(crate) fn pip_rects(&self) -> Vec<PipRectSample> {
        pip_rects_from_samples(self.hud.samples())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ManualClock;
    use ezdit_core::MouseButton;
    use ezdit_input::{InputError, InputSink, PermissionKind, PermissionStatus};
    #[derive(Clone, Default)]
    struct FakeBackend(Arc<Mutex<FakeInner>>);
    #[derive(Default)]
    struct FakeInner {
        sink: Option<InputSink>,
        stopped: bool,
    }
    impl InputBackend for FakeBackend {
        fn start_at(&mut self, _: std::time::Instant, sink: InputSink) -> Result<(), InputError> {
            self.0.lock().expect("backend").sink = Some(sink);
            Ok(())
        }
        fn stop(&mut self) -> Result<(), InputError> {
            let mut inner = self.0.lock().expect("backend");
            inner.stopped = true;
            inner.sink = None;
            Ok(())
        }
        fn permissions(&self) -> Vec<(PermissionKind, PermissionStatus)> {
            vec![(PermissionKind::Accessibility, PermissionStatus::Granted)]
        }
        fn origin(&self) -> Option<std::time::Instant> {
            None
        }
    }
    fn emit(backend: &FakeBackend, event: InputEvent) {
        if let Some(sink) = backend.0.lock().expect("backend").sink.as_mut() {
            sink(event);
        }
    }
    fn mv(t: f64, x: f64, y: f64) -> InputEvent {
        InputEvent::MoveAbs { t, x, y }
    }
    fn down(t: f64) -> InputEvent {
        InputEvent::Down {
            t,
            button: MouseButton::Left,
        }
    }
    #[test]
    fn provider_and_collector_keep_take_relative_times() {
        let clock = Arc::new(ManualClock::new(10.0));
        let backend = FakeBackend::default();
        let mut provider = InputTelemetryProvider::new(Box::new(backend.clone()), clock);
        provider
            .start(&TelemetryProviderContext {
                surface: CaptureSurface::Monitor,
                started_at: 0,
                origin: std::time::Instant::now(),
                width: 1000,
                height: 500,
            })
            .expect("starts");
        emit(&backend, mv(0.5, 250.0, 500.0));
        provider.set_active(false);
        emit(&backend, down(0.8));
        provider.set_active(true);
        let track = provider.stop().expect("stop").expect("track");
        assert_eq!(track.events.len(), 1);
        assert!((track.events[0].time() - 0.5).abs() < 1e-9);
        match &track.events[0] {
            TelemetryEvent::Move { x, y, .. } => {
                assert!((x - 0.25).abs() < 1e-9 && (y - 1.0).abs() < 1e-9)
            }
            other => panic!("expected move, got {other:?}"),
        }
        assert!(backend.0.lock().expect("backend").stopped);
        let mut collector = InputCollector::new(1920, 1080);
        collector.push(mv(0.0, 480.0, 270.0));
        collector.resize(960, 540);
        match &collector.events[0] {
            TelemetryEvent::Move { x, y, .. } => {
                assert!((x - 0.5).abs() < 1e-9 && (y - 0.5).abs() < 1e-9)
            }
            other => panic!("expected move, got {other:?}"),
        }
        for index in 0..1000 {
            let x = if index % 2 == 0 { 500.0 } else { 501.0 };
            collector.push(mv(index as f64 * 0.001, x, 500.0));
        }
        assert!(collector.events.len() < 50);
        collector.push(down(1.5));
        assert!(matches!(
            collector.events.last(),
            Some(TelemetryEvent::Down { .. })
        ));
    }
}
