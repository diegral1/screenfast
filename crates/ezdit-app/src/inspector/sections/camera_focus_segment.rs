use super::super::{ContextPanel, Host, Section, widgets};
use ezdit_model::{CameraFocusId, CameraFocusSegment, Project};
use rune::El;
type CameraLane<S> = widgets::LaneSpec<S, CameraFocusSegment, CameraFocusId>;
fn lane<S: Host>() -> CameraLane<S> {
    (
        |p: &Project| p.camera_focus.clone(),
        |s: &mut S, l, lane| {
            s.edit_project(l, move |project| {
                project.camera_focus = lane;
                true
            });
        },
        |seg: &CameraFocusSegment| &seg.id,
    )
}
pub(crate) fn general<S: Host>(state: &S) -> El {
    let playhead = state.playhead();
    let add = move |s: &mut S| {
        let segment = super::super::pure::create_camera_focus_segment(playhead);
        let id = segment.id.clone();
        s.add_camera_focus("Add camera fullscreen", segment);
        s.ui_mut().selected_camera_focus = Some(id.clone());
        s.ui_mut().open_context(ContextPanel::CameraFocus(id));
    };
    widgets::section(state, Section::CameraFocusSegment, None, None, move || {
        widgets::stack(
            8.0,
            vec![
                widgets::action(
                    state,
                    "Camera Fullscreen",
                    crate::ui::Variant::Secondary,
                    add,
                ),
                widgets::note(
                    "Adds a 4-second segment at the playhead: the camera glides out of its picture-in-picture corner to fill the screen and back. Select the segment on the timeline to retime or adjust its transition.",
                ),
            ],
        )
    })
}
pub(crate) fn view<S: Host>(state: &S, segment: &CameraFocusSegment) -> El {
    let id = segment.id.clone();
    let transition = widgets::lane_slider(
        state,
        lane(),
        id.clone(),
        (
            "camera-focus/transition",
            "Transition",
            (segment.transition_in * 1000.0) as f32,
            150.0,
            3000.0,
            "ms",
            false,
        ),
        "Camera focus transition",
        |seg, value| {
            let seconds = (f64::from(value) / 1000.0).max(0.0);
            seg.transition_in = seconds;
            seg.transition_out = seconds;
        },
        |lane| lane.sort_by(|a, b| a.start.total_cmp(&b.start)),
    );
    let remove = move |s: &mut S| {
        s.remove_camera_focus("Delete camera fullscreen", &id);
        if s.ui().selected_camera_focus.as_ref() == Some(&id) {
            s.ui_mut().selected_camera_focus = None;
        }
        s.ui_mut().close_context();
    };
    widgets::section(
        state,
        Section::CameraFocusSegment,
        Some(format!("{:.1}s", segment.end - segment.start)),
        None,
        move || {
            widgets::stack(
                8.0,
                vec![
                    transition,
                    widgets::note(
                        "The camera glides from its picture-in-picture corner into the screen's exact rectangle (margins and corner radius included) and back over this segment, while the screen shrinks and fades behind it. Drag the block on the timeline to move or retime it.",
                    ),
                    widgets::action(
                        state,
                        "Delete camera fullscreen",
                        crate::ui::Variant::Danger,
                        remove,
                    ),
                ],
            )
        },
    )
}
