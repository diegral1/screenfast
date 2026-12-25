use super::super::pure;
use super::super::{Host, Section, widgets};
use crate::ui::section_label;
use ezdit_model::{KeystrokeChip, KeystrokePosition, KeystrokeStylePatch};
use rune::{El, edit::TextEdit};
fn pct_handler<S: Host>(
    label: &'static str,
    apply: fn(&mut KeystrokeStylePatch, f64),
) -> impl Fn(&mut S, f64) + 'static {
    move |s, value| {
        let mut patch = KeystrokeStylePatch::default();
        apply(&mut patch, value);
        s.edit_keystroke_style(label, patch);
    }
}
fn raw_handler<S: Host>(
    label: &'static str,
    apply: fn(&mut KeystrokeStylePatch, f64),
) -> impl Fn(&mut S, f32) + 'static {
    move |s, value| {
        let mut patch = KeystrokeStylePatch::default();
        apply(&mut patch, f64::from(value));
        s.edit_keystroke_style(label, patch);
    }
}
fn active_keystroke<S: Host>(state: &S) -> Option<&KeystrokeChip> {
    let blocks = state.project().keystrokes.as_deref().unwrap_or_default();
    let selected = state.ui().selected_keystroke.as_ref();
    blocks
        .iter()
        .find(|block| selected == Some(&block.id))
        .or_else(|| blocks.first())
}
fn edit_keystroke_text<S: Host>(state: &mut S) -> &mut TextEdit {
    if let Some((id, text)) = active_keystroke(state).map(|c| (c.id.clone(), c.text.clone()))
        && state.ui().keystroke_edit_id.as_ref() != Some(&id)
    {
        state.ui_mut().keystroke_edit = TextEdit::new(&text);
        state.ui_mut().keystroke_edit_id = Some(id);
    }
    &mut state.ui_mut().keystroke_edit
}
fn commit_keystroke_text<S: Host>(state: &mut S) {
    let Some(active) = active_keystroke(state).cloned() else {
        return;
    };
    let text = state.ui().keystroke_edit.text.clone();
    let updated = pure::retext_keystroke(&active, &text);
    if updated.text == active.text {
        return;
    }
    let mut next = state.project().keystrokes.clone().unwrap_or_default();
    if let Some(block) = next.iter_mut().find(|block| block.id == active.id) {
        *block = updated;
    }
    state.set_keystrokes("Edit keystroke", next);
}
fn add_keystroke<S: Host>(state: &mut S) {
    let playhead = state.playhead();
    let block = pure::create_keystroke(playhead);
    let id = block.id.clone();
    let text = block.text.clone();
    let mut next = state.project().keystrokes.clone().unwrap_or_default();
    next.push(block);
    state.set_keystrokes("Add keystroke", next);
    state.ui_mut().selected_keystroke = Some(id.clone());
    state.ui_mut().keystroke_edit = TextEdit::new(&text);
    state.ui_mut().keystroke_edit_id = Some(id);
}
pub(crate) fn general<S: Host>(state: &S) -> El {
    let style = state
        .project()
        .keystroke_style
        .clone()
        .unwrap_or_else(pure::default_keystroke_style);
    let blocks = state.project().keystrokes.as_deref().unwrap_or_default();
    let badge = (!blocks.is_empty()).then(|| blocks.len().to_string());
    let toggle = widgets::toggle_row("Keystroke overlay", style.enabled, |s: &mut S, on| {
        s.edit_keystroke_style(
            "Keystroke overlay",
            KeystrokeStylePatch {
                enabled: Some(on),
                ..Default::default()
            },
        );
    });
    let positions = widgets::position_grid(
        state,
        "keys/anchor",
        &widgets::ANCHOR_LABELS,
        Some(style.position.index9()),
        |s: &mut S, index| {
            let position = KeystrokePosition::ALL9
                .get(index)
                .copied()
                .unwrap_or_default();
            s.set_all_keystroke_positions(position);
        },
    );
    let size = widgets::slider(
        state,
        "keys/size",
        "Size",
        style.size as f32,
        12.0,
        64.0,
        "px",
        false,
        raw_handler("Keystroke size", |p, v| p.size = Some(v)),
    );
    let opacity = widgets::pct_slider(
        state,
        "keys/opacity",
        "Opacity",
        style.opacity,
        0.2..1.0,
        false,
        pct_handler("Keystroke opacity", |p, v| p.opacity = Some(v)),
    );
    let margin = widgets::slider(
        state,
        "keys/margin",
        "Space from border",
        style.margin_value() as f32,
        0.0,
        ezdit_model::MAX_EDGE_MARGIN as f32,
        "px",
        false,
        raw_handler("Keystroke space from border", |p, v| {
            p.margin = Some(v.clamp(0.0, ezdit_model::MAX_EDGE_MARGIN))
        }),
    );
    widgets::section(state, Section::Keys, badge, None, move || {
        widgets::stack(
            8.0,
            vec![
                toggle,
                section_label("POSITION — ALL KEYSTROKES"),
                positions,
                size,
                opacity,
                margin,
                widgets::action(
                    state,
                    "Add block at playhead",
                    crate::ui::Variant::Secondary,
                    add_keystroke::<S>,
                ),
                widgets::note(
                    "Chips render in preview and export as a subtle overlay over the recording. Select one on the timeline to edit its text.",
                ),
            ],
        )
    })
}
pub(crate) fn item<S: Host>(state: &S, chip: &KeystrokeChip) -> El {
    let fps = state.project().canvas.fps;
    let owned;
    let active = match active_keystroke(state) {
        Some(active) => active,
        None => {
            owned = chip.clone();
            &owned
        }
    };
    let synced = state.ui().keystroke_edit_id.as_ref() == Some(&active.id);
    let fallback_edit;
    let draft = if synced {
        &state.ui().keystroke_edit
    } else {
        fallback_edit = TextEdit::new(&active.text);
        &fallback_edit
    };
    let text_row = widgets::text_row::<S>(
        draft,
        ("keys/text", "Keystroke text", "Key or shortcut"),
        true,
        draft.text != active.text,
        edit_keystroke_text::<S>,
        commit_keystroke_text::<S>,
    );
    let remove_id = active.id.clone();
    let remove = move |s: &mut S| {
        let mut next = s.project().keystrokes.clone().unwrap_or_default();
        next.retain(|block| block.id != remove_id);
        s.ui_mut().selected_keystroke = None;
        s.ui_mut().keystroke_edit_id = None;
        s.set_keystrokes("Delete keystroke", next);
        s.ui_mut().close_context();
    };
    widgets::section(
        state,
        Section::Keys,
        Some(crate::shell::timecode(active.start, fps)),
        None,
        move || {
            widgets::stack(
                8.0,
                vec![
                    section_label("KEY / SHORTCUT"),
                    text_row,
                    widgets::note(
                        "Drag this chip on the timeline to move it and its edges to retime it.",
                    ),
                    widgets::action(
                        state,
                        "Delete keystroke",
                        crate::ui::Variant::Danger,
                        remove,
                    ),
                ],
            )
        },
    )
}
