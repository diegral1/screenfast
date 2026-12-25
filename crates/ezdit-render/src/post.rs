//! Post pass: camera motion blur, zoom spotlight and Lens warp over the composited scene.
use crate::pass;
use ezdit_scene::math::MotionBlurSample;
use ezdit_scene::{SceneLens, SceneSpotlight};
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct PostUniform {
    velocity: [f32; 4],
    spotlight: [f32; 4],
    meta: [f32; 4],
    lens: [f32; 4],
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
/// Resolved post-pass parameters for one frame.
pub struct PostParams {
    pub(crate) velocity_u: f32,
    pub(crate) velocity_v: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) spotlight_x: f32,
    pub(crate) spotlight_y: f32,
    pub(crate) spotlight_radius: f32,
    pub(crate) spotlight_feather: f32,
    pub(crate) spotlight_dim: f32,
    pub(crate) spotlight_enabled: bool,
    pub(crate) lens_distortion: f32,
    pub(crate) lens_vignette: f32,
    pub(crate) lens_x: f32,
    pub(crate) lens_y: f32,
}
impl PostParams {
    /// Writes the motion-blur part of the frame.
    pub fn write_motion_blur(&mut self, sample: &MotionBlurSample, width: u32, height: u32) {
        self.velocity_u = sample.u as f32;
        self.velocity_v = sample.v as f32;
        self.width = width as f32;
        self.height = height as f32;
    }
    /// Writes the spotlight from scene geometry; mirrors `compositor.ts` gating.
    pub fn write_spotlight(
        &mut self,
        spotlight: &SceneSpotlight,
        offset_x: f64,
        offset_y: f64,
        scale: f64,
    ) {
        let radius = spotlight.radius * scale;
        self.spotlight_x = (offset_x + spotlight.center_x * scale) as f32;
        self.spotlight_y = (offset_y + spotlight.center_y * scale) as f32;
        self.spotlight_radius = radius as f32;
        self.spotlight_feather = (spotlight.feather * scale) as f32;
        self.spotlight_dim = spotlight.dim.clamp(0.0, 1.0) as f32;
        self.spotlight_enabled = spotlight.enabled && spotlight.dim > 0.001 && radius > 0.5;
    }
    /// Writes the optical lens; non-finite channels collapse to inactive.
    pub fn write_lens(&mut self, lens: &SceneLens, offset_x: f64, offset_y: f64, scale: f64) {
        let finite = |v: f64, lo: f64, hi: f64| if v.is_finite() { v.clamp(lo, hi) } else { 0.0 };
        self.lens_distortion = finite(lens.distortion, 0.0, 0.5) as f32;
        self.lens_vignette = finite(lens.vignette, 0.0, 1.0) as f32;
        self.lens_x = (offset_x + lens.center_x * scale) as f32;
        self.lens_y = (offset_y + lens.center_y * scale) as f32;
    }
    pub(crate) fn lens_active(&self) -> bool {
        self.lens_distortion.abs() > 0.001 || self.lens_vignette > 0.001
    }
    fn uniform(&self) -> PostUniform {
        PostUniform {
            velocity: [self.velocity_u, self.velocity_v, self.width, self.height],
            spotlight: [
                self.spotlight_x,
                self.spotlight_y,
                self.spotlight_radius,
                self.spotlight_feather,
            ],
            meta: [
                self.spotlight_dim,
                if self.spotlight_enabled { 1.0 } else { 0.0 },
                0.0,
                0.0,
            ],
            lens: [
                self.lens_distortion,
                self.lens_vignette,
                self.lens_x,
                self.lens_y,
            ],
        }
    }
}
pub(crate) struct PostCall<'a>(
    pub(crate) &'a wgpu::TextureView,
    pub(crate) &'a wgpu::TextureView,
    pub(crate) &'a PostParams,
);
pub(crate) struct PostPass {
    quad: pass::QuadPass,
}
impl PostPass {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        Self {
            quad: pass::QuadPass::new(
                device,
                "ezdit-post",
                &pass::module_with_vs(
                    device,
                    "ezdit-post",
                    include_str!("shaders/post.wgsl"),
                    pass::VS_FLIP,
                ),
                pass::layout_ust(device, "ezdit-post-layout"),
                None,
                std::mem::size_of::<PostUniform>(),
            ),
        }
    }
    pub(crate) fn invalidate(&mut self) {
        self.quad.invalidate();
    }
    pub(crate) fn draw(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        call: PostCall<'_>,
    ) {
        let PostCall(source, target, params) = call;
        let uniform = params.uniform();
        self.quad.draw(
            queue,
            encoder,
            target,
            wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            source,
            bytemuck::bytes_of(&uniform),
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn spotlight(dim: f64) -> SceneSpotlight {
        SceneSpotlight {
            enabled: true,
            center_x: 960.0,
            center_y: 540.0,
            radius: 216.0,
            feather: 54.0,
            dim,
        }
    }
    #[test]
    fn spotlight_lens_and_motion_blur_write_their_uniforms() {
        let mut params = PostParams::default();
        params.write_spotlight(&spotlight(0.6), 0.0, 0.0, 1.0);
        assert!(params.spotlight_enabled);
        assert!(
            (params.spotlight_x - 960.0).abs() < 1e-3
                && (params.spotlight_radius - 216.0).abs() < 1e-3
        );
        params.write_spotlight(&spotlight(0.0), 0.0, 0.0, 1.0);
        assert!(!params.spotlight_enabled);
        assert!(!params.lens_active());
        let lens = SceneLens {
            distortion: 0.22,
            vignette: 0.55,
            center_x: 960.0,
            center_y: 540.0,
        };
        params.write_lens(&lens, 10.0, 20.0, 0.5);
        assert!(params.lens_active());
        assert!(
            (params.lens_distortion - 0.22).abs() < 1e-6
                && (params.lens_vignette - 0.55).abs() < 1e-6
        );
        assert!((params.lens_x - 490.0).abs() < 1e-3 && (params.lens_y - 290.0).abs() < 1e-3);
        let uniform = params.uniform();
        assert!((uniform.lens[0] - 0.22).abs() < 1e-6 && (uniform.lens[1] - 0.55).abs() < 1e-6);
        params.write_lens(
            &SceneLens {
                distortion: f64::NAN,
                vignette: f64::INFINITY,
                center_x: 0.0,
                center_y: 0.0,
            },
            0.0,
            0.0,
            1.0,
        );
        assert!(
            !params.lens_active() && params.lens_distortion == 0.0 && params.lens_vignette == 0.0
        );
        params.write_motion_blur(
            &MotionBlurSample {
                u: 0.01,
                v: -0.02,
                strength: 0.5,
            },
            640,
            360,
        );
        assert!((params.velocity_u - 0.01).abs() < 1e-6 && (params.velocity_v + 0.02).abs() < 1e-6);
        assert_eq!(params.width, 640.0);
    }
}
