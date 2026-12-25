//! The wgpu compositor: background, one draw call per layer, fade, post, overlays, present.
use crate::background::{BackgroundPass, BlurChain, BlurOutcome, blur_depth_for};
use crate::blur_pass::BlurPass;
use crate::caption_pass::CaptionPass;
use crate::cursor_pass::{CursorDrawInput, CursorPass};
use crate::keystroke_pass::KeystrokePass;
use crate::layers::{LayerFilter, LayerPass};
use crate::post::{PostParams, PostPass};
use crate::targets::TargetSet;
use crate::texture::{MatteCache, TextureCache, TextureHandle};
use crate::{FrameSource, RenderError, RenderOptions, RenderTarget};
use ezdit_core::{Point, Viewport};
use ezdit_scene::blur::{BlurContext, write_blur_sample};
use ezdit_scene::math::MotionBlurSample;
use ezdit_scene::math::write_motion_blur_sample;
use ezdit_scene::{BlurSample, Scene, SceneLayer};
use tracing::warn;
pub(crate) const RENDER_SCALES: [f64; 4] = [1.0, 0.85, 0.7, 0.55];
const SLOW_FRAME_MS: f64 = 8.0;
const FAST_FRAME_MS: f64 = 4.0;
/// Steps adaptive preview resolution down above ~8 ms and up below ~4 ms.
pub fn next_render_scale(current: f64, average_frame_ms: f64) -> f64 {
    if !average_frame_ms.is_finite() {
        return 1.0;
    }
    let mut index = 0usize;
    let mut best = f64::INFINITY;
    for (candidate, scale) in RENDER_SCALES.iter().enumerate() {
        let distance = (scale - current).abs();
        if distance < best {
            best = distance;
            index = candidate;
        }
    }
    if average_frame_ms > SLOW_FRAME_MS {
        index = (index + 1).min(RENDER_SCALES.len() - 1);
    } else if average_frame_ms < FAST_FRAME_MS {
        index = index.saturating_sub(1);
    }
    RENDER_SCALES.get(index).copied().unwrap_or(1.0)
}
fn post_splits_webcam(lens_active: bool, spotlight_enabled: bool, layers: &[SceneLayer]) -> bool {
    (lens_active || spotlight_enabled) && layers.iter().any(|layer| layer.is_webcam)
}
fn setup_err(message: &str) -> RenderError {
    RenderError::Setup {
        message: message.to_string(),
    }
}
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct FillUniform {
    color: [f32; 4],
}
struct FadePass {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}
impl FadePass {
    fn new(device: &wgpu::Device) -> Self {
        let layout = crate::pass::bind_group_layout(
            device,
            "ezdit-fade-layout",
            &[crate::pass::uniform_entry(0)],
        );
        let uniform =
            crate::pass::uniform_buffer(device, "ezdit-fade-uniform", &FillUniform::default());
        Self {
            pipeline: crate::pass::pipe_vs(
                device,
                "ezdit-fade-pipeline",
                include_str!("shaders/fill.wgsl"),
                crate::pass::VS_POS,
                &layout,
                Some(wgpu::BlendState::ALPHA_BLENDING),
            ),
            bind_group: crate::pass::uniform_group(
                device,
                "ezdit-fade-bind-group",
                &layout,
                &uniform,
            ),
            uniform,
        }
    }
    fn draw(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        opacity: f64,
    ) {
        let alpha = opacity.clamp(0.0, 1.0) as f32;
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&FillUniform {
                color: [0.0, 0.0, 0.0, alpha],
            }),
        );
        crate::pass::draw_quad(
            encoder,
            "ezdit-fade-pass",
            target,
            wgpu::LoadOp::Load,
            &self.pipeline,
            &self.bind_group,
        );
    }
}
fn ensure_pass<T>(
    slot: &mut Option<T>,
    device: &wgpu::Device,
    make: impl FnOnce(&wgpu::Device) -> Result<T, RenderError>,
) {
    if slot.is_some() {
        return;
    }
    match make(device) {
        Ok(pass) => *slot = Some(pass),
        Err(error) => warn!("{error}"),
    }
}
struct PresentPass {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    module: wgpu::ShaderModule,
    pipelines: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    cached: Option<(u64, wgpu::BindGroup)>,
}
impl PresentPass {
    fn new(device: &wgpu::Device) -> Self {
        Self {
            layout: crate::pass::bind_group_layout(
                device,
                "ezdit-present-layout",
                &[crate::pass::sampler_entry(0), crate::pass::texture_entry(1)],
            ),
            sampler: crate::pass::clamp_sampler(device, "ezdit-present-sampler"),
            module: crate::pass::module_with_vs(
                device,
                "ezdit-present",
                include_str!("shaders/present.wgsl"),
                crate::pass::VS_FLIP,
            ),
            pipelines: Vec::new(),
            cached: None,
        }
    }
    fn pipeline_index(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> usize {
        if let Some(index) = self
            .pipelines
            .iter()
            .position(|(candidate, _)| *candidate == format)
        {
            return index;
        }
        let pipeline = crate::pass::fullscreen_pipeline(
            device,
            "ezdit-present-pipeline",
            &self.module,
            &self.layout,
            format,
            None,
            "fs_main",
        );
        let index = self.pipelines.len();
        self.pipelines.push((format, pipeline));
        index
    }
    fn present(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) {
        let index = self.pipeline_index(device, format);
        let Some((_, pipeline)) = self.pipelines.get(index) else {
            return;
        };
        let pipeline = pipeline.clone();
        let key = source as *const wgpu::TextureView as u64;
        if self
            .cached
            .as_ref()
            .is_none_or(|(cached, _)| *cached != key)
        {
            self.cached = Some((
                key,
                crate::pass::bind_group(
                    device,
                    "ezdit-present-bind-group",
                    &self.layout,
                    &[
                        crate::pass::entry(0, crate::pass::sampler_binding(&self.sampler)),
                        crate::pass::entry(1, crate::pass::texture_binding(source)),
                    ],
                ),
            ));
        }
        if let Some((_, group)) = self.cached.as_ref() {
            crate::pass::draw_quad(
                encoder,
                "ezdit-present-pass",
                target,
                wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                &pipeline,
                group,
            );
        }
    }
}
/// The wgpu compositor: one draw call per visible layer, textures uploaded only when they change.
pub struct Compositor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    width: u32,
    height: u32,
    textures: TextureCache,
    mattes: MatteCache,
    targets: Option<TargetSet>,
    background: BackgroundPass,
    blur: BlurChain,
    layers: LayerPass,
    fade: FadePass,
    present: PresentPass,
    post: PostPass,
    cursor: CursorPass,
    captions: Option<CaptionPass>,
    keystrokes: Option<KeystrokePass>,
    blur_pass: Option<BlurPass>,
    cursor_input: CursorDrawInput,
    post_params: PostParams,
    motion_blur: MotionBlurSample,
    blur_sample: BlurSample,
    blur_context: BlurContext,
    layer_textures: Vec<Option<TextureHandle>>,
    layer_mattes: Vec<Option<crate::texture::MatteHandle>>,
}
impl Compositor {
    /// Creates a compositor for a device and queue.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        Self {
            background: BackgroundPass::new(&device),
            blur: BlurChain::new(&device),
            layers: LayerPass::new(&device),
            fade: FadePass::new(&device),
            present: PresentPass::new(&device),
            post: PostPass::new(&device),
            cursor: CursorPass::new(&device),
            device,
            queue,
            width: 1920,
            height: 1080,
            textures: TextureCache::new(),
            mattes: MatteCache::new(),
            targets: None,
            captions: None,
            keystrokes: None,
            blur_pass: None,
            cursor_input: CursorDrawInput::default(),
            post_params: PostParams::default(),
            motion_blur: MotionBlurSample::default(),
            blur_sample: BlurSample::default(),
            blur_context: BlurContext::default(),
            layer_textures: Vec::new(),
            layer_mattes: Vec::new(),
        }
    }
    /// Resizes the preview target.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidTarget { width, height });
        }
        if width != self.width || height != self.height {
            self.width = width;
            self.height = height;
            self.targets = None;
        }
        Ok(())
    }
    fn ensure_targets(&mut self, width: u32, height: u32, direct: bool) -> Result<(), RenderError> {
        let needs_rebuild = self
            .targets
            .as_ref()
            .is_none_or(|targets| !targets.matches(width, height));
        if needs_rebuild {
            self.width = width;
            self.height = height;
            self.targets = Some(TargetSet::new(&self.device, width, height, direct)?);
            self.present.cached = None;
            self.blur.invalidate();
            self.post.invalidate();
            if let Some(pass) = self.blur_pass.as_mut() {
                pass.invalidate();
            }
        }
        Ok(())
    }
    fn draw_layers(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        layers: &[SceneLayer],
        filter: LayerFilter,
        viewport: Viewport,
        view: &wgpu::TextureView,
    ) {
        self.layers.draw(
            &self.device,
            &self.queue,
            encoder,
            crate::layers::LayerDraw(
                layers,
                &self.layer_textures,
                &self.layer_mattes,
                filter,
                viewport,
                self.width,
                self.height,
                view,
                wgpu::LoadOp::Load,
            ),
        );
    }
    /// Renders one scene into a target; preview and export share every pass.
    pub fn render(
        &mut self,
        scene: &Scene,
        frames: &dyn FrameSource,
        options: &RenderOptions<'_>,
        target: &RenderTarget<'_>,
    ) -> Result<(), RenderError> {
        if target.width == 0 || target.height == 0 {
            return Err(RenderError::InvalidTarget {
                width: target.width,
                height: target.height,
            });
        }
        if !matches!(
            target.format,
            wgpu::TextureFormat::Rgba8Unorm
                | wgpu::TextureFormat::Rgba8UnormSrgb
                | wgpu::TextureFormat::Bgra8Unorm
                | wgpu::TextureFormat::Bgra8UnormSrgb
        ) {
            return Err(RenderError::Setup {
                message: format!("render target format {:?} is not supported", target.format),
            });
        }
        profiling::scope!("ezdit.frame");
        let layers = scene.active_layers();
        self.layer_textures.clear();
        self.layer_mattes.clear();
        {
            profiling::scope!("ezdit.textures");
            for layer in layers {
                let texture = self.textures.ensure(
                    &self.device,
                    &self.queue,
                    frames,
                    &layer.asset_id,
                    layer.source_time,
                );
                let matte = options
                    .matte_source
                    .filter(|_| layer.matte || layer.background_blur)
                    .and_then(|source| source.matte(&layer.id, layer.source_time))
                    .and_then(|frame| {
                        self.mattes
                            .ensure(&self.device, &self.queue, &layer.id, frame)
                    });
                self.layer_textures.push(texture);
                self.layer_mattes.push(matte);
            }
        }
        let background_texture = scene.background.asset_id.as_ref().and_then(|asset| {
            self.textures.ensure(
                &self.device,
                &self.queue,
                frames,
                asset,
                scene.background.source_time,
            )
        });
        let blur_depth = if scene.background.kind == ezdit_model::BackgroundType::Color {
            0.0
        } else {
            blur_depth_for(scene.background.blur)
        };
        let viewport = options.viewport.unwrap_or(Viewport::new(0.0, 0.0, 1.0));
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("ezdit-frame"),
            });
        write_motion_blur_sample(
            &mut self.motion_blur,
            &scene.camera,
            1.0 / options.fps.max(1.0),
            viewport.scale,
            viewport.scale,
            f64::from(target.width),
            f64::from(target.height),
            scene.motion_blur,
        );
        self.post_params
            .write_motion_blur(&self.motion_blur, target.width, target.height);
        self.post_params.write_spotlight(
            &scene.spotlight,
            viewport.offset_x,
            viewport.offset_y,
            viewport.scale,
        );
        self.post_params.write_lens(
            &scene.lens,
            viewport.offset_x,
            viewport.offset_y,
            viewport.scale,
        );
        let split_webcam = post_splits_webcam(
            self.post_params.lens_active(),
            self.post_params.spotlight_enabled,
            layers,
        );
        let post_active = self.post_params.spotlight_enabled
            || self.post_params.lens_active()
            || (self.post_params.velocity_u * self.post_params.velocity_u
                + self.post_params.velocity_v * self.post_params.velocity_v)
                > 1e-12;
        let has_blur_blocks = options
            .overlays
            .is_some_and(|overlays| !overlays.blurs.is_empty());
        let format_matches = target.format == wgpu::TextureFormat::Rgba8Unorm;
        let direct = !post_active && !has_blur_blocks && format_matches;
        self.ensure_targets(target.width, target.height, direct)?;
        if blur_depth > 0.0 || post_active || has_blur_blocks {
            let Some(targets) = self.targets.as_mut() else {
                return Err(setup_err("internal render targets were not created"));
            };
            if blur_depth > 0.0 {
                targets.ensure_blur(&self.device)?;
            }
            if (post_active || has_blur_blocks) && !format_matches {
                targets.ensure_overlay(&self.device)?;
            }
        }
        if !direct {
            let Some(targets) = self.targets.as_mut() else {
                return Err(setup_err("internal render targets were not created"));
            };
            targets.ensure_scene(&self.device)?;
        }
        let Some(targets) = self.targets.as_ref() else {
            return Err(setup_err("internal render targets were not created"));
        };
        let scene_view = if direct {
            None
        } else {
            Some(
                targets
                    .scene()
                    .ok_or_else(|| setup_err("scene target was not created"))?
                    .view
                    .clone(),
            )
        };
        let overlay_view = targets.overlay.as_ref().map(|o| o.view.clone());
        let base_view: &wgpu::TextureView = if direct {
            target.view
        } else {
            scene_view
                .as_ref()
                .ok_or_else(|| setup_err("scene target was not created"))?
        };
        if blur_depth > 0.0 {
            profiling::scope!("ezdit.background");
            let Some(first) = targets.blur.first() else {
                return Err(setup_err("blur targets were not created"));
            };
            self.background.draw(
                &self.device,
                &self.queue,
                &mut encoder,
                crate::background::BackgroundDraw(
                    scene,
                    background_texture.as_ref(),
                    &first.view,
                    wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                ),
            );
            match self.blur.run(
                &self.device,
                &self.queue,
                &mut encoder,
                &targets.blur,
                scene.background.blur,
                base_view,
            ) {
                BlurOutcome::WroteOutput => {}
                BlurOutcome::InTarget(index) => {
                    let Some(source) = targets.blur.get(index) else {
                        return Err(setup_err("blur targets were not created"));
                    };
                    self.present.present(
                        &self.device,
                        &mut encoder,
                        &source.view,
                        base_view,
                        target.format,
                    );
                }
            }
        } else {
            profiling::scope!("ezdit.background");
            self.background.draw(
                &self.device,
                &self.queue,
                &mut encoder,
                crate::background::BackgroundDraw(
                    scene,
                    background_texture.as_ref(),
                    base_view,
                    wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                ),
            );
        }
        profiling::scope!("ezdit.layers");
        self.draw_layers(
            &mut encoder,
            layers,
            if split_webcam {
                LayerFilter::NonWebcam
            } else {
                LayerFilter::All
            },
            viewport,
            base_view,
        );
        if !split_webcam && scene.blackout > 0.001 {
            self.fade
                .draw(&self.queue, &mut encoder, base_view, scene.blackout);
        }
        let mut present_at_end = true;
        let dest_view: &wgpu::TextureView = if direct {
            present_at_end = false;
            target.view
        } else if post_active || has_blur_blocks {
            profiling::scope!("ezdit.post");
            if format_matches {
                let scene_view = scene_view
                    .as_ref()
                    .ok_or_else(|| setup_err("scene target was not created"))?;
                self.post.draw(
                    &self.queue,
                    &mut encoder,
                    crate::post::PostCall(scene_view, target.view, &self.post_params),
                );
                present_at_end = false;
                target.view
            } else {
                let Some(overlay) = overlay_view.as_ref() else {
                    return Err(setup_err("overlay target was not created"));
                };
                let scene_view = scene_view
                    .as_ref()
                    .ok_or_else(|| setup_err("scene target was not created"))?;
                self.post.draw(
                    &self.queue,
                    &mut encoder,
                    crate::post::PostCall(scene_view, overlay, &self.post_params),
                );
                overlay
            }
        } else {
            scene_view
                .as_ref()
                .ok_or_else(|| setup_err("scene target was not created"))?
        };
        if split_webcam {
            profiling::scope!("ezdit.webcam");
            self.draw_layers(
                &mut encoder,
                layers,
                LayerFilter::Webcam,
                viewport,
                dest_view,
            );
            if scene.blackout > 0.001 {
                self.fade
                    .draw(&self.queue, &mut encoder, dest_view, scene.blackout);
            }
        }
        profiling::scope!("ezdit.cursor");
        if let Some(cursor) = options.cursor {
            self.cursor_input
                .write(scene, viewport, cursor, target.width, target.height);
            if self.cursor_input.visible(scene, cursor) {
                self.cursor.draw(
                    &self.queue,
                    &mut encoder,
                    crate::cursor_pass::CursorCall(
                        &self.cursor_input,
                        dest_view,
                        wgpu::LoadOp::Load,
                    ),
                );
            }
        }
        let resolution = [target.width as f32, target.height as f32];
        profiling::scope!("ezdit.overlays");
        if let Some(overlays) = options.overlays {
            let canvas_width = overlays.canvas_width.max(1.0);
            let canvas_height = overlays.canvas_height.max(1.0);
            let rect = [
                viewport.offset_x as f32,
                viewport.offset_y as f32,
                (canvas_width * viewport.scale) as f32,
                (canvas_height * viewport.scale) as f32,
            ];
            if options.captions && !overlays.captions.is_empty() {
                ensure_pass(&mut self.captions, &self.device, CaptionPass::new);
                if let Some(pass) = self.captions.as_mut() {
                    pass.draw(
                        &self.device,
                        &self.queue,
                        &mut encoder,
                        crate::caption_pass::CaptionDraw(
                            overlays.captions,
                            scene.time,
                            options.caption_scale,
                            &overlays.caption_theme,
                            canvas_width,
                            canvas_height,
                            rect,
                            resolution,
                            scene.blackout,
                            dest_view,
                            wgpu::LoadOp::Load,
                        ),
                    );
                }
            }
            if options.keystrokes && !overlays.keystrokes.is_empty() {
                ensure_pass(&mut self.keystrokes, &self.device, KeystrokePass::new);
                if let Some(pass) = self.keystrokes.as_mut() {
                    pass.draw(
                        &self.device,
                        &self.queue,
                        &mut encoder,
                        crate::keystroke_pass::KeystrokeDraw(
                            overlays.keystrokes,
                            overlays.keystroke_style,
                            scene.time,
                            options.keystroke_scale,
                            canvas_width,
                            canvas_height,
                            rect,
                            resolution,
                            scene.blackout,
                            dest_view,
                            wgpu::LoadOp::Load,
                        ),
                    );
                }
            }
            if !overlays.blurs.is_empty() {
                self.blur_context.width = canvas_width;
                self.blur_context.height = canvas_height;
                self.blur_context.cursor =
                    options.cursor.map(|cursor| Point::new(cursor.x, cursor.y));
                self.blur_context.zoom_focus = Some(Point::new(
                    scene.camera.center_x / canvas_width,
                    scene.camera.center_y / canvas_height,
                ));
                ensure_pass(&mut self.blur_pass, &self.device, BlurPass::new);
                let scene_source = scene_view
                    .as_ref()
                    .ok_or_else(|| setup_err("scene target was not created"))?;
                for block in overlays.blurs.iter().take(ezdit_scene::MAX_BLUR_BLOCKS) {
                    write_blur_sample(&mut self.blur_sample, block, scene.time, &self.blur_context);
                    let Some(pass) = self.blur_pass.as_mut() else {
                        break;
                    };
                    if !pass.prepare(
                        &self.blur_sample,
                        viewport.offset_x,
                        viewport.offset_y,
                        viewport.scale,
                        target.width,
                        target.height,
                    ) {
                        continue;
                    }
                    pass.draw(
                        &self.device,
                        &self.queue,
                        &mut encoder,
                        crate::blur_pass::BlurCall(
                            if split_webcam {
                                dest_view
                            } else {
                                scene_source
                            },
                            dest_view,
                            target.width,
                            target.height,
                            wgpu::LoadOp::Load,
                        ),
                    );
                }
            }
        }
        profiling::scope!("ezdit.present");
        if present_at_end {
            self.present.present(
                &self.device,
                &mut encoder,
                dest_view,
                target.view,
                target.format,
            );
        }
        self.queue.submit(Some(encoder.finish()));
        profiling::finish_frame!();
        Ok(())
    }
    /// Releases GPU resources.
    pub fn dispose(&mut self) {
        self.targets = None;
        self.textures.clear();
        self.mattes.clear();
        self.layer_textures.clear();
        self.layer_mattes.clear();
        self.captions = None;
        self.keystrokes = None;
        self.blur_pass = None;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adaptive_scale_post_split_and_scale_ladder() {
        for (current, average, expected) in [
            (1.0, 5.0, 1.0),
            (1.0, 24.0, 0.85),
            (0.85, 24.0, 0.7),
            (0.55, 40.0, 0.55),
            (0.7, 3.0, 0.85),
            (0.85, 2.0, 1.0),
            (0.6, 5.0, 0.55),
            (0.7, f64::NAN, 1.0),
        ] {
            assert_eq!(
                next_render_scale(current, average),
                expected,
                "c={current} a={average}"
            );
        }
        let webcam = SceneLayer {
            is_webcam: true,
            ..Default::default()
        };
        let both = [SceneLayer::default(), webcam];
        for (lens, spot, layers, expected) in [
            (true, false, &both[..], true),
            (true, true, &both[..], true),
            (false, false, &both[..], false),
            (true, false, &both[..1], false),
            (true, true, &[][..], false),
        ] {
            assert_eq!(post_splits_webcam(lens, spot, layers), expected);
        }
        assert!(RENDER_SCALES.windows(2).all(|pair| pair[0] > pair[1]));
        assert!(
            RENDER_SCALES
                .iter()
                .all(|scale| *scale > 0.0 && *scale <= 1.0)
        );
    }
}
