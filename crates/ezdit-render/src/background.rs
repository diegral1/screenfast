//! Background passes: solid, gradients, six animated presets and image/video cover, plus the dual-Kawase blur chain.
use crate::pass;
use crate::targets::OffscreenTarget;
use crate::text::parse_hex_rgb;
use crate::texture::TextureHandle;
use ezdit_scene::Scene;
use ezdit_scene::layout::UvRect;
pub(crate) const MAX_BLUR_DEPTH: f64 = 3.0;
const BLUR_SOURCE: usize = 0;
const BLUR_ALT: usize = 4;
const BLUR_TARGET_COUNT: usize = 5;
pub(crate) fn blur_depth_for(blur: f64) -> f64 {
    if blur.is_nan() || blur <= 0.5 {
        return 0.0;
    }
    blur.clamp(0.0, 100.0) / 100.0 * MAX_BLUR_DEPTH
}
fn finite_or(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlurOutcome {
    InTarget(usize),
    WroteOutput,
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BackgroundUniform {
    from: [f32; 4],
    to: [f32; 4],
    params: [f32; 4],
    uv_rect: [f32; 4],
    yuv: [f32; 4],
    parallax: [f32; 4],
}
pub(crate) struct BackgroundDraw<'a>(
    pub(crate) &'a Scene,
    pub(crate) Option<&'a TextureHandle>,
    pub(crate) &'a wgpu::TextureView,
    pub(crate) wgpu::LoadOp<wgpu::Color>,
);
pub(crate) struct BackgroundPass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    blank: wgpu::TextureView,
    cached: Option<(u64, wgpu::BindGroup)>,
}
impl BackgroundPass {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = pass::layout_ustn(device, "ezdit-background-layout", 3);
        Self {
            pipeline: {
                let body = include_str!("shaders/background.wgsl");
                let (head, tail) = body.split_once("//@@FRAG@@").unwrap_or((body, ""));
                let module = pass::shader_module(
                    device,
                    "ezdit-background-pipeline",
                    &format!("{}{}{}{}", pass::VS_FLIP, head, pass::NV12_SAMPLE, tail),
                );
                pass::pipe(device, "ezdit-background-pipeline", &module, &layout, None)
            },
            layout,
            uniform: pass::uniform_buffer(
                device,
                "ezdit-background-uniform",
                &BackgroundUniform {
                    from: [0.0; 4],
                    to: [0.0; 4],
                    params: [0.0; 4],
                    uv_rect: [0.0, 0.0, 1.0, 1.0],
                    yuv: [0.0; 4],
                    parallax: [0.0, 0.0, 1.0, 0.0],
                },
            ),
            sampler: pass::clamp_sampler(device, "ezdit-background-sampler"),
            blank: pass::blank_texture(
                device,
                "ezdit-background-blank",
                wgpu::TextureFormat::Rgba8Unorm,
            ),
            cached: None,
        }
    }
    pub(crate) fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        draw: BackgroundDraw<'_>,
    ) {
        let BackgroundDraw(scene, texture, target, load) = draw;
        let c = |v: f64| v as f32;
        let background = &scene.background;
        let media = texture.filter(|_| {
            matches!(
                background.kind,
                ezdit_model::BackgroundType::Image | ezdit_model::BackgroundType::Video
            )
        });
        let kind = if media.is_some() {
            2.0
        } else if background.kind == ezdit_model::BackgroundType::Color {
            0.0
        } else {
            1.0
        };
        let from = parse_hex_rgb(&background.from);
        let to = parse_hex_rgb(&background.to);
        let uv = media.map_or(
            UvRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            |entry| {
                ezdit_scene::layout::fit_cover_uv(
                    f64::from(entry.width),
                    f64::from(entry.height),
                    f64::from(scene.width),
                    f64::from(scene.height),
                    None,
                )
            },
        );
        let uniform = BackgroundUniform {
            from: [from[0], from[1], from[2], kind],
            to: [to[0], to[1], to[2], 0.0],
            params: [
                c(background.angle),
                c(scene.time),
                background.preset as f32,
                if background.radial { 1.0 } else { 0.0 },
            ],
            uv_rect: [c(uv.x), c(uv.y), c(uv.width), c(uv.height)],
            yuv: [
                if media.is_some_and(|entry| entry.nv12.is_some()) {
                    1.0
                } else {
                    0.0
                },
                0.0,
                0.0,
                0.0,
            ],
            parallax: [
                c(finite_or(background.parallax_x, 0.0)),
                c(finite_or(background.parallax_y, 0.0)),
                c(finite_or(background.parallax_scale, 1.0).max(0.05)),
                c(background.blur_boost.clamp(0.0, 1.0)),
            ],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        let (view, y_view, uv_view) = match media.and_then(|entry| entry.nv12.as_ref()) {
            Some(planes) => (&self.blank, &planes.y, &planes.uv),
            None => (
                media.map_or(&self.blank, |entry| &entry.view),
                &self.blank,
                &self.blank,
            ),
        };
        let key = media.map_or(0, |entry| entry.id);
        if self
            .cached
            .as_ref()
            .is_none_or(|(cached, _)| *cached != key)
        {
            self.cached = Some((
                key,
                pass::ustn_group(
                    device,
                    "ezdit-background-bind-group",
                    &self.layout,
                    &self.uniform,
                    &self.sampler,
                    &[view, y_view, uv_view],
                ),
            ));
        }
        if let Some((_, group)) = self.cached.as_ref() {
            pass::draw_quad(
                encoder,
                "ezdit-background-pass",
                target,
                load,
                &self.pipeline,
                group,
            );
        }
    }
}
pub(crate) struct BlurChain {
    downsample: wgpu::RenderPipeline,
    upsample: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    blend_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms_down: Vec<wgpu::Buffer>,
    uniforms_up: Vec<wgpu::Buffer>,
    uniform_blend: wgpu::Buffer,
    down_groups: Vec<Option<wgpu::BindGroup>>,
    up_groups: Vec<Option<wgpu::BindGroup>>,
    blend_groups: [Option<wgpu::BindGroup>; 2],
}
struct StepCtx<'a> {
    queue: &'a wgpu::Queue,
    encoder: &'a mut wgpu::CommandEncoder,
    down: bool,
    from: usize,
}
impl BlurChain {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = pass::layout_ust(device, "ezdit-blur-layout");
        let blend_layout = pass::layout_ustn(device, "ezdit-blur-blend-layout", 2);
        let depth = MAX_BLUR_DEPTH as usize;
        let make_uniforms = |prefix: &str| -> Vec<wgpu::Buffer> {
            (0..depth)
                .map(|level| {
                    pass::uniform_buffer(device, &format!("{prefix}-{level}"), &[0.0f32; 4])
                })
                .collect()
        };
        Self {
            downsample: pass::pipe_vs_entry(
                device,
                "ezdit-blur-downsample",
                include_str!("shaders/blur.wgsl"),
                pass::VS_NOFLIP,
                &layout,
                "fs_downsample",
            ),
            upsample: pass::pipe_vs_entry(
                device,
                "ezdit-blur-upsample",
                include_str!("shaders/blur.wgsl"),
                pass::VS_NOFLIP,
                &layout,
                "fs_upsample",
            ),
            blend: pass::pipe_vs_entry(
                device,
                "ezdit-blur-blend",
                include_str!("shaders/blur.wgsl"),
                pass::VS_FLIP,
                &blend_layout,
                "fs_blend",
            ),
            layout,
            blend_layout,
            sampler: pass::clamp_sampler(device, "ezdit-blur-sampler"),
            uniforms_down: make_uniforms("ezdit-blur-uniform-down"),
            uniforms_up: make_uniforms("ezdit-blur-uniform-up"),
            uniform_blend: pass::uniform_buffer(device, "ezdit-blur-uniform-blend", &[0.0f32; 4]),
            down_groups: vec![None; depth],
            up_groups: vec![None; depth],
            blend_groups: [None, None],
        }
    }
    pub(crate) fn invalidate(&mut self) {
        self.down_groups.fill(None);
        self.up_groups.fill(None);
        self.blend_groups = [None, None];
    }
    pub(crate) fn run(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        targets: &[OffscreenTarget],
        blur: f64,
        output: &wgpu::TextureView,
    ) -> BlurOutcome {
        let depth = blur_depth_for(blur);
        if depth <= 0.0 || targets.len() < BLUR_TARGET_COUNT {
            return BlurOutcome::InTarget(BLUR_SOURCE);
        }
        let floor = depth.floor() as usize;
        let frac = (depth - floor as f64) as f32;
        if frac < 1e-6 {
            self.pyramid(device, queue, encoder, targets, floor, BLUR_SOURCE);
            return BlurOutcome::InTarget(BLUR_SOURCE);
        }
        if floor == 0 {
            self.pyramid(device, queue, encoder, targets, 1, BLUR_ALT);
            self.blend(device, queue, encoder, targets, 0, frac, output);
            return BlurOutcome::WroteOutput;
        }
        self.pyramid(device, queue, encoder, targets, floor, BLUR_ALT);
        self.pyramid(device, queue, encoder, targets, floor + 1, BLUR_SOURCE);
        self.blend(device, queue, encoder, targets, 1, frac, output);
        BlurOutcome::WroteOutput
    }
    fn pyramid(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        targets: &[OffscreenTarget],
        depth: usize,
        out: usize,
    ) {
        let mut run_step = |from: usize, to: usize, down: bool| {
            let (Some(source), Some(target)) = (targets.get(from), targets.get(to)) else {
                return false;
            };
            let ctx = StepCtx {
                queue,
                encoder: &mut *encoder,
                down,
                from,
            };
            self.step(device, source, target, ctx);
            true
        };
        for from in 0..depth {
            if !run_step(from, from + 1, true) {
                return;
            }
        }
        for from in (2..=depth).rev() {
            if !run_step(from, from - 1, false) {
                return;
            }
        }
        if depth > 0 {
            run_step(1, out, false);
        }
    }
    fn step(
        &mut self,
        device: &wgpu::Device,
        source: &OffscreenTarget,
        target: &OffscreenTarget,
        ctx: StepCtx<'_>,
    ) {
        let (queue, encoder, down, from) = (ctx.queue, ctx.encoder, ctx.down, ctx.from);
        let level = if down { from } else { from - 1 };
        let buffers = if down {
            &self.uniforms_down
        } else {
            &self.uniforms_up
        };
        if let Some(buffer) = buffers.get(level) {
            queue.write_buffer(buffer, 0, bytemuck::bytes_of(&texel_uniform(source)));
        }
        if let Some(group) = self.pyramid_group(device, down, level, &source.view) {
            let pipeline = if down {
                &self.downsample
            } else {
                &self.upsample
            };
            Self::draw(encoder, &target.view, pipeline, &group);
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn blend(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        targets: &[OffscreenTarget],
        variant: usize,
        frac: f32,
        output: &wgpu::TextureView,
    ) {
        let (Some(first), Some(second)) = (
            targets.get(if variant == 0 { BLUR_SOURCE } else { BLUR_ALT }),
            targets.get(if variant == 0 { BLUR_ALT } else { BLUR_SOURCE }),
        ) else {
            return;
        };
        queue.write_buffer(
            &self.uniform_blend,
            0,
            bytemuck::bytes_of(&[0.0, 0.0, frac.clamp(0.0, 1.0), 0.0]),
        );
        if self.blend_groups.get(variant).is_none_or(Option::is_none) {
            let group = pass::ustn_group(
                device,
                "ezdit-blur-blend-group",
                &self.blend_layout,
                &self.uniform_blend,
                &self.sampler,
                &[&first.view, &second.view],
            );
            if let Some(slot) = self.blend_groups.get_mut(variant) {
                *slot = Some(group);
            }
        }
        if let Some(Some(group)) = self.blend_groups.get(variant) {
            Self::draw(encoder, output, &self.blend, group);
        }
    }
    fn pyramid_group(
        &mut self,
        device: &wgpu::Device,
        down: bool,
        from: usize,
        view: &wgpu::TextureView,
    ) -> Option<wgpu::BindGroup> {
        let (groups, uniforms, label) = if down {
            (
                &mut self.down_groups,
                &self.uniforms_down,
                "ezdit-blur-group-down",
            )
        } else {
            (
                &mut self.up_groups,
                &self.uniforms_up,
                "ezdit-blur-group-up",
            )
        };
        if groups.get(from).is_none_or(Option::is_none) {
            let group = pass::ust_group(
                device,
                label,
                &self.layout,
                uniforms.get(from)?,
                &self.sampler,
                view,
            );
            *groups.get_mut(from)? = Some(group);
        }
        groups.get(from).and_then(Option::as_ref).cloned()
    }
    fn draw(
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        pipeline: &wgpu::RenderPipeline,
        group: &wgpu::BindGroup,
    ) {
        pass::draw_quad(
            encoder,
            "ezdit-blur-pass",
            view,
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            pipeline,
            group,
        );
    }
}
fn texel_uniform(source: &OffscreenTarget) -> [f32; 4] {
    [
        1.0 / source.width.max(1) as f32,
        1.0 / source.height.max(1) as f32,
        0.0,
        0.0,
    ]
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blur_depth_is_continuous_and_colours_parse_like_css() {
        for (blur, expected) in [(0.0, 0.0), (100.0, MAX_BLUR_DEPTH), (500.0, MAX_BLUR_DEPTH)] {
            assert_eq!(blur_depth_for(blur), expected);
        }
        assert_eq!(blur_depth_for(f64::NAN), 0.0);
        assert!((blur_depth_for(10.0) - 0.3).abs() < 1e-12);
        assert!((blur_depth_for(50.0) - 1.5).abs() < 1e-12);
        assert!((1..=100).all(|b| blur_depth_for(f64::from(b)) > blur_depth_for(f64::from(b - 1))));
        for (hex, expected) in [
            ("#ff0000", [1.0, 0.0, 0.0]),
            ("#0f0", [0.0, 1.0, 0.0]),
            ("#fff", [1.0, 1.0, 1.0]),
            ("zzz", [0.0, 0.0, 0.0]),
        ] {
            assert_eq!(parse_hex_rgb(hex), expected);
        }
    }
}
