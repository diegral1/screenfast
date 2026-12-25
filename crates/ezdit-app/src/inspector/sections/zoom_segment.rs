use super::super::pure;
use super::super::{Host, Section, widgets};
use super::zoom::{EFFECTS, PICKER_EFFECTS};
use crate::ui::{hairline, section_label};
use ezdit_model::{Project, ZoomId, ZoomSegment, ZoomSpotlight};
use rune::El;
use std::rc::Rc;
type ZoomLane<S> = widgets::LaneSpec<S, ZoomSegment, ZoomId>;
fn lane<S: Host>() -> ZoomLane<S> {
    (
        |p: &Project| p.zooms.clone().unwrap_or_default(),
        |s: &mut S, l, v| s.set_zooms(l, v),
        |seg: &ZoomSegment| &seg.id,
    )
}
fn update<S: Host>(
    state: &mut S,
    id: &ZoomId,
    label: &'static str,
    edit: impl FnOnce(&mut ZoomSegment),
) {
    let (get, write, _) = lane::<S>();
    widgets::edit_lane(state, label, get, write, |seg| &seg.id == id, edit, |_| {});
}
fn spot_edit(segment: &mut ZoomSegment, edit: impl FnOnce(&mut ZoomSpotlight)) {
    let mut spot = segment.spotlight.unwrap_or_else(pure::default_spotlight);
    edit(&mut spot);
    segment.spotlight = Some(spot);
}
pub(crate) fn view<S: Host>(state: &S, segment: &ZoomSegment) -> El {
    let id = Rc::new(segment.id.clone());
    let spotlight = segment.spotlight.unwrap_or_else(pure::default_spotlight);
    let scale = widgets::lane_pct_slider(
        state,
        lane(),
        (*id).clone(),
        (
            "zoom-segment/scale",
            "Zoom",
            segment.scale,
            pure::ZOOM_MIN,
            pure::ZOOM_MAX,
            false,
        ),
        "Zoom scale",
        |seg, value| seg.scale = value,
        |_| {},
    );
    let transition_ms = (segment
        .ramp_in
        .or(segment.ramp_out)
        .unwrap_or(pure::ZOOM_DEFAULT_LEAD_IN)
        * 1000.0) as f32;
    let transition = widgets::lane_slider(
        state,
        lane(),
        (*id).clone(),
        (
            "zoom-segment/transition",
            "Transition",
            transition_ms,
            500.0,
            4000.0,
            "ms",
            false,
        ),
        "Zoom transition",
        |seg, value| {
            let seconds = f64::from(value) / 1000.0;
            seg.ramp_in = Some(seconds);
            seg.ramp_out = Some(seconds);
        },
        |_| {},
    );
    let effect_index = segment.effect.map_or(0, |effect| {
        PICKER_EFFECTS
            .iter()
            .position(|candidate| *candidate == effect)
            .map_or(0, |position| position + 1)
    });
    let effect_id = Rc::clone(&id);
    let effect_tabs = widgets::tabs(
        state,
        "zoom-segment/effect",
        EFFECTS,
        effect_index,
        move |s, index| {
            update(s, &effect_id, "Zoom effect", |seg| {
                seg.effect = if index == 0 {
                    None
                } else {
                    PICKER_EFFECTS.get(index - 1).copied()
                };
            });
        },
    );
    let spot_id = Rc::clone(&id);
    let spot_toggle = widgets::toggle_row("Spotlight", spotlight.enabled, move |s: &mut S, on| {
        update(s, &spot_id, "Spotlight", |seg| {
            spot_edit(seg, |sp| sp.enabled = on);
        });
    });
    let radius = widgets::lane_pct_slider(
        state,
        lane(),
        (*id).clone(),
        (
            "zoom-segment/radius",
            "Radius",
            spotlight.radius,
            0.05,
            0.9,
            !spotlight.enabled,
        ),
        "Spotlight radius",
        move |seg, v| spot_edit(seg, |sp| sp.radius = v),
        |_| {},
    );
    let remove_id = Rc::clone(&id);
    let remove = move |s: &mut S| {
        let mut zooms = s.project().zooms.clone().unwrap_or_default();
        zooms.retain(|seg| seg.id != *remove_id);
        s.set_zooms("Delete zoom segment", zooms);
        s.ui_mut().selected_zoom = None;
    };
    widgets::section(
        state,
        Section::ZoomSegment,
        Some(format!("×{:.2}", segment.scale)),
        Some(("Delete segment", Box::new(remove))),
        move || {
            widgets::stack(
                8.0,
                vec![
                    scale,
                    transition,
                    section_label("ZOOM EFFECT"),
                    effect_tabs,
                    hairline(),
                    spot_toggle,
                    radius,
                    widgets::note(
                        "Focus follows pointer telemetry from the take. Drag the block on the timeline to move it, and its edges to retime it.",
                    ),
                ],
            )
        },
    )
}
