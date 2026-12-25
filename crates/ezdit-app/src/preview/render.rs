use ezdit_autoedit::{CameraState, CursorPath, ZoomPlan};
use ezdit_core::AssetId;
use ezdit_media::demo::DemoFrameSource;
use ezdit_media::{FramePixels, MediaEngine};
use ezdit_model::Project;
use ezdit_render::{CaptionTheme, FrameRef, FrameSource, Overlays};
use ezdit_scene::{Camera, ZoomSpotlightSample};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};
pub(crate) fn zoom_plan(project: &Project) -> ZoomPlan {
    ZoomPlan {
        default_effect: project.zoom_effect(),
        segments: project.zooms.clone().unwrap_or_default(),
        keyframes: Vec::new(),
        duration: project.duration(),
        cursor: CursorPath::default(),
    }
}
pub(crate) fn camera_from_state(
    state: &CameraState,
    canvas_width: f64,
    canvas_height: f64,
) -> (Option<Camera>, Option<ZoomSpotlightSample>) {
    let zoomed = state.scale > 1.0001;
    let camera = zoomed.then_some(Camera {
        scale: state.scale,
        center_x: state.cx * canvas_width,
        center_y: state.cy * canvas_height,
        tilt_x: state.tilt_x,
        tilt_y: state.tilt_y,
        perspective: state.perspective,
        tilt_z: state.tilt_z,
        window_offset_x: state.window_offset_x,
        window_offset_y: state.window_offset_y,
        window_lift: state.window_lift,
        shadow_offset_x: state.shadow_offset_x,
        shadow_offset_y: state.shadow_offset_y,
        shadow_lift: state.shadow_lift,
        bg_offset_x: state.bg_offset_x,
        bg_offset_y: state.bg_offset_y,
        bg_scale: state.bg_scale,
        bg_blur_boost: state.bg_blur_boost,
        lens_distortion: state.lens_distortion,
        lens_vignette: state.lens_vignette,
        ..Camera::identity()
    });
    let spotlight = (state.spotlight.intensity > 0.0).then_some(ZoomSpotlightSample {
        intensity: state.spotlight.intensity,
        radius: state.spotlight.radius,
        feather: state.spotlight.feather,
    });
    (camera, spotlight)
}
pub(crate) fn project_overlays(project: &Project) -> Overlays<'_> {
    Overlays {
        captions: &project.captions,
        caption_theme: CaptionTheme::default(),
        keystrokes: project.keystrokes.as_deref().unwrap_or(&[]),
        keystroke_style: project.keystroke_style.as_ref(),
        blurs: project.blurs.as_deref().unwrap_or(&[]),
        canvas_width: f64::from(project.canvas.width.max(1)),
        canvas_height: f64::from(project.canvas.height.max(1)),
    }
}
struct PreparedFrame {
    width: u32,
    height: u32,
    timestamp: f64,
    pixels: Arc<FramePixels>,
}
const PENDING_FRAME_DEADLINE: Duration = Duration::from_secs(1);
#[derive(Default)]
pub(crate) struct CombinedSource {
    engine: Option<Arc<MediaEngine>>,
    demo: Option<DemoFrameSource>,
    demo_ready: bool,
    frames: HashMap<AssetId, PreparedFrame>,
    wanted: std::collections::HashSet<AssetId>,
    pending_frames: bool,
    pending_key: Vec<(AssetId, i64)>,
    pending_key_scratch: Vec<(AssetId, i64)>,
    pending_since: Option<Instant>,
    decode_error: Option<String>,
}
impl CombinedSource {
    pub(crate) fn set_engine(&mut self, engine: Option<Arc<MediaEngine>>) {
        self.engine = engine;
    }
    pub(crate) fn clear_frames(&mut self) {
        self.frames.clear();
        self.pending_since = None;
        self.pending_key.clear();
        self.decode_error = None;
    }
    pub(crate) fn reset_demo(&mut self, project: &Arc<Project>) {
        self.demo = Some(DemoFrameSource::new(project));
        self.demo_ready = true;
        self.frames.clear();
        self.pending_since = None;
        self.pending_key.clear();
        self.decode_error = None;
    }
    pub(crate) fn update_demo(&mut self, project: &Arc<Project>) {
        if let Some(demo) = self.demo.as_mut() {
            demo.update(project);
        }
        self.frames.clear();
    }
    fn waiting_for_first_frame(&self) -> bool {
        let Some(engine) = self.engine.as_ref() else {
            return false;
        };
        self.wanted
            .iter()
            .any(|asset| !self.frames.contains_key(asset) && engine.asset_metadata(asset).is_some())
    }
    pub(crate) fn has_pending_frames(&self) -> bool {
        if !self.pending_frames {
            return false;
        }
        if self.waiting_for_first_frame() {
            return true;
        }
        self.pending_since
            .is_none_or(|since| since.elapsed() < PENDING_FRAME_DEADLINE)
    }
    pub(crate) fn decode_error(&self) -> Option<&str> {
        self.decode_error.as_deref()
    }
    pub(crate) fn prepare_scene(&mut self, scene: &ezdit_scene::Scene) {
        self.pending_frames = false;
        self.wanted.clear();
        if let Some(asset) = scene.background.asset_id.as_ref() {
            self.wanted.insert(asset.clone());
        }
        for layer in scene.active_layers() {
            self.wanted.insert(layer.asset_id.clone());
        }
        self.frames.retain(|asset, _| self.wanted.contains(asset));
        let key = &mut self.pending_key_scratch;
        key.clear();
        if let Some(asset) = scene.background.asset_id.as_ref() {
            key.push((
                asset.clone(),
                (scene.background.source_time * 1000.0) as i64,
            ));
        }
        for layer in scene.active_layers() {
            key.push((layer.asset_id.clone(), (layer.source_time * 1000.0) as i64));
        }
        if self.pending_key != self.pending_key_scratch {
            std::mem::swap(&mut self.pending_key, &mut self.pending_key_scratch);
            self.pending_since = None;
        }
        if let Some(asset) = scene.background.asset_id.as_ref() {
            self.prepare(asset, scene.background.source_time);
        }
        for layer in scene.active_layers() {
            self.prepare(&layer.asset_id, layer.source_time);
        }
        if self.pending_frames {
            let elapsed = {
                let since = self.pending_since.get_or_insert_with(Instant::now);
                since.elapsed()
            };
            if elapsed >= PENDING_FRAME_DEADLINE && !self.waiting_for_first_frame() {
                self.pending_frames = false;
            }
        } else {
            self.pending_since = None;
        }
    }
    fn store_frame(&mut self, asset: &AssetId, frame: PreparedFrame) {
        self.frames.insert(asset.clone(), frame);
    }
    fn prepare(&mut self, asset: &AssetId, source_time: f64) {
        if let Some(engine) = self.engine.as_ref()
            && engine.asset_metadata(asset).is_some()
        {
            match engine.preview_frame(asset, source_time) {
                Ok(Some(lease)) if lease.timestamp > source_time + 1e-3 => {
                    self.frames.remove(asset);
                    self.pending_frames = true;
                }
                Ok(Some(lease)) => {
                    self.decode_error = None;
                    if !lease.exact {
                        self.pending_frames = true;
                    }
                    let (width, height) = lease.size();
                    let replace = self.frames.get(asset).is_none_or(|existing| {
                        (existing.timestamp - lease.timestamp).abs() > 1e-6
                            || existing.width != width
                            || existing.height != height
                    });
                    if replace {
                        let frame = PreparedFrame {
                            width,
                            height,
                            timestamp: lease.timestamp,
                            pixels: Arc::clone(&lease.pixels),
                        };
                        self.store_frame(asset, frame);
                    }
                }
                Ok(None) => {
                    self.pending_frames = true;
                    if self
                        .frames
                        .get(asset)
                        .is_some_and(|existing| existing.timestamp > source_time + 1e-3)
                    {
                        self.frames.remove(asset);
                    }
                }
                Err(error) => {
                    tracing::warn!(asset = %asset, %error, "preview frame decode failed");
                    let message = format!(
                        "Could not show {asset}: {error}. The clip may be missing or damaged."
                    );
                    if self.decode_error.as_deref() != Some(message.as_str()) {
                        self.decode_error = Some(message);
                    }
                }
            }
            return;
        }
        if self.frames.contains_key(asset) {
            return;
        }
        if let Some(demo) = self.demo.as_ref()
            && let Some(frame) = demo.get_frame(asset)
        {
            let pixels = Arc::new(FramePixels::Rgba8 {
                width: frame.width,
                height: frame.height,
                pixels: frame.pixels.clone(),
            });
            self.store_frame(
                asset,
                PreparedFrame {
                    width: frame.width,
                    height: frame.height,
                    timestamp: 0.0,
                    pixels,
                },
            );
            return;
        }
        self.pending_frames = true;
    }
}
impl FrameSource for CombinedSource {
    fn frame<'a>(&'a self, asset: &AssetId, source_time: f64) -> Option<FrameRef<'a>> {
        let _ = source_time;
        let prepared = self.frames.get(asset)?;
        match prepared.pixels.as_ref() {
            FramePixels::Rgba8 {
                width,
                height,
                pixels,
            } => Some(FrameRef::rgba(pixels, *width, *height)),
            FramePixels::Nv12 {
                width,
                height,
                y,
                uv,
            } => Some(FrameRef::nv12(y, uv, *width, *height)),
        }
    }
    fn frame_key(&self, asset: &AssetId, source_time: f64) -> Option<u64> {
        let _ = source_time;
        let prepared = self.frames.get(asset)?;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        asset.hash(&mut hasher);
        prepared.timestamp.to_bits().hash(&mut hasher);
        prepared.width.hash(&mut hasher);
        prepared.height.hash(&mut hasher);
        Some(hasher.finish())
    }
}
