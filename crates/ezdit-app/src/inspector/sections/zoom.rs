use super::super::{ContextPanel, Host, Section, pure, widgets};
use crate::ui::section_label;
use ezdit_model::ZoomEffect;
use rune::El;
pub(super) const PICKER_EFFECTS: &[ZoomEffect] = &[
    ZoomEffect::Classic,
    ZoomEffect::Tilt3d,
    ZoomEffect::Float,
    ZoomEffect::Lens,
];
pub(super) const EFFECTS: &[(&str, &str)] = &[
    ("inherit", "Inherit"),
    ("classic", "Classic"),
    ("tilt-3d", "3D"),
    ("float", "Float"),
    ("lens", "Lens"),
];
const _: () = assert!(EFFECTS.len() == PICKER_EFFECTS.len() + 1);
pub(crate) fn general<S: Host>(state: &S) -> El {
    let playhead = state.playhead();
    let effect_index = PICKER_EFFECTS
        .iter()
        .position(|effect| *effect == state.project().zoom_effect())
        .unwrap_or(0);
    let add_segment = move |s: &mut S| {
        let segment = pure::create_zoom_segment(
            playhead,
            pure::ZOOM_DEFAULT_DURATION,
            pure::ZOOM_DEFAULT_SCALE,
        );
        let selected = segment.id.clone();
        let mut next = s.project().zooms.clone().unwrap_or_default();
        next.push(segment);
        s.set_zooms("Add zoom segment", next);
        s.ui_mut().selected_zoom = Some(selected.clone());
        s.ui_mut().open_context(ContextPanel::Zoom(selected));
    };
    let effect_tabs = widgets::tabs(
        state,
        "zoom/default-effect",
        &EFFECTS[1..],
        effect_index,
        |s, index| {
            let effect = PICKER_EFFECTS[index.min(PICKER_EFFECTS.len() - 1)];
            s.edit_project("Zoom effect", move |project| {
                project.set_zoom_effect(effect);
                true
            });
        },
    );
    widgets::section(state, Section::Zoom, None, None, move || {
        widgets::stack(
            8.0,
            vec![
                section_label("ZOOM EFFECT"),
                effect_tabs,
                widgets::action(
                    state,
                    "Add segment here",
                    crate::ui::Variant::Secondary,
                    add_segment,
                ),
                widgets::note(
                    "The effect new zoom segments inherit. Select a segment on the timeline to override its zoom effect — 3D orbits, Float sways handheld and Lens warps optically. All ease back to flat at 1×.",
                ),
            ],
        )
    })
}
