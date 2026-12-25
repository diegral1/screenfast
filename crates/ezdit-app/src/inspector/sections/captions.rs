use super::super::pure;
use super::super::{Host, Section, widgets};
use crate::ui::{ElExt, caption, hairline, hrow, section_label, surface_box, vcol};
use ezdit_model::{
    CAPTION_PRESETS, Caption, CaptionFont, CaptionPatch, CaptionPosition, CaptionPreset,
    CaptionStyle,
};
use rune::{El, el, text};
use rune::{edit::TextEdit, tok::TextStyle};
use std::rc::Rc;
const FONTS: &[(&str, &str)] = &[("sans", "Sans"), ("serif", "Serif"), ("mono", "Mono")];
const FONT_KINDS: [CaptionFont; 3] = [CaptionFont::Sans, CaptionFont::Serif, CaptionFont::Mono];
fn font_index(font: CaptionFont) -> usize {
    FONT_KINDS
        .iter()
        .position(|kind| *kind == font)
        .unwrap_or_default()
}
fn font_at(index: usize) -> CaptionFont {
    FONT_KINDS.get(index).copied().unwrap_or_default()
}
fn style_patch<S: Host>(state: &mut S, base: &CaptionStyle, edit: impl FnOnce(&mut CaptionStyle)) {
    let mut next = base.clone();
    edit(&mut next);
    state.set_all_caption_style(next);
}
fn active_caption<S: Host>(state: &S) -> Option<&Caption> {
    let captions = &state.project().captions;
    let selected = state.ui().selected_caption.as_ref();
    captions
        .iter()
        .find(|caption| selected == Some(&caption.id))
        .or_else(|| captions.iter().min_by(|a, b| a.start.total_cmp(&b.start)))
}
fn edit_caption_text<S: Host>(state: &mut S) -> &mut TextEdit {
    if let Some((id, text)) = active_caption(state).map(|c| (c.id.clone(), c.text.clone()))
        && state.ui().caption_edit_id.as_ref() != Some(&id)
    {
        state.ui_mut().caption_edit = TextEdit::new(&text);
        state.ui_mut().caption_edit_id = Some(id);
    }
    &mut state.ui_mut().caption_edit
}
fn commit_caption_text<S: Host>(state: &mut S) {
    let Some(active) = active_caption(state).cloned() else {
        return;
    };
    let text = state.ui().caption_edit.text.clone();
    let next = pure::retext_caption(&active, &text);
    if next.text == active.text {
        return;
    }
    state.edit_caption(
        "Edit caption",
        &next.id,
        CaptionPatch {
            text: Some(next.text),
            words: Some(next.words),
            ..Default::default()
        },
    );
}
fn add_caption<S: Host>(state: &mut S) {
    let playhead = state.playhead();
    let mut caption = pure::create_caption(playhead);
    caption.style = state.project().caption_style();
    let id = caption.id.clone();
    let text = caption.text.clone();
    let mut next = state.project().captions.clone();
    next.push(caption);
    state.set_captions("Add caption", next);
    state.ui_mut().selected_caption = Some(id.clone());
    state.ui_mut().caption_edit = TextEdit::new(&text);
    state.ui_mut().caption_edit_id = Some(id);
}
fn generate_button<S: Host>() -> El {
    crate::ui::button(
        "Generate captions",
        crate::ui::Variant::Secondary,
        crate::ui::Size::Sm,
        |s: &mut S| s.open_captions(),
    )
    .key("captions/generate")
    .w_full()
}
fn preset_color(hex: &str, opacity: Option<f64>) -> rune::Color {
    let color = rune::color::hex(hex).unwrap_or_default();
    match opacity {
        Some(opacity) => color.alpha(opacity.clamp(0.0, 1.0) as f32),
        None => color,
    }
}
fn preset_card<S: Host>(preset: &'static CaptionPreset, selected: bool) -> El {
    let p = crate::theme::palette();
    let plate = preset_color(preset.background_color, Some(preset.background_opacity));
    let ink = preset_color(preset.text_color, None);
    let accent = preset_color(preset.highlight_color, None);
    let outline = preset.outline_color.map(|hex| preset_color(hex, None));
    let outline_width = preset
        .outline_width
        .filter(|width| *width > 0.0)
        .map_or(0.0, |width| (width as f32).clamp(0.5, 2.5));
    let radius = (preset.background_radius as f32).clamp(0.0, 12.0);
    let mut sample_style = TextStyle::new(14.0, preset.font_weight as f32);
    if preset.font == CaptionFont::Mono {
        sample_style = sample_style.mono();
    }
    let sample = surface_box(radius, plate, outline.unwrap_or_default())
        .border(outline_width, outline.unwrap_or_default())
        .px(8.0)
        .py(4.0)
        .child(text("Aa Hello").font(sample_style).color(ink));
    let legend = hrow(5.0)
        .child(el().size(10.0, 3.0).radius(1.5).fill(accent))
        .child(caption(preset.name, if selected { p.ink } else { p.faint }).truncate());
    vcol(5.0)
        .key(format!("captions/preset/{}", preset.id))
        .role("radio")
        .label(preset.name)
        .help(preset.name)
        .checked(selected)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .padding(6.0)
        .items_center()
        .surface(8.0, p.sunken, if selected { p.bone } else { p.line })
        .border(
            if selected { 1.5 } else { 1.0 },
            if selected { p.bone } else { p.line },
        )
        .hover_fill(p.hover)
        .on_press(move |s: &mut S| s.set_all_caption_preset(preset))
        .children([sample, legend])
}
fn preset_cards<S: Host>(style: &CaptionStyle) -> El {
    let mut grid = vcol(6.0).w_full();
    for pair in CAPTION_PRESETS.chunks(2) {
        let mut row_el = hrow(6.0).w_full();
        for preset in pair {
            row_el = row_el.child(preset_card::<S>(preset, preset.matches(style)));
        }
        grid = grid.child(row_el);
    }
    vcol(6.0)
        .w_full()
        .children([section_label("STYLE PRESETS"), grid])
}
fn style_controls<S: Host>(state: &S, style: &CaptionStyle) -> El {
    let base = Rc::new(style.clone());
    let font_base = Rc::clone(&base);
    let fonts = widgets::tabs(
        state,
        "captions/font",
        FONTS,
        font_index(style.font),
        move |s, index| style_patch(s, &font_base, |st| st.font = font_at(index)),
    );
    let size_base = Rc::clone(&base);
    let size = widgets::scrub_row(
        state,
        "captions/size",
        "Size",
        style.size,
        16.0,
        96.0,
        1.0,
        "px",
        move |s, value| style_patch(s, &size_base, |st| st.size = value),
    );
    let margin_base = Rc::clone(&base);
    let margin = widgets::scrub_row(
        state,
        "captions/margin",
        "Space from border",
        style.margin_value(),
        0.0,
        ezdit_model::MAX_EDGE_MARGIN,
        1.0,
        "px",
        move |s, value| {
            style_patch(s, &margin_base, |st| {
                st.margin = Some(value.clamp(0.0, ezdit_model::MAX_EDGE_MARGIN));
            });
        },
    );
    let highlight_base = Rc::clone(&base);
    let highlight = widgets::toggle_row(
        "Highlight current word",
        style.highlight_word,
        move |s: &mut S, on| style_patch(s, &highlight_base, |st| st.highlight_word = on),
    );
    widgets::stack(
        8.0,
        vec![
            preset_cards::<S>(style),
            hairline(),
            section_label("TYPOGRAPHY"),
            fonts,
            size,
            margin,
            highlight,
        ],
    )
}
fn global_caption_anchor(captions: &[Caption]) -> Option<usize> {
    let first = captions.first()?;
    if captions.iter().any(|caption| caption.placement().is_some()) {
        return None;
    }
    let position = pure::resolve_caption_style(first).position;
    captions
        .iter()
        .all(|caption| pure::resolve_caption_style(caption).position == position)
        .then(|| position.index9())
}
pub(crate) fn general<S: Host>(state: &S) -> El {
    let project = state.project();
    let count = project.captions.len();
    let badge = (count > 0).then(|| count.to_string());
    let grid = widgets::position_grid(
        state,
        "captions/anchor",
        &widgets::ANCHOR_LABELS,
        global_caption_anchor(&project.captions),
        |s: &mut S, index| {
            let position = CaptionPosition::ALL9
                .get(index)
                .copied()
                .unwrap_or_default();
            s.set_all_caption_positions(position);
        },
    );
    let controls = style_controls(state, &pure::global_caption_style(project));
    widgets::section(state, Section::Captions, badge, None, move || {
        let mut items = vec![
            generate_button::<S>(),
            widgets::action(
                state,
                "Add caption",
                crate::ui::Variant::Secondary,
                add_caption::<S>,
            ),
        ];
        if count > 0 {
            items.push(section_label("POSITION — ALL CAPTIONS"));
            items.push(grid);
            items.push(widgets::note("Applies to every caption and clears individual drags. Drag one caption on the preview to override just that one."));
        }
        items.push(hairline());
        items.push(section_label("STYLE — ALL CAPTIONS"));
        items.push(controls);
        if count == 0 {
            items.push(widgets::note("No captions yet. Add one at the playhead, or generate word-level captions from the timeline audio with Hex. The style above becomes the default new captions inherit."));
        }
        widgets::stack(8.0, items)
    })
}
pub(crate) fn item<S: Host>(state: &S, active: &Caption) -> El {
    let synced = state.ui().caption_edit_id.as_ref() == Some(&active.id);
    let fallback_edit;
    let draft = if synced {
        &state.ui().caption_edit
    } else {
        fallback_edit = TextEdit::new(&active.text);
        &fallback_edit
    };
    let text_row = widgets::text_row::<S>(
        draft,
        ("captions/text", "Caption text", "Caption text"),
        false,
        draft.text != active.text,
        edit_caption_text::<S>,
        commit_caption_text::<S>,
    );
    let remove_id = active.id.clone();
    let remove = move |s: &mut S| {
        let mut next = s.project().captions.clone();
        next.retain(|caption| caption.id != remove_id);
        s.set_captions("Delete caption", next);
        s.ui_mut().selected_caption = None;
        s.ui_mut().caption_edit_id = None;
        s.ui_mut().close_context();
    };
    widgets::section(
        state,
        Section::Captions,
        Some(crate::shell::timecode(
            active.start,
            state.project().canvas.fps,
        )),
        None,
        move || {
            widgets::stack(
                8.0,
                vec![
                    section_label("TEXT"),
                    text_row,
                    widgets::note(
                        "Style comes from the global Captions card. Drag this block on the timeline to move it and its edges to retime it.",
                    ),
                    widgets::action(state, "Delete caption", crate::ui::Variant::Danger, remove),
                ],
            )
        },
    )
}
