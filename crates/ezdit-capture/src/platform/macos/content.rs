//! ScreenCaptureKit content discovery and content filters.
use crate::platform::macos::permissions::{
    self, Permission, macos_major_version, screen_recording_permission,
};
use crate::platform::macos::surfaces::{SurfaceRef, surface_label};
use crate::{CaptureError, CaptureSurface, CaptureSurfaceInfo};
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{SCContentFilter, SCShareableContent, SCWindow};
use std::sync::mpsc;
use std::time::Duration;
pub(crate) const RPC_TIMEOUT: Duration = Duration::from_secs(15);
pub(crate) struct ResolvedSurface {
    pub(crate) filter: Retained<SCContentFilter>,
    pub(crate) width: u32,
    pub(crate) height: u32,
}
pub(crate) fn shareable_content() -> Result<Retained<SCShareableContent>, CaptureError> {
    let (sender, receiver) = mpsc::channel();
    let block = block2::RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            let result = if !error.is_null() {
                // SAFETY: ScreenCaptureKit hands us a valid NSError for this call.
                Err(unsafe { (*error).localizedDescription() }.to_string())
            } else if content.is_null() {
                Err("ScreenCaptureKit returned no content".to_owned())
            } else {
                // SAFETY: non-null, and this completion handler owns a reference.
                unsafe { Retained::retain(content) }
                    .ok_or_else(|| "could not retain SCShareableContent".to_owned())
            };
            let _ = sender.send(result);
        },
    );
    // SAFETY: the block outlives the call because ScreenCaptureKit runs it before `receiver`
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&block) };
    match receiver.recv_timeout(RPC_TIMEOUT) {
        Ok(Ok(content)) => Ok(content),
        Ok(Err(message)) => Err(if looks_like_permission_error(&message) {
            permission_error()
        } else {
            CaptureError::start(format!(
                "ScreenCaptureKit could not list screens and windows ({message}). Try again; if it keeps failing, quit and reopen ezdit."
            ))
        }),
        Err(_) => Err(permission_error()),
    }
}
pub(crate) fn permission_error() -> CaptureError {
    let fix =
        screen_recording_permission().fix("screen recording", "Screen & System Audio Recording");
    CaptureError::permission(fix.unwrap_or_else(|| {
            "screen recording was blocked. Open System Settings > Privacy & Security > Screen & System Audio Recording, enable ezdit, then quit and reopen it.".to_owned()
        }))
}
fn looks_like_permission_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("declined")
        || lower.contains("denied")
        || lower.contains("permission")
        || lower.contains("not authorized")
        || lower.contains("tcc")
}
pub(crate) fn surfaces() -> Result<Vec<CaptureSurfaceInfo>, CaptureError> {
    let content = shareable_content()?;
    let mut surfaces = Vec::new();
    for (index, display) in unsafe { content.displays() }.iter().enumerate() {
        let id = unsafe { display.displayID() };
        let width = u32::try_from(unsafe { display.width() }).unwrap_or(0);
        let height = u32::try_from(unsafe { display.height() }).unwrap_or(0);
        surfaces.push(CaptureSurfaceInfo {
            id: SurfaceRef::Display(id).encode(),
            name: surface_label(CaptureSurface::Monitor, "", index),
            kind: CaptureSurface::Monitor,
            width,
            height,
        });
    }
    let mut window_index = 0_usize;
    for window in unsafe { content.windows() }.iter() {
        if !is_pickable_window(&window) {
            continue;
        }
        let id = unsafe { window.windowID() };
        let title = unsafe { window.title() }
            .map(|title| title.to_string())
            .unwrap_or_default();
        let frame = unsafe { window.frame() };
        surfaces.push(CaptureSurfaceInfo {
            id: SurfaceRef::Window(id).encode(),
            name: surface_label(CaptureSurface::Window, &title, window_index),
            kind: CaptureSurface::Window,
            width: points_to_pixels(frame.size.width, 1.0),
            height: points_to_pixels(frame.size.height, 1.0),
        });
        window_index += 1;
    }
    Ok(surfaces)
}
fn is_pickable_window(window: &SCWindow) -> bool {
    let on_screen = unsafe { window.isOnScreen() };
    let layer = unsafe { window.windowLayer() };
    let frame = unsafe { window.frame() };
    on_screen && layer == 0 && frame.size.height >= 60.0
}
pub(crate) fn own_windows(content: &SCShareableContent) -> Retained<NSArray<SCWindow>> {
    let pid = i32::try_from(std::process::id()).unwrap_or(-1);
    let mut excluded: Vec<Retained<SCWindow>> = Vec::new();
    for window in unsafe { content.windows() }.iter() {
        let Some(owner) = (unsafe { window.owningApplication() }) else {
            continue;
        };
        if unsafe { owner.processID() } == pid {
            excluded.push(window);
        }
    }
    NSArray::from_retained_slice(&excluded)
}
pub(crate) fn resolve_surface(
    content: &SCShareableContent,
    requested: Option<&str>,
) -> Result<ResolvedSurface, CaptureError> {
    let wanted = requested
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(SurfaceRef::parse);
    match wanted {
        Some(SurfaceRef::Window(id)) => resolve_window(content, id),
        Some(SurfaceRef::Display(id)) => resolve_display(content, Some(id)),
        None => resolve_display(content, None),
    }
}
fn resolve_display(
    content: &SCShareableContent,
    requested: Option<u32>,
) -> Result<ResolvedSurface, CaptureError> {
    let displays = unsafe { content.displays() };
    let display = match requested {
        Some(id) => displays
            .iter()
            .find(|display| unsafe { display.displayID() } == id),
        None => displays.iter().next(),
    }
    .ok_or(CaptureError::SurfaceGone)?;
    let excluded = own_windows(content);
    // SAFETY: the display and the excluded-window array are live ScreenCaptureKit objects.
    let filter = unsafe {
        SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            &display,
            &excluded,
        )
    };
    let (width, height) = filter_pixel_size(&filter, unsafe { display.width() }, unsafe {
        display.height()
    });
    Ok(ResolvedSurface {
        filter,
        width,
        height,
    })
}
fn resolve_window(
    content: &SCShareableContent,
    requested: u32,
) -> Result<ResolvedSurface, CaptureError> {
    let window = unsafe { content.windows() }
        .iter()
        .find(|window| unsafe { window.windowID() } == requested)
        .ok_or(CaptureError::SurfaceGone)?;
    // SAFETY: the window is live; a desktop-independent filter captures it alone, so the HUD
    let filter = unsafe {
        SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window)
    };
    let frame = unsafe { window.frame() };
    let (width, height) = filter_pixel_size(
        &filter,
        frame.size.width as isize,
        frame.size.height as isize,
    );
    Ok(ResolvedSurface {
        filter,
        width,
        height,
    })
}
fn filter_pixel_size(
    filter: &SCContentFilter,
    fallback_width: isize,
    fallback_height: isize,
) -> (u32, u32) {
    let rect: CGRect = unsafe { filter.contentRect() };
    let scale = f64::from(unsafe { filter.pointPixelScale() });
    let width = points_to_pixels(rect.size.width, scale);
    let height = points_to_pixels(rect.size.height, scale);
    if width > 0 && height > 0 {
        return (width, height);
    }
    (
        u32::try_from(fallback_width).unwrap_or(0),
        u32::try_from(fallback_height).unwrap_or(0),
    )
}
fn points_to_pixels(points: f64, scale: f64) -> u32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let pixels = (points * scale).round();
    if pixels.is_finite() && pixels > 0.0 {
        u32::try_from(pixels as u64).unwrap_or(u32::MAX)
    } else {
        0
    }
}
pub(crate) fn system_audio_supported() -> bool {
    macos_major_version() >= 13
}
pub(crate) fn permission_warnings(include_webcam: bool) -> Vec<String> {
    let mut warnings = Vec::new();
    if screen_recording_permission() != Permission::Granted {
        warnings.push(
            "Screen Recording is not granted yet; macOS will ask when the take starts.".to_owned(),
        );
    }
    if include_webcam && let Some(fix) = permissions::camera_permission().fix("camera", "Camera") {
        warnings.push(fix);
    }
    warnings
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scaling_permissions_and_audio_gate_match_the_findings() {
        assert_eq!(points_to_pixels(1512.0, 2.0), 3024);
        assert_eq!(points_to_pixels(-10.0, 2.0), 0);
        assert_eq!(points_to_pixels(10.0, 0.0), 10);
        assert_eq!(points_to_pixels(f64::NAN, 2.0), 0);
        let message = permission_error().to_string();
        assert!(
            message.contains("Screen & System Audio Recording"),
            "{message}"
        );
        assert!(looks_like_permission_error("user declined TCCs"));
        assert!(!looks_like_permission_error("timeout"));
        assert_eq!(system_audio_supported(), macos_major_version() >= 13);
    }
}
