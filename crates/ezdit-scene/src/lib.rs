#![forbid(unsafe_code)]
//! Pure scene description shared by the preview and the exporter (the compositor never reads the project or wall clock).
use ezdit_core::{AssetId, ClipId, CursorShape};
use ezdit_model::{BackgroundType, CursorStyle, Project};
use serde::{Deserialize, Serialize};
pub mod blur;
pub mod captions;
pub mod keystrokes;
pub mod layout;
pub mod math;
pub use blur::{
    BlurBlockInit, BlurBounds, BlurContext, BlurSample, DEFAULT_BLUR_RADIUS, MAX_BLUR_BLOCKS,
    MAX_BLUR_SIZE, MIN_BLUR_SIZE, create_blur_block, normalize_blur_block, resolve_blur_follow,
    sample_blur_at, smooth_follow_point, write_blur_bounds, write_blur_sample,
};
pub use captions::{
    CaptionBlock, CaptionLayoutOptions, CaptionLine, CaptionToken, ResolvedCaptionStyle,
    active_word_index, caption_at, caption_block_font, caption_fade_alpha, caption_font,
    captions_at, captions_opacity_at, highlighted_word_index, layout_caption_blocks,
    layout_caption_lines, resolve_caption_style,
};
pub use keystrokes::{
    DEFAULT_KEYSTROKE_OPACITY, DEFAULT_KEYSTROKE_THEME, KEYSTROKE_FONT_STACK,
    KEYSTROKE_REFERENCE_WIDTH, KeyLabelOs, KeystrokeChipLayout, KeystrokeLayoutOptions,
    KeystrokeTheme, ResolvedKeystrokeStyle, active_keystrokes, display_keystroke_text,
    format_keystroke_text, keystroke_font, keystrokes_opacity_at, layout_keystroke_chips,
    resolve_keystroke_style,
};
pub use layout::{
    CameraFocusTarget, CrossfadeWindow, MaskResolution, UvRect, ZoomSpotlightSample,
    apply_camera_focus, camera_focus_weight_at, clip_alpha_at, clip_blackout_at,
    crossfade_duration, crossfade_window, device_frame_index, fit_cover_uv, frame_pad_for,
    mask_kind_index, padding_scale, project_tilt_point, project_tilt_point_with_roll,
    select_camera_clip, write_lens, write_mask_resolution, write_scene_layer_placement,
    write_spotlight,
};
/// Balanced motion-blur default whenever a synthetic cursor is drawn and the
/// clip has no explicit strength: subtle enough to stay crisp, strong enough
/// to keep fast cursor/camera motion smooth instead of harshly stepping.
pub const DEFAULT_CURSOR_MOTION_BLUR: f64 = 0.48;
/// Generates a camelCase serde struct plus its `Default` impl; the caller gives every field a default.
macro_rules! defaulted_struct {
    ($doc:literal #[derive($($d:meta),+)] $name:ident { $( $(#[$a:meta])* $f:ident: $t:ty = $v:expr ),+ $(,)? }) => {
        #[doc = $doc]
        #[derive($($d),+)]
        #[serde(rename_all = "camelCase")]
        pub struct $name { $( #[doc = stringify!($f)] $(#[$a])* pub $f: $t ),+ }
        impl Default for $name {
            fn default() -> Self { Self { $( $f: $v ),+ } }
        }
    };
}
defaulted_struct! { "Screen-space camera driven by timeline keyframes or auto-edit zoom blocks." #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)] Camera {
    scale: f64 = 1.0, center_x: f64 = 0.0, center_y: f64 = 0.0,
    velocity_x: f64 = 0.0, velocity_y: f64 = 0.0, velocity_scale: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] tilt_x: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] tilt_y: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] perspective: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] tilt_z: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] window_offset_x: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] window_offset_y: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] window_lift: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] shadow_offset_x: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] shadow_offset_y: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] shadow_lift: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] bg_offset_x: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] bg_offset_y: f64 = 0.0,
    #[serde(default = "default_bg_scale", skip_serializing_if = "is_one_f64")] bg_scale: f64 = 1.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] bg_blur_boost: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] lens_distortion: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] lens_vignette: f64 = 0.0
} }
fn is_zero_f64(value: &f64) -> bool {
    *value == 0.0
}
fn is_one_f64(value: &f64) -> bool {
    *value == 1.0
}
fn is_false(value: &bool) -> bool {
    !*value
}
const fn default_bg_scale() -> f64 {
    1.0
}
impl Camera {
    /// Returns the neutral 1× camera centred on a point.
    pub fn identity() -> Self {
        Self::default()
    }
    /// Returns the neutral 1× camera centred on the canvas.
    pub fn centered(width: f64, height: f64) -> Self {
        Self {
            center_x: width * 0.5,
            center_y: height * 0.5,
            ..Self::identity()
        }
    }
}
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Project-space placement of one visible clip after transform and camera.
pub struct ClipPlacement {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub rotation: f64,
    pub radius: f64,
    pub opacity: f64,
}
defaulted_struct! { "One visible layer in the scene." #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)] SceneLayer {
    id: ClipId = ClipId::from(""), asset_id: AssetId = AssetId::from(""),
    source_time: f64 = 0.0, x: f64 = 0.0, y: f64 = 0.0, width: f64 = 1.0, height: f64 = 1.0,
    rotation: f64 = 0.0, radius: f64 = 0.0, opacity: f64 = 1.0,
    crop_x: f64 = 0.0, crop_y: f64 = 0.0, crop_width: f64 = 1.0, crop_height: f64 = 1.0,
    shadow_opacity: f64 = 0.0, shadow_blur: f64 = 0.0, shadow_offset_y: f64 = 0.0,
    mask_kind: u8 = 0, mask_next_kind: u8 = 0, mask_morph: f64 = 0.0, mask_radius: f64 = 0.0,
    mask_feather: f64 = 1.5, border_width: f64 = 0.0, border_color: String = String::from("#ffffff"),
    frame: u8 = 0, frame_pad: f64 = 0.0, frame_color: String = String::from("#0b0f14"),
    matte: bool = false, matte_softness: f64 = 0.35, background_blur: bool = false,
    background_blur_strength: f64 = 0.5,
    #[serde(default, skip_serializing_if = "is_false")] is_webcam: bool = false,
    cursor_style: CursorStyle = CursorStyle::Precise, cursor_size: f64 = 1.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] tilt_x: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] tilt_y: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] perspective: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] tilt_z: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] shadow_offset_x: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] shadow_lift: f64 = 0.0
} }
defaulted_struct! { "Background resolved for one frame." #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)] SceneBackground {
    #[serde(rename = "type")] kind: BackgroundType = BackgroundType::Color,
    from: String = String::from("#000000"), to: String = String::from("#000000"),
    angle: f64 = 0.0, preset: i32 = -1, radial: bool = false,
    asset_id: Option<AssetId> = None, source_time: f64 = 0.0, blur: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] parallax_x: f64 = 0.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] parallax_y: f64 = 0.0,
    #[serde(default = "default_bg_scale", skip_serializing_if = "is_one_f64")] parallax_scale: f64 = 1.0,
    #[serde(default, skip_serializing_if = "is_zero_f64")] blur_boost: f64 = 0.0
} }
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Optical lens treatment for one frame (Lens zoom effect only; inactive lenses are omitted from JSON).
pub struct SceneLens {
    pub distortion: f64,
    pub vignette: f64,
    pub center_x: f64,
    pub center_y: f64,
}
impl SceneLens {
    pub(crate) fn is_inactive(self) -> bool {
        self.distortion == 0.0 && self.vignette == 0.0
    }
}
fn is_inactive_lens(value: &SceneLens) -> bool {
    value.is_inactive()
}
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Dimmed surround while a zoom is active.
pub struct SceneSpotlight {
    pub enabled: bool,
    pub center_x: f64,
    pub center_y: f64,
    pub radius: f64,
    pub feather: f64,
    pub dim: f64,
}
#[allow(missing_docs)]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Everything the compositor needs for one frame.
pub struct Scene {
    pub width: u32,
    pub height: u32,
    pub time: f64,
    pub background: SceneBackground,
    pub layers: Vec<SceneLayer>,
    pub layer_count: usize,
    pub blackout: f64,
    pub motion_blur: f64,
    pub cursor_enabled: bool,
    pub camera: Camera,
    pub spotlight: SceneSpotlight,
    #[serde(default, skip_serializing_if = "is_inactive_lens")]
    pub lens: SceneLens,
}
impl Scene {
    /// Returns the live layers, ignoring pooled slots left over from an earlier frame.
    pub fn active_layers(&self) -> &[SceneLayer] {
        &self.layers[..self.layer_count.min(self.layers.len())]
    }
}
defaulted_struct! { "One frame of synthetic cursor data." #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)] RenderCursor {
    x: f64 = 0.0, y: f64 = 0.0, clip_id: Option<ClipId> = None, force: bool = false,
    visible: bool = true, opacity: f64 = 1.0, style: CursorStyle = CursorStyle::Precise,
    shape: CursorShape = CursorShape::Arrow, size: f64 = 1.0,
    blur_active: bool = false, blur_angle: f64 = 0.0, blur_strength: f64 = 0.0, blur_length: f64 = 0.0,
    ripple_active: bool = false, ripple_x: f64 = 0.0, ripple_y: f64 = 0.0,
    ripple_progress: f64 = 0.0, ripple_opacity: f64 = 0.0
} }
#[derive(Clone, Debug, PartialEq)]
/// A low-resolution person alpha mask produced by the matte pipeline.
pub struct MatteFrame {
    /// Mask width in pixels.
    pub width: u32,
    /// Mask height in pixels.
    pub height: u32,
    /// Row-major alpha values in `0..255`.
    pub alpha: Vec<u8>,
}
/// Synchronous mask lookup used by the compositor (`source_time` in source-media seconds; `None` renders unmasked).
pub trait MatteSource: Send + Sync {
    /// Returns the prepared mask for a clip at a source time.
    fn matte(&self, clip_id: &ClipId, source_time: f64) -> Option<&MatteFrame>;
}
#[derive(Clone, Debug)]
/// Options for one scene build.
pub struct BuildSceneOptions {
    /// Explicit camera; overrides keyframe cameras when present.
    pub camera: Option<Camera>,
    /// Set to `false` to ignore clip keyframe cameras.
    pub use_keyframe_camera: bool,
    /// Spotlight resolved from the active zoom segment by `ezdit-autoedit`.
    pub spotlight: Option<ZoomSpotlightSample>,
}
impl Default for BuildSceneOptions {
    fn default() -> Self {
        Self {
            camera: None,
            use_keyframe_camera: true,
            spotlight: None,
        }
    }
}
/// Reusable, allocation-stable scene builder (keep one per preview/export run; steady-state `build` does not allocate).
pub struct SceneBuilder {
    scene: Scene,
    mask_scratch: MaskResolution,
    focus_scratch: SceneLayer,
    focus_mask: MaskResolution,
}
impl SceneBuilder {
    /// Creates a builder sized for a project canvas.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            scene: Scene {
                width,
                height,
                layers: Vec::with_capacity(8),
                ..Scene::default()
            },
            mask_scratch: MaskResolution::default(),
            focus_scratch: SceneLayer::default(),
            focus_mask: MaskResolution::default(),
        }
    }
    /// Resizes the canvas and clears the layer pool.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.scene.width = width;
        self.scene.height = height;
        self.scene.layers.clear();
        self.scene.layer_count = 0;
    }
    /// Builds the scene for one timeline time (the returned scene borrows the builder and is overwritten by the next call).
    pub fn build(&mut self, project: &Project, time: f64, options: &BuildSceneOptions) -> &Scene {
        let canvas_width = f64::from(project.canvas.width.max(1));
        let canvas_height = f64::from(project.canvas.height.max(1));
        let scene = &mut self.scene;
        scene.width = canvas_width as u32;
        scene.height = canvas_height as u32;
        scene.time = time;
        scene.layer_count = 0;
        scene.blackout = 0.0;
        scene.motion_blur = 0.0;
        scene.cursor_enabled = false;
        scene.lens = SceneLens::default();
        let source = if options.camera.is_none() && options.use_keyframe_camera {
            layout::select_camera_clip(project, time)
        } else {
            None
        };
        let (cw, ch) = (canvas_width, canvas_height);
        let resolution =
            layout::resolve_camera(&mut scene.camera, project, time, options, source, cw, ch);
        layout::write_background(scene, project, time);
        let (cam, fx, fy) = (&scene.camera, resolution.focus_x, resolution.focus_y);
        layout::write_lens(&mut scene.lens, cam, cw, ch, fx, fy);
        layout::write_spotlight(
            &mut scene.spotlight,
            options.spotlight.as_ref(),
            cam,
            cw,
            ch,
            fx,
            fy,
        );
        let focus_weight = layout::camera_focus_weight_at(&project.camera_focus, time);
        let focus_target = if focus_weight > 0.0 && has_webcam_at(project, time) {
            Some(layout::resolve_camera_focus_target(
                project,
                time,
                source.map(|clip| &clip.id),
                &scene.camera,
                &mut self.focus_scratch,
                &mut self.focus_mask,
            ))
        } else {
            None
        };
        let padding = project.background.padding;
        let mut count = 0usize;
        for webcam_pass in [false, true] {
            for track in project.tracks.iter().rev() {
                if track.kind != ezdit_model::TrackKind::Video || track.muted {
                    continue;
                }
                for (index, clip) in track.clips.iter().enumerate() {
                    if clip.kind == ezdit_model::ClipKind::Audio
                        || (clip.kind == ezdit_model::ClipKind::Webcam) != webcam_pass
                    {
                        continue;
                    }
                    let (previous, next) = layout::prev_next(&track.clips, index);
                    let (alpha, blackout) = layout::clip_fades_at_idx(clip, previous, next, time);
                    if alpha <= 0.0 {
                        continue;
                    }
                    let use_keyframes = source.is_none_or(|source| source.id != clip.id);
                    let layer = layer_slot(&mut scene.layers, count);
                    let layer_time = layout::held_end_sample_time(clip, next, time).unwrap_or(time);
                    layout::write_layer(
                        layer,
                        clip,
                        layer_time,
                        use_keyframes,
                        padding,
                        &scene.camera,
                        canvas_width,
                        canvas_height,
                        &mut self.mask_scratch,
                        clip.kind != ezdit_model::ClipKind::Webcam,
                    );
                    layer.opacity = math::clamp(layer.opacity * alpha, 0.0, 1.0);
                    if let Some(target) = &focus_target {
                        layout::apply_camera_focus(
                            layer,
                            clip.kind == ezdit_model::ClipKind::Webcam,
                            focus_weight,
                            canvas_width,
                            canvas_height,
                            target,
                        );
                    }
                    if layer.opacity <= 0.0 {
                        continue;
                    }
                    let cursor_visible = clip.effects.cursor_visible();
                    if cursor_visible {
                        scene.cursor_enabled = true;
                    }
                    scene.blackout = scene.blackout.max(blackout);
                    let authored = if clip.effects.motion_blur.is_finite() {
                        clip.effects.motion_blur
                    } else {
                        0.0
                    };
                    let motion_blur = if cursor_visible && authored <= 0.0 {
                        DEFAULT_CURSOR_MOTION_BLUR
                    } else {
                        math::clamp(authored, 0.0, 1.0)
                    };
                    scene.motion_blur = scene.motion_blur.max(motion_blur);
                    count += 1;
                }
            }
        }
        scene.layer_count = count;
        scene
    }
    /// Borrows the last built scene.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }
}
fn has_webcam_at(project: &Project, time: f64) -> bool {
    project
        .tracks
        .iter()
        .filter(|track| track.kind == ezdit_model::TrackKind::Video && !track.muted)
        .any(|track| {
            track.clips.iter().enumerate().any(|(index, clip)| {
                if clip.kind != ezdit_model::ClipKind::Webcam || clip.transform.opacity <= 0.0 {
                    return false;
                }
                let (previous, next) = layout::prev_next(&track.clips, index);
                layout::clip_alpha_at_idx(clip, previous, next, time) > 0.0
            })
        })
}
fn layer_slot(layers: &mut Vec<SceneLayer>, index: usize) -> &mut SceneLayer {
    if index >= layers.len() {
        layers.push(SceneLayer::default());
    }
    &mut layers[index]
}
pub(crate) fn assign_string(target: &mut String, source: &str) {
    if target != source {
        target.clear();
        target.push_str(source);
    }
}
/// Builds a scene without keeping the builder around. Used by export and thumbnails.
pub fn build_scene(project: &Project, time: f64, options: &BuildSceneOptions) -> Scene {
    let mut builder = SceneBuilder::new(project.canvas.width, project.canvas.height);
    builder.build(project, time, options).clone()
}
/// Finds the scene layer for a clip id.
pub fn find_scene_layer<'a>(scene: &'a Scene, clip_id: &ClipId) -> Option<&'a SceneLayer> {
    scene
        .active_layers()
        .iter()
        .find(|layer| &layer.id == clip_id)
}
/// Maps a normalized cursor point into scene (project) pixels, through its layer's placed rect/crop/rotation/tilt when matched, else through the camera directly.
pub fn cursor_scene_point(scene: &Scene, x: f64, y: f64, clip_id: Option<&ClipId>) -> (f64, f64) {
    let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
    if let Some(layer) = clip_id.and_then(|id| find_scene_layer(scene, id)) {
        let u = if layer.crop_width > math::EPSILON {
            (x - layer.crop_x) / layer.crop_width
        } else {
            x
        };
        let v = if layer.crop_height > math::EPSILON {
            (y - layer.crop_y) / layer.crop_height
        } else {
            y
        };
        let (dx, dy) = ((u - 0.5) * layer.width, (v - 0.5) * layer.height);
        let (sin, cos) = layer.rotation.sin_cos();
        return layout::project_tilt_point_with_roll(
            layer.x + layer.width * 0.5,
            layer.y + layer.height * 0.5,
            dx * cos - dy * sin,
            dx * sin + dy * cos,
            layer.tilt_x,
            layer.tilt_y,
            layer.tilt_z,
            layer.perspective,
        );
    }
    let camera = scene.camera;
    let flat_x = f64::from(scene.width) * 0.5
        + (x * f64::from(scene.width) - camera.center_x) * camera.scale;
    let flat_y = f64::from(scene.height) * 0.5
        + (y * f64::from(scene.height) - camera.center_y) * camera.scale;
    let long_side = f64::from(scene.width).max(f64::from(scene.height));
    layout::project_tilt_point_with_roll(
        f64::from(scene.width) * 0.5,
        f64::from(scene.height) * 0.5,
        flat_x - f64::from(scene.width) * 0.5,
        flat_y - f64::from(scene.height) * 0.5,
        camera.tilt_x,
        camera.tilt_y,
        camera.tilt_z,
        if camera.perspective > 0.0 {
            camera.perspective * long_side
        } else {
            0.0
        },
    )
}
/// Writes the placed rectangle of a rendered layer into `out` (false while the clip is not visible in that frame).
pub fn write_clip_placement(scene: &Scene, clip_id: &ClipId, out: &mut ClipPlacement) -> bool {
    let Some(layer) = find_scene_layer(scene, clip_id) else {
        return false;
    };
    layout::write_scene_layer_placement(out, layer);
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    fn near(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() < tol
    }
    fn screen_project(transform: ezdit_model::Transform) -> Project {
        let mut project: Project = serde_json::from_str(concat!(
            r##"{"id":"cursor-zoom","name":"Cursor zoom","canvas":{"width":1920,"height":1080,"fps":60},"##,
            r##""background":{"type":"color","from":"#000000","to":"#000000"},"tracks":[{"id":"video","kind":"video","name":"Video","##,
            r##""clips":[{"id":"clip-screen","kind":"screen","start":0,"duration":10,"effects":{"cursor":true},"transform":{"x":0,"y":0,"width":1920,"height":1080,"scale":1,"rotation":0,"opacity":1,"radius":0}}]}]}"##
        )).expect("project");
        project.tracks[0].clips[0].transform = transform;
        project
    }
    fn tr(
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        scale: f64,
        radius: f64,
    ) -> ezdit_model::Transform {
        serde_json::from_value(serde_json::json!({"x": x, "y": y, "width": width, "height": height, "scale": scale, "rotation": 0.0, "opacity": 1.0, "radius": radius})).expect("transform")
    }
    fn cam(scale: f64, cx: f64, cy: f64, tx: f64, ty: f64, perspective: f64) -> BuildSceneOptions {
        BuildSceneOptions {
            camera: Some(Camera {
                scale,
                center_x: cx,
                center_y: cy,
                tilt_x: tx,
                tilt_y: ty,
                perspective,
                ..Camera::identity()
            }),
            use_keyframe_camera: false,
            spotlight: None,
        }
    }
    fn placed_point(
        transform: ezdit_model::Transform,
        options: &BuildSceneOptions,
    ) -> (SceneLayer, f64, f64) {
        let project = screen_project(transform);
        let scene = build_scene(&project, 5.0, options);
        let placed = find_scene_layer(&scene, &ClipId::from("clip-screen"))
            .expect("screen layer")
            .clone();
        let point = cursor_scene_point(&scene, 0.25, 0.75, Some(&ClipId::from("clip-screen")));
        (placed, point.0, point.1)
    }
    #[test]
    fn cursor_point_cases() {
        let full = tr(0.0, 0.0, 1920.0, 1080.0, 1.0, 0.0);
        let (placed, px, py) = placed_point(full, &cam(2.0, 480.0, 810.0, 0.0, 0.0, 0.0));
        assert!(near(placed.width, 3840.0, 1e-9) && near(placed.height, 2160.0, 1e-9));
        assert!(near(px, 960.0, 0.5) && near(py, 540.0, 0.5));
        let transform = tr(138.3, 65.1, 1600.0, 900.0, 1.1158, 32.0);
        let project = screen_project(transform);
        let options = cam(2.0, 480.0, 810.0, 0.0, 0.0, 0.0);
        let scene = build_scene(&project, 5.0, &options);
        let placed = find_scene_layer(&scene, &ClipId::from("clip-screen"))
            .expect("screen layer")
            .clone();
        let (px, py) = cursor_scene_point(&scene, 0.25, 0.75, Some(&ClipId::from("clip-screen")));
        let expected = (
            placed.x + 0.25 * placed.width,
            placed.y + 0.75 * placed.height,
        );
        assert!(near(px, expected.0, 0.5) && near(py, expected.1, 0.5));
        let (cx, cy) = cursor_scene_point(&scene, 0.25, 0.75, None);
        assert!((px - cx).abs() > 1.0 || (py - cy).abs() > 1.0);
        let full = tr(0.0, 0.0, 1920.0, 1080.0, 1.0, 0.0);
        let options = cam(2.0, 480.0, 810.0, 0.07, -0.11, 3.0);
        let (placed, px, py) = placed_point(full, &options);
        assert!(placed.tilt_x.abs() > 0.0 && placed.perspective > 0.0);
        let flat = (
            placed.x + 0.25 * placed.width,
            placed.y + 0.75 * placed.height,
        );
        let center = (
            placed.x + placed.width * 0.5,
            placed.y + placed.height * 0.5,
        );
        let expected = layout::project_tilt_point(
            center.0,
            center.1,
            flat.0 - center.0,
            flat.1 - center.1,
            placed.tilt_x,
            placed.tilt_y,
            placed.perspective,
        );
        assert!(near(px, expected.0, 0.5) && near(py, expected.1, 0.5));
        assert!((px - flat.0).abs() > 1.0 || (py - flat.1).abs() > 1.0);
    }
}
