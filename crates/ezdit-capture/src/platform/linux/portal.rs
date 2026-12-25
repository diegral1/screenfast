//! The xdg-desktop-portal ScreenCast session.
use crate::CaptureError;
use crate::platform::linux::cursor::CursorMetadataMode;
use ashpd::desktop::ResponseError;
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, Session};
use std::os::fd::OwnedFd;
use std::time::Duration;
use tracing::{debug, info};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PortalSource {
    Monitor,
    Window,
    Any,
}
impl PortalSource {
    const fn as_source_type(self) -> SourceType {
        match self {
            Self::Monitor => SourceType::MONITOR,
            Self::Window => SourceType::WINDOW,
            Self::Any => SourceType::MONITOR.union(SourceType::WINDOW),
        }
    }
}
pub(crate) struct PortalStream {
    pub(crate) node_id: u32,
    pub(crate) origin: (i32, i32),
    pub(crate) size: (i32, i32),
    pub(crate) fd: OwnedFd,
    pub(crate) cursor_mode: CursorMetadataMode,
    pub(crate) _proxy: Screencast,
    pub(crate) _session: Session<Screencast>,
}
pub(crate) async fn open(source: PortalSource) -> Result<PortalStream, CaptureError> {
    let proxy = Screencast::new()
        .await
        .map_err(|error| portal_error("the screen picker could not open", &error))?;
    let available = proxy
        .available_cursor_modes()
        .await
        .unwrap_or(CursorMode::EMBEDDED);
    let cursor_mode = select_cursor_mode(available);
    debug!(
        "portal cursor modes {:#b}, using {:?}",
        available.bits(),
        cursor_mode
    );
    let session = proxy
        .create_session(Default::default())
        .await
        .map_err(|error| portal_error("the screen picker could not open", &error))?;
    proxy
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_cursor_mode(cursor_mode)
                .set_sources(source.as_source_type())
                .set_multiple(false)
                .set_restore_token(None)
                .set_persist_mode(PersistMode::DoNot),
        )
        .await
        .map_err(|error| portal_error("the screen picker could not open", &error))?;
    let response = tokio::time::timeout(
        Duration::from_secs(180),
        proxy.start(&session, None, Default::default()),
    )
    .await
    .map_err(|_| CaptureError::start("the screen picker did not answer for three minutes. Close it and start the take again."
                .to_owned()))?
    .map_err(|error| portal_error("the screen picker could not open", &error))?
    .response()
    .map_err(|error| portal_error("the screen picker could not start the stream", &error))?;
    let stream = response
        .streams()
        .first()
        .ok_or_else(|| CaptureError::start("the desktop shared no screen or window. Pick one in the system dialog and try again."
                    .to_owned()))?
        .to_owned();
    let fd = proxy
        .open_pipe_wire_remote(&session, Default::default())
        .await
        .map_err(|error| portal_error("the screen stream could not open", &error))?;
    let origin = stream.position().unwrap_or((0, 0));
    let size = stream.size().unwrap_or((0, 0));
    info!(
        node = stream.pipe_wire_node_id(),
        ?origin,
        ?size,
        "portal screen-cast stream ready"
    );
    Ok(PortalStream {
        node_id: stream.pipe_wire_node_id(),
        origin,
        size,
        fd,
        cursor_mode: cursor_metadata_mode(cursor_mode),
        _proxy: proxy,
        _session: session,
    })
}
pub(crate) const fn select_cursor_mode(available: CursorMode) -> CursorMode {
    if available.contains(CursorMode::METADATA) {
        CursorMode::METADATA
    } else if available.contains(CursorMode::HIDDEN) {
        CursorMode::HIDDEN
    } else {
        CursorMode::EMBEDDED
    }
}
pub(crate) const fn cursor_metadata_mode(mode: CursorMode) -> CursorMetadataMode {
    if mode.contains(CursorMode::METADATA) {
        CursorMetadataMode::Metadata
    } else if mode.contains(CursorMode::HIDDEN) {
        CursorMetadataMode::Hidden
    } else {
        CursorMetadataMode::Embedded
    }
}
fn portal_error(action: &str, error: &ashpd::Error) -> CaptureError {
    match error {
        ashpd::Error::Response(ResponseError::Cancelled) => CaptureError::Cancelled,
        ashpd::Error::PortalNotFound(_) | ashpd::Error::Portal(_) => CaptureError::permission(
            "your desktop's screen-sharing service is not running. Install \
                      xdg-desktop-portal for your desktop (and log in to a desktop session), then \
                      start the take again."
                .to_owned(),
        ),
        other => CaptureError::start(format!(
            "{action}: {other}. Check that xdg-desktop-portal is installed, then try again."
        )),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_modes_and_source_flags_follow_the_negotiation() {
        let all = CursorMode::METADATA | CursorMode::HIDDEN | CursorMode::EMBEDDED;
        assert_eq!(select_cursor_mode(all), CursorMode::METADATA);
        assert_eq!(
            select_cursor_mode(CursorMode::HIDDEN | CursorMode::EMBEDDED),
            CursorMode::HIDDEN
        );
        assert_eq!(
            select_cursor_mode(CursorMode::empty()),
            CursorMode::EMBEDDED
        );
        assert_eq!(
            cursor_metadata_mode(CursorMode::METADATA),
            CursorMetadataMode::Metadata
        );
        assert_eq!(
            cursor_metadata_mode(CursorMode::HIDDEN),
            CursorMetadataMode::Hidden
        );
        assert_eq!(
            cursor_metadata_mode(CursorMode::EMBEDDED),
            CursorMetadataMode::Embedded
        );
        assert_eq!(PortalSource::Window.as_source_type(), SourceType::WINDOW);
        assert!(
            PortalSource::Any
                .as_source_type()
                .contains(SourceType::MONITOR | SourceType::WINDOW)
        );
    }
}
