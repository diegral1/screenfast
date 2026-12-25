//! Cursor vision fallback: frame differencing proposes candidates, then a template
use ezdit_core::CursorShape;
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};
#[derive(Clone, Debug, PartialEq, Eq)]
/// A frame in RGBA8, as delivered by the capture pipeline.
pub struct Frame {
    /// Tightly packed RGBA bytes, `width * height * 4` long.
    pub data: Vec<u8>,
    /// Frame width in pixels.
    pub width: usize,
    /// Frame height in pixels.
    pub height: usize,
}
/// A downscaled grayscale working frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GrayFrame {
    /// Tightly packed RGBA bytes, `width * height * 4` long.
    pub data: Vec<f32>,
    /// Frame width in pixels.
    pub width: usize,
    /// Frame height in pixels.
    pub height: usize,
    /// Downscale factor applied to the input frame.
    pub factor: usize,
}
/// One cursor hit in a frame.
#[derive(Clone, Debug, PartialEq)]
pub struct CursorDetection {
    /// Normalized `(0..=1)` position of the cursor hotspot in the full frame.
    pub x: f64,
    /// Normalized `(0..=1)` position of the cursor hotspot in the full frame.
    pub y: f64,
    /// [`CursorShape::Other`]; use `template_name` for the exact theme shape.
    pub shape: CursorShape,
    /// Template correlation confidence in `0..=1`.
    pub confidence: f64,
    /// Matched template scale relative to the 16 px base sprite.
    pub scale: f64,
    /// Hotspot x as a fraction of the matched template sprite.
    pub hotspot_x: f64,
    /// Hotspot y as a fraction of the matched template sprite.
    pub hotspot_y: f64,
    /// `xterm`, `hand2`), or the built-in silhouette name for fallback templates.
    pub template_name: String,
    /// [`CursorDetector::erasure_mask`] for exact-mask erasure.
    pub bank_index: Option<u32>,
    /// Matched template width in working-frame pixels.
    pub width_px: f64,
    /// Matched template height in working-frame pixels.
    pub height_px: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
/// Detector tuning. Fill the rest with [`Default`].
pub struct CursorVisionOptions {
    /// Longest edge of the working grayscale frame.
    pub max_width: usize,
    /// Minimum correlation score to accept a detection.
    pub min_confidence: f64,
    /// Per-pixel luma change that counts as motion.
    pub diff_threshold: f32,
    /// Minimum connected-component area in working pixels.
    pub min_area: usize,
    /// Maximum motion candidates scored per frame.
    pub max_candidates: usize,
    /// Local search radius around each candidate, in working pixels.
    pub search_radius: i32,
}
const DEFAULT_MAX_WIDTH: usize = 960;
const DEFAULT_MIN_CONFIDENCE: f64 = 0.55;
const DEFAULT_DIFF_THRESHOLD: f32 = 14.0;
const DEFAULT_MIN_AREA: usize = 4;
const DEFAULT_MAX_CANDIDATES: usize = 4;
const DEFAULT_SEARCH_RADIUS: i32 = 12;
const DEFAULT_OPTS: CursorVisionOptions = CursorVisionOptions {
    max_width: DEFAULT_MAX_WIDTH,
    min_confidence: DEFAULT_MIN_CONFIDENCE,
    diff_threshold: DEFAULT_DIFF_THRESHOLD,
    min_area: DEFAULT_MIN_AREA,
    max_candidates: DEFAULT_MAX_CANDIDATES,
    search_radius: DEFAULT_SEARCH_RADIUS,
};
impl Default for CursorVisionOptions {
    fn default() -> Self {
        DEFAULT_OPTS
    }
}
/// Xcursor/CSS cursor names in load priority order (canonical alias first).
pub const CURSOR_NAME_PRIORITY: &[&str] = &[
    "left_ptr",
    "default",
    "arrow",
    "top_left_arrow",
    "xterm",
    "text",
    "ibeam",
    "vertical-text",
    "hand2",
    "pointer",
    "pointing_hand",
    "link",
    "grab",
    "hand1",
    "openhand",
    "grabbing",
    "closedhand",
    "sb_h_double_arrow",
    "ew-resize",
    "col-resize",
    "h_double_arrow",
    "size_hor",
    "size-hor",
    "split_h",
    "sb_v_double_arrow",
    "ns-resize",
    "row-resize",
    "size_ver",
    "size-ver",
    "split_v",
    "v_double_arrow",
    "double_arrow",
    "bd_double_arrow",
    "nwse-resize",
    "size_fdiag",
    "fd_double_arrow",
    "nesw-resize",
    "size_bdiag",
    "move",
    "fleur",
    "all-scroll",
    "size_all",
    "crosshair",
    "cross",
    "plus",
    "cell",
    "not-allowed",
    "crossed_circle",
    "circle",
    "forbidden",
    "wait",
    "watch",
    "progress",
    "left_ptr_watch",
    "n-resize",
    "s-resize",
    "e-resize",
    "w-resize",
    "ne-resize",
    "nw-resize",
    "se-resize",
    "sw-resize",
    "top_side",
    "bottom_side",
    "left_side",
    "right_side",
    "sb_left_arrow",
    "sb_right_arrow",
    "sb_up_arrow",
    "sb_down_arrow",
    "help",
    "question_arrow",
    "left_ptr_help",
    "whats_this",
    "zoom-in",
    "zoom-out",
    "context-menu",
    "copy",
    "dnd-copy",
    "alias",
    "dnd-link",
    "no-drop",
    "dnd_no_drop",
    "vertical_resize",
    "horizontal_resize",
];
/// One decoded Xcursor image (a single nominal size, first animation frame).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XcursorImage {
    /// Canonical cursor name this image was loaded under.
    pub name: String,
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Hotspot x in image pixels.
    pub xhot: u32,
    /// Hotspot y in image pixels.
    pub yhot: u32,
    /// Straight RGBA8 pixels, `width * height * 4` long.
    pub pixels_rgba: Vec<u8>,
}
impl XcursorImage {
    pub(crate) fn hotspot(&self) -> (f64, f64) {
        let f = |h: u32, s: u32| {
            if s > 0 {
                f64::from(h) / f64::from(s)
            } else {
                0.0
            }
        };
        (f(self.xhot, self.width), f(self.yhot, self.height))
    }
    pub(crate) fn content_hash(&self) -> u64 {
        let dims = [self.width, self.height, self.xhot, self.yhot]
            .into_iter()
            .map(u64::from);
        dims.chain(self.pixels_rgba.iter().map(|&b| u64::from(b)))
            .fold(0xcbf2_9ce4_8422_2325_u64, |h, v| {
                (h ^ v).wrapping_mul(0x0000_0100_0000_01b3)
            })
    }
}
/// Classifies an Xcursor/CSS cursor name into the coarse core shape enum.
pub fn classify_cursor_name(name: &str) -> CursorShape {
    match name {
        "left_ptr" | "default" | "arrow" | "top_left_arrow" => CursorShape::Arrow,
        "hand2" | "pointer" | "pointing_hand" | "link" => CursorShape::Pointer,
        "xterm" | "text" | "ibeam" => CursorShape::Text,
        "grab" | "hand1" | "openhand" => CursorShape::Grab,
        "grabbing" | "closedhand" => CursorShape::Grabbing,
        "crosshair" | "cross" | "plus" | "cell" | "tcross" => CursorShape::Crosshair,
        _ => CursorShape::Other,
    }
}
fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    bytes
        .get(offset..offset + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
pub(crate) fn parse_xcursor(name: &str, bytes: &[u8], preferred_size: u32) -> Option<XcursorImage> {
    if bytes.get(0..4)? != b"Xcur" {
        return None;
    }
    let header_size = read_u32(bytes, 4)? as usize;
    let toc_count = read_u32(bytes, 12)? as usize;
    if toc_count == 0 || toc_count > 4096 || header_size < 16 {
        return None;
    }
    let mut best: Option<(u32, u32, u32, u32, u32, usize)> = None;
    for index in 0..toc_count {
        let entry = header_size + index * 12;
        if read_u32(bytes, entry)? != 0xfffd_0002 {
            continue;
        }
        let nominal = read_u32(bytes, entry + 4)?;
        let position = read_u32(bytes, entry + 8)? as usize;
        let chunk_header = read_u32(bytes, position)? as usize;
        if chunk_header < 36 {
            continue;
        }
        let mut f = [0_u32; 4];
        for (slot, offset) in f.iter_mut().zip([16, 20, 24, 28]) {
            *slot = read_u32(bytes, position + offset)?;
        }
        let (width, height, xhot, yhot) = (f[0], f[1], f[2], f[3]);
        if width == 0 || height == 0 || width > 512 || height > 512 {
            continue;
        }
        let pixels_at = position + chunk_header;
        if bytes.len() < pixels_at + (width as usize) * (height as usize) * 4 {
            continue;
        }
        let distance = nominal.abs_diff(preferred_size.max(1));
        if best.is_none_or(|(d, ..)| distance < d) {
            best = Some((distance, width, height, xhot, yhot, pixels_at));
        }
    }
    let (_, width, height, xhot, yhot, pixels_at) = best?;
    let count = (width as usize) * (height as usize);
    let src = bytes.get(pixels_at..pixels_at + count * 4)?;
    let mut pixels_rgba = Vec::with_capacity(count * 4);
    for p in src.as_chunks::<4>().0 {
        let v = u32::from_le_bytes(*p);
        pixels_rgba.push(((v >> 16) & 0xff) as u8);
        pixels_rgba.push(((v >> 8) & 0xff) as u8);
        pixels_rgba.push((v & 0xff) as u8);
        pixels_rgba.push(((v >> 24) & 0xff) as u8);
    }
    Some(XcursorImage {
        name: name.to_owned(),
        width,
        height,
        xhot: xhot.min(width - 1),
        yhot: yhot.min(height - 1),
        pixels_rgba,
    })
}
fn block_range(i: usize, src: usize, dst: usize) -> (usize, usize) {
    let lo = i * src / dst;
    (lo, ((i + 1) * src).div_ceil(dst).max(lo + 1).min(src))
}
fn image_pixel(data: &[u8], sw: usize, x: usize, y: usize) -> Option<f64> {
    let at = (y * sw + x) * 4;
    if data.get(at + 3).copied().unwrap_or(0) < 64 {
        return None;
    }
    let c = |o: usize| f64::from(data.get(at + o).copied().unwrap_or(0));
    Some(0.299 * c(0) + 0.587 * c(1) + 0.114 * c(2))
}
fn area_grid<F>(sw: usize, sh: usize, w: usize, h: usize, mut f: F) -> (Vec<f32>, Vec<i32>)
where
    F: FnMut(usize, usize) -> Option<f64>,
{
    let mut values = vec![0.0_f32; w * h];
    let mut coords = Vec::new();
    for y in 0..h {
        let (sy0, sy1) = block_range(y, sh, h);
        for x in 0..w {
            let (sx0, sx1) = block_range(x, sw, w);
            let (mut sum, mut opaque, mut cells) = (0.0_f64, 0_usize, 0_usize);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    cells += 1;
                    if let Some(v) = f(sx, sy) {
                        sum += v;
                        opaque += 1;
                    }
                }
            }
            if cells > 0 && opaque * 3 >= cells {
                values[y * w + x] = (sum / opaque as f64) as f32;
                coords.push(x as i32);
                coords.push(y as i32);
            }
        }
    }
    (values, coords)
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid16 {
    values: [f32; 256],
    fg: [u64; 4],
}
impl Default for Grid16 {
    fn default() -> Self {
        Self {
            values: [0.0; 256],
            fg: [0; 4],
        }
    }
}
impl Grid16 {
    fn count(&self) -> usize {
        self.fg.iter().map(|w| w.count_ones() as usize).sum()
    }
    fn has(&self, cell: usize) -> bool {
        (self.fg[cell >> 6] >> (cell & 63)) & 1 == 1
    }
}
fn grid16(data: &[u8], sw: usize, sh: usize) -> Grid16 {
    let (values, coords) = area_grid(sw, sh, 16, 16, |x, y| image_pixel(data, sw, x, y));
    let mut grid = Grid16::default();
    grid.values.copy_from_slice(&values);
    for pair in coords.as_chunks::<2>().0 {
        let cell = pair[1] as usize * 16 + pair[0] as usize;
        grid.fg[cell >> 6] |= 1 << (cell & 63);
    }
    grid
}
fn resize_alpha_into(image: &XcursorImage, width: usize, height: usize, out: &mut Vec<u8>) {
    out.clear();
    out.resize(width * height, 0);
    if width == 0 || height == 0 || image.width == 0 || image.height == 0 {
        return;
    }
    let (sw, sh) = (image.width as usize, image.height as usize);
    let alpha = |x: usize, y: usize| {
        Some(f64::from(
            image
                .pixels_rgba
                .get((y * sw + x) * 4 + 3)
                .copied()
                .unwrap_or(0),
        ))
    };
    let (values, _) = area_grid(sw, sh, width, height, alpha);
    for (slot, &value) in out.iter_mut().zip(&values) {
        *slot = u8::from(value >= 48.0) * 255;
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
/// A deduplicated bank of theme cursor images (aliases collapse by pixel hash),
pub struct TemplateBank {
    images: Vec<XcursorImage>,
    grids: Vec<Grid16>,
}
impl TemplateBank {
    pub(crate) fn from_images(images: Vec<XcursorImage>) -> Self {
        let mut seen = HashSet::new();
        let unique: Vec<XcursorImage> = images
            .into_iter()
            .filter(|im| seen.insert(im.content_hash()))
            .collect();
        let grids = unique
            .iter()
            .map(|im| grid16(&im.pixels_rgba, im.width as usize, im.height as usize))
            .collect();
        Self {
            images: unique,
            grids,
        }
    }
    /// Parses `(name, bytes)` Xcursor files at `preferred_size`, deduplicated.
    pub fn from_files(
        files: impl IntoIterator<Item = (String, Vec<u8>)>,
        preferred_size: u32,
    ) -> Self {
        Self::from_images(
            files
                .into_iter()
                .filter_map(|(name, bytes)| parse_xcursor(&name, &bytes, preferred_size))
                .collect(),
        )
    }
    /// Number of unique cursor shapes in the bank.
    pub fn len(&self) -> usize {
        self.images.len()
    }
    /// Whether the bank holds no shapes.
    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }
    /// Canonical names of the unique shapes, in bank order.
    pub fn names(&self) -> Vec<&str> {
        self.images.iter().map(|i| i.name.as_str()).collect()
    }
    /// The image at `index`, if any.
    pub fn image(&self, index: usize) -> Option<&XcursorImage> {
        self.images.get(index)
    }
    /// Exact erasure mask for shape `index` resized to `width`x`height`.
    pub fn mask(&self, index: usize, width: usize, height: usize) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(image) = self.images.get(index) {
            resize_alpha_into(image, width, height, &mut out);
        }
        out
    }
    /// Classifies an RGBA bitmap against the bank by MSE over the union of
    pub fn classify_rgba(&self, rgba: &[u8], width: u32, height: u32) -> Option<(String, f64)> {
        if self.images.is_empty()
            || width == 0
            || height == 0
            || rgba.len() < width as usize * height as usize * 4
        {
            return None;
        }
        let mine = grid16(rgba, width as usize, height as usize);
        if mine.count() < 16 {
            return None;
        }
        let mut best: Option<(usize, f64)> = None;
        for (index, theirs) in self.grids.iter().enumerate() {
            if theirs.count() < 16 {
                continue;
            }
            let (union, error) = (0..256)
                .filter(|&cell| mine.has(cell) || theirs.has(cell))
                .fold((0_usize, 0.0_f64), |(u, e), cell| {
                    let diff = f64::from(mine.values[cell]) - f64::from(theirs.values[cell]);
                    (u + 1, e + diff * diff)
                });
            let error = error / union.max(1) as f64;
            if best.is_none_or(|(_, score)| error < score) {
                best = Some((index, error));
            }
        }
        // Same-shape bitmaps score in the low hundreds; unrelated in thousands.
        best.filter(|(_, error)| *error <= 2500.0)
            .map(|(index, error)| (self.images[index].name.clone(), error))
    }
}
// Built-in silhouettes: `#` fill (235), `X` outline (25), `.` empty; rows are
// `dim` chars joined by `\n`, sampled directly by byte index.
const ARROW: &str = "X...............\nXX..............\nX#X.............\nX##X............\nX###X...........\nX####X..........\nX#####X.........\nX######X........\nX#######X.......\nX########X......\nX#########X.....\nX######XXXXX....\nX####X..X.......\nX###X...X.......\nX##X....X.......\nXX......X.......";
const POINTER: &str = "....XX..........\n...X##X.........\n...X##X.........\n...X##X.........\n...X##X.........\n...X##X.........\n...X##XXXX......\n...X##X##XX.....\nX..X##X####X....\nXX.X#######X....\nX#XX#######X....\n.X##########X...\n..X#########X...\n...X########X...\n....XXXXXXXX....\n................";
const BIBATA_ARROW: &str = "XX..............\nXXX.............\nXX#X............\nXX##X...........\nXX###X..........\nXX####X.........\nXX#####X........\nXX######X.......\nXX#######X......\nXX########X.....\nXX#########X....\nXX######XXXXXX..\nXX####XX..XX....\nXX###XX...XX....\nXX##XX....XX....\nXXX......XX.....";
const BIBATA_POINTER: &str = "................\n......XXX.......\n.....XX#X.......\n.....X##XX......\n.....X##XX......\n.....X##XXXXX...\n...X.X######XXX.\n..XXXX########X.\n.XX###########X.\n..XX##########X.\n...X##########X.\n....X#########X.\n....XX#######XX.\n.....X#######X..\n.....XXXXXXXXX..\n.......XXXXXXX..";
const BIBATA_GRAB: &str = "................\n.....XXXXXXX....\n....XXXX#X##X...\n....X#######XXX.\n....X#########XX\n....X#########X.\n.....X########X.\n..XXXX#######XX.\n.X###X#######X..\n..X##########X..\n...X#########X..\n...XX########X..\n....X########X..\n....XX#######X..\n.....XXXXXXXXX..\n......XXXXXXX...";
const BIBATA_TEXT: &str = "................\n.....XXXXXX.....\n.....X##X##X....\n.....XX##XXX....\n......XX#X......\n.......X#X......\n.......X#X......\n.......X#X......\n.......X#X......\n.......X#X......\n.......X#X......\n......XX#X......\n.....XX##XXX....\n.....X#####X....\n.....XXXXXXX....\n......X..XX.....";
const TEXT: &str = "X..X............\nX..X............\n.XX.............\n.XX.............\n..X.............\n..X.............\n..X.............\n..X.............\n..X.............\n..X.............\n..X.............\n.XX.............\n.XX.............\nX..X............\nX..X............\n................";
const BIBATA_POINTER_24: &str = "........................\n..........XX............\n........XXXXX...........\n........XX##X...........\n........X###XX..........\n........X###XX..........\n........X###XX..........\n........X###XXXXX.......\n........X#####XXXXXX....\n.....X..X########XXXXX..\n...XXXXXX###########XX..\n..XX###XX############X..\n..XX####X############X..\n..XXX###############XX..\n...XXX##############XX..\n....XX##############XX..\n.....XX#############XX..\n......XX############XX..\n......XX############XX..\n.......XX###########X...\n........XX##########X...\n........XXXXXXXXXXXXX...\n..........XXXXXXXXXXX...\n........................";
const BIBATA_GRAB_24: &str = "........................\n...........XXX.XX.......\n.......XXXXXXXXXXX......\n......XXXXX##XX##XX.....\n......XX##X###X##XXXX...\n......X###X###X##XX#XX..\n......XX##X###X##X###XX.\n......XX#########X###XX.\n......XX#########X###X..\n.......X############XX..\n...XXXXX############XX..\n..XXXXXX############XX..\n.XX####XX###########X...\n..XX####X##########XX...\n...XX##############XX...\n....XX#############XX...\n....XX#############XX...\n.....XX############XX...\n......XX###########X....\n......XX###########X....\n.......XX##########X....\n........XXXXXXXXXXXX....\n.........XXXXXXXXXXX....\n........................";
const BIBATA_TEXT_24: &str = "........................\n........XXX..XXX........\n.......XXXXXXXXXX.......\n.......X###XX###X.......\n.......XX######XX.......\n.......XXXX##XXXX.......\n.........XX##XX.........\n..........X##X..........\n..........X##X..........\n..........X##X..........\n..........X##X..........\n..........X##X..........\n..........X##X..........\n..........X##X..........\n..........X##X..........\n..........X##X..........\n..........X##X..........\n..........X##X..........\n.........XX##XX.........\n.......XXXX##XXXX.......\n.......XX######XX.......\n.......X###XX###X.......\n.......XXXXXXXXXX.......\n........XXX..XXX........";
fn art_at(art: &str, dim: usize, x: usize, y: usize) -> i32 {
    match art.as_bytes().get(y * (dim + 1) + x) {
        Some(b'#') => 235,
        Some(b'X') => 25,
        _ => -1,
    }
}
fn hotspot_of(name: &str) -> (f64, f64) {
    match name {
        "pointer" => (0.3, 0.04),
        "bibata-pointer" => (10.0 / 24.0, 1.0 / 24.0),
        "bibata-grab" => (13.0 / 24.0, 7.0 / 24.0),
        "text" | "bibata-text" => (0.5, 0.5),
        _ => (0.04, 0.04),
    }
}
fn center_range(i: usize, src: usize, dst: usize) -> (usize, usize) {
    let span = 2.0 * src as f64;
    let lo = ((i as f64 * span / dst as f64 - 1.0) / 2.0)
        .ceil()
        .clamp(0.0, src as f64) as usize;
    let hi = (((i + 1) as f64 * span / dst as f64 - 1.0) / 2.0)
        .ceil()
        .clamp(lo as f64, src as f64) as usize;
    (lo, hi)
}
#[derive(Clone, Debug)]
struct Template {
    shape: CursorShape,
    name: String,
    width: usize,
    height: usize,
    scale: f64,
    pts: Vec<(i32, i32, f32)>,
    sub_pts: Vec<(i32, i32, f32)>,
    var: f64,
    sub_var: f64,
    hotspot_x: f64,
    hotspot_y: f64,
    bank_index: Option<usize>,
    is_default_arrow: bool,
}
#[allow(clippy::too_many_arguments)]
fn finish_template(
    shape: CursorShape,
    name: String,
    dims: (usize, usize),
    scale: f64,
    values: Vec<f32>,
    coords: Vec<i32>,
    hotspot: (f64, f64),
    bank_index: Option<usize>,
) -> Template {
    let mut raw = Vec::with_capacity(coords.len() / 2);
    for pair in coords.as_chunks::<2>().0 {
        let value = values[pair[1] as usize * dims.0 + pair[0] as usize];
        raw.push((pair[0], pair[1], value));
    }
    // Zero-mean unit-norm weights: w_i = (t_i - mean) / sqrt(sum((t_i - mean)^2)).
    let weigh = |points: &mut [(i32, i32, f32)]| -> f64 {
        if points.is_empty() {
            return 0.0;
        }
        let mean = points.iter().map(|p| f64::from(p.2)).sum::<f64>() / points.len() as f64;
        let var: f64 = points.iter().map(|p| (f64::from(p.2) - mean).powi(2)).sum();
        let inv = if var > 1e-6 { 1.0 / var.sqrt() } else { 0.0 };
        for p in points.iter_mut() {
            p.2 = ((f64::from(p.2) - mean) * inv) as f32;
        }
        var
    };
    let stride = (raw.len() / 16).max(1);
    let mut sub_pts: Vec<(i32, i32, f32)> = raw
        .iter()
        .enumerate()
        .filter(|(i, _)| i % stride == 0)
        .map(|(_, p)| *p)
        .collect();
    // Subset weights are their own zero-mean unit-norm set, not a slice of `pts`.
    let sub_var = weigh(&mut sub_pts);
    let var = weigh(&mut raw);
    Template {
        shape,
        name,
        width: dims.0,
        height: dims.1,
        scale,
        var,
        sub_var,
        pts: raw,
        sub_pts,
        hotspot_x: hotspot.0,
        hotspot_y: hotspot.1,
        bank_index,
        is_default_arrow: shape == CursorShape::Arrow,
    }
}
fn build_art_template(shape: CursorShape, name: &str, art: &str, dim: usize, s: f64) -> Template {
    let size = ((16.0 * s).round() as usize).max(8);
    let (mut values, mut coords) = (vec![0.0_f32; size * size], Vec::new());
    for y in 0..size {
        let (y0, y1) = if dim > 16 {
            center_range(y, dim, size)
        } else {
            (0, 0)
        };
        for x in 0..size {
            let value = if dim > 16 {
                let (x0, x1) = center_range(x, dim, size);
                let (mut total, mut opaque, mut cells) = (0.0_f64, 0_usize, 0_usize);
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        cells += 1;
                        let v = art_at(art, dim, sx, sy);
                        if v >= 0 {
                            total += f64::from(v);
                            opaque += 1;
                        }
                    }
                }
                if cells == 0 || opaque * 3 < cells {
                    continue;
                }
                (total / opaque as f64) as f32
            } else {
                let v = art_at(
                    art,
                    dim,
                    ((x * dim) / size).min(dim - 1),
                    ((y * dim) / size).min(dim - 1),
                );
                if v < 0 {
                    continue;
                }
                v as f32
            };
            values[y * size + x] = value;
            coords.push(x as i32);
            coords.push(y as i32);
        }
    }
    finish_template(
        shape,
        name.to_owned(),
        (size, size),
        s,
        values,
        coords,
        hotspot_of(name),
        None,
    )
}
const BANK_SCALES: [f64; 3] = [0.75, 1.0, 1.6];
fn build_templates_from_image(image: &XcursorImage, bank_index: usize) -> Vec<Template> {
    if image.width == 0
        || image.height == 0
        || image.pixels_rgba.len() < image.width as usize * image.height as usize * 4
    {
        return Vec::new();
    }
    let (sw, sh) = (image.width as usize, image.height as usize);
    let longest = sw.max(sh) as f64;
    let shape = classify_cursor_name(&image.name);
    BANK_SCALES
        .iter()
        .filter_map(|&scale| {
            let width = (((16.0 * scale) * sw as f64 / longest).round() as usize).max(4);
            let height = (((16.0 * scale) * sh as f64 / longest).round() as usize).max(4);
            let (values, coords) = area_grid(sw, sh, width, height, |x, y| {
                image_pixel(&image.pixels_rgba, sw, x, y)
            });
            (coords.len() >= 32).then(|| {
                finish_template(
                    shape,
                    image.name.clone(),
                    (width, height),
                    scale,
                    values,
                    coords,
                    image.hotspot(),
                    Some(bank_index),
                )
            })
        })
        .collect()
}
fn templates() -> &'static [Template] {
    static TEMPLATES: OnceLock<Vec<Template>> = OnceLock::new();
    TEMPLATES.get_or_init(|| {
        use CursorShape::{Arrow as A, Grab as G, Pointer as P, Text as T};
        let mut all = Vec::with_capacity(21);
        for (shape, name, art) in [
            (A, "arrow", ARROW),
            (P, "pointer", POINTER),
            (T, "text", TEXT),
            (A, "bibata-arrow", BIBATA_ARROW),
        ] {
            for s in BANK_SCALES {
                all.push(build_art_template(shape, name, art, 16, s));
            }
        }
        for s in BANK_SCALES {
            for (shape, name, art) in [
                (P, "bibata-pointer", BIBATA_POINTER_24),
                (T, "bibata-text", BIBATA_TEXT_24),
                (G, "bibata-grab", BIBATA_GRAB_24),
            ] {
                all.push(build_art_template(shape, name, art, 24, s));
            }
        }
        all
    })
}
fn templates_with_bank(bank: Option<&TemplateBank>) -> Vec<Template> {
    let mut all = Vec::new();
    if let Some(bank) = bank {
        for (index, image) in bank.images.iter().enumerate() {
            all.extend(build_templates_from_image(image, index));
        }
    }
    all.extend(templates().iter().cloned());
    all
}
fn order_push(index: usize, order: &mut Vec<usize>, seen: &mut [bool]) {
    if index < seen.len() && !seen[index] {
        seen[index] = true;
        order.push(index);
    }
}
fn template_order_into(
    templates: &[Template],
    last: Option<usize>,
    order: &mut Vec<usize>,
    seen: &mut Vec<bool>,
) -> usize {
    order.clear();
    seen.clear();
    seen.resize(templates.len(), false);
    if let Some(last) = last {
        order_push(last, order, seen);
    }
    for (index, template) in templates.iter().enumerate() {
        if template.is_default_arrow {
            order_push(index, order, seen);
        }
    }
    let priority = order.len();
    for index in 0..templates.len() {
        order_push(index, order, seen);
    }
    priority
}
fn fill_cursor_mask(shape: CursorShape, size: usize, out: &mut Vec<u8>) {
    out.clear();
    out.resize(size * size, 0);
    if size == 0 {
        return;
    }
    let bases: &[&str] = match shape {
        CursorShape::Pointer => &[POINTER, BIBATA_POINTER],
        CursorShape::Grab | CursorShape::Grabbing => &[POINTER, BIBATA_POINTER, BIBATA_GRAB],
        CursorShape::Text | CursorShape::Crosshair => &[TEXT, BIBATA_TEXT],
        _ => &[ARROW, BIBATA_ARROW],
    };
    for art in bases {
        for y in 0..size {
            let sy = ((y * 16) / size).min(15);
            for x in 0..size {
                let i = y * size + x;
                out[i] = out[i].max(art_at(art, 16, ((x * 16) / size).min(15), sy).max(0) as u8);
            }
        }
    }
}
/// Rasterizes a cursor silhouette (union of thin and thick-outline variants).
pub fn build_cursor_mask(shape: CursorShape, size: usize) -> Vec<u8> {
    let mut out = Vec::new();
    fill_cursor_mask(shape, size, &mut out);
    out
}
fn to_gray_into(data: &[u8], width: usize, height: usize, max_width: usize, out: &mut GrayFrame) {
    if width == 0 || height == 0 {
        out.data.clear();
        out.width = 0;
        out.height = 0;
        out.factor = 0;
        return;
    }
    let factor = width.div_ceil(max_width.max(1)).max(1);
    let (ww, wh) = (width / factor, height / factor);
    (out.width, out.height, out.factor) = (ww, wh, factor);
    out.data.resize(ww * wh, 0.0);
    let luma =
        |p: &[u8]| 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
    if factor == 1 && data.len() >= width * height * 4 {
        for (dst, src) in out.data.iter_mut().zip(data.as_chunks::<4>().0) {
            *dst = 0.299_f32 * f32::from(src[0])
                + 0.587_f32 * f32::from(src[1])
                + 0.114_f32 * f32::from(src[2]);
        }
        return;
    }
    if factor == 2 && data.len() >= width * height * 4 {
        // Pair-averaged rows: 4x fewer multiplies, no divisions, vectorizable.
        let stride = width * 4;
        for y in 0..wh {
            let row0 = &data[y * 2 * stride..(y * 2 + 1) * stride];
            let row1 = &data[(y * 2 + 1) * stride..(y * 2 + 2) * stride];
            for x in 0..ww {
                let (p0, p1) = (&row0[x * 8..x * 8 + 8], &row1[x * 8..x * 8 + 8]);
                let (r, g, b) = (
                    f32::from(p0[0]) + f32::from(p0[4]) + f32::from(p1[0]) + f32::from(p1[4]),
                    f32::from(p0[1]) + f32::from(p0[5]) + f32::from(p1[1]) + f32::from(p1[5]),
                    f32::from(p0[2]) + f32::from(p0[6]) + f32::from(p1[2]) + f32::from(p1[6]),
                );
                out.data[y * ww + x] = r * 0.07475_f32 + g * 0.14675_f32 + b * 0.0285_f32;
            }
        }
        return;
    }
    if data.len() >= width * height * 4 {
        downsample_into(&mut out.data, ww, wh, factor, |sy, sx| {
            let row = &data[sy * width * 4..(sy + 1) * width * 4];
            luma(&row[sx * 4..sx * 4 + 4])
        });
        return;
    }
    downsample_into(&mut out.data, ww, wh, factor, |sy, sx| {
        let at = (sy * width + sx) * 4;
        let chan = |o: usize| f64::from(data.get(at + o).copied().unwrap_or(0));
        0.299 * chan(0) + 0.587 * chan(1) + 0.114 * chan(2)
    });
}
fn downsample_into<F: Fn(usize, usize) -> f64>(
    out: &mut [f32],
    ww: usize,
    wh: usize,
    factor: usize,
    sample: F,
) {
    for y in 0..wh {
        for x in 0..ww {
            let (mut total, mut count) = (0.0_f64, 0_u32);
            for oy in 0..factor {
                for ox in 0..factor {
                    total += sample(y * factor + oy, x * factor + ox);
                    count += 1;
                }
            }
            out[y * ww + x] = (total / f64::from(count)) as f32;
        }
    }
}
fn inside(gray: &GrayFrame, t: &Template, left: i32, top: i32) -> bool {
    left >= 0
        && top >= 0
        && left + t.width as i32 <= gray.width as i32
        && top + t.height as i32 <= gray.height as i32
}
fn ncc_over(gray: &GrayFrame, left: i32, top: i32, pts: &[(i32, i32, f32)], tvar: f64) -> f64 {
    if pts.len() < 2 || tvar <= 1e-6 {
        return -1.0;
    }
    let gw = gray.width;
    let (mut fsum, mut fsum_sq, mut dot) = (0.0_f32, 0.0_f32, 0.0_f32);
    // Points are row-major: slice each template row once instead of
    // re-multiplying the frame stride for every point.
    let mut index = 0;
    while index < pts.len() {
        let ty = pts[index].1 as usize;
        let row = &gray.data[(top as usize + ty) * gw + left as usize..][..gw - left as usize];
        while index < pts.len() && pts[index].1 as usize == ty {
            let (tx, _, tv) = pts[index];
            let value = row[tx as usize];
            fsum += value;
            fsum_sq += value * value;
            dot += value * tv;
            index += 1;
        }
    }
    let inv_n = 1.0_f32 / pts.len() as f32;
    let frame_var = fsum_sq - fsum * fsum * inv_n;
    if frame_var <= 1e-6_f32 {
        return -1.0;
    }
    f64::from(dot / frame_var.sqrt())
}
fn score_at(gray: &GrayFrame, t: &Template, left: i32, top: i32) -> f64 {
    if inside(gray, t, left, top) {
        ncc_over(gray, left, top, &t.pts, t.var)
    } else {
        -1.0
    }
}
fn passes_coarse(gray: &GrayFrame, t: &Template, left: i32, top: i32) -> bool {
    inside(gray, t, left, top)
        && (t.sub_var <= 1e-6 || ncc_over(gray, left, top, &t.sub_pts, t.sub_var) >= 0.35)
}
#[derive(Clone, Copy, Debug)]
struct Center {
    x: f64,
    y: f64,
}
fn component_centers(
    previous: &GrayFrame,
    current: &GrayFrame,
    opts: &CursorVisionOptions,
    mask: &mut Vec<u8>,
    stack: &mut Vec<usize>,
    sized: &mut Vec<(usize, Center)>,
    out: &mut Vec<Center>,
) {
    out.clear();
    sized.clear();
    if previous.width != current.width || previous.height != current.height {
        return;
    }
    let (w, h) = (current.width, current.height);
    mask.clear();
    mask.resize(w * h, 0);
    for ((slot, &c), &p) in mask.iter_mut().zip(&current.data).zip(&previous.data) {
        *slot = u8::from((c - p).abs() > opts.diff_threshold);
    }
    for start in 0..mask.len() {
        if mask[start] != 1 {
            continue;
        }
        mask[start] = 2;
        stack.clear();
        stack.push(((start / w) << 32) | (start % w));
        let (mut area, mut sum_x, mut sum_y) = (0_usize, 0_usize, 0_usize);
        while let Some(packed) = stack.pop() {
            let (x, y) = (packed & 0xffff_ffff, packed >> 32);
            let index = y * w + x;
            area += 1;
            sum_x += x;
            sum_y += y;
            if area > w * h / 4 {
                break;
            }
            for (nx, ny, at) in [
                (x.wrapping_sub(1), y, index.wrapping_sub(1)),
                (x + 1, y, index + 1),
                (x, y.wrapping_sub(1), index.wrapping_sub(w)),
                (x, y + 1, index + w),
            ] {
                if nx < w && ny < h && mask[at] == 1 {
                    mask[at] = 2;
                    stack.push((ny << 32) | nx);
                }
            }
        }
        if area >= opts.min_area {
            sized.push((
                area,
                Center {
                    x: sum_x as f64 / area as f64,
                    y: sum_y as f64 / area as f64,
                },
            ));
        }
    }
    let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
    sized.sort_by(|(aa, a), (ab, b)| {
        ab.cmp(aa).then_with(|| {
            ((a.x - cx).powi(2) + (a.y - cy).powi(2))
                .total_cmp(&((b.x - cx).powi(2) + (b.y - cy).powi(2)))
        })
    });
    sized.truncate(opts.max_candidates);
    out.extend(sized.drain(..).map(|(_, center)| center));
}
#[derive(Clone, Copy)]
struct Best {
    score: f64,
    template_index: usize,
    left: i32,
    top: i32,
}
fn search(
    gray: &GrayFrame,
    centers: &[Center],
    radius: i32,
    templates: &[Template],
    order: &[usize],
    priority_count: usize,
) -> Option<(CursorDetection, f64, usize)> {
    let mut best: Option<Best> = None;
    for (position, &template_index) in order.iter().enumerate() {
        let template = &templates[template_index];
        let priority = position < priority_count;
        let step = if priority { 1 } else { 2 };
        for center in centers {
            let base_left = (center.x - template.width as f64 / 2.0).round() as i32;
            let base_top = (center.y - template.height as f64 / 2.0).round() as i32;
            for oy in (-radius..=radius).step_by(step) {
                for ox in (-radius..=radius).step_by(step) {
                    let (left, top) = (base_left + ox, base_top + oy);
                    if priority || passes_coarse(gray, template, left, top) {
                        let score = score_at(gray, template, left, top);
                        if best.as_ref().is_none_or(|current| score > current.score) {
                            best = Some(Best {
                                score,
                                template_index,
                                left,
                                top,
                            });
                        }
                    }
                }
            }
        }
        let score = best
            .as_ref()
            .map_or(f64::NEG_INFINITY, |current| current.score);
        if score >= 0.98 || (position + 1 == priority_count && score >= 0.85) {
            break;
        }
    }
    let mut best = best?;
    let winner_index = best.template_index;
    let winner = &templates[winner_index];
    for oy in -2_i32..=2 {
        for ox in -2_i32..=2 {
            let (left, top) = (best.left + ox, best.top + oy);
            let score = score_at(gray, winner, left, top);
            if score > best.score {
                best = Best {
                    score,
                    template_index: winner_index,
                    left,
                    top,
                };
            }
        }
    }
    let template = &templates[best.template_index];
    let detection = CursorDetection {
        x: (f64::from(best.left) + template.hotspot_x * template.width as f64) / gray.width as f64,
        y: (f64::from(best.top) + template.hotspot_y * template.height as f64) / gray.height as f64,
        shape: template.shape,
        confidence: best.score.max(0.0),
        scale: template.scale,
        hotspot_x: template.hotspot_x,
        hotspot_y: template.hotspot_y,
        template_name: template.name.clone(),
        bank_index: template.bank_index.map(|i| i as u32),
        width_px: template.width as f64,
        height_px: template.height as f64,
    };
    Some((detection, best.score, best.template_index))
}
fn coarse_centers_into(
    gray: &GrayFrame,
    templates: &[Template],
    out: &mut Vec<Center>,
    raw: &mut Vec<Center>,
) {
    const PRIORITY_NAMES: &str = "left_ptr default arrow bibata-arrow xterm text hand2 pointer grab hand1 grabbing crosshair move sb_h_double_arrow sb_v_double_arrow ew-resize ns-resize not-allowed wait progress";
    raw.clear();
    for template in templates.iter().filter(|t| {
        t.scale == 1.0
            && (t.bank_index.is_none() || PRIORITY_NAMES.split_whitespace().any(|n| n == t.name))
    }) {
        let (tw, th) = (template.width as f64, template.height as i32);
        let (mut best, mut best_center) = (0.25_f64, None);
        for top in (0..=gray.height as i32 - th).step_by(4) {
            for left in (0..=gray.width as i32 - template.width as i32).step_by(4) {
                let score = ncc_over(gray, left, top, &template.sub_pts, template.sub_var);
                if score > best {
                    best = score;
                    best_center = Some(Center {
                        x: f64::from(left) + tw / 2.0,
                        y: f64::from(top) + f64::from(th) / 2.0,
                    });
                }
            }
        }
        if let Some(center) = best_center {
            raw.push(center);
        }
    }
    let mut added = 0_usize;
    for &center in raw.iter() {
        if added >= 12 {
            break;
        }
        if !out
            .iter()
            .any(|k| (k.x - center.x).powi(2) + (k.y - center.y).powi(2) <= 36.0)
        {
            out.push(center);
            added += 1;
        }
    }
}
/// `previous` is only used to propose candidates; pass [`None`] on the first frame.
pub fn detect_cursor(
    frame: &Frame,
    previous: Option<&Frame>,
    options: CursorVisionOptions,
) -> Option<CursorDetection> {
    let mut cur = GrayFrame::default();
    to_gray_into(
        &frame.data,
        frame.width,
        frame.height,
        options.max_width,
        &mut cur,
    );
    if cur.width < 32 || cur.height < 32 {
        return None;
    }
    let mut centers: Vec<Center> = Vec::new();
    if let Some(previous) = previous {
        let mut prev = GrayFrame::default();
        to_gray_into(
            &previous.data,
            previous.width,
            previous.height,
            options.max_width,
            &mut prev,
        );
        let (mut mask, mut stack, mut sized) = (Vec::new(), Vec::new(), Vec::new());
        component_centers(
            &prev,
            &cur,
            &options,
            &mut mask,
            &mut stack,
            &mut sized,
            &mut centers,
        );
    }
    let builtin = templates();
    if centers.is_empty() {
        coarse_centers_into(&cur, builtin, &mut centers, &mut Vec::new());
    }
    let (mut order, mut seen) = (Vec::new(), Vec::new());
    let priority = template_order_into(builtin, None, &mut order, &mut seen);
    let (detection, _, _) = search(
        &cur,
        &centers,
        options.search_radius,
        builtin,
        &order,
        priority,
    )?;
    (detection.confidence >= options.min_confidence).then_some(detection)
}
const MAX_PERSIST_FRAMES: usize = 45;
const REACQUIRE_CONFIDENCE: f64 = 0.55;
const BANK_ACCEPT_FLOOR: f64 = 0.87;
#[derive(Clone, Debug)]
/// Stateful detector used by the cursor-vision worker. All per-frame buffers
pub struct CursorDetector {
    prev_gray: GrayFrame,
    gray: GrayFrame,
    mask: Vec<u8>,
    dfs_stack: Vec<usize>,
    sized_buf: Vec<(usize, Center)>,
    centers_buf: Vec<Center>,
    coarse_buf: Vec<Center>,
    template_order_buf: Vec<usize>,
    template_seen: Vec<bool>,
    last: Option<CursorDetection>,
    max_width: usize,
    min_confidence: f64,
    misses: usize,
    bank: Option<Arc<TemplateBank>>,
    templates: Arc<Vec<Template>>,
    last_template: Option<usize>,
}
impl Default for CursorDetector {
    fn default() -> Self {
        Self::new(CursorVisionOptions::default())
    }
}
impl CursorDetector {
    fn init(options: CursorVisionOptions, bank: Option<Arc<TemplateBank>>) -> Self {
        let templates = Arc::new(templates_with_bank(bank.as_deref()));
        Self {
            prev_gray: GrayFrame::default(),
            gray: GrayFrame::default(),
            mask: Vec::new(),
            dfs_stack: Vec::new(),
            sized_buf: Vec::new(),
            centers_buf: Vec::new(),
            coarse_buf: Vec::new(),
            template_order_buf: Vec::new(),
            template_seen: Vec::new(),
            last: None,
            max_width: options.max_width,
            min_confidence: options.min_confidence,
            misses: 0,
            bank,
            templates,
            last_template: None,
        }
    }
    /// Creates a detector tuned by `options` with only the built-in silhouettes.
    pub fn new(options: CursorVisionOptions) -> Self {
        Self::init(options, None)
    }
    /// Creates a detector that also matches every shape in `bank`.
    pub fn with_template_bank(options: CursorVisionOptions, bank: Arc<TemplateBank>) -> Self {
        Self::init(options, Some(bank))
    }
    /// Exact erasure mask for `detection` at `width`x`height` full-resolution pixels.
    pub fn erasure_mask(&self, det: &CursorDetection, w: usize, h: usize) -> Option<Vec<u8>> {
        if let (Some(bank), Some(index)) = (&self.bank, det.bank_index) {
            let mask = bank.mask(index as usize, w, h);
            return (!mask.is_empty()).then_some(mask);
        }
        (w == h).then(|| build_cursor_mask(det.shape, w))
    }
    /// Runs detection on one frame, reusing the previous frame for candidates.
    pub fn detect(&mut self, frame: &Frame) -> Option<CursorDetection> {
        self.detect_rgba(&frame.data, frame.width, frame.height)
    }
    /// Runs detection on tightly packed RGBA bytes without taking ownership.
    pub fn detect_rgba(&mut self, data: &[u8], w: usize, h: usize) -> Option<CursorDetection> {
        std::mem::swap(&mut self.prev_gray, &mut self.gray);
        to_gray_into(data, w, h, self.max_width, &mut self.gray);
        if self.gray.width < 32 || self.gray.height < 32 {
            std::mem::swap(&mut self.prev_gray, &mut self.gray);
            return None;
        }
        self.centers_buf.clear();
        if self.prev_gray.width == self.gray.width && self.prev_gray.height == self.gray.height {
            component_centers(
                &self.prev_gray,
                &self.gray,
                &DEFAULT_OPTS,
                &mut self.mask,
                &mut self.dfs_stack,
                &mut self.sized_buf,
                &mut self.centers_buf,
            );
        }
        let last_center = self.last.as_ref().map(|last| Center {
            x: last.x * self.gray.width as f64,
            y: last.y * self.gray.height as f64,
        });
        let r2 = (2.0 * DEFAULT_SEARCH_RADIUS as f64).powi(2);
        let motion_near_last = last_center.is_some_and(|last| {
            self.centers_buf
                .iter()
                .any(|c| (c.x - last.x).powi(2) + (c.y - last.y).powi(2) <= r2)
        });
        if let Some(last) = last_center {
            self.centers_buf.push(last);
        }
        // While never locked (or long missing), also add coarse whole-frame
        // centres: motion centres alone can be all unrelated scene churn.
        let lost =
            self.last.is_none() || (self.misses >= 8 && (self.misses - 8).is_multiple_of(15));
        if lost || self.centers_buf.is_empty() {
            coarse_centers_into(
                &self.gray,
                &self.templates,
                &mut self.centers_buf,
                &mut self.coarse_buf,
            );
        }
        let priority = template_order_into(
            &self.templates,
            self.last_template,
            &mut self.template_order_buf,
            &mut self.template_seen,
        );
        let found = search(
            &self.gray,
            &self.centers_buf,
            DEFAULT_SEARCH_RADIUS,
            &self.templates,
            &self.template_order_buf,
            priority,
        );
        let (work_width, work_height) = (self.gray.width as f64, self.gray.height as f64);
        let Some((detection, _, winner)) = found else {
            return self.coast(motion_near_last);
        };
        let floor = if detection.bank_index.is_some() {
            self.min_confidence.max(BANK_ACCEPT_FLOOR)
        } else {
            self.min_confidence
        };
        let near_last = last_center.is_some_and(|last| {
            let dx = detection.x * work_width - last.x;
            let dy = detection.y * work_height - last.y;
            dx * dx + dy * dy <= 36.0
        });
        if detection.confidence >= floor
            || (near_last && detection.confidence >= REACQUIRE_CONFIDENCE)
        {
            self.misses = 0;
            self.last_template = Some(winner);
            self.last = Some(detection.clone());
            return Some(detection);
        }
        self.coast(motion_near_last)
    }
    fn coast(&mut self, motion_near_last: bool) -> Option<CursorDetection> {
        let last = self.last.clone()?;
        self.misses += 1;
        (!motion_near_last && self.misses <= MAX_PERSIST_FRAMES).then_some(last)
    }
    /// Forgets the previous frame and the last detection (buffers retained).
    pub fn reset(&mut self) {
        for g in [&mut self.prev_gray, &mut self.gray] {
            g.data.clear();
            g.width = 0;
            g.height = 0;
            g.factor = 0;
        }
        self.last = None;
        self.misses = 0;
        self.last_template = None;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn background(w: usize, h: usize) -> Frame {
        let mut data = vec![0_u8; w * h * 4];
        for (i, px) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let v = (45 + ((i % w) * 13 + (i / w) * 7) % 70) as u8;
            px.copy_from_slice(&[v, v, v, 255]);
        }
        Frame {
            data,
            width: w,
            height: h,
        }
    }
    fn draw_mask(
        frame: &mut Frame,
        mask: &[u8],
        size: usize,
        left: usize,
        top: usize,
        blend: impl Fn(u8, u8) -> u8,
    ) {
        for y in 0..size {
            for x in 0..size {
                let glyph = mask[y * size + x];
                if glyph != 0 {
                    let i = ((top + y) * frame.width + left + x) * 4;
                    let v = blend(glyph, frame.data[i]);
                    frame.data[i..i + 3].copy_from_slice(&[v, v, v]);
                }
            }
        }
    }
    fn art_pixels(art: &str) -> impl Iterator<Item = (usize, usize, [u8; 4])> + '_ {
        art.lines().enumerate().flat_map(|(row, line)| {
            line.bytes().enumerate().filter_map(move |(col, pixel)| {
                let v = match pixel {
                    b'#' => [255_u8, 255, 255, 255],
                    b'X' => [0, 0, 0, 255],
                    _ => return None,
                };
                Some((row, col, v))
            })
        })
    }
    fn draw_art(frame: &mut Frame, art: &str, left: usize, top: usize) {
        for (row, col, rgba) in art_pixels(art) {
            let i = ((top + row) * frame.width + left + col) * 4;
            frame.data[i..i + 4].copy_from_slice(&rgba);
        }
    }
    fn bibata_frame() -> Frame {
        let mut f = Frame {
            data: vec![0_u8; 1920 * 1080 * 4],
            width: 1920,
            height: 1080,
        };
        for p in f.data.as_chunks_mut::<4>().0 {
            p.copy_from_slice(&[24, 18, 36, 255]);
        }
        f
    }
    fn detector08() -> CursorDetector {
        CursorDetector::new(CursorVisionOptions {
            min_confidence: 0.8,
            ..CursorVisionOptions::default()
        })
    }
    fn bank_detector(bank: &Arc<TemplateBank>) -> CursorDetector {
        CursorDetector::with_template_bank(
            CursorVisionOptions {
                min_confidence: 0.8,
                ..CursorVisionOptions::default()
            },
            Arc::clone(bank),
        )
    }
    fn stamp(frame: &mut Frame, mask: &[u8], size: usize, left: usize, top: usize) {
        draw_mask(frame, mask, size, left, top, |g, _| g);
    }
    fn masked(shape: CursorShape, left: usize, top: usize) -> Frame {
        let mut f = background(320, 180);
        stamp(&mut f, &build_cursor_mask(shape, 16), 16, left, top);
        f
    }
    const BIBATA_24: &str = "........................\n.....XX.................\n....XXXXX...............\n....X##XXX..............\n...XX####XX.............\n...XX#####XX............\n...XX######XX...........\n...XX#######XX..........\n...XX########XXX........\n...XX#########XXX.......\n...XX##########XXX......\n...XX###########XXX.....\n...XX#############XX....\n...XX##############X....\n...XX##############XX...\n...XX##############X....\n...XX########XXXXXXX....\n...XX######XXXXXXXX.....\n...XX#####XX............\n....X####XX.............\n....XX##XX..............\n.....XXXX...............\n......XX................\n........................";
    fn assert_bibata_detects(art: &str, shape: CursorShape, hot_x: f64, hot_y: f64) {
        let mut frame = bibata_frame();
        draw_art(&mut frame, art, 400, 240);
        let d = detector08()
            .detect_rgba(&frame.data, frame.width, frame.height)
            .expect("Bibata detection");
        assert_eq!(d.shape, shape);
        assert!(d.confidence >= 0.8, "{}", d.confidence);
        assert!((d.x * 1920.0 - hot_x).abs() < 6.0, "x {}", d.x * 1920.0);
        assert!((d.y * 1080.0 - hot_y).abs() < 6.0, "y {}", d.y * 1080.0);
    }
    fn image_from_art(name: &str, art: &str, xhot: u32, yhot: u32) -> XcursorImage {
        let mut pixels_rgba = vec![0_u8; 24 * 24 * 4];
        for (row, col, rgba) in art_pixels(art) {
            let at = (row * 24 + col) * 4;
            pixels_rgba[at..at + 4].copy_from_slice(&rgba);
        }
        XcursorImage {
            name: name.to_owned(),
            width: 24,
            height: 24,
            xhot,
            yhot,
            pixels_rgba,
        }
    }
    fn sb_h_double_arrow_image() -> XcursorImage {
        let inside = |x: i32, y: i32| {
            let dy = (y - 12).abs();
            (1..=10).contains(&x) && dy <= (x - 1) * 2
                || (10..=14).contains(&x) && dy <= 2
                || (14..=23).contains(&x) && dy <= (23 - x) * 2
        };
        let art: Vec<String> = (0..24)
            .map(|y| {
                (0..24)
                    .map(|x| {
                        if !inside(x, y) {
                            '.'
                        } else if !inside(x - 1, y)
                            || !inside(x + 1, y)
                            || !inside(x, y - 1)
                            || !inside(x, y + 1)
                        {
                            'X'
                        } else {
                            '#'
                        }
                    })
                    .collect()
            })
            .collect();
        image_from_art("sb_h_double_arrow", &art.join("\n"), 12, 12)
    }
    fn draw_image(frame: &mut Frame, image: &XcursorImage, left: usize, top: usize) {
        for y in 0..image.height as usize {
            for x in 0..image.width as usize {
                let at = (y * image.width as usize + x) * 4;
                if image.pixels_rgba[at + 3] == 0 {
                    continue;
                }
                let dst = ((top + y) * frame.width + left + x) * 4;
                frame.data[dst..dst + 3].copy_from_slice(&image.pixels_rgba[at..at + 3]);
                frame.data[dst + 3] = 255;
            }
        }
    }
    type XcursorEntry = (u32, u32, u32, u32, u32, Vec<u32>);
    fn xcursor_bytes(images: &[XcursorEntry]) -> Vec<u8> {
        let mut positions = Vec::new();
        let mut cursor = 16 + images.len() * 12;
        for (_, _, _, _, _, pixels) in images {
            positions.push(cursor);
            cursor += 36 + pixels.len() * 4;
        }
        fn push_words(out: &mut Vec<u8>, words: &[u32]) {
            for word in words {
                out.extend_from_slice(&word.to_le_bytes());
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"Xcur");
        push_words(&mut out, &[16, 0x0001_0000, images.len() as u32]);
        for ((nominal, ..), position) in images.iter().zip(&positions) {
            push_words(&mut out, &[0xfffd_0002, *nominal, *position as u32]);
        }
        for (nominal, width, height, xhot, yhot, pixels) in images {
            for word in [
                36,
                0xfffd_0002,
                *nominal,
                1,
                *width,
                *height,
                *xhot,
                *yhot,
                50,
            ] {
                out.extend_from_slice(&word.to_le_bytes());
            }
            for pixel in pixels {
                out.extend_from_slice(&pixel.to_le_bytes());
            }
        }
        out
    }
    #[test]
    fn cursor_vision_cases() {
        let d = detect_cursor(
            &masked(CursorShape::Arrow, 100, 60),
            Some(&masked(CursorShape::Arrow, 90, 60)),
            CursorVisionOptions::default(),
        )
        .expect("arrow");
        assert_eq!(d.shape, CursorShape::Arrow);
        assert!(d.confidence > 0.8, "{}", d.confidence);
        assert!((d.x * 320.0 - 100.64).abs() < 3.0);
        assert!((d.y * 180.0 - 60.64).abs() < 3.0);
        for (art, shape, hot_x, hot_y) in [
            (BIBATA_POINTER_24, CursorShape::Pointer, 410.0, 241.0),
            (BIBATA_TEXT_24, CursorShape::Text, 412.0, 252.0),
            (BIBATA_24, CursorShape::Arrow, 405.0, 241.0),
        ] {
            assert_bibata_detects(art, shape, hot_x, hot_y);
            let mask = build_cursor_mask(CursorShape::Arrow, 16);
            let mut detector = detector08();
            let tracked = detector
                .detect(&masked(CursorShape::Arrow, 80, 50))
                .expect("initial detection");
            let mut degraded = background(320, 180);
            for p in degraded.data.as_chunks_mut::<4>().0 {
                let s = p[0].wrapping_add(37);
                p.copy_from_slice(&[s, s, s, 255]);
            }
            draw_mask(&mut degraded, &mask, 16, 80, 50, |g, cur| {
                ((u16::from(g) + 2 * u16::from(cur)) / 3) as u8
            });
            let coasted = detector.detect(&degraded).expect("stationary coast");
            assert!((coasted.x - tracked.x).abs() < 0.01 && (coasted.y - tracked.y).abs() < 0.01);
            let px = |v: u32| vec![v; 24 * 24];
            let bytes = xcursor_bytes(&[
                (16, 16, 16, 8, 8, px(0xffff_ffff)),
                (24, 24, 24, 5, 1, px(0xff00_0000)),
                (24, 24, 24, 5, 1, px(0xffff_ffff)),
            ]);
            let image = parse_xcursor("left_ptr", &bytes, 24).expect("parse");
            assert_eq!(
                (image.width, image.height, image.xhot, image.yhot),
                (24, 24, 5, 1)
            );
            assert_eq!(&image.pixels_rgba[0..4], &[0, 0, 0, 255]);
            assert_eq!(parse_xcursor("junk", b"not a cursor", 24), None);
            assert_eq!(parse_xcursor("junk", &bytes[..20], 24), None);
            let arrow = image_from_art("left_ptr", BIBATA_24, 5, 1);
            let alias = |name: &str| XcursorImage {
                name: name.to_owned(),
                ..arrow.clone()
            };
            let (a1, a2) = (alias("default"), alias("arrow"));
            let bank = TemplateBank::from_images(vec![
                arrow,
                a1,
                a2,
                image_from_art("xterm", BIBATA_TEXT_24, 12, 12),
            ]);
            assert_eq!(bank.len(), 2);
            assert_eq!(bank.names(), ["left_ptr", "xterm"]);
            assert_eq!(
                (
                    bank.image(0).expect("arrow").xhot,
                    bank.image(0).expect("arrow").yhot
                ),
                (5, 1)
            );
            for (name, shape) in [
                ("left_ptr", CursorShape::Arrow),
                ("xterm", CursorShape::Text),
                ("hand2", CursorShape::Pointer),
                ("sb_h_double_arrow", CursorShape::Other),
                ("ew-resize", CursorShape::Other),
            ] {
                assert_eq!(classify_cursor_name(name), shape, "{name}");
                let bank = Arc::new(TemplateBank::from_images(vec![
                    image_from_art("left_ptr", BIBATA_24, 5, 1),
                    image_from_art("xterm", BIBATA_TEXT_24, 12, 12),
                    sb_h_double_arrow_image(),
                ]));
                let make = || bank_detector(&bank);
                let mut frame = bibata_frame();
                draw_image(&mut frame, bank.image(1).expect("text"), 400, 240);
                let mut detector = make();
                let d = detector
                    .detect_rgba(&frame.data, frame.width, frame.height)
                    .expect("I-beam via bank");
                assert_eq!(
                    (d.shape, d.template_name.as_str(), d.bank_index),
                    (CursorShape::Text, "xterm", Some(1))
                );
                assert!((d.x * 1920.0 - 412.0).abs() < 6.0 && (d.y * 1080.0 - 252.0).abs() < 6.0);
                let last = detector.last_template.expect("last template");
                let (mut order, mut seen) = (Vec::new(), Vec::new());
                template_order_into(
                    &detector.templates,
                    detector.last_template,
                    &mut order,
                    &mut seen,
                );
                assert_eq!(order.first(), Some(&last));
                assert_eq!(detector.templates[last].name, "xterm");
                let mask = detector.erasure_mask(&d, 24, 24).expect("exact mask");
                let glyph = BIBATA_TEXT_24
                    .bytes()
                    .filter(|p| matches!(p, b'#' | b'X'))
                    .count();
                let masked = mask.iter().filter(|v| **v > 0).count();
                assert!(
                    (masked as i64 - glyph as i64).abs() <= 4,
                    "masked {masked} glyph {glyph}"
                );
                let mut frame = bibata_frame();
                draw_image(&mut frame, bank.image(2).expect("resize"), 400, 240);
                let d = make()
                    .detect_rgba(&frame.data, frame.width, frame.height)
                    .expect("resize via bank");
                assert_eq!(
                    (d.template_name.as_str(), d.shape),
                    ("sb_h_double_arrow", CursorShape::Other)
                );
                assert!(d.confidence >= 0.8, "{}", d.confidence);
                let empty = bibata_frame();
                assert_eq!(
                    make().detect_rgba(&empty.data, empty.width, empty.height),
                    None
                );
            }
        }
    }
}
