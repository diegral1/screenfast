//! Per-OS capture backends plus the platform-neutral capture plumbing.
pub(crate) mod common;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod macos;
pub mod pcm;
pub mod pixel;
pub(crate) mod webcam;
