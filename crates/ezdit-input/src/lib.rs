//! Global mouse and keyboard capture, plus permission probes; hooks live only during a recording.
#![deny(unsafe_code)]
pub mod backend;
pub(crate) mod keys;
pub(crate) mod permissions;
pub(crate) mod platform;
use ezdit_core::{CursorShape, KeyModifiers, MouseButton};
use serde::{Deserialize, Serialize};
use std::time::Instant;
use thiserror::Error;
/// One global input event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum InputEvent {
    /// Pointer moved to an absolute position.
    MoveAbs {
        /// The `t`.
        t: f64,
        /// The `x`.
        x: f64,
        /// The `y`.
        y: f64,
    },
    /// Pointer moved by a relative delta.
    MoveRel {
        /// The `t`.
        t: f64,
        /// The `dx`.
        dx: f64,
        /// The `dy`.
        dy: f64,
    },
    /// Mouse button pressed.
    Down {
        /// The `t`.
        t: f64,
        /// The `button`.
        button: MouseButton,
    },
    /// Mouse button released.
    Up {
        /// The `t`.
        t: f64,
        /// The `button`.
        button: MouseButton,
    },
    /// Physical key pressed or released.
    Key {
        /// The `t`.
        t: f64,
        /// The `key`.
        key: String,
        /// The `code`.
        code: String,
        /// The `modifiers`.
        modifiers: KeyModifiers,
        /// The `down`.
        down: bool,
    },
    /// Scroll wheel moved.
    Wheel {
        /// The `t`.
        t: f64,
        /// The `dx`.
        dx: f64,
        /// The `dy`.
        dy: f64,
    },
    /// Cursor shape changed.
    Cursor {
        /// The `t`.
        t: f64,
        /// The `shape`.
        shape: CursorShape,
    },
}
impl InputEvent {
    /// Returns the event timestamp in seconds.
    pub fn time(&self) -> f64 {
        match self {
            Self::MoveAbs { t, .. }
            | Self::MoveRel { t, .. }
            | Self::Down { t, .. }
            | Self::Up { t, .. }
            | Self::Key { t, .. }
            | Self::Wheel { t, .. }
            | Self::Cursor { t, .. } => *t,
        }
    }
}
/// A permission global input capture can need.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionKind {
    /// macOS Accessibility trust.
    Accessibility,
    /// macOS Input Monitoring permission.
    InputMonitoring,
    /// Linux `input` group membership for `/dev/input`.
    InputGroup,
    /// Remote Desktop approval.
    RemoteDesktop,
}
impl PermissionKind {
    /// The shortest path to grant this permission, in one sentence.
    pub const fn fix(self) -> &'static str {
        const FIXES: [&str; 4] = [
            "Open System Settings → Privacy & Security → Accessibility, enable ezdit, then restart it.",
            "Open System Settings → Privacy & Security → Input Monitoring, enable ezdit, then restart it.",
            "Run `sudo usermod -aG input $USER`, then log out and back in.",
            "Approve the Remote Desktop request in the system dialog when it appears.",
        ];
        FIXES[self as usize]
    }
}
/// Current state of a permission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "message", rename_all = "camelCase")]
pub enum PermissionStatus {
    /// Permission already granted.
    Granted,
    /// Permission was denied.
    Denied,
    /// Permission has not been requested yet.
    NotAsked,
    /// Permission cannot be checked here; payload explains why.
    Unsupported(String),
}
pub use backend::platform_backend;
pub(crate) use permissions::probe as probe_permissions;
/// Receives global input events on the recorder thread.
pub type InputSink = Box<dyn FnMut(InputEvent) + Send>;
/// The platform seam for global input; timestamps are seconds since the `start_at` origin.
pub trait InputBackend: Send {
    /// Starts the hooks; each event is delivered through `sink`.
    fn start_at(&mut self, origin: Instant, sink: InputSink) -> Result<(), InputError>;
    /// Starts the hooks with `origin` set to now.
    fn start(&mut self, sink: InputSink) -> Result<(), InputError> {
        self.start_at(Instant::now(), sink)
    }
    /// Stops the hooks and releases them.
    fn stop(&mut self) -> Result<(), InputError>;
    /// Returns the permission state for this backend.
    fn permissions(&self) -> Vec<(PermissionKind, PermissionStatus)> {
        probe_permissions()
    }
    /// The instant timestamps are measured from, available after `start_at`.
    fn origin(&self) -> Option<Instant> {
        None
    }
}
/// Input capture errors.
#[derive(Debug, Error)]
pub enum InputError {
    /// A permission is missing.
    #[error("Permission needed: {message}")]
    Permission {
        /// The permission and the shortest path to grant it.
        message: String,
    },
    /// The platform hook could not be installed.
    #[error("Could not monitor keyboard and mouse input: {message}")]
    Hook {
        /// The permission and the shortest path to grant it.
        message: String,
    },
    /// The backend is not supported on this session type.
    #[error("{message}")]
    Unsupported {
        /// The permission and the shortest path to grant it.
        message: String,
    },
    /// A session already holds the hooks.
    #[error("Global input capture is already running.")]
    AlreadyRunning,
}
