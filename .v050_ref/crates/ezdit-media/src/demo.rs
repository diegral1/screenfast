//! Procedural stand-ins for real captured media, ported from `src/editor/preview/demoScene.ts`.
//!
//! The demo source produces CPU RGBA frames for clips that carry no `mediaId`. Real media always
//! asks the media engine, so fixtures can never shadow a decoded file.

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
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

/// Which fixture texture a clip uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemoTextureKey {
    /// The fake editor window.
    Screen,
    /// The fake webcam feed.
    Webcam,
}

/// A fixture layer used by the demo preview before real media exists.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemoLayer {
    /// Layer name.
    pub id: &'static str,
    /// X in project pixels.
    pub x: f64,
    /// Y in project pixels.
    pub y: f64,
    /// Width in project pixels.
    pub width: f64,
    /// Height in project pixels.
    pub height: f64,
    /// Scale multiplier.
    pub scale: f64,
    /// Opacity.
    pub opacity: f64,
    /// Corner radius.
    pub radius: f64,
}

/// Fixture the clip uses, or `None` once it references real media.
#[must_use]
pub fn demo_texture_key_for_clip(clip: &Clip) -> Option<DemoTextureKey> {
    if clip.media_id.is_some() {
        return None;
    }
    match clip.kind {
        ClipKind::Screen => Some(DemoTextureKey::Screen),
        ClipKind::Webcam => Some(DemoTextureKey::Webcam),
        ClipKind::Video | ClipKind::Image | ClipKind::Audio => None,
    }
}

/// Every fixture-backed clip id in the document.
#[must_use]
pub fn demo_texture_keys(project: &Project) -> Vec<(ClipId, DemoTextureKey)> {
    let mut keys = Vec::new();
    for track in &project.tracks {
        for clip in &track.clips {
            if let Some(key) = demo_texture_key_for_clip(clip) {
                keys.push((clip.id.clone(), key));
            }
        }
    }
    keys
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
    /// Builds the procedural textures for a project.
    #[must_use]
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
                match demo_texture_key_for_clip(clip) {
                    Some(DemoTextureKey::Screen) => {
                        self.screen_ids.insert(clip.id.clone());
                    }
                    Some(DemoTextureKey::Webcam) => {
                        self.webcam_ids.insert(clip.id.clone());
                    }
                    None => {}
                }
            }
        }
    }

    /// Returns the fixture frame for a clip id, if it is still fixture-backed.
    #[must_use]
    pub fn get_frame(&self, asset_id: &AssetId) -> Option<&DemoFrame> {
        let clip_id = ClipId::from(asset_id.as_str());
        if self.screen_ids.contains(&clip_id) {
            Some(&self.screen)
        } else if self.webcam_ids.contains(&clip_id) {
            Some(&self.webcam)
        } else {
            None
        }
    }

    /// Returns the prepared cursor sprite.
    #[must_use]
    pub fn cursor(&self) -> &DemoFrame {
        &self.cursor
    }

    /// Returns the stable frame key for a clip, mirroring `FrameSource::frameKey`.
    #[must_use]
    pub fn frame_key(&self, asset_id: &AssetId) -> Option<&'static str> {
        let clip_id = ClipId::from(asset_id.as_str());
        if self.screen_ids.contains(&clip_id) {
            Some("demo-screen")
        } else if self.webcam_ids.contains(&clip_id) {
            Some("demo-webcam")
        } else {
            None
        }
    }
}

const CURSOR_PATH: [(f64, f64); 6] = [
    (660.0, 420.0),
    (940.0, 460.0),
    (1240.0, 610.0),
    (1110.0, 820.0),
    (620.0, 700.0),
    (520.0, 470.0),
];

fn smoothstep(t: f64) -> f64 {
    let clamped = t.clamp(0.0, 1.0);
    clamped * clamped * (3.0 - 2.0 * clamped)
}

/// Loops the fixture cursor around a fixed path.
#[must_use]
pub fn cursor_position(time: f64) -> (f64, f64) {
    let segments = CURSOR_PATH.len();
    let cursor = ((time % 12.0) / 12.0) * segments as f64;
    let index = (cursor.floor() as usize) % segments;
    let next = (index + 1) % segments;
    let from = CURSOR_PATH[index];
    let to = CURSOR_PATH[next];
    let t = smoothstep(cursor - cursor.floor());
    (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
}

/// The same layer list feeds preview and export, just at different resolutions.
#[must_use]
pub fn build_demo_layers(time: f64) -> Vec<DemoLayer> {
    let (cx, cy) = cursor_position(time);
    let screen_zoom = 1.0 + 0.012 * (time * 0.35).sin();
    vec![
        DemoLayer {
            id: "screen",
            x: 160.0,
            y: 90.0,
            width: 1600.0,
            height: 900.0,
            scale: screen_zoom,
            opacity: 1.0,
            radius: 18.0,
        },
        DemoLayer {
            id: "webcam",
            x: 1274.0,
            y: 642.0,
            width: 446.0,
            height: 334.0,
            scale: 1.0 + 0.015 * (time * 0.8 + 1.2).sin(),
            opacity: 1.0,
            radius: 26.0,
        },
        DemoLayer {
            id: "cursor",
            x: cx,
            y: cy,
            width: 36.0,
            height: 47.0,
            scale: 1.0,
            opacity: 1.0,
            radius: 0.0,
        },
    ]
}

struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Canvas {
    fn new(width: u32, height: u32, color: Rgba) -> Self {
        let mut pixels = vec![0; (width * height * 4) as usize];
        let mut index = 0;
        while index + 4 <= pixels.len() {
            if let Some(pixel) = pixels.get_mut(index..index + 4) {
                pixel.copy_from_slice(&color);
            }
            index += 4;
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    fn set(&mut self, x: i32, y: i32, color: Rgba) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let index = ((y as u32 * self.width + x as u32) * 4) as usize;
        if let Some(pixel) = self.pixels.get_mut(index..index + 4) {
            pixel.copy_from_slice(&color);
        }
    }

    fn blend(&mut self, x: i32, y: i32, color: Rgba, alpha: f64) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let index = ((y as u32 * self.width + x as u32) * 4) as usize;
        if let Some(pixel) = self.pixels.get_mut(index..index + 4) {
            let a = alpha.clamp(0.0, 1.0);
            for channel in 0..3 {
                let existing = f64::from(pixel[channel]);
                let incoming = f64::from(color[channel]);
                pixel[channel] = (existing * (1.0 - a) + incoming * a).round() as u8;
            }
            pixel[3] = 255;
        }
    }

    fn fill_rect(&mut self, x: f64, y: f64, width: f64, height: f64, color: Rgba) {
        let left = x.floor() as i32;
        let top = y.floor() as i32;
        let right = (x + width).ceil() as i32;
        let bottom = (y + height).ceil() as i32;
        for py in top..bottom {
            for px in left..right {
                self.set(px, py, color);
            }
        }
    }

    fn blend_rect(&mut self, x: f64, y: f64, width: f64, height: f64, color: Rgba, alpha: f64) {
        let left = x.floor() as i32;
        let top = y.floor() as i32;
        let right = (x + width).ceil() as i32;
        let bottom = (y + height).ceil() as i32;
        for py in top..bottom {
            for px in left..right {
                self.blend(px, py, color, alpha);
            }
        }
    }

    fn fill_circle(&mut self, cx: f64, cy: f64, radius: f64, color: Rgba) {
        let left = (cx - radius).floor() as i32;
        let right = (cx + radius).ceil() as i32;
        let top = (cy - radius).floor() as i32;
        let bottom = (cy + radius).ceil() as i32;
        let radius_squared = radius * radius;
        for py in top..bottom {
            for px in left..right {
                let dx = f64::from(px) + 0.5 - cx;
                let dy = f64::from(py) + 0.5 - cy;
                if dx * dx + dy * dy <= radius_squared {
                    self.set(px, py, color);
                }
            }
        }
    }

    fn stroke_circle(&mut self, cx: f64, cy: f64, radius: f64, thickness: f64, color: Rgba) {
        let left = (cx - radius - thickness).floor() as i32;
        let right = (cx + radius + thickness).ceil() as i32;
        let top = (cy - radius - thickness).floor() as i32;
        let bottom = (cy + radius + thickness).ceil() as i32;
        let inner = (radius - thickness * 0.5).max(0.0);
        let outer = radius + thickness * 0.5;
        for py in top..bottom {
            for px in left..right {
                let dx = f64::from(px) + 0.5 - cx;
                let dy = f64::from(py) + 0.5 - cy;
                let distance = (dx * dx + dy * dy).sqrt();
                if distance >= inner && distance <= outer {
                    self.set(px, py, color);
                }
            }
        }
    }

    fn fill_ellipse(&mut self, cx: f64, cy: f64, rx: f64, ry: f64, color: Rgba) {
        let left = (cx - rx).floor() as i32;
        let right = (cx + rx).ceil() as i32;
        let top = (cy - ry).floor() as i32;
        let bottom = (cy + ry).ceil() as i32;
        for py in top..bottom {
            for px in left..right {
                let dx = (f64::from(px) + 0.5 - cx) / rx.max(f64::EPSILON);
                let dy = (f64::from(py) + 0.5 - cy) / ry.max(f64::EPSILON);
                if dx * dx + dy * dy <= 1.0 {
                    self.set(px, py, color);
                }
            }
        }
    }

    fn fill_polygon(&mut self, points: &[(f64, f64)], color: Rgba) {
        let Some(first) = points.first() else {
            return;
        };
        let mut min_y = first.1;
        let mut max_y = first.1;
        for (_, y) in points {
            min_y = min_y.min(*y);
            max_y = max_y.max(*y);
        }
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
                let left = pair[0].floor() as i32;
                let right = pair[1].ceil() as i32;
                for px in left..=right {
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
            for x in 0..self.width {
                self.set(x as i32, y as i32, color);
            }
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
    let mut out = [0u8; 4];
    for channel in 0..3 {
        out[channel] = (f64::from(from[channel])
            + (f64::from(to[channel]) - f64::from(from[channel])) * t)
            .round() as u8;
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
    let mut canvas = Canvas::new(SCREEN_WIDTH, SCREEN_HEIGHT, BG_TOP);
    canvas.vertical_gradient(BG_TOP, BG_BOTTOM);

    // Window chrome.
    canvas.fill_rect(0.0, 0.0, f64::from(SCREEN_WIDTH), 56.0, CHROME);
    canvas.fill_rect(0.0, 55.0, f64::from(SCREEN_WIDTH), 1.0, BORDER);
    for (index, color) in [MUTED, BONE, STEEL].iter().enumerate() {
        canvas.fill_circle(36.0 + index as f64 * 26.0, 28.0, 7.0, *color);
    }
    canvas.fill_rect(140.0, 20.0, 360.0, 4.0, MUTED);

    // Activity rail.
    canvas.fill_rect(0.0, 56.0, 64.0, f64::from(SCREEN_HEIGHT), CHROME);
    for index in 0..6 {
        let color = if index == 0 { STEEL } else { BORDER };
        canvas.fill_rect(20.0, 90.0 + index as f64 * 54.0, 24.0, 24.0, color);
    }

    // Sidebar.
    canvas.fill_rect(64.0, 56.0, 250.0, f64::from(SCREEN_HEIGHT), CHROME);
    canvas.fill_rect(88.0, 90.0, 90.0, 4.0, MUTED);
    let files = [
        (96.0, 0),
        (110.0, 1),
        (124.0, 2),
        (138.0, 1),
        (152.0, 2),
        (166.0, 3),
        (180.0, 2),
        (194.0, 1),
        (208.0, 2),
        (222.0, 3),
        (236.0, 2),
    ];
    for (y, depth) in files {
        let color = if depth >= 3 { MUTED } else { BONE };
        canvas.fill_rect(88.0 + f64::from(depth) * 18.0, y, 120.0, 3.0, color);
    }

    // Code area: line-number gutter and coloured token runs.
    let code = [
        (0.0, 2.0, 120.0, STEEL),
        (1.0, 180.0, 300.0, MUTED),
        (2.0, 360.0, 90.0, BONE),
        (3.0, 90.0, 150.0, STEEL),
        (4.0, 240.0, 260.0, MUTED),
        (5.0, 360.0, 60.0, BONE),
        (6.0, 90.0, 220.0, STEEL),
        (7.0, 220.0, 140.0, MUTED),
    ];
    for (line, offset, width, color) in code {
        let y = 120.0 + line * 30.0;
        canvas.fill_rect(318.0, y, 34.0, 4.0, BORDER);
        canvas.fill_rect(344.0 + offset, y, width, 10.0, color);
    }

    // Terminal.
    let terminal_top = 690.0;
    canvas.fill_rect(314.0, terminal_top, 1286.0, 210.0, CHROME);
    canvas.fill_rect(314.0, terminal_top, 1286.0, 1.0, BORDER);
    canvas.fill_rect(340.0, terminal_top + 30.0, 260.0, 5.0, STEEL);
    canvas.fill_rect(
        340.0,
        terminal_top + 60.0,
        180.0,
        5.0,
        [0x8f, 0xae, 0x96, 255],
    );
    canvas.fill_rect(340.0, terminal_top + 90.0, 340.0, 4.0, MUTED);

    // Brand mark.
    canvas.fill_circle(1540.0, 28.0, 10.0, STEEL);

    canvas.finish()
}

fn draw_webcam() -> DemoFrame {
    let mut canvas = Canvas::new(WEBCAM_WIDTH, WEBCAM_HEIGHT, BG_BOTTOM);
    canvas.vertical_gradient([0x2a, 0x28, 0x24, 255], BG_BOTTOM);

    // Soft ring light.
    canvas.stroke_circle(240.0, 186.0, 118.0, 2.0, [0x7a, 0x86, 0x8f, 255]);

    // Shoulders and head.
    canvas.fill_ellipse(240.0, 390.0, 190.0, 150.0, [0x1b, 0x1b, 0x18, 255]);
    canvas.fill_ellipse(240.0, 168.0, 74.0, 92.0, [0x2c, 0x2a, 0x26, 255]);
    canvas.blend_rect(196.0, 114.0, 44.0, 68.0, [0xf2, 0xef, 0xe9, 255], 0.18);

    // Cam badge.
    canvas.blend_rect(18.0, 18.0, 92.0, 30.0, [0x05, 0x08, 0x0c, 255], 0.62);
    canvas.fill_rect(34.0, 30.0, 6.0, 6.0, [0xe9, 0xe4, 0xd8, 255]);
    canvas.fill_rect(48.0, 30.0, 30.0, 5.0, [0xe9, 0xe4, 0xd8, 255]);

    canvas.finish()
}

fn draw_cursor() -> DemoFrame {
    let mut canvas = Canvas::new(CURSOR_WIDTH, CURSOR_HEIGHT, [0, 0, 0, 0]);
    let arrow = [
        (6.0, 4.0),
        (32.0, 28.0),
        (19.0, 30.0),
        (26.0, 45.0),
        (19.0, 48.0),
        (12.0, 33.0),
        (4.0, 42.0),
    ];
    canvas.fill_polygon(&arrow, [255, 255, 255, 255]);
    canvas.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ezdit_model::{Clip, ClipKind, Project, ProjectId, Track, TrackKind, Transform};

    fn clip(id: &str, kind: ClipKind, media: Option<&str>) -> Clip {
        Clip {
            id: ClipId::from(id),
            name: id.to_owned(),
            kind,
            start: 0.0,
            duration: 5.0,
            source_in: 0.0,
            media_id: media.map(AssetId::from),
            transform: Transform::default(),
            keyframes: Default::default(),
            volume: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            video_fade_in: 0.0,
            video_fade_out: 0.0,
            crossfade: None,
            muted: false,
            effects: Default::default(),
            shadow: None,
            crop: None,
            mask: None,
            frame: None,
            extra: Default::default(),
        }
    }

    fn project(clips: Vec<Clip>) -> Project {
        let mut project = Project::blank(ProjectId::from("p"), "Demo");
        project.tracks.push(Track {
            id: ezdit_core::TrackId::from("t"),
            kind: TrackKind::Video,
            name: "Video".to_owned(),
            muted: false,
            locked: false,
            clips,
            extra: Default::default(),
        });
        project
    }

    #[test]
    fn fixtures_are_only_used_without_media() {
        let plain = clip("c", ClipKind::Screen, None);
        assert_eq!(
            demo_texture_key_for_clip(&plain),
            Some(DemoTextureKey::Screen)
        );
        let real = clip("c", ClipKind::Screen, Some("asset"));
        assert_eq!(demo_texture_key_for_clip(&real), None);
    }

    #[test]
    fn source_serves_the_right_frames() {
        let project = project(vec![
            clip("screen", ClipKind::Screen, None),
            clip("webcam", ClipKind::Webcam, None),
        ]);
        let source = DemoFrameSource::new(&project);
        assert_eq!(
            source
                .get_frame(&AssetId::from("screen"))
                .map(DemoFrame::size),
            Some((SCREEN_WIDTH, SCREEN_HEIGHT))
        );
        assert_eq!(
            source
                .get_frame(&AssetId::from("webcam"))
                .map(DemoFrame::size),
            Some((WEBCAM_WIDTH, WEBCAM_HEIGHT))
        );
        assert!(source.get_frame(&AssetId::from("missing")).is_none());
    }

    #[test]
    fn cursor_path_stays_in_bounds() {
        for step in 0..120 {
            let (x, y) = cursor_position(f64::from(step) * 0.1);
            assert!((0.0..=1600.0).contains(&x));
            assert!((0.0..=900.0).contains(&y));
        }
    }

    #[test]
    fn demo_layers_are_stable() {
        let layers = build_demo_layers(0.0);
        assert_eq!(layers.len(), 3);
        assert_eq!(layers[0].id, "screen");
    }
}
