//! Permission probes (AX trust on macOS, readable `/dev/input/event*` on Linux).
use crate::{PermissionKind, PermissionStatus};
pub(crate) fn probe() -> Vec<(PermissionKind, PermissionStatus)> {
    #[cfg(target_os = "linux")]
    {
        vec![(PermissionKind::InputGroup, linux_input_group())]
    }
    #[cfg(target_os = "macos")]
    {
        use crate::{PermissionKind::*, PermissionStatus::*};
        let granted = |ok: bool| if ok { Granted } else { Denied };
        vec![
            (Accessibility, granted(macos::accessibility_granted())),
            (InputMonitoring, granted(macos::input_monitoring_granted())),
        ]
    }
    #[cfg(target_os = "windows")]
    {
        Vec::new()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let message = "This platform has no global input backend.".to_owned();
        vec![(
            PermissionKind::InputGroup,
            PermissionStatus::Unsupported(message),
        )]
    }
}
#[cfg(target_os = "linux")]
fn linux_input_group() -> PermissionStatus {
    let Ok(entries) = std::fs::read_dir("/dev/input") else {
        let message =
            "No /dev/input directory exists, so this kernel does not expose evdev devices."
                .to_owned();
        return PermissionStatus::Unsupported(message);
    };
    let devices: Vec<_> = entries
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("event"))
        .collect();
    if devices
        .iter()
        .any(|entry| std::fs::File::open(entry.path()).is_ok())
    {
        return PermissionStatus::Granted;
    }
    let message =
        "No /dev/input/event* devices were found, so this machine cannot report global input."
            .to_owned();
    match devices.is_empty() {
        true => PermissionStatus::Unsupported(message),
        false => PermissionStatus::Denied,
    }
}
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos {
    //! Safe wrappers around the two macOS trust checks; the only FFI calls in the crate.
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> u8;
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightListenEventAccess() -> u8;
    }
    pub(super) fn accessibility_granted() -> bool {
        // SAFETY: `AXIsProcessTrusted` takes no arguments and only reads process trust state.
        unsafe { AXIsProcessTrusted() != 0 }
    }
    pub(super) fn input_monitoring_granted() -> bool {
        // SAFETY: `CGPreflightListenEventAccess` takes no arguments and only reads process trust.
        unsafe { CGPreflightListenEventAccess() != 0 }
    }
}
