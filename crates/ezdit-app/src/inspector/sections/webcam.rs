use super::super::{BlurStatus, Host, Section, widgets};
use crate::ui::{ElExt, caption, hairline, hrow, vcol};
use ezdit_model::{Clip, ClipEffects, ClipPatch, MaskShape, MaskStyle, Shadow};
use rune::{El, el};
const SHAPES: &[(&str, &str)] = &[("circle", "Circle"), ("rounded", "Rounded")];
fn shape_at(index: usize) -> MaskShape {
    match index {
        1 => MaskShape::Rounded,
        _ => MaskShape::Circle,
    }
}
fn clip_patch(mask: MaskStyle) -> ClipPatch {
    ClipPatch {
        mask: Some(Some(mask)),
        ..Default::default()
    }
}
fn shape_glyph(shape: MaskShape, active: bool) -> El {
    let p = crate::theme::palette();
    let fill = if active { p.bone } else { p.muted };
    match shape {
        MaskShape::Circle => el().size(18.0, 18.0).radius(9.0).fill(fill),
        _ => el().size(24.0, 17.0).radius(6.0).fill(fill),
    }
}
fn shape_selector<S: Host>(
    shape: MaskShape,
    on_select: impl Fn(&mut S, MaskShape) + 'static,
) -> El {
    let p = crate::theme::palette();
    let on_select = std::rc::Rc::new(on_select);
    let mut group = hrow(4.0)
        .surface(8.0, p.sunken, p.line)
        .role("radiogroup")
        .label("Webcam shape")
        .w_full()
        .padding(3.0);
    for (index, (_, label)) in SHAPES.iter().enumerate() {
        let candidate = shape_at(index);
        let active = candidate == shape;
        let select = std::rc::Rc::clone(&on_select);
        let cell = vcol(4.0)
            .key(format!("webcam/shape/{index}"))
            .role("radio")
            .label(*label)
            .help(*label)
            .checked(active)
            .focusable(true)
            .grow(1.0)
            .min_w(0.0)
            .h(46.0)
            .items_center()
            .justify_center()
            .radius(6.0)
            .fill(if active { p.raised } else { Default::default() })
            .hover_fill(if active { p.raised } else { p.hover })
            .border(
                1.0,
                if active {
                    p.line_control
                } else {
                    rune::Color::default()
                },
            )
            .on_press(move |s| select(s, candidate))
            .child(shape_glyph(candidate, active))
            .child(caption(*label, if active { p.ink } else { p.faint }).truncate());
        group = group.child(cell);
    }
    group
}
fn status_btn<S: Host>(
    label: &'static str,
    key: &'static str,
    variant: crate::ui::Variant,
    action: fn(&mut S),
) -> El {
    crate::ui::button(label, variant, crate::ui::Size::Sm, move |s: &mut S| {
        action(s)
    })
    .key(key)
}
fn blur_status_view<S: Host>(status: BlurStatus) -> Option<El> {
    let p = crate::theme::palette();
    let note = |text: String, color: rune::Color| caption(text, color).wrap();
    let percent = |fraction: f64| (fraction.clamp(0.0, 1.0) * 100.0).round() as u32;
    Some(match status {
        BlurStatus::Ready => return None,
        BlurStatus::Preparing(progress) => note(
            format!("Preparing background blur… {}%", percent(progress)),
            p.faint,
        ),
        BlurStatus::MissingModel => vcol(6.0)
            .w_full()
            .child(note(
                "Background blur needs the webcam model: one-time 0.44 MB download, \
                 then it works offline."
                    .to_owned(),
                p.muted,
            ))
            .child(status_btn::<S>(
                "Download model",
                "webcam/blur/download",
                crate::ui::Variant::Primary,
                |s: &mut S| s.download_matte_model(),
            )),
        BlurStatus::Downloading(progress) => vcol(6.0)
            .w_full()
            .child(note(
                format!("Downloading webcam model… {}%", percent(progress)),
                p.faint,
            ))
            .child(status_btn::<S>(
                "Cancel download",
                "webcam/blur/download-cancel",
                crate::ui::Variant::Ghost,
                |s: &mut S| s.cancel_matte_download(),
            )),
        BlurStatus::Failed(message) => {
            vcol(6.0)
                .w_full()
                .child(note(message, p.danger))
                .child(status_btn::<S>(
                    "Retry",
                    "webcam/blur/retry",
                    crate::ui::Variant::Secondary,
                    |s: &mut S| s.download_matte_model(),
                ))
        }
    })
}
pub(crate) fn view<S: Host>(state: &S, clip: &Clip) -> El {
    let mask = clip.mask.clone();
    let effects = clip.effects;
    let shape = mask.as_ref().map_or(MaskShape::Rounded, |mask| mask.shape);
    let shadow_opacity = clip
        .shadow
        .as_ref()
        .and_then(|shadow| shadow.opacity)
        .unwrap_or(0.35);
    let blur_on = effects.background_blur_enabled();
    let target = clip.id.clone();
    let shape_id = target.clone();
    let shape_mask = mask.clone();
    let shape_tabs = shape_selector::<S>(shape, move |s, candidate| {
        let mut next = shape_mask.clone().unwrap_or_default();
        next.shape = candidate;
        next.border_width = None;
        next.border_color = None;
        next.keyframes = None;
        s.edit_clip("Mask shape", &shape_id, clip_patch(next));
    });
    let shadow = widgets::clip_pct_slider(
        state,
        &target,
        ("webcam/shadow", "Shadow", shadow_opacity, 0.0, 1.0, false),
        "Webcam shadow",
        |value| ClipPatch {
            shadow: Some(Some(Shadow {
                opacity: Some(value),
                ..Shadow::default()
            })),
            ..Default::default()
        },
    );
    let blur_toggle = widgets::clip_toggle::<S>(
        &target,
        "Background blur",
        blur_on,
        "Background blur",
        move |on| ClipPatch {
            effects: Some(ClipEffects {
                background_blur: Some(on),
                matte: Some(on),
                ..effects
            }),
            ..Default::default()
        },
    );
    let strength_id = target;
    let strength_slider = widgets::clip_pct_slider(
        state,
        &strength_id,
        (
            "webcam/blur-strength",
            "Blur strength",
            effects.background_blur_strength_value(),
            0.0,
            1.0,
            !blur_on,
        ),
        "Blur strength",
        move |value| ClipPatch {
            effects: Some(ClipEffects {
                background_blur_strength: Some(value),
                ..effects
            }),
            ..Default::default()
        },
    );
    let blur_status = blur_status_view::<S>(state.background_blur_status(clip));
    widgets::section(state, Section::Webcam, None, None, move || {
        let mut items = vec![
            shape_tabs,
            hairline(),
            shadow,
            hairline(),
            blur_toggle,
            strength_slider,
        ];
        if let Some(status) = blur_status {
            items.push(status);
        }
        widgets::stack(8.0, items)
    })
}
