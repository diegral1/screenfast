#![forbid(unsafe_code)]
//! Pure telemetry fusion, screen mapping and the cursor-vision fallback.
pub mod cursor_vision;
pub mod fuse;
pub mod screen_map;

pub use cursor_vision::{
    CURSOR_NAME_PRIORITY, CursorDetection, CursorDetector, CursorVisionOptions, Frame, GrayFrame,
    TemplateBank, XcursorImage, build_cursor_mask, classify_cursor_name, detect_cursor,
};
pub use fuse::{
    AbsoluteSample, CompanionEvent, FusionOptions, FusionResult, FusionStats, VisionSample,
    absolute_point, fuse_track, reanchor_track,
};
pub use screen_map::{
    CENTER, CapturedSurface, CompanionDisplay, MonitorGeometry, NormalizedPoint, normalize_point,
    resolve_monitor,
};
