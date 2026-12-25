use crate::app::App;
use crate::preview::render::{CombinedSource, camera_from_state, project_overlays, zoom_plan};
use crate::preview::viewport::{cap_for_paused, cap_for_playback};
use ezdit_autoedit::{
    CameraState, CursorOptions, CursorOverlay, CursorOverlayOptions, CursorOverlaySample,
    CursorPath, ZoomPlan, build_cursor_path, camera_at,
};
use ezdit_core::{AssetId, ClipId, TelemetryTrack, Viewport};
use ezdit_media::MediaEngine;
use ezdit_ml::ProjectMattes;
use ezdit_model::{Clip, ClipKind, CursorStyle, Project, timeline_to_source};
use ezdit_render::{Compositor, FrameSource, OffscreenTarget, RenderOptions, RenderTarget};
use ezdit_scene::{BuildSceneOptions, RenderCursor, SceneBuilder};
use ezdit_storage::{BundlePaths, load_telemetry, parse_telemetry};
use rune::compose::{Compositor as RuneCompositor, DeviceKey, Frame};
use rune::{render::EffectSite, wgpu};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub(crate) const PREVIEW_MARK: u32 = 0xE2D1_0001;
#[derive(Clone, Copy, Debug, PartialEq)]
struct FrameSignature {
    project: usize,
    time_ms: i64,
    width: u32,
    height: u32,
    viewport: Option<[u64; 3]>,
    frames: u64,
    camera: [i64; 6],
    spotlight: [i64; 5],
    motion_blur: i64,
    blackout: i64,
    cursor: u64,
    overlays: u64,
    mattes: u64,
}
fn mix(mut hash: u64, value: u64) -> u64 {
    hash ^= value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    hash = hash.rotate_left(27).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    hash ^= hash >> 29;
    hash
}
fn quantize(value: f64, factor: f64) -> i64 {
    if value.is_finite() {
        (value * factor).round() as i64
    } else {
        0
    }
}
fn hash_asset_id(asset: &AssetId) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    asset.hash(&mut hasher);
    hasher.finish()
}
fn overlay_hash(project: &Project, time: f64) -> u64 {
    let mut hash = 0u64;
    hash = mix(hash, u64::from(project.canvas.width.max(1)));
    hash = mix(hash, u64::from(project.canvas.height.max(1)));
    for caption in &project.captions {
        if time < caption.start || time >= caption.end {
            continue;
        }
        let word = ezdit_scene::active_word_index(caption, time);
        hash = mix(
            hash,
            ezdit_render::caption_pass::caption_fingerprint(caption, word),
        );
        let fade = quantize(ezdit_scene::caption_fade_alpha(caption, time, 0.12), 32.0);
        hash = mix(hash, fade as u64 ^ 0x4341_5054);
    }
    match &project.keystroke_style {
        Some(style) => {
            hash = mix(hash, style.enabled as u64 ^ 0x4b49_5953);
            hash = mix(hash, style.position.index9() as u64);
            hash = mix(hash, quantize(style.size, 1000.0) as u64);
            hash = mix(hash, quantize(style.opacity, 1000.0) as u64);
            hash = mix(hash, quantize(style.margin_value(), 1000.0) as u64);
        }
        None => hash = mix(hash, 0x4b49_5953),
    }
    if let Some(chips) = project.keystrokes.as_deref() {
        for chip in chips {
            if time < chip.start || time >= chip.end {
                continue;
            }
            hash = mix(hash, ezdit_render::keystroke_pass::chip_fingerprint(chip));
        }
    }
    if let Some(blurs) = project.blurs.as_deref() {
        for block in blurs {
            use std::hash::{Hash, Hasher};
            for value in [
                block.start,
                block.duration,
                block.x,
                block.y,
                block.width,
                block.height,
                block.rotation,
                block.strength,
                block.feather,
            ] {
                hash = mix(hash, quantize(value, 1000.0) as u64);
            }
            hash = mix(
                hash,
                block.radius.map_or(0, |radius| quantize(radius, 1000.0)) as u64,
            );
            hash = mix(
                hash,
                block.fade.map_or(0, |fade| quantize(fade, 1000.0)) as u64,
            );
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            std::mem::discriminant(&block.follow).hash(&mut hasher);
            hash = mix(hash, hasher.finish());
        }
    }
    hash
}
struct CachedCursorOverlay {
    asset_id: AssetId,
    style: CursorStyle,
    size: f64,
    overlay: CursorOverlay,
}
const TELEMETRY_CACHE_CAP: usize = 16;
#[derive(Default)]
struct PreviewCursorState {
    telemetry: HashMap<AssetId, Option<Arc<TelemetryTrack>>>,
    telemetry_order: Vec<AssetId>,
    overlays: HashMap<ClipId, CachedCursorOverlay>,
}
impl PreviewCursorState {
    fn load_telemetry(
        &mut self,
        asset_id: &AssetId,
        project: &Project,
        engine: Option<&MediaEngine>,
    ) -> Option<Arc<TelemetryTrack>> {
        if !self.telemetry.contains_key(asset_id) {
            let loaded = find_telemetry(asset_id, project, engine).map(Arc::new);
            if self.telemetry.len() >= TELEMETRY_CACHE_CAP
                && let Some(oldest) = self.telemetry_order.first().cloned()
            {
                self.telemetry_order.remove(0);
                self.telemetry.remove(&oldest);
            }
            self.telemetry_order.push(asset_id.clone());
            self.telemetry.insert(asset_id.clone(), loaded);
        }
        self.telemetry.get(asset_id).and_then(Option::clone)
    }
    fn clear(&mut self) {
        self.telemetry.clear();
        self.telemetry_order.clear();
        self.overlays.clear();
    }
    fn cursor_path_for_project(
        &mut self,
        project: &Project,
        engine: Option<&MediaEngine>,
    ) -> CursorPath {
        for track in &project.tracks {
            for clip in &track.clips {
                if clip.kind == ClipKind::Screen
                    && clip.effects.cursor_visible()
                    && let Some(asset_id) = clip.media_id.as_ref()
                    && let Some(telemetry) = self.load_telemetry(asset_id, project, engine)
                {
                    // Telemetry is in recording/source time; the zoom plan is
                    // sampled in timeline time, so shift by the clip's
                    // timeline offset to stay aligned after trim/move.
                    return build_cursor_path(&telemetry, &CursorOptions::default())
                        .shifted(clip.start - clip.source_in);
                }
            }
        }
        CursorPath::default()
    }
    fn sample_for_project(
        &mut self,
        project: &Project,
        time: f64,
        engine: Option<&MediaEngine>,
    ) -> Option<RenderCursor> {
        let clip = active_screen_cursor_clip(project, time)?;
        let asset_id = clip.media_id.as_ref()?;
        let style = clip.effects.cursor_style.unwrap_or_default();
        let size = clip.effects.cursor_size.unwrap_or(1.0);
        let needs_rebuild = self.overlays.get(&clip.id).is_none_or(|cached| {
            &cached.asset_id != asset_id
                || cached.style != style
                || (cached.size - size).abs() > 1e-6
        });
        if needs_rebuild {
            let telemetry = self.load_telemetry(asset_id, project, engine)?;
            let options = CursorOverlayOptions {
                style,
                size,
                clip_id: Some(clip.id.clone()),
                ..CursorOverlayOptions::default()
            };
            let overlay = CursorOverlay::new(&telemetry, &options);
            self.overlays.insert(
                clip.id.clone(),
                CachedCursorOverlay {
                    asset_id: asset_id.clone(),
                    style,
                    size,
                    overlay,
                },
            );
        }
        let source_time = timeline_to_source(clip, time);
        let cached = self.overlays.get_mut(&clip.id)?;
        let sample = cached.overlay.sample(source_time);
        Some(to_render_cursor(sample))
    }
}
fn active_screen_cursor_clip(project: &Project, time: f64) -> Option<&Clip> {
    project
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .find(|clip| {
            clip.kind == ClipKind::Screen
                && clip.effects.cursor_visible()
                && time >= clip.start
                && time < clip.start + clip.duration
        })
}
fn to_render_cursor(sample: &CursorOverlaySample) -> RenderCursor {
    RenderCursor {
        x: sample.x,
        y: sample.y,
        clip_id: sample.clip_id.clone(),
        force: false,
        visible: sample.visible,
        opacity: sample.opacity,
        style: sample.style,
        shape: sample.shape,
        size: sample.size,
        blur_active: sample.blur_active,
        blur_angle: sample.blur_angle,
        blur_strength: sample.blur_strength,
        blur_length: sample.blur_length,
        ripple_active: sample.ripple_active,
        ripple_x: sample.ripple_x,
        ripple_y: sample.ripple_y,
        ripple_progress: sample.ripple_progress,
        ripple_opacity: sample.ripple_opacity,
    }
}
fn find_telemetry(
    asset_id: &AssetId,
    project: &Project,
    engine: Option<&MediaEngine>,
) -> Option<TelemetryTrack> {
    let media_path = engine
        .and_then(|eng| eng.asset_path(asset_id))
        .or_else(|| {
            project
                .assets
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .find(|asset| &asset.id == asset_id)
                .and_then(|asset| asset.abs_path.as_ref().map(PathBuf::from))
        })?;
    load_telemetry_near_media(&media_path, asset_id)
}
fn load_telemetry_near_media(media_path: &Path, asset_id: &AssetId) -> Option<TelemetryTrack> {
    if let Some(media_dir) = media_path.parent() {
        if let Some(bundle_root) = media_dir.parent()
            && let Ok(track) = load_telemetry(&BundlePaths::new(bundle_root), asset_id)
        {
            return Some(track);
        }
        if let Ok(track) = load_telemetry(&BundlePaths::new(media_dir), asset_id) {
            return Some(track);
        }
        let sibling = media_dir.join(format!("{}.json", asset_id.as_str()));
        if sibling.is_file()
            && let Ok(bytes) = std::fs::read(&sibling)
            && let Ok(track) = parse_telemetry(&bytes)
        {
            return Some(track);
        }
        for candidate in telemetry_sibling_candidates(media_path, asset_id) {
            if candidate.is_file()
                && let Ok(bytes) = std::fs::read(&candidate)
                && let Ok(track) = parse_telemetry(&bytes)
            {
                return Some(track);
            }
        }
    }
    None
}
fn telemetry_sibling_candidates(media_path: &Path, asset_id: &AssetId) -> Vec<PathBuf> {
    let Some(media_dir) = media_path.parent() else {
        return Vec::new();
    };
    let strip_kind = |name: &str| -> String {
        for suffix in ["-screen", "-webcam"] {
            if let Some(base) = name.strip_suffix(suffix) {
                return base.to_owned();
            }
        }
        name.to_owned()
    };
    let file_stem = media_path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut candidates: Vec<PathBuf> = Vec::new();
    let mut push = |base: String| {
        if !base.is_empty() {
            let path = media_dir.join(format!("{base}-telemetry.json"));
            if !candidates.contains(&path) {
                candidates.push(path);
            }
        }
    };
    push(strip_kind(&file_stem));
    push(strip_kind(asset_id.as_str()));
    push(file_stem);
    push(asset_id.as_str().to_owned());
    candidates
}
/// Timeline-shifted cursor path for export, mirroring the preview zoom plan:
/// the first visible screen clip's telemetry path, shifted by
/// `clip.start - clip.source_in` so trimmed/moved clips stay aligned.
/// Returns `None` when there is no screen clip, no telemetry, or an empty path.
pub(crate) fn export_cursor_path(project: &Project, engine: &MediaEngine) -> Option<CursorPath> {
    for track in &project.tracks {
        for clip in &track.clips {
            if clip.kind == ClipKind::Screen
                && clip.effects.cursor_visible()
                && let Some(asset_id) = clip.media_id.as_ref()
                && let Some(telemetry) = find_telemetry(asset_id, project, Some(engine))
            {
                let path = build_cursor_path(&telemetry, &CursorOptions::default())
                    .shifted(clip.start - clip.source_in);
                return (path.count() > 0).then_some(path);
            }
        }
    }
    None
}
pub(crate) struct PreviewCompositor {
    device_key: Option<DeviceKey>,
    compositor: Option<Compositor>,
    scene: Option<SceneBuilder>,
    scene_size: (u32, u32),
    source: CombinedSource,
    target: Option<OffscreenTarget>,
    blit: Option<Blit>,
    bind_group: Option<wgpu::BindGroup>,
    zoom_plan: ZoomPlan,
    camera_state: CameraState,
    cursor_state: PreviewCursorState,
    project_epoch: Option<usize>,
    signature: Option<FrameSignature>,
    size: (u32, u32),
    playing: bool,
    pending_frames: bool,
    drew: bool,
    performed_render: bool,
    render_scale: f64,
    scale_ema_ms: f64,
    frames_since_scale: u32,
}
impl PreviewCompositor {
    pub(crate) fn new() -> Self {
        Self {
            device_key: None,
            compositor: None,
            scene: None,
            scene_size: (0, 0),
            source: CombinedSource::default(),
            target: None,
            blit: None,
            bind_group: None,
            zoom_plan: ZoomPlan {
                default_effect: ezdit_model::ZoomEffect::Classic,
                segments: Vec::new(),
                keyframes: Vec::new(),
                duration: 0.0,
                cursor: Default::default(),
            },
            camera_state: CameraState::default(),
            cursor_state: PreviewCursorState::default(),
            project_epoch: None,
            signature: None,
            size: (0, 0),
            playing: false,
            pending_frames: false,
            drew: false,
            performed_render: false,
            render_scale: 1.0,
            scale_ema_ms: 0.0,
            frames_since_scale: 0,
        }
    }
    fn drop_gpu(&mut self) {
        if let Some(compositor) = self.compositor.as_mut() {
            compositor.dispose();
        }
        self.compositor = None;
        self.scene = None;
        self.scene_size = (0, 0);
        self.source.clear_frames();
        self.pending_frames = false;
        self.target = None;
        self.blit = None;
        self.bind_group = None;
        self.signature = None;
        self.size = (0, 0);
        self.device_key = None;
    }
    fn ensure_gpu(&mut self, f: &Frame<'_, App>) -> Result<(), String> {
        let key = f.device_key();
        if self.device_key == Some(key) && self.compositor.is_some() {
            return Ok(());
        }
        self.drop_gpu();
        self.compositor = Some(Compositor::new(f.device.clone(), f.queue.clone()));
        self.blit = Some(Blit::new(f.device));
        self.device_key = Some(key);
        Ok(())
    }
    fn ensure_target(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        if self.size == (width, height) && self.target.is_some() && self.bind_group.is_some() {
            return Ok(());
        }
        let target = OffscreenTarget::new(device, width, height, wgpu::TextureFormat::Rgba8Unorm)
            .map_err(|error| error.to_string())?;
        let bind = self
            .blit
            .as_ref()
            .map(|blit| blit.bind(device, &target.view));
        self.target = Some(target);
        self.bind_group = bind;
        self.size = (width, height);
        self.signature = None;
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn render_scene(
        &mut self,
        device: &wgpu::Device,
        project: &Arc<Project>,
        time: f64,
        pixels: [u32; 2],
        viewport: Option<Viewport>,
        engine: Option<Arc<MediaEngine>>,
        mattes: &ProjectMattes,
        matte_revision: u64,
        overlays_hash: u64,
    ) -> Result<(), String> {
        let (width, height) = (pixels[0].max(1), pixels[1].max(1));
        self.ensure_target(device, width, height)?;
        let engine_ref = engine.as_deref();
        let epoch = Arc::as_ptr(project) as usize;
        if self.project_epoch != Some(epoch) {
            match self.project_epoch {
                None => self.source.reset_demo(project),
                Some(_) => {
                    self.source.update_demo(project);
                    self.cursor_state.overlays.clear();
                }
            }
            let mut plan = zoom_plan(project);
            plan.cursor = self
                .cursor_state
                .cursor_path_for_project(project, engine_ref);
            self.zoom_plan = plan;
        }
        self.project_epoch = Some(epoch);
        let render_cursor = self
            .cursor_state
            .sample_for_project(project, time, engine_ref);
        self.source.set_engine(engine);
        let canvas_width = f64::from(project.canvas.width.max(1));
        let canvas_height = f64::from(project.canvas.height.max(1));
        let scale = f64::from(width) / canvas_width;
        let viewport = viewport.unwrap_or(Viewport {
            offset_x: 0.0,
            offset_y: 0.0,
            scale,
        });
        camera_at(&self.zoom_plan, time, &mut self.camera_state);
        let zoomed = self.camera_state.scale > 1.0001;
        let (camera, spotlight) =
            camera_from_state(&self.camera_state, canvas_width, canvas_height);
        let build_options = BuildSceneOptions {
            camera,
            use_keyframe_camera: !zoomed,
            spotlight,
        };
        let overlays = project_overlays(project);
        let options = RenderOptions {
            viewport: Some(viewport),
            cursor: render_cursor.as_ref(),
            captions: true,
            keystrokes: true,
            overlays: Some(&overlays),
            fps: project.canvas.fps.max(1.0),
            matte_source: if mattes.is_empty() {
                None
            } else {
                Some(mattes)
            },
            ..RenderOptions::default()
        };
        let builder_size = (project.canvas.width.max(1), project.canvas.height.max(1));
        if self.scene.is_none() || self.scene_size != builder_size {
            self.scene = Some(SceneBuilder::new(builder_size.0, builder_size.1));
            self.scene_size = builder_size;
        }
        let scene = self
            .scene
            .as_mut()
            .ok_or_else(|| "The preview scene builder is not ready.".to_string())?
            .build(project, time, &build_options);
        self.source.prepare_scene(scene);
        self.pending_frames = self.source.has_pending_frames();
        self.performed_render = false;
        let signature = Self::frame_signature(
            &self.source,
            project,
            scene,
            time,
            width,
            height,
            viewport,
            &render_cursor,
            matte_revision,
            overlays_hash,
        );
        if self.signature == Some(signature) && self.target.is_some() {
            return Ok(());
        }
        let compositor = self
            .compositor
            .as_mut()
            .ok_or_else(|| "The preview compositor is not ready.".to_string())?;
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| "The preview target is not ready.".to_string())?;
        let render_target: RenderTarget<'_> = target.render_target();
        compositor
            .render(scene, &self.source, &options, &render_target)
            .map_err(|error| error.to_string())?;
        self.performed_render = true;
        self.signature = Some(signature);
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn frame_signature(
        source: &CombinedSource,
        project: &Project,
        scene: &ezdit_scene::Scene,
        time: f64,
        width: u32,
        height: u32,
        viewport: Viewport,
        cursor: &Option<RenderCursor>,
        matte_revision: u64,
        overlays_hash: u64,
    ) -> FrameSignature {
        let mut frames = 0u64;
        if let Some(asset) = scene.background.asset_id.as_ref()
            && let Some(key) = source.frame_key(asset, scene.background.source_time)
        {
            frames = frames.wrapping_add(mix(hash_asset_id(asset), key));
        }
        for layer in scene.active_layers() {
            if let Some(key) = source.frame_key(&layer.asset_id, layer.source_time) {
                frames = frames.wrapping_add(mix(hash_asset_id(&layer.asset_id), key));
            }
        }
        let mut cursor_hash = 0u64;
        if let Some(cursor) = cursor {
            for (value, factor) in [(cursor.x, 4.0), (cursor.y, 4.0)] {
                cursor_hash = mix(cursor_hash, quantize(value, factor) as u64);
            }
            cursor_hash = mix(cursor_hash, cursor.visible as u64);
            for (value, factor) in [
                (cursor.opacity, 1024.0),
                (cursor.size, 256.0),
                (cursor.ripple_progress, 256.0),
                (cursor.blur_angle, 256.0),
            ] {
                cursor_hash = mix(cursor_hash, quantize(value, factor) as u64);
            }
        }
        FrameSignature {
            project: std::ptr::from_ref(project) as usize,
            time_ms: quantize(time, 1000.0),
            width,
            height,
            viewport: Some([
                viewport.offset_x.to_bits(),
                viewport.offset_y.to_bits(),
                viewport.scale.to_bits(),
            ]),
            frames,
            camera: [
                quantize(scene.camera.scale, 4096.0),
                quantize(scene.camera.center_x, 64.0),
                quantize(scene.camera.center_y, 64.0),
                quantize(scene.camera.velocity_x, 64.0),
                quantize(scene.camera.velocity_y, 64.0),
                quantize(scene.camera.velocity_scale, 4096.0),
            ],
            spotlight: [
                i64::from(scene.spotlight.enabled),
                quantize(scene.spotlight.center_x, 64.0),
                quantize(scene.spotlight.center_y, 64.0),
                quantize(scene.spotlight.radius, 64.0),
                quantize(scene.spotlight.dim, 1024.0),
            ],
            motion_blur: quantize(scene.motion_blur, 1024.0),
            blackout: quantize(scene.blackout, 1024.0),
            cursor: cursor_hash,
            overlays: overlays_hash,
            mattes: matte_revision,
        }
    }
    fn pending_active(&self) -> bool {
        self.pending_frames
    }
    fn update_render_scale(&mut self, ms: f64) {
        if !self.performed_render || !ms.is_finite() {
            return;
        }
        self.scale_ema_ms = if self.scale_ema_ms > 0.0 {
            self.scale_ema_ms * 0.9 + ms * 0.1
        } else {
            ms
        };
        self.frames_since_scale += 1;
        if self.frames_since_scale >= 30 {
            self.frames_since_scale = 0;
            self.render_scale =
                ezdit_render::next_render_scale(self.render_scale, self.scale_ema_ms);
        }
    }
}
fn project_is_visually_empty(app: &App) -> bool {
    let project = app.store.project();
    project.clips().next().is_none() && project.background.asset_id.is_none()
}
impl RuneCompositor<App> for PreviewCompositor {
    fn render(&mut self, f: &mut Frame<'_, App>) {
        let Some(rect) = f.effect_slot(PREVIEW_MARK).map(|slot| slot.rect) else {
            self.playing = f.rt.state.transport.is_playing();
            self.drew = false;
            f.draw_ui();
            return;
        };
        if self.compositor.is_none() && project_is_visually_empty(&f.rt.state) {
            self.playing = f.rt.state.transport.is_playing();
            self.drew = false;
            f.draw_ui();
            return;
        }
        if let Err(error) = self.ensure_gpu(f) {
            f.rt.state.preview.status = Some(error);
            self.drew = false;
            f.draw_ui();
            return;
        }
        let clear = f.rt.clear_color();
        let (project, time, playing, render_pixels, viewport, engine, mattes, matte_revision) = {
            let app = &f.rt.state;
            let playing = app.transport.is_playing();
            let time = app.presentation_time();
            let requested = [
                rect[2].round().max(16.0) as u32,
                rect[3].round().max(16.0) as u32,
            ];
            let canvas = app.store.project().canvas;
            let capped = if playing {
                cap_for_playback(requested)
            } else {
                // Paused/scrub still renders a full-quality frame, but cap the
                // offscreen target so large/HiDPI windows cannot allocate
                // unbounded (4K+) targets.
                cap_for_paused(requested, canvas.width, canvas.height)
            };
            let render_pixels = if playing && self.render_scale < 1.0 {
                [
                    (f64::from(capped[0]) * self.render_scale).round().max(16.0) as u32,
                    (f64::from(capped[1]) * self.render_scale).round().max(16.0) as u32,
                ]
            } else {
                capped
            };
            let viewport = app.preview.pixel_viewport(render_pixels);
            (
                app.store.project_arc(),
                time,
                playing,
                render_pixels,
                viewport,
                Some(Arc::clone(&app.media_engine)),
                app.matte_snapshot.clone(),
                app.matte_revision,
            )
        };
        self.playing = playing;
        if !playing {
            self.render_scale = 1.0;
            self.frames_since_scale = 0;
        }
        let time_ms = quantize(time, 1000.0);
        let overlays = overlay_hash(&project, time);
        let quick_match = self.signature.is_some_and(|stored| {
            stored.project == Arc::as_ptr(&project) as usize
                && stored.time_ms == time_ms
                && stored.width == render_pixels[0]
                && stored.height == render_pixels[1]
                && stored.overlays == overlays
                && stored.mattes == matte_revision
                && stored.viewport
                    == viewport.map(|v| {
                        [
                            v.offset_x.to_bits(),
                            v.offset_y.to_bits(),
                            v.scale.to_bits(),
                        ]
                    })
        });
        if !quick_match || self.target.is_none() || self.pending_active() {
            let started = std::time::Instant::now();
            if let Err(error) = self.render_scene(
                f.device,
                &project,
                time,
                render_pixels,
                viewport,
                engine,
                &mattes,
                matte_revision,
                overlays,
            ) {
                f.rt.state.preview.status = Some(error);
                self.signature = None;
                self.pending_frames = false;
                self.drew = false;
                f.draw_ui();
                return;
            }
            self.update_render_scale(started.elapsed().as_secs_f64() * 1000.0);
        }
        if f.rt.state.preview.status.is_some() {
            f.rt.state.preview.status = None;
        }
        if let Some(error) = self.source.decode_error() {
            f.rt.state.preview.status = Some(error.to_owned());
        }
        if let Some(blit) = self.blit.as_mut() {
            blit.ensure_pipeline(f.device, f.format);
            blit.ensure_pipeline(f.device, wgpu::TextureFormat::Rgba16Float);
        }
        let target_view = self.target.as_ref().map(|target| &target.view);
        let blit = self.blit.as_ref();
        let bind = self.bind_group.as_ref();
        let frame_format = f.format;
        f.ui.set_fade_stops(f.rt.fade_stops());
        f.ui.prepare(
            f.device,
            f.queue,
            &mut f.rt.text.atlas,
            &f.rt.instances,
            f.size,
        );
        let mut drew = false;
        f.ui.draw_with(f.encoder, f.target, clear, &mut |pass, site| {
            if site.mark != PREVIEW_MARK {
                return;
            }
            let (Some(blit), Some(bind), Some(target_view)) = (blit, bind, target_view) else {
                return;
            };
            let format = if site.in_layer {
                wgpu::TextureFormat::Rgba16Float
            } else {
                frame_format
            };
            blit.draw(pass, site, bind, target_view, format);
            drew = true;
        });
        self.drew = drew;
    }
    fn release_gpu(&mut self) {
        self.cursor_state.clear();
        self.drop_gpu();
    }
    fn animating(&self) -> bool {
        self.playing || self.pending_active()
    }
    fn draws_own(&self) -> bool {
        self.drew
    }
}
struct Blit {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    module: wgpu::ShaderModule,
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
}
impl Blit {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ezdit-preview-blit"),
            source: wgpu::ShaderSource::Wgsl(include_str!("preview_blit.wgsl").into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let texture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ezdit-preview-blit-layout"),
            entries: &[entry(0, texture), entry(1, sampler)],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ezdit-preview-blit-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            layout,
            sampler,
            module,
            pipelines: HashMap::new(),
        }
    }
    fn ensure_pipeline(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) {
        if self.pipelines.contains_key(&format) {
            return;
        }
        let entry = if format.is_srgb() {
            "fs_srgb"
        } else {
            "fs_main"
        };
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ezdit-preview-blit-pipeline-layout"),
            bind_group_layouts: &[Some(&self.layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ezdit-preview-blit-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &self.module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &self.module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.pipelines.insert(format, pipeline);
    }
    fn bind(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ezdit-preview-blit-bind"),
            layout: &self.layout,
            entries: &[
                entry(0, wgpu::BindingResource::TextureView(view)),
                entry(1, wgpu::BindingResource::Sampler(&self.sampler)),
            ],
        })
    }
    fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        site: &EffectSite<'_>,
        bind: &wgpu::BindGroup,
        _target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) {
        let Some(pipeline) = self.pipelines.get(&format) else {
            return;
        };
        let rect = site.instance.rect;
        pass.set_viewport(
            rect[0] - site.origin[0],
            rect[1] - site.origin[1],
            rect[2],
            rect[3],
            0.0,
            1.0,
        );
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bind, &[]);
        pass.draw(0..3, 0..1);
        pass.set_viewport(0.0, 0.0, site.size[0] as f32, site.size[1] as f32, 0.0, 1.0);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_project_defers_the_gpu_compositor() {
        use ezdit_model::{ProjectId, Store as DocStore};
        let mut app = App::new();
        assert!(
            !project_is_visually_empty(&app),
            "the demo fixture has clips"
        );
        app.store = DocStore::new(Project::blank(ProjectId::from("empty"), "Untitled"));
        assert!(
            project_is_visually_empty(&app),
            "no clips and no background"
        );
        app.store.execute(
            "Set background",
            Box::new(|project| {
                project.background.asset_id = Some(AssetId::from("bg-img-sonoma-mesh"));
                true
            }),
        );
        assert!(
            !project_is_visually_empty(&app),
            "a background asset counts"
        );
    }
}
