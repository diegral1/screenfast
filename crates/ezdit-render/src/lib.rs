//! wgpu compositor and WGSL passes consuming [`ezdit_scene::Scene`].
#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
mod background;
pub mod blur_pass;
pub mod caption_pass;
pub mod compositor;
pub mod cursor_pass;
pub mod device;
pub mod keystroke_pass;
mod layers;
mod pass;
pub mod post;
pub mod targets;
mod text;
pub mod texture;
pub mod yuv;
pub use caption_pass::CaptionTheme;
pub use compositor::{Compositor, next_render_scale};
pub use device::GpuContext;
use ezdit_core::{AssetId, Viewport};
use ezdit_model::{BlurBlock, Caption, KeystrokeChip, KeystrokeOverlayStyle};
use ezdit_scene::{MatteSource, RenderCursor};
pub use targets::{OffscreenTarget, TargetReader};
use thiserror::Error;
#[derive(Debug, Error)]
/// Renderer errors.
pub enum RenderError {
    #[error("The graphics device was lost; restart ezdit to continue.")]
    /// The GPU device was lost.
    DeviceLost,
    /// The render target has a zero or negative side.
    #[error("The render target is {width}×{height}; both sides must be positive.")]
    InvalidTarget {
        /// Requested width.
        width: u32,
        /// Requested height.
        height: u32,
    },
    #[error("No graphics adapter was found; install or update your GPU driver to use ezdit.")]
    /// No GPU adapter is available.
    NoAdapter,
    /// Renderer initialisation failed.
    #[error("Renderer setup failed: {message}")]
    Setup {
        /// Underlying reason.
        message: String,
    },
}
/// range, the layout FFmpeg's default `yuv420p`/`nv12` output produces.
pub enum FrameData<'a> {
    /// A texture the media engine already uploaded; the compositor samples it directly.
    RgbaView(&'a wgpu::TextureView),
    /// Tightly packed RGBA8 rows, `width * 4` bytes each.
    Rgba(&'a [u8]),
    /// One full-resolution luma plane and one interleaved half-resolution UV plane.
    Nv12 {
        /// Luma plane, `width * height` bytes.
        y: &'a [u8],
        /// Interleaved U/V plane, `width * height / 2` bytes.
        uv: &'a [u8],
    },
    /// Three planar 8-bit planes.
    I420 {
        /// Luma plane, `width * height` bytes.
        y: &'a [u8],
        /// U plane, `width * height / 4` bytes.
        u: &'a [u8],
        /// V plane, `width * height / 4` bytes.
        v: &'a [u8],
    },
}
/// A decoded frame handed to the compositor.
pub struct FrameRef<'a> {
    /// Pixels, either already on the GPU or as CPU planes.
    pub data: FrameData<'a>,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}
impl<'a> FrameRef<'a> {
    /// Wraps tightly packed RGBA8 pixels.
    pub fn rgba(pixels: &'a [u8], width: u32, height: u32) -> Self {
        Self {
            data: FrameData::Rgba(pixels),
            width,
            height,
        }
    }
    /// Wraps NV12 planes.
    pub fn nv12(y: &'a [u8], uv: &'a [u8], width: u32, height: u32) -> Self {
        Self {
            data: FrameData::Nv12 { y, uv },
            width,
            height,
        }
    }
    /// Wraps I420 planes.
    pub fn i420(y: &'a [u8], u: &'a [u8], v: &'a [u8], width: u32, height: u32) -> Self {
        Self {
            data: FrameData::I420 { y, u, v },
            width,
            height,
        }
    }
    /// Stable identity used when the source does not provide a frame key.
    pub fn identity(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.width.hash(&mut hasher);
        self.height.hash(&mut hasher);
        let mut hash_plane = |plane: &[u8]| {
            plane.as_ptr().hash(&mut hasher);
            plane.len().hash(&mut hasher);
        };
        match &self.data {
            FrameData::RgbaView(view) => {
                (*view as *const wgpu::TextureView).hash(&mut hasher);
            }
            FrameData::Rgba(pixels) => hash_plane(pixels),
            FrameData::Nv12 { y, uv } => {
                hash_plane(y);
                hash_plane(uv);
            }
            FrameData::I420 { y, u, v } => {
                for plane in [y, u, v] {
                    hash_plane(plane);
                }
            }
        }
        hasher.finish()
    }
}
/// The render ← media seam. `source_time` is source-media seconds; `None` keeps the last frame.
pub trait FrameSource {
    /// Returns the frame for an asset at a source time.
    fn frame<'a>(&'a self, asset: &AssetId, source_time: f64) -> Option<FrameRef<'a>>;
    /// Optional stable identity. When unchanged, the compositor skips the texture upload.
    fn frame_key(&self, asset: &AssetId, source_time: f64) -> Option<u64> {
        let _ = (asset, source_time);
        None
    }
}
/// Where a frame is rendered.
pub struct RenderTarget<'a> {
    /// Target texture view.
    pub view: &'a wgpu::TextureView,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Format of the target texture; previews and export both commonly use `Bgra8Unorm`.
    pub format: wgpu::TextureFormat,
}
impl<'a> RenderTarget<'a> {
    /// Creates a render target for a texture view.
    pub fn new(
        view: &'a wgpu::TextureView,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Self {
        Self {
            view,
            width,
            height,
            format,
        }
    }
}
/// Burned-in overlays (captions, keystrokes, redactions) that live on the project, not the scene.
pub struct Overlays<'a> {
    /// Caption list from the project.
    pub captions: &'a [Caption],
    /// Caption palette; defaults to Graphite & Bone.
    pub caption_theme: CaptionTheme,
    /// Keystroke chips from the project.
    pub keystrokes: &'a [KeystrokeChip],
    /// Keystroke overlay presentation, including the enabled flag.
    pub keystroke_style: Option<&'a KeystrokeOverlayStyle>,
    /// Redaction blur blocks from the project.
    pub blurs: &'a [BlurBlock],
    /// Project canvas width in project pixels; caption and chip textures are authored here.
    pub canvas_width: f64,
    /// Project canvas height in project pixels.
    pub canvas_height: f64,
}
impl Default for Overlays<'_> {
    fn default() -> Self {
        Self {
            captions: &[],
            caption_theme: CaptionTheme::default(),
            keystrokes: &[],
            keystroke_style: None,
            blurs: &[],
            canvas_width: 1920.0,
            canvas_height: 1080.0,
        }
    }
}
/// Options for one frame.
pub struct RenderOptions<'a> {
    /// Project → target mapping in target pixels; `None` renders 1:1 project pixels.
    pub viewport: Option<Viewport>,
    /// Synthetic cursor overlay (drawn by the overlay pass).
    pub cursor: Option<&'a RenderCursor>,
    /// Burn captions into the frame.
    pub captions: bool,
    /// Multiplies authored caption sizes.
    pub caption_scale: f64,
    /// Burn keystroke chips into the frame.
    pub keystrokes: bool,
    /// Multiplies authored keystroke sizes.
    pub keystroke_scale: f64,
    /// Webcam alpha masks.
    pub matte_source: Option<&'a dyn MatteSource>,
    /// Project overlay content (captions, chips and redaction blocks).
    pub overlays: Option<&'a Overlays<'a>>,
    /// Project frame rate; drives the camera motion-blur shutter.
    pub fps: f64,
}
impl Default for RenderOptions<'_> {
    fn default() -> Self {
        Self {
            viewport: None,
            cursor: None,
            captions: true,
            caption_scale: 1.0,
            keystrokes: true,
            keystroke_scale: 1.0,
            matte_source: None,
            overlays: None,
            fps: 60.0,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn errors_explain_the_problem_and_frame_identity_tracks_the_buffer() {
        let error = RenderError::InvalidTarget {
            width: 0,
            height: 1080,
        };
        assert_eq!(
            error.to_string(),
            "The render target is 0×1080; both sides must be positive."
        );
        let (a, b) = (vec![0u8; 16], vec![0u8; 16]);
        let (ia, ib) = (
            FrameRef::rgba(&a, 2, 2).identity(),
            FrameRef::rgba(&b, 2, 2).identity(),
        );
        assert_eq!(ia, FrameRef::rgba(&a, 2, 2).identity());
        assert_ne!(ia, ib);
    }
}
