//! Pure surface-id helpers shared by the Windows capture backend.
use crate::{CaptureError, CaptureSurface};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureTarget {
    Display(u32),
    Window(u64),
}
pub(crate) fn parse_surface_id(id: Option<&str>) -> Result<CaptureTarget, CaptureError> {
    let Some(raw) = id.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(CaptureTarget::Display(0));
    };
    if let Some(rest) = raw
        .strip_prefix("display:")
        .or_else(|| raw.strip_prefix("monitor:"))
    {
        let index = rest.parse::<u32>().map_err(|_| gone(raw))?;
        return Ok(CaptureTarget::Display(index));
    }
    if let Some(rest) = raw.strip_prefix("window:") {
        let handle = u64::from_str_radix(rest, 16)
            .or_else(|_| rest.parse::<u64>())
            .map_err(|_| gone(raw))?;
        if handle == 0 {
            return Err(gone(raw));
        }
        return Ok(CaptureTarget::Window(handle));
    }
    if let Ok(index) = raw.parse::<u32>() {
        return Ok(CaptureTarget::Display(index));
    }
    Err(gone(raw))
}
pub(crate) fn wants_system_picker(id: Option<&str>) -> bool {
    match id.map(str::trim).filter(|value| !value.is_empty()) {
        None => true,
        Some("picker") | Some("portal:any") => true,
        Some(_) => false,
    }
}
pub(crate) fn surface_kind(id: Option<&str>) -> CaptureSurface {
    if wants_system_picker(id) {
        return CaptureSurface::Monitor;
    }
    match parse_surface_id(id) {
        Ok(CaptureTarget::Display(_)) => CaptureSurface::Monitor,
        Ok(CaptureTarget::Window(_)) => CaptureSurface::Window,
        Err(_) => CaptureSurface::Unknown,
    }
}
fn gone(id: &str) -> CaptureError {
    tracing::warn!(surface = id, "unrecognised capture surface id");
    CaptureError::SurfaceGone
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn surface_ids_round_trip_and_picker_ids_ask_the_dialog() {
        let cases: &[(Option<&str>, CaptureTarget)] = &[
            (None, CaptureTarget::Display(0)),
            (Some("display:2"), CaptureTarget::Display(2)),
            (Some("monitor:1"), CaptureTarget::Display(1)),
            (Some("window:1a2b"), CaptureTarget::Window(0x1a2b)),
            (Some("3"), CaptureTarget::Display(3)),
        ];
        for (id, expected) in cases {
            assert_eq!(parse_surface_id(*id).ok(), Some(*expected), "{id:?}");
        }
        for bad in ["window:0", "bogus"] {
            assert!(
                matches!(parse_surface_id(Some(bad)), Err(CaptureError::SurfaceGone)),
                "{bad}"
            );
        }
        assert_eq!(surface_kind(Some("window:ff")), CaptureSurface::Window);
        assert_eq!(surface_kind(Some("bogus")), CaptureSurface::Unknown);
        for id in [None, Some(""), Some("picker"), Some("portal:any")] {
            assert!(wants_system_picker(id), "{id:?}");
            assert_eq!(surface_kind(id), CaptureSurface::Monitor, "{id:?}");
        }
        assert!(!wants_system_picker(Some("display:0")));
    }
}
