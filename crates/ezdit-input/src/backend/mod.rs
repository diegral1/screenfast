//! Input backends: `rdev` on Windows/macOS/X11, raw evdev on Wayland.
use crate::{InputBackend, InputError};
use std::thread::{self, JoinHandle};
#[cfg(target_os = "linux")]
pub(crate) mod evdev_backend;
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub(crate) mod rdev_backend;
mod state;
type SpawnResult = Result<JoinHandle<()>, InputError>;
pub(crate) fn spawn_named(name: String, task: impl FnOnce() + Send + 'static) -> SpawnResult {
    let builder = thread::Builder::new().name(name.clone());
    builder.spawn(task).map_err(|e| InputError::Hook {
        message: format!("could not start the {name} thread: {e}"),
    })
}
pub(crate) fn candidates() -> Vec<fn() -> Box<dyn InputBackend>> {
    #[allow(unused_mut)]
    let mut factories: Vec<fn() -> Box<dyn InputBackend>> = Vec::new();
    #[cfg(target_os = "linux")]
    {
        let forced = std::env::var("EZDIT_INPUT_BACKEND").unwrap_or_default();
        let prefer_evdev = forced == "evdev"
            || (forced != "rdev"
                && crate::platform::Platform::current() == crate::platform::Platform::LinuxWayland);
        if prefer_evdev {
            factories.push(|| Box::new(evdev_backend::EvdevBackend::default()));
            factories.push(|| Box::new(rdev_backend::RdevBackend::default()));
        } else {
            factories.push(|| Box::new(rdev_backend::RdevBackend::default()));
            factories.push(|| Box::new(evdev_backend::EvdevBackend::default()));
        }
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        factories.push(|| Box::new(rdev_backend::RdevBackend::default()));
    }
    factories
}
/// Returns the preferred backend for the running platform, if one exists.
pub fn platform_backend() -> Option<Box<dyn InputBackend>> {
    candidates().into_iter().next().map(|factory| factory())
}
