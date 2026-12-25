//! Layer pass: one draw call per visible clip through the SDF shader.
use crate::pass;
use crate::text::parse_hex_rgb;
use crate::texture::{MatteHandle, TextureHandle};
use ezdit_core::Viewport;
use ezdit_model::CropRect;
use ezdit_scene::SceneLayer;
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct LayerUniform {
    rect: [f32; 4],
    resolution: [f32; 4],
    settings: [f32; 4],
    shadow: [f32; 4],
    uv_rect: [f32; 4],
    frame: [f32; 4],
    frame_color: [f32; 4],
    mask_a: [f32; 4],
    mask_b: [f32; 4],
    border_color: [f32; 4],
    matte: [f32; 4],
    yuv: [f32; 4],
    background_blur: [f32; 4],
    tilt: [f32; 4],
}
struct CachedBind {
    texture: u64,
    matte: u64,
    group: wgpu::BindGroup,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LayerFilter {
    #[default]
    All,
    NonWebcam,
    Webcam,
}
impl LayerFilter {
    fn matches(self, layer: &SceneLayer) -> bool {
        match self {
            Self::All => true,
            Self::NonWebcam => !layer.is_webcam,
            Self::Webcam => layer.is_webcam,
        }
    }
}
pub(crate) struct LayerDraw<'a>(
    pub(crate) &'a [SceneLayer],
    pub(crate) &'a [Option<TextureHandle>],
    pub(crate) &'a [Option<MatteHandle>],
    pub(crate) LayerFilter,
    pub(crate) Viewport,
    pub(crate) u32,
    pub(crate) u32,
    pub(crate) &'a wgpu::TextureView,
    pub(crate) wgpu::LoadOp<wgpu::Color>,
);
pub(crate) struct LayerPass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    blank_matte: wgpu::TextureView,
    blank_rgba: wgpu::TextureView,
    blank_uv: wgpu::TextureView,
    uniforms: Vec<wgpu::Buffer>,
    bind_groups: Vec<Option<CachedBind>>,
}
impl LayerPass {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = pass::layout_ustn(device, "ezdit-layers-layout", 4);
        let pipeline = {
            let body = include_str!("shaders/layer.wgsl");
            let (head, tail) = body.split_once("//@@FRAG@@").unwrap_or((body, ""));
            let module = pass::shader_module(
                device,
                "ezdit-layers-pipeline",
                &format!("{}{}{}", head, pass::NV12_SAMPLE, tail),
            );
            pass::pipe(
                device,
                "ezdit-layers-pipeline",
                &module,
                &layout,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            )
        };
        let blank =
            |label: &str, format: wgpu::TextureFormat| pass::blank_texture(device, label, format);
        Self {
            pipeline,
            layout,
            sampler: pass::clamp_sampler(device, "ezdit-layers-sampler"),
            blank_matte: blank("ezdit-matte-blank", wgpu::TextureFormat::R8Unorm),
            blank_rgba: blank("ezdit-layer-blank-rgba", wgpu::TextureFormat::Rgba8Unorm),
            blank_uv: blank("ezdit-layer-blank-uv", wgpu::TextureFormat::Rg8Unorm),
            uniforms: Vec::new(),
            bind_groups: Vec::new(),
        }
    }
    pub(crate) fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        call: LayerDraw<'_>,
    ) {
        let LayerDraw(layers, textures, mattes, filter, viewport, width, height, target, load) =
            call;
        let c = |v: f64| v as f32;
        let scale = viewport.scale.max(0.000_1);
        let offset_x = viewport.offset_x;
        let offset_y = viewport.offset_y;
        let mut pass = pass::begin_pass(encoder, "ezdit-layers-pass", target, load);
        pass.set_pipeline(&self.pipeline);
        for (index, layer) in layers.iter().enumerate() {
            if !filter.matches(layer) {
                continue;
            }
            let Some(texture) = textures.get(index).and_then(Option::as_ref) else {
                continue;
            };
            let layer_width = layer.width * scale;
            let layer_height = layer.height * scale;
            if layer_width < 0.5 || layer_height < 0.5 {
                continue;
            }
            let x = offset_x + layer.x * scale;
            let y = offset_y + layer.y * scale;
            let radius = layer.radius * scale;
            let tilt_magnitude = layer.tilt_x.abs() + layer.tilt_y.abs() + layer.tilt_z.abs() * 0.5;
            let tilt_depth = if layer.perspective > 0.0 {
                (tilt_magnitude * 3.0).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let depth_shadow = tilt_depth.max(layer.shadow_lift.clamp(0.0, 1.0));
            let shadow_opacity = (layer.shadow_opacity + 0.35 * depth_shadow).min(0.95);
            let shadow_blur = layer.shadow_blur * scale * (1.0 + 0.8 * depth_shadow);
            let shadow_offset = layer.shadow_offset_y * scale * (1.0 + 0.6 * depth_shadow);
            let shadow_offset_x = layer.shadow_offset_x * scale * (1.0 + 0.5 * depth_shadow);
            let shadow_pad = if shadow_opacity > 0.0 {
                shadow_blur.abs() * 2.0 + shadow_offset.abs() + shadow_offset_x.abs() + 2.0
            } else {
                0.0
            };
            let frame_pad = if layer.frame > 0 {
                layer.frame_pad * scale
            } else {
                0.0
            };
            let expand = shadow_pad.max(frame_pad) + 1.0;
            let mask_radius = layer.mask_radius * scale;
            let mask_feather = (layer.mask_feather * scale).max(0.75);
            let border_width = layer.border_width * scale;
            let crop = CropRect {
                x: layer.crop_x,
                y: layer.crop_y,
                width: layer.crop_width,
                height: layer.crop_height,
            };
            let uv = ezdit_scene::layout::fit_cover_uv(
                f64::from(texture.width),
                f64::from(texture.height),
                layer.width,
                layer.height,
                Some(&crop),
            );
            let frame_color = parse_hex_rgb(&layer.frame_color);
            let border_color = parse_hex_rgb(&layer.border_color);
            let matte = mattes.get(index).and_then(Option::as_ref);
            let uniform = LayerUniform {
                rect: [c(x), c(y), c(layer_width), c(layer_height)],
                resolution: [width as f32, height as f32, 0.0, 0.0],
                settings: [c(layer.rotation), c(expand), c(radius), c(layer.opacity)],
                shadow: [
                    c(shadow_opacity),
                    c(shadow_blur.max(0.001)),
                    c(shadow_offset),
                    c(shadow_offset_x),
                ],
                uv_rect: [c(uv.x), c(uv.y), c(uv.width), c(uv.height)],
                frame: [f32::from(layer.frame), c(frame_pad), 0.0, 0.0],
                frame_color: [frame_color[0], frame_color[1], frame_color[2], 1.0],
                mask_a: [
                    f32::from(layer.mask_kind),
                    f32::from(layer.mask_next_kind),
                    c(layer.mask_morph),
                    c(mask_radius),
                ],
                mask_b: [c(mask_feather), c(border_width), 0.0, 0.0],
                border_color: [border_color[0], border_color[1], border_color[2], 1.0],
                matte: [
                    if matte.is_some() { 1.0 } else { 0.0 },
                    c(layer.matte_softness),
                    c(layer_width),
                    c(layer_height),
                ],
                yuv: [
                    if texture.nv12.is_some() { 1.0 } else { 0.0 },
                    0.0,
                    0.0,
                    0.0,
                ],
                background_blur: [
                    if matte.is_some() && layer.background_blur {
                        1.0
                    } else {
                        0.0
                    },
                    c(layer.background_blur_strength.clamp(0.0, 1.0)),
                    0.0,
                    0.0,
                ],
                tilt: [
                    c(layer.tilt_x),
                    c(layer.tilt_y),
                    c(layer.perspective * scale),
                    c(layer.tilt_z),
                ],
            };
            while self.uniforms.len() <= index {
                self.uniforms.push(pass::uniform_buffer(
                    device,
                    "ezdit-layer-uniform",
                    &LayerUniform::default(),
                ));
                self.bind_groups.push(None);
            }
            let Some(buffer) = self.uniforms.get(index) else {
                continue;
            };
            queue.write_buffer(buffer, 0, bytemuck::bytes_of(&uniform));
            let matte_view = matte.map_or(&self.blank_matte, |entry| &entry.view);
            let (color_view, y_view, uv_view) = match texture.nv12.as_ref() {
                Some(planes) => (&self.blank_rgba, &planes.y, &planes.uv),
                None => (&texture.view, &self.blank_matte, &self.blank_uv),
            };
            let texture_key = texture.id;
            let matte_key = matte.map_or(0, |entry| entry.id);
            let needs_rebuild = match self.bind_groups.get(index) {
                Some(Some(cached)) => cached.texture != texture_key || cached.matte != matte_key,
                _ => true,
            };
            if needs_rebuild {
                let group = pass::ustn_group(
                    device,
                    "ezdit-layer-bind-group",
                    &self.layout,
                    buffer,
                    &self.sampler,
                    &[color_view, matte_view, y_view, uv_view],
                );
                if let Some(slot) = self.bind_groups.get_mut(index) {
                    *slot = Some(CachedBind {
                        texture: texture_key,
                        matte: matte_key,
                        group,
                    });
                }
            }
            if let Some(Some(cached)) = self.bind_groups.get(index) {
                pass.set_bind_group(0, &cached.group, &[]);
                pass.draw(0..4, 0..1);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layer_filter_partitions_webcam_layers() {
        let webcam = SceneLayer {
            is_webcam: true,
            ..Default::default()
        };
        let screen = SceneLayer::default();
        for (filter, layer, expected) in [
            (LayerFilter::All, &webcam, true),
            (LayerFilter::All, &screen, true),
            (LayerFilter::NonWebcam, &screen, true),
            (LayerFilter::NonWebcam, &webcam, false),
            (LayerFilter::Webcam, &webcam, true),
            (LayerFilter::Webcam, &screen, false),
        ] {
            assert_eq!(filter.matches(layer), expected);
        }
    }
}
