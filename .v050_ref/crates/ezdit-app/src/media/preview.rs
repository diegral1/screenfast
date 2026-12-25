//! Hover and scrub previews for media cards.
//!
//! A card previews a short, looping window of its source instead of playing the whole take, so
//! hovering never decodes more than a few seconds. Video starts slightly past the first frame;
//! audio starts at the beginning, where a voiceover announces itself. The panel owns one
//! [`HoverPreview`], so entering another card stops the previous one immediately.

use ezdit_model::{AssetId, MediaKind};

/// Hover/focus dwell before a preview starts, in seconds.
pub const HOVER_DELAY: f64 = 0.25;

/// Preferred preview length when the source is long enough.
pub const MIN_DURATION: f64 = 3.0;

/// Longest preview window.
pub const MAX_DURATION: f64 = 5.0;

/// Preview level, well under the editor's own audio.
pub const VOLUME: f32 = 0.35;

/// Loop just before the window end so a decoded frame never lands past it.
pub const LOOP_MARGIN: f64 = 0.05;

/// The source window a card loops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewWindow {
    /// Source time where the preview starts, in seconds.
    pub start: f64,
    /// Loop length in seconds, never longer than the source.
    pub duration: f64,
}

impl PreviewWindow {
    /// The source time where the loop ends.
    #[must_use]
    pub fn end(self) -> f64 {
        self.start + self.duration
    }
}

/// Images have no time dimension; video and audio can both preview.
#[must_use]
pub fn is_previewable(kind: MediaKind) -> bool {
    matches!(kind, MediaKind::Video | MediaKind::Audio)
}

fn valid_duration(duration: Option<f64>) -> Option<f64> {
    duration.filter(|value| value.is_finite() && *value > 0.0)
}

fn round(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// Picks the source window for a preview.
///
/// Video skips the first few percent; audio starts at zero. Unknown durations fall back to a
/// three second window from the start, which the decoder can still seek and loop safely.
#[must_use]
pub fn preview_window(kind: MediaKind, source_duration: Option<f64>) -> Option<PreviewWindow> {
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

/// Where the playhead jumps back to, or `None` while it is still inside the window.
#[must_use]
pub fn preview_loop_target(current: f64, window: PreviewWindow) -> Option<f64> {
    if !current.is_finite() {
        return None;
    }
    (current >= window.end() - LOOP_MARGIN).then_some(window.start)
}

/// What a card's preview is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PreviewPhase {
    /// Nothing hovered or playing.
    #[default]
    Idle,
    /// Hovered, waiting for the dwell to elapse.
    Armed,
    /// Playing the loop window.
    Playing,
    /// The decoder refused the file.
    Blocked,
}

/// A running preview.
#[derive(Clone, Debug, PartialEq)]
pub struct ActivePreview {
    /// The previewed asset.
    pub id: AssetId,
    /// Source kind.
    pub kind: MediaKind,
    /// The loop window.
    pub window: PreviewWindow,
    /// Current source time in seconds.
    pub position: f64,
    /// The preview's audio is muted.
    pub muted: bool,
}

impl ActivePreview {
    /// The position inside the window as `0..=1`, for the scrub bar.
    #[must_use]
    pub fn progress(&self) -> f32 {
        if self.window.duration <= 0.0 {
            return 0.0;
        }
        ((self.position - self.window.start) / self.window.duration).clamp(0.0, 1.0) as f32
    }

    /// The asset carries audio and it is not muted.
    #[must_use]
    pub fn audible(&self) -> bool {
        self.kind == MediaKind::Audio && !self.muted
    }
}

/// The one hover preview owned by the media panel.
#[derive(Clone, Debug, Default)]
pub struct HoverPreview {
    /// Current phase.
    pub phase: PreviewPhase,
    /// The armed asset, while [`PreviewPhase::Armed`].
    hovered: Option<AssetId>,
    /// Monotonic time the hover began.
    armed_at: f64,
    /// The playing preview.
    pub active: Option<ActivePreview>,
    /// Session-wide mute choice for video previews.
    pub muted: bool,
    /// Last decoder error, already user-readable.
    pub error: Option<String>,
    /// Metadata for the armed asset, captured on [`HoverPreview::enter`].
    pending: Option<(AssetId, MediaKind, f64)>,
}

impl HoverPreview {
    /// Starts the dwell timer for an asset.
    pub fn enter(&mut self, id: &AssetId, kind: MediaKind, duration: f64, clock: f64) {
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

    /// Ends the hover and stops playback.
    pub fn leave(&mut self) {
        self.stop();
    }

    /// Starts the preview once the dwell elapsed; returns `true` when visible state changed.
    pub fn tick(&mut self, clock: f64) -> bool {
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

    /// Scrubs a preview directly, as a pointer drag on a card does.
    pub fn scrub(&mut self, id: &AssetId, kind: MediaKind, duration: f64, fraction: f64) {
        let Some(window) = preview_window(kind, Some(duration)) else {
            return;
        };
        let fraction = fraction.clamp(0.0, 1.0);
        self.active = Some(ActivePreview {
            id: id.clone(),
            kind,
            window,
            position: window.start + window.duration * fraction,
            muted: kind == MediaKind::Audio || self.muted,
        });
        self.phase = PreviewPhase::Playing;
        self.hovered = None;
        self.pending = None;
    }

    /// Advances the running preview's position and loops it.
    pub fn advance(&mut self, seconds: f64) {
        let Some(active) = self.active.as_mut() else {
            return;
        };
        active.position += seconds.max(0.0);
        if let Some(target) = preview_loop_target(active.position, active.window) {
            active.position = target;
        }
    }

    /// Toggles the preview's mute choice.
    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        if let Some(active) = self.active.as_mut() {
            active.muted = !active.muted;
        }
    }

    /// Stops playback.
    pub fn stop(&mut self) {
        self.phase = PreviewPhase::Idle;
        self.hovered = None;
        self.pending = None;
        self.active = None;
    }

    /// Marks the decoder as failed.
    pub fn block(&mut self, message: impl Into<String>) {
        self.phase = PreviewPhase::Blocked;
        self.error = Some(message.into());
        self.active = None;
    }

    /// The playing asset, when there is one.
    #[must_use]
    pub fn playing(&self) -> Option<&ActivePreview> {
        self.active.as_ref()
    }

    /// Whether `id` is the currently previewed asset.
    #[must_use]
    pub fn is_playing(&self, id: &AssetId) -> bool {
        self.active.as_ref().is_some_and(|active| &active.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_follow_the_reference_rules() {
        assert_eq!(preview_window(MediaKind::Image, Some(10.0)), None);
        assert_eq!(
            preview_window(MediaKind::Video, Some(12.0)),
            Some(PreviewWindow {
                start: 0.96,
                duration: 5.0
            })
        );
        assert_eq!(
            preview_window(MediaKind::Audio, Some(12.0)),
            Some(PreviewWindow {
                start: 0.0,
                duration: 5.0
            })
        );
        assert_eq!(
            preview_window(MediaKind::Audio, Some(2.0)),
            Some(PreviewWindow {
                start: 0.0,
                duration: 2.0
            })
        );
        assert_eq!(
            preview_window(MediaKind::Video, None),
            Some(PreviewWindow {
                start: 0.0,
                duration: 3.0
            })
        );
    }

    #[test]
    fn loops_just_before_the_window_end() {
        let window = PreviewWindow {
            start: 2.0,
            duration: 5.0,
        };
        assert_eq!(preview_loop_target(6.9, window), None);
        assert_eq!(preview_loop_target(6.95, window), Some(2.0));
    }

    #[test]
    fn hover_waits_for_the_dwell_before_playing() {
        let mut preview = HoverPreview::default();
        let id = AssetId::from("a");
        preview.enter(&id, MediaKind::Video, 12.0, 10.0);
        assert_eq!(preview.phase, PreviewPhase::Armed);
        assert!(!preview.tick(10.2));
        assert!(preview.tick(10.26));
        assert_eq!(preview.phase, PreviewPhase::Playing);
        assert!(preview.is_playing(&id));
    }

    #[test]
    fn scrub_sets_progress_and_advance_loops() {
        let mut preview = HoverPreview::default();
        let id = AssetId::from("a");
        preview.scrub(&id, MediaKind::Video, 12.0, 0.5);
        let active = preview.playing().cloned().expect("playing");
        assert!((active.progress() - 0.5).abs() < f64::EPSILON as f32);
        preview.advance(10.0);
        let active = preview.playing().cloned().expect("still playing");
        assert!((active.position - active.window.start).abs() < 1e-9);
    }
}
