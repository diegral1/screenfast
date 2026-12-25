//! Preview fitting and coordinate mapping.
use crate::util::finite;
use ezdit_core::{Point, Rect, Size, Viewport};
fn is_finite_rect(r: Rect) -> bool {
    r.x.is_finite() && r.y.is_finite() && r.width.is_finite() && r.height.is_finite()
}
/// Writes the preview viewport for a project frame, reusing `out`.
pub fn write_fit_viewport(
    out: &mut Viewport,
    canvas_width: f64,
    canvas_height: f64,
    box_width: f64,
    box_height: f64,
    padding: f64,
    content: Option<Rect>,
) -> &mut Viewport {
    let (cw, ch) = (
        finite(canvas_width, 1.0).max(1.0),
        finite(canvas_height, 1.0).max(1.0),
    );
    let (bw, bh) = (
        finite(box_width, 1.0).max(1.0),
        finite(box_height, 1.0).max(1.0),
    );
    let pad = finite(padding, 0.0).max(0.0);
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (0.0_f64, 0.0_f64, cw, ch);
    if let Some(c) = content.filter(|r| is_finite_rect(*r)) {
        min_x = min_x.min(c.x);
        min_y = min_y.min(c.y);
        max_x = max_x.max(c.x + c.width);
        max_y = max_y.max(c.y + c.height);
    }
    let (tw, th) = ((max_x - min_x).max(1.0), (max_y - min_y).max(1.0));
    let scale = ((bw - pad * 2.0).max(1.0) / tw)
        .min((bh - pad * 2.0).max(1.0) / th)
        .max(1e-6);
    out.scale = scale;
    out.offset_x = (bw - tw * scale) / 2.0 - min_x * scale;
    out.offset_y = (bh - th * scale) / 2.0 - min_y * scale;
    out
}
/// Convenience allocation for one-off layout and tests.
pub fn fit_viewport(canvas: Size, box_size: Size, padding: f64, content: Option<Rect>) -> Viewport {
    let mut out = Viewport::default();
    write_fit_viewport(
        &mut out,
        canvas.width,
        canvas.height,
        box_size.width,
        box_size.height,
        padding,
        content,
    );
    out
}
/// Fits a project frame inside a preview box, letterboxing as needed.
pub fn fit_project(
    project_width: f64,
    project_height: f64,
    box_width: f64,
    box_height: f64,
    padding: f64,
) -> Viewport {
    fit_viewport(
        Size::new(project_width, project_height),
        Size::new(box_width, box_height),
        padding,
        None,
    )
}
/// Largest axis-aligned box by area; the main clip in the preview.
pub fn largest_rect(rects: &[Rect]) -> Option<Rect> {
    let (mut best, mut best_area) = (None, 0.0);
    for r in rects.iter().filter(|r| is_finite_rect(**r)) {
        let area = r.width.max(0.0) * r.height.max(0.0);
        if area > best_area {
            (best, best_area) = (Some(*r), area);
        }
    }
    best
}
/// Maps a world-space point to preview pixels.
pub fn world_to_viewport(viewport: Viewport, x: f64, y: f64) -> Point {
    Point::new(
        viewport.offset_x + x * viewport.scale,
        viewport.offset_y + y * viewport.scale,
    )
}
/// Maps a preview-space point back to project pixels.
pub fn viewport_to_world(viewport: Viewport, x: f64, y: f64) -> Point {
    let scale = if viewport.scale > 0.0 {
        viewport.scale
    } else {
        1.0
    };
    Point::new(
        (x - viewport.offset_x) / scale,
        (y - viewport.offset_y) / scale,
    )
}
