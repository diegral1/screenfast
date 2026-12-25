//! The built-in demo project: a 27-second 1080p60 stage with screen, webcam and narration.
use crate::ProjectId;
use crate::schema::{
    Background, Clip, ClipEffects, ClipKind, MaskShape, MaskStyle, Project, Shadow, Track,
    TrackKind, Transform,
};
pub(crate) const DEMO_PROJECT_ID: &str = "demo";
fn transform(x: f64, y: f64, width: f64, height: f64, radius: f64) -> Transform {
    Transform {
        x,
        y,
        width,
        height,
        radius,
        ..Transform::default()
    }
}
fn track(id: &str, kind: TrackKind, name: &str, muted: bool, clips: Vec<Clip>) -> Track {
    Track {
        id: crate::TrackId::from(id),
        kind,
        name: name.to_owned(),
        muted,
        clips,
        ..Track::default()
    }
}
fn clip(id: &str, name: &str, kind: ClipKind, transform: Transform) -> Clip {
    let effects = ClipEffects {
        cursor: kind == ClipKind::Screen,
        ..ClipEffects::default()
    };
    Clip {
        id: crate::ClipId::from(id),
        name: name.to_owned(),
        kind,
        duration: 27.0,
        transform,
        volume: 1.0,
        fade_in: 0.15,
        fade_out: 0.15,
        effects,
        ..Clip::default()
    }
}
/// Creates the demo project shown on first launch.
pub fn create_demo_project() -> Project {
    let mut webcam = clip(
        "clip-webcam",
        "Webcam",
        ClipKind::Webcam,
        transform(1_512.0, 672.0, 360.0, 360.0, 18.0),
    );
    webcam.mask = Some(MaskStyle {
        shape: MaskShape::Circle,
        feather: Some(2.0),
        border_width: Some(3.0),
        border_color: Some("#ffffff".to_owned()),
        ..MaskStyle::default()
    });
    webcam.shadow = Some(Shadow {
        opacity: Some(0.45),
        ..Shadow::default()
    });
    let mut project = Project::blank(ProjectId::from(DEMO_PROJECT_ID), "Demo — Ship faster");
    project.created_at = "2026-01-01T00:00:00.000Z".to_owned();
    project.updated_at = "2026-01-01T00:00:00.000Z".to_owned();
    project.background = Background {
        from: "#151513".to_owned(),
        to: "#10100f".to_owned(),
        padding: Some(0.0),
        ..Background::default()
    };
    let screen = clip(
        "clip-screen",
        "Screen recording",
        ClipKind::Screen,
        transform(0.0, 0.0, 1_920.0, 1_080.0, 0.0),
    );
    let mic = clip(
        "clip-mic",
        "Narration",
        ClipKind::Audio,
        transform(0.0, 0.0, 0.0, 0.0, 18.0),
    );
    project.tracks = vec![
        track(
            "track-webcam",
            TrackKind::Video,
            "Webcam",
            false,
            vec![webcam],
        ),
        track(
            "track-screen",
            TrackKind::Video,
            "Screen",
            false,
            vec![screen],
        ),
        track(
            "track-mic",
            TrackKind::Audio,
            "Microphone",
            false,
            vec![mic],
        ),
        track(
            "track-system",
            TrackKind::Audio,
            "System audio",
            true,
            Vec::new(),
        ),
    ];
    project.zooms = Some(Vec::new());
    project
}
