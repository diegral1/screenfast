//! Timeline geometry: mapping, ruler ticks, lane layout, snapping and fades.
use crate::timecode::format_ruler_time;
use crate::util::{clamp, finite, js_round, round_time};
use ezdit_core::ClipId;
use ezdit_model::{Clip, Project, Track, TrackKind};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashSet;
/// Toolbar height above the ruler.
pub const TIMELINE_TOOLBAR_HEIGHT: f64 = 36.0;
/// Ruler height.
pub const RULER_HEIGHT: f64 = 28.0;
/// Width of the track label column.
pub const LABEL_WIDTH: f64 = 176.0;
pub(crate) const EFFECTS_LANE_HEIGHT: f64 = 28.0;
pub(crate) const TOP_STRIP_HEIGHT: f64 = 20.0;
pub(crate) const DIVIDER_HEIGHT: f64 = 18.0;
pub(crate) const BOTTOM_STRIP_HEIGHT: f64 = 18.0;
pub(crate) const CAPTIONS_LANE_HEIGHT: f64 = 30.0;
pub(crate) const ADD_STRIP_HEIGHT: f64 = 24.0;
pub(crate) const COMPACT_VIEWPORT_HEIGHT: f64 = 860.0;
/// Shortest clip the timeline allows.
pub const MIN_CLIP_DURATION: f64 = 0.1;
/// Minimum horizontal zoom.
pub const MIN_PIXELS_PER_SECOND: f64 = 8.0;
/// Maximum horizontal zoom.
pub const MAX_PIXELS_PER_SECOND: f64 = 480.0;
/// Default horizontal zoom.
pub const DEFAULT_PIXELS_PER_SECOND: f64 = 70.0;
/// Snap threshold in screen pixels.
pub const SNAP_THRESHOLD_PX: f64 = 8.0;
/// How close two clip edges must be to count as a crossfade candidate.
pub const CROSSFADE_EPSILON: f64 = 0.03;
const TICK_STEPS: [f64; 13] = [
    0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0,
];
/// Clamps a horizontal zoom to the supported range.
pub fn clamp_pixels_per_second(value: f64) -> f64 {
    clamp(
        finite(value, DEFAULT_PIXELS_PER_SECOND),
        MIN_PIXELS_PER_SECOND,
        MAX_PIXELS_PER_SECOND,
    )
}
/// Converts a timeline time to a content-space x coordinate (never negative).
pub fn time_to_x(time: f64, pixels_per_second: f64) -> f64 {
    (time * pixels_per_second).max(0.0)
}
/// Converts a content-space x coordinate to seconds (never negative).
pub fn x_to_time(x: f64, pixels_per_second: f64) -> f64 {
    (x / pixels_per_second).max(0.0)
}
/// Smallest "nice" interval whose major ticks are at least `min_spacing_px` apart.
pub fn major_tick_interval(pixels_per_second: f64, min_spacing_px: f64) -> f64 {
    TICK_STEPS
        .iter()
        .copied()
        .find(|s| s * pixels_per_second >= min_spacing_px)
        .unwrap_or(600.0)
}
/// Alias for [`major_tick_interval`] with the default spacing.
pub fn tick_interval(pixels_per_second: f64) -> f64 {
    major_tick_interval(pixels_per_second, 78.0)
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// One ruler tick.
pub struct RulerTick {
    /// Tick time in seconds.
    pub time: f64,
    /// Whether this is a major (labelled) tick.
    pub major: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Formatted label, on major ticks only.
    pub label: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A half-open visible time window.
pub struct TimeRange {
    /// Window start in seconds.
    pub start: f64,
    /// Window end in seconds.
    pub end: f64,
}
/// Builds ruler ticks, optionally limited to a visible window.
pub fn build_ticks(
    duration: f64,
    pixels_per_second: f64,
    range: Option<TimeRange>,
) -> Vec<RulerTick> {
    let major = major_tick_interval(pixels_per_second, 78.0);
    let minor = major / 5.0;
    let digits = u32::from(major < 1.0);
    let last = duration.max(0.0) + major;
    let first = range.map_or(0.0, |r| (r.start - minor).max(0.0));
    let end = range.map_or(last, |r| last.min(r.end + minor));
    let mut ticks = Vec::new();
    let mut index = (first / minor - 1e-9).floor().max(0.0) as i64;
    loop {
        if ticks.len() >= 5000 {
            break;
        }
        let raw = index as f64 * minor;
        if raw > end + 1e-9 {
            break;
        }
        let time = round_time(raw);
        let is_major = index % 5 == 0;
        ticks.push(RulerTick {
            time,
            major: is_major,
            label: is_major.then(|| format_ruler_time(time, digits)),
        });
        index += 1;
    }
    ticks
}
/// Total scrollable timeline width in pixels.
pub fn timeline_width(duration: f64, pixels_per_second: f64) -> f64 {
    (time_to_x(duration, pixels_per_second) + 240.0).max(640.0)
}
/// The time window currently on screen, expanded by an overscan band.
pub fn visible_time_range(
    scroll_left: f64,
    viewport_width: f64,
    pixels_per_second: f64,
    label_width: f64,
    overscan_px: f64,
) -> TimeRange {
    if viewport_width <= 0.0 {
        return TimeRange {
            start: 0.0,
            end: f64::INFINITY,
        };
    }
    let pps = pixels_per_second.max(f64::EPSILON);
    TimeRange {
        start: (scroll_left - label_width - overscan_px).max(0.0) / pps,
        end: (scroll_left + viewport_width - label_width + overscan_px).max(0.0) / pps,
    }
}
/// Returns `true` when a clip intersects a time range.
pub fn clip_intersects_range(start: f64, duration: f64, range: TimeRange) -> bool {
    start + duration >= range.start && start <= range.end
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Timeline density name.
pub enum TimelineDensityName {
    /// Full-height density.
    Normal,
    /// Reduced-height density.
    Compact,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Lane metrics for one density.
pub struct TimelineDensity {
    /// Density this metric set describes.
    pub name: TimelineDensityName,
    /// Track heights for this density.
    pub track_height: TrackHeight,
    /// Effects lane height.
    pub effects_lane: f64,
    /// Add-video strip height.
    pub top_strip: f64,
    /// Video/audio divider height.
    pub divider: f64,
    /// Add-audio strip height.
    pub bottom_strip: f64,
    /// Captions lane height.
    pub captions_lane: f64,
    /// Collapsed-lane add strip height.
    pub add_strip: f64,
}
/// Video and audio track heights.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackHeight {
    /// The `video`.
    pub video: f64,
    /// The `audio`.
    pub audio: f64,
}
/// Normal or compact density metrics.
pub fn density_metrics(name: TimelineDensityName) -> TimelineDensity {
    let normal = name == TimelineDensityName::Normal;
    let track_height = if normal {
        TrackHeight {
            video: 48.0,
            audio: 38.0,
        }
    } else {
        TrackHeight {
            video: 42.0,
            audio: 34.0,
        }
    };
    TimelineDensity {
        name,
        track_height,
        effects_lane: EFFECTS_LANE_HEIGHT,
        top_strip: if normal { TOP_STRIP_HEIGHT } else { 18.0 },
        divider: DIVIDER_HEIGHT,
        bottom_strip: if normal { BOTTOM_STRIP_HEIGHT } else { 16.0 },
        captions_lane: CAPTIONS_LANE_HEIGHT,
        add_strip: ADD_STRIP_HEIGHT,
    }
}
/// Chooses compact density on short viewports.
pub fn timeline_density(viewport_height: f64) -> TimelineDensityName {
    if viewport_height.is_finite() && viewport_height < COMPACT_VIEWPORT_HEIGHT {
        TimelineDensityName::Compact
    } else {
        TimelineDensityName::Normal
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Visibility of the collapsible effects and captions lanes.
pub struct TimelineLaneVisibility {
    /// Effects lane visibility override, when set.
    pub effects: Option<bool>,
    /// Captions lane visibility override, when set.
    pub captions: Option<bool>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// One laid-out track row.
pub struct TrackLayoutRow {
    /// Track this row lays out.
    pub track_id: ezdit_core::TrackId,
    /// Track kind (video or audio).
    pub kind: TrackKind,
    /// Row top offset in pixels.
    pub top: f64,
    /// Row height in pixels.
    pub height: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// The stacked timeline layout.
pub struct TrackLayout {
    /// Laid-out track rows in stack order.
    pub rows: Vec<TrackLayoutRow>,
    /// Effects lane top offset.
    pub effects_top: f64,
    /// Effects lane height.
    pub effects_height: f64,
    /// Whether the effects lane is collapsed.
    pub effects_collapsed: bool,
    /// Add-video strip top offset.
    pub video_strip_top: f64,
    /// First video track top offset.
    pub video_top: f64,
    /// Total video tracks height.
    pub video_height: f64,
    /// Divider top offset.
    pub divider_top: f64,
    /// First audio track top offset.
    pub audio_top: f64,
    /// Total audio tracks height.
    pub audio_height: f64,
    /// Add-audio strip top offset.
    pub bottom_top: f64,
    /// Captions lane top offset.
    pub captions_top: f64,
    /// Captions lane height.
    pub captions_height: f64,
    /// Whether the captions lane is collapsed.
    pub captions_collapsed: bool,
    /// Total stacked height in pixels.
    pub total_height: f64,
}
fn add_rows(
    tracks: &[Track],
    kind: TrackKind,
    height: f64,
    y: &mut f64,
    rows: &mut Vec<TrackLayoutRow>,
) {
    for track in tracks.iter().filter(|t| t.kind == kind) {
        rows.push(TrackLayoutRow {
            track_id: track.id.clone(),
            kind,
            top: *y,
            height,
        });
        *y += height;
    }
}
/// Stacks effects, video, audio and captions lanes.
pub fn layout_tracks(
    tracks: &[Track],
    density: TimelineDensityName,
    visibility: TimelineLaneVisibility,
) -> TrackLayout {
    let m = density_metrics(density);
    let mut rows = Vec::new();
    let mut y = 0.0;
    let effects_collapsed = visibility.effects == Some(false);
    let effects_height = if effects_collapsed {
        m.add_strip
    } else {
        m.effects_lane
    };
    y += effects_height;
    let video_strip_top = y;
    y += m.top_strip;
    let video_top = y;
    add_rows(
        tracks,
        TrackKind::Video,
        m.track_height.video,
        &mut y,
        &mut rows,
    );
    let video_height = y - video_top;
    let divider_top = y;
    y += m.divider;
    let audio_top = y;
    add_rows(
        tracks,
        TrackKind::Audio,
        m.track_height.audio,
        &mut y,
        &mut rows,
    );
    let audio_height = y - audio_top;
    let bottom_top = y;
    y += m.bottom_strip;
    let captions_top = y;
    let captions_collapsed = visibility.captions == Some(false);
    let captions_height = if captions_collapsed {
        m.add_strip
    } else {
        m.captions_lane
    };
    y += captions_height;
    TrackLayout {
        rows,
        effects_top: 0.0,
        effects_height,
        effects_collapsed,
        video_strip_top,
        video_top,
        video_height,
        divider_top,
        audio_top,
        audio_height,
        bottom_top,
        captions_top,
        captions_height,
        captions_collapsed,
        total_height: y,
    }
}
const TIMELINE_PANEL_MIN: f64 = 240.0;
const TIMELINE_PANEL_MAX: f64 = 480.0;
/// Panel height showing every default lane; computed arithmetically (no layout rows/clones).
pub fn default_timeline_panel_height(
    tracks: &[Track],
    density: TimelineDensityName,
    visibility: TimelineLaneVisibility,
    viewport_height: f64,
) -> f64 {
    let m = density_metrics(density);
    let count = |kind: TrackKind| tracks.iter().filter(|t| t.kind == kind).count() as f64;
    let total = (if visibility.effects == Some(false) {
        m.add_strip
    } else {
        m.effects_lane
    }) + m.top_strip
        + count(TrackKind::Video) * m.track_height.video
        + m.divider
        + count(TrackKind::Audio) * m.track_height.audio
        + m.bottom_strip
        + if visibility.captions == Some(false) {
            m.add_strip
        } else {
            m.captions_lane
        };
    let content = TIMELINE_TOOLBAR_HEIGHT + RULER_HEIGHT + total + 2.0;
    js_round(
        TIMELINE_PANEL_MAX
            .min(TIMELINE_PANEL_MIN.max(finite(viewport_height, 900.0) - 260.0))
            .min(content.max(TIMELINE_PANEL_MIN)),
    )
}
/// Whether a row falls inside the visible band (with overscan).
pub fn is_row_visible(
    top: f64,
    height: f64,
    view_top: f64,
    view_bottom: f64,
    overscan: f64,
) -> bool {
    top - overscan < view_bottom && top + height + overscan > view_top
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
/// What produced a snap target.
pub enum SnapKind {
    /// The playhead position.
    Playhead,
    /// A clip's start edge.
    ClipStart,
    /// A clip's end edge.
    ClipEnd,
    /// The timeline origin (0s).
    TimelineStart,
    /// A background grid line.
    Grid,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A candidate edge or playhead the user can snap to.
pub struct SnapTarget {
    /// Target time in seconds.
    pub time: f64,
    /// What produced this target.
    pub kind: SnapKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Owning clip, for clip-edge targets.
    pub clip_id: Option<ClipId>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// The result of snapping one time value.
pub struct SnapResult {
    /// Snapped time in seconds.
    pub time: f64,
    /// Target snapped to, when inside the threshold.
    pub target: Option<SnapTarget>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// The result of snapping a moving clip.
pub struct MoveSnapResult {
    /// Snapped clip start in seconds.
    pub start: f64,
    /// Guide time to draw, when snapped.
    pub guide: Option<f64>,
    /// Target snapped to, when inside the threshold.
    pub target: Option<SnapTarget>,
}
fn grid_target(time: f64) -> SnapTarget {
    snap_target(time, SnapKind::Grid, None)
}
/// Nearest line of the background grid, or `None` when disabled.
pub fn nearest_grid_time(time: f64, grid_step: f64) -> Option<f64> {
    (time.is_finite() && grid_step.is_finite() && grid_step > 0.0)
        .then(|| (js_round(time / grid_step) * grid_step).max(0.0))
}
/// Snaps a single time to the closest target inside `threshold`.
pub fn snap_time(
    time: f64,
    targets: &[SnapTarget],
    threshold: f64,
    grid_step: Option<f64>,
) -> SnapResult {
    let mut best: Option<SnapTarget> = None;
    let mut best_delta = threshold;
    if let Some(grid) = grid_step.and_then(|s| nearest_grid_time(time, s))
        && (time - grid).abs() <= best_delta
    {
        best_delta = (time - grid).abs();
        best = Some(grid_target(grid));
    }
    for target in targets {
        let delta = (time - target.time).abs();
        if delta <= best_delta {
            best_delta = delta;
            best = Some(target.clone());
        }
    }
    best.map_or(SnapResult { time, target: None }, |t| SnapResult {
        time: t.time,
        target: Some(t),
    })
}
/// Snaps a moving clip so either its start or its end lands on a target.
pub fn snap_move(
    start: f64,
    duration: f64,
    targets: &[SnapTarget],
    threshold: f64,
    grid_step: Option<f64>,
) -> MoveSnapResult {
    let (mut best_start, mut best_guide, mut best_target, mut best_delta) =
        (start, None, None, threshold);
    macro_rules! consider {
        ($cand:expr, $guide:expr, $target:expr) => {{
            let d = ($cand - start).abs();
            if d <= best_delta {
                best_delta = d;
                best_start = $cand;
                best_guide = Some($guide);
                best_target = Some($target);
            }
        }};
    }
    if let Some(step) = grid_step {
        if let Some(g) = nearest_grid_time(start, step) {
            consider!(g, g, grid_target(g));
        }
        if let Some(g) = nearest_grid_time(start + duration, step) {
            consider!(g - duration, g, grid_target(g));
        }
    }
    for target in targets {
        if (start - target.time).abs() <= best_delta {
            consider!(target.time, target.time, target.clone());
        }
        if (start + duration - target.time).abs() <= best_delta {
            consider!(target.time - duration, target.time, target.clone());
        }
    }
    let clamped = best_start.max(0.0);
    MoveSnapResult {
        start: clamped,
        guide: best_guide.filter(|_| (clamped - best_start).abs() < 1e-9),
        target: best_target,
    }
}
fn snap_target(time: f64, kind: SnapKind, clip_id: Option<ClipId>) -> SnapTarget {
    SnapTarget {
        time,
        kind,
        clip_id,
    }
}
/// Collects snap targets from every visible clip, the playhead and the origin.
pub fn collect_snap_targets(
    project: &Project,
    exclude: &HashSet<ClipId>,
    playhead_time: f64,
) -> Vec<SnapTarget> {
    let mut targets = vec![snap_target(0.0, SnapKind::TimelineStart, None)];
    if playhead_time.is_finite() && playhead_time >= 0.0 {
        targets.push(snap_target(playhead_time, SnapKind::Playhead, None));
    }
    for track in &project.tracks {
        for clip in &track.clips {
            if !exclude.contains(&clip.id) {
                targets.push(snap_target(
                    clip.start,
                    SnapKind::ClipStart,
                    Some(clip.id.clone()),
                ));
                targets.push(snap_target(
                    clip.start + clip.duration,
                    SnapKind::ClipEnd,
                    Some(clip.id.clone()),
                ));
            }
        }
    }
    targets.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(Ordering::Equal));
    targets
}
/// Snaps the edge of a trim gesture, including the optional grid.
pub fn snap_edge(
    time: f64,
    targets: &[SnapTarget],
    threshold: f64,
    grid_step: Option<f64>,
) -> SnapResult {
    snap_time(time, targets, threshold, grid_step)
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A timed lane segment (zoom, caption, keystroke).
pub struct TimeSegment {
    /// Segment identifier.
    pub id: String,
    /// Segment start in seconds.
    pub start: f64,
    /// Segment end in seconds (exclusive).
    pub end: f64,
}
/// Returns the id of the last segment containing `time` (end exclusive).
pub fn hit_test_segment(segments: &[TimeSegment], time: f64) -> Option<String> {
    time.is_finite()
        .then(|| {
            segments
                .iter()
                .rev()
                .find(|s| time >= s.start && time < s.end)
                .map(|s| s.id.clone())
        })
        .flatten()
}
/// Same as [`hit_test_segment`] with an x offset in lane pixels.
pub fn hit_test_segment_at_x(
    segments: &[TimeSegment],
    x: f64,
    pixels_per_second: f64,
) -> Option<String> {
    hit_test_segment(segments, x_to_time(x, pixels_per_second))
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// One viewport sample for scroll refresh decisions.
pub struct ViewportSample {
    /// Horizontal scroll offset in pixels.
    pub scroll_left: f64,
    /// Vertical scroll offset in pixels.
    pub scroll_top: f64,
    /// Viewport width in pixels.
    pub width: f64,
    /// Viewport height in pixels.
    pub height: f64,
}
/// Whether the rendered viewport window needs to move.
pub fn viewport_needs_refresh(
    previous: ViewportSample,
    next: ViewportSample,
    threshold: f64,
) -> bool {
    previous.width != next.width
        || previous.height != next.height
        || (previous.scroll_left - next.scroll_left).abs() >= threshold
        || (previous.scroll_top - next.scroll_top).abs() >= threshold
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A crossfade seam between two adjacent clips.
pub struct CrossfadeMark {
    /// Clip before the seam.
    pub left_clip_id: ClipId,
    /// Clip after the seam.
    pub right_clip_id: ClipId,
    /// Seam time in seconds.
    pub time: f64,
    /// Crossfade length at the seam in seconds.
    pub crossfade: f64,
}
/// Adjacent clips that touch (or overlap via `crossfade`) form a seam. Sorts references only.
pub fn find_crossfades(clips: &[Clip], tolerance: f64) -> Vec<CrossfadeMark> {
    let mut sorted: Vec<&Clip> = clips.iter().collect();
    sorted.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(Ordering::Equal));
    let mut marks = Vec::new();
    for pair in sorted.windows(2) {
        let (prev, next) = (pair[0], pair[1]);
        let boundary = prev.start + prev.duration;
        let cf = next.crossfade.unwrap_or(0.0);
        let mark = if cf > 0.0 {
            Some(CrossfadeMark {
                left_clip_id: prev.id.clone(),
                right_clip_id: next.id.clone(),
                time: next.start + cf / 2.0,
                crossfade: cf,
            })
        } else if (boundary - next.start).abs() <= tolerance {
            Some(CrossfadeMark {
                left_clip_id: prev.id.clone(),
                right_clip_id: next.id.clone(),
                time: boundary,
                crossfade: 0.0,
            })
        } else {
            None
        };
        if let Some(m) = mark {
            marks.push(m);
        }
    }
    marks
}
/// New scrollLeft that keeps the time under the cursor fixed while zooming.
pub fn anchored_scroll_left(
    time_at_cursor: f64,
    next_pps: f64,
    cursor_offset_px: f64,
    label_width: f64,
) -> f64 {
    (time_at_cursor * next_pps + label_width - cursor_offset_px).max(0.0)
}
/// Time under a cursor offset for the current scroll and zoom.
pub fn time_at_cursor(
    scroll_left: f64,
    cursor_offset_px: f64,
    pixels_per_second: f64,
    label_width: f64,
) -> f64 {
    ((scroll_left + cursor_offset_px - label_width) / pixels_per_second).max(0.0)
}
/// Fade lengths may not overlap: `fade_in + fade_out <= duration`.
pub fn clamp_fade(value: f64, duration: f64, other_fade: f64) -> f64 {
    if value.is_finite() {
        clamp(value, 0.0, (duration - other_fade.max(0.0)).max(0.0))
    } else {
        0.0
    }
}
/// Deterministic fallback peaks for clips without waveform data.
pub fn synthetic_peaks(seed_key: &str, count: f64) -> Vec<f64> {
    let count = (count.floor() as i64).max(1) as usize;
    let mut seed: u32 = 2_166_136_261;
    for byte in seed_key.encode_utf16() {
        seed ^= u32::from(byte);
        seed = seed.wrapping_mul(16_777_619);
    }
    (0..count)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = f64::from((seed >> 8) & 255) / 255.0;
            let envelope = 0.12
                + 0.72
                    * (i as f64 / count as f64 * std::f64::consts::PI * 7.0 + 0.4)
                        .sin()
                        .abs()
                    * (0.6 + 0.4 * noise);
            (envelope + if noise > 0.86 { 0.22 } else { 0.0 }).min(1.0)
        })
        .collect()
}
/// Interleaved min/max pairs become one normalised amplitude per bucket.
pub fn peaks_from_min_max(peaks: &[f64]) -> Vec<f64> {
    peaks
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| p[0].abs().max(p[1].abs()).min(1.0))
        .collect()
}
