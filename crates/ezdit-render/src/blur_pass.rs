//! Localised redaction blur: one AABB capture, separable Gaussian, rounded composite.
use crate::RenderError;
use crate::pass;
use crate::targets::OffscreenTarget;
use ezdit_scene::{BlurBounds, BlurSample, write_blur_bounds};
pub(crate) const TARGET_SIZE: u32 = 512;
const MAX_SIGMA_FRACTION: f64 = 0.18;
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct CaptureUniform {
    uv_rect: [f32; 4],
}
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct BlurUniform {
    step: [f32; 4],
    scale: [f32; 4],
}
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct CompositeUniform {
    aabb: [f32; 4],
    scale: [f32; 4],
    block: [f32; 4],
    block2: [f32; 4],
    resolution: [f32; 4],
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
/// Resolved geometry for one redaction block in device pixels.
pub struct BlurDraw {
    pub(crate) bounds: BlurBounds,
    pub(crate) clip: BlurBounds,
    pub(crate) center_x: f64,
    pub(crate) center_y: f64,
    pub(crate) half_width: f64,
    pub(crate) half_height: f64,
    pub(crate) rotation: f64,
    pub(crate) feather: f64,
    pub(crate) radius: f64,
    pub(crate) strength: f64,
    pub(crate) opacity: f64,
    pub(crate) target_width: f64,
    pub(crate) target_height: f64,
    pub(crate) step_x: f64,
    pub(crate) step_y: f64,
    pub(crate) uv_scale: [f64; 2],
    pub(crate) uv_max: [f64; 2],
}
impl BlurDraw {
    /// Resolves one blur sample into device-pixel geometry; `false` when clipped away.
    pub fn write(
        &mut self,
        sample: &BlurSample,
        offset_x: f64,
        offset_y: f64,
        scale: f64,
        width: u32,
        height: u32,
    ) -> bool {
        *self = Self::default();
        if width < 2 || height < 2 {
            return false;
        }
        let half_width = sample.half_width * scale;
        let half_height = sample.half_height * scale;
        let feather = sample.feather * scale;
        let radius = sample.radius * scale;
        if half_width < 1.0 || half_height < 1.0 {
            return false;
        }
        let center_x = offset_x + sample.center_x * scale;
        let center_y = offset_y + sample.center_y * scale;
        let mut bounds = BlurBounds::default();
        write_blur_bounds(
            &mut bounds,
            center_x,
            center_y,
            half_width,
            half_height,
            sample.rotation,
            feather + 2.0,
        );
        if bounds.width < 1.0 || bounds.height < 1.0 {
            return false;
        }
        let clip = BlurBounds {
            x: bounds.x.max(0.0),
            y: bounds.y.max(0.0),
            width: f64::from(width).min(bounds.x + bounds.width) - bounds.x.max(0.0),
            height: f64::from(height).min(bounds.y + bounds.height) - bounds.y.max(0.0),
        };
        if clip.width < 2.0 || clip.height < 2.0 {
            return false;
        }
        let short_side = half_width.min(half_height) * 2.0;
        let sigma = (sample.strength * short_side * MAX_SIGMA_FRACTION).max(0.6);
        let downscale = (sigma / 2.5).max(1.0);
        let target_width = (bounds.width / downscale)
            .ceil()
            .clamp(8.0, f64::from(TARGET_SIZE));
        let target_height = (bounds.height / downscale)
            .ceil()
            .clamp(8.0, f64::from(TARGET_SIZE));
        let uv_scale = [
            target_width / f64::from(TARGET_SIZE),
            target_height / f64::from(TARGET_SIZE),
        ];
        let uv_max = [
            (target_width - 0.5) / f64::from(TARGET_SIZE),
            (target_height - 0.5) / f64::from(TARGET_SIZE),
        ];
        let scale_x = bounds.width / target_width;
        let scale_y = bounds.height / target_height;
        let step_x =
            (target_width / 6.0).min((sigma / scale_x / 2.0).max(0.5)) / f64::from(TARGET_SIZE);
        let step_y =
            (target_height / 6.0).min((sigma / scale_y / 2.0).max(0.5)) / f64::from(TARGET_SIZE);
        *self = Self {
            bounds,
            clip,
            center_x,
            center_y,
            half_width,
            half_height,
            rotation: sample.rotation,
            feather,
            radius: radius.min(half_width.min(half_height)),
            strength: sample.strength,
            opacity: sample.opacity,
            target_width,
            target_height,
            step_x,
            step_y,
            uv_scale,
            uv_max,
        };
        true
    }
}
pub(crate) struct BlurCall<'a>(
    pub(crate) &'a wgpu::TextureView,
    pub(crate) &'a wgpu::TextureView,
    pub(crate) u32,
    pub(crate) u32,
    pub(crate) wgpu::LoadOp<wgpu::Color>,
);
pub(crate) struct BlurPass {
    capture_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    capture_uniform: wgpu::Buffer,
    blur_uniform_h: wgpu::Buffer,
    blur_uniform_v: wgpu::Buffer,
    composite_uniform: wgpu::Buffer,
    scratch_a: OffscreenTarget,
    scratch_b: OffscreenTarget,
    blur_group_h: wgpu::BindGroup,
    blur_group_v: wgpu::BindGroup,
    composite_group: wgpu::BindGroup,
    capture_cached: Option<(u64, wgpu::BindGroup)>,
    draw: BlurDraw,
}
impl BlurPass {
    pub(crate) fn new(device: &wgpu::Device) -> Result<Self, RenderError> {
        let sampler = pass::clamp_sampler(device, "ezdit-blur-sampler");
        let layout = pass::layout_ust(device, "ezdit-blur-layout");
        let premult = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let capture_pipeline = pass::pipe_vs(
            device,
            "ezdit-blur-capture",
            include_str!("shaders/blur_capture.wgsl"),
            pass::VS_FLIP,
            &layout,
            premult,
        );
        let blur_pipeline = pass::pipe_vs(
            device,
            "ezdit-blur-separable",
            include_str!("shaders/blur_separable.wgsl"),
            pass::VS_FLIP,
            &layout,
            premult,
        );
        let composite_pipeline = pass::pipe_vs(
            device,
            "ezdit-blur-composite",
            include_str!("shaders/blur_composite.wgsl"),
            pass::VS_POS,
            &layout,
            premult,
        );
        let capture_uniform = pass::uniform_buffer(
            device,
            "ezdit-blur-capture-uniform",
            &CaptureUniform::default(),
        );
        let blur_uniform_h =
            pass::uniform_buffer(device, "ezdit-blur-uniform-h", &BlurUniform::default());
        let blur_uniform_v =
            pass::uniform_buffer(device, "ezdit-blur-uniform-v", &BlurUniform::default());
        let composite_uniform = pass::uniform_buffer(
            device,
            "ezdit-blur-composite-uniform",
            &CompositeUniform::default(),
        );
        let new_scratch = || {
            OffscreenTarget::new(
                device,
                TARGET_SIZE,
                TARGET_SIZE,
                wgpu::TextureFormat::Rgba8Unorm,
            )
        };
        let scratch_a = new_scratch()?;
        let scratch_b = new_scratch()?;
        let make_group = |label: &str, uniform: &wgpu::Buffer, view: &wgpu::TextureView| {
            pass::ust_group(device, label, &layout, uniform, &sampler, view)
        };
        let blur_group_h = make_group("ezdit-blur-group-h", &blur_uniform_h, &scratch_a.view);
        let blur_group_v = make_group("ezdit-blur-group-v", &blur_uniform_v, &scratch_b.view);
        let composite_group = make_group(
            "ezdit-blur-composite-group",
            &composite_uniform,
            &scratch_a.view,
        );
        Ok(Self {
            capture_pipeline,
            blur_pipeline,
            composite_pipeline,
            layout,
            sampler,
            capture_uniform,
            blur_uniform_h,
            blur_uniform_v,
            composite_uniform,
            scratch_a,
            scratch_b,
            blur_group_h,
            blur_group_v,
            composite_group,
            capture_cached: None,
            draw: BlurDraw::default(),
        })
    }
    pub(crate) fn invalidate(&mut self) {
        self.capture_cached = None;
    }
    pub(crate) fn prepare(
        &mut self,
        sample: &BlurSample,
        offset_x: f64,
        offset_y: f64,
        scale: f64,
        width: u32,
        height: u32,
    ) -> bool {
        sample.active
            && sample.opacity > 0.001
            && self
                .draw
                .write(sample, offset_x, offset_y, scale, width, height)
    }
    pub(crate) fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        call: BlurCall<'_>,
    ) {
        let BlurCall(source, target, width, height, load) = call;
        let c = |v: f64| v as f32;
        let draw = self.draw;
        let capture = CaptureUniform {
            uv_rect: [
                c(draw.bounds.x / f64::from(width)),
                c(draw.bounds.y / f64::from(height)),
                c(draw.bounds.width / f64::from(width)),
                c(draw.bounds.height / f64::from(height)),
            ],
        };
        let scale4 = [
            c(draw.uv_scale[0]),
            c(draw.uv_scale[1]),
            c(draw.uv_max[0]),
            c(draw.uv_max[1]),
        ];
        let blur_h = BlurUniform {
            step: [c(draw.step_x), 0.0, 0.0, 0.0],
            scale: scale4,
        };
        let blur_v = BlurUniform {
            step: [0.0, c(draw.step_y), 0.0, 0.0],
            scale: scale4,
        };
        let composite = CompositeUniform {
            aabb: [
                c(draw.bounds.x),
                c(draw.bounds.y),
                c(draw.bounds.width),
                c(draw.bounds.height),
            ],
            scale: scale4,
            block: [
                c(draw.center_x),
                c(draw.center_y),
                c(draw.half_width),
                c(draw.half_height),
            ],
            block2: [
                c(draw.rotation),
                c(draw.feather),
                c(draw.radius),
                c(draw.opacity),
            ],
            resolution: [width as f32, height as f32, 0.0, 0.0],
        };
        queue.write_buffer(&self.capture_uniform, 0, bytemuck::bytes_of(&capture));
        queue.write_buffer(&self.blur_uniform_h, 0, bytemuck::bytes_of(&blur_h));
        queue.write_buffer(&self.blur_uniform_v, 0, bytemuck::bytes_of(&blur_v));
        queue.write_buffer(&self.composite_uniform, 0, bytemuck::bytes_of(&composite));
        let key = source as *const wgpu::TextureView as u64;
        let Some(capture_group) = pass::cached_ust(
            &mut self.capture_cached,
            key,
            device,
            "ezdit-blur-capture-group",
            (&self.layout, &self.capture_uniform, &self.sampler),
            source,
        ) else {
            return;
        };
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        let run = |encoder: &mut wgpu::CommandEncoder,
                   label: &str,
                   target: &wgpu::TextureView,
                   pipeline: &wgpu::RenderPipeline,
                   group: &wgpu::BindGroup| {
            let mut pass = pass::begin_pass(encoder, label, target, clear);
            pass.set_viewport(
                0.0,
                0.0,
                draw.target_width as f32,
                draw.target_height as f32,
                0.0,
                1.0,
            );
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..4, 0..1);
        };
        run(
            encoder,
            "ezdit-blur-capture-pass",
            &self.scratch_a.view,
            &self.capture_pipeline,
            &capture_group,
        );
        run(
            encoder,
            "ezdit-blur-horizontal-pass",
            &self.scratch_b.view,
            &self.blur_pipeline,
            &self.blur_group_h,
        );
        run(
            encoder,
            "ezdit-blur-vertical-pass",
            &self.scratch_a.view,
            &self.blur_pipeline,
            &self.blur_group_v,
        );
        {
            let mut pass = pass::begin_pass(encoder, "ezdit-blur-composite-pass", target, load);
            pass.set_scissor_rect(
                draw.clip.x.max(0.0) as u32,
                draw.clip.y.max(0.0) as u32,
                draw.clip.width.min(f64::from(width)) as u32,
                draw.clip.height.min(f64::from(height)) as u32,
            );
            pass.set_pipeline(&self.composite_pipeline);
            pass.set_bind_group(0, &self.composite_group, &[]);
            pass.draw(0..4, 0..1);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use ezdit_scene::MAX_BLUR_BLOCKS;
    fn sample() -> BlurSample {
        BlurSample {
            active: true,
            opacity: 1.0,
            center_x: 960.0,
            center_y: 540.0,
            half_width: 200.0,
            half_height: 120.0,
            rotation: 0.15,
            radius: 40.0,
            feather: 20.0,
            strength: 0.8,
        }
    }
    #[test]
    fn resolves_geometry_and_rejects_offscreen_or_degenerate_blocks() {
        let mut draw = BlurDraw::default();
        assert!(draw.write(&sample(), 0.0, 0.0, 1.0, 1920, 1080));
        assert!(
            (draw.center_x - 960.0).abs() < 1e-6 && draw.clip.width > 0.0 && draw.uv_scale[0] > 0.0
        );
        assert!(
            (8.0..=512.0).contains(&draw.target_width)
                && (8.0..=512.0).contains(&draw.target_height)
        );
        let mut offscreen = sample();
        offscreen.center_x = -5000.0;
        assert!(!draw.write(&offscreen, 0.0, 0.0, 1.0, 1920, 1080));
        let mut tiny = sample();
        tiny.half_width = 0.1;
        assert!(!draw.write(&tiny, 0.0, 0.0, 1.0, 1920, 1080));
        assert_eq!(MAX_BLUR_BLOCKS, 8);
    }
}
