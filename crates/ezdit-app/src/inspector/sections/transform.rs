use super::super::{Host, Section, widgets};
use ezdit_model::{Clip, TransformPatch};
use rune::El;
pub(crate) fn view<S: Host>(state: &S, clip: &Clip) -> El {
    let target = clip.id.clone();
    let opacity_id = target.clone();
    let opacity = widgets::pct_slider(
        state,
        "transform/opacity",
        "Opacity",
        clip.transform.opacity,
        0.0..1.0,
        false,
        move |s, value| {
            s.edit_transform(
                "Opacity",
                &opacity_id,
                TransformPatch {
                    opacity: Some(value),
                    ..Default::default()
                },
            );
        },
    );
    let reset = Box::new(move |s: &mut S| {
        s.edit_transform(
            "Reset transform",
            &target,
            TransformPatch {
                rotation: Some(0.0),
                opacity: Some(1.0),
                ..Default::default()
            },
        );
    });
    widgets::section(
        state,
        Section::Transform,
        None,
        Some(("Reset transform", reset)),
        move || {
            widgets::stack(
                6.0,
                vec![
                    opacity,
                    widgets::note(
                        "Drag the layer on the preview to move it; drag a corner to resize (hold Shift to keep its aspect ratio).",
                    ),
                ],
            )
        },
    )
}
