//! Optional burned-in keystroke chips, rasterised only when the active set or style changes.
use crate::RenderError;
use crate::caption_pass::hash_placement;
use crate::text::{
    OverlayDraw, TextFace, TextOverlayPass, fade_alpha, overlay_texture_size, parse_color,
    tight_crop,
};
use ezdit_model::{KeystrokeChip, KeystrokeOverlayStyle, KeystrokePosition};
use ezdit_scene::{
    DEFAULT_KEYSTROKE_THEME, KeystrokeLayoutOptions, keystrokes_opacity_at, layout_keystroke_chips,
    resolve_keystroke_style,
};
const STYLE_FADE: f64 = 0.08;
pub(crate) struct KeystrokeDraw<'a>(
    pub(crate) &'a [KeystrokeChip],
    pub(crate) Option<&'a KeystrokeOverlayStyle>,
    pub(crate) f64,
    pub(crate) f64,
    pub(crate) f64,
    pub(crate) f64,
    pub(crate) [f32; 4],
    pub(crate) [f32; 2],
    pub(crate) f64,
    pub(crate) &'a wgpu::TextureView,
    pub(crate) wgpu::LoadOp<wgpu::Color>,
);
pub(crate) struct KeystrokePass {
    core: TextOverlayPass,
    cached_scale: f64,
    cached_size: f64,
    cached_opacity: f64,
    cached_margin: f64,
    cached_position: Option<KeystrokePosition>,
    cached_width: u32,
    cached_height: u32,
}
/// Stable, allocation-free fingerprint of a keystroke chip's visible identity.
pub fn chip_fingerprint(chip: &KeystrokeChip) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    chip.id.hash(&mut hasher);
    chip.start.to_bits().hash(&mut hasher);
    chip.end.to_bits().hash(&mut hasher);
    chip.text.hash(&mut hasher);
    chip.keys.hash(&mut hasher);
    std::mem::discriminant(&chip.kind).hash(&mut hasher);
    hash_placement(chip.placement(), &mut hasher);
    hasher.finish()
}
impl KeystrokePass {
    pub(crate) fn new(device: &wgpu::Device) -> Result<Self, RenderError> {
        Ok(Self {
            core: TextOverlayPass::new(device)?,
            cached_scale: f64::NAN,
            cached_size: f64::NAN,
            cached_opacity: f64::NAN,
            cached_margin: f64::NAN,
            cached_position: None,
            cached_width: 0,
            cached_height: 0,
        })
    }
    #[allow(clippy::too_many_arguments)]
    fn changed(
        &self,
        width: u32,
        height: u32,
        scale: f64,
        size: f64,
        opacity: f64,
        margin: f64,
        position: KeystrokePosition,
    ) -> bool {
        width != self.cached_width
            || height != self.cached_height
            || scale != self.cached_scale
            || size != self.cached_size
            || opacity != self.cached_opacity
            || margin != self.cached_margin
            || self.cached_position != Some(position)
            || self.core.fingerprints_changed()
    }
    fn rasterise(
        &mut self,
        style: &ezdit_scene::ResolvedKeystrokeStyle,
        scale: f64,
        width: u32,
        height: u32,
        chips: &[KeystrokeChip],
        time: f64,
    ) {
        let face = TextFace::Mono;
        let rasterizer = &self.core.rasterizer;
        let measure = |text: &str| rasterizer.measure(face, style.size * scale.max(1e-6), text);
        let options = KeystrokeLayoutOptions::new(f64::from(width), f64::from(height), &measure);
        let active: Vec<KeystrokeChip> = chips
            .iter()
            .filter(|chip| time >= chip.start && time < chip.end)
            .cloned()
            .collect();
        let layouts = layout_keystroke_chips(&active, style, &options);
        let crop = tight_crop(
            layouts.iter().map(|c| (c.x, c.y, c.width, c.height)),
            width,
            height,
            16,
        );
        self.core.crop = crop;
        let Some(crop) = crop else {
            self.core.image.resize(1, 1);
            return;
        };
        let (ox, oy) = crop.offset();
        self.core.image.resize(crop.width, crop.height);
        let rasterizer = &self.core.rasterizer;
        let image = &mut self.core.image;
        let text_color = parse_color(DEFAULT_KEYSTROKE_THEME.text);
        let plate = parse_color(DEFAULT_KEYSTROKE_THEME.plate);
        let stroke = parse_color(DEFAULT_KEYSTROKE_THEME.plate_stroke);
        for chip in layouts {
            let (bx, by) = (chip.x + ox, chip.y + oy);
            image.rounded_rect(
                bx,
                by,
                chip.width,
                chip.height,
                chip.radius,
                plate,
                Some(stroke),
            );
            let center = by + chip.height * 0.5 + chip.font_size * 0.02;
            let baseline = rasterizer.middle_baseline(face, chip.font_size, center);
            rasterizer.draw_text(
                image,
                face,
                chip.font_size,
                &chip.text,
                bx + chip.padding_x,
                baseline,
                text_color,
                false,
            );
        }
    }
    pub(crate) fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        draw: KeystrokeDraw<'_>,
    ) {
        let KeystrokeDraw(
            chips,
            style_override,
            time,
            scale,
            canvas_width,
            canvas_height,
            rect,
            resolution,
            blackout,
            target,
            load,
        ) = draw;
        if style_override.is_none_or(|style| !style.enabled) {
            return;
        }
        if chips.is_empty() {
            return;
        }
        let (width, height) = overlay_texture_size(canvas_width, canvas_height);
        let style = resolve_keystroke_style(style_override, f64::from(width));
        let scale = if scale > 0.0 { scale } else { 1.0 };
        self.core.fingerprints.clear();
        for chip in chips {
            if time >= chip.start && time < chip.end {
                self.core.fingerprints.push(chip_fingerprint(chip));
            }
        }
        if self.core.fingerprints.is_empty() {
            return;
        }
        let opacity = keystrokes_opacity_at(chips, time, STYLE_FADE) * style.opacity;
        let Some(fade) = fade_alpha(opacity, blackout) else {
            return;
        };
        if self.changed(
            width,
            height,
            scale,
            style.size,
            style.opacity,
            style.margin,
            style.position,
        ) {
            self.rasterise(&style, scale, width, height, chips, time);
            self.core.commit(device, queue);
            self.cached_scale = scale;
            self.cached_size = style.size;
            self.cached_opacity = style.opacity;
            self.cached_margin = style.margin;
            self.cached_position = Some(style.position);
            self.cached_width = width;
            self.cached_height = height;
        }
        self.core.draw(
            queue,
            encoder,
            OverlayDraw(rect, resolution, fade, target, load),
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn chip(id: &str, start: f64, end: f64, text: &str) -> KeystrokeChip {
        serde_json::from_str(&format!(r#"{{"id":{id:?},"start":{start},"end":{end},"text":{text:?},"kind":"shortcut","keys":[{text:?}],"keyCount":1}}"#)).expect("chip fixture")
    }
    #[test]
    fn fingerprints_track_text_placement_size_and_fade() {
        let first = chip("a", 0.0, 1.0, "Cmd");
        let ctrl = chip("a", 0.0, 1.0, "Ctrl");
        assert_ne!(chip_fingerprint(&first), chip_fingerprint(&ctrl));
        assert_eq!(chip_fingerprint(&first), chip_fingerprint(&first.clone()));
        let placement: ezdit_model::TextPlacement =
            serde_json::from_str(r#"{"x":0.75,"y":0.25,"scale":1.5}"#).expect("placement");
        let placed = first.clone().with_placement(Some(placement));
        assert_ne!(chip_fingerprint(&first), chip_fingerprint(&placed));
        assert_eq!(overlay_texture_size(3840.0, 2160.0), (1920, 1080));
        assert_eq!(overlay_texture_size(320.0, 180.0), (320, 180));
        let chips = [first];
        assert!((keystrokes_opacity_at(&chips, 0.5, STYLE_FADE) - 1.0).abs() < 1e-6);
        assert!(keystrokes_opacity_at(&chips, 2.0, STYLE_FADE) <= 1.0);
    }
}
