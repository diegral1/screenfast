#![forbid(unsafe_code)]
//! Foundation crate: ids, timeline time, geometry, transport, telemetry contracts and the single user-facing error type (pure, no I/O).
pub mod error;
pub mod geometry;
pub mod ids;
pub mod telemetry;
pub mod time;
pub mod transport;
pub use error::{Result, UserError};
pub use geometry::{Point, Rect, Size, Viewport};
pub use ids::{
    AssetId, BlurBlockId, CameraFocusId, CaptionId, ClipId, KeystrokeId, MediaAssetId, ProjectId,
    TrackId, ZoomId,
};
pub use telemetry::{
    CursorShape, KeyLabelOs, KeyModifiers, MouseButton, TelemetryEvent, TelemetryRect,
    TelemetrySource, TelemetryTrack,
};
pub use time::MIN_DURATION;
pub use transport::{Subscription, Transport};
