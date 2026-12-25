//! Windows surfaces: one automatic picker entry, plus monitor enumeration.
use crate::{CaptureSurface, CaptureSurfaceInfo};
use windows::Win32::Foundation::{LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{HDC, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::core::BOOL;
pub(crate) fn picker_surface() -> CaptureSurfaceInfo {
    CaptureSurfaceInfo {
        id: "picker".to_owned(),
        name: "Share a screen or window (system picker)".to_owned(),
        kind: CaptureSurface::Monitor,
        width: 0,
        height: 0,
    }
}
pub(crate) fn monitor_handles() -> Vec<HMONITOR> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    #[allow(clippy::cast_possible_truncation)]
    let lparam = LPARAM((&raw mut handles) as isize);
    // SAFETY: `handles` outlives the call; the callback only pushes into it.
    let enumerated = unsafe {
        windows::Win32::Graphics::Gdi::EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            lparam,
        )
    };
    if !enumerated.as_bool() {
        tracing::debug!("EnumDisplayMonitors reported no monitors");
    }
    // SAFETY: a zero point is never inside a monitor unless one sits at the
    let primary = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    if let Some(position) = handles.iter().position(|handle| *handle == primary) {
        handles.rotate_left(position);
    }
    handles
}
unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    // SAFETY: `lparam` is the `&mut Vec<HMONITOR>` passed to EnumDisplayMonitors
    let handles = unsafe { &mut *(lparam.0 as *mut Vec<HMONITOR>) };
    handles.push(monitor);
    BOOL(1)
}
