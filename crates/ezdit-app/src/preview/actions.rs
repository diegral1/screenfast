use ezdit_core::Size;
use ezdit_editor::preview_gestures;
use ezdit_model::{Clip, ClipId, ClipKind, Project, Store, Transform};
fn is_video(clip: &Clip) -> bool {
    matches!(
        clip.kind,
        ClipKind::Screen | ClipKind::Webcam | ClipKind::Video | ClipKind::Image
    )
}
fn area(clip: &Clip) -> f64 {
    let rect = preview_gestures::effective_rect(&clip.transform);
    rect.width.max(0.0) * rect.height.max(0.0)
}
pub(crate) fn largest_video_clip(project: &Project, time: f64) -> Option<Clip> {
    fn largest<'a>(clips: impl Iterator<Item = &'a Clip>) -> Option<Clip> {
        clips
            .filter(|clip| is_video(clip))
            .max_by(|a, b| area(a).total_cmp(&area(b)))
            .cloned()
    }
    let visible = preview_gestures::visible_clips(project, time);
    largest(visible.iter()).or_else(|| largest(project.tracks.iter().flat_map(|t| t.clips.iter())))
}
fn canvas(store: &Store) -> Size {
    let project = store.project();
    Size::new(
        f64::from(project.canvas.width.max(1)),
        f64::from(project.canvas.height.max(1)),
    )
}
fn canvas_op(
    store: &mut Store,
    time: f64,
    label: &'static str,
    place: impl Fn(&Clip, Size) -> Transform,
) -> bool {
    let Some(clip) = largest_video_clip(store.project(), time) else {
        return false;
    };
    let transform = place(&clip, canvas(store));
    apply(store, &clip.id, transform, label)
}
pub(crate) fn center_canvas(store: &mut Store, time: f64) -> bool {
    canvas_op(store, time, "Center canvas", |clip, canvas| Transform {
        x: (canvas.width - clip.transform.width) / 2.0,
        y: (canvas.height - clip.transform.height) / 2.0,
        ..clip.transform
    })
}
pub(crate) fn fill_canvas(store: &mut Store, time: f64) -> bool {
    fit_canvas(store, time)
}
pub(crate) fn fit_canvas(store: &mut Store, time: f64) -> bool {
    canvas_op(store, time, "Fill canvas", |clip, canvas| {
        let source_width = positive(clip.transform.width, canvas.width);
        let source_height = positive(clip.transform.height, canvas.height);
        let scale = (canvas.width / source_width).max(canvas.height / source_height);
        let (width, height) = (source_width * scale, source_height * scale);
        Transform {
            x: (canvas.width - width) / 2.0,
            y: (canvas.height - height) / 2.0,
            width,
            height,
            scale: 1.0,
            rotation: 0.0,
            radius: 0.0,
            opacity: clip.transform.opacity,
        }
    })
}
fn positive(value: f64, fallback: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    }
}
fn apply(store: &mut Store, id: &ClipId, transform: Transform, label: &'static str) -> bool {
    let id = id.clone();
    store.execute(
        label,
        Box::new(move |project| {
            for track in &mut project.tracks {
                for clip in &mut track.clips {
                    if clip.id == id && clip.transform != transform {
                        clip.transform = transform;
                        return true;
                    }
                }
            }
            false
        }),
    )
}
