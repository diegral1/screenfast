use ezdit_editor::{RulerTick, time_to_x};
use rune::shape::Path;
use rune::{Color, Shape};
pub(crate) fn ruler_shape(
    [width, height]: [f32; 2],
    ticks: &[RulerTick],
    scroll_left: f64,
    pixels_per_second: f64,
    label_width: f64,
    major: Color,
    minor: Color,
) -> Shape {
    let mut shape = Shape::new();
    for tick in ticks {
        let x = (label_width + time_to_x(tick.time, pixels_per_second) - scroll_left) as f32;
        if x < label_width as f32 - 1.0 || x > width + 1.0 {
            continue;
        }
        let (drop, color) = if tick.major {
            (11.0, major)
        } else {
            (4.0, minor)
        };
        shape = shape.line(
            [x, height - drop],
            [x, height],
            1.0,
            rune::LineCap::Butt,
            color,
        );
    }
    shape
}
pub(crate) fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
pub(crate) fn fade_in_points(width: f32, height: f32, fade_in_px: f64) -> Vec<[f32; 2]> {
    let fade = (fade_in_px as f32).clamp(0.0, width.max(0.0));
    const SEGMENTS: usize = 14;
    (0..=SEGMENTS)
        .map(|i| {
            let t = i as f32 / SEGMENTS as f32;
            [t * fade, height * (1.0 - smoothstep(t))]
        })
        .collect()
}
pub(crate) fn fade_out_points(width: f32, height: f32, fade_out_px: f64) -> Vec<[f32; 2]> {
    let fade = (fade_out_px as f32).clamp(0.0, width.max(0.0));
    const SEGMENTS: usize = 14;
    (0..=SEGMENTS)
        .map(|i| {
            let t = i as f32 / SEGMENTS as f32;
            [width - fade + t * fade, height * smoothstep(t)]
        })
        .collect()
}
pub(crate) fn fade_shape(
    width: f32,
    height: f32,
    fade_in_px: f64,
    fade_out_px: f64,
    fill: Color,
    line: Color,
) -> Shape {
    let mut shape = Shape::new();
    if width <= 0.0 || height <= 0.0 {
        return shape;
    }
    let in_points = fade_in_points(width, height, fade_in_px);
    if fade_in_px > 0.5 {
        shape = paint_edge(shape, &in_points, fill, line);
    }
    let out_points = fade_out_points(width, height, fade_out_px);
    if fade_out_px > 0.5 {
        shape = paint_edge(shape, &out_points, fill, line);
    }
    shape
}
fn paint_edge(shape: Shape, points: &[[f32; 2]], fill: Color, line: Color) -> Shape {
    let first_x = points.first().map_or(0.0, |p| p[0]);
    let last_x = points.last().map_or(first_x, |p| p[0]);
    let mut polygon = vec![[first_x, 0.0]];
    polygon.extend(points.iter().copied());
    polygon.push([last_x, 0.0]);
    let path = points_to_path(points);
    shape
        .fill(polygon, fill)
        .stroke_path(&path, 1.5, rune::LineCap::Round, line)
}
pub(crate) fn waveform_shape(width: f32, height: f32, peaks: &[f64], color: Color) -> Shape {
    let mut shape = Shape::new();
    if width <= 0.0 || height <= 0.0 || peaks.is_empty() {
        return shape;
    }
    let columns = (width.ceil() as usize).clamp(1, peaks.len());
    let centre = height / 2.0;
    for column in 0..columns {
        let from = column * peaks.len() / columns;
        let to = ((column + 1) * peaks.len() / columns).max(from + 1);
        let amplitude = peaks.get(from..to.min(peaks.len())).map_or(0.0, |window| {
            window
                .iter()
                .map(|peak| peak.clamp(0.0, 1.0))
                .fold(0.0_f64, f64::max)
        }) as f32;
        let half = (amplitude * centre).max(0.5);
        let x = if columns == 1 {
            width / 2.0
        } else {
            column as f32 * (width - 1.0) / (columns - 1).max(1) as f32
        };
        shape = shape.line(
            [x, centre - half],
            [x, centre + half],
            1.0,
            rune::LineCap::Butt,
            color,
        );
    }
    shape
}
fn points_to_path(points: &[[f32; 2]]) -> Path {
    let mut path = Path::new();
    if let Some((first, rest)) = points.split_first() {
        path = path.move_to(*first);
        for point in rest {
            path = path.line_to(*point);
        }
    }
    path
}
