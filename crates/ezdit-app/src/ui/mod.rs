use crate::icons;
use crate::theme::{motion, palette};
use rune::tok::{TextStyle, type_};
use rune::{Color, El, Phase, Side, Spring, Transition, col, el, icon, row, text};
use std::cell::RefCell;
pub(crate) trait ElExt: Sized {
    fn centered(self) -> El;
    fn surface(self, radius: f32, fill: Color, border: Color) -> El;
    fn trunc_grow(self) -> El;
    fn irow(self, k: impl Into<String>, role: &'static str, l: impl Into<String>, h: f32) -> El;
    fn bar(self, h: f32, px: f32) -> El;
}
impl ElExt for El {
    fn centered(self) -> El {
        self.items_center().justify_center()
    }
    fn surface(self, radius: f32, fill: Color, border: Color) -> El {
        self.radius(radius).fill(fill).border(1.0, border)
    }
    fn trunc_grow(self) -> El {
        self.grow(1.0).min_w(0.0).truncate()
    }
    fn irow(self, k: impl Into<String>, role: &'static str, l: impl Into<String>, h: f32) -> El {
        let k = k.into();
        let s = if k.is_empty() { self } else { self.key(k) };
        s.role(role).label(l).focusable(true).h(h).items_center()
    }
    fn bar(self, h: f32, px: f32) -> El {
        self.w_full().h(h).px(px).items_center().justify_between()
    }
}
pub(crate) fn lbl(s: impl Into<String>, c: Color) -> El {
    text(s.into()).font(type_::LABEL).color(c)
}
pub(crate) fn body(s: impl Into<String>, c: Color) -> El {
    text(s.into()).font(type_::BODY).color(c)
}
pub(crate) fn title(s: impl Into<String>, c: Color) -> El {
    text(s.into()).font(type_::TITLE).color(c)
}
pub(crate) fn mono(s: impl Into<String>, c: Color) -> El {
    text(s.into())
        .font(TextStyle::new(11.0, 480.0).mono())
        .color(c)
}
pub(crate) fn caption(s: impl Into<String>, c: Color) -> El {
    text(s.into()).font(TextStyle::new(10.5, 420.0)).color(c)
}
pub(crate) fn hrow(gap: f32) -> El {
    row().items_center().gap(gap)
}
pub(crate) fn vcol(gap: f32) -> El {
    col().gap(gap)
}
pub(crate) fn surface_box(radius: f32, fill: Color, border: Color) -> El {
    el().surface(radius, fill, border)
}
pub(crate) fn surface_col(radius: f32, fill: Color, border: Color, pad: f32, gap: f32) -> El {
    col().surface(radius, fill, border).padding(pad).gap(gap)
}
pub(crate) fn surface_row(radius: f32, fill: Color, border: Color, px: f32, gap: f32) -> El {
    row()
        .surface(radius, fill, border)
        .px(px)
        .items_center()
        .gap(gap)
}
pub(crate) fn h_divider(color: Color) -> El {
    el().w_full().h(1.0).fill(color)
}
pub(crate) fn v_divider(h: f32, color: Color) -> El {
    el().w(1.0).h(h).fill(color)
}
pub(crate) fn spacer() -> El {
    el().grow(1.0)
}
fn txt(s: impl Into<String>, style: TextStyle, c: Color) -> El {
    text(s.into()).font(style).color(c)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Variant {
    Primary,
    Secondary,
    Ghost,
    Danger,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Size {
    Sm,
    Lg,
}
impl Size {
    fn metrics(self) -> (f32, f32, TextStyle) {
        match self {
            Size::Sm => (24.0, 9.0, TextStyle::new(11.0, 480.0)),
            Size::Lg => (36.0, 16.0, TextStyle::new(13.0, 520.0)),
        }
    }
}
fn variant_colors(variant: Variant) -> (Color, Color, Color, Color) {
    let p = palette();
    match variant {
        Variant::Primary => (p.bone, p.bone_ink, p.bone_hover, p.bone),
        Variant::Secondary => (p.raised, p.ink, p.hover, p.overlay),
        Variant::Ghost => (Color::default(), p.muted, p.raised, p.hover),
        Variant::Danger => (p.danger_soft, p.danger_ink, p.danger, p.danger),
    }
}
fn base_button<S: 'static>(
    variant: Variant,
    size: Size,
    label: String,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let (bg, _fg, hover, press) = variant_colors(variant);
    let (h, px, _) = size.metrics();
    el().irow("", "button", label, h)
        .px(px)
        .radius(if h >= 34.0 { 9.0 } else { 7.0 })
        .centered()
        .gap(6.0)
        .fill(bg)
        .hover_fill(hover)
        .press_fill(press)
        .press_scale(0.985)
        .motion(motion::CONTROL)
        .on_press(move |s| on_press(s))
}
fn themed_button<S: 'static>(
    variant: Variant,
    size: Size,
    glyph: Option<&'static rune::text::Icon>,
    label: String,
    icon_only: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let (_, fg, _, _) = variant_colors(variant);
    let (h, _, style) = size.metrics();
    let mut btn = base_button(variant, size, label.clone(), on_press);
    if icon_only {
        btn = btn.help(label).w(h).px(0.0);
        if let Some(glyph) = glyph {
            btn = btn.child(icon(glyph, if h >= 34.0 { 17.0 } else { 15.0 }).color(fg));
        }
    } else {
        if let Some(glyph) = glyph {
            let glyph_size = if size == Size::Sm { 13.0 } else { 15.0 };
            btn = btn.child(icon(glyph, glyph_size).color(fg));
        }
        btn = btn.child(txt(label, style, fg).truncate());
    }
    btn
}
pub(crate) fn button<S: 'static>(
    label: impl Into<String>,
    variant: Variant,
    size: Size,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    themed_button(variant, size, None, label.into(), false, on_press)
}
pub(crate) fn button_with_icon<S: 'static>(
    glyph: &'static rune::text::Icon,
    label: impl Into<String>,
    variant: Variant,
    size: Size,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    themed_button(variant, size, Some(glyph), label.into(), false, on_press)
}
pub(crate) fn icon_button<S: 'static>(
    glyph: &'static rune::text::Icon,
    label: impl Into<String>,
    size: Size,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let ghost = Variant::Ghost;
    themed_button(ghost, size, Some(glyph), label.into(), true, on_press)
}
pub(crate) fn badge(label: impl Into<String>, tone: Color) -> El {
    surface_row(4.0, tone.alpha(0.14), Color::default(), 6.0, 0.0)
        .min_w(0.0)
        .h(18.0)
        .child(txt(label, TextStyle::new(10.0, 560.0), tone).truncate())
}
pub(crate) fn kbd(label: impl Into<String>) -> El {
    let p = palette();
    surface_box(3.0, p.sunken, p.line_strong)
        .h(17.0)
        .min_w(17.0)
        .px(4.0)
        .centered()
        .child(txt(label, TextStyle::new(9.5, 540.0).mono(), p.faint))
}
pub(crate) fn hairline() -> El {
    h_divider(palette().line)
}
pub(crate) fn section_label(label: impl Into<String>) -> El {
    let t = txt(
        label,
        TextStyle::new(10.0, 600.0).tracking(0.9),
        palette().faint,
    );
    t.truncate()
}
pub(crate) fn toggle<S: 'static>(
    label: impl Into<String>,
    checked: bool,
    on_change: impl Fn(&mut S, bool) + 'static,
) -> El {
    let p = palette();
    let label = label.into();
    let knob = surface_box(7.0, [p.muted, p.bone][checked as usize], Color::default())
        .key(format!("toggle-knob/{label}"))
        .size(14.0, 14.0)
        .motion(Spring::new(0.24, 0.14));
    let track = row()
        .irow(format!("toggle/{label}"), "switch", label.clone(), 18.0)
        .checked(checked)
        .w(32.0)
        .padding(2.0)
        .radius(9.0)
        .fill(if checked { p.steel } else { p.raised })
        .hover_border(p.line_control)
        .motion(motion::CONTROL);
    let track = if checked {
        track.justify_end()
    } else {
        track.justify_start()
    };
    let track = track.child(knob).on_press(move |s| on_change(s, !checked));
    hrow(8.0)
        .min_w(0.0)
        .children([track, body(label, p.ink).trunc_grow()])
}
pub(crate) fn segmented_with_prefix<S: 'static>(
    key_prefix: &'static str,
    items: &[&'static str],
    selected: usize,
    on_select: impl Fn(&mut S, usize) + 'static,
) -> El {
    let p = palette();
    let on_select = std::rc::Rc::new(on_select);
    let mut group = surface_row(8.0, p.sunken, p.line, 0.0, 2.0)
        .role("radiogroup")
        .w_full()
        .min_w(0.0)
        .padding(2.0);
    for (index, label) in items.iter().enumerate() {
        let active = index == selected;
        let select = std::rc::Rc::clone(&on_select);
        let seg_fill = [Color::default(), p.raised][active as usize];
        let seg = surface_box(6.0, seg_fill, Color::default())
            .irow(format!("{key_prefix}/{index}"), "radio", *label, 24.0)
            .checked(active)
            .grow(1.0)
            .min_w(0.0)
            .px(9.0)
            .centered()
            .hover_fill([p.hover, p.raised][active as usize])
            .motion(motion::CONTROL)
            .on_press(move |s| select(s, index))
            .child(lbl(*label, [p.faint, p.ink][active as usize]).truncate());
        group = group.child(seg);
    }
    group
}
thread_local! {
    static POPUP_LAYER: RefCell<Option<Vec<El>>> = const { RefCell::new(None) };
}
pub(crate) fn with_popup_layer<T>(build: impl FnOnce() -> T) -> (T, Vec<El>) {
    let previous = POPUP_LAYER.with(|slot| slot.borrow_mut().replace(Vec::new()));
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(build));
    let layer = POPUP_LAYER.with(|slot| slot.borrow_mut().take());
    POPUP_LAYER.with(|slot| *slot.borrow_mut() = previous);
    (
        built.unwrap_or_else(|e| std::panic::resume_unwind(e)),
        layer.unwrap_or_default(),
    )
}
pub(crate) fn popup_layer_active() -> bool {
    POPUP_LAYER.with(|slot| slot.borrow().is_some())
}
pub(crate) fn popup(element: El) -> Option<El> {
    POPUP_LAYER.with(|slot| match slot.borrow_mut().as_mut() {
        Some(layer) => {
            layer.push(element);
            None
        }
        None => Some(element),
    })
}
pub(crate) fn select_owned<S: 'static>(
    id: &'static str,
    value: impl AsRef<str>,
    options: &[impl AsRef<str>],
    open: bool,
    on_toggle: impl Fn(&mut S) + 'static,
    on_select: impl Fn(&mut S, usize) + 'static,
    on_close: impl Fn(&mut S) + 'static,
) -> El {
    let owned: Vec<String> = options.iter().map(|o| o.as_ref().to_owned()).collect();
    select_core(
        id,
        value.as_ref().to_owned(),
        owned,
        open,
        on_toggle,
        on_select,
        std::rc::Rc::new(on_close),
    )
}
fn select_core<S: 'static>(
    id: &'static str,
    value: String,
    options: Vec<String>,
    open: bool,
    on_toggle: impl Fn(&mut S) + 'static,
    on_select: impl Fn(&mut S, usize) + 'static,
    on_close: std::rc::Rc<dyn Fn(&mut S) + 'static>,
) -> El {
    let p = palette();
    let border = if open { p.line_control } else { p.line };
    let trigger = surface_row(6.0, p.field, border, 8.0, 8.0)
        .irow(id, "button", format!("{value}, change"), 28.0)
        .has_popup(rune::HasPopup::Listbox)
        .expanded(open)
        .justify_between()
        .hover_border(p.line_control)
        .motion(motion::CONTROL)
        .on_press(move |s| on_toggle(s))
        .child(txt(value.clone(), TextStyle::new(11.5, 460.0), p.ink).trunc_grow())
        .child(icon(&icons::ChevronDown, 13.0).color(p.faint));
    let mut field = vcol(4.0).w_full().child(trigger);
    if open {
        let on_select = std::rc::Rc::new(on_select);
        let close_m = std::rc::Rc::clone(&on_close);
        let mut menu = surface_col(8.0, p.overlay, p.line_strong, 4.0, 1.0)
            .key(format!("{id}/menu"))
            .role("listbox")
            .label(format!("{id} options"))
            .max_h(240.0)
            .shadow(8.0, 24.0, p.scrim)
            .scroll(rune::ScrollSpec::default())
            .modal(true, move |s: &mut S| close_m(s));
        for (index, option) in options.iter().enumerate() {
            let select = std::rc::Rc::clone(&on_select);
            let close = std::rc::Rc::clone(&on_close);
            let active = option == &value;
            let check = if active {
                icon(&icons::Check, 12.0).color(p.steel)
            } else {
                el().w(12.0)
            };
            let ink = if active { p.ink } else { p.muted };
            let key = format!("{id}/option/{index}");
            let opt = surface_row(5.0, Color::default(), Color::default(), 7.0, 6.0)
                .irow(key, "option", option.clone(), 26.0)
                .checked(active)
                .hover_fill(p.hover)
                .on_press(move |s| {
                    select(s, index);
                    close(s);
                })
                .child(check)
                .child(txt(option.clone(), TextStyle::new(11.5, 460.0), ink).truncate());
            menu = menu.child(opt);
        }
        if popup_layer_active() {
            popup(
                menu.anchored_fit(id, Side::Bottom, rune::Align::Start, 4.0)
                    .min_w(180.0)
                    .max_w(280.0),
            );
        } else {
            field = field.child(menu.w_full().min_w(0.0));
        }
    }
    field
}
pub(crate) fn slider<S: 'static>(
    id: &'static str,
    value: f32,
    min: f32,
    max: f32,
    on_change: impl Fn(&mut S, f32) + 'static,
) -> El {
    let p = palette();
    let span = (max - min).max(f32::EPSILON);
    let fraction = ((value - min) / span).clamp(0.0, 1.0);
    row()
        .key(id)
        .role("slider")
        .label(id)
        .range_value(value as f64, min as f64, max as f64)
        .range_step(0.01)
        .h(22.0)
        .w_full()
        .items_center()
        .on_drag(move |s, d, _| match d.phase {
            Phase::Down => d.data = value,
            Phase::Move => {
                let next = (d.data + d.dx / d.w.max(1.0) * span).clamp(min, max);
                on_change(s, next);
            }
            Phase::Up => {}
        })
        .child(
            hrow(0.0)
                .w_full()
                .child(el().w_frac(fraction).h(3.0).radius(2.0).fill(p.steel))
                .child(
                    el().size(11.0, 11.0)
                        .radius(6.0)
                        .fill(p.bone)
                        .border(1.0, p.steel_ink),
                )
                .child(spacer().h(3.0).radius(2.0).fill(p.raised)),
        )
}
pub(crate) fn format_number(value: f64) -> String {
    if (value - value.round()).abs() < 0.005 {
        format!("{:.0}", value.round())
    } else {
        format!("{value:.2}")
    }
}
pub(crate) fn section_header<S: 'static>(
    id: &'static str,
    label: impl Into<String>,
    expanded: bool,
    on_toggle: impl Fn(&mut S) + 'static,
) -> El {
    let p = palette();
    let label = label.into();
    let chevron = if expanded {
        icon(&icons::ChevronUp, 13.0)
    } else {
        icon(&icons::ChevronDown, 13.0)
    };
    surface_row(6.0, Color::default(), p.line, 8.0, 0.0)
        .irow(id, "button", label.clone(), 30.0)
        .expanded(expanded)
        .justify_between()
        .hover_fill(p.hover)
        .motion(motion::CONTROL)
        .on_press(move |s| on_toggle(s))
        .child(txt(label, TextStyle::new(11.0, 560.0), p.muted).trunc_grow())
        .child(chevron.color(p.faint))
}
pub(crate) fn splitter_with_hit<S: 'static>(
    id: &'static str,
    vertical: bool,
    hit: f32,
    on_drag: impl Fn(&mut S, Phase, f32) + 'static,
) -> El {
    splitter_core(id, vertical, hit, false, on_drag)
}
fn splitter_core<S: 'static>(
    id: &'static str,
    vertical: bool,
    hit: f32,
    filled: bool,
    on_drag: impl Fn(&mut S, Phase, f32) + 'static,
) -> El {
    let p = palette();
    let on_drag = std::rc::Rc::new(on_drag);
    let e = el()
        .key(id)
        .role("separator")
        .label("Resize panel")
        .cursor([rune::Cursor::ResizeNs, rune::Cursor::ResizeEw][vertical as usize])
        .hit();
    let e = if filled {
        e.fill(p.line).hover_fill(p.line_accent)
    } else {
        let line = if vertical {
            el().w(1.0).h_full().fill(p.line_strong)
        } else {
            h_divider(p.line_strong)
        };
        e.centered().hover_fill(p.line.alpha(0.35)).child(line)
    };
    let e = e.press_fill(p.steel_soft).on_drag(move |s, d, _| {
        let travel = if vertical { d.dx } else { d.dy };
        on_drag(s, d.phase, travel);
    });
    if vertical {
        e.w(hit).h_full()
    } else {
        e.w_full().h(hit)
    }
}
pub(crate) fn card(radius: f32, shadow_y: f32, shadow_blur: f32, enter: f32, exit: f32) -> El {
    let p = palette();
    col()
        .surface(radius, p.overlay, p.line_strong)
        .shadow(shadow_y, shadow_blur, p.scrim)
        .transition(Transition::scale(0.97))
        .transition_motion(
            rune::Curve::tween(enter, rune::Easing::EASE_OUT),
            rune::Curve::tween(exit, rune::Easing::EASE_IN),
        )
}
pub(crate) fn dialog<S: 'static>(
    open: bool,
    title: impl Into<String>,
    width: f32,
    body: El,
    footer: Option<El>,
    on_close: fn(&mut S),
) -> Option<El> {
    if !open {
        return None;
    }
    let p = palette();
    let heading = title.into();
    let header = row()
        .bar(40.0, 14.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(self::title(heading.clone(), p.ink).trunc_grow())
        .child(icon_button(&icons::Close, "Close", Size::Sm, on_close));
    let body_col = vcol(10.0)
        .w_full()
        .padding(14.0)
        .max_h(560.0)
        .scroll(rune::ScrollSpec::default())
        .child(body);
    let mut sheet = card(12.0, 18.0, 48.0, 0.22, 0.14)
        .key(format!("dialog/{heading}"))
        .role("dialog")
        .label(heading.clone())
        .w(width)
        .max_w(width)
        .on_press(|_s: &mut S| ())
        .child(header)
        .child(body_col);
    if let Some(footer) = footer {
        let foot = hrow(8.0)
            .w_full()
            .h(48.0)
            .px(14.0)
            .justify_end()
            .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
            .child(footer);
        sheet = sheet.child(foot);
    }
    let layer = el()
        .key("dialog-layer")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .centered()
        .fill(p.scrim)
        .on_press(on_close)
        .modal(true, on_close)
        .child(sheet);
    Some(layer)
}
pub(crate) fn popover<S: 'static>(
    anchor: &'static str,
    open: bool,
    on_close: fn(&mut S),
    content: El,
) -> Option<El> {
    if !open {
        return None;
    }
    let surface = card(9.0, 10.0, 28.0, 0.18, 0.12)
        .key(format!("popover/{anchor}"))
        .anchored_fit(anchor, Side::Bottom, rune::Align::Start, 6.0)
        .min_w(220.0)
        .max_w(340.0)
        .max_h(420.0)
        .scroll(rune::ScrollSpec::default())
        .padding(6.0)
        .gap(2.0)
        .instant_changes()
        .modal(true, on_close)
        .child(content);
    popup(surface)
}
pub(crate) fn menu_row<S: 'static>(
    id: String,
    glyph: &'static rune::text::Icon,
    title: impl Into<String>,
    hint: impl Into<String>,
    keys: impl Into<String>,
    active: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let p = palette();
    let title = title.into();
    let hint = hint.into();
    let keys = keys.into();
    let ink = if active { p.steel } else { p.muted };
    let fill = [Color::default(), p.raised][active as usize];
    let inner = hrow(7.0)
        .grow(1.0)
        .min_w(0.0)
        .child(lbl(title.clone(), p.ink).truncate())
        .child(caption(hint, p.faint).truncate());
    let mut row_el = surface_row(6.0, fill, Color::default(), 8.0, 9.0)
        .irow(id, "option", title, 34.0)
        .w_full()
        .hover_fill(p.hover)
        .on_press(move |s| on_press(s))
        .child(icon(glyph, 15.0).color(ink))
        .child(inner);
    if !keys.is_empty() {
        row_el = row_el.child(kbd(keys));
    }
    row_el
}
pub(crate) fn pill<S: 'static>(
    id: impl Into<String>,
    role: &'static str,
    label: impl Into<String>,
    active: bool,
    radius: f32,
    on_press: impl Fn(&mut S) + 'static,
    content: El,
) -> El {
    let p = palette();
    let fill = [Color::default(), p.steel_soft][active as usize];
    let line = [Color::default(), p.steel.alpha(0.35)][active as usize];
    let mut base = surface_box(radius, fill, line)
        .key(id)
        .role(role)
        .label(label)
        .focusable(true)
        .centered()
        .hover_fill([p.raised, p.steel_soft][active as usize])
        .motion(motion::CONTROL)
        .on_press(on_press)
        .child(content);
    if role == "tab" {
        base = base.checked(active);
    }
    base
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{runtime, tap};
    use rune::Cx;
    #[derive(Default)]
    struct SelectHarness(bool, usize);
    fn select_el(state: &SelectHarness) -> El {
        let tog: fn(&mut SelectHarness) = |s| s.0 = !s.0;
        let pick: fn(&mut SelectHarness, usize) = |s, i| s.1 = i;
        let shut: fn(&mut SelectHarness) = |s| s.0 = false;
        select_owned("sel", "One", &["One", "Two"], state.0, tog, pick, shut)
    }
    fn layered_select_view(state: &SelectHarness, _: &mut Cx<SelectHarness>) -> El {
        let (mut root, popups) =
            with_popup_layer(|| col().w_full().h(160.0).child(select_el(state)));
        for popup in popups {
            root = root.child(popup);
        }
        root
    }
    #[test]
    fn select_menu_picks_a_label_and_closes() {
        let mut rt = runtime(
            SelectHarness::default(),
            layered_select_view,
            (240.0, 160.0),
        );
        tap(&mut rt, "sel");
        assert!(rt.state.0, "the menu opens");
        tap(&mut rt, "sel/option/1");
        assert_eq!(rt.state.1, 1, "the option is clickable");
        assert!(!rt.state.0, "picking closes the list");
    }
}
