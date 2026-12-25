use super::super::pure::DEFAULT_LAYER_RADIUS;
use super::super::{Host, Section, Swatch, widgets};
use crate::ui::{hrow, section_label, vcol};
use ezdit_model::DeviceFrameKind::{Browser, Laptop, Macos, Phone};
use ezdit_model::{Clip, ClipId, ClipPatch, DeviceFrame, DeviceFrameKind, Shadow, TransformPatch};
use rune::El;
use std::rc::Rc;
const FRAMES: &[(&str, &str)] = &[
    ("none", "None"),
    ("macos", "macOS"),
    ("browser", "Browser"),
    ("laptop", "Laptop"),
    ("phone", "Phone"),
];
const FRAME_KINDS: [Option<DeviceFrameKind>; 5] =
    [None, Some(Macos), Some(Browser), Some(Laptop), Some(Phone)];
const CHROME: &[Swatch] = &[
    Swatch::new("#0b0f14", "Graphite"),
    Swatch::new("#e6e7e9", "Silver"),
    Swatch::new("#8e9299", "Stone"),
];
type Look = (
    &'static str,
    &'static str,
    f64,
    Option<f64>,
    Option<DeviceFrameKind>,
);
const LOOKS: &[Look] = &[
    ("clean", "Clean", 18.0, None, None),
    ("window", "Window", 18.0, Some(0.35), Some(Macos)),
    ("browser", "Browser", 12.0, Some(0.35), Some(Browser)),
    ("full-bleed", "Full-bleed", 0.0, None, None),
];
fn edit_clip_by_id<S: Host>(
    state: &mut S,
    label: &'static str,
    id: &ClipId,
    edit: impl FnOnce(&mut Clip),
) {
    state.edit_project(label, move |project| {
        for track in &mut project.tracks {
            for clip in &mut track.clips {
                if &clip.id == id {
                    edit(clip);
                    return true;
                }
            }
        }
        false
    });
}
pub(crate) fn view<S: Host>(state: &S, clip: &Clip, show_shadow: bool) -> El {
    let shadow = clip.shadow;
    let shadow_opacity = shadow.and_then(|shadow| shadow.opacity).unwrap_or(0.35);
    let frame_color = Rc::new(clip.frame.as_ref().and_then(|frame| frame.color.clone()));
    let current_frame = clip
        .frame
        .as_ref()
        .map(|frame| frame.kind)
        .map_or(0, |kind| {
            FRAME_KINDS
                .iter()
                .position(|candidate| *candidate == Some(kind))
                .unwrap_or_default()
        });
    let target = Rc::new(clip.id.clone());
    let mut look_row = hrow(4.0).w_full();
    for &(slug, label, radius, shadow_opacity, frame_kind) in LOOKS {
        let look_id = Rc::clone(&target);
        let look_color = Rc::clone(&frame_color);
        look_row = look_row.child(
            crate::ui::button(
                label,
                crate::ui::Variant::Secondary,
                crate::ui::Size::Sm,
                move |s: &mut S| {
                    let color = (*look_color).clone();
                    edit_clip_by_id(s, "Look preset", &look_id, move |item| {
                        item.transform.radius = radius;
                        if show_shadow {
                            item.shadow = shadow_opacity.map(|opacity| Shadow {
                                opacity: Some(opacity),
                                ..Shadow::default()
                            });
                        }
                        item.frame = frame_kind.map(|kind| DeviceFrame {
                            kind,
                            color: color.clone(),
                        });
                    });
                },
            )
            .key(format!("appearance/look/{slug}"))
            .grow(1.0)
            .min_w(0.0),
        );
    }
    let look_row = vcol(5.0)
        .w_full()
        .child(section_label("LOOK"))
        .child(look_row);
    let radius_id = Rc::clone(&target);
    let radius_slider = widgets::slider(
        state,
        "appearance/radius",
        "Corner radius",
        clip.transform.radius as f32,
        0.0,
        160.0,
        "px",
        false,
        move |s, value| {
            s.edit_transform(
                "Corner radius",
                &radius_id,
                TransformPatch {
                    radius: Some(f64::from(value)),
                    ..Default::default()
                },
            );
        },
    );
    let shadow_slider = widgets::clip_pct_slider(
        state,
        &target,
        (
            "appearance/shadow",
            "Layer shadow",
            shadow_opacity,
            0.0,
            1.0,
            false,
        ),
        "Layer shadow",
        move |value| ClipPatch {
            shadow: Some(Some(Shadow {
                opacity: Some(value),
                ..shadow.unwrap_or_default()
            })),
            ..Default::default()
        },
    );
    let chrome_value = (*frame_color)
        .clone()
        .unwrap_or_else(|| "#0b0f14".to_owned());
    let chrome_kind = clip.frame.as_ref().map(|frame| frame.kind);
    let chrome = (current_frame > 0).then(|| {
        let chrome_id = Rc::clone(&target);
        widgets::colors(
            state,
            "appearance/frame-color",
            "Chrome",
            &chrome_value,
            CHROME,
            move |s, hex| {
                let Some(kind) = chrome_kind else {
                    return;
                };
                s.edit_clip(
                    "Frame chrome",
                    &chrome_id,
                    ClipPatch {
                        frame: Some(Some(DeviceFrame {
                            kind,
                            color: Some(hex.to_owned()),
                        })),
                        ..Default::default()
                    },
                );
            },
        )
    });
    let frame_tabs_id = Rc::clone(&target);
    let frame_tabs_color = Rc::clone(&frame_color);
    let frame_tabs = widgets::tabs(
        state,
        "appearance/frame",
        FRAMES,
        current_frame,
        move |s, index| {
            let frame = FRAME_KINDS
                .get(index)
                .copied()
                .flatten()
                .map(|kind| DeviceFrame {
                    kind,
                    color: (*frame_tabs_color).clone(),
                });
            s.edit_clip(
                "Device frame",
                &frame_tabs_id,
                ClipPatch {
                    frame: Some(frame),
                    ..Default::default()
                },
            );
        },
    );
    let reset_id = Rc::clone(&target);
    let reset = Box::new(move |s: &mut S| {
        edit_clip_by_id(s, "Reset appearance", &reset_id, move |item| {
            item.transform.radius = DEFAULT_LAYER_RADIUS;
            if show_shadow {
                item.shadow = None;
            }
            item.frame = None;
        });
    });
    widgets::section(
        state,
        Section::Appearance,
        None,
        Some(("Reset appearance", reset)),
        move || {
            let mut items = vec![look_row, radius_slider];
            if show_shadow {
                items.push(shadow_slider);
            }
            let mut frame_body = vcol(5.0)
                .w_full()
                .child(section_label("FRAME"))
                .child(frame_tabs);
            if let Some(chrome) = chrome {
                frame_body = frame_body.child(chrome);
            }
            items.push(frame_body);
            widgets::stack(8.0, items)
        },
    )
}
