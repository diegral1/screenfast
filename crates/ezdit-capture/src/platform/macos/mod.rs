//! macOS capture: ScreenCaptureKit for the screen and system audio, nokhwa for the webcam.
#![allow(unsafe_code)]
/// macOS audio helpers that reuse the shared PCM decoder.
pub mod audio {}
/// macOS pixel helpers that reuse the shared converters.
pub mod pixel {
    pub use crate::platform::pixel::{bgra_to_rgba, rgb_to_rgba};
}
#[cfg(target_os = "macos")]
mod backend;
#[cfg(target_os = "macos")]
mod content;
#[cfg(target_os = "macos")]
mod output;
#[cfg(target_os = "macos")]
pub mod permissions;
pub mod plan;
#[cfg(target_os = "macos")]
mod stream;
pub mod surfaces;
#[cfg(target_os = "macos")]
pub use backend::{MacCaptureBackend, backend};
#[cfg(target_os = "macos")]
pub use permissions::{
    Permission, camera_permission, macos_major_version, screen_recording_permission,
};
