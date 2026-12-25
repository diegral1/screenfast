use super::super::{Host, Section, widgets};
use crate::engines::{BUNDLED_BACKGROUND_IMAGES, BUNDLED_BACKGROUND_VIDEOS, BundledBackground};
use crate::ui::{hairline, hrow, lbl, vcol};
use ezdit_model::{BackgroundType, GradientMode};
use rune::{El, el};
const TYPES: &[(&str, &str)] = &[
    ("gradient", "Gradient"),
    ("solid", "Solid"),
    ("image", "Image"),
    ("video", "Video"),
];
const TYPE_KINDS: [BackgroundType; 4] = [
    BackgroundType::Gradient,
    BackgroundType::Color,
    BackgroundType::Image,
    BackgroundType::Video,
];
fn type_index(kind: BackgroundType) -> usize {
    TYPE_KINDS
        .iter()
        .position(|candidate| *candidate == kind)
        .unwrap_or_default()
}
fn type_at(index: usize) -> BackgroundType {
    TYPE_KINDS
        .get(index)
        .copied()
        .unwrap_or(BackgroundType::Gradient)
}
fn edit_bg<S: Host>(
    state: &mut S,
    label: &'static str,
    edit: impl FnOnce(&mut ezdit_model::Background) + 'static,
) {
    state.edit_project(label, move |project| {
        edit(&mut project.background);
        true
    });
}
fn apply_bundled<S: Host>(state: &mut S, preset: &'static BundledBackground, kind: BackgroundType) {
    let asset_id = preset.asset_id.to_owned();
    let duration = (preset.duration > 0.0).then_some(preset.duration);
    edit_bg(state, "Built-in background", move |bg| {
        bg.kind = kind;
        bg.asset_id = Some(ezdit_model::AssetId::from(asset_id.as_str()));
        bg.url = None;
        bg.duration = duration;
    });
}
fn bundled_grid<S: Host>(kind: BackgroundType, background: &ezdit_model::Background) -> El {
    let p = crate::theme::palette();
    let presets: &[BundledBackground] = if kind == BackgroundType::Video {
        BUNDLED_BACKGROUND_VIDEOS
    } else {
        BUNDLED_BACKGROUND_IMAGES
    };
    let heading = if kind == BackgroundType::Video {
        "Built-in loops"
    } else {
        "Built-in images"
    };
    let mut grid = vcol(4.0).w_full().child(lbl(heading, p.faint));
    for chunk in presets.chunks(2) {
        let mut line = hrow(4.0).w_full();
        for preset in chunk {
            let active = background
                .asset_id
                .as_ref()
                .is_some_and(|id| id.as_str() == preset.asset_id);
            let thumb = match crate::engines::bundled_thumbnail(preset.asset_id) {
                Some(surface) => el()
                    .w_full()
                    .h(38.0)
                    .radius(3.0)
                    .native_surface(surface, rune::SurfaceFit::Fill),
                None => el()
                    .w_full()
                    .h(38.0)
                    .radius(3.0)
                    .fill(rune::color::hex(preset.from).unwrap_or_default())
                    .child(
                        el().w_full()
                            .h_full()
                            .radius(3.0)
                            .fill(rune::color::hex(preset.to).unwrap_or_default().alpha(0.45)),
                    ),
            };
            line = line.child(
                vcol(3.0)
                    .key(format!("background/bundled/{}", preset.asset_id))
                    .role("button")
                    .label(format!("{} background", preset.name))
                    .checked(active)
                    .focusable(true)
                    .grow(1.0)
                    .min_w(0.0)
                    .h(64.0)
                    .radius(6.0)
                    .padding(3.0)
                    .border(
                        if active { 1.5 } else { 1.0 },
                        if active {
                            p.steel_bright
                        } else {
                            p.line_strong
                        },
                    )
                    .hover_border(p.steel_bright)
                    .on_press(move |s: &mut S| apply_bundled(s, preset, kind))
                    .child(thumb)
                    .child(lbl(preset.name, if active { p.ink } else { p.muted }).truncate()),
            );
        }
        grid = grid.child(line);
    }
    grid
}
fn colour_bar<S: Host>(
    state: &S,
    id: &'static str,
    label: &'static str,
    value: &str,
    start: bool,
) -> El {
    widgets::spectrum(state, id, label, value, move |s, rgb| {
        let hex = widgets::rgb_hex(rgb);
        edit_bg(
            s,
            if start {
                "Gradient start"
            } else {
                "Gradient end"
            },
            move |bg| {
                if start {
                    bg.from = hex;
                } else {
                    bg.to = hex;
                }
                bg.preset = None;
            },
        );
    })
}
pub(crate) fn view<S: Host>(state: &S) -> El {
    let background = &state.project().background;
    let kind = background.kind;
    let types = widgets::tabs(
        state,
        "background/type",
        TYPES,
        type_index(kind),
        |s, index| {
            let next = type_at(index);
            edit_bg(s, "Background type", move |bg| {
                bg.kind = next;
                if next == BackgroundType::Gradient {
                    bg.preset = None;
                }
            });
        },
    );
    let from = colour_bar(
        state,
        "background/from",
        if kind == BackgroundType::Color {
            "Colour"
        } else {
            "Start"
        },
        &background.from,
        true,
    );
    let to = colour_bar(state, "background/to", "End", &background.to, false);
    let angle = widgets::scrub_row(
        state,
        "background/angle",
        "Angle",
        background.angle,
        0.0,
        360.0,
        1.0,
        "°",
        |s, value| {
            edit_bg(s, "Gradient angle", move |bg| {
                bg.angle = value;
                bg.preset = None;
            });
        },
    );
    let radial = widgets::toggle_row(
        "Radial gradient",
        background.gradient == Some(GradientMode::Radial),
        |s: &mut S, on| {
            edit_bg(s, "Gradient mode", move |bg| {
                bg.gradient = Some(if on {
                    GradientMode::Radial
                } else {
                    GradientMode::Linear
                });
                bg.preset = None;
            });
        },
    );
    let padding = widgets::scrub_row(
        state,
        "background/padding",
        "Scene padding",
        background.padding.unwrap_or(0.0),
        0.0,
        100.0,
        1.0,
        "%",
        |s, value| {
            edit_bg(s, "Scene padding", move |bg| bg.padding = Some(value));
        },
    );
    let blur = widgets::scrub_row(
        state,
        "background/blur",
        "Background blur",
        background.blur,
        0.0,
        100.0,
        1.0,
        "px",
        |s, value| {
            edit_bg(s, "Background blur", move |bg| bg.blur = value);
        },
    );
    let upload_label = if kind == BackgroundType::Video {
        "Upload video"
    } else {
        "Upload image"
    };
    let media_choices = vcol(6.0)
        .w_full()
        .child(bundled_grid::<S>(kind, background))
        .child(widgets::action(
            state,
            upload_label,
            crate::ui::Variant::Secondary,
            move |s: &mut S| s.upload_background(kind),
        ));
    widgets::section(state, Section::Background, None, None, move || {
        let mut items = vec![types];
        match kind {
            BackgroundType::Gradient => items.extend([from, to, angle, radial]),
            BackgroundType::Color => items.push(from),
            BackgroundType::Image | BackgroundType::Video => items.push(media_choices),
        }
        items.push(hairline());
        items.push(widgets::pair(padding, blur));
        widgets::stack(8.0, items)
    })
}
