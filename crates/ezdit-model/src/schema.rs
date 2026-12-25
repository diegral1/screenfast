//! The project schema: camelCase JSON, optional fields omitted, unknown fields preserved.
use ezdit_core::{
    AssetId, BlurBlockId, CameraFocusId, CaptionId, ClipId, KeyModifiers, KeystrokeId, ProjectId,
    TrackId, ZoomId,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
/// Current project format version. Version 2 adds the persisted `assets` array.
pub const PROJECT_VERSION: u32 = 2;
/// A map of fields this build does not know, preserved for round-tripping.
pub type Extra = Map<String, Value>;
/// Generates a camelCase serde enum; the caller supplies the derives and variant attrs.
macro_rules! simple_enum {
    (#[derive($($d:meta),+)] $name:ident { $( $(#[$a:meta])* $v:ident ),* $(,)? }) => {
        #[doc = stringify!($name)]
        #[derive($($d),+)]
        #[serde(rename_all = "camelCase")]
        pub enum $name { $( #[doc = stringify!($v)] $(#[$a])* $v ),* }
    };
    (kebab $doc:literal #[derive($($d:meta),+)] $name:ident { $( $(#[$a:meta])* $v:ident ),* $(,)? }) => {
        #[doc = $doc]
        #[derive($($d),+)]
        #[serde(rename_all = "kebab-case")]
        pub enum $name { $( #[doc = stringify!($v)] $(#[$a])* $v ),* }
    };
}
/// Generates a serde struct: caller supplies derives plus per-field serde attrs.
macro_rules! serde_struct {
    (#[derive($($d:meta),+)] $name:ident { $( $(#[$a:meta])* $f:ident: $t:ty ),* $(,)? }) => {
        #[doc = stringify!($name)]
        #[derive($($d),+)]
        #[serde(rename_all = "camelCase")]
        pub struct $name { $( #[doc = stringify!($f)] $(#[$a])* pub $f: $t ),* }
    };
}
/// Generates a serde struct plus its `Default` impl; the caller gives every field a default value.
macro_rules! defaulted_struct {
    (#[derive($($d:meta),+)] $name:ident { $( $(#[$a:meta])* $f:ident: $t:ty = $v:expr ),+ $(,)? }) => {
        #[doc = stringify!($name)]
        #[derive($($d),+)]
        #[serde(rename_all = "camelCase")]
        pub struct $name { $( #[doc = stringify!($f)] $(#[$a])* pub $f: $t ),+ }
        impl Default for $name {
            fn default() -> Self { Self { $( $f: $v ),+ } }
        }
    };
}
/// Generates a 3x3 grid-position enum and its `ALL9`/`index9`/`label`/`anchor` impl.
macro_rules! grid_enum {
    ($doc:literal $name:ident { $( $(#[$a:meta])* $v:ident => $label:literal ),+ $(,)? }) => {
        #[doc = $doc]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub enum $name { $( #[doc = stringify!($v)] $(#[$a])* $v ),+ }
        impl $name {
            /// The nine grid cells in reading order: TL, TC, TR, ML, C, MR, BL, BC, BR.
            pub const ALL9: [Self; 9] = [$(Self::$v),+];
            /// Index of this cell in [`Self::ALL9`].
            pub fn index9(self) -> usize {
                Self::ALL9.iter().position(|c| *c == self).unwrap_or(7)
            }
            /// Human-readable cell name for the 9-point grid.
            pub fn label(self) -> &'static str {
                match self { $(Self::$v => $label),+ }
            }
            /// Normalized anchor point (`0..1`, origin top-left) this cell centres a block on.
            pub fn anchor(self) -> (f64, f64) {
                let i = self.index9();
                ((i % 3) as f64 * 0.5, (i / 3) as f64 * 0.5)
            }
            /// Horizontal alignment: `0.0` left, `0.5` centre, `1.0` right.
            pub fn align_x(self) -> f64 { self.anchor().0 }
            /// Vertical row: `0.0` top, `0.5` middle, `1.0` bottom.
            pub fn align_y(self) -> f64 { self.anchor().1 }
        }
    };
}
simple_enum! { #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] TrackKind { #[default] Video, Audio } }
simple_enum! { #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] ClipKind { #[default] Screen, Webcam, Video, Image, Audio } }
simple_enum! { #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] Easing { #[default] Linear, EaseInOut } }
simple_enum! { #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)] GradientPreset { Aurora, Mesh, Waves, Plasma, Sunset, Silk } }
simple_enum! { #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] GradientMode { #[default] Linear, Radial } }
simple_enum! { #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)] BackgroundType { Gradient, Color, Image, Video } }
simple_enum! { #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] MaskShape { #[default] Rounded, Circle, Square, Rectangle, Full } }
simple_enum! { #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)] DeviceFrameKind { Macos, Browser, Laptop, Phone } }
simple_enum! { #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] BlurFollowMode { #[default] Fixed, Cursor, Zoom } }
simple_enum! { #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] CaptionFont { #[default] Sans, Serif, Mono } }
simple_enum! { #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] ZoomFocusMode { #[default] Auto, Fixed } }
simple_enum! { #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] ZoomEase { Linear, EaseInOut, #[default] Spring } }
simple_enum! { #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] CursorStyle { #[default] Precise, Soft, Outline, Native } }
simple_enum! { #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] KeystrokeKind { #[default] Shortcut, Typing, Key } }
simple_enum! { #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] MediaKind { #[default] Video, Audio, Image } }
grid_enum! { "Caption placement on the 3x3 anchor grid (legacy centred variants included)." CaptionPosition {
    TopLeft => "Top left", Top => "Top centre", TopRight => "Top right",
    MiddleLeft => "Middle left", Middle => "Centre", MiddleRight => "Middle right",
    BottomLeft => "Bottom left", #[default] Bottom => "Bottom centre", BottomRight => "Bottom right"
} }
grid_enum! { "Where the keystroke overlay sits inside the frame, on the 3x3 anchor grid." KeystrokePosition {
    TopLeft => "Top left", TopCenter => "Top centre", TopRight => "Top right",
    MiddleLeft => "Middle left", MiddleCenter => "Centre", MiddleRight => "Middle right",
    #[default] BottomLeft => "Bottom left", BottomCenter => "Bottom centre", BottomRight => "Bottom right"
} }
simple_enum! { kebab "Visual treatment of a zoom; every channel is identity at `weight == 0`." #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] ZoomEffect { #[default] Classic, #[serde(rename = "tilt-3d")] Tilt3d, #[serde(rename = "dynamic-3d")] Dynamic3d, Dolly, Float, Lens } }
/// Builds a [`ZoomTilt`] from field/value pairs (keeps the per-effect field lists in one place each).
macro_rules! zt {
    ($($f:ident: $v:expr),+ $(,)?) => { ZoomTilt { $($f: $v),+ } };
}
impl ZoomEffect {
    /// Every effect, in picker order.
    pub const ALL: [ZoomEffect; 6] = [
        ZoomEffect::Classic,
        ZoomEffect::Tilt3d,
        ZoomEffect::Dynamic3d,
        ZoomEffect::Dolly,
        ZoomEffect::Float,
        ZoomEffect::Lens,
    ];
    /// Short picker label.
    pub const fn label(self) -> &'static str {
        match self {
            ZoomEffect::Classic => "Classic",
            ZoomEffect::Tilt3d => "3D Stage",
            ZoomEffect::Dynamic3d => "Parallax",
            ZoomEffect::Dolly => "Dolly",
            ZoomEffect::Float => "Float",
            ZoomEffect::Lens => "Lens Focus",
        }
    }
    /// Stable machine name, identical to the serde form.
    pub const fn as_str(self) -> &'static str {
        match self {
            ZoomEffect::Classic => "classic",
            ZoomEffect::Tilt3d => "tilt-3d",
            ZoomEffect::Dynamic3d => "dynamic-3d",
            ZoomEffect::Dolly => "dolly",
            ZoomEffect::Float => "float",
            ZoomEffect::Lens => "lens",
        }
    }
    /// Eased zoom dynamics for one frame; exactly the identity at `weight <= 0`.
    pub fn tilt(self, weight: f64, focus_x: f64, focus_y: f64, time: f64) -> ZoomTilt {
        let w = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if w <= 0.0 || self == ZoomEffect::Classic {
            return ZoomTilt::IDENTITY;
        }
        let off = |v: f64| {
            if v.is_finite() {
                ((v - 0.5) * 2.0).clamp(-1.0, 1.0)
            } else {
                0.0
            }
        };
        let (ox, oy) = (off(focus_x), off(focus_y));
        let t = if time.is_finite() { time } else { 0.0 };
        let full = match self {
            ZoomEffect::Classic => ZoomTilt::IDENTITY,
            ZoomEffect::Tilt3d => {
                zt!(pitch: -oy * 0.18 + 0.24, yaw: ox * 0.28, roll: -ox * 0.03, perspective: 2.1,
                window_offset_x: ox * 0.012, window_offset_y: oy * 0.008 - 0.004, window_lift: 0.7,
                shadow_offset_x: -ox * 0.03, shadow_offset_y: 0.035, shadow_lift: 0.7,
                bg_offset_x: -ox * 0.02, bg_offset_y: -oy * 0.015, bg_scale: 1.02, bg_blur_boost: 0.15,
                lens_distortion: 0.0, lens_vignette: 0.0)
            }
            ZoomEffect::Dynamic3d => {
                zt!(pitch: -oy * 0.30 + 0.12, yaw: ox * 0.38, roll: -ox * 0.07, perspective: 1.9,
                window_offset_x: ox * 0.035, window_offset_y: oy * 0.025 - 0.006, window_lift: 1.0,
                shadow_offset_x: -ox * 0.045, shadow_offset_y: 0.05, shadow_lift: 1.0,
                bg_offset_x: -ox * 0.08, bg_offset_y: -oy * 0.06, bg_scale: 1.08, bg_blur_boost: 0.55,
                lens_distortion: 0.0, lens_vignette: 0.0)
            }
            ZoomEffect::Dolly => {
                zt!(pitch: 0.14 - oy * 0.05, yaw: ox * 0.06, roll: ox * 0.05, perspective: 3.2,
                window_offset_x: ox * 0.006, window_offset_y: -0.018 + oy * 0.008, window_lift: 0.35,
                shadow_offset_x: -ox * 0.01, shadow_offset_y: 0.02, shadow_lift: 0.35,
                bg_offset_x: -ox * 0.008, bg_offset_y: 0.012, bg_scale: 1.03, bg_blur_boost: 0.25,
                lens_distortion: 0.0, lens_vignette: 0.0)
            }
            ZoomEffect::Float => {
                let (sx, sy) = (
                    (t * 0.43).sin() * 0.012 + (t * 1.07).sin() * 0.005,
                    (t * 0.51).cos() * 0.010 + (t * 1.31).sin() * 0.004,
                );
                zt!(pitch: 0.04 - oy * 0.06 + (t * 0.47).cos() * 0.035 + (t * 1.13 + 1.3).cos() * 0.018,
                    yaw: ox * 0.08 + (t * 0.6).sin() * 0.04 + (t * 1.31).sin() * 0.02,
                    roll: (t * 0.53 + 0.7).sin() * 0.045 + (t * 1.7).sin() * 0.015, perspective: 2.8,
                    window_offset_x: sx + ox * 0.006, window_offset_y: sy + oy * 0.005 - 0.004, window_lift: 0.3,
                    shadow_offset_x: -sx * 0.8, shadow_offset_y: 0.015, shadow_lift: 0.3,
                    bg_offset_x: -sx * 0.6 - ox * 0.01, bg_offset_y: -sy * 0.6 - oy * 0.008, bg_scale: 1.02,
                    bg_blur_boost: 0.1, lens_distortion: 0.0, lens_vignette: 0.0)
            }
            ZoomEffect::Lens => {
                zt!(pitch: -oy * 0.08 + 0.03, yaw: ox * 0.10, roll: -ox * 0.02, perspective: 2.6,
                window_offset_x: ox * 0.008, window_offset_y: oy * 0.006, window_lift: 0.45,
                shadow_offset_x: -ox * 0.015, shadow_offset_y: 0.022, shadow_lift: 0.45,
                bg_offset_x: -ox * 0.02, bg_offset_y: -oy * 0.015, bg_scale: 1.015, bg_blur_boost: 0.2,
                lens_distortion: 0.22, lens_vignette: 0.55)
            }
        };
        full.scaled(w)
    }
}
serde_struct! { #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)] ZoomTilt {
    #[serde(default)] pitch: f64, #[serde(default)] yaw: f64, #[serde(default)] roll: f64,
    #[serde(default)] perspective: f64, #[serde(default)] window_offset_x: f64,
    #[serde(default)] window_offset_y: f64, #[serde(default)] window_lift: f64,
    #[serde(default)] shadow_offset_x: f64, #[serde(default)] shadow_offset_y: f64,
    #[serde(default)] shadow_lift: f64, #[serde(default)] bg_offset_x: f64,
    #[serde(default)] bg_offset_y: f64, #[serde(default = "default_bg_scale")] bg_scale: f64,
    #[serde(default)] bg_blur_boost: f64, #[serde(default)] lens_distortion: f64,
    #[serde(default)] lens_vignette: f64
} }
const fn default_bg_scale() -> f64 {
    1.0
}
impl Default for ZoomTilt {
    fn default() -> Self {
        Self::IDENTITY
    }
}
impl ZoomTilt {
    /// No tilt, no shift, no parallax, no distortion: every point stays put.
    pub const IDENTITY: Self = zt!(pitch: 0.0, yaw: 0.0, roll: 0.0, perspective: 0.0, window_offset_x: 0.0,
        window_offset_y: 0.0, window_lift: 0.0, shadow_offset_x: 0.0, shadow_offset_y: 0.0, shadow_lift: 0.0,
        bg_offset_x: 0.0, bg_offset_y: 0.0, bg_scale: 1.0, bg_blur_boost: 0.0, lens_distortion: 0.0, lens_vignette: 0.0);
    fn scaled(self, w: f64) -> Self {
        zt!(pitch: self.pitch * w, yaw: self.yaw * w, roll: self.roll * w, perspective: self.perspective,
            window_offset_x: self.window_offset_x * w, window_offset_y: self.window_offset_y * w,
            window_lift: self.window_lift * w, shadow_offset_x: self.shadow_offset_x * w,
            shadow_offset_y: self.shadow_offset_y * w, shadow_lift: self.shadow_lift * w,
            bg_offset_x: self.bg_offset_x * w, bg_offset_y: self.bg_offset_y * w,
            bg_scale: 1.0 + (self.bg_scale - 1.0) * w, bg_blur_boost: self.bg_blur_boost * w,
            lens_distortion: self.lens_distortion * w, lens_vignette: self.lens_vignette * w)
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A keyframed value.
pub struct Keyframe<T = f64> {
    /// Seconds on the timeline.
    pub time: f64,
    /// Value at `time`.
    pub value: T,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Interpolation towards the next keyframe.
    pub easing: Option<Easing>,
}
serde_struct! { #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)] CropRect { x: f64, y: f64, width: f64, height: f64 } }
defaulted_struct! { #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)] Transform {
    x: f64 = 0.0, y: f64 = 0.0, width: f64 = 0.0, height: f64 = 0.0,
    scale: f64 = 1.0, rotation: f64 = 0.0, opacity: f64 = 1.0, radius: f64 = 0.0
} }
serde_struct! { #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)] Shadow {
    #[serde(default, skip_serializing_if = "Option::is_none")] opacity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] blur: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] offset_y: Option<f64>
} }
serde_struct! { #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)] ClipEffects {
    #[serde(default)] cursor: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")] cursor_style: Option<CursorStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")] cursor_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] cursor_idle_hide: Option<f64>,
    #[serde(default)] motion_blur: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")] matte: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")] matte_softness: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] background_blur: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")] background_blur_strength: Option<f64>
} }
impl ClipEffects {
    /// Whether webcam background blur is on (explicit field wins; legacy `matte` maps onto it).
    pub fn background_blur_enabled(self) -> bool {
        self.background_blur
            .unwrap_or_else(|| self.matte.unwrap_or(false))
    }
    /// Background blur strength in `0..=1` (legacy `matteSoftness` is the fallback).
    pub fn background_blur_strength_value(self) -> f64 {
        let s = self
            .background_blur_strength
            .unwrap_or_else(|| self.matte_softness.unwrap_or(0.5));
        if s.is_finite() {
            s.clamp(0.0, 1.0)
        } else {
            0.5
        }
    }
    /// Whether a cursor overlay is drawn: synthetic when toggled on, native style always.
    pub fn cursor_visible(&self) -> bool {
        self.cursor || self.cursor_style == Some(CursorStyle::Native)
    }
}
serde_struct! { #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)] MaskKeyframe {
    time: f64, shape: MaskShape,
    #[serde(default, skip_serializing_if = "Option::is_none")] duration: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] easing: Option<Easing>
} }
serde_struct! { #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] MaskStyle {
    #[serde(default)] shape: MaskShape,
    #[serde(default, skip_serializing_if = "Option::is_none")] radius: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] feather: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] border_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] border_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] keyframes: Option<Vec<MaskKeyframe>>
} }
serde_struct! { #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)] DeviceFrame {
    #[serde(rename = "type")] kind: DeviceFrameKind,
    #[serde(default, skip_serializing_if = "Option::is_none")] color: Option<String>
} }
serde_struct! { #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] ClipKeyframes {
    #[serde(default, skip_serializing_if = "Option::is_none")] scale: Option<Vec<Keyframe>>,
    #[serde(default, skip_serializing_if = "Option::is_none")] x: Option<Vec<Keyframe>>,
    #[serde(default, skip_serializing_if = "Option::is_none")] y: Option<Vec<Keyframe>>
} }
serde_struct! { #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] Clip {
    id: ClipId, #[serde(default)] name: String, kind: ClipKind, start: f64, duration: f64,
    #[serde(default)] source_in: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")] media_id: Option<AssetId>,
    #[serde(default)] transform: Transform, #[serde(default)] keyframes: ClipKeyframes,
    #[serde(default = "default_volume")] volume: f64, #[serde(default)] fade_in: f64,
    #[serde(default)] fade_out: f64, #[serde(default)] video_fade_in: f64,
    #[serde(default)] video_fade_out: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")] crossfade: Option<f64>,
    #[serde(default)] muted: bool, #[serde(default)] effects: ClipEffects,
    #[serde(default, skip_serializing_if = "Option::is_none")] shadow: Option<Shadow>,
    #[serde(default, skip_serializing_if = "Option::is_none")] crop: Option<CropRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")] mask: Option<MaskStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")] frame: Option<DeviceFrame>,
    #[serde(flatten)] extra: Extra
} }
const fn default_volume() -> f64 {
    1.0
}
serde_struct! { #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] Track {
    id: TrackId, #[serde(default)] kind: TrackKind, #[serde(default)] name: String,
    #[serde(default)] muted: bool, #[serde(default)] locked: bool,
    #[serde(default)] clips: Vec<Clip>, #[serde(flatten)] extra: Extra
} }
defaulted_struct! { #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)] Background {
    #[serde(rename = "type", default = "default_background_type")] kind: BackgroundType = BackgroundType::Gradient,
    #[serde(default)] from: String = "#151513".to_owned(), #[serde(default)] to: String = "#10100f".to_owned(),
    #[serde(default = "default_gradient_angle")] angle: f64 = 135.0,
    #[serde(default, skip_serializing_if = "Option::is_none")] url: Option<String> = None,
    #[serde(default)] blur: f64 = 0.0,
    #[serde(default, skip_serializing_if = "Option::is_none")] gradient: Option<GradientMode> = None,
    #[serde(default, skip_serializing_if = "Option::is_none")] preset: Option<GradientPreset> = None,
    #[serde(default, skip_serializing_if = "Option::is_none")] asset_id: Option<AssetId> = None,
    #[serde(default, skip_serializing_if = "Option::is_none")] duration: Option<f64> = None,
    #[serde(default, skip_serializing_if = "Option::is_none")] padding: Option<f64> = None,
    #[serde(flatten)] extra: Extra = Extra::new()
} }
const fn default_background_type() -> BackgroundType {
    BackgroundType::Gradient
}
const fn default_gradient_angle() -> f64 {
    135.0
}
serde_struct! { #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] BlurBlock {
    id: BlurBlockId, start: f64, duration: f64, x: f64, y: f64, width: f64, height: f64,
    #[serde(default)] rotation: f64, strength: f64, feather: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")] radius: Option<f64>,
    #[serde(default)] follow: BlurFollowMode,
    #[serde(default, skip_serializing_if = "Option::is_none")] fade: Option<f64>,
    #[serde(flatten)] extra: Extra
} }
serde_struct! { #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)] CaptionWord { text: String, start: f64, end: f64 } }
defaulted_struct! { #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)] CaptionStyle {
    #[serde(default)] font: CaptionFont = CaptionFont::Sans,
    #[serde(default = "default_caption_size")] size: f64 = default_caption_size(),
    #[serde(default)] position: CaptionPosition = CaptionPosition::Bottom,
    #[serde(default = "default_highlight_word")] highlight_word: bool = true,
    #[serde(default, skip_serializing_if = "Option::is_none")] text_color: Option<String> = None,
    #[serde(default, skip_serializing_if = "Option::is_none")] outline_color: Option<String> = None,
    #[serde(default, skip_serializing_if = "Option::is_none")] outline_width: Option<f64> = None,
    #[serde(default, skip_serializing_if = "Option::is_none")] background_color: Option<String> = None,
    #[serde(default, skip_serializing_if = "Option::is_none")] background_opacity: Option<f64> = None,
    #[serde(default, skip_serializing_if = "Option::is_none")] background_radius: Option<f64> = None,
    #[serde(default, skip_serializing_if = "Option::is_none")] highlight_color: Option<String> = None,
    #[serde(default, skip_serializing_if = "Option::is_none")] font_weight: Option<u32> = None,
    #[serde(default, skip_serializing_if = "Option::is_none")] margin: Option<f64> = None
} }
/// Default caption space-from-border used when [`CaptionStyle::margin`] is `None`.
pub const DEFAULT_CAPTION_MARGIN: f64 = 48.0;
/// Largest caption/keystroke space-from-border accepted from the UI.
pub const MAX_EDGE_MARGIN: f64 = 200.0;
const fn default_caption_size() -> f64 {
    48.0
}
const fn default_highlight_word() -> bool {
    true
}
impl CaptionStyle {
    /// Effective space-from-border: authored `margin` clamped to `0..=200`, else the default.
    pub fn margin_value(&self) -> f64 {
        self.margin
            .filter(|v| v.is_finite())
            .map_or(DEFAULT_CAPTION_MARGIN, |v| v.clamp(0.0, MAX_EDGE_MARGIN))
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
/// One curated caption look, applied as a single undoable style edit.
pub struct CaptionPreset {
    /// Stable identifier (`clean-pill`, `saas-card`, …).
    pub id: &'static str,
    /// Display name shown under the preview card.
    pub name: &'static str,
    /// Font family token.
    pub font: CaptionFont,
    /// Authored font size (1080p reference).
    pub size: f64,
    /// Inactive-word colour (CSS hex).
    pub text_color: &'static str,
    /// Text outline colour (CSS hex), when the look strokes its words.
    pub outline_color: Option<&'static str>,
    /// Text outline width in authored pixels.
    pub outline_width: Option<f64>,
    /// Plate colour behind the caption block (CSS hex).
    pub background_color: &'static str,
    /// Plate opacity in `0..=1`.
    pub background_opacity: f64,
    /// Plate corner radius in authored pixels.
    pub background_radius: f64,
    /// Karaoke active-word colour (CSS hex).
    pub highlight_color: &'static str,
    /// Font weight override.
    pub font_weight: u32,
}
impl CaptionPreset {
    /// Materialises this preset as a [`CaptionStyle`] at the given position.
    pub fn style(&self, position: CaptionPosition) -> CaptionStyle {
        CaptionStyle {
            font: self.font,
            size: self.size,
            position,
            highlight_word: true,
            text_color: Some(self.text_color.to_owned()),
            outline_color: self.outline_color.map(str::to_owned),
            outline_width: self.outline_width,
            background_color: Some(self.background_color.to_owned()),
            background_opacity: Some(self.background_opacity),
            background_radius: Some(self.background_radius),
            highlight_color: Some(self.highlight_color.to_owned()),
            font_weight: Some(self.font_weight),
            margin: None,
        }
    }
    /// Whether `style` matches this preset on every defined field (position/margin ignored).
    pub fn matches(&self, style: &CaptionStyle) -> bool {
        let c = self.style(style.position);
        c.font == style.font
            && c.size == style.size
            && c.text_color == style.text_color
            && c.outline_color == style.outline_color
            && c.outline_width == style.outline_width
            && c.background_color == style.background_color
            && c.background_opacity == style.background_opacity
            && c.background_radius == style.background_radius
            && c.highlight_color == style.highlight_color
            && c.font_weight == style.font_weight
    }
}
macro_rules! preset {
    ($id:expr, $name:expr, $font:expr, $size:expr, $text:expr, $oc:expr, $ow:expr, $bg:expr, $bgo:expr, $bgr:expr, $hl:expr, $w:expr) => {
        CaptionPreset {
            id: $id,
            name: $name,
            font: $font,
            size: $size,
            text_color: $text,
            outline_color: $oc,
            outline_width: $ow,
            background_color: $bg,
            background_opacity: $bgo,
            background_radius: $bgr,
            highlight_color: $hl,
            font_weight: $w,
        }
    };
}
/// The curated caption presets, in panel order.
pub const CAPTION_PRESETS: &[CaptionPreset] = &[
    preset!(
        "clean-pill",
        "Clean Pill",
        CaptionFont::Sans,
        44.0,
        "#ffffff",
        None,
        None,
        "#0d1117",
        0.72,
        999.0,
        "#60a5fa",
        600
    ),
    preset!(
        "minimal-shadow",
        "Minimal",
        CaptionFont::Sans,
        46.0,
        "#ffffff",
        Some("#000000"),
        Some(2.5),
        "#000000",
        0.0,
        0.0,
        "#fde047",
        600
    ),
    preset!(
        "saas-card",
        "SaaS Card",
        CaptionFont::Sans,
        44.0,
        "#ffffff",
        None,
        None,
        "#0f172a",
        0.82,
        12.0,
        "#38bdf8",
        600
    ),
    preset!(
        "dev-terminal",
        "Dev Mono",
        CaptionFont::Mono,
        38.0,
        "#e2e8f0",
        None,
        None,
        "#0b0e14",
        0.85,
        8.0,
        "#34d399",
        500
    ),
    preset!(
        "editorial-light",
        "Light Card",
        CaptionFont::Sans,
        42.0,
        "#0f172a",
        None,
        None,
        "#ffffff",
        0.90,
        12.0,
        "#4f46e5",
        600
    ),
    preset!(
        "broadcast",
        "Lower Third",
        CaptionFont::Sans,
        42.0,
        "#ffffff",
        None,
        None,
        "#09090b",
        0.80,
        6.0,
        "#fbbf24",
        600
    ),
];
/// Extra-map key holding the project-wide default [`CaptionStyle`].
pub const CAPTION_STYLE_KEY: &str = "captionStyle";
/// Legacy extra-map key the CLI used for the caption default before [`CAPTION_STYLE_KEY`].
pub const LEGACY_CAPTION_STYLE_KEY: &str = "cliCaptionStyle";
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Per-item placement override for a caption or keystroke chip, stored in `extra`.
pub struct TextPlacement {
    /// Normalized centre X (`0..1` across the canvas).
    pub x: f64,
    /// Normalized centre Y (`0..1` down the canvas).
    pub y: f64,
    /// Uniform size multiplier over the styled size (`>= 0.1`).
    pub scale: f64,
}
/// Extra-map key holding a [`TextPlacement`] centre X.
pub const PLACEMENT_X_KEY: &str = "placementX";
/// Extra-map key holding a [`TextPlacement`] centre Y.
pub const PLACEMENT_Y_KEY: &str = "placementY";
/// Extra-map key holding a [`TextPlacement`] scale.
pub const PLACEMENT_SCALE_KEY: &str = "placementScale";
fn placement_from_extra(extra: &Extra) -> Option<TextPlacement> {
    let x = extra.get(PLACEMENT_X_KEY)?.as_f64()?;
    let y = extra.get(PLACEMENT_Y_KEY)?.as_f64()?;
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let scale = extra
        .get(PLACEMENT_SCALE_KEY)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(1.0);
    Some(TextPlacement {
        x: x.clamp(0.0, 1.0),
        y: y.clamp(0.0, 1.0),
        scale: scale.clamp(0.1, 8.0),
    })
}
fn placement_into_extra(extra: &mut Extra, placement: Option<TextPlacement>) {
    match placement {
        Some(p) => {
            let c01 = |v: f64| {
                if v.is_finite() {
                    v.clamp(0.0, 1.0)
                } else {
                    0.5
                }
            };
            extra.insert(PLACEMENT_X_KEY.to_owned(), Value::from(c01(p.x)));
            extra.insert(PLACEMENT_Y_KEY.to_owned(), Value::from(c01(p.y)));
            let s = if p.scale.is_finite() && p.scale > 0.0 {
                p.scale.clamp(0.1, 8.0)
            } else {
                1.0
            };
            extra.insert(PLACEMENT_SCALE_KEY.to_owned(), Value::from(s));
        }
        None => {
            for k in [PLACEMENT_X_KEY, PLACEMENT_Y_KEY, PLACEMENT_SCALE_KEY] {
                extra.remove(k);
            }
        }
    }
}
macro_rules! placement_impl {
    ($t:ty) => {
        impl $t {
            /// The per-item placement override set by dragging this item, if any.
            pub fn placement(&self) -> Option<TextPlacement> {
                placement_from_extra(&self.extra)
            }
            /// Returns this item with the given placement override (`None` clears it).
            pub fn with_placement(mut self, placement: Option<TextPlacement>) -> Self {
                placement_into_extra(&mut self.extra, placement);
                self
            }
        }
    };
}
serde_struct! { #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] Caption {
    id: CaptionId, start: f64, end: f64, text: String,
    #[serde(default)] words: Vec<CaptionWord>,
    #[serde(default, skip_serializing_if = "Option::is_none")] style: Option<CaptionStyle>,
    #[serde(flatten)] extra: Extra
} }
placement_impl!(Caption);
defaulted_struct! { #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)] KeystrokeOverlayStyle {
    #[serde(default)] enabled: bool = false, #[serde(default)] position: KeystrokePosition = KeystrokePosition::BottomLeft,
    #[serde(default = "default_keystroke_size")] size: f64 = default_keystroke_size(),
    #[serde(default = "default_keystroke_opacity")] opacity: f64 = default_keystroke_opacity(),
    #[serde(default, skip_serializing_if = "Option::is_none")] margin: Option<f64> = None
} }
/// Default keystroke space-from-border used when [`KeystrokeOverlayStyle::margin`] is `None`.
pub const DEFAULT_KEYSTROKE_MARGIN: f64 = 32.0;
const fn default_keystroke_size() -> f64 {
    30.0
}
const fn default_keystroke_opacity() -> f64 {
    0.92
}
impl KeystrokeOverlayStyle {
    /// Effective space-from-border: authored `margin` clamped to `0..=200`, else the default.
    pub fn margin_value(&self) -> f64 {
        self.margin
            .filter(|v| v.is_finite())
            .map_or(DEFAULT_KEYSTROKE_MARGIN, |v| v.clamp(0.0, MAX_EDGE_MARGIN))
    }
}
serde_struct! { #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] KeystrokeChip {
    id: KeystrokeId, start: f64, end: f64, text: String, kind: KeystrokeKind,
    #[serde(default)] keys: Vec<String>, #[serde(default)] modifiers: KeyModifiers,
    #[serde(default)] key_count: u32, #[serde(flatten)] extra: Extra
} }
placement_impl!(KeystrokeChip);
defaulted_struct! { #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)] ZoomFocus {
    #[serde(default)] mode: ZoomFocusMode = ZoomFocusMode::Auto,
    #[serde(default = "default_half")] x: f64 = default_half(), #[serde(default = "default_half")] y: f64 = default_half()
} }
const fn default_half() -> f64 {
    0.5
}
const fn default_spotlight_dim() -> f64 {
    0.5
}
const fn default_spotlight_feather() -> f64 {
    0.3
}
serde_struct! { #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)] ZoomSpotlight {
    enabled: bool,
    #[serde(default = "default_spotlight_dim")] dim: f64,
    radius: f64,
    #[serde(default = "default_spotlight_feather")] feather: f64
} }
/// Default edge overscan for auto-zoom: the camera may pan this far past the screen rect.
pub const ZOOM_EDGE_OVERSCAN_DEFAULT: f64 = 0.18;
serde_struct! { #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] ZoomSegment {
    id: ZoomId, start: f64, end: f64, scale: f64, #[serde(default)] focus: ZoomFocus,
    #[serde(default, skip_serializing_if = "Option::is_none")] spotlight: Option<ZoomSpotlight>,
    #[serde(default, skip_serializing_if = "Option::is_none")] ease: Option<ZoomEase>,
    #[serde(default, skip_serializing_if = "Option::is_none")] effect: Option<ZoomEffect>,
    #[serde(default, skip_serializing_if = "Option::is_none")] ramp_in: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] ramp_out: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] clicks: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] focus_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] focus_height: Option<f64>,
    #[serde(flatten)] extra: Extra
} }
/// Extra-map key holding the project-wide default [`ZoomEffect`].
pub const ZOOM_EFFECT_KEY: &str = "zoomEffect";
impl ZoomSegment {
    /// The effect that actually renders: this segment's override, else the project default.
    pub fn resolved_effect(&self, global: ZoomEffect) -> ZoomEffect {
        self.effect.unwrap_or(global)
    }
}
/// Default ramp length (seconds) for a camera fullscreen transition on each side.
pub const DEFAULT_CAMERA_FOCUS_TRANSITION: f64 = 0.85;
/// Default segment length (seconds) for a newly added camera fullscreen segment.
pub const DEFAULT_CAMERA_FOCUS_DURATION: f64 = 4.0;
const fn default_camera_focus_transition() -> f64 {
    DEFAULT_CAMERA_FOCUS_TRANSITION
}
serde_struct! { #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] CameraFocusSegment {
    id: CameraFocusId, start: f64, end: f64,
    #[serde(default = "default_camera_focus_transition")] transition_in: f64,
    #[serde(default = "default_camera_focus_transition")] transition_out: f64,
    #[serde(flatten)] extra: Extra
} }
defaulted_struct! { #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)] Canvas {
    #[serde(default = "default_canvas_width")] width: u32 = default_canvas_width(),
    #[serde(default = "default_canvas_height")] height: u32 = default_canvas_height(),
    #[serde(default = "default_canvas_fps")] fps: f64 = default_canvas_fps()
} }
const fn default_canvas_width() -> u32 {
    1920
}
const fn default_canvas_height() -> u32 {
    1080
}
const fn default_canvas_fps() -> f64 {
    60.0
}
/// Clockwise display rotation in degrees.
pub type Rotation = u32;
serde_struct! { #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] AssetMetadata {
    kind: MediaKind, #[serde(default)] duration: f64, #[serde(default)] width: u32,
    #[serde(default)] height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")] fps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] video_codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] audio_codec: Option<String>,
    #[serde(default)] has_video: bool, #[serde(default)] has_audio: bool,
    #[serde(default)] rotation: Rotation,
    #[serde(default, skip_serializing_if = "Option::is_none")] sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] channels: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] bitrate: Option<f64>,
    #[serde(default)] file_size: u64, #[serde(default)] mime_type: String
} }
impl AssetMetadata {
    /// Creates metadata for a still image.
    pub fn image(width: u32, height: u32, mime_type: impl Into<String>) -> Self {
        Self {
            kind: MediaKind::Image,
            duration: 0.0,
            width,
            height,
            fps: None,
            video_codec: None,
            audio_codec: None,
            has_video: true,
            has_audio: false,
            rotation: 0,
            sample_rate: None,
            channels: None,
            bitrate: None,
            file_size: 0,
            mime_type: mime_type.into(),
        }
    }
}
serde_struct! { #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] ProjectAsset {
    id: AssetId, name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] rel_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] abs_path: Option<String>,
    fingerprint: String, metadata: AssetMetadata, #[serde(flatten)] extra: Extra
} }
serde_struct! { #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] Project {
    #[serde(default = "default_project_version")] version: u32, id: ProjectId,
    #[serde(default)] name: String, #[serde(default)] created_at: String,
    #[serde(default)] updated_at: String, #[serde(default)] canvas: Canvas,
    #[serde(default)] background: Background, #[serde(default)] tracks: Vec<Track>,
    #[serde(default)] captions: Vec<Caption>,
    #[serde(default, skip_serializing_if = "Option::is_none")] zooms: Option<Vec<ZoomSegment>>,
    #[serde(default, skip_serializing_if = "Option::is_none")] blurs: Option<Vec<BlurBlock>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] camera_focus: Vec<CameraFocusSegment>,
    #[serde(default, skip_serializing_if = "Option::is_none")] keystrokes: Option<Vec<KeystrokeChip>>,
    #[serde(default, skip_serializing_if = "Option::is_none")] keystroke_style: Option<KeystrokeOverlayStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")] assets: Option<Vec<ProjectAsset>>,
    #[serde(flatten)] extra: Extra
} }
const fn default_project_version() -> u32 {
    1
}
impl Project {
    /// Creates a blank 1080p60 project.
    pub fn blank(id: ProjectId, name: impl Into<String>) -> Self {
        Self {
            version: PROJECT_VERSION,
            id,
            name: name.into(),
            ..Self::default()
        }
    }
    /// The project-wide default zoom effect for segments without their own override.
    pub fn zoom_effect(&self) -> ZoomEffect {
        self.extra
            .get(ZOOM_EFFECT_KEY)
            .and_then(|v| serde_json::from_value::<ZoomEffect>(v.clone()).ok())
            .unwrap_or_default()
    }
    /// Sets the project-wide default zoom effect; [`ZoomEffect::Classic`] removes the key.
    pub fn set_zoom_effect(&mut self, effect: ZoomEffect) {
        if effect == ZoomEffect::Classic {
            self.extra.remove(ZOOM_EFFECT_KEY);
        } else if let Ok(v) = serde_json::to_value(effect) {
            self.extra.insert(ZOOM_EFFECT_KEY.to_owned(), v);
        }
    }
    /// The project-wide default caption style new captions inherit, if one was ever picked.
    pub fn caption_style(&self) -> Option<CaptionStyle> {
        self.extra
            .get(CAPTION_STYLE_KEY)
            .or_else(|| self.extra.get(LEGACY_CAPTION_STYLE_KEY))
            .and_then(|v| serde_json::from_value::<CaptionStyle>(v.clone()).ok())
    }
    /// Sets (or clears, with `None`) the project-wide default caption style.
    pub fn set_caption_style(&mut self, style: Option<CaptionStyle>) {
        self.extra.remove(LEGACY_CAPTION_STYLE_KEY);
        match style {
            Some(s) => {
                if let Ok(v) = serde_json::to_value(s) {
                    self.extra.insert(CAPTION_STYLE_KEY.to_owned(), v);
                }
            }
            None => {
                self.extra.remove(CAPTION_STYLE_KEY);
            }
        }
    }
    /// Iterates every clip on every track.
    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.tracks.iter().flat_map(|t| t.clips.iter())
    }
    /// Finds a clip by id.
    pub fn find_clip(&self, clip_id: &ClipId) -> Option<&Clip> {
        self.clips().find(|c| &c.id == clip_id)
    }
    /// Finds the track containing a clip.
    pub fn find_track_of_clip(&self, clip_id: &ClipId) -> Option<&Track> {
        self.tracks
            .iter()
            .find(|t| t.clips.iter().any(|c| &c.id == clip_id))
    }
    /// Returns the timeline end of the last clip or keystroke block, at least one second.
    pub fn duration(&self) -> f64 {
        let clips = self
            .clips()
            .map(|c| c.start + c.duration)
            .fold(1.0f64, f64::max);
        let keys = self
            .keystrokes
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|c| c.end)
            .fold(1.0f64, f64::max);
        clips.max(keys)
    }
    /// Returns the clip's source time for a timeline time (the only such mapping).
    pub fn timeline_to_source(clip: &Clip, time: f64) -> f64 {
        clip.source_in + (time - clip.start)
    }
}
