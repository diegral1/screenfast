//! Platform detection: X11 uses `rdev`, Wayland uses raw `/dev/input` (evdev).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TargetOs {
    Linux,
    Windows,
    MacOs,
    Other,
}
pub(crate) const CURRENT_OS: TargetOs = if cfg!(target_os = "linux") {
    TargetOs::Linux
} else if cfg!(target_os = "windows") {
    TargetOs::Windows
} else if cfg!(target_os = "macos") {
    TargetOs::MacOs
} else {
    TargetOs::Other
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
    LinuxX11,
    LinuxWayland,
    Windows,
    MacOs,
    Unknown,
}
impl Platform {
    pub(crate) fn current() -> Self {
        let wayland = std::env::var("WAYLAND_DISPLAY").ok();
        let session = std::env::var("XDG_SESSION_TYPE").ok();
        platform_from(wayland.as_deref(), session.as_deref(), CURRENT_OS)
    }
}
pub(crate) fn platform_from(
    display: Option<&str>,
    session: Option<&str>,
    os: TargetOs,
) -> Platform {
    let wayland = display.is_some_and(|v| !v.is_empty())
        || session.is_some_and(|v| v.eq_ignore_ascii_case("wayland"));
    match os {
        TargetOs::Linux if wayland => Platform::LinuxWayland,
        TargetOs::Linux => Platform::LinuxX11,
        TargetOs::Windows => Platform::Windows,
        TargetOs::MacOs => Platform::MacOs,
        TargetOs::Other => Platform::Unknown,
    }
}
#[cfg(test)]
mod tests {
    use super::Platform::*;
    use super::TargetOs::*;
    use super::*;
    #[test]
    fn platform_from_table() {
        let cases: [(Option<&str>, Option<&str>, TargetOs, Platform); 7] = [
            (None, None, Linux, LinuxX11),
            (Some("wayland-0"), None, Linux, LinuxWayland),
            (None, Some("Wayland"), Linux, LinuxWayland),
            (Some(""), Some("x11"), Linux, LinuxX11),
            (
                Some("wayland-0"),
                None,
                TargetOs::Windows,
                Platform::Windows,
            ),
            (Some("wayland-0"), None, TargetOs::MacOs, Platform::MacOs),
            (Some("wayland-0"), Some("wayland"), Other, Unknown),
        ];
        for (wayland, session, os, expected) in cases {
            assert_eq!(platform_from(wayland, session, os), expected);
        }
    }
}
