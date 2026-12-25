#![forbid(unsafe_code)]
//! Pure editor logic: timeline math, selection, snapping, pending gestures, timecode, preview
pub mod keys_lane;
pub mod media;
pub mod pending_ops;
pub mod placement;
pub mod preview_gestures;
pub mod preview_viewport;
pub mod selection;
pub mod timecode;
pub mod timeline_math;
mod util;
/// Thin compatibility adapters over `ezdit_model::ops` for existing callers.
pub mod ops {
    use ezdit_model::{Project, TrackKind};
    /// Adds a track; `position` is a 0-based index inside the kind's own group.
    pub fn add_track(project: &Project, kind: TrackKind, position: Option<usize>) -> Project {
        let pos = position.map(|p| i32::try_from(p).unwrap_or(i32::MAX));
        crate::util::via_model(project, |a| ezdit_model::ops::add_track(a, kind, pos))
    }
}

pub use pending_ops::{
    ClipMove, ResolvedTrackExtras, TrackExtras, ZoomPatch, add_camera_focus, add_caption, add_zoom,
    create_camera_focus_segment, create_caption, create_zoom_segment, merge_caption,
    move_camera_focus, move_caption, move_clips, move_track, move_zoom, read_track_extras,
    read_zooms, remove_camera_focus, remove_caption, remove_clips, remove_track, remove_zoom,
    ripple_delete_many, set_track_extras, split_caption, split_clips_at_time,
    splittable_clips_at_time, trim_camera_focus, trim_caption, trim_zoom, update_caption_text,
    update_zoom,
};
pub use placement::{
    AUDIO_CLIP_DURATION, IMAGE_CLIP_DURATION, MultiPlacementResult, PlacedClip, PlacementAsset,
    PlacementOptions, PlacementResult, SYSTEM_AUDIO_VOLUME, VOICE_VOLUME, clip_kind_for_asset,
    create_clip_for_asset, default_transform, duration_for_asset, find_clip_id_for_media,
    insert_media_asset, insert_media_assets,
};
pub use preview_gestures::{
    BubbleCorner, Camera, ResizeHandle, ResizeOptions, RotateOptions, SelectableClip, SnapAxis,
    SnapGuide, SnapOptions, SnappedResize,
};
pub use preview_viewport::{
    fit_project, fit_viewport, largest_rect, viewport_to_world, world_to_viewport,
    write_fit_viewport,
};
pub use selection::{TimelineSelection, TimelineSelectionStore};
pub use timecode::{format_duration, format_ruler_time, format_timecode};
pub use timeline_math::{
    CROSSFADE_EPSILON, CrossfadeMark, MoveSnapResult, RulerTick, SnapKind, SnapResult, SnapTarget,
    TimeRange, TimeSegment, TimelineDensity, TimelineDensityName, TimelineLaneVisibility,
    TrackLayout, TrackLayoutRow, ViewportSample, anchored_scroll_left, build_ticks, clamp_fade,
    clamp_pixels_per_second, clip_intersects_range, collect_snap_targets,
    default_timeline_panel_height, density_metrics, find_crossfades, hit_test_segment,
    hit_test_segment_at_x, is_row_visible, layout_tracks, major_tick_interval, nearest_grid_time,
    peaks_from_min_max, snap_edge, snap_move, snap_time, synthetic_peaks, tick_interval,
    time_at_cursor, time_to_x, timeline_density, timeline_width, viewport_needs_refresh,
    visible_time_range, x_to_time,
};
