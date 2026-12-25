//! Render targets: internal surface, blur pyramid and readback.
use crate::pass;
use crate::{RenderError, RenderTarget};
pub(crate) const BLUR_LEVELS: usize = 5;
/// An owned offscreen colour target.
pub struct OffscreenTarget {
    texture: wgpu::Texture,
    /// View used for rendering and sampling.
    pub view: wgpu::TextureView,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Texture format.
    pub format: wgpu::TextureFormat,
}
impl OffscreenTarget {
    /// Creates a target with the given format.
    pub fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Result<Self, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidTarget { width, height });
        }
        let (texture, view) = pass::create_texture_2d(
            device,
            "ezdit-target",
            width,
            height,
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        Ok(Self {
            texture,
            view,
            width,
            height,
            format,
        })
    }
    /// Borrows this target as a [`RenderTarget`].
    pub fn render_target(&self) -> RenderTarget<'_> {
        RenderTarget::new(&self.view, self.width, self.height, self.format)
    }
    /// Copies the target back to CPU RGBA8, blocking until the GPU finishes.
    pub fn read_rgba(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<u8> {
        let mut out = Vec::new();
        self.read_rgba_into(device, queue, &mut out);
        out
    }
    pub(crate) fn read_rgba_into(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        out: &mut Vec<u8>,
    ) {
        let buffer = readback_buffer(device, padded_row(self.width) * self.height as usize);
        pull(
            device,
            queue,
            &self.texture,
            &buffer,
            self.width,
            self.height,
            out,
        );
    }
}
fn pull(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    buffer: &wgpu::Buffer,
    width: u32,
    height: u32,
    out: &mut Vec<u8>,
) {
    let padded = padded_row(width);
    copy_to_buffer(device, queue, texture, buffer, width, height, padded);
    buffer.map_async(wgpu::MapMode::Read, .., |_| {});
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    unpad_into(buffer, out, width as usize * 4, padded, height as usize);
}
fn readback_buffer(device: &wgpu::Device, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ezdit-readback"),
        size: size as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    })
}
fn padded_row(width: u32) -> usize {
    (width as usize * 4).div_ceil(256) * 256
}
fn copy_to_buffer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    buffer: &wgpu::Buffer,
    width: u32,
    height: u32,
    padded: usize,
) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("ezdit-readback"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
}
fn unpad_into(
    buffer: &wgpu::Buffer,
    out: &mut Vec<u8>,
    unpadded: usize,
    padded: usize,
    height: usize,
) {
    out.clear();
    out.resize(unpadded * height, 0);
    let Ok(mapped) = buffer.get_mapped_range(..) else {
        buffer.unmap();
        return;
    };
    if padded == unpadded {
        out.copy_from_slice(&mapped[..unpadded * height]);
    } else {
        for row in 0..height {
            out[row * unpadded..(row + 1) * unpadded]
                .copy_from_slice(&mapped[row * padded..row * padded + unpadded]);
        }
    }
    drop(mapped);
    buffer.unmap();
}
/// A reusable GPU→CPU readback buffer, resized only when the target changes.
pub struct TargetReader {
    buffer: wgpu::Buffer,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}
impl TargetReader {
    /// Creates a readback buffer sized for `target`.
    pub fn new(device: &wgpu::Device, target: &OffscreenTarget) -> Result<Self, RenderError> {
        let padded = padded_row(target.width);
        Ok(Self {
            buffer: readback_buffer(device, padded * target.height as usize),
            width: target.width,
            height: target.height,
            pixels: Vec::new(),
        })
    }
    /// Copies `target` back to tightly packed BGRA8/RGBA8 bytes, off the UI thread only.
    pub fn read(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &OffscreenTarget,
    ) -> Vec<u8> {
        let mut out = std::mem::take(&mut self.pixels);
        self.read_into(device, queue, target, &mut out);
        out
    }
    /// Copies `target` back into `out`, reusing its allocation.
    pub fn read_into(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &OffscreenTarget,
        out: &mut Vec<u8>,
    ) {
        if target.width != self.width || target.height != self.height {
            target.read_rgba_into(device, queue, out);
            return;
        }
        pull(
            device,
            queue,
            &target.texture,
            &self.buffer,
            target.width,
            target.height,
            out,
        );
    }
}
pub(crate) struct TargetSet {
    /// Allocated lazily only when a direct-to-target frame needs an offscreen pass.
    scene: Option<OffscreenTarget>,
    pub overlay: Option<OffscreenTarget>,
    pub blur: Vec<OffscreenTarget>,
    width: u32,
    height: u32,
}
impl TargetSet {
    pub(crate) fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        direct: bool,
    ) -> Result<Self, RenderError> {
        let mut targets = Self {
            scene: None,
            overlay: None,
            blur: Vec::new(),
            width,
            height,
        };
        if !direct {
            targets.ensure_scene(device)?;
        }
        Ok(targets)
    }
    pub(crate) fn ensure_scene(
        &mut self,
        device: &wgpu::Device,
    ) -> Result<&OffscreenTarget, RenderError> {
        if self.scene.is_none() {
            self.scene = Some(OffscreenTarget::new(
                device,
                self.width,
                self.height,
                wgpu::TextureFormat::Rgba8Unorm,
            )?);
        }
        self.scene.as_ref().ok_or_else(|| RenderError::Setup {
            message: String::from("scene target was not created"),
        })
    }
    pub(crate) fn scene(&self) -> Option<&OffscreenTarget> {
        self.scene.as_ref()
    }
    pub(crate) fn ensure_overlay(
        &mut self,
        device: &wgpu::Device,
    ) -> Result<&OffscreenTarget, RenderError> {
        if self.overlay.is_none() {
            let (width, height) = (self.width, self.height);
            self.overlay = Some(OffscreenTarget::new(
                device,
                width,
                height,
                wgpu::TextureFormat::Rgba8Unorm,
            )?);
        }
        self.overlay.as_ref().ok_or_else(|| RenderError::Setup {
            message: String::from("overlay target was not created"),
        })
    }
    pub(crate) fn ensure_blur(
        &mut self,
        device: &wgpu::Device,
    ) -> Result<&[OffscreenTarget], RenderError> {
        if self.blur.is_empty() {
            let (width, height) = (self.width, self.height);
            let mut blur = Vec::with_capacity(BLUR_LEVELS);
            for divisor in [2, 4, 8, 16, 2] {
                blur.push(OffscreenTarget::new(
                    device,
                    (width / divisor).max(1),
                    (height / divisor).max(1),
                    wgpu::TextureFormat::Rgba8Unorm,
                )?);
            }
            self.blur = blur;
        }
        Ok(&self.blur)
    }
    pub(crate) fn matches(&self, width: u32, height: u32) -> bool {
        self.width == width && self.height == height
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::GpuContext;
    fn target(ctx: &GpuContext, width: u32, height: u32) -> OffscreenTarget {
        OffscreenTarget::new(&ctx.device, width, height, wgpu::TextureFormat::Rgba8Unorm)
            .expect("target")
    }
    #[test]
    fn target_resize_and_readback_cases() {
        let _guard = crate::device::test_guard();
        let context = GpuContext::new().expect("headless device");
        let error = OffscreenTarget::new(&context.device, 0, 10, wgpu::TextureFormat::Rgba8Unorm)
            .err()
            .expect("invalid target");
        assert!(matches!(
            error,
            RenderError::InvalidTarget {
                width: 0,
                height: 10
            }
        ));
        let mut targets = TargetSet::new(&context.device, 64, 36, true).expect("targets");
        assert!(targets.matches(64, 36) && !targets.matches(63, 36));
        assert!(
            targets.overlay.is_none() && targets.blur.is_empty() && targets.scene().is_none(),
            "direct frames must not allocate an offscreen scene"
        );
        assert_eq!(
            targets
                .ensure_scene(&context.device)
                .expect("lazy scene")
                .width,
            64
        );
        let mut eager = TargetSet::new(&context.device, 64, 36, false).expect("targets");
        assert!(eager.scene().is_some(), "non-direct frames need the scene");
        assert!(eager.ensure_scene(&context.device).is_ok());
        let blur = targets.ensure_blur(&context.device).expect("blur pyramid");
        assert_eq!(blur.len(), BLUR_LEVELS);
        for (index, width) in [(0, 32), (2, 8), (3, 4), (4, 32)] {
            assert_eq!(blur[index].width, width);
        }
        assert!(targets.ensure_overlay(&context.device).is_ok() && targets.overlay.is_some());
        let context = GpuContext::new().expect("headless device");
        let target = target(&context, 4, 4);
        assert_eq!(target.render_target().width, 4);
        assert_eq!(target.read_rgba(&context.device, &context.queue).len(), 64);
        let mut reader = TargetReader::new(&context.device, &target).expect("reader");
        let mut reused = Vec::new();
        reader.read_into(&context.device, &context.queue, &target, &mut reused);
        assert_eq!(reused.len(), 64);
        let capacity = reused.capacity();
        reader.read_into(&context.device, &context.queue, &target, &mut reused);
        assert_eq!(reused.capacity(), capacity);
    }
}
