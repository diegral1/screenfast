//! Value types and motion primitives shared by the auto-edit planners.
use ezdit_core::{ClipId, CursorShape, MouseButton};
use ezdit_model::{Clip, Project, ZoomEffect, ZoomSegment};
use serde::{Deserialize, Serialize};
/// Generates a documented value struct: one `doc field: type;` line per field.
macro_rules! value_struct {
    ($name:ident; $sdoc:literal; default; $(#[$meta:meta])*; $( $(#[$fmeta:meta])* $doc:literal $field:ident: $ty:ty = $def:expr; )*) => {
        $(#[$meta])*
        #[doc = $sdoc]
        pub struct $name {
            $( #[doc = $doc] $(#[$fmeta])* pub $field: $ty ),*
        }
        impl Default for $name {
            fn default() -> Self {
                Self { $( $field: $def ),* }
            }
        }
    };
    ($name:ident; $sdoc:literal; $(#[$meta:meta])*; $( $(#[$fmeta:meta])* $doc:literal $field:ident: $ty:ty; )*) => {
        $(#[$meta])*
        #[doc = $sdoc]
        pub struct $name {
            $( #[doc = $doc] $(#[$fmeta])* pub $field: $ty ),*
        }
    };
}
value_struct! {
    Point; "A normalized 2D point.";
    #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Horizontal normalized position." x: f64; "Normalized vertical position." y: f64;
}
value_struct! {
    Bounds; "A normalized axis-aligned rectangle.";
    #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Left edge." x: f64; "Top edge." y: f64; "Width." w: f64; "Height." h: f64;
}
value_struct! {
    CameraPose; "A camera pose: zoom factor and normalized viewport centre."; default;
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Zoom factor, `1` shows the whole frame." scale: f64 = 1.0;
    "Normalized horizontal centre." cx: f64 = 0.5; "Normalized vertical centre." cy: f64 = 0.5;
}
fn is_classic_zoom_effect(effect: &ZoomEffect) -> bool {
    *effect == ZoomEffect::Classic
}
value_struct! {
    CameraKeyframe; "A sampled camera keyframe in source seconds.";
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Source time in seconds." t: f64; "Zoom factor." scale: f64;
    "Normalized horizontal centre." cx: f64; "Normalized vertical centre." cy: f64;
}
value_struct! {
    CameraSpotlightState; "Spotlight state sampled for one frame.";
    #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "`0..1`, already multiplied by the zoom envelope." intensity: f64;
    "Radius as a fraction of the viewport's short side." radius: f64;
    "Edge softness, `0..1` of the radius." feather: f64;
}
fn default_bg_scale() -> f64 {
    1.0
}
value_struct! {
    CameraState; "Full camera sample, including pan velocity and spotlight, for one frame."; default;
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Zoom factor." scale: f64 = 1.0; "Normalized horizontal centre." cx: f64 = 0.5;
    "Normalized vertical centre." cy: f64 = 0.5;
    "Pan speed in normalized units per second." velocity: f64 = 0.0;
    "Spotlight state." spotlight: CameraSpotlightState = CameraSpotlightState::default();
    #[serde(default, skip_serializing_if = "is_classic_zoom_effect")] "Resolved zoom effect for the active segment (override, else the plan default). Omitted from JSON while classic/flat, keeping pre-effect payloads byte-identical." effect: ZoomEffect = ZoomEffect::Classic;
    #[serde(skip)] "Eased zoom envelope (`0` at 1×, `1` fully zoomed) that drives the tilt. Session-only: recomputed by `camera_at` every frame, never persisted." weight: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Perspective pitch in radians about the screen centre." tilt_x: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Perspective yaw in radians about the screen centre." tilt_y: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Perspective distance as a multiple of the layer's long side; `0` = flat." perspective: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Z-roll in radians (applied in-plane before pitch/yaw); `0` = flat." tilt_z: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Window shift toward the focus as a fraction of the canvas size." window_offset_x: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Vertical window shift as a fraction of the canvas height." window_offset_y: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Window depth lift in `0..=1`." window_lift: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Drop-shadow shift opposite the tilt, as a fraction of the layer's short side." shadow_offset_x: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Vertical drop-shadow shift, as a fraction of the layer's short side." shadow_offset_y: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Shadow depth boost in `0..=1`." shadow_lift: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Background counter-parallax offset in UV units." bg_offset_x: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Vertical background counter-parallax offset in UV units." bg_offset_y: f64 = 0.0;
    #[serde(default = "default_bg_scale", skip_serializing_if = "is_one_f64")] "Background plane scale; `1` = identity." bg_scale: f64 = 1.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Depth-of-field blur boost in `0..=1` for the background plane." bg_blur_boost: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Optical barrel distortion coefficient; `0` = straight (Lens effect only)." lens_distortion: f64 = 0.0;
    #[serde(default, skip_serializing_if = "is_zero_f64")] "Soft focus vignette strength in `0..=1` (Lens effect only)." lens_vignette: f64 = 0.0;
}
fn is_zero_f64(value: &f64) -> bool {
    *value == 0.0
}
fn is_one_f64(value: &f64) -> bool {
    *value == 1.0
}
value_struct! {
    ZoomPlan; "The full result of auto-zoom planning.";
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    #[serde(default, skip_serializing_if = "is_classic_zoom_effect")] "Project-wide default zoom effect for segments without their own override." default_effect: ZoomEffect;
    "Authoring regions, sorted and non-overlapping." segments: Vec<ZoomSegment>;
    "Sampled camera, ready for preview and export." keyframes: Vec<CameraKeyframe>;
    "Content duration the plan was built for." duration: f64;
    #[serde(skip)] "Smoothed cursor used by `auto` focus segments; not persisted with the plan." cursor: CursorPath;
}
value_struct! {
    CursorSample; "One sampled cursor position."; default;
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Normalized horizontal position." x: f64 = 0.0; "Normalized vertical position." y: f64 = 0.0;
    "Spring velocity in normalized units per second." vx: f64 = 0.0;
    "Spring velocity in normalized units per second." vy: f64 = 0.0;
    "Isotropic speed in normalized units per second." speed: f64 = 0.0;
    "Whether the cursor should be drawn." visible: bool = false;
    "Semantic cursor shape." shape: CursorShape = CursorShape::Arrow;
}
value_struct! {
    ClickEffect; "One click effect on the cursor path.";
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Press time in source seconds." t: f64; "Normalized horizontal position." x: f64;
    "Normalized vertical position." y: f64; "Button involved." button: MouseButton;
    "Squash amplitude, `0..1`." squash: f64; "Squash duration in seconds." squash_duration: f64;
    "Ring duration in seconds." ring_duration: f64;
    #[serde(default, skip_serializing_if = "Option::is_none")] "Release time when a matching `up` event exists." release_t: Option<f64>;
}
value_struct! {
    CursorBlur; "Directional blur values suggested by pointer speed.";
    #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Whether blur is visible at all." active: bool;
    "Direction of travel in radians, `0` = right, positive = down." angle: f64;
    "Suggested blur length in normalized units." length: f64;
    "`0..1` strength for the shader." strength: f64; "Suggested number of shader taps." taps: u32;
}
value_struct! {
    CursorOverlaySample; "One frame of resolved cursor overlay data."; default;
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Normalized horizontal cursor position." x: f64 = 0.0;
    "Normalized vertical cursor position." y: f64 = 0.0;
    #[serde(default, skip_serializing_if = "Option::is_none")] "Screen clip id forwarded to the renderer." clip_id: Option<ClipId> = None;
    "Whether the cursor should be drawn." visible: bool = false;
    "Cursor opacity, `0..1`." opacity: f64 = 0.0;
    "Cursor theme applied to the sprite." style: ezdit_model::CursorStyle = ezdit_model::CursorStyle::Precise;
    "Semantic cursor shape at this time." shape: CursorShape = CursorShape::Arrow;
    "Resolved sprite size, including click squash." size: f64 = 2.5;
    "Whether motion blur applies." blur_active: bool = false;
    "Motion-blur direction in radians." blur_angle: f64 = 0.0;
    "Motion-blur strength, `0..1`." blur_strength: f64 = 0.0;
    "Suggested blur length in normalized units." blur_length: f64 = 0.0;
    "Whether a click ripple is visible." ripple_active: bool = false;
    "Normalized horizontal ripple centre." ripple_x: f64 = 0.0;
    "Normalized vertical ripple centre." ripple_y: f64 = 0.0;
    "Ripple progress, `0..1`." ripple_progress: f64 = 0.0;
    "Ripple opacity, `0..1`." ripple_opacity: f64 = 0.0;
}
value_struct! {
    ShapeSample; "A cursor shape change at one instant.";
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Source time in seconds." t: f64; "Shape from this time on." shape: CursorShape;
}
value_struct! {
    CursorPath; "A smoothed cursor path stored at a fixed rate (`f32` positions/velocities).";
    #[derive(Clone, Debug, Default, PartialEq)];
    "First stored second." start: f64; "Stored frames per second." rate: f64;
    "Captured surface width in pixels." width: u32;
    "Captured surface height in pixels." height: u32;
    "Last pointer event time, so sampling past the range can still fade the cursor." last_input: f64;
    "Seconds without input before the cursor fades out." idle_hide: f64;
    "Cursor shape changes sorted by time." shapes: Vec<ShapeSample>;
    "Horizontal positions." x: Vec<f32>; "Vertical positions." y: Vec<f32>;
    "Horizontal spring velocity." vx: Vec<f32>; "Vertical spring velocity." vy: Vec<f32>;
    "`1` when the frame is visible, `0` otherwise." visible: Vec<u8>;
}
impl CursorPath {
    /// Number of stored frames.
    pub fn count(&self) -> usize {
        self.x.len()
    }
    /// Last stored second.
    pub fn end(&self) -> f64 {
        if self.count() == 0 {
            return self.start;
        }
        self.start + (self.count() - 1) as f64 / self.rate
    }
    /// Returns this path shifted by `offset_s` seconds (timeline minus source time).
    ///
    /// The sample arrays are unchanged: only the absolute timestamps move, so a path built in
    /// recording time can be sampled directly on a timeline where the clip starts at `source_in`.
    pub fn shifted(&self, offset_s: f64) -> Self {
        if !offset_s.is_finite() || offset_s == 0.0 {
            return self.clone();
        }
        Self {
            start: self.start + offset_s,
            last_input: self.last_input + offset_s,
            shapes: self
                .shapes
                .iter()
                .map(|shape| ShapeSample {
                    t: shape.t + offset_s,
                    ..*shape
                })
                .collect(),
            ..self.clone()
        }
    }
}
value_struct! {
    CursorAppearance; "Sprite metrics for a semantic cursor shape.";
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Multiplier of the base sprite size." size: f64;
    "Hotspot as a fraction of the sprite size." hotspot_x: f64;
    "Hotspot as a fraction of the sprite size." hotspot_y: f64;
}
value_struct! {
    SpringConfig; "A mass–spring–damper configuration.";
    #[derive(Clone, Copy, Debug, PartialEq)];
    "Spring stiffness." stiffness: f64; "Damping coefficient." damping: f64; "Mass." mass: f64;
}
value_struct! {
    SpringState; "Mutable state of one spring axis.";
    #[derive(Clone, Copy, Debug, Default, PartialEq)];
    "Current value." value: f64; "Current velocity." velocity: f64;
}
/// Clamps a value to `[min, max]`.
pub fn clamp(value: f64, min: f64, max: f64) -> f64 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}
/// Clamps a value to `[0, 1]`.
pub fn clamp01(value: f64) -> f64 {
    clamp(value, 0.0, 1.0)
}
pub(crate) fn finite_or(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}
pub(crate) const fn button_index(button: MouseButton) -> usize {
    match button {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
    }
}
pub(crate) fn positive_or(value: f64, fallback: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    }
}
/// Linear interpolation.
pub fn lerp(from: f64, to: f64, t: f64) -> f64 {
    from + (to - from) * t
}
/// Hermite smoothstep on `0..1`.
pub fn smoothstep(t: f64) -> f64 {
    let x = clamp01(t);
    x * x * (3.0 - 2.0 * x)
}
/// Log-space interpolation, so `1.25 → 1.8` feels as even as `1 → 1.25`.
pub fn log_lerp(from: f64, to: f64, t: f64) -> f64 {
    if from <= 0.0 || to <= 0.0 {
        return lerp(from, to, t);
    }
    (lerp(from.ln(), to.ln(), t)).exp()
}
pub(crate) fn spring_state(value: f64) -> SpringState {
    SpringState {
        value,
        velocity: 0.0,
    }
}
/// Advances a mass–spring–damper one frame, mutating `state`.
pub fn spring_step(state: &mut SpringState, target: f64, dt: f64, config: &SpringConfig) {
    if !dt.is_finite() || dt <= 0.0 || !target.is_finite() {
        return;
    }
    let stiffness = config.stiffness.max(0.0);
    let damping = config.damping.max(0.0);
    let mass = config.mass.max(1e-4);
    // Semi-implicit Euler stays stable below ~2/omega; 1/480 s keeps even stiff springs calm.
    let steps = clamp((dt * 480.0).ceil(), 1.0, 64.0) as u32;
    let h = dt / f64::from(steps);
    for _ in 0..steps {
        let acceleration = (stiffness * (target - state.value) - damping * state.velocity) / mass;
        state.velocity += acceleration * h;
        state.value += state.velocity * h;
    }
}
pub(crate) fn last_index_at_or_before<K: Fn(usize) -> f64>(
    count: usize,
    value: f64,
    key: K,
) -> Option<usize> {
    let (mut lo, mut hi) = (0_usize, count);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if key(mid) <= value {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo.checked_sub(1)
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct ClipWindow {
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) source_in: f64,
}
pub(crate) fn window_of(clip: &Clip) -> ClipWindow {
    let start = clip.start.max(0.0);
    ClipWindow {
        start,
        end: start + clip.duration.max(0.0),
        source_in: clip.source_in.max(0.0),
    }
}
pub(crate) fn source_to_timeline(window: &ClipWindow, source_time: f64) -> f64 {
    window.start - window.source_in + source_time
}
pub(crate) fn find_clip<'a>(project: &'a Project, clip_id: &str) -> Option<&'a Clip> {
    project
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .find(|clip| clip.id.as_str() == clip_id)
}
pub(crate) fn is_modifier_key(key: &str) -> bool {
    matches!(
        key,
        "Control"
            | "Shift"
            | "Alt"
            | "Meta"
            | "AltGraph"
            | "CapsLock"
            | "Fn"
            | "FnLock"
            | "Hyper"
            | "Super"
            | "OS"
    )
}
pub(crate) fn strip_by_prefixes<T>(
    items: &mut Vec<T>,
    prefixes: &[&str],
    id: impl Fn(&T) -> &str,
) -> usize {
    let before = items.len();
    items.retain(|item| {
        let id = id(item);
        !prefixes.iter().any(|prefix| id.starts_with(prefix))
    });
    before - items.len()
}
#[cfg(test)]
pub(crate) mod test_support {
    use ezdit_core::{
        ClipId, KeyModifiers, MouseButton, TelemetryEvent, TelemetrySource, TelemetryTrack, TrackId,
    };
    use ezdit_model::{Clip, Track};
    use serde_json::Value;
    use std::fs;
    pub(crate) fn cases(name: &str) -> Vec<Value> {
        let path = format!(
            "{}/../../fixtures/golden/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let text =
            fs::read_to_string(&path).unwrap_or_else(|e| panic!("fixture `{path}` readable: {e}"));
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("fixture `{path}` parses: {e}"))
    }
    pub(crate) fn value_of<T: serde::Serialize>(value: &T) -> Value {
        serde_json::to_value(value).expect("value serialises")
    }
    pub(crate) fn case<'a>(fixture: &'a [Value], name: &str) -> &'a Value {
        fixture
            .iter()
            .find(|case| case.get("name").and_then(Value::as_str) == Some(name))
            .unwrap_or(&Value::Null)
    }
    pub(crate) fn assert_close(actual: &Value, expected: &Value, path: &str, tolerance: f64) {
        match (actual, expected) {
            (Value::Number(l), Value::Number(r)) => match (l.as_f64(), r.as_f64()) {
                (Some(l), Some(r)) => {
                    assert!(
                        (l - r).abs() <= tolerance,
                        "changed at `{path}`: {l} != {r}"
                    );
                }
                _ => assert_eq!(actual, expected, "changed at `{path}`"),
            },
            (Value::Array(l), Value::Array(r)) => {
                assert_eq!(l.len(), r.len(), "length changed at `{path}`");
                for (i, (l, r)) in l.iter().zip(r).enumerate() {
                    assert_close(l, r, &format!("{path}[{i}]"), tolerance);
                }
            }
            (Value::Object(l), Value::Object(r)) => {
                let mut keys: Vec<&String> = l.keys().chain(r.keys()).collect();
                keys.sort_unstable();
                keys.dedup();
                for key in keys {
                    let child = format!("{path}.{key}");
                    match (l.get(key), r.get(key)) {
                        (Some(lv), Some(rv)) => assert_close(lv, rv, &child, tolerance),
                        _ => assert_eq!(l.get(key), r.get(key), "keys changed at `{child}`"),
                    }
                }
            }
            _ => assert_eq!(actual, expected, "changed at `{path}`"),
        }
    }
    pub(crate) fn assert_case(actual: &Value, expected: &Value, label: &str) {
        assert_close(actual, expected, label, 1e-6);
    }
    macro_rules! achk {
        ($actual:expr, $expected:expr, $label:expr) => {
            assert_case(&$actual, $expected, $label)
        };
    }
    pub(crate) use achk;
    pub(crate) fn telemetry(mut events: Vec<TelemetryEvent>) -> TelemetryTrack {
        events.sort_by(|a, b| a.time().total_cmp(&b.time()));
        TelemetryTrack {
            version: 1,
            source: TelemetrySource::Companion,
            width: 1920,
            height: 1080,
            events,
            hud_rects: None,
        }
    }
    pub(crate) fn move_event(t: f64, x: f64, y: f64) -> TelemetryEvent {
        TelemetryEvent::Move { t, x, y }
    }
    pub(crate) fn press(t: f64, x: f64, y: f64, button: MouseButton, down: bool) -> TelemetryEvent {
        if down {
            TelemetryEvent::Down { t, x, y, button }
        } else {
            TelemetryEvent::Up { t, x, y, button }
        }
    }
    pub(crate) fn click(t: f64, x: f64, y: f64) -> Vec<TelemetryEvent> {
        vec![
            press(t, x, y, MouseButton::Left, true),
            press(t + 0.08, x, y, MouseButton::Left, false),
        ]
    }
    pub(crate) fn key_event(t: f64, key: &str, code: &str) -> TelemetryEvent {
        key_event_m(t, key, code, KeyModifiers::default(), true)
    }
    pub(crate) fn key_event_m(
        t: f64,
        key: &str,
        code: &str,
        modifiers: KeyModifiers,
        down: bool,
    ) -> TelemetryEvent {
        TelemetryEvent::Key {
            t,
            key: key.to_owned(),
            code: code.to_owned(),
            modifiers,
            down,
        }
    }
    pub(crate) fn mods(ctrl: bool, shift: bool, alt: bool, meta: bool) -> KeyModifiers {
        serde_json::from_value(
            serde_json::json!({"ctrl": ctrl, "shift": shift, "alt": alt, "meta": meta}),
        )
        .expect("mods")
    }
    pub(crate) fn typed_events(word: &str, start: f64, interval: f64) -> Vec<TelemetryEvent> {
        word.chars()
            .enumerate()
            .map(|(index, character)| {
                let code = if character == ' ' {
                    "Space".to_owned()
                } else {
                    format!("Key{}", character.to_uppercase())
                };
                key_event(
                    start + index as f64 * interval,
                    &character.to_string(),
                    &code,
                )
            })
            .collect()
    }
    pub(crate) fn tone_bursts(bursts: &[(f64, f64)], duration: f64, rate: f64) -> Vec<f32> {
        let mut samples = vec![0.0_f32; (duration * rate).round() as usize];
        for &(start, end) in bursts {
            let from = (start * rate).round() as usize;
            let to = ((end * rate).round() as usize).min(samples.len());
            samples[from..to].fill(0.5);
        }
        samples
    }
    pub(crate) fn sweep(from_x: f64, to_x: f64, from: f64, to: f64) -> Vec<TelemetryEvent> {
        (0..=60)
            .map(|index| {
                let p = f64::from(index) / 60.0;
                move_event(from + (to - from) * p, from_x + (to_x - from_x) * p, 0.5)
            })
            .collect()
    }
    pub(crate) fn click_track() -> TelemetryTrack {
        telemetry(click(2.0, 0.5, 0.5))
    }
    pub(crate) fn clip_with_window(start: f64, source_in: f64, duration: f64) -> Clip {
        let mut clip = ezdit_model::create_demo_project()
            .find_clip(&ClipId::from("clip-screen"))
            .expect("demo clip")
            .clone();
        clip.name = "clip-screen".to_owned();
        clip.start = start;
        clip.duration = duration;
        clip.source_in = source_in;
        clip.transform = ezdit_model::Transform::default();
        clip.fade_in = 0.0;
        clip.fade_out = 0.0;
        clip.effects = ezdit_model::ClipEffects::default();
        clip
    }
    pub(crate) fn make_track(
        id: &str,
        kind: ezdit_model::TrackKind,
        name: &str,
        clips: Vec<Clip>,
    ) -> Track {
        let mut track = ezdit_model::create_track(kind, 1, Some(TrackId::from(id)));
        track.name = name.to_owned();
        track.clips = clips;
        track
    }
    pub(crate) fn screen_track(clip: Clip) -> Track {
        make_track(
            "track-screen",
            ezdit_model::TrackKind::Video,
            "track-screen",
            vec![clip],
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shifted_moves_timestamps_but_not_samples() {
        let path = CursorPath {
            start: 10.0,
            rate: 2.0,
            width: 1920,
            height: 1080,
            last_input: 12.0,
            idle_hide: 2.0,
            shapes: vec![ShapeSample {
                t: 10.5,
                shape: CursorShape::Text,
            }],
            x: vec![0.25, 0.5, 0.75],
            y: vec![0.1, 0.2, 0.3],
            vx: vec![0.0, 0.0, 0.0],
            vy: vec![0.0, 0.0, 0.0],
            visible: vec![1, 1, 1],
        };
        let shifted = path.shifted(4.0);
        assert!((shifted.start - 14.0).abs() < 1e-12);
        assert!((shifted.last_input - 16.0).abs() < 1e-12);
        assert!((shifted.shapes[0].t - 14.5).abs() < 1e-12);
        assert_eq!(shifted.shapes[0].shape, CursorShape::Text);
        assert_eq!(shifted.x, path.x);
        assert_eq!(shifted.y, path.y);
        assert_eq!(shifted.vx, path.vx);
        assert_eq!(shifted.vy, path.vy);
        assert_eq!(shifted.visible, path.visible);
        assert_eq!(path.shifted(0.0), path);
    }
}
