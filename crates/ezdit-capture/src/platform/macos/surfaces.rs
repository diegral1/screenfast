//! Stable surface ids shared by the picker, the saved `RecordingOptions` and the backend.
use crate::CaptureSurface;
/// Prefix for a display id, for example `display:1`.
pub const DISPLAY_PREFIX: &str = "display:";
/// Prefix for a window id, for example `window:4382`.
pub const WINDOW_PREFIX: &str = "window:";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// A parsed capture surface id.
pub enum SurfaceRef {
    /// A `CGDirectDisplayID`.
    Display(u32),
    /// A `CGWindowID`.
    Window(u32),
}
impl SurfaceRef {
    /// Encodes the id in the persisted form.
    pub fn encode(self) -> String {
        match self {
            Self::Display(id) => format!("{DISPLAY_PREFIX}{id}"),
            Self::Window(id) => format!("{WINDOW_PREFIX}{id}"),
        }
    }
    /// Parses a persisted id, returning `None` for anything this backend did not write.
    pub fn parse(value: &str) -> Option<Self> {
        if let Some(rest) = value.trim().strip_prefix(DISPLAY_PREFIX) {
            return rest.parse().ok().map(Self::Display);
        }
        if let Some(rest) = value.trim().strip_prefix(WINDOW_PREFIX) {
            return rest.parse().ok().map(Self::Window);
        }
        None
    }
    /// The surface kind this id refers to.
    pub fn kind(self) -> CaptureSurface {
        match self {
            Self::Display(_) => CaptureSurface::Monitor,
            Self::Window(_) => CaptureSurface::Window,
        }
    }
}
/// A readable picker label, falling back to the kind when a window has no title.
pub fn surface_label(kind: CaptureSurface, title: &str, index: usize) -> String {
    let title = title.trim();
    if !title.is_empty() {
        return title.to_owned();
    }
    match kind {
        CaptureSurface::Monitor => format!("Display {}", index + 1),
        CaptureSurface::Window => format!("Window {}", index + 1),
        _ => format!("Source {}", index + 1),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn surface_ids_round_trip_and_labels_fall_back() {
        for value in [SurfaceRef::Display(1), SurfaceRef::Window(4382)] {
            assert_eq!(SurfaceRef::parse(&value.encode()), Some(value));
        }
        assert_eq!(
            SurfaceRef::parse("  window:7 "),
            Some(SurfaceRef::Window(7))
        );
        for value in ["", "1", "display:", "display:abc", "window:-4", "screen:1"] {
            assert_eq!(SurfaceRef::parse(value), None, "{value}");
        }
        assert_eq!(SurfaceRef::Display(1).kind(), CaptureSurface::Monitor);
        assert_eq!(SurfaceRef::Window(1).kind(), CaptureSurface::Window);
        assert_eq!(
            surface_label(CaptureSurface::Window, "  Firefox  ", 0),
            "Firefox"
        );
        assert_eq!(surface_label(CaptureSurface::Window, "   ", 2), "Window 3");
        assert_eq!(surface_label(CaptureSurface::Monitor, "", 0), "Display 1");
    }
}
