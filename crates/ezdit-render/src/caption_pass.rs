//! Burned-in captions, rasterised only when the active set, style or highlight changes.
use crate::RenderError;
use crate::text::{
    OverlayDraw, TextFace, TextOverlayPass, fade_alpha, overlay_texture_size, parse_color,
    tight_crop,
};
use ezdit_model::{Caption, CaptionFont};
use ezdit_scene::{
    CaptionLayoutOptions, caption_fade_alpha, highlighted_word_index, layout_caption_blocks,
    resolve_caption_style,
};
#[derive(Clone, Copy, Debug, PartialEq)]
/// Graphite & Bone palette used by burned-in captions.
pub struct CaptionTheme {
    pub(crate) text: [f32; 4],
    pub(crate) active_word: [f32; 4],
    pub(crate) plate: [f32; 4],
    pub(crate) plate_stroke: [f32; 4],
}
impl Default for CaptionTheme {
    fn default() -> Self {
        Self {
            text: parse_color("#e9e4d8"),
            active_word: parse_color("#a9bcc9"),
            plate: parse_color("rgba(8, 10, 13, 0.78)"),
            plate_stroke: parse_color("rgba(233, 228, 216, 0.1)"),
        }
    }
}
fn face_for(font: CaptionFont) -> TextFace {
    match font {
        CaptionFont::Mono => TextFace::Mono,
        CaptionFont::Sans | CaptionFont::Serif => TextFace::Sans,
    }
}
pub(crate) fn hash_placement<H: std::hash::Hasher>(
    placement: Option<ezdit_model::TextPlacement>,
    hasher: &mut H,
) {
    use std::hash::Hash;
    match placement {
        Some(p) => {
            1_u8.hash(hasher);
            p.x.to_bits().hash(hasher);
            p.y.to_bits().hash(hasher);
            p.scale.to_bits().hash(hasher);
        }
        None => 0_u8.hash(hasher),
    }
}
pub(crate) struct CaptionDraw<'a>(
    pub(crate) &'a [Caption],
    pub(crate) f64,
    pub(crate) f64,
    pub(crate) &'a CaptionTheme,
    pub(crate) f64,
    pub(crate) f64,
    pub(crate) [f32; 4],
    pub(crate) [f32; 2],
    pub(crate) f64,
    pub(crate) &'a wgpu::TextureView,
    pub(crate) wgpu::LoadOp<wgpu::Color>,
);
pub(crate) struct CaptionPass {
    core: TextOverlayPass,
    active: Vec<Caption>,
    active_words: Vec<i32>,
    cached_scale: f64,
    cached_theme: CaptionTheme,
    cached_width: u32,
    cached_height: u32,
}
impl CaptionPass {
    pub(crate) fn new(device: &wgpu::Device) -> Result<Self, RenderError> {
        Ok(Self {
            core: TextOverlayPass::new(device)?,
            active: Vec::new(),
            active_words: Vec::new(),
            cached_scale: f64::NAN,
            cached_theme: CaptionTheme::default(),
            cached_width: 0,
            cached_height: 0,
        })
    }
    fn changed(&self, width: u32, height: u32, scale: f64, theme: &CaptionTheme) -> bool {
        width != self.cached_width
            || height != self.cached_height
            || scale != self.cached_scale
            || theme != &self.cached_theme
            || self.core.fingerprints_changed()
    }
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        draw: &CaptionDraw<'_>,
    ) -> f64 {
        let &CaptionDraw(captions, time, scale, theme, canvas_width, canvas_height, rect, ..) =
            draw;
        self.active_words.clear();
        self.core.fingerprints.clear();
        let mut opacity = 1.0f64;
        for caption in captions {
            if time < caption.start || time >= caption.end {
                continue;
            }
            let resolved = resolve_caption_style(caption, canvas_width, scale);
            let word = highlighted_word_index(caption, time, resolved.highlight_word);
            self.active_words.push(word);
            self.core
                .fingerprints
                .push(caption_fingerprint(caption, word));
            opacity = opacity.min(caption_fade_alpha(caption, time, 0.12));
        }
        if self.core.fingerprints.is_empty() {
            return 0.0;
        }
        let (display_width, display_height) = if rect[2] >= 1.0 && rect[3] >= 1.0 {
            (f64::from(rect[2]), f64::from(rect[3]))
        } else {
            (canvas_width, canvas_height)
        };
        let (width, height) = overlay_texture_size(display_width, display_height);
        if self.changed(width, height, scale, theme) {
            self.active.clear();
            for caption in captions {
                if time >= caption.start && time < caption.end {
                    self.active.push(caption.clone());
                }
            }
            self.rasterise(width, height, scale, theme);
            self.core.commit(device, queue);
            self.cached_scale = scale;
            self.cached_theme = *theme;
            self.cached_width = width;
            self.cached_height = height;
        }
        opacity
    }
    fn rasterise(&mut self, width: u32, height: u32, scale: f64, theme: &CaptionTheme) {
        let rasterizer = &self.core.rasterizer;
        let measure = |text: &str, style: &ezdit_scene::ResolvedCaptionStyle| {
            rasterizer.measure(face_for(style.font), style.size, text)
        };
        let mut options = CaptionLayoutOptions::new(f64::from(width), f64::from(height), &measure);
        options.scale = if scale > 0.0 { scale } else { 1.0 };
        let blocks = layout_caption_blocks(&self.active, &options);
        let crop = tight_crop(
            blocks.iter().map(|b| (b.x, b.y, b.width, b.height)),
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
        for (index, block) in blocks.iter().enumerate() {
            let active_word = self.active_words.get(index).copied().unwrap_or(-1);
            let style = block.style;
            let mut plate = style.background_color.unwrap_or(theme.plate);
            if let Some(opacity) = style.background_opacity {
                plate[3] = opacity as f32;
            }
            let (bx, by, bw) = (block.x + ox, block.y + oy, block.width);
            image.rounded_rect(
                bx,
                by,
                bw,
                block.height,
                block.radius,
                plate,
                Some(theme.plate_stroke),
            );
            let face = face_for(style.font);
            for (line_index, line) in block.lines.iter().enumerate() {
                let line_x = bx + (bw - line.width) * 0.5;
                let line_center =
                    block.y + oy + block.padding_y + block.line_height * (line_index as f64 + 0.5);
                let baseline = rasterizer.middle_baseline(face, style.size, line_center);
                for token in &line.tokens {
                    let highlighted = style.highlight_word
                        && token.word_index >= 0
                        && token.word_index == active_word;
                    let color = if highlighted {
                        style.highlight_color.unwrap_or(theme.active_word)
                    } else {
                        style.text_color.unwrap_or(theme.text)
                    };
                    let tx = line_x + token.x;
                    if let (Some(outline), width) = (style.outline_color, style.outline_width)
                        && width > 0.25
                    {
                        for (dx, dy) in [
                            (width, 0.0),
                            (-width, 0.0),
                            (0.0, width),
                            (0.0, -width),
                            (width, width),
                            (width, -width),
                            (-width, width),
                            (-width, -width),
                        ] {
                            rasterizer.draw_text(
                                image,
                                face,
                                style.size,
                                &token.text,
                                tx + dx,
                                baseline + dy,
                                outline,
                                false,
                            );
                        }
                    }
                    rasterizer.draw_text(
                        image,
                        face,
                        style.size,
                        &token.text,
                        tx,
                        baseline,
                        color,
                        true,
                    );
                }
            }
        }
    }
    pub(crate) fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        draw: CaptionDraw<'_>,
    ) {
        let CaptionDraw(_, _, _, _, _, _, rect, resolution, blackout, target, load) = draw;
        let opacity = self.prepare(device, queue, &draw);
        let Some(fade) = fade_alpha(opacity, blackout) else {
            return;
        };
        self.core.draw(
            queue,
            encoder,
            OverlayDraw(rect, resolution, fade, target, load),
        );
    }
}
/// Stable, allocation-free caption fingerprint; re-rasterises only when it changes.
pub fn caption_fingerprint(caption: &Caption, active_word: i32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    caption.id.hash(&mut hasher);
    caption.text.hash(&mut hasher);
    caption.start.to_bits().hash(&mut hasher);
    caption.end.to_bits().hash(&mut hasher);
    for word in &caption.words {
        word.text.hash(&mut hasher);
        word.start.to_bits().hash(&mut hasher);
        word.end.to_bits().hash(&mut hasher);
    }
    if let Some(style) = &caption.style {
        style.size.to_bits().hash(&mut hasher);
        std::mem::discriminant(&style.font).hash(&mut hasher);
        std::mem::discriminant(&style.position).hash(&mut hasher);
        style.highlight_word.hash(&mut hasher);
        style.text_color.hash(&mut hasher);
        style.outline_color.hash(&mut hasher);
        style
            .outline_width
            .map_or(0_u64, f64::to_bits)
            .hash(&mut hasher);
        style.background_color.hash(&mut hasher);
        style
            .background_opacity
            .map_or(0_u64, f64::to_bits)
            .hash(&mut hasher);
        style
            .background_radius
            .map_or(0_u64, f64::to_bits)
            .hash(&mut hasher);
        style.highlight_color.hash(&mut hasher);
        style.font_weight.hash(&mut hasher);
        style.margin_value().to_bits().hash(&mut hasher);
    }
    hash_placement(caption.placement(), &mut hasher);
    active_word.hash(&mut hasher);
    hasher.finish()
}
#[cfg(test)]
mod tests {
    use super::*;
    fn caption(id: &str, start: f64, end: f64, text: &str) -> Caption {
        serde_json::from_str(&format!(r#"{{"id":{id:?},"start":{start},"end":{end},"text":{text:?},"words":[{{"text":{text:?},"start":{start},"end":{end}}}]}}"#)).expect("caption fixture")
    }
    fn styled_caption(style_json: &str) -> Caption {
        let mut caption = caption("c", 0.0, 2.0, "hello world");
        caption.style = Some(serde_json::from_str(style_json).expect("caption style"));
        caption
    }
    #[test]
    fn texture_theme_and_fingerprint_cases() {
        for (w, h, expected) in [(3840.0, 2160.0, (1920, 1080)), (640.0, 360.0, (640, 360))] {
            assert_eq!(overlay_texture_size(w, h), expected);
        }
        let theme = CaptionTheme::default();
        assert!((theme.active_word[2] - 201.0 / 255.0).abs() < 1e-5);
        assert!((theme.plate[3] - 0.78).abs() < 1e-5);
        let fingerprint = |highlight_word: bool| {
            let caption = styled_caption(&format!(r#"{{"highlightWord":{highlight_word}}}"#));
            caption_fingerprint(
                &caption,
                highlighted_word_index(&caption, 0.5, highlight_word),
            )
        };
        assert_ne!(fingerprint(true), fingerprint(false));
        assert_eq!(fingerprint(true), fingerprint(true));
        let at_edge = caption_fingerprint(&styled_caption(r#"{"margin":0.0}"#), 0);
        let far_edge = caption_fingerprint(&styled_caption(r#"{"margin":200.0}"#), 0);
        assert_ne!(at_edge, far_edge);
        let placed = styled_caption(r#"{"margin":0.0}"#).with_placement(Some(
            serde_json::from_str(r#"{"x":0.25,"y":0.75,"scale":1.0}"#).expect("placement"),
        ));
        assert_ne!(at_edge, caption_fingerprint(&placed, 0));
        let two_words = caption("c", 0.0, 2.0, "hello world");
        assert_ne!(
            caption_fingerprint(&two_words, 0),
            caption_fingerprint(&two_words, 1)
        );
        assert_eq!(
            caption_fade_alpha(&caption("c", 2.0, 3.0, "later"), 0.5, 0.12),
            0.0
        );
    }
}
