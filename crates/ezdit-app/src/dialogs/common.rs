use crate::theme::palette;
use crate::ui::{
    self, ElExt, Size, Variant, caption, hrow, lbl, mono, spacer, surface_box, surface_col,
    surface_row, vcol,
};
use rune::tok::TextStyle;
use rune::{Color, El, el, row};
pub(crate) fn section(label: impl Into<String>) -> El {
    ui::section_label(label)
}
pub(crate) fn field(label: impl Into<String>, control: El) -> El {
    vcol(4.0)
        .w_full()
        .children([lbl(label, palette().muted).truncate(), control])
}
pub(crate) fn stat(label: impl Into<String>, value: impl Into<String>) -> El {
    let p = palette();
    vcol(4.0).grow(1.0).min_w(0.0).padding(8.0).children([
        caption(label, p.faint).truncate(),
        mono(value, p.ink).truncate(),
    ])
}
pub(crate) fn stat_row(cells: Vec<El>) -> El {
    let p = palette();
    let empty = cells.is_empty();
    let mut strip = row().w_full().radius(6.0).border(1.0, p.line);
    for (index, cell) in cells.into_iter().enumerate() {
        if index > 0 {
            strip = strip.child(el().w(1.0).h_full().fill(p.line));
        }
        strip = strip.child(cell);
    }
    if empty { strip.h(1.0) } else { strip }
}
pub(crate) fn keyed(id: &str, child: El) -> El {
    el().key(id).items_center().child(child)
}
pub(crate) fn note(message: impl Into<String>) -> El {
    let p = palette();
    surface_col(6.0, p.surface, p.line, 9.0, 0.0)
        .w_full()
        .child(caption(message, p.faint).wrap())
}
pub(crate) fn alert(message: impl Into<String>, tone: Color) -> El {
    surface_col(6.0, tone.alpha(0.12), tone.alpha(0.35), 9.0, 0.0)
        .w_full()
        .child(caption(message, tone).wrap())
}
pub(crate) fn dot(tone: Color) -> El {
    el().size(6.0, 6.0).radius(3.0).fill(tone)
}
pub(crate) fn progress_bar(id: &'static str, label: impl Into<String>, ratio: f64) -> El {
    let p = palette();
    let ratio = ratio.clamp(0.0, 1.0);
    let percent = if ratio >= 0.9995 {
        "100%".to_owned()
    } else {
        format!("{:.1}%", ratio * 100.0)
    };
    vcol(6.0)
        .key(id)
        .role("progressbar")
        .label(label)
        .range_value(ratio * 100.0, 0.0, 100.0)
        .w_full()
        .child(
            hrow(0.0)
                .w_full()
                .justify_between()
                .child(mono(percent, p.ink)),
        )
        .child(
            el().w_full().h(4.0).radius(2.0).fill(p.raised).child(
                el().w_frac(ratio as f32)
                    .h(4.0)
                    .radius(2.0)
                    .fill(p.steel)
                    .motion(crate::theme::motion::CONTROL),
            ),
        )
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn option_tile<S: 'static>(
    id: String,
    title: impl Into<String>,
    subtitle: impl Into<String>,
    selected: bool,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let p = palette();
    let title = title.into();
    let mut tile = vcol(2.0)
        .key(id)
        .role("radio")
        .label(title.clone())
        .checked(selected)
        .focusable(enabled)
        .grow(1.0)
        .min_w(0.0)
        .padding(8.0)
        .radius(6.0)
        .fill(if selected { p.steel_soft } else { p.surface })
        .border(1.0, if selected { p.steel_dim } else { p.line })
        .motion(crate::theme::motion::CONTROL)
        .child(lbl(title, [p.ghost, p.ink][enabled as usize]).truncate())
        .child(caption(subtitle, [p.ghost, p.faint][enabled as usize]).truncate());
    if enabled {
        tile = tile
            .hover_fill(p.hover)
            .press_scale(0.99)
            .on_press(move |s| on_press(s));
    }
    tile
}
pub(crate) fn bytes(value: u64) -> String {
    let value = value as f64;
    for (unit, scale, prec) in [
        ("B", 1.0, 0),
        ("KB", 1024.0, 1),
        ("MB", 1024.0_f64.powi(2), 1),
        ("GB", 1024.0_f64.powi(3), 2),
    ] {
        let scaled = value / scale;
        if scaled < 1024.0 || unit == "GB" {
            return format!("{scaled:.prec$} {unit}", prec = prec);
        }
    }
    String::new()
}
pub(crate) fn clock(seconds: f64) -> String {
    let safe = seconds.max(0.0);
    format!(
        "{}:{:02}",
        (safe / 60.0).floor() as u64,
        (safe % 60.0).floor() as u64
    )
}
pub(crate) fn clock_precise(seconds: f64) -> String {
    format!("{:.1}s", seconds.max(0.0))
}
pub(crate) fn eta(seconds: Option<f64>) -> String {
    let Some(value) = seconds.filter(|value| value.is_finite() && *value >= 0.0) else {
        return "estimating…".to_owned();
    };
    if value < 1.0 {
        "almost done".to_owned()
    } else if value < 60.0 {
        format!("{}s left", value.ceil() as u64)
    } else {
        format!(
            "{}m {}s left",
            (value / 60.0).floor() as u64,
            (value % 60.0).ceil() as u64
        )
    }
}
pub(crate) fn faint(text_value: impl Into<String>) -> El {
    caption(text_value, palette().faint)
}
pub(crate) fn faint_mono(text_value: impl Into<String>) -> El {
    mono(text_value, palette().faint)
}
pub(crate) fn meta_row(left: El, right: El) -> El {
    row().w_full().justify_between().child(left).child(right)
}
pub(crate) fn text_field<S: 'static>(
    id: &'static str,
    label: impl Into<String>,
    placeholder: impl Into<String>,
    edit: &rune::edit::TextEdit,
    style: TextStyle,
    on_edit: fn(&mut S) -> &mut rune::edit::TextEdit,
) -> El {
    let p = palette();
    let input = rune::text_input(edit, style)
        .key(id)
        .label(label)
        .grow(1.0)
        .single_line()
        .placeholder(placeholder, p.ghost)
        .on_edit(on_edit);
    surface_box(6.0, p.field, p.line)
        .h(30.0)
        .px(8.0)
        .items_center()
        .child(input)
}
pub(crate) fn footer_row(left: El, right: El) -> El {
    hrow(8.0).w_full().child(left).child(spacer()).child(right)
}
pub(crate) fn keyed_button<S: 'static, M: Clone + 'static>(
    id: &'static str,
    glyph: &'static rune::text::Icon,
    label: impl Into<String>,
    variant: Variant,
    size: Size,
    on: &(impl Fn(&mut S, M) + Clone + 'static),
    msg: M,
) -> El {
    let on = on.clone();
    keyed(
        id,
        ui::button_with_icon(glyph, label, variant, size, move |s| on(s, msg.clone())),
    )
}
pub(crate) fn keyed_plain_button<S: 'static, M: Clone + 'static>(
    id: &'static str,
    label: impl Into<String>,
    variant: Variant,
    size: Size,
    on: &(impl Fn(&mut S, M) + Clone + 'static),
    msg: M,
) -> El {
    let on = on.clone();
    keyed(
        id,
        ui::button(label, variant, size, move |s| on(s, msg.clone())),
    )
}
pub(crate) fn progress_body(
    message: impl Into<String>,
    bar_id: &'static str,
    bar_label: impl Into<String>,
    ratio: f64,
    trailing: El,
    note_text: impl Into<String>,
) -> El {
    let p = palette();
    let note_text = note_text.into();
    let mut body = vcol(14.0)
        .w_full()
        .padding(4.0)
        .child(
            hrow(8.0)
                .w_full()
                .child(dot(p.steel))
                .child(ui::body(message, p.ink).truncate()),
        )
        .child(progress_bar(bar_id, bar_label, ratio))
        .child(trailing);
    if !note_text.is_empty() {
        body = body.child(note(note_text));
    }
    body
}
pub(crate) fn success_body(
    title: impl Into<String>,
    subtitle: impl Into<String>,
    stats: Vec<El>,
    warnings: &[String],
    note_text: impl Into<String>,
) -> El {
    let p = palette();
    let note_text = note_text.into();
    let medallion = surface_box(20.0, p.success_soft, p.success.alpha(0.35))
        .size(40.0, 40.0)
        .centered()
        .child(rune::icon(&crate::icons::Check, 18.0).color(p.success));
    let header = vcol(8.0)
        .w_full()
        .items_center()
        .padding(6.0)
        .children([medallion, ui::body(title, p.ink).truncate()])
        .child(caption(subtitle, p.muted).wrap());
    let mut body = vcol(12.0).w_full().child(header).child(stat_row(stats));
    for warning in warnings {
        body = body.child(alert(warning.clone(), p.warning));
    }
    if !note_text.is_empty() {
        body = body.child(note(note_text));
    }
    body
}
pub(crate) fn status_card(
    id: &'static str,
    label: impl Into<String>,
    glyph: &'static rune::text::Icon,
    badge_text: impl Into<String>,
    tone: Color,
    title: impl Into<String>,
    detail: impl Into<String>,
) -> El {
    let p = palette();
    let badge_text = badge_text.into();
    let mut title_row = hrow(6.0).child(ui::body(title, p.ink).truncate());
    if !badge_text.is_empty() {
        title_row = title_row.child(ui::badge(badge_text, tone));
    }
    let icon_box = surface_box(6.0, p.panel, p.line_strong)
        .size(34.0, 34.0)
        .centered()
        .child(rune::icon(glyph, 15.0).color(p.muted));
    surface_row(6.0, p.surface, p.line, 0.0, 10.0)
        .key(id)
        .role("group")
        .label(label)
        .w_full()
        .padding(10.0)
        .child(icon_box)
        .child(
            vcol(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(title_row)
                .child(caption(detail, p.faint).wrap()),
        )
}
#[cfg(test)]
pub(crate) mod test_support {
    use crate::testkit::{DialogHarness, DialogState};
    use rune::{Runtime, edit::TextEdit};
    pub(crate) fn close<S: DialogState>(state: &mut DialogHarness<S>) {
        state.close();
    }
    pub(crate) fn edit<S: DialogState>(state: &mut DialogHarness<S>) -> &mut TextEdit {
        state.edit()
    }
    pub(crate) fn laid_out<S: 'static>(rt: &Runtime<S>, present: &str, absent: &str) {
        fn keys(list: &str) -> impl Iterator<Item = &str> {
            list.split(',').map(str::trim).filter(|key| !key.is_empty())
        }
        for key in keys(present) {
            assert!(rt.find(key).is_some(), "{key} is laid out");
        }
        for key in keys(absent) {
            assert!(rt.find(key).is_none(), "{key} is not laid out");
        }
    }
}
