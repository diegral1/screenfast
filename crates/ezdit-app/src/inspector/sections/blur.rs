use super::super::{ContextPanel, Host, Section, widgets};
use ezdit_model::{BlurBlock, BlurBlockId, BlurFollowMode, Project};
use rune::El;
use std::rc::Rc;
const FOLLOW: &[(&str, &str)] = &[("fixed", "Fixed"), ("cursor", "Cursor"), ("zoom", "Zoom")];
const FOLLOW_KINDS: [BlurFollowMode; 3] = [
    BlurFollowMode::Fixed,
    BlurFollowMode::Cursor,
    BlurFollowMode::Zoom,
];
type BlurLane<S> = widgets::LaneSpec<S, BlurBlock, BlurBlockId>;
fn lane<S: Host>() -> BlurLane<S> {
    (
        |p: &Project| p.blurs.clone().unwrap_or_default(),
        |s: &mut S, l, v| s.set_blurs(l, v),
        |block: &BlurBlock| &block.id,
    )
}
fn follow_index(follow: BlurFollowMode) -> usize {
    FOLLOW_KINDS
        .iter()
        .position(|kind| *kind == follow)
        .unwrap_or_default()
}
fn follow_at(index: usize) -> BlurFollowMode {
    FOLLOW_KINDS.get(index).copied().unwrap_or_default()
}
fn update<S: Host>(
    state: &mut S,
    id: &BlurBlockId,
    label: &'static str,
    timeline: f64,
    edit: impl FnOnce(&mut BlurBlock),
) {
    widgets::edit_lane(
        state,
        label,
        |p| p.blurs.clone().unwrap_or_default(),
        |s, l, v| s.set_blurs(l, v),
        |block| &block.id == id,
        edit,
        finish(timeline, id),
    );
}
fn finish(timeline: f64, id: &BlurBlockId) -> impl Fn(&mut Vec<BlurBlock>) + Clone + 'static {
    let id = id.clone();
    move |blocks: &mut Vec<BlurBlock>| {
        if let Some(block) = blocks.iter_mut().find(|block| block.id == id) {
            let max_start = (timeline - 0.1).max(0.0);
            block.start = block.start.clamp(0.0, max_start);
            let max_duration = (timeline - block.start).max(0.1);
            block.duration = block.duration.clamp(0.1, max_duration);
        }
        blocks.sort_by(|a, b| a.start.total_cmp(&b.start));
    }
}
pub(crate) fn general<S: Host>(state: &S) -> El {
    let playhead = state.playhead();
    let add = move |s: &mut S| {
        let block = super::super::pure::create_blur_block(playhead);
        let id = block.id.clone();
        let mut next = s.project().blurs.clone().unwrap_or_default();
        next.push(block);
        next.sort_by(|a, b| a.start.total_cmp(&b.start));
        s.set_blurs("Add blur block", next);
        s.ui_mut().selected_blur = Some(id.clone());
        s.ui_mut().open_context(ContextPanel::Blur(id));
    };
    widgets::section(state, Section::Blur, None, None, move || {
        widgets::stack(
            8.0,
            vec![
                widgets::action(
                    state,
                    "Add block at playhead",
                    crate::ui::Variant::Secondary,
                    add,
                ),
                widgets::note(
                    "New blocks start with sensible defaults. Drag blocks directly on the preview to move and resize them; select one on the timeline to edit its follow mode, strength and feather.",
                ),
            ],
        )
    })
}
pub(crate) fn item<S: Host>(state: &S, block: &BlurBlock) -> El {
    let timeline = state.project().duration().max(0.1);
    let id = Rc::new(block.id.clone());
    let follow_id = Rc::clone(&id);
    let follow = widgets::tabs(
        state,
        "blur/follow",
        FOLLOW,
        follow_index(block.follow),
        move |s, index| {
            update(s, &follow_id, "Blur follow", timeline, |block| {
                block.follow = follow_at(index);
            });
        },
    );
    let corner_id = Rc::clone(&id);
    let corner = widgets::scrub_row(
        state,
        "blur/corner",
        "Corner",
        block.radius.unwrap_or(0.22) * 100.0,
        0.0,
        50.0,
        1.0,
        "%",
        move |s, value| {
            update(s, &corner_id, "Blur corner", timeline, |block| {
                block.radius = Some(value / 100.0);
            });
        },
    );
    let strength = widgets::lane_pct_slider(
        state,
        lane(),
        (*id).clone(),
        ("blur/strength", "Strength", block.strength, 0.0, 1.0, false),
        "Blur strength",
        |block, value| block.strength = value,
        finish(timeline, &id),
    );
    let feather = widgets::lane_pct_slider(
        state,
        lane(),
        (*id).clone(),
        ("blur/feather", "Feather", block.feather, 0.0, 0.5, false),
        "Blur feather",
        |block, value| block.feather = value,
        finish(timeline, &id),
    );
    let remove_id = Rc::clone(&id);
    let remove = move |s: &mut S| {
        let mut next = s.project().blurs.clone().unwrap_or_default();
        next.retain(|block| block.id != *remove_id);
        s.set_blurs("Remove blur block", next);
        s.ui_mut().selected_blur = None;
        s.ui_mut().close_context();
    };
    widgets::section(
        state,
        Section::Blur,
        Some(format!("{:.0}%", block.strength * 100.0)),
        None,
        move || {
            widgets::stack(
                8.0,
                vec![
                    follow,
                    strength,
                    feather,
                    corner,
                    widgets::note(
                        "Drag the block on the timeline or preview to move it, and its edges to retime it.",
                    ),
                    widgets::action(state, "Remove block", crate::ui::Variant::Danger, remove),
                ],
            )
        },
    )
}
