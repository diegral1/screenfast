//! Shared fixtures for the render integration tests.
use ezdit_core::AssetId;
use ezdit_render::targets::OffscreenTarget;
use ezdit_render::{Compositor, FrameRef, FrameSource, RenderOptions};
pub(crate) fn pattern_pixels(size: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut pixels = Vec::with_capacity(size as usize * size as usize * 4);
    for y in 0..size {
        for x in 0..size {
            pixels.extend_from_slice(&f(x, y));
        }
    }
    pixels
}
pub(crate) struct SolidSource {
    pub(crate) pixels: Vec<u8>,
    pub(crate) nv12: Option<(Vec<u8>, Vec<u8>)>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) key: u64,
}
impl SolidSource {
    pub(crate) fn rgba(pixels: Vec<u8>, width: u32, height: u32, key: u64) -> Self {
        Self {
            pixels,
            nv12: None,
            width,
            height,
            key,
        }
    }
}
impl FrameSource for SolidSource {
    fn frame<'a>(&'a self, _asset: &AssetId, _time: f64) -> Option<FrameRef<'a>> {
        if let Some((y, uv)) = &self.nv12 {
            Some(FrameRef::nv12(y, uv, self.width, self.height))
        } else {
            Some(FrameRef::rgba(&self.pixels, self.width, self.height))
        }
    }
    fn frame_key(&self, _asset: &AssetId, _time: f64) -> Option<u64> {
        Some(self.key)
    }
}
pub(crate) fn render(
    scene: &ezdit_scene::Scene,
    source: &dyn FrameSource,
    options: &RenderOptions<'_>,
) -> (u32, u32, Vec<u8>) {
    let context = ezdit_render::GpuContext::new().expect("headless adapter");
    let target = OffscreenTarget::new(
        &context.device,
        scene.width,
        scene.height,
        wgpu::TextureFormat::Rgba8Unorm,
    )
    .expect("target");
    let mut compositor = Compositor::new(context.device.clone(), context.queue.clone());
    compositor
        .resize(scene.width, scene.height)
        .expect("resize");
    compositor
        .render(scene, source, options, &target.render_target())
        .expect("render");
    let pixels = target.read_rgba(&context.device, &context.queue);
    (scene.width, scene.height, pixels)
}
