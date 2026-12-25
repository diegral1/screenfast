//! Procedural stand-ins for real media, ported from `src/editor/preview/demoScene.ts`.
use ezdit_core::{AssetId, ClipId};
use ezdit_model::{Clip, ClipKind, Project};
use std::collections::HashSet;
const SCREEN_WIDTH: u32 = 1600;
const SCREEN_HEIGHT: u32 = 900;
const WEBCAM_WIDTH: u32 = 480;
const WEBCAM_HEIGHT: u32 = 360;
const CURSOR_WIDTH: u32 = 40;
const CURSOR_HEIGHT: u32 = 52;
type Rgba = [u8; 4];
/// A CPU-rendered RGBA frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DemoFrame {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Tightly packed RGBA8 pixels.
    pub pixels: Vec<u8>,
}
impl DemoFrame {
    /// Returns the frame size.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DemoTextureKey {
    Screen,
    Webcam,
}
pub(crate) fn demo_texture_key_for_clip(clip: &Clip) -> Option<DemoTextureKey> {
    if clip.media_id.is_some() {
        return None;
    }
    match clip.kind {
        ClipKind::Screen => Some(DemoTextureKey::Screen),
        ClipKind::Webcam => Some(DemoTextureKey::Webcam),
        ClipKind::Video | ClipKind::Image | ClipKind::Audio => None,
    }
}
/// Frame source for clips that carry no `mediaId`.
pub struct DemoFrameSource {
    screen: DemoFrame,
    webcam: DemoFrame,
    cursor: DemoFrame,
    screen_ids: HashSet<ClipId>,
    webcam_ids: HashSet<ClipId>,
}
impl DemoFrameSource {
    /// Creates a source rendering the fixture frames for `project`'s clips.
    pub fn new(project: &Project) -> Self {
        let mut source = Self {
            screen: draw_screen(),
            webcam: draw_webcam(),
            cursor: draw_cursor(),
            screen_ids: HashSet::new(),
            webcam_ids: HashSet::new(),
        };
        source.update(project);
        source
    }
    /// Re-reads which clips are still fixture-only after the document changes.
    pub fn update(&mut self, project: &Project) {
        self.screen_ids.clear();
        self.webcam_ids.clear();
        for track in &project.tracks {
            for clip in &track.clips {
                if let Some(key) = demo_texture_key_for_clip(clip) {
                    let set = match key {
                        DemoTextureKey::Screen => &mut self.screen_ids,
                        DemoTextureKey::Webcam => &mut self.webcam_ids,
                    };
                    set.insert(clip.id.clone());
                }
            }
        }
    }
    fn key(&self, asset_id: &AssetId) -> Option<DemoTextureKey> {
        let clip_id = ClipId::from(asset_id.as_str());
        if self.screen_ids.contains(&clip_id) {
            Some(DemoTextureKey::Screen)
        } else if self.webcam_ids.contains(&clip_id) {
            Some(DemoTextureKey::Webcam)
        } else {
            None
        }
    }
    /// Returns the fixture frame for `asset_id`, if it is fixture-backed.
    pub fn get_frame(&self, asset_id: &AssetId) -> Option<&DemoFrame> {
        match self.key(asset_id) {
            Some(DemoTextureKey::Screen) => Some(&self.screen),
            Some(DemoTextureKey::Webcam) => Some(&self.webcam),
            None => None,
        }
    }
    /// Returns the procedural cursor frame.
    pub fn cursor(&self) -> &DemoFrame {
        &self.cursor
    }
    /// Returns the stable texture key for `asset_id`, if fixture-backed.
    pub fn frame_key(&self, asset_id: &AssetId) -> Option<&'static str> {
        match self.key(asset_id) {
            Some(DemoTextureKey::Screen) => Some("demo-screen"),
            Some(DemoTextureKey::Webcam) => Some("demo-webcam"),
            None => None,
        }
    }
}
struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}
impl Canvas {
    fn new(width: u32, height: u32, color: Rgba) -> Self {
        let mut pixels = vec![0; (width * height * 4) as usize];
        pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .for_each(|p| p.copy_from_slice(&color));
        Self {
            width,
            height,
            pixels,
        }
    }
    fn pixel_mut(&mut self, x: i32, y: i32) -> Option<&mut [u8]> {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        let index = ((y as u32 * self.width + x as u32) * 4) as usize;
        self.pixels.get_mut(index..index + 4)
    }
    fn set(&mut self, x: i32, y: i32, color: Rgba) {
        if let Some(p) = self.pixel_mut(x, y) {
            p.copy_from_slice(&color);
        }
    }
    fn blend(&mut self, x: i32, y: i32, color: Rgba, alpha: f64) {
        let a = alpha.clamp(0.0, 1.0);
        if let Some(p) = self.pixel_mut(x, y) {
            for ch in 0..3 {
                let v = (f64::from(p[ch]) * (1.0 - a) + f64::from(color[ch]) * a).round();
                p[ch] = u8::try_from(v as i32).unwrap_or(255);
            }
            p[3] = 255;
        }
    }
    fn fill_rect(&mut self, x: f64, y: f64, w: f64, h: f64, color: Rgba) {
        let x0 = x.floor().max(0.0) as u32;
        let x1 = (x + w).ceil().min(f64::from(self.width)) as u32;
        let y0 = y.floor().max(0.0) as u32;
        let y1 = (y + h).ceil().min(f64::from(self.height)) as u32;
        for row in y0..y1 {
            let start = ((row * self.width + x0) * 4) as usize;
            let end = ((row * self.width + x1) * 4) as usize;
            if let Some(slice) = self.pixels.get_mut(start..end) {
                slice
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .for_each(|p| p.copy_from_slice(&color));
            }
        }
    }
    fn blend_rect(&mut self, x: f64, y: f64, w: f64, h: f64, color: Rgba, alpha: f64) {
        for py in y.floor() as i32..(y + h).ceil() as i32 {
            for px in x.floor() as i32..(x + w).ceil() as i32 {
                self.blend(px, py, color, alpha);
            }
        }
    }
    fn ellipse(
        &mut self,
        cx: f64,
        cy: f64,
        rx: f64,
        ry: f64,
        color: Rgba,
        mut inside: impl FnMut(f64, f64) -> bool,
    ) {
        for py in (cy - ry).floor() as i32..=(cy + ry).ceil() as i32 {
            for px in (cx - rx).floor() as i32..=(cx + rx).ceil() as i32 {
                if inside(f64::from(px) + 0.5 - cx, f64::from(py) + 0.5 - cy) {
                    self.set(px, py, color);
                }
            }
        }
    }
    fn fill_circle(&mut self, cx: f64, cy: f64, r: f64, color: Rgba) {
        self.ellipse(cx, cy, r, r, color, |dx, dy| dx * dx + dy * dy <= r * r);
    }
    fn stroke_circle(&mut self, cx: f64, cy: f64, r: f64, thickness: f64, color: Rgba) {
        let (inner, outer) = ((r - thickness * 0.5).max(0.0), r + thickness * 0.5);
        self.ellipse(cx, cy, outer, outer, color, |dx, dy| {
            let d = (dx * dx + dy * dy).sqrt();
            (inner..=outer).contains(&d)
        });
    }
    fn fill_ellipse(&mut self, cx: f64, cy: f64, rx: f64, ry: f64, color: Rgba) {
        self.ellipse(cx, cy, rx, ry, color, |dx, dy| {
            let (nx, ny) = (dx / rx.max(f64::EPSILON), dy / ry.max(f64::EPSILON));
            nx * nx + ny * ny <= 1.0
        });
    }
    fn fill_polygon(&mut self, points: &[(f64, f64)], color: Rgba) {
        let Some(first) = points.first() else { return };
        let (min_y, max_y) = points
            .iter()
            .fold((first.1, first.1), |(lo, hi), p| (lo.min(p.1), hi.max(p.1)));
        for py in min_y.floor() as i32..=max_y.ceil() as i32 {
            let scan_y = f64::from(py) + 0.5;
            let mut crossings: Vec<f64> = Vec::new();
            let mut previous = points[points.len() - 1];
            for &current in points {
                let (x1, y1) = previous;
                let (x2, y2) = current;
                if (y1 > scan_y) != (y2 > scan_y) {
                    crossings.push(x1 + (scan_y - y1) / (y2 - y1) * (x2 - x1));
                }
                previous = current;
            }
            crossings.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            for pair in crossings.as_chunks::<2>().0 {
                for px in pair[0].floor() as i32..=pair[1].ceil() as i32 {
                    self.set(px, py, color);
                }
            }
        }
    }
    fn vertical_gradient(&mut self, top: Rgba, bottom: Rgba) {
        for y in 0..self.height {
            let t = if self.height <= 1 {
                0.0
            } else {
                f64::from(y) / f64::from(self.height - 1)
            };
            let color = lerp_color(top, bottom, t);
            let row = &mut self.pixels
                [(y * self.width * 4) as usize..((y + 1) * self.width * 4) as usize];
            row.as_chunks_mut::<4>()
                .0
                .iter_mut()
                .for_each(|p| p.copy_from_slice(&color));
        }
    }
    fn finish(self) -> DemoFrame {
        DemoFrame {
            width: self.width,
            height: self.height,
            pixels: self.pixels,
        }
    }
}
fn lerp_color(from: Rgba, to: Rgba, t: f64) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let mut out = [0_u8; 4];
    for ch in 0..3 {
        let v = (f64::from(from[ch]) + (f64::from(to[ch]) - f64::from(from[ch])) * t).round();
        out[ch] = u8::try_from(v as i32).unwrap_or(255);
    }
    out[3] = 255;
    out
}
const BG_TOP: Rgba = [0x14, 0x14, 0x12, 255];
const BG_BOTTOM: Rgba = [0x08, 0x08, 0x07, 255];
const CHROME: Rgba = [0x0c, 0x0c, 0x0b, 255];
const BORDER: Rgba = [0x26, 0x25, 0x21, 255];
const MUTED: Rgba = [0x82, 0x7c, 0x72, 255];
const BONE: Rgba = [0xd3, 0xd0, 0xc8, 255];
const STEEL: Rgba = [0xa9, 0xbc, 0xc9, 255];
fn draw_screen() -> DemoFrame {
    let mut c = Canvas::new(SCREEN_WIDTH, SCREEN_HEIGHT, BG_TOP);
    c.vertical_gradient(BG_TOP, BG_BOTTOM);
    // (x, y, w, h, color) rects: chrome, rail, sidebar, terminal, in paint order.
    let (sw, sh) = (f64::from(SCREEN_WIDTH), f64::from(SCREEN_HEIGHT));
    for &(x, y, w, h, color) in &[
        (0.0, 0.0, sw, 56.0, CHROME),
        (0.0, 55.0, sw, 1.0, BORDER),
        (140.0, 20.0, 360.0, 4.0, MUTED),
        (0.0, 56.0, 64.0, sh, CHROME),
        (64.0, 56.0, 250.0, sh, CHROME),
        (88.0, 90.0, 90.0, 4.0, MUTED),
        (314.0, 690.0, 1286.0, 210.0, CHROME),
        (314.0, 690.0, 1286.0, 1.0, BORDER),
        (340.0, 720.0, 260.0, 5.0, STEEL),
        (340.0, 750.0, 180.0, 5.0, [0x8f, 0xae, 0x96, 255]),
        (340.0, 780.0, 340.0, 4.0, MUTED),
    ] {
        c.fill_rect(x, y, w, h, color);
    }
    for i in 0..6 {
        c.fill_rect(
            20.0,
            90.0 + i as f64 * 54.0,
            24.0,
            24.0,
            if i == 0 { STEEL } else { BORDER },
        );
    }
    for (i, color) in [MUTED, BONE, STEEL].iter().enumerate() {
        c.fill_circle(36.0 + i as f64 * 26.0, 28.0, 7.0, *color);
    }
    // Sidebar files: indent depth pattern down the list.
    for (i, depth) in [0, 1, 2, 1, 2, 3, 2, 3, 2, 3, 2, 3].iter().enumerate() {
        let color = if *depth >= 3 { MUTED } else { BONE };
        c.fill_rect(
            88.0 + f64::from(*depth) * 18.0,
            96.0 + i as f64 * 14.0,
            120.0,
            3.0,
            color,
        );
    }
    // Code tokens: (line, offset, width, color) with gutter marks.
    for (line, off, w, color) in [
        (0.0, 2.0, 120.0, STEEL),
        (1.0, 180.0, 300.0, MUTED),
        (2.0, 360.0, 90.0, BONE),
        (3.0, 90.0, 150.0, STEEL),
        (4.0, 240.0, 260.0, MUTED),
        (5.0, 360.0, 60.0, BONE),
        (6.0, 90.0, 220.0, STEEL),
        (7.0, 220.0, 140.0, MUTED),
    ] {
        c.fill_rect(318.0, 120.0 + line * 30.0, 34.0, 4.0, BORDER);
        c.fill_rect(344.0 + off, 120.0 + line * 30.0, w, 10.0, color);
    }
    c.fill_circle(1540.0, 28.0, 10.0, STEEL);
    c.finish()
}
fn draw_webcam() -> DemoFrame {
    let mut c = Canvas::new(WEBCAM_WIDTH, WEBCAM_HEIGHT, BG_BOTTOM);
    c.vertical_gradient([0x2a, 0x28, 0x24, 255], BG_BOTTOM);
    c.stroke_circle(240.0, 186.0, 118.0, 2.0, [0x7a, 0x86, 0x8f, 255]);
    c.fill_ellipse(240.0, 390.0, 190.0, 150.0, [0x1b, 0x1b, 0x18, 255]);
    c.fill_ellipse(240.0, 168.0, 74.0, 92.0, [0x2c, 0x2a, 0x26, 255]);
    c.blend_rect(196.0, 114.0, 44.0, 68.0, [0xf2, 0xef, 0xe9, 255], 0.18);
    c.blend_rect(18.0, 18.0, 92.0, 30.0, [0x05, 0x08, 0x0c, 255], 0.62);
    c.fill_rect(34.0, 30.0, 6.0, 6.0, [0xe9, 0xe4, 0xd8, 255]);
    c.fill_rect(48.0, 30.0, 30.0, 5.0, [0xe9, 0xe4, 0xd8, 255]);
    c.finish()
}
fn draw_cursor() -> DemoFrame {
    let mut c = Canvas::new(CURSOR_WIDTH, CURSOR_HEIGHT, [0, 0, 0, 0]);
    let arrow = [
        (6.0, 4.0),
        (32.0, 28.0),
        (19.0, 30.0),
        (26.0, 45.0),
        (19.0, 48.0),
        (12.0, 33.0),
        (4.0, 42.0),
    ];
    c.fill_polygon(&arrow, [255, 255, 255, 255]);
    c.finish()
}
