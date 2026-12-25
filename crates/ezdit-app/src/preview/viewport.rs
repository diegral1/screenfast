use ezdit_core::{Point, Size, Viewport};
use ezdit_editor::preview_viewport::write_fit_viewport;
pub(crate) const MIN_ZOOM_FACTOR: f64 = 0.2;
pub(crate) const MAX_ZOOM_FACTOR: f64 = 6.0;
pub(crate) const MAX_PLAYBACK_WIDTH: u32 = 1280;
pub(crate) const MAX_PLAYBACK_HEIGHT: u32 = 720;
pub(crate) const MAX_PAUSED_WIDTH: u32 = 1920;
pub(crate) const MAX_PAUSED_HEIGHT: u32 = 1080;
pub(crate) const MAX_PAUSED_SIDE: u32 = 1920;
/// Caps a paused/scrub preview target so a large or HiDPI window does not
/// allocate an unbounded (e.g. 4K+) offscreen target. The box is chosen from
/// the composition aspect: landscape compositions fit within 1920x1080,
/// portrait compositions within 1080x1920, and no side ever exceeds 1920.
/// The requested aspect is preserved; smaller requests pass through.
pub(crate) fn cap_for_paused(pixels: [u32; 2], canvas_width: u32, canvas_height: u32) -> [u32; 2] {
    let width = f64::from(pixels[0].max(1));
    let height = f64::from(pixels[1].max(1));
    let portrait = canvas_height > canvas_width && canvas_width > 0;
    let (box_width, box_height) = if portrait {
        (f64::from(MAX_PAUSED_HEIGHT), f64::from(MAX_PAUSED_WIDTH))
    } else {
        (f64::from(MAX_PAUSED_WIDTH), f64::from(MAX_PAUSED_HEIGHT))
    };
    let side = width.max(height);
    let scale = (box_width / width)
        .min(box_height / height)
        .min(f64::from(MAX_PAUSED_SIDE) / side)
        .min(1.0);
    if scale >= 1.0 {
        return [pixels[0].max(1), pixels[1].max(1)];
    }
    [
        (width * scale).round().max(2.0) as u32,
        (height * scale).round().max(2.0) as u32,
    ]
}
pub(crate) fn cap_for_playback(pixels: [u32; 2]) -> [u32; 2] {
    let width = f64::from(pixels[0].max(1));
    let height = f64::from(pixels[1].max(1));
    let scale = (f64::from(MAX_PLAYBACK_WIDTH) / width)
        .min(f64::from(MAX_PLAYBACK_HEIGHT) / height)
        .min(1.0);
    if scale >= 1.0 {
        return [pixels[0].max(1), pixels[1].max(1)];
    }
    let capped_width = (width * scale).round().max(2.0) as u32;
    let capped_height = (height * scale).round().max(2.0) as u32;
    [
        capped_width.min(MAX_PLAYBACK_WIDTH),
        capped_height.min(MAX_PLAYBACK_HEIGHT),
    ]
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ManualView {
    pub(crate) offset_x: f64,
    pub(crate) offset_y: f64,
    pub(crate) scale: f64,
}
#[derive(Clone, Debug)]
pub(crate) struct ViewportState {
    pub(crate) stage: Size,
    pub(crate) canvas: Size,
    pub(crate) manual: Option<ManualView>,
    pub(crate) base: Viewport,
}
impl Default for ViewportState {
    fn default() -> Self {
        Self {
            stage: Size::new(1.0, 1.0),
            canvas: Size::new(1920.0, 1080.0),
            manual: None,
            base: Viewport::default(),
        }
    }
}
impl ViewportState {
    pub(crate) fn new(canvas_width: f64, canvas_height: f64) -> Self {
        let mut state = Self::default();
        state.set_canvas(canvas_width, canvas_height);
        state
    }
    pub(crate) fn set_canvas(&mut self, width: f64, height: f64) {
        let ok = |v: f64, fallback: f64| {
            if v.is_finite() && v > 0.0 {
                v
            } else {
                fallback
            }
        };
        let (width, height) = (ok(width, 1920.0), ok(height, 1080.0));
        if (self.canvas.width - width).abs() > 0.5 || (self.canvas.height - height).abs() > 0.5 {
            self.canvas = Size::new(width, height);
            self.manual = None;
        }
        self.recompute();
    }
    pub(crate) fn layout(&mut self, width: f32, height: f32) -> bool {
        let width = f64::from(width).max(1.0);
        let height = f64::from(height).max(1.0);
        if (self.stage.width - width).abs() < 0.5 && (self.stage.height - height).abs() < 0.5 {
            return false;
        }
        self.stage = Size::new(width, height);
        self.recompute();
        true
    }
    fn recompute(&mut self) {
        let mut viewport = Viewport::default();
        write_fit_viewport(
            &mut viewport,
            self.canvas.width,
            self.canvas.height,
            self.stage.width,
            self.stage.height,
            0.0,
            None,
        );
        self.base = viewport;
    }
    pub(crate) fn effective(&self) -> Viewport {
        match self.manual {
            Some(manual) => Viewport {
                offset_x: manual.offset_x,
                offset_y: manual.offset_y,
                scale: manual.scale,
            },
            None => self.base,
        }
    }
    pub(crate) fn is_manual(&self) -> bool {
        self.manual.is_some()
    }
    pub(crate) fn reset(&mut self) {
        self.manual = None;
    }
    fn clamp_scale(&self, scale: f64) -> f64 {
        let min = (self.base.scale * MIN_ZOOM_FACTOR).max(1e-4);
        let max = (self.base.scale * MAX_ZOOM_FACTOR).max(min);
        scale.clamp(min, max)
    }
    pub(crate) fn zoom_at(&mut self, anchor: Point, factor: f64) -> bool {
        if !factor.is_finite() || factor <= 0.0 {
            return false;
        }
        let current = self.effective();
        let scale = self.clamp_scale(current.scale * factor);
        if (scale - current.scale).abs() < 1e-9 {
            return false;
        }
        let ratio = scale / current.scale;
        self.manual = Some(ManualView {
            scale,
            offset_x: anchor.x - (anchor.x - current.offset_x) * ratio,
            offset_y: anchor.y - (anchor.y - current.offset_y) * ratio,
        });
        true
    }
    pub(crate) fn target_viewport(&self, pixels: [u32; 2]) -> Option<Viewport> {
        let px_width = f64::from(pixels[0]);
        if !px_width.is_finite() || px_width <= 0.0 {
            return None;
        }
        let view = self.effective();
        let base_scale = self.base.scale.max(1e-6);
        let ratio = px_width / (self.canvas.width.max(1.0) * base_scale);
        Some(Viewport {
            offset_x: (view.offset_x - self.base.offset_x) * ratio,
            offset_y: (view.offset_y - self.base.offset_y) * ratio,
            scale: view.scale * ratio,
        })
    }
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    #[test]
    fn paused_cap_limits_huge_targets_and_preserves_aspect() {
        // 4K HiDPI landscape window -> 1920x1080 box.
        assert_eq!(cap_for_paused([3840, 2160], 1920, 1080), [1920, 1080]);
        // Portrait composition -> 1080x1920 box, side still capped at 1920.
        assert_eq!(cap_for_paused([2160, 3840], 1080, 1920), [1080, 1920]);
        // Smaller requests pass through untouched.
        assert_eq!(cap_for_paused([1280, 720], 1920, 1080), [1280, 720]);
        assert_eq!(cap_for_paused([800, 1200], 1080, 1920), [800, 1200]);
        // Playback cap unchanged.
        assert_eq!(cap_for_playback([3840, 2160]), [1280, 720]);
    }
}
