//! CPU text rasterisation and the textured-quad pipeline shared by captions and keystrokes.
use crate::RenderError;
use crate::pass;
use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
const GEIST: &[u8] = include_bytes!("../../../assets/fonts/Geist.ttf");
const GEIST_MONO: &[u8] = include_bytes!("../../../assets/fonts/GeistMono.ttf");
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextFace {
    Sans,
    Mono,
}
#[derive(Default)]
pub(crate) struct RasterImage {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<u8>,
}
impl RasterImage {
    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        if self.width == width && self.height == height {
            self.clear();
            return;
        }
        self.width = width;
        self.height = height;
        self.pixels.clear();
        self.pixels.resize(width as usize * height as usize * 4, 0);
    }
    pub(crate) fn clear(&mut self) {
        self.pixels.fill(0);
    }
    fn blend(&mut self, x: i32, y: i32, [r, g, b, a]: [f32; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let index = (y as usize * self.width as usize + x as usize) * 4;
        let inverse = 1.0 - a;
        for (offset, source) in [r, g, b].into_iter().enumerate() {
            let value = source + self.pixels[index + offset] as f32 / 255.0 * inverse;
            self.pixels[index + offset] = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        let alpha = a + self.pixels[index + 3] as f32 / 255.0 * inverse;
        self.pixels[index + 3] = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn rounded_rect(
        &mut self,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        radius: f64,
        fill: [f32; 4],
        stroke: Option<[f32; 4]>,
    ) {
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let radius = radius.max(0.0).min(width * 0.5).min(height * 0.5);
        let left = x.floor().max(0.0) as i32;
        let top = y.floor().max(0.0) as i32;
        let right = (x + width).ceil().min(self.width as f64) as i32;
        let bottom = (y + height).ceil().min(self.height as f64) as i32;
        for py in top..bottom {
            for px in left..right {
                let sample_x = px as f64 + 0.5;
                let sample_y = py as f64 + 0.5;
                let distance = rounded_box_distance(
                    sample_x - (x + width * 0.5),
                    sample_y - (y + height * 0.5),
                    width * 0.5,
                    height * 0.5,
                    radius,
                );
                let inside = 1.0 - smoothstep(-0.75, 0.75, distance);
                if inside <= 0.0 {
                    continue;
                }
                let alpha = fill[3] * inside as f32;
                self.blend(px, py, premul(fill, alpha));
                if let Some(stroke_color) = stroke {
                    let edge = 1.0 - smoothstep(0.25, 1.25, distance.abs());
                    if edge > 0.0 {
                        let alpha = stroke_color[3] * edge as f32;
                        self.blend(px, py, premul(stroke_color, alpha));
                    }
                }
            }
        }
    }
}
fn premul(color: [f32; 4], alpha: f32) -> [f32; 4] {
    [color[0] * alpha, color[1] * alpha, color[2] * alpha, alpha]
}
fn rounded_box_distance(x: f64, y: f64, half_width: f64, half_height: f64, radius: f64) -> f64 {
    let qx = x.abs() - half_width + radius;
    let qy = y.abs() - half_height + radius;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - radius
}
fn smoothstep(edge0: f64, edge1: f64, value: f64) -> f64 {
    if (edge1 - edge0).abs() <= f64::EPSILON {
        return if value < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
#[derive(PartialEq, Eq, Hash)]
struct GlyphKey {
    face: u8,
    glyph: u16,
    size_bits: u32,
    /// Subpixel origin quantised to quarter pixels: `x | y << 2`.
    subpixel: u8,
}
struct GlyphMask {
    min_x: i16,
    min_y: i16,
    width: u16,
    height: u16,
    /// One coverage byte per pixel of the glyph's pixel bounds.
    alpha: Vec<u8>,
}
impl GlyphMask {
    fn bytes(&self) -> usize {
        self.alpha.len()
    }
}
/// Upper bound on retained glyph masks; masks are tiny, so a byte cap beats an entry count.
const GLYPH_CACHE_BYTES: usize = 2 * 1024 * 1024;
#[derive(Default)]
struct GlyphCache {
    entries: HashMap<GlyphKey, Arc<GlyphMask>>,
    bytes: usize,
}
impl GlyphCache {
    fn insert(&mut self, key: GlyphKey, mask: Arc<GlyphMask>) -> Arc<GlyphMask> {
        if let Some(existing) = self.entries.get(&key) {
            return Arc::clone(existing);
        }
        let bytes = mask.bytes();
        if bytes > GLYPH_CACHE_BYTES {
            return mask;
        }
        if self.bytes + bytes > GLYPH_CACHE_BYTES {
            self.entries.clear();
            self.bytes = 0;
        }
        self.entries.insert(key, Arc::clone(&mask));
        self.bytes += bytes;
        mask
    }
}
pub(crate) struct TextRasterizer {
    sans: FontArc,
    mono: FontArc,
    glyphs: Mutex<GlyphCache>,
}
impl TextRasterizer {
    pub(crate) fn new() -> Result<Self, RenderError> {
        let sans = FontArc::try_from_slice(GEIST).map_err(|error| RenderError::Setup {
            message: format!("caption font failed to load: {error}"),
        })?;
        let mono = FontArc::try_from_slice(GEIST_MONO).map_err(|error| RenderError::Setup {
            message: format!("keystroke font failed to load: {error}"),
        })?;
        Ok(Self {
            sans,
            mono,
            glyphs: Mutex::new(GlyphCache::default()),
        })
    }
    fn font(&self, face: TextFace) -> &FontArc {
        match face {
            TextFace::Sans => &self.sans,
            TextFace::Mono => &self.mono,
        }
    }
    pub(crate) fn measure(&self, face: TextFace, size: f64, text: &str) -> f64 {
        let scaled = self
            .font(face)
            .as_scaled(PxScale::from(size.max(1.0) as f32));
        text.chars()
            .map(|character| f64::from(scaled.h_advance(scaled.glyph_id(character))))
            .sum()
    }
    pub(crate) fn middle_baseline(&self, face: TextFace, size: f64, center_y: f64) -> f64 {
        let scaled = self
            .font(face)
            .as_scaled(PxScale::from(size.max(1.0) as f32));
        center_y + f64::from(scaled.ascent() + scaled.descent()) * 0.5
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_text(
        &self,
        image: &mut RasterImage,
        face: TextFace,
        size: f64,
        text: &str,
        x: f64,
        baseline: f64,
        color: [f32; 4],
        shadow: bool,
    ) {
        let size = size.max(1.0) as f32;
        let scaled = self.font(face).as_scaled(PxScale::from(size));
        let mut cursor = x;
        for character in text.chars() {
            let id = scaled.glyph_id(character);
            if shadow {
                let mut pos = point(cursor as f32, (baseline + f64::from(size) * 0.04) as f32);
                pos.x += size * 0.02;
                self.draw_glyph(face, size, id, pos, image, [0.0, 0.0, 0.0, 0.45]);
            }
            self.draw_glyph(
                face,
                size,
                id,
                point(cursor as f32, baseline as f32),
                image,
                color,
            );
            cursor += f64::from(scaled.h_advance(id));
        }
    }
    fn glyph_mask(
        &self,
        face: TextFace,
        size: f32,
        id: ab_glyph::GlyphId,
        subpixel_x: u8,
        subpixel_y: u8,
    ) -> Arc<GlyphMask> {
        let key = GlyphKey {
            face: face as u8,
            glyph: id.0,
            size_bits: size.to_bits(),
            subpixel: subpixel_x | (subpixel_y << 2),
        };
        if let Ok(cache) = self.glyphs.lock()
            && let Some(mask) = cache.entries.get(&key)
        {
            return mask.clone();
        }
        // Rasterise at the fractional origin only so one mask serves every screen position.
        let positioned = point(f32::from(subpixel_x) * 0.25, f32::from(subpixel_y) * 0.25);
        let glyph = id.with_scale_and_position(PxScale::from(size), positioned);
        let mut mask = GlyphMask {
            min_x: 0,
            min_y: 0,
            width: 0,
            height: 0,
            alpha: Vec::new(),
        };
        if let Some(outlined) = self.font(face).outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            mask.min_x = i16::try_from(bounds.min.x as i32).unwrap_or(i16::MIN);
            mask.min_y = i16::try_from(bounds.min.y as i32).unwrap_or(i16::MIN);
            mask.width = bounds.width() as u16;
            mask.height = bounds.height() as u16;
            mask.alpha
                .resize(usize::from(mask.width) * usize::from(mask.height), 0);
            if mask.width > 0 && mask.height > 0 {
                let width = usize::from(mask.width);
                outlined.draw(|gx, gy, coverage| {
                    let index = gy as usize * width + gx as usize;
                    if let Some(slot) = mask.alpha.get_mut(index) {
                        *slot = (coverage.clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                });
            }
        }
        let mask = Arc::new(mask);
        if let Ok(mut cache) = self.glyphs.lock() {
            return cache.insert(key, mask);
        }
        mask
    }
    fn draw_glyph(
        &self,
        face: TextFace,
        size: f32,
        id: ab_glyph::GlyphId,
        pos: ab_glyph::Point,
        image: &mut RasterImage,
        color: [f32; 4],
    ) {
        let (units_x, units_y) = (quarter_units(pos.x), quarter_units(pos.y));
        let mask = self.glyph_mask(
            face,
            size,
            id,
            units_x.rem_euclid(4) as u8,
            units_y.rem_euclid(4) as u8,
        );
        if mask.width == 0 || mask.height == 0 {
            return;
        }
        let base_x = units_x.div_euclid(4) + i32::from(mask.min_x);
        let base_y = units_y.div_euclid(4) + i32::from(mask.min_y);
        let width = usize::from(mask.width);
        for (index, &coverage) in mask.alpha.iter().enumerate() {
            if coverage == 0 {
                continue;
            }
            let (gx, gy) = ((index % width) as i32, (index / width) as i32);
            let alpha = f32::from(coverage) / 255.0 * color[3];
            image.blend(base_x + gx, base_y + gy, premul(color, alpha));
        }
    }
}
/// Quantises a coordinate to integer quarter-pixel units.
fn quarter_units(value: f32) -> i32 {
    if value.is_finite() {
        (value * 4.0).round() as i32
    } else {
        0
    }
}
fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
pub(crate) fn parse_hex_rgb(hex: &str) -> [f32; 3] {
    let bytes = hex.trim().trim_start_matches('#').as_bytes();
    let mut nibbles = [0u8; 6];
    for (index, slot) in nibbles.iter_mut().enumerate() {
        let source = if bytes.len() == 3 {
            bytes[index / 2]
        } else if index < bytes.len() {
            bytes[index]
        } else {
            b'0'
        };
        let Some(value) = hex_nibble(source) else {
            return [0.0; 3];
        };
        *slot = value;
    }
    [
        f32::from(nibbles[0] * 16 + nibbles[1]) / 255.0,
        f32::from(nibbles[2] * 16 + nibbles[3]) / 255.0,
        f32::from(nibbles[4] * 16 + nibbles[5]) / 255.0,
    ]
}
pub(crate) fn parse_color(value: &str) -> [f32; 4] {
    let value = value.trim();
    if let Some(inner) = value
        .strip_prefix("rgba(")
        .or_else(|| value.strip_prefix("rgb("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let mut parts = inner.split(',').map(|part| part.trim().parse::<f64>());
        let r = parts.next().and_then(Result::ok).unwrap_or(0.0);
        let g = parts.next().and_then(Result::ok).unwrap_or(0.0);
        let b = parts.next().and_then(Result::ok).unwrap_or(0.0);
        let a = parts.next().and_then(Result::ok).unwrap_or(1.0);
        return [
            (r / 255.0) as f32,
            (g / 255.0) as f32,
            (b / 255.0) as f32,
            a.clamp(0.0, 1.0) as f32,
        ];
    }
    let bytes = value.trim_start_matches('#').as_bytes();
    let doubled = bytes.len() == 3 || bytes.len() == 4;
    let mut buf = [0u8; 8];
    let mut len = 0usize;
    for &byte in bytes {
        if len >= 8 {
            break;
        }
        buf[len] = byte;
        len += 1;
        if doubled && len < 8 {
            buf[len] = byte;
            len += 1;
        }
    }
    let channel = |index: usize| -> f32 {
        if len < index * 2 + 2 {
            return 0.0;
        }
        let value = match (hex_nibble(buf[index * 2]), hex_nibble(buf[index * 2 + 1])) {
            (Some(hi), Some(lo)) => hi * 16 + lo,
            _ => 0,
        };
        f32::from(value) / 255.0
    };
    let alpha = if len >= 8 { channel(3) } else { 1.0 };
    [channel(0), channel(1), channel(2), alpha]
}
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct TextUniform {
    rect: [f32; 4],
    resolution: [f32; 4],
    params: [f32; 4],
}
pub(crate) struct TextSurface {
    texture: Option<wgpu::Texture>,
    pub(crate) view: Option<wgpu::TextureView>,
    width: u32,
    height: u32,
}
impl TextSurface {
    pub(crate) fn new() -> Self {
        Self {
            texture: None,
            view: None,
            width: 0,
            height: 0,
        }
    }
    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image: &RasterImage,
    ) -> bool {
        let recreate =
            self.texture.is_none() || self.width != image.width || self.height != image.height;
        if recreate {
            let (texture, view) = pass::create_texture_2d(
                device,
                "ezdit-text-surface",
                image.width,
                image.height,
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            );
            self.view = Some(view);
            self.texture = Some(texture);
            self.width = image.width;
            self.height = image.height;
        }
        if let Some(texture) = self.texture.as_ref() {
            pass::write_texture(
                queue,
                texture,
                &image.pixels,
                image.width,
                image.height,
                image.width * 4,
            );
        }
        recreate
    }
}
pub(crate) struct TextQuad {
    quad: pass::QuadPass,
}
impl TextQuad {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = pass::shader_module(device, "ezdit-text", include_str!("shaders/text.wgsl"));
        Self {
            quad: pass::QuadPass::new(
                device,
                "ezdit-text",
                &module,
                pass::layout_ust(device, "ezdit-text-layout"),
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                std::mem::size_of::<TextUniform>(),
            ),
        }
    }
    /// Drops the cached texture bind group; call whenever the surface view changes.
    pub(crate) fn invalidate(&mut self) {
        self.quad.invalidate();
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        rect: [f32; 4],
        resolution: [f32; 2],
        opacity: f32,
        target: &wgpu::TextureView,
        load: wgpu::LoadOp<wgpu::Color>,
    ) {
        let uniform = TextUniform {
            rect,
            resolution: [resolution[0], resolution[1], 0.0, 0.0],
            params: [opacity, 0.0, 0.0, 0.0],
        };
        self.quad.draw(
            queue,
            encoder,
            target,
            load,
            view,
            bytemuck::bytes_of(&uniform),
        );
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct OverlayCrop {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) full_width: u32,
    pub(crate) full_height: u32,
}
impl OverlayCrop {
    pub(crate) fn offset(&self) -> (f64, f64) {
        (-f64::from(self.x), -f64::from(self.y))
    }
    pub(crate) fn screen_rect(&self, rect: [f32; 4]) -> [f32; 4] {
        let sx = rect[2] / self.full_width.max(1) as f32;
        let sy = rect[3] / self.full_height.max(1) as f32;
        [
            rect[0] + self.x as f32 * sx,
            rect[1] + self.y as f32 * sy,
            self.width as f32 * sx,
            self.height as f32 * sy,
        ]
    }
}
pub(crate) fn tight_crop<I: Iterator<Item = (f64, f64, f64, f64)>>(
    rects: I,
    full_width: u32,
    full_height: u32,
    pad: i32,
) -> Option<OverlayCrop> {
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    let mut any = false;
    for (x, y, w, h) in rects {
        if !(w > 0.0 && h > 0.0 && x.is_finite() && y.is_finite()) {
            continue;
        }
        any = true;
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x + w);
        max_y = max_y.max(y + h);
    }
    if !any {
        return None;
    }
    let x0 = (min_x.floor() as i32 - pad).clamp(0, full_width as i32);
    let y0 = (min_y.floor() as i32 - pad).clamp(0, full_height as i32);
    let x1 = (max_x.ceil() as i32 + pad).clamp(0, full_width as i32);
    let y1 = (max_y.ceil() as i32 + pad).clamp(0, full_height as i32);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(OverlayCrop {
        x: x0 as u32,
        y: y0 as u32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
        full_width,
        full_height,
    })
}
pub(crate) fn fade_alpha(opacity: f64, blackout: f64) -> Option<f32> {
    if opacity <= 0.002 {
        return None;
    }
    let fade = opacity * (1.0 - blackout).max(0.0);
    (fade > 0.002).then_some(fade as f32)
}
pub(crate) fn overlay_texture_size(display_width: f64, display_height: f64) -> (u32, u32) {
    let width_basis = display_width.max(1.0);
    let height_basis = display_height.max(1.0);
    let width = width_basis.min(1920.0).round().max(1.0);
    let height = (width * height_basis / width_basis).round().max(1.0);
    (width as u32, height as u32)
}
pub(crate) struct OverlayDraw<'a>(
    pub(crate) [f32; 4],
    pub(crate) [f32; 2],
    pub(crate) f32,
    pub(crate) &'a wgpu::TextureView,
    pub(crate) wgpu::LoadOp<wgpu::Color>,
);
pub(crate) struct TextOverlayPass {
    pub(crate) rasterizer: TextRasterizer,
    pub(crate) image: RasterImage,
    pub(crate) surface: TextSurface,
    pub(crate) quad: TextQuad,
    pub(crate) crop: Option<OverlayCrop>,
    pub(crate) fingerprints: Vec<u64>,
    pub(crate) cached: Vec<u64>,
}
impl TextOverlayPass {
    pub(crate) fn new(device: &wgpu::Device) -> Result<Self, RenderError> {
        Ok(Self {
            rasterizer: TextRasterizer::new()?,
            image: RasterImage::default(),
            surface: TextSurface::new(),
            quad: TextQuad::new(device),
            crop: None,
            fingerprints: Vec::new(),
            cached: Vec::new(),
        })
    }
    pub(crate) fn fingerprints_changed(&self) -> bool {
        self.fingerprints.len() != self.cached.len()
            || self
                .fingerprints
                .iter()
                .zip(&self.cached)
                .any(|(live, cached)| live != cached)
    }
    pub(crate) fn commit(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        // A recreated texture often reuses the old view's address, so the pointer-keyed
        // bind-group cache in `QuadPass` must be invalidated explicitly.
        if self.surface.upload(device, queue, &self.image) {
            self.quad.invalidate();
        }
        self.cached.clear();
        self.cached.extend_from_slice(&self.fingerprints);
    }
    pub(crate) fn draw(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        draw: OverlayDraw<'_>,
    ) {
        let (Some(view), Some(crop)) = (self.surface.view.as_ref(), self.crop.as_ref()) else {
            return;
        };
        let OverlayDraw(rect, resolution, opacity, target, load) = draw;
        let screen = crop.screen_rect(rect);
        self.quad.draw(
            queue, encoder, view, screen, resolution, opacity, target, load,
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn image(w: u32) -> RasterImage {
        RasterImage {
            width: w,
            height: w,
            pixels: vec![0; (w * w * 4) as usize],
        }
    }
    fn draw_hi(r: &TextRasterizer, image: &mut RasterImage, baseline: f64, shadow: bool) {
        r.draw_text(
            image,
            TextFace::Sans,
            32.0,
            "Hi",
            6.0,
            baseline,
            [1.0; 4],
            shadow,
        );
    }
    #[test]
    fn measures_draws_replays_and_buffers_cases() {
        let rasterizer = TextRasterizer::new().expect("bundled fonts");
        assert!(rasterizer.measure(TextFace::Sans, 32.0, "Hello") > 10.0);
        let mut canvas = image(64);
        canvas.rounded_rect(0.0, 0.0, 64.0, 64.0, 8.0, [0.5, 0.5, 0.5, 1.0], None);
        let baseline = rasterizer.middle_baseline(TextFace::Sans, 32.0, 32.0);
        draw_hi(&rasterizer, &mut canvas, baseline, false);
        assert!(canvas.pixels.iter().any(|value| *value > 200));
        let (mut first, mut second) = (image(64), image(64));
        draw_hi(&rasterizer, &mut first, 40.0, true);
        draw_hi(&rasterizer, &mut second, 40.0, true);
        assert_eq!(first.pixels, second.pixels);
        assert_eq!(parse_color("#ffffff"), [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(parse_color("#000"), [0.0, 0.0, 0.0, 1.0]);
        let color = parse_color("rgba(8, 10, 13, 0.78)");
        assert!((color[0] - 8.0 / 255.0).abs() < 1e-6 && (color[3] - 0.78).abs() < 1e-6);
        let hits = [(10.2, 20.8, 30.0, 40.0), (100.0, 5.0, 10.0, 10.0)];
        let crop = tight_crop(hits.into_iter(), 1920, 1080, 8).expect("crop");
        assert_eq!((crop.x, crop.y, crop.width, crop.height), (2, 0, 116, 69));
        assert!(tight_crop(std::iter::empty(), 100, 100, 4).is_none());
        assert_eq!(parse_hex_rgb("#0f0"), [0.0, 1.0, 0.0]);
        let mut image = image(4);
        let capacity = image.pixels.capacity();
        image.resize(4, 4);
        assert_eq!(capacity, image.pixels.capacity());
    }
    #[test]
    fn glyph_masks_reuse_quantized_origins_and_cap_bytes() {
        let rasterizer = TextRasterizer::new().expect("bundled fonts");
        let mut first = image(64);
        let mut second = image(64);
        draw_hi(&rasterizer, &mut first, 32.0, false);
        draw_hi(&rasterizer, &mut second, 33.0, false);
        let id = rasterizer
            .font(TextFace::Sans)
            .as_scaled(PxScale::from(32.0))
            .glyph_id('H');
        let mask = rasterizer.glyph_mask(TextFace::Sans, 32.0, id, 1, 1);
        assert_eq!(
            mask.alpha.len(),
            usize::from(mask.width) * usize::from(mask.height)
        );
        assert!(mask.alpha.iter().any(|value| *value > 0));
        let entries = {
            let cache = rasterizer.glyphs.lock().expect("glyph cache");
            assert!(cache.bytes > 0 && cache.bytes <= GLYPH_CACHE_BYTES);
            cache.entries.len()
        };
        // One pixel lower is the same quarter-pixel origin: no new masks.
        let mut third = image(64);
        draw_hi(&rasterizer, &mut third, 34.0, false);
        assert_eq!(
            rasterizer.glyphs.lock().expect("cache").entries.len(),
            entries
        );
    }
    #[test]
    fn glyph_cache_evicts_when_the_byte_cap_is_reached() {
        let mut cache = GlyphCache::default();
        for glyph in 0..40_u16 {
            let mask = Arc::new(GlyphMask {
                min_x: 0,
                min_y: 0,
                width: 256,
                height: 256,
                alpha: vec![255; 256 * 256],
            });
            cache.insert(
                GlyphKey {
                    face: 0,
                    glyph,
                    size_bits: 32.0_f32.to_bits(),
                    subpixel: 0,
                },
                mask,
            );
        }
        assert!(cache.bytes <= GLYPH_CACHE_BYTES);
        assert!(cache.entries.len() < 40);
    }
    #[test]
    fn reused_glyph_masks_still_draw_at_the_requested_position() {
        let rasterizer = TextRasterizer::new().expect("bundled fonts");
        let (mut left, mut shifted) = (image(64), image(64));
        rasterizer.draw_text(
            &mut left,
            TextFace::Sans,
            32.0,
            "H",
            6.0,
            40.0,
            [1.0; 4],
            false,
        );
        rasterizer.draw_text(
            &mut shifted,
            TextFace::Sans,
            32.0,
            "H",
            16.0,
            40.0,
            [1.0; 4],
            false,
        );
        let mut covered = 0;
        for y in 0..64 {
            for x in 0..54 {
                let a = left.pixels[(y * 64 + x) * 4 + 3];
                let b = shifted.pixels[(y * 64 + x + 10) * 4 + 3];
                assert_eq!(a, b, "glyph pixel ({x}, {y}) shifted by 10px");
                if a != 0 {
                    covered += 1;
                }
            }
        }
        assert!(covered > 10, "the glyph rendered");
    }
}
