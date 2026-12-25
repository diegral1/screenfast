#![forbid(unsafe_code)]
//! Pure auto-edit planning: zoom, camera, cursor, speed map, keystrokes, SFX and reframe.
use serde::{Deserialize, Serialize};
#[macro_use]
pub mod types;
mod auto_zoom;
mod camera;
mod click_effects;
mod cursor;
mod idle_speedup;
mod keystrokes;
mod reframe;
mod sfx;
pub use auto_zoom::{
    ApplyAutoZoomOptions, AutoZoomApplyResult, AutoZoomError, AutoZoomOptions, AutoZoomSpotlight,
    NormRect, apply_auto_zoom_with_options, build_zoom_segments, clamp_focus_to_rect,
    plan_auto_zoom, screen_rect_for_clip, zoom_segments_for_clip,
};
pub use camera::{
    build_camera_keyframes, camera_at, sample_camera_at, sample_camera_into, track_duration,
};
pub use click_effects::{ClickEffectOptions, build_click_effects};
pub use cursor::{
    CursorBlurOptions, CursorOptions, CursorOverlay, CursorOverlayOptions, build_cursor_path,
    cursor_appearance, cursor_appearance_size, cursor_motion_blur, sample_cursor,
    sample_cursor_value,
};
pub use ezdit_model::{
    CursorStyle as CursorTheme, KeystrokeChip as Keystroke, KeystrokeKind, KeystrokeOverlayStyle,
    KeystrokePosition, ZOOM_EDGE_OVERSCAN_DEFAULT, ZoomEase as ZoomEasing,
    ZoomFocus as ZoomFocusPoint, ZoomFocusMode as FocusMode, ZoomSegment as ZoomBlock,
    ZoomSpotlight as SpotlightStyle,
};
pub use idle_speedup::{
    SpeechRange, SpeedupOptions, VadOptions, create_speed_map, detect_speech_ranges,
    plan_speed_segments,
};
pub use keystrokes::{
    KeystrokeGenerateOptions, KeystrokeGenerateResult, KeystrokeOptions, MIN_KEYSTROKE_DURATION,
    apply_keystrokes_from_telemetry, build_keystroke_chips, clear_keystrokes_for_clip,
    describe_modifiers, describe_modifiers_for, normalize_chip, plan_keystroke_blocks,
};
pub use reframe::{ReframeOptions, plan_reframe, reframe_rect, reframe_size, sample_reframe};
pub use sfx::{
    ClickSfxHit, SFX_CLICK_ASSET_ID, SFX_CLICK_SECONDS, SFX_TYPING_ASSET_ID,
    SFX_TYPING_BED_SECONDS, SfxGenerateResult, SfxPlan, SfxPlanOptions, TypingSfxBurst,
    apply_sfx_from_telemetry, clear_sfx_for_clip, plan_sfx, source_interval_visible,
};
pub use types::{
    Bounds, CameraKeyframe, CameraPose, CameraSpotlightState, CameraState, ClickEffect,
    CursorAppearance, CursorBlur, CursorOverlaySample, CursorPath, CursorSample, Point,
    ShapeSample, ZoomPlan,
};
/// A speech range, either a `[start, end]` tuple or a `{ start, end }` object.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SpeechSpan {
    /// Tuple form.
    Tuple(f64, f64),
    /// Speech end in seconds.
    Object {
        /// Speech start in seconds.
        start: f64,
        /// Speech end in seconds.
        end: f64,
    },
}
impl SpeechSpan {
    pub(crate) fn range(self) -> (f64, f64) {
        match self {
            Self::Tuple(start, end) | Self::Object { start, end } => (start, end),
        }
    }
}
value_struct! {
    SpeedSegment; "One constant-speed segment of the output timeline.";
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Segment identifier." id: String; "Source-time segment start, seconds." start: f64;
    "Source-time segment end, seconds." end: f64;
    "Peak playback-speed multiplier inside the segment." speed: f64;
    "Ramp-up length at the segment start, seconds." ramp_in: f64;
    "Ramp-down length at the segment end, seconds." ramp_out: f64;
}
/// Prefix sums for one speed segment: output offsets and partial integrals.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SegPrefix {
    /// Output time at which this segment starts.
    pub out_start: f64,
    /// Output duration of this segment.
    pub out_len: f64,
    /// Output offset at the end of the ramp-in portion.
    pub ramp_in_out: f64,
    /// Output offset at the end of the flat (full-speed) portion.
    pub flat_out: f64,
}
/// Pure source-time to output-time mapping.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedMap {
    /// The `segments`.
    pub segments: Vec<SpeedSegment>,
    /// The `total_duration`.
    pub total_duration: f64,
    /// The `output_duration`.
    pub output_duration: f64,
    #[serde(skip)]
    /// The `prefix`.
    pub prefix: Vec<SegPrefix>,
}
impl PartialEq for SpeedMap {
    fn eq(&self, other: &Self) -> bool {
        self.segments == other.segments
            && self.total_duration == other.total_duration
            && self.output_duration == other.output_duration
    }
}
impl SpeedMap {
    // The query methods live in `idle_speedup`, next to the integrator they use.
    /// Computes `prefix_valid`.
    pub fn prefix_valid(&self) -> bool {
        self.prefix.len() == self.segments.len()
    }
}
value_struct! {
    ReframeKeyframe; "A reframe crop keyframe.";
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Source time in seconds." t: f64; "Crop centre, normalized." cx: f64;
    "Crop centre, normalized." cy: f64; "Crop size, normalized." w: f64;
    "Crop size, normalized." h: f64;
}
