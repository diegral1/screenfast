//! Pure preview gestures: move, resize, rotate, crop, marquee and blur edits.
use ezdit_core::{Point, Rect, Size, Viewport};
use ezdit_editor::preview_gestures::{
    self, Camera, ResizeHandle, ResizeOptions, RotateOptions, SelectableClip, SnapGuide,
    SnapOptions,
};
use ezdit_model::{BlurBlock, BlurBlockId, ClipId, ClipKind, CropRect, Transform};
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LayerHit {
    Blur(BlurBlockId),
    Webcam(ClipId),
    Clip(ClipId),
}
fn rect_contains(rect: &Rect, point: Point) -> bool {
    point.x >= rect.x
        && point.x <= rect.x + rect.width
        && point.y >= rect.y
        && point.y <= rect.y + rect.height
}
pub(crate) fn topmost_layer_hit(
    point: Point,
    blurs: &[(BlurBlockId, Rect)],
    clips: &[(ClipId, ClipKind, Rect)],
) -> Option<LayerHit> {
    for (id, rect) in blurs.iter().rev() {
        if rect_contains(rect, point) {
            return Some(LayerHit::Blur(id.clone()));
        }
    }
    for webcam_pass in [true, false] {
        for (id, kind, rect) in clips.iter().rev() {
            let webcam = *kind == ClipKind::Webcam;
            if webcam == webcam_pass && rect_contains(rect, point) {
                return Some(if webcam {
                    LayerHit::Webcam(id.clone())
                } else {
                    LayerHit::Clip(id.clone())
                });
            }
        }
    }
    None
}
pub(crate) fn body_click_target(
    point: Point,
    clips: &[(ClipId, ClipKind, Rect)],
    selected: &ClipId,
) -> Option<ClipId> {
    match topmost_layer_hit(point, &[], clips) {
        Some(LayerHit::Webcam(id) | LayerHit::Clip(id)) => Some(id),
        _ => clips
            .iter()
            .rev()
            .find(|(id, _, rect)| id == selected && rect_contains(rect, point))
            .map(|(id, _, _)| id.clone()),
    }
}
pub(crate) fn blur_has_chrome(selected: bool) -> bool {
    selected
}
pub(crate) const MIN_CROP: f64 = 0.02;
pub(crate) const MIN_BLUR: f64 = 12.0;
pub(crate) const SNAP_SCREEN_PX: f64 = 8.0;
#[derive(Clone, Debug)]
/// A live gesture. `start` is the project-space point where the pointer went down.
pub struct Gesture {
    kind: Kind,
    start: Point,
    viewport: Viewport,
    camera: Camera,
    canvas: Size,
    safe_area: Option<Rect>,
    targets: Vec<Rect>,
}
#[derive(Clone, Debug)]
enum Kind {
    Move {
        origins: Vec<(ClipId, Transform)>,
        bubble: Option<ClipId>,
    },
    Resize {
        id: ClipId,
        origin: Transform,
        handle: ResizeHandle,
    },
    Rotate {
        id: ClipId,
        origin: Transform,
    },
    Marquee {
        base: Vec<ClipId>,
        clips: Vec<SelectableClip>,
    },
    Crop {
        id: ClipId,
        origin: CropRect,
        handle: ResizeHandle,
        frame: Size,
    },
    BlurMove {
        id: BlurBlockId,
        origin: BlurBlock,
        origin_rect: Rect,
    },
    BlurResize {
        id: BlurBlockId,
        origin: BlurBlock,
        origin_rect: Rect,
        handle: ResizeHandle,
    },
}
#[derive(Clone, Debug, Default)]
/// What one pointer sample produced.
pub struct Update {
    /// New transforms for moved/resized/rotated clips.
    pub transforms: Vec<(ClipId, Transform)>,
    pub(crate) crop: Option<(ClipId, CropRect)>,
    pub(crate) blur: Option<BlurBlock>,
    pub(crate) guides: Vec<SnapGuide>,
    pub(crate) marquee: Option<Rect>,
}
#[derive(Clone, Debug)]
/// Inputs shared by every gesture.
pub struct GestureContext {
    /// Project canvas in pixels.
    pub canvas: Size,
    /// Compositor camera at the press.
    pub camera: Camera,
    /// Preview mapping at the press.
    pub viewport: Viewport,
    /// Padded safe area for magnetic padding snaps.
    pub safe_area: Option<Rect>,
    /// Axis-aligned bounds of the other visible clips.
    pub targets: Vec<Rect>,
}
impl GestureContext {
    fn snap_threshold(&self) -> f64 {
        SNAP_SCREEN_PX / (self.viewport.scale * self.camera.scale).max(1e-4)
    }
    fn snap_options(&self) -> SnapOptions {
        SnapOptions {
            canvas: self.canvas,
            targets: self.targets.clone(),
            safe_area: self.safe_area,
            threshold: self.snap_threshold(),
        }
    }
}
impl Gesture {
    pub(crate) fn move_clips(
        context: &GestureContext,
        start: Point,
        origins: Vec<(ClipId, Transform)>,
        bubble: Option<ClipId>,
    ) -> Self {
        Self::new(Kind::Move { origins, bubble }, context, start)
    }
    /// Starts resizing one clip from a handle.
    pub fn resize_clip(
        context: &GestureContext,
        start: Point,
        id: ClipId,
        origin: Transform,
        handle: ResizeHandle,
    ) -> Self {
        Self::new(Kind::Resize { id, origin, handle }, context, start)
    }
    pub(crate) fn rotate_clip(
        context: &GestureContext,
        start: Point,
        id: ClipId,
        origin: Transform,
    ) -> Self {
        Self::new(Kind::Rotate { id, origin }, context, start)
    }
    pub(crate) fn marquee(
        context: &GestureContext,
        start: Point,
        base: Vec<ClipId>,
        clips: Vec<SelectableClip>,
    ) -> Self {
        Self::new(Kind::Marquee { base, clips }, context, start)
    }
    pub(crate) fn crop_clip(
        context: &GestureContext,
        start: Point,
        id: ClipId,
        origin: CropRect,
        handle: ResizeHandle,
        frame: Size,
    ) -> Self {
        let kind = Kind::Crop {
            id,
            origin,
            handle,
            frame,
        };
        Self::new(kind, context, start)
    }
    pub(crate) fn move_blur(context: &GestureContext, start: Point, origin: BlurBlock) -> Self {
        let origin_rect = blur_project_rect(&origin, context.canvas);
        let kind = Kind::BlurMove {
            id: origin.id.clone(),
            origin,
            origin_rect,
        };
        Self::new(kind, context, start)
    }
    pub(crate) fn resize_blur(
        context: &GestureContext,
        start: Point,
        origin: BlurBlock,
        handle: ResizeHandle,
    ) -> Self {
        let origin_rect = blur_project_rect(&origin, context.canvas);
        let kind = Kind::BlurResize {
            id: origin.id.clone(),
            origin,
            origin_rect,
            handle,
        };
        Self::new(kind, context, start)
    }
    fn new(kind: Kind, context: &GestureContext, start: Point) -> Self {
        Self {
            kind,
            start,
            viewport: context.viewport,
            camera: context.camera,
            canvas: context.canvas,
            safe_area: context.safe_area,
            targets: context.targets.clone(),
        }
    }
    fn context(&self) -> GestureContext {
        GestureContext {
            canvas: self.canvas,
            camera: self.camera,
            viewport: self.viewport,
            safe_area: self.safe_area,
            targets: self.targets.clone(),
        }
    }
    /// Applies a pointer sample at a project-space point.
    pub fn update(&self, world: Point, keep_aspect: bool) -> Update {
        match &self.kind {
            Kind::Move { origins, bubble } => {
                let mut update = Update::default();
                let dx = world.x - self.start.x;
                let dy = world.y - self.start.y;
                let context = self.context();
                let place = |offset: Point| -> Vec<(ClipId, Transform)> {
                    origins
                        .iter()
                        .map(|(id, origin)| {
                            let moved =
                                preview_gestures::translate_transform(origin, offset.x, offset.y);
                            (id.clone(), preview_gestures::sanitize_transform(&moved))
                        })
                        .collect()
                };
                let mut drafts = place(Point::new(dx, dy));
                let mut guides = Vec::new();
                let mut snapped = false;
                if let Some(bubble_id) = bubble
                    && let Some((_, transform)) = drafts.iter().find(|(id, _)| id == bubble_id)
                    && let Some(corner) = preview_gestures::snap_bubble_corner(
                        preview_gestures::bounds_of(transform),
                        self.canvas,
                        context.snap_threshold(),
                        preview_gestures::BUBBLE_MARGIN,
                    )
                {
                    snapped = true;
                    drafts = place(Point::new(dx + corner.dx, dy + corner.dy));
                }
                if !snapped {
                    let transforms: Vec<Transform> =
                        drafts.iter().map(|(_, transform)| *transform).collect();
                    if let Some(bounds) = preview_gestures::union_bounds(&transforms) {
                        let outcome =
                            preview_gestures::snap_bounds(bounds, &context.snap_options());
                        guides = outcome.guides;
                        if outcome.dx != 0.0 || outcome.dy != 0.0 {
                            drafts = place(Point::new(dx + outcome.dx, dy + outcome.dy));
                        }
                    }
                }
                let transforms: Vec<Transform> =
                    drafts.iter().map(|(_, transform)| *transform).collect();
                if let Some(bounds) = preview_gestures::union_bounds(&transforms) {
                    let correction =
                        preview_gestures::clamp_bounds_to_canvas(bounds, self.canvas, 0.0);
                    if correction.x != 0.0 || correction.y != 0.0 {
                        for (_, transform) in &mut drafts {
                            *transform = preview_gestures::translate_transform(
                                transform,
                                correction.x,
                                correction.y,
                            );
                        }
                    }
                }
                update.transforms = drafts;
                update.guides = guides;
                update
            }
            Kind::Resize { id, origin, handle } => {
                let delta = Point::new(world.x - self.start.x, world.y - self.start.y);
                let context = self.context();
                let options = ResizeOptions {
                    keep_aspect,
                    from_center: false,
                    min_size: None,
                };
                let result = preview_gestures::resize_transform_snapped(
                    origin,
                    *handle,
                    delta,
                    options,
                    Some(&context.snap_options()),
                );
                let transform = preview_gestures::clamp_transform_to_canvas(
                    &result.transform,
                    self.canvas,
                    0.0,
                );
                Update {
                    transforms: vec![(id.clone(), transform)],
                    guides: result.guides,
                    ..Update::default()
                }
            }
            Kind::Rotate { id, origin } => {
                let options = RotateOptions {
                    snap: true,
                    snap_step: None,
                };
                let transform =
                    preview_gestures::rotate_transform(origin, self.start, world, options);
                Update {
                    transforms: vec![(id.clone(), transform)],
                    ..Update::default()
                }
            }
            Kind::Marquee { .. } => Update {
                marquee: Some(preview_gestures::rect_from_points(self.start, world)),
                ..Update::default()
            },
            Kind::Crop {
                id,
                origin,
                handle,
                frame,
            } => {
                let delta = Point::new(world.x - self.start.x, world.y - self.start.y);
                let next = resize_crop(origin, *handle, delta, *frame);
                Update {
                    crop: Some((id.clone(), next)),
                    ..Update::default()
                }
            }
            Kind::BlurMove {
                id,
                origin,
                origin_rect,
            } => {
                let dx = world.x - self.start.x;
                let dy = world.y - self.start.y;
                let mut rect = Rect::new(
                    origin_rect.x + dx,
                    origin_rect.y + dy,
                    origin_rect.width,
                    origin_rect.height,
                );
                let correction = clamp_rect(rect, self.canvas);
                rect.x += correction.x;
                rect.y += correction.y;
                Update {
                    blur: Some(blur_block_from_rect(origin, id, rect, self.canvas)),
                    ..Update::default()
                }
            }
            Kind::BlurResize {
                id,
                origin,
                origin_rect,
                handle,
            } => {
                let delta = Point::new(world.x - self.start.x, world.y - self.start.y);
                let rect = if keep_aspect {
                    resize_rect_keep_aspect(*origin_rect, *handle, delta, MIN_BLUR)
                } else {
                    resize_rect(*origin_rect, *handle, delta, MIN_BLUR)
                };
                Update {
                    blur: Some(blur_block_from_rect(origin, id, rect, self.canvas)),
                    ..Update::default()
                }
            }
        }
    }
    pub(crate) fn marquee_selection(&self, world: Point) -> Vec<ClipId> {
        let Kind::Marquee { base, clips } = &self.kind else {
            return Vec::new();
        };
        let rect = preview_gestures::rect_from_points(self.start, world);
        let hits = preview_gestures::marquee_selection(clips, rect);
        let mut merged: Vec<ClipId> = base.clone();
        for id in hits {
            let id = ClipId::from(id.as_str());
            if !merged.contains(&id) {
                merged.push(id);
            }
        }
        merged
    }
    pub(crate) fn is_marquee(&self) -> bool {
        matches!(self.kind, Kind::Marquee { .. })
    }
}
pub(crate) fn handle_signs(handle: ResizeHandle) -> (f64, f64) {
    match handle {
        ResizeHandle::Nw => (-1.0, -1.0),
        ResizeHandle::N => (0.0, -1.0),
        ResizeHandle::Ne => (1.0, -1.0),
        ResizeHandle::E => (1.0, 0.0),
        ResizeHandle::Se => (1.0, 1.0),
        ResizeHandle::S => (0.0, 1.0),
        ResizeHandle::Sw => (-1.0, 1.0),
        ResizeHandle::W => (-1.0, 0.0),
    }
}
pub(crate) fn resize_rect(rect: Rect, handle: ResizeHandle, delta: Point, min_size: f64) -> Rect {
    let (sx, sy) = handle_signs(handle);
    let mut left = rect.x;
    let mut top = rect.y;
    let mut right = rect.x + rect.width;
    let mut bottom = rect.y + rect.height;
    if sx < 0.0 {
        left = (left + delta.x).min(right - min_size);
    } else if sx > 0.0 {
        right = (right + delta.x).max(left + min_size);
    }
    if sy < 0.0 {
        top = (top + delta.y).min(bottom - min_size);
    } else if sy > 0.0 {
        bottom = (bottom + delta.y).max(top + min_size);
    }
    Rect::new(left, top, right - left, bottom - top)
}
pub(crate) fn resize_rect_keep_aspect(
    rect: Rect,
    handle: ResizeHandle,
    delta: Point,
    min_size: f64,
) -> Rect {
    let free = resize_rect(rect, handle, delta, min_size);
    let (sx, sy) = handle_signs(handle);
    let min_k = (min_size / rect.width.max(1.0)).max(min_size / rect.height.max(1.0));
    let k = if sx != 0.0 && sy != 0.0 {
        let kx = free.width / rect.width.max(1.0);
        let ky = free.height / rect.height.max(1.0);
        if (kx - 1.0).abs() >= (ky - 1.0).abs() {
            kx
        } else {
            ky
        }
    } else if sx != 0.0 {
        free.width / rect.width.max(1.0)
    } else {
        free.height / rect.height.max(1.0)
    }
    .max(min_k.max(0.01));
    let (width, height) = (rect.width * k, rect.height * k);
    let anchor = |start: f64, size: f64, scaled: f64, s: f64| {
        if s < 0.0 {
            start + size - scaled
        } else if s > 0.0 {
            start
        } else {
            start + size / 2.0 - scaled / 2.0
        }
    };
    Rect::new(
        anchor(rect.x, rect.width, width, sx),
        anchor(rect.y, rect.height, height, sy),
        width,
        height,
    )
}
pub(crate) fn blur_project_rect(block: &BlurBlock, canvas: Size) -> Rect {
    let width = block.width * canvas.width;
    let height = block.height * canvas.height;
    Rect::new(
        block.x * canvas.width - width / 2.0,
        block.y * canvas.height - height / 2.0,
        width,
        height,
    )
}
pub(crate) fn blur_block_from_rect(
    origin: &BlurBlock,
    id: &BlurBlockId,
    rect: Rect,
    canvas: Size,
) -> BlurBlock {
    let canvas_width = canvas.width.max(1.0);
    let canvas_height = canvas.height.max(1.0);
    let mut next = origin.clone();
    next.x = ((rect.x + rect.width / 2.0) / canvas_width).clamp(0.0, 1.0);
    next.y = ((rect.y + rect.height / 2.0) / canvas_height).clamp(0.0, 1.0);
    let (min_size, max_size) = (
        ezdit_scene::blur::MIN_BLUR_SIZE,
        ezdit_scene::blur::MAX_BLUR_SIZE,
    );
    next.width = (rect.width / canvas_width).clamp(min_size, max_size);
    next.height = (rect.height / canvas_height).clamp(min_size, max_size);
    next.id = id.clone();
    next
}
fn clamp_rect(rect: Rect, canvas: Size) -> Point {
    preview_gestures::clamp_bounds_to_canvas(rect, canvas, 0.0)
}
pub(crate) fn resize_crop(
    origin: &CropRect,
    handle: ResizeHandle,
    delta: Point,
    frame: Size,
) -> CropRect {
    let width = frame.width.max(1.0);
    let height = frame.height.max(1.0);
    let (sx, sy) = handle_signs(handle);
    let dx = delta.x / width;
    let dy = delta.y / height;
    let mut left = origin.x.clamp(0.0, 1.0);
    let mut top = origin.y.clamp(0.0, 1.0);
    let mut right = (origin.x + origin.width).clamp(left, 1.0);
    let mut bottom = (origin.y + origin.height).clamp(top, 1.0);
    if sx < 0.0 {
        left = (left + dx).clamp(0.0, right - MIN_CROP);
    } else if sx > 0.0 {
        right = (right + dx).clamp(left + MIN_CROP, 1.0);
    }
    if sy < 0.0 {
        top = (top + dy).clamp(0.0, bottom - MIN_CROP);
    } else if sy > 0.0 {
        bottom = (bottom + dy).clamp(top + MIN_CROP, 1.0);
    }
    CropRect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }
}
