use ezdit_model::{AssetId, MediaKind};
pub(crate) const HOVER_DELAY: f64 = 0.25;
pub(crate) const MIN_DURATION: f64 = 3.0;
pub(crate) const MAX_DURATION: f64 = 5.0;
pub(crate) const LOOP_MARGIN: f64 = 0.05;
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PreviewWindow {
    pub(crate) start: f64,
    pub(crate) duration: f64,
}
impl PreviewWindow {
    pub(crate) fn end(self) -> f64 {
        self.start + self.duration
    }
}
pub(crate) fn is_previewable(kind: MediaKind) -> bool {
    matches!(kind, MediaKind::Video | MediaKind::Audio)
}
fn valid_duration(duration: Option<f64>) -> Option<f64> {
    duration.filter(|value| value.is_finite() && *value > 0.0)
}
fn round(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}
pub(crate) fn preview_window(
    kind: MediaKind,
    source_duration: Option<f64>,
) -> Option<PreviewWindow> {
    if !is_previewable(kind) {
        return None;
    }
    let Some(total) = valid_duration(source_duration) else {
        return Some(PreviewWindow {
            start: 0.0,
            duration: MIN_DURATION,
        });
    };
    let duration = total.min(MAX_DURATION);
    if duration <= MIN_DURATION {
        return Some(PreviewWindow {
            start: 0.0,
            duration: round(duration),
        });
    }
    let skip = if kind == MediaKind::Video {
        (total * 0.08).min(total - duration)
    } else {
        0.0
    };
    Some(PreviewWindow {
        start: round(skip.max(0.0)),
        duration: round(duration),
    })
}
pub(crate) fn preview_loop_target(current: f64, window: PreviewWindow) -> Option<f64> {
    if !current.is_finite() {
        return None;
    }
    (current >= window.end() - LOOP_MARGIN).then_some(window.start)
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum PreviewPhase {
    #[default]
    Idle,
    Armed,
    Playing,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ActivePreview {
    pub(crate) id: AssetId,
    pub(crate) kind: MediaKind,
    pub(crate) window: PreviewWindow,
    pub(crate) position: f64,
    pub(crate) muted: bool,
}
impl ActivePreview {
    pub(crate) fn progress(&self) -> f32 {
        if self.window.duration <= 0.0 {
            0.0
        } else {
            ((self.position - self.window.start) / self.window.duration).clamp(0.0, 1.0) as f32
        }
    }
    pub(crate) fn audible(&self) -> bool {
        self.kind == MediaKind::Audio && !self.muted
    }
}
#[derive(Clone, Debug, Default)]
pub(crate) struct HoverPreview {
    pub(crate) phase: PreviewPhase,
    hovered: Option<AssetId>,
    armed_at: f64,
    pub(crate) active: Option<ActivePreview>,
    pub(crate) muted: bool,
    pub(crate) error: Option<String>,
    pending: Option<(AssetId, MediaKind, f64)>,
}
impl HoverPreview {
    pub(crate) fn enter(&mut self, id: &AssetId, kind: MediaKind, duration: f64, clock: f64) {
        if !is_previewable(kind) {
            return;
        }
        if self.active.as_ref().is_some_and(|active| &active.id == id) {
            return;
        }
        self.stop();
        self.hovered = Some(id.clone());
        self.armed_at = clock;
        self.phase = PreviewPhase::Armed;
        self.error = None;
        self.pending = Some((id.clone(), kind, duration));
    }
    pub(crate) fn leave(&mut self) {
        self.stop();
    }
    pub(crate) fn tick(&mut self, clock: f64) -> bool {
        if self.phase == PreviewPhase::Armed
            && self.hovered.is_some()
            && clock >= self.armed_at + HOVER_DELAY
        {
            let Some((id, kind, duration)) = self.pending.clone() else {
                return false;
            };
            let Some(window) = preview_window(kind, Some(duration)) else {
                return false;
            };
            self.active = Some(ActivePreview {
                id,
                kind,
                window,
                position: window.start,
                muted: self.muted,
            });
            self.phase = PreviewPhase::Playing;
            return true;
        }
        false
    }
    pub(crate) fn scrub(&mut self, id: &AssetId, kind: MediaKind, duration: f64, fraction: f64) {
        let Some(window) = preview_window(kind, Some(duration)) else {
            return;
        };
        let fraction = fraction.clamp(0.0, 1.0);
        let start = ActivePreview {
            id: id.clone(),
            kind,
            window,
            position: window.start + window.duration * fraction,
            muted: kind == MediaKind::Audio || self.muted,
        };
        self.active = Some(start);
        self.phase = PreviewPhase::Playing;
        self.hovered = None;
        self.pending = None;
    }
    pub(crate) fn advance(&mut self, seconds: f64) {
        let Some(active) = self.active.as_mut() else {
            return;
        };
        active.position += seconds.max(0.0);
        if let Some(target) = preview_loop_target(active.position, active.window) {
            active.position = target;
        }
    }
    pub(crate) fn stop(&mut self) {
        self.phase = PreviewPhase::Idle;
        self.hovered = None;
        self.pending = None;
        self.active = None;
    }
    pub(crate) fn playing(&self) -> Option<&ActivePreview> {
        self.active.as_ref()
    }
}
