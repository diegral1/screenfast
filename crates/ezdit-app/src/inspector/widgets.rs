use super::{Host, Section};
use crate::theme::{motion, palette};
use crate::ui::{self, ElExt, Size, caption, hrow, lbl, mono, spacer, surface_box, vcol};
use rune::{El, Phase, Shape, Transition, el, icon, row};
use rune::{edit::TextEdit, tok::TextStyle};
use std::rc::Rc;
pub(crate) type ResetAction<S> = Box<dyn Fn(&mut S)>;
pub(crate) struct Swatch {
    pub(crate) hex: &'static str,
    pub(crate) name: &'static str,
}
impl Swatch {
    pub(crate) const fn new(hex: &'static str, name: &'static str) -> Self {
        Self { hex, name }
    }
}
pub(crate) fn section<S: Host>(
    state: &S,
    section: Section,
    badge: Option<String>,
    reset: Option<(&'static str, ResetAction<S>)>,
    body: impl FnOnce() -> El,
) -> El {
    let p = palette();
    let open = state.ui().is_open(section);
    let title = section.title();
    let chevron = icon(
        [&crate::icons::ChevronDown, &crate::icons::ChevronUp][open as usize],
        13.0,
    )
    .color(p.faint);
    let mut toggle = hrow(7.0)
        .irow(format!("section/{}", section.key()), "button", title, 30.0)
        .expanded(open)
        .grow(1.0)
        .min_w(0.0)
        .px(8.0)
        .radius(7.0)
        .hover_fill(p.hover)
        .motion(motion::CONTROL)
        .on_press(move |s: &mut S| s.ui_mut().toggle(section))
        .child(icon(section.glyph(), 13.0).color(p.ghost))
        .child(ui::section_label(title));
    if let Some(badge) = badge {
        toggle = toggle.child(ui::badge(badge, p.steel));
    }
    toggle = toggle.child(spacer()).child(chevron);
    let mut header = hrow(2.0).w_full().child(toggle);
    if let Some((label, action)) = reset {
        header = header.child(ui::icon_button(
            &crate::icons::Undo,
            label,
            Size::Sm,
            move |s: &mut S| action(s),
        ));
    }
    let mut card = vcol(0.0)
        .w_full()
        .surface(8.0, p.panel_raised, p.line)
        .child(header);
    if open {
        card = card.child(
            vcol(9.0)
                .w_full()
                .padding(9.0)
                .transition(Transition::offset(0.0, -6.0).combined(Transition::opacity()))
                .child(body()),
        );
    }
    card
}
fn header_row(label: &'static str, value: El) -> El {
    hrow(6.0)
        .w_full()
        .justify_between()
        .children([lbl(label, palette().faint).trunc_grow(), value])
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn scrub_row<S: Host>(
    _state: &S,
    id: impl Into<String>,
    label: &'static str,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    suffix: &'static str,
    set: impl Fn(&mut S, f64) + 'static,
) -> El {
    let p = palette();
    let key = id.into();
    let shown = if suffix.is_empty() {
        ui::format_number(value)
    } else {
        format!("{} {suffix}", ui::format_number(value))
    };
    hrow(6.0)
        .w_full()
        .h(26.0)
        .child(lbl(label, p.faint).trunc_grow())
        .child(
            surface_box(5.0, p.field, p.line)
                .key(key)
                .role("slider")
                .label(label)
                .range_value(value, min, max)
                .range_step(step)
                .h(24.0)
                .px(7.0)
                .centered()
                .hover_border(p.line_control)
                .motion(motion::CONTROL)
                .cursor(rune::Cursor::ResizeEw)
                .on_drag(move |s: &mut S, d, _| match d.phase {
                    Phase::Down => {
                        d.data = value as f32;
                        s.begin_gesture(label);
                    }
                    Phase::Move => {
                        let whole = (d.dx as f64 / 4.0).round();
                        let next = (d.data as f64 + whole * step).max(min).min(max);
                        set(s, next);
                    }
                    Phase::Up => s.end_gesture(),
                })
                .child(mono(shown, p.ink)),
        )
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn slider<S: Host>(
    _state: &S,
    id: impl Into<String>,
    label: &'static str,
    value: f32,
    min: f32,
    max: f32,
    suffix: &'static str,
    disabled: bool,
    set: impl Fn(&mut S, f32) + 'static,
) -> El {
    let p = palette();
    let key = id.into();
    let span = (max - min).max(f32::EPSILON);
    let fraction = ((value - min) / span).clamp(0.0, 1.0);
    let shown = if suffix == "%" {
        format!("{:.0}{suffix}", value)
    } else {
        format!("{}{suffix}", ui::format_number(value as f64))
    };
    vcol(3.0)
        .w_full()
        .child(header_row(label, mono(shown, p.muted).truncate()))
        .child(
            row()
                .key(key)
                .role("slider")
                .label(label)
                .range_value(value as f64, min as f64, max as f64)
                .range_step(0.01)
                .h(20.0)
                .w_full()
                .items_center()
                .disabled(disabled)
                .opacity(if disabled { 0.4 } else { 1.0 })
                .on_drag(move |s: &mut S, d, _| match d.phase {
                    Phase::Down => {
                        d.data = value;
                        s.begin_gesture(label);
                    }
                    Phase::Move => {
                        let width = d.w.max(1.0);
                        let next = (d.data + d.dx / width * span).clamp(min, max);
                        set(s, next);
                    }
                    Phase::Up => s.end_gesture(),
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
                ),
        )
}
pub(crate) fn pct_slider<S: Host>(
    state: &S,
    id: impl Into<String>,
    label: &'static str,
    value: f64,
    range: std::ops::Range<f64>,
    disabled: bool,
    set: impl Fn(&mut S, f64) + 'static,
) -> El {
    slider(
        state,
        id,
        label,
        (value * 100.0) as f32,
        (range.start * 100.0) as f32,
        (range.end * 100.0) as f32,
        "%",
        disabled,
        move |s, value| set(s, f64::from(value) / 100.0),
    )
}
pub(crate) fn clip_pct_slider<S: Host>(
    state: &S,
    id: &ezdit_model::ClipId,
    spec: (&'static str, &'static str, f64, f64, f64, bool),
    edit_label: &'static str,
    patch: impl Fn(f64) -> ezdit_model::ClipPatch + 'static,
) -> El {
    let (key, label, value, min, max, disabled) = spec;
    let id = id.clone();
    pct_slider(state, key, label, value, min..max, disabled, move |s, v| {
        s.edit_clip(edit_label, &id, patch(v));
    })
}
pub(crate) fn clip_slider<S: Host>(
    state: &S,
    id: &ezdit_model::ClipId,
    spec: (
        &'static str,
        &'static str,
        f32,
        f32,
        f32,
        &'static str,
        bool,
    ),
    edit_label: &'static str,
    patch: impl Fn(f32) -> ezdit_model::ClipPatch + 'static,
) -> El {
    let (key, label, value, min, max, suffix, disabled) = spec;
    let id = id.clone();
    slider(
        state,
        key,
        label,
        value,
        min,
        max,
        suffix,
        disabled,
        move |s, v| {
            s.edit_clip(edit_label, &id, patch(v));
        },
    )
}
pub(crate) fn clip_toggle<S: Host>(
    id: &ezdit_model::ClipId,
    label: &'static str,
    checked: bool,
    edit_label: &'static str,
    patch: impl Fn(bool) -> ezdit_model::ClipPatch + 'static,
) -> El {
    let id = id.clone();
    toggle_row(label, checked, move |s: &mut S, on| {
        s.edit_clip(edit_label, &id, patch(on));
    })
}
pub(crate) type LaneSpec<S, T, ID> = (
    fn(&ezdit_model::Project) -> Vec<T>,
    fn(&mut S, &'static str, Vec<T>),
    fn(&T) -> &ID,
);
pub(crate) fn lane_pct_slider<
    S: Host,
    T: Clone + PartialEq + 'static,
    ID: PartialEq + Clone + 'static,
>(
    state: &S,
    lane: LaneSpec<S, T, ID>,
    id: ID,
    spec: (&'static str, &'static str, f64, f64, f64, bool),
    edit_label: &'static str,
    apply: impl Fn(&mut T, f64) + 'static,
    finish: impl Fn(&mut Vec<T>) + 'static,
) -> El {
    let (key, label, value, min, max, disabled) = spec;
    let (get, write, id_of) = lane;
    pct_slider(state, key, label, value, min..max, disabled, move |s, v| {
        edit_lane(
            s,
            edit_label,
            get,
            write,
            |item| id_of(item) == &id,
            |item| apply(item, v),
            |lane| finish(lane),
        );
    })
}
pub(crate) fn lane_slider<
    S: Host,
    T: Clone + PartialEq + 'static,
    ID: PartialEq + Clone + 'static,
>(
    state: &S,
    lane: LaneSpec<S, T, ID>,
    id: ID,
    spec: (
        &'static str,
        &'static str,
        f32,
        f32,
        f32,
        &'static str,
        bool,
    ),
    edit_label: &'static str,
    apply: impl Fn(&mut T, f32) + 'static,
    finish: impl Fn(&mut Vec<T>) + 'static,
) -> El {
    let (key, label, value, min, max, suffix, disabled) = spec;
    let (get, write, id_of) = lane;
    slider(
        state,
        key,
        label,
        value,
        min,
        max,
        suffix,
        disabled,
        move |s, v| {
            edit_lane(
                s,
                edit_label,
                get,
                write,
                |item| id_of(item) == &id,
                |item| apply(item, v),
                |lane| finish(lane),
            );
        },
    )
}
pub(crate) fn pair(left: El, right: El) -> El {
    row()
        .w_full()
        .gap(8.0)
        .items_start()
        .child(vcol(0.0).grow(1.0).min_w(0.0).child(left))
        .child(vcol(0.0).grow(1.0).min_w(0.0).child(right))
}
pub(crate) fn stack(gap: f32, children: Vec<El>) -> El {
    children
        .into_iter()
        .fold(vcol(gap).w_full(), |col, child| col.child(child))
}
pub(crate) fn tabs<S: Host>(
    _state: &S,
    namespace: &'static str,
    items: &'static [(&'static str, &'static str)],
    selected: usize,
    on_select: impl Fn(&mut S, usize) + 'static,
) -> El {
    let labels: Vec<&'static str> = items.iter().map(|(_, label)| *label).collect();
    ui::segmented_with_prefix(namespace, &labels, selected, on_select)
}
pub(crate) fn position_grid<S: Host>(
    _state: &S,
    namespace: &'static str,
    labels: &[&'static str; 9],
    selected: Option<usize>,
    on_select: impl Fn(&mut S, usize) + 'static,
) -> El {
    let p = palette();
    let on_select = Rc::new(on_select);
    let mut grid = vcol(2.0).w_full();
    for row_index in 0..3 {
        let mut row_el = hrow(2.0).w_full();
        for col_index in 0..3 {
            let index = row_index * 3 + col_index;
            let active = selected == Some(index);
            let select = Rc::clone(&on_select);
            let dot =
                el().size(7.0, 7.0)
                    .radius(3.5)
                    .fill(if active { p.steel_bright } else { p.faint });
            let cell = surface_box(
                6.0,
                if active { p.steel_soft } else { p.sunken },
                if active { p.steel.alpha(0.4) } else { p.line },
            )
            .irow(format!("{namespace}/{index}"), "radio", labels[index], 24.0)
            .checked(active)
            .grow(1.0)
            .centered()
            .hover_fill(if active { p.steel_soft } else { p.hover })
            .motion(motion::CONTROL)
            .on_press(move |s: &mut S| select(s, index))
            .child(dot);
            row_el = row_el.child(cell);
        }
        grid = grid.child(row_el);
    }
    grid
}
pub(crate) const ANCHOR_LABELS: [&str; 9] = [
    "Top left",
    "Top centre",
    "Top right",
    "Middle left",
    "Centre",
    "Middle right",
    "Bottom left",
    "Bottom centre",
    "Bottom right",
];
pub(crate) fn toggle_row<S: Host>(
    label: impl Into<String>,
    checked: bool,
    on_change: impl Fn(&mut S, bool) + 'static,
) -> El {
    ui::toggle(label, checked, on_change)
}
pub(crate) fn text_row<S: Host>(
    draft: &TextEdit,
    spec: (&'static str, &'static str, &'static str),
    mono: bool,
    changed: bool,
    on_edit: fn(&mut S) -> &mut TextEdit,
    on_submit: fn(&mut S),
) -> El {
    let (key, label, placeholder) = spec;
    let p = palette();
    let style = if mono {
        TextStyle::new(11.0, 460.0).mono()
    } else {
        TextStyle::new(11.0, 440.0)
    };
    let apply_key = format!("{}/apply", key.split('/').next().unwrap_or(key));
    hrow(6.0)
        .w_full()
        .child(
            surface_box(5.0, p.field, p.line)
                .grow(1.0)
                .min_w(0.0)
                .h(28.0)
                .px(7.0)
                .items_center()
                .child(
                    rune::text_input(draft, style)
                        .key(key)
                        .label(label)
                        .grow(1.0)
                        .single_line()
                        .placeholder(placeholder, p.ghost)
                        .on_edit(on_edit)
                        .on_submit(move |s: &mut S, _| on_submit(s)),
                ),
        )
        .child(
            ui::button(
                "Apply",
                ui::Variant::Secondary,
                Size::Sm,
                move |s: &mut S| on_submit(s),
            )
            .key(apply_key)
            .disabled(!changed)
            .opacity(if changed { 1.0 } else { 0.45 }),
        )
}
pub(crate) fn edit_lane<S: Host, T: Clone + PartialEq>(
    state: &mut S,
    label: &'static str,
    get: impl Fn(&ezdit_model::Project) -> Vec<T>,
    write: impl Fn(&mut S, &'static str, Vec<T>),
    matches: impl Fn(&T) -> bool,
    edit: impl FnOnce(&mut T),
    finish: impl FnOnce(&mut Vec<T>),
) {
    let mut lane = get(state.project());
    let original = lane.clone();
    if let Some(item) = lane.iter_mut().find(|item| matches(item)) {
        edit(item);
    }
    finish(&mut lane);
    if lane != original {
        write(state, label, lane);
    }
}
pub(crate) fn colors<S: Host>(
    _state: &S,
    id: &'static str,
    label: &'static str,
    value: &str,
    options: &'static [Swatch],
    set: impl Fn(&mut S, &'static str) + 'static,
) -> El {
    let p = palette();
    let set = Rc::new(set);
    let mut row_el = hrow(4.0).w_full();
    for swatch in options {
        let apply = Rc::clone(&set);
        let active = swatch.hex.eq_ignore_ascii_case(value);
        let chip = surface_box(5.0, rgb_color(parse_hex_rgb(swatch.hex)), p.line_strong)
            .irow(format!("{id}/{}", swatch.hex), "radio", swatch.name, 20.0)
            .checked(active)
            .size(20.0, 20.0)
            .border(
                if active { 1.5 } else { 1.0 },
                if active { p.bone } else { p.line_strong },
            )
            .hover_border(p.bone)
            .on_press(move |s: &mut S| apply(s, swatch.hex));
        row_el = row_el.child(chip);
    }
    row_el = row_el.child(mono(value.to_owned(), p.ghost).truncate());
    vcol(4.0)
        .w_full()
        .children([lbl(label, p.faint).truncate(), row_el])
}
fn parse_hex_rgb(hex: &str) -> [u8; 3] {
    let hex = hex.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return [0, 0, 0];
    }
    let mut rgb = [0_u8; 3];
    for (channel, pair) in rgb.iter_mut().zip(hex.as_bytes().chunks(2)) {
        let pair = std::str::from_utf8(pair).unwrap_or_default();
        *channel = u8::from_str_radix(pair, 16).unwrap_or_default();
    }
    rgb
}
fn rgb_color([r, g, b]: [u8; 3]) -> rune::Color {
    rune::Color {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    }
}
pub(super) fn rgb_hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}
fn color_header(label: &'static str, swatch: rune::Color, hex: String) -> El {
    let p = palette();
    hrow(6.0)
        .w_full()
        .child(lbl(label, p.faint).trunc_grow())
        .child(surface_box(3.0, swatch, p.line_strong).size(26.0, 14.0))
        .child(mono(hex, p.ghost).truncate())
}
const SPECTRUM_STOPS: [[f64; 3]; 8] = [
    [0.0, 0.0, 0.0],
    [255.0, 0.0, 0.0],
    [255.0, 255.0, 0.0],
    [0.0, 255.0, 0.0],
    [0.0, 255.0, 255.0],
    [0.0, 0.0, 255.0],
    [255.0, 0.0, 255.0],
    [255.0, 255.0, 255.0],
];
fn spectrum_rgb(t: f64) -> [u8; 3] {
    let segments = (SPECTRUM_STOPS.len() - 1) as f64;
    let scaled = t.clamp(0.0, 1.0) * segments;
    let segment = (scaled.floor() as usize).min(SPECTRUM_STOPS.len() - 2);
    let u = scaled - segment as f64;
    let a = SPECTRUM_STOPS[segment];
    let b = SPECTRUM_STOPS[segment + 1];
    let channel =
        |index: usize| ((a[index] + (b[index] - a[index]) * u).round()).clamp(0.0, 255.0) as u8;
    [channel(0), channel(1), channel(2)]
}
fn spectrum_t(rgb: [u8; 3]) -> f64 {
    let point = [f64::from(rgb[0]), f64::from(rgb[1]), f64::from(rgb[2])];
    let segments = SPECTRUM_STOPS.len() - 1;
    let (mut best_t, mut best_dist2) = (0.0_f64, f64::INFINITY);
    for segment in 0..segments {
        let a = SPECTRUM_STOPS[segment];
        let edge = [
            SPECTRUM_STOPS[segment + 1][0] - a[0],
            SPECTRUM_STOPS[segment + 1][1] - a[1],
            SPECTRUM_STOPS[segment + 1][2] - a[2],
        ];
        let len2: f64 = edge.iter().map(|v| v * v).sum();
        let u = if len2 <= f64::EPSILON {
            0.0
        } else {
            ((point[0] - a[0]) * edge[0]
                + (point[1] - a[1]) * edge[1]
                + (point[2] - a[2]) * edge[2])
                / len2
        }
        .clamp(0.0, 1.0);
        let dist2: f64 = (0..3)
            .map(|index| (point[index] - (a[index] + edge[index] * u)).powi(2))
            .sum();
        if dist2 < best_dist2 {
            best_dist2 = dist2;
            best_t = (segment as f64 + u) / segments as f64;
        }
    }
    best_t.clamp(0.0, 1.0)
}
fn spectrum_shape([width, height]: [f32; 2]) -> Shape {
    let mut shape = Shape::new();
    if width <= 0.0 || height <= 0.0 {
        return shape;
    }
    const SLICES: usize = 48;
    for index in 0..SLICES {
        let x0 = width * index as f32 / SLICES as f32;
        let x1 = width * (index + 1) as f32 / SLICES as f32;
        let t = (index as f64 + 0.5) / SLICES as f64;
        let quad = vec![[x0, 0.0], [x1, 0.0], [x1, height], [x0, height]];
        shape = shape.fill(quad, rgb_color(spectrum_rgb(t)));
    }
    shape
}
pub(crate) fn spectrum<S: Host>(
    _state: &S,
    id: &'static str,
    label: &'static str,
    value: &str,
    set: impl Fn(&mut S, [u8; 3]) + 'static,
) -> El {
    let p = palette();
    let set = Rc::new(set);
    let current = parse_hex_rgb(value);
    let fraction = spectrum_t(current) as f32;
    let swatch = rgb_color(current);
    let thumb_row = hrow(0.0)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(
            el().key(format!("{id}/thumb-spacer-left"))
                .grow(fraction)
                .min_w(0.0)
                .h(1.0),
        )
        .child(
            el().key(format!("{id}/thumb"))
                .size(13.0, 13.0)
                .radius(7.0)
                .fill(swatch)
                .border(1.5, p.bone),
        )
        .child(el().grow(1.0 - fraction).min_w(0.0).h(1.0));
    let strip = rune::canvas_with(|size, _| spectrum_shape(size))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full();
    let apply = Rc::clone(&set);
    let apply_move = Rc::clone(&set);
    vcol(4.0)
        .w_full()
        .child(color_header(label, swatch, rgb_hex(current)))
        .child(
            row()
                .key(id)
                .role("slider")
                .label(label)
                .range_value(fraction as f64, 0.0, 1.0)
                .range_step(0.01)
                .w_full()
                .h(20.0)
                .items_center()
                .cursor(rune::Cursor::Move)
                .on_drag(move |s: &mut S, d, _| match d.phase {
                    Phase::Down => {
                        s.begin_gesture(label);
                        let frac = (f64::from(d.x) / f64::from(d.w.max(1.0))).clamp(0.0, 1.0);
                        let rgb = spectrum_rgb(frac);
                        if rgb != current {
                            apply(s, rgb);
                        }
                    }
                    Phase::Move => {
                        let frac = (f64::from(d.x) / f64::from(d.w.max(1.0))).clamp(0.0, 1.0);
                        let rgb = spectrum_rgb(frac);
                        if rgb != current {
                            apply_move(s, rgb);
                        }
                    }
                    Phase::Up => s.end_gesture(),
                })
                .child(
                    row()
                        .w_full()
                        .h(12.0)
                        .radius(6.0)
                        .clip_rounded(6.0)
                        .border(1.0, p.line_strong)
                        .child(strip)
                        .child(thumb_row),
                ),
        )
}
pub(crate) fn note(message: impl Into<String>) -> El {
    let p = palette();
    surface_box(5.0, p.sunken, p.line)
        .w_full()
        .padding(7.0)
        .child(caption(message, p.faint).wrap())
}
pub(crate) fn action<S: Host>(
    _state: &S,
    label: &'static str,
    variant: ui::Variant,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    ui::button(label, variant, Size::Sm, on_press)
        .key(format!("action/{label}"))
        .w_full()
}
