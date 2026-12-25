use super::super::{Host, Section, widgets};
use ezdit_model::{Clip, ClipEffects, ClipKind, ClipPatch};
use rune::El;
pub(crate) fn general<S: Host>(state: &S) -> El {
    let project = state.project();
    let is_target = |clip: &Clip| matches!(clip.kind, ClipKind::Screen | ClipKind::Video);
    let clip = state
        .selected_clip()
        .and_then(|id| project.find_clip(&id))
        .filter(|clip| is_target(clip))
        .or_else(|| project.clips().find(|clip| is_target(clip)));
    match clip {
        Some(clip) => view(state, clip),
        None => widgets::note(
            "Import or record a screen take to style the synthetic cursor and its size.",
        ),
    }
}
pub(crate) fn view<S: Host>(state: &S, clip: &Clip) -> El {
    let effects = clip.effects;
    let is_screen = clip.kind == ClipKind::Screen;
    let target = clip.id.clone();
    let cursor = widgets::clip_toggle::<S>(
        &target,
        "Synthetic cursor",
        effects.cursor,
        "Synthetic cursor",
        move |on| ClipPatch {
            effects: Some(ClipEffects {
                cursor: on,
                ..effects
            }),
            ..Default::default()
        },
    );
    let size_slider = widgets::clip_pct_slider(
        state,
        &target,
        (
            "cursor/size",
            "Cursor size",
            effects.cursor_size.unwrap_or(1.0),
            0.2,
            4.0,
            false,
        ),
        "Cursor size",
        move |value| ClipPatch {
            effects: Some(ClipEffects {
                cursor_size: Some(value),
                ..effects
            }),
            ..Default::default()
        },
    );
    let can_regenerate = state.can_regenerate_auto_edit(&target);
    let regen_id = target.clone();
    let regenerate = move |s: &mut S| s.regenerate_auto_edit(&regen_id);
    let reset = Box::new(move |s: &mut S| {
        s.edit_clip(
            "Reset cursor",
            &target,
            ClipPatch {
                effects: Some(ClipEffects {
                    cursor_style: None,
                    cursor_size: None,
                    cursor_idle_hide: None,
                    motion_blur: 0.0,
                    ..effects
                }),
                ..Default::default()
            },
        );
    });
    widgets::section(
        state,
        Section::Cursor,
        None,
        Some(("Reset cursor", reset)),
        move || {
            if is_screen {
                let regen = crate::ui::button(
                    "Auto-zoom from recording",
                    crate::ui::Variant::Secondary,
                    crate::ui::Size::Sm,
                    regenerate,
                )
                .w_full()
                .disabled(!can_regenerate)
                .opacity(if can_regenerate { 1.0 } else { 0.4 });
                widgets::stack(
                    8.0,
                    vec![
                        cursor,
                        size_slider,
                        regen,
                        widgets::note(
                            "Auto-zoom reads cursor telemetry from the recording and replaces the generated zoom blocks, keystroke chips and SFX for this clip. The balanced default cursor (smooth motion, subtle blur, hides after 2s idle) and the size apply to preview and export.",
                        ),
                    ],
                )
            } else {
                widgets::stack(
                    8.0,
                    vec![widgets::note(
                        "The synthetic cursor only applies to screen recordings.",
                    )],
                )
            }
        },
    )
}
