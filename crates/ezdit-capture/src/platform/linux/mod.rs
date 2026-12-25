//! Linux capture backend.
mod backend;
mod cursor;
mod dmabuf;
mod pipewire_capture;
mod portal;
mod system_audio;
pub use backend::LinuxCaptureBackend;
pub use cursor::{CursorMetadataMode, CursorSample, CursorTelemetry};
