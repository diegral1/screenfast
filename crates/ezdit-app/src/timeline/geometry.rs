use ezdit_editor::TrackLayout;
use ezdit_editor::timeline_math::{
    MAX_PIXELS_PER_SECOND, MIN_PIXELS_PER_SECOND, RULER_HEIGHT, TIMELINE_TOOLBAR_HEIGHT,
};
use ezdit_model::{Track, TrackKind};
pub(crate) const SFX_TRACK_PREFIX: &str = "SFX";
pub(crate) const SPRING_STIFFNESS: f64 = 210.0;
pub(crate) const SPRING_DAMPING: f64 = 28.0;
pub(crate) const SPRING_REST: f64 = 0.05;
pub(crate) fn zoom_fraction(pixels_per_second: f64) -> f64 {
    let ratio = MAX_PIXELS_PER_SECOND / MIN_PIXELS_PER_SECOND;
    let safe = pixels_per_second.clamp(MIN_PIXELS_PER_SECOND, MAX_PIXELS_PER_SECOND);
    (safe / MIN_PIXELS_PER_SECOND).ln() / ratio.ln()
}
pub(crate) fn pixels_per_second_at(fraction: f64) -> f64 {
    let ratio = MAX_PIXELS_PER_SECOND / MIN_PIXELS_PER_SECOND;
    let safe = fraction.clamp(0.0, 1.0);
    MIN_PIXELS_PER_SECOND * ratio.powf(safe)
}
pub(crate) fn spring_step(current: f64, velocity: f64, target: f64, dt: f64) -> (f64, f64) {
    let dt = if dt.is_finite() {
        dt.clamp(0.0, 1.0 / 30.0)
    } else {
        0.0
    };
    let velocity = if velocity.is_finite() { velocity } else { 0.0 };
    let target = if target.is_finite() { target } else { current };
    let acceleration = (target - current) * SPRING_STIFFNESS - velocity * SPRING_DAMPING;
    let next_velocity = velocity + acceleration * dt;
    (current + next_velocity * dt, next_velocity)
}
pub(crate) const HIDDEN_PLAYHEAD_X: f32 = -10_000.0;
pub(crate) fn track_viewport_x(x: f64, viewport_width: f64, header_width: f64) -> Option<f64> {
    let known = viewport_width.is_finite() && viewport_width > header_width;
    if !x.is_finite() || (known && (x < header_width || x > viewport_width)) {
        None
    } else {
        Some(x)
    }
}
pub(crate) fn clamp_scroll(value: f64, content: f64, viewport: f64) -> f64 {
    let max = (content - viewport).max(0.0);
    if !value.is_finite() {
        return 0.0;
    }
    value.clamp(0.0, max)
}
pub(crate) fn fit_pixels_per_second(duration: f64, visible_width: f64) -> f64 {
    let seconds = if duration.is_finite() {
        duration.max(0.1)
    } else {
        0.1
    };
    let width = if visible_width.is_finite() {
        visible_width.max(1.0)
    } else {
        1.0
    };
    ((width - 24.0).max(40.0) / seconds).clamp(MIN_PIXELS_PER_SECOND, MAX_PIXELS_PER_SECOND)
}
pub(crate) fn is_sfx_track(track: &Track) -> bool {
    track.kind == TrackKind::Audio && track.name.trim().starts_with(SFX_TRACK_PREFIX)
}
pub(crate) fn merge_sfx_rows(mut layout: TrackLayout, tracks: &[Track]) -> TrackLayout {
    if tracks.iter().filter(|track| is_sfx_track(track)).count() < 2 {
        return layout;
    }
    let mut rows = Vec::with_capacity(layout.rows.len());
    let mut merged_top = None;
    let mut removed = 0.0;
    for row in layout.rows.drain(..) {
        let sfx = tracks
            .iter()
            .any(|track| track.id == row.track_id && is_sfx_track(track));
        if sfx {
            if merged_top.is_none() {
                merged_top = Some(row.top);
                rows.push(row);
            } else {
                removed += row.height;
            }
        } else {
            let mut row = row;
            if merged_top.is_some_and(|top| row.top > top) {
                row.top -= removed;
            }
            rows.push(row);
        }
    }
    if removed > 0.0 {
        layout.audio_height = (layout.audio_height - removed).max(0.0);
        layout.bottom_top -= removed;
        layout.captions_top -= removed;
        layout.total_height -= removed;
    }
    layout.rows = rows;
    layout
}
pub(crate) fn audio_strip_above_audio_rows(mut layout: TrackLayout) -> TrackLayout {
    let divider_gap = (layout.audio_top - layout.divider_top).max(0.0);
    let strip_height = layout.captions_top - layout.bottom_top;
    if strip_height > 0.0 {
        let strip_top = layout.divider_top;
        for row in &mut layout.rows {
            if row.kind == TrackKind::Audio {
                row.top = row.top - divider_gap + strip_height;
            }
        }
        layout.bottom_top = strip_top;
        layout.audio_top = strip_top + strip_height;
    } else if divider_gap > 0.0 {
        for row in &mut layout.rows {
            if row.kind == TrackKind::Audio {
                row.top -= divider_gap;
            }
        }
        layout.audio_top -= divider_gap;
        layout.bottom_top -= divider_gap;
    }
    if divider_gap > 0.0 {
        layout.captions_top -= divider_gap;
        layout.total_height -= divider_gap;
    }
    layout
}
pub(crate) fn content_height(layout: &TrackLayout, extra_height: f64) -> f64 {
    layout.total_height + extra_height
}
pub(crate) const TEXT_LANE_MIN_HEIGHT: f64 = 30.0;
pub(crate) const TEXT_PAD_Y: f64 = 3.0;
pub(crate) const TEXT_PILL_HEIGHT: f64 = 20.0;
pub(crate) const TEXT_PILL_GAP: f64 = 4.0;
pub(crate) fn pack_text_rows(spans: &[(f64, f64)]) -> (Vec<usize>, usize) {
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by(|&a, &b| {
        spans[a]
            .0
            .total_cmp(&spans[b].0)
            .then_with(|| spans[a].1.total_cmp(&spans[b].1))
            .then_with(|| a.cmp(&b))
    });
    let mut rows = vec![0usize; spans.len()];
    let mut row_ends: Vec<f64> = Vec::new();
    for index in order {
        let (start, end) = spans[index];
        let row = row_ends
            .iter()
            .position(|&last_end| last_end <= start + 1e-9)
            .unwrap_or_else(|| {
                row_ends.push(end);
                row_ends.len() - 1
            });
        if row_ends[row] < end {
            row_ends[row] = end;
        }
        rows[index] = row;
    }
    (rows, row_ends.len().max(1))
}
pub(crate) fn text_lane_height(rows: usize) -> f64 {
    if rows <= 1 {
        TEXT_LANE_MIN_HEIGHT
    } else {
        let rows = rows as f64;
        2.0 * TEXT_PAD_Y + rows * TEXT_PILL_HEIGHT + (rows - 1.0) * TEXT_PILL_GAP
    }
}
pub(crate) fn text_pill_rect(row: usize, rows: usize, lane_height: f64) -> (f64, f64) {
    if rows <= 1 {
        (TEXT_PAD_Y, (lane_height - 2.0 * TEXT_PAD_Y).max(1.0))
    } else {
        (
            TEXT_PAD_Y + row as f64 * (TEXT_PILL_HEIGHT + TEXT_PILL_GAP),
            TEXT_PILL_HEIGHT,
        )
    }
}
pub(crate) const FADE_PIN_SIZE: f32 = 12.0;
pub(crate) const FADE_PIN_TOP: f32 = 2.0;
pub(crate) fn fade_pin_centers(width: f32, fade_in_px: f64, fade_out_px: f64) -> (f32, f32) {
    let half = FADE_PIN_SIZE * 0.5;
    if width <= FADE_PIN_SIZE {
        let centre = width * 0.5;
        return (centre, centre);
    }
    let in_x = (fade_in_px as f32).clamp(half, width - half);
    let out_x = (width - fade_out_px as f32).clamp(half, width - half);
    (in_x, out_x)
}
pub(crate) fn fade_drag_value(
    origin_fade: f64,
    dx: f32,
    pixels_per_second: f64,
    is_start: bool,
) -> f64 {
    let pps = if pixels_per_second.is_finite() && pixels_per_second > 0.0 {
        pixels_per_second
    } else {
        1.0
    };
    let delta = f64::from(dx) / pps;
    if is_start {
        origin_fade + delta
    } else {
        origin_fade - delta
    }
}
pub(crate) const TIMELINE_SPLITTER_HEIGHT: f64 = crate::shell::PANEL_SPLITTER_HIT as f64;
pub(crate) const TIMELINE_BREATHING: f64 = 8.0;
pub(crate) const TIMELINE_WINDOW_FRACTION: f64 = 0.62;
pub(crate) const TIMELINE_PREVIEW_RESERVE: f64 = 280.0;
pub(crate) const TIMELINE_AUTO_MIN: f64 = 200.0;
pub(crate) fn auto_timeline_height(content_height: f64, window_height: f32) -> f32 {
    let needed = TIMELINE_SPLITTER_HEIGHT
        + TIMELINE_TOOLBAR_HEIGHT
        + RULER_HEIGHT
        + content_height.max(0.0)
        + TIMELINE_BREATHING;
    let capped = if window_height.is_finite() && window_height > 0.0 {
        let window = f64::from(window_height);
        let ceiling = (window - TIMELINE_PREVIEW_RESERVE)
            .min(window * TIMELINE_WINDOW_FRACTION)
            .max(TIMELINE_AUTO_MIN);
        needed.min(ceiling)
    } else {
        needed
    };
    capped
        .max(TIMELINE_AUTO_MIN)
        .min(crate::theme::metrics::TIMELINE_MAX as f64) as f32
}
