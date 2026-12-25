//! Blank project and track constructors.
use crate::ProjectId;
use crate::schema::{Background, Project, Track, TrackKind};
use crate::time;
pub(crate) fn default_background() -> Background {
    Background {
        from: "#0e2a24".to_owned(),
        to: "#070b12".to_owned(),
        ..Background::default()
    }
}
/// Generates a fresh UUID v4 string, the desktop equivalent of `crypto.randomUUID()`.
pub fn fresh_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
/// Builds an empty track. `position` is the 1-based number shown in the name.
pub fn create_track(kind: TrackKind, position: usize, id: Option<crate::TrackId>) -> Track {
    let label = match kind {
        TrackKind::Video => "Video",
        TrackKind::Audio => "Audio",
    };
    Track {
        id: id.unwrap_or_else(|| crate::TrackId::from(fresh_id())),
        kind,
        name: format!("{label} {position}"),
        ..Track::default()
    }
}
/// Creates a blank project stamped with the current time.
pub fn create_empty_project(name: &str) -> Project {
    create_empty_project_at(name, &time::now_iso8601())
}
pub(crate) fn create_empty_project_at(name: &str, now: &str) -> Project {
    let trimmed = name.trim();
    let name = if trimmed.is_empty() {
        "Untitled project"
    } else {
        trimmed
    };
    let mut project = Project::blank(ProjectId::from(fresh_id()), name);
    project.created_at = now.to_owned();
    project.updated_at = now.to_owned();
    project.background = default_background();
    project.tracks = vec![create_track(TrackKind::Video, 1, None)];
    project
}
