//! Procedural cursor overlay: SDF styles and a click ripple in one shader.
use crate::pass;
use ezdit_core::{CursorShape, Point, Viewport};
use ezdit_model::CursorStyle;
use ezdit_scene::{RenderCursor, Scene};
pub(crate) const CURSOR_BASE_PX: f64 = 27.0;
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct CursorMetrics {
    pub(crate) size: f64,
    pub(crate) hotspot_x: f64,
    pub(crate) hotspot_y: f64,
    pub(crate) style: f32,
    pub(crate) shape: f32,
}
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        min
    }
}
pub(crate) fn cursor_sprite_metrics(
    style: CursorStyle,
    shape: CursorShape,
    size_multiplier: f64,
    canvas_width: f64,
    canvas_height: f64,
) -> CursorMetrics {
    let short_side = if canvas_width.min(canvas_height) > 0.0 {
        canvas_width.min(canvas_height)
    } else {
        1080.0
    };
    let size = (CURSOR_BASE_PX * (short_side / 1080.0) * clamp(size_multiplier, 0.2, 4.0)).max(6.0);
    let theme = match style {
        CursorStyle::Precise => 0.0,
        CursorStyle::Soft => 1.0,
        CursorStyle::Outline => 2.0,
        CursorStyle::Native => 3.0,
    };
    let shape = if theme == 1.0 {
        3.0
    } else {
        match shape {
            CursorShape::Arrow | CursorShape::Pointer => 0.0,
            CursorShape::Text => 1.0,
            CursorShape::Crosshair => 2.0,
            _ => 3.0,
        }
    };
    let arrow = shape == 0.0;
    CursorMetrics {
        size,
        hotspot_x: if arrow { 0.1 } else { 0.5 },
        hotspot_y: if arrow { 0.06 } else { 0.5 },
        style: theme,
        shape,
    }
}
pub(crate) fn write_cursor_point(
    scene: &Scene,
    viewport: Viewport,
    x: f64,
    y: f64,
    clip_id: Option<&ezdit_core::ClipId>,
) -> Point {
    let (px, py) = ezdit_scene::cursor_scene_point(scene, x, y, clip_id);
    Point::new(
        viewport.offset_x + px * viewport.scale,
        viewport.offset_y + py * viewport.scale,
    )
}
#[derive(Clone, Copy, Debug, Default)]
/// Everything the cursor shader needs for one draw, reusable across frames.
pub struct CursorDrawInput {
    pub(crate) center_x: f64,
    pub(crate) center_y: f64,
    pub(crate) size: f64,
    pub(crate) hotspot_x: f64,
    pub(crate) hotspot_y: f64,
    pub(crate) opacity: f64,
    pub(crate) style: f32,
    pub(crate) shape: f32,
    pub(crate) blur_x: f64,
    pub(crate) blur_y: f64,
    pub(crate) ripple_active: bool,
    pub(crate) ripple_x: f64,
    pub(crate) ripple_y: f64,
    pub(crate) ripple_progress: f64,
    pub(crate) ripple_opacity: f64,
    pub(crate) width: f32,
    pub(crate) height: f32,
}
impl CursorDrawInput {
    /// Fills the input for one frame without allocating.
    pub fn write(
        &mut self,
        scene: &Scene,
        viewport: Viewport,
        cursor: &RenderCursor,
        width: u32,
        height: u32,
    ) {
        let layer = cursor
            .clip_id
            .as_ref()
            .and_then(|id| scene.active_layers().iter().find(|layer| &layer.id == id));
        let style = layer.map_or(cursor.style, |layer| layer.cursor_style);
        let style = if cursor.style == CursorStyle::Precise {
            style
        } else {
            cursor.style
        };
        let multiplier = if cursor.size > 0.0 {
            cursor.size
        } else {
            layer.map_or(2.5, |layer| layer.cursor_size * 2.5)
        };
        let metrics = cursor_sprite_metrics(
            style,
            cursor.shape,
            multiplier,
            f64::from(width),
            f64::from(height),
        );
        let hotspot =
            write_cursor_point(scene, viewport, cursor.x, cursor.y, cursor.clip_id.as_ref());
        let short_side = f64::from(width.min(height));
        let blur_strength = if cursor.blur_active {
            clamp(cursor.blur_strength, 0.0, 1.0)
        } else {
            0.0
        };
        let blur_pixels = clamp(
            cursor.blur_length * short_side * blur_strength,
            0.0,
            short_side * 0.015,
        );
        let angle = if cursor.blur_angle.is_finite() {
            cursor.blur_angle
        } else {
            0.0
        };
        self.width = width as f32;
        self.height = height as f32;
        self.center_x = hotspot.x;
        self.center_y = hotspot.y;
        self.size = metrics.size;
        self.hotspot_x = metrics.hotspot_x;
        self.hotspot_y = metrics.hotspot_y;
        self.opacity = clamp(cursor.opacity, 0.0, 1.0);
        self.style = metrics.style;
        self.shape = metrics.shape;
        self.blur_x = angle.cos() * blur_pixels;
        self.blur_y = angle.sin() * blur_pixels;
        self.ripple_active =
            cursor.ripple_active && cursor.ripple_opacity > 0.001 && cursor.ripple_progress < 1.0;
        self.ripple_opacity = clamp(cursor.ripple_opacity, 0.0, 1.0);
        self.ripple_progress = clamp(cursor.ripple_progress, 0.0, 1.0);
        if self.ripple_active {
            let click = write_cursor_point(
                scene,
                viewport,
                cursor.ripple_x,
                cursor.ripple_y,
                cursor.clip_id.as_ref(),
            );
            self.ripple_x = click.x;
            self.ripple_y = click.y;
        } else {
            self.ripple_x = hotspot.x;
            self.ripple_y = hotspot.y;
        }
    }
    /// Whether the cursor should be drawn at all.
    pub fn visible(&self, scene: &Scene, cursor: &RenderCursor) -> bool {
        cursor.visible && (scene.cursor_enabled || cursor.force) && self.opacity > 0.001
    }
}
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct CursorUniform {
    center: [f32; 4],
    hotspot: [f32; 4],
    params: [f32; 4],
    modes: [f32; 4],
}
fn ring_uniform(input: &CursorDrawInput) -> CursorUniform {
    let size = input.size * 2.2;
    CursorUniform {
        center: [
            input.ripple_x as f32,
            input.ripple_y as f32,
            size as f32,
            size as f32,
        ],
        hotspot: [0.5, 0.5, 0.0, 0.0],
        params: [
            input.width,
            input.height,
            input.ripple_opacity as f32,
            input.ripple_progress as f32,
        ],
        modes: [input.style, input.shape, 1.0, 0.0],
    }
}
fn cursor_uniform(input: &CursorDrawInput) -> CursorUniform {
    CursorUniform {
        center: [
            input.center_x as f32,
            input.center_y as f32,
            input.size as f32,
            input.size as f32,
        ],
        hotspot: [
            input.hotspot_x as f32,
            input.hotspot_y as f32,
            input.blur_x as f32,
            input.blur_y as f32,
        ],
        params: [input.width, input.height, input.opacity as f32, 0.0],
        modes: [input.style, input.shape, 0.0, 0.0],
    }
}
pub(crate) struct CursorCall<'a>(
    pub(crate) &'a CursorDrawInput,
    pub(crate) &'a wgpu::TextureView,
    pub(crate) wgpu::LoadOp<wgpu::Color>,
);
pub(crate) struct CursorPass {
    pipeline: wgpu::RenderPipeline,
    uniforms: [wgpu::Buffer; 2],
    groups: [wgpu::BindGroup; 2],
}
impl CursorPass {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout =
            pass::bind_group_layout(device, "ezdit-cursor-layout", &[pass::uniform_entry(0)]);
        let uniforms = [
            pass::uniform_buffer(device, "ezdit-cursor-uniform", &CursorUniform::default()),
            pass::uniform_buffer(device, "ezdit-cursor-ring", &CursorUniform::default()),
        ];
        let make_group = |buffer: &wgpu::Buffer| {
            pass::uniform_group(device, "ezdit-cursor-bind-group", &layout, buffer)
        };
        Self {
            pipeline: pass::pipe(
                device,
                "ezdit-cursor-pipeline",
                &pass::shader_module(
                    device,
                    "ezdit-cursor-pipeline",
                    include_str!("shaders/cursor.wgsl"),
                ),
                &layout,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
            groups: [make_group(&uniforms[0]), make_group(&uniforms[1])],
            uniforms,
        }
    }
    pub(crate) fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        call: CursorCall<'_>,
    ) {
        let CursorCall(input, target, load) = call;
        if input.ripple_active && input.ripple_opacity > 0.001 {
            queue.write_buffer(
                &self.uniforms[0],
                0,
                bytemuck::bytes_of(&ring_uniform(input)),
            );
        }
        queue.write_buffer(
            &self.uniforms[1],
            0,
            bytemuck::bytes_of(&cursor_uniform(input)),
        );
        let mut pass = pass::begin_pass(encoder, "ezdit-cursor-pass", target, load);
        pass.set_pipeline(&self.pipeline);
        if input.ripple_active && input.ripple_opacity > 0.001 {
            pass.set_bind_group(0, &self.groups[0], &[]);
            pass.draw(0..4, 0..1);
        }
        pass.set_bind_group(0, &self.groups[1], &[]);
        pass.draw(0..4, 0..1);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn test_scene(width: u32, height: u32) -> Scene {
        Scene {
            width,
            height,
            cursor_enabled: true,
            camera: ezdit_scene::Camera::centered(f64::from(width), f64::from(height)),
            ..Scene::default()
        }
    }
    #[test]
    fn sprite_metrics_and_motion_blur_cases() {
        use CursorShape::{Arrow, Crosshair};
        use CursorStyle::{Precise, Soft};
        let cases = [
            (Precise, Arrow, 1.0, 27.0, 0.1, 0.06, 0.0, 0.0),
            (Soft, Crosshair, 1.0, 27.0, 0.5, 0.5, 1.0, 3.0),
            (Precise, Arrow, 40.0, 108.0, 0.1, 0.06, 0.0, 0.0),
        ];
        for (style, shape, multiplier, size, hx, hy, theme, shape_index) in cases {
            let m = cursor_sprite_metrics(style, shape, multiplier, 1920.0, 1080.0);
            assert!(
                (m.size - size).abs() < 1e-6
                    && (m.hotspot_x - hx).abs() < 1e-6
                    && (m.hotspot_y - hy).abs() < 1e-6
            );
            assert_eq!((m.style, m.shape), (theme, shape_index));
        }
        let scene = test_scene(1920, 1080);
        let cursor: RenderCursor = serde_json::from_value(serde_json::json!({"x": 0.5, "y": 0.5, "clipId": null, "force": false, "visible": true, "opacity": 1.0, "style": "precise", "shape": "arrow", "size": 1.0, "blurActive": true, "blurAngle": 0.7, "blurStrength": 1.0, "blurLength": 10.0, "rippleActive": false, "rippleX": 0.0, "rippleY": 0.0, "rippleProgress": 0.0, "rippleOpacity": 0.0})).expect("cursor");
        let mut input = CursorDrawInput::default();
        input.write(&scene, Viewport::default(), &cursor, 1920, 1080);
        let magnitude = input.blur_x.hypot(input.blur_y);
        assert!(
            magnitude <= 1080.0 * 0.015 + 1e-6,
            "blur streak {magnitude} px"
        );
        assert!(magnitude > 0.0, "blur should still be visible");
        let mut scene = test_scene(100, 100);
        scene.camera.scale = 2.0;
        scene.camera.center_x = 50.0;
        scene.camera.center_y = 50.0;
        let point = write_cursor_point(&scene, Viewport::default(), 0.5, 0.5, None);
        assert!((point.x - 50.0).abs() < 1e-6 && (point.y - 50.0).abs() < 1e-6);
    }
}
