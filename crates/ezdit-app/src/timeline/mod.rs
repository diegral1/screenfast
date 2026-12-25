mod edit;
mod geometry;
mod lanes;
mod paint;
mod state;
pub(crate) use self::state::TimelineState;
use self::state::{Drag as Gesture, Edge, SegmentRef};
use crate::theme::{metrics, palette};
use crate::ui::{ElExt, hrow};
use crate::{app::App, shell};
use ezdit_editor::timeline_math::{RULER_HEIGHT, SNAP_THRESHOLD_PX, TIMELINE_TOOLBAR_HEIGHT};
use ezdit_editor::{
    CROSSFADE_EPSILON, ClipMove, TimeRange, TimelineLaneVisibility, TimelineSelection, TrackLayout,
    TrackLayoutRow, clip_intersects_range, collect_snap_targets, find_crossfades, layout_tracks,
    move_clips, snap_move, snap_time, split_clips_at_time, splittable_clips_at_time,
    timeline_density,
};
use ezdit_model::{Clip, ClipId, Project, Track, TrackId, TrackKind, ZoomId};
use rune::tok::TextStyle;
use rune::{Color, El, KeyEvent, Phase, col, el, row, text};
use std::{collections::HashSet, sync::Arc};
pub(crate) fn text_spans(project: &Project) -> Vec<(f64, f64)> {
    let mut spans: Vec<(f64, f64)> = project
        .captions
        .iter()
        .map(|caption| (caption.start, caption.end))
        .collect();
    spans.extend(
        project
            .keystrokes
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|chip| (chip.start, chip.end)),
    );
    spans
}
pub(crate) fn effect_blocks(project: &Project) -> Vec<(f64, f64, SegmentRef, String)> {
    let mut blocks = Vec::new();
    if let Some(zooms) = project.zooms.as_deref() {
        for zoom in zooms {
            blocks.push((
                zoom.start,
                zoom.end,
                SegmentRef::Zoom(zoom.id.clone()),
                zoom_title(zoom),
            ));
        }
    }
    if let Some(blurs) = project.blurs.as_deref() {
        for block in blurs {
            let end = block.start + block.duration;
            blocks.push((
                block.start,
                end,
                SegmentRef::Blur(block.id.clone()),
                "Blur".to_owned(),
            ));
        }
    }
    for segment in &project.camera_focus {
        let target = SegmentRef::CameraFocus(segment.id.clone());
        blocks.push((
            segment.start,
            segment.end,
            target,
            "Camera Fullscreen".to_owned(),
        ));
    }
    blocks
}
type TextBlock = (f64, f64, SegmentRef, String, usize);
pub(crate) fn text_blocks(project: &Project) -> (Vec<TextBlock>, usize) {
    let (rows, row_count) = geometry::pack_text_rows(&text_spans(project));
    let mut blocks = Vec::new();
    for (index, caption) in project.captions.iter().enumerate() {
        let target = SegmentRef::Caption(caption.id.clone());
        blocks.push((
            caption.start,
            caption.end,
            target,
            caption.text.clone(),
            rows[index],
        ));
    }
    let offset = project.captions.len();
    if let Some(chips) = project.keystrokes.as_deref() {
        for (index, chip) in chips.iter().enumerate() {
            let target = SegmentRef::Keystroke(chip.id.clone());
            blocks.push((
                chip.start,
                chip.end,
                target,
                keystroke_title(chip),
                rows[offset + index],
            ));
        }
    }
    (blocks, row_count)
}
pub(crate) fn text_lane_height_for(project: &Project, layout: &TrackLayout) -> f64 {
    if layout.captions_collapsed {
        layout.captions_height
    } else {
        let (_, rows) = geometry::pack_text_rows(&text_spans(project));
        geometry::text_lane_height(rows)
    }
}
fn text_extra_height(project: &Project, layout: &TrackLayout) -> f64 {
    text_lane_height_for(project, layout) - layout.captions_height
}
pub(crate) fn auto_timeline_height(app: &App, window_height: f32) -> f32 {
    geometry::auto_timeline_height(content_height(app), window_height)
}
pub(crate) fn panel(app: &App) -> El {
    if app.collapse.timeline {
        return rail(app);
    }
    let p = palette();
    let mut root = col()
        .key("timeline")
        .w_full()
        .h(app.timeline_h)
        .min_h(0.0)
        .fill(p.panel)
        .clip_rounded(0.0)
        .motion(rune::Spring::NONE)
        .focusable(true)
        .role("region")
        .label("Timeline")
        .on_key(on_key)
        .child(shell::wide_splitter(
            "timeline-splitter",
            false,
            |s: &mut App, phase, dy| s.resize_panel(shell::Panel::Timeline, phase, dy),
        ))
        .children([lanes::toolbar(app), lanes::ruler(app)])
        .child(body(app));
    if let Some(popover) = lanes::add_menu_popover(app) {
        root = root.child(popover);
    }
    root
}
fn rail(app: &App) -> El {
    let p = palette();
    let _ = app;
    col()
        .key("timeline")
        .w_full()
        .h(metrics::RAIL_W)
        .role("button")
        .label("Expand timeline panel")
        .expanded(false)
        .focusable(true)
        .items_center()
        .justify_center()
        .fill(p.panel)
        .on_press(|s: &mut App| s.toggle_timeline())
        .child(
            text("TIMELINE")
                .font(TextStyle::new(10.0, 560.0).tracking(0.9))
                .color(p.faint),
        )
}
fn body(app: &App) -> El {
    let p = palette();
    let project = app.store.project();
    let density =
        timeline_density(f64::from(app.timeline_h) - TIMELINE_TOOLBAR_HEIGHT - RULER_HEIGHT);
    let metrics = ezdit_editor::density_metrics(density);
    let layout = lane_layout(project, app.timeline.lanes, app.timeline_h);
    let viewport = f64::from(app.timeline.viewport_height).max(1.0);
    let total_content = geometry::content_height(&layout, text_extra_height(project, &layout));
    let scroll_top = geometry::clamp_scroll(app.timeline.scroll_top, total_content, viewport);
    let overscan = 160.0;
    let visible = |top: f64, height: f64| {
        ezdit_editor::is_row_visible(top - scroll_top, height, 0.0, viewport, overscan)
    };
    let mut children = vec![
        el().key("timeline/lanes-bg")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(palette().surface),
    ];
    if visible(layout.effects_top, layout.effects_height) {
        children.push(lanes::effects_lane(app, &layout, scroll_top));
    }
    if visible(layout.video_strip_top, metrics.top_strip) {
        children.push(lanes::strip_lane(
            app,
            "timeline/strip/video",
            "VIDEO",
            layout.video_strip_top - scroll_top,
            metrics.top_strip,
            TrackKind::Video,
        ));
    }
    for row in &layout.rows {
        if !visible(row.top, row.height) {
            continue;
        }
        children.push(lanes::track_lane(app, row, scroll_top));
    }
    if visible(layout.bottom_top, metrics.bottom_strip) {
        children.push(lanes::strip_lane(
            app,
            "timeline/strip/audio",
            "AUDIO",
            layout.bottom_top - scroll_top,
            metrics.bottom_strip,
            TrackKind::Audio,
        ));
    }
    let text_height = text_lane_height_for(project, &layout);
    if visible(layout.captions_top, text_height) {
        children.push(lanes::text_lane(app, &layout, scroll_top));
    }
    let duration = project.duration();
    let has_clips = project.clips().next().is_some();
    if has_clips
        && duration > 0.0
        && let Some(x) = app.timeline.visible_x_for_time(duration)
    {
        children.push(
            el().key("timeline/end-marker")
                .absolute(x as f32, 0.0)
                .w(1.0)
                .h_full()
                .fill(palette().line_strong.alpha(0.6)),
        );
    }
    if let Some([x, y, w, h]) = app.timeline.marquee_bounds() {
        children.push(
            el().key("timeline/marquee")
                .absolute(x, y)
                .w(w.max(1.0))
                .h(h.max(1.0))
                .radius(2.0)
                .fill(p.steel.alpha(0.12))
                .border(1.0, p.steel.alpha(0.6)),
        );
    }
    if app.timeline.playhead_visible() {
        children.push(
            el().key("timeline/playhead")
                .absolute(0.0, 0.0)
                .w(1.0)
                .h_full()
                .fill(palette().steel)
                .live_offset(app.timeline.playhead()),
        );
    }
    if let Some(guide) = app.timeline.guide
        && let Some(x) = app.timeline.visible_x_for_time(guide)
    {
        children.push(
            el().key("timeline/snap-guide")
                .absolute(x as f32, 0.0)
                .w(1.0)
                .h_full()
                .fill(palette().warning),
        );
    }
    el().key("timeline/lanes")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(palette().surface)
        .clip_rounded(0.0)
        .on_layout(|s: &mut App, rect: [f32; 4]| {
            let content = content_height(s);
            let duration = s.store.project().duration();
            s.timeline.set_viewport(rect[2], rect[3], content, duration);
        })
        .on_wheel(|s: &mut App, event, _| {
            wheel(s, event);
            true
        })
        .on_drag(|s: &mut App, d, tx| lanes_drag(s, d, tx))
        .children(children)
}
fn on_key(app: &mut App, event: &KeyEvent, _tx: &mut rune::Tx) -> bool {
    match &event.key {
        rune::Key::Text(value) if value == "s" && !event.mods.cmd && !event.mods.ctrl => {
            split_at_playhead(app);
            true
        }
        rune::Key::Delete | rune::Key::Backspace => {
            delete_selected(app);
            true
        }
        _ => false,
    }
}
pub(crate) fn content_height(app: &App) -> f64 {
    let project = app.store.project();
    let layout = lane_layout(project, app.timeline.lanes, app.timeline_h);
    geometry::content_height(&layout, text_extra_height(project, &layout))
}
fn lane_layout(project: &Project, lanes: TimelineLaneVisibility, timeline_h: f32) -> TrackLayout {
    let density = timeline_density(f64::from(timeline_h) - TIMELINE_TOOLBAR_HEIGHT - RULER_HEIGHT);
    let has_effects = project.zooms.as_deref().is_some_and(|z| !z.is_empty())
        || project.blurs.as_deref().is_some_and(|b| !b.is_empty())
        || !project.camera_focus.is_empty();
    let has_text = !project.captions.is_empty()
        || project
            .keystrokes
            .as_deref()
            .is_some_and(|chips| !chips.is_empty());
    let effective = TimelineLaneVisibility {
        effects: if has_effects {
            Some(true)
        } else {
            lanes.effects
        },
        captions: if has_text { Some(true) } else { lanes.captions },
    };
    let layout = layout_tracks(&project.tracks, density, effective);
    geometry::audio_strip_above_audio_rows(geometry::merge_sfx_rows(layout, &project.tracks))
}
pub(crate) fn lane(_app: &App, key: String, y: f64, height: f64, label: El, blocks: Vec<El>) -> El {
    let p = palette();
    row()
        .key(key.clone())
        .absolute(0.0, y as f32)
        .w_full()
        .h(height as f32)
        .child(
            hrow(6.0)
                .w(state::LABEL_WIDTH as f32)
                .h_full()
                .px(8.0)
                .fill(p.surface)
                .border_sides([0.0, 1.0, 0.0, 0.0], p.line)
                .child(label),
        )
        .child(
            el().key(format!("{key}/blocks"))
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .clip_rounded(0.0)
                .children(blocks),
        )
}
fn wheel(app: &mut App, event: rune::WheelEvent) {
    let duration = app.store.project().duration();
    let content = content_height(app);
    if event.mods.cmd || event.mods.ctrl {
        let factor = (f64::from(event.dy) * 0.0025).exp();
        app.timeline.zoom_by(factor, Some(event.x), duration);
    } else if event.mods.shift {
        app.timeline
            .scroll_by(f64::from(event.dy), 0.0, content, duration);
    } else {
        app.timeline
            .scroll_by(f64::from(event.dx), f64::from(event.dy), content, duration);
    }
}
fn commit(app: &mut App, label: &'static str, next: Project) {
    app.store.replace(label, Arc::new(next));
}
fn split_candidates(app: &App, project: &Project) -> Vec<ClipId> {
    if app.timeline.selected_clips.is_empty() {
        match &app.timeline.selection {
            Some(TimelineSelection::Clip(id)) => vec![ClipId::from(id.clone())],
            _ => project.clips().map(|clip| clip.id.clone()).collect(),
        }
    } else {
        app.timeline.selected_clips.iter().cloned().collect()
    }
}
pub(crate) fn can_split(app: &App) -> bool {
    let project = app.store.project();
    let candidates = split_candidates(app, project);
    !splittable_clips_at_time(project, &candidates, app.transport.time()).is_empty()
}
pub(crate) fn can_delete(app: &App) -> bool {
    !app.timeline.selected_clips.is_empty()
        || !app.timeline.selected_segments.is_empty()
        || app.timeline.selected_blur.is_some()
        || app.timeline.selection.is_some()
}
pub(crate) fn split_at_playhead(app: &mut App) {
    let time = app.transport.time();
    let project = app.store.project();
    let candidates = split_candidates(app, project);
    let targets = splittable_clips_at_time(project, &candidates, time);
    if targets.is_empty() {
        app.toast_info("Nothing to split", "Move the playhead over a clip first.");
        return;
    }
    let next = split_clips_at_time(project, &targets, time);
    commit(app, "Split clips", next);
}
pub(crate) fn delete_selected(app: &mut App) {
    if !app.timeline.selected_clips.is_empty() || !app.timeline.selected_segments.is_empty() {
        let ids: Vec<ClipId> = app.timeline.selected_clips.iter().cloned().collect();
        let segments: Vec<SegmentRef> = app.timeline.selected_segments.iter().cloned().collect();
        let next = edit::delete_items(app.store.project(), &ids, &segments);
        commit(app, "Delete selection", next);
        app.timeline.clear_selection(&mut app.store);
        sync_inspector_selection(app);
        return;
    }
    if let Some(id) = app.timeline.selected_blur.clone() {
        let next = edit::delete_blur(app.store.project(), &id);
        commit(app, "Delete blur", next);
        app.timeline.selected_blur = None;
        sync_inspector_selection(app);
        return;
    }
    let Some(selection) = app.timeline.selection.clone() else {
        return;
    };
    let next = edit::delete_selection(app.store.project(), &selection);
    commit(app, "Delete block", next);
    app.timeline.clear_selection(&mut app.store);
    sync_inspector_selection(app);
}
fn sync_inspector_selection(app: &mut App) {
    app.inspector_ui.selected_zoom = None;
    app.inspector_ui.selected_caption = None;
    app.inspector_ui.selected_keystroke = None;
    app.inspector_ui.selected_camera_focus = None;
    app.inspector_ui.selected_blur = app.timeline.selected_blur.clone();
    app.preview.selected_blur = app.timeline.selected_blur.clone();
    if app.timeline.selected_blur.is_some() {
        app.focus_left_tab();
        return;
    }
    match &app.timeline.selection {
        Some(TimelineSelection::Zoom(id)) => {
            app.inspector_ui.selected_zoom = Some(ZoomId::from(id.as_str()))
        }
        Some(TimelineSelection::Caption(id)) => {
            app.inspector_ui.selected_caption = Some(ezdit_model::CaptionId::from(id.as_str()))
        }
        Some(TimelineSelection::Keystroke(id)) => {
            app.inspector_ui.selected_keystroke = Some(ezdit_model::KeystrokeId::from(id.as_str()))
        }
        Some(TimelineSelection::CameraFocus(id)) => {
            app.inspector_ui.selected_camera_focus =
                Some(ezdit_model::CameraFocusId::from(id.as_str()));
        }
        Some(TimelineSelection::Clip(_)) | Some(TimelineSelection::Blur(_)) | None => {}
    }
    app.focus_left_tab();
}
fn begin_transaction(app: &mut App, label: &'static str) {
    if !app.store.in_transaction() {
        app.store.begin_transaction(label);
    }
}
fn finish_gesture(app: &mut App, cancelled: bool) {
    if cancelled {
        app.store.cancel_transaction();
    } else {
        app.store.commit_transaction();
    }
    app.timeline.end_drag();
}
pub(crate) fn select_clip(app: &mut App, clip_id: &ClipId) {
    app.timeline.select_clip(clip_id, &mut app.store);
    app.inspector_ui.tab = crate::inspector::Tab::Clip;
    sync_inspector_selection(app);
}
pub(crate) fn scrub(app: &mut App, d: &mut rune::Drag) {
    let duration = app.store.project().duration();
    let x = f64::from(d.x);
    match d.phase {
        Phase::Down => {
            // Pause playback for the whole drag so the clock/audio/follow
            // cannot fight the pointer; remember to resume on release.
            if app.timeline.begin_scrub(&app.transport, x, duration) {
                app.pause_audio_for_scrub();
            }
        }
        Phase::Move => {
            app.timeline.update_scrub(&app.transport, x, duration);
        }
        Phase::Up => {
            if !d.escaped() {
                app.timeline.update_scrub(&app.transport, x, duration);
            }
            if let Some((time, resume)) = app.timeline.end_scrub(&app.transport, d.escaped())
                && resume
            {
                app.resume_playback_after_scrub(time);
            }
        }
    }
}
fn lanes_drag(app: &mut App, d: &mut rune::Drag, tx: &mut rune::Tx) {
    match d.phase {
        Phase::Down => {
            let x = f64::from(d.x);
            let y = f64::from(d.y);
            if x < state::LABEL_WIDTH {
                return;
            }
            let (layout, scroll) = layout_and_scroll(app);
            if clip_at(app, &layout, scroll, x, y) || segment_at(app, &layout, scroll, x, y) {
                return;
            }
            let mods = tx.mods();
            let additive = mods.shift || mods.cmd || mods.ctrl;
            if !additive {
                app.timeline.clear_selection(&mut app.store);
                sync_inspector_selection(app);
            }
            app.timeline.begin_marquee(x, y, additive);
        }
        Phase::Move => {
            if app.timeline.marquee.is_none() {
                return;
            }
            app.timeline.update_marquee(f64::from(d.x), f64::from(d.y));
            marquee_select(app);
        }
        Phase::Up => {
            if app.timeline.marquee.is_some() {
                marquee_select(app);
                app.timeline.end_drag();
            }
        }
    }
}
fn lane_scroll(app: &App, layout: &TrackLayout) -> f64 {
    let viewport = f64::from(app.timeline.viewport_height).max(1.0);
    geometry::clamp_scroll(
        app.timeline.scroll_top,
        geometry::content_height(layout, text_extra_height(app.store.project(), layout)),
        viewport,
    )
}
fn row_for<'a>(
    layout: &'a TrackLayout,
    tracks: &[Track],
    track: &Track,
) -> Option<&'a TrackLayoutRow> {
    layout
        .rows
        .iter()
        .find(|row| row.track_id == track.id)
        .or_else(|| {
            if geometry::is_sfx_track(track) {
                layout.rows.iter().find(|row| {
                    tracks
                        .iter()
                        .any(|other| other.id == row.track_id && geometry::is_sfx_track(other))
                })
            } else {
                None
            }
        })
}
fn layout_and_scroll(app: &App) -> (TrackLayout, f64) {
    let layout = lane_layout(app.store.project(), app.timeline.lanes, app.timeline_h);
    let scroll = lane_scroll(app, &layout);
    (layout, scroll)
}
fn segment_at(app: &App, layout: &TrackLayout, scroll: f64, x: f64, y: f64) -> bool {
    let project = app.store.project();
    let block_hit = |start: f64, end: f64| {
        let (offset, width) = block_span(app, start, end);
        let left = state::LABEL_WIDTH + f64::from(offset);
        x >= left && x <= left + f64::from(width)
    };
    let effects_top = layout.effects_top - scroll;
    if !layout.effects_collapsed
        && y >= effects_top + 2.0
        && y < effects_top + layout.effects_height - 2.0
        && effect_blocks(project)
            .iter()
            .any(|(s, e, _, _)| block_hit(*s, *e))
    {
        return true;
    }
    let text_height = text_lane_height_for(project, layout);
    let text_top = layout.captions_top - scroll;
    if !layout.captions_collapsed && y >= text_top && y < text_top + text_height {
        let (blocks, row_count) = text_blocks(project);
        for (start, end, _, _, row) in blocks {
            let (pill_y, pill_h) = geometry::text_pill_rect(row, row_count, text_height);
            if y >= text_top + pill_y && y < text_top + pill_y + pill_h && block_hit(start, end) {
                return true;
            }
        }
    }
    false
}
fn clip_at(app: &App, layout: &TrackLayout, scroll: f64, x: f64, y: f64) -> bool {
    let project = app.store.project();
    for track in &project.tracks {
        let Some(row) = row_for(layout, &project.tracks, track) else {
            continue;
        };
        let top = row.top - scroll;
        if y < top + 3.0 || y > top + row.height - 3.0 {
            continue;
        }
        for clip in &track.clips {
            let (offset, width) = block_span(app, clip.start, clip.start + clip.duration);
            let left = state::LABEL_WIDTH + f64::from(offset);
            if x >= left && x <= left + f64::from(width) {
                return true;
            }
        }
    }
    false
}
fn marquee_select(app: &mut App) {
    let Some(marquee) = app.timeline.marquee.clone() else {
        return;
    };
    let [x, y, w, h] = marquee.bounds();
    let x0 = f64::from(x).max(state::LABEL_WIDTH);
    let x1 = (f64::from(x) + f64::from(w)).max(x0);
    let y0 = f64::from(y);
    let y1 = f64::from(y) + f64::from(h);
    let a = app.timeline.time_at(x0);
    let b = app.timeline.time_at(x1);
    let range = TimeRange {
        start: a.min(b),
        end: a.max(b),
    };
    let mut ids = Vec::new();
    let mut segments: Vec<SegmentRef> = Vec::new();
    {
        let project = app.store.project();
        let layout = lane_layout(project, app.timeline.lanes, app.timeline_h);
        let scroll = lane_scroll(app, &layout);
        for track in &project.tracks {
            let Some(row) = row_for(&layout, &project.tracks, track) else {
                continue;
            };
            let top = row.top - scroll;
            if top + row.height < y0 || top > y1 {
                continue;
            }
            for clip in &track.clips {
                if clip_intersects_range(clip.start, clip.duration, range) {
                    ids.push(clip.id.clone());
                }
            }
        }
        if !layout.effects_collapsed {
            let top = layout.effects_top - scroll;
            if !(top + layout.effects_height < y0 || top > y1) {
                for (start, end, target, _) in effect_blocks(project) {
                    if clip_intersects_range(start, end - start, range) {
                        segments.push(target);
                    }
                }
            }
        }
        if !layout.captions_collapsed {
            let text_height = text_lane_height_for(project, &layout);
            let text_top = layout.captions_top - scroll;
            if !(text_top + text_height < y0 || text_top > y1) {
                let (blocks, row_count) = text_blocks(project);
                for (start, end, target, _, row) in blocks {
                    let (pill_y, pill_h) = geometry::text_pill_rect(row, row_count, text_height);
                    let pill_top = text_top + pill_y;
                    if !(pill_top + pill_h < y0 || pill_top > y1)
                        && clip_intersects_range(start, end - start, range)
                    {
                        segments.push(target);
                    }
                }
            }
        }
    }
    app.timeline.apply_marquee(ids, segments, &mut app.store);
    sync_inspector_selection(app);
}
fn clip_drag(
    app: &mut App,
    d: &mut rune::Drag,
    tx: &mut rune::Tx,
    clip_id: &ClipId,
    track_id: &TrackId,
) {
    match d.phase {
        Phase::Down => {
            let mods = tx.mods();
            if mods.cmd || mods.ctrl {
                app.timeline.toggle_clip(clip_id, &mut app.store);
                sync_inspector_selection(app);
                return;
            }
            if mods.shift {
                let project = app.store.project_arc();
                app.timeline
                    .select_clip_range(&project, clip_id, &mut app.store);
                sync_inspector_selection(app);
                return;
            }
            let keep_multi = app.timeline.selected_clips.contains(clip_id)
                && app.timeline.selected_clips.len() > 1;
            if !keep_multi {
                select_clip(app, clip_id);
            }
            let edge = if d.w > 18.0 && d.x <= 7.0 {
                Some(Edge::Start)
            } else if d.w > 18.0 && d.x >= d.w - 7.0 {
                Some(Edge::End)
            } else {
                None
            };
            if let Some(edge) = edge {
                app.timeline.begin_trim(app.store.project(), clip_id, edge);
                begin_transaction(app, "Trim clip");
            } else {
                app.timeline
                    .begin_clip_drag(app.store.project(), clip_id, track_id);
                begin_transaction(app, "Move clip");
            }
        }
        Phase::Move => match app.timeline.drag {
            Some(Gesture::Trim(_)) => trim_move(app, d),
            Some(Gesture::Clip(_)) => clip_move(app, d),
            _ => {}
        },
        Phase::Up => {
            apply_pending_drop(app);
            finish_gesture(app, d.escaped())
        }
    }
}
fn apply_pending_drop(app: &mut App) {
    let pending = match app.timeline.drag.as_ref() {
        Some(Gesture::Clip(drag)) => drag.pending_track.clone().map(|track| {
            (
                drag.original.clone(),
                drag.clip_id.clone(),
                track,
                drag.pending_start,
            )
        }),
        _ => None,
    };
    if let Some((original, clip_id, track, start)) = pending {
        let next = move_clips(
            &original,
            &[ClipMove {
                clip_id,
                track_id: Some(track),
                start,
            }],
        );
        commit(app, "Move clip", next);
    }
}
fn clip_move(app: &mut App, d: &mut rune::Drag) {
    let time = app.transport.time();
    let (next, guide, target, start, multi) = {
        let Some(Gesture::Clip(drag)) = app.timeline.drag.as_ref() else {
            return;
        };
        let pps = app.timeline.pixels_per_second.max(1.0);
        let multi = drag.members.len() > 1;
        let layout = lane_layout(&drag.original, app.timeline.lanes, app.timeline_h);
        let source_kind = drag
            .original
            .tracks
            .iter()
            .find(|track| track.id == drag.source_track)
            .map(|track| track.kind);
        let source_row = layout
            .rows
            .iter()
            .find(|row| row.track_id == drag.source_track);
        let center = source_row.map_or(0.0, |row| row.top + row.height * 0.5) + f64::from(d.dy);
        let target = if multi {
            drag.source_track.clone()
        } else {
            layout
                .rows
                .iter()
                .find(|row| {
                    center >= row.top
                        && center < row.top + row.height
                        && Some(row.kind) == source_kind
                        && !drag
                            .original
                            .tracks
                            .iter()
                            .any(|track| track.id == row.track_id && track.locked)
                })
                .map_or_else(|| drag.source_track.clone(), |row| row.track_id.clone())
        };
        let raw = drag.origin_start + f64::from(d.dx) / pps;
        let (start, guide) = if app.timeline.snapping {
            let excluded: HashSet<ClipId> =
                drag.members.iter().map(|m| m.clip_id.clone()).collect();
            let targets = collect_snap_targets(&drag.original, &excluded, time);
            let snapped = snap_move(raw, drag.duration, &targets, SNAP_THRESHOLD_PX / pps, None);
            (snapped.start, snapped.guide)
        } else {
            (raw.max(0.0), None)
        };
        let same_track = multi || target == drag.source_track;
        let next = if same_track {
            let delta = start - drag.origin_start;
            let moves: Vec<ClipMove> = if multi {
                drag.members
                    .iter()
                    .map(|member| ClipMove {
                        clip_id: member.clip_id.clone(),
                        track_id: Some(member.track_id.clone()),
                        start: (member.origin_start + delta).max(0.0),
                    })
                    .collect()
            } else {
                vec![ClipMove {
                    clip_id: drag.clip_id.clone(),
                    track_id: Some(target.clone()),
                    start,
                }]
            };
            move_clips(&drag.original, &moves)
        } else {
            drag.original.clone()
        };
        (next, guide, target, start, multi)
    };
    let cross_track =
        !multi
            && app.timeline.drag.as_ref().is_some_and(
                |drag| matches!(drag, Gesture::Clip(clip) if clip.source_track != target),
            );
    if cross_track {
        if let Some(Gesture::Clip(drag)) = app.timeline.drag.as_mut() {
            drag.pending_track = Some(target);
            drag.pending_start = start;
        }
    } else {
        commit(app, "Move clip", next);
    }
    app.timeline.guide = guide;
}
fn snap_trim(
    app: &App,
    original: &Project,
    raw: f64,
    excluded: &HashSet<ClipId>,
) -> ezdit_editor::SnapResult {
    let pps = app.timeline.pixels_per_second.max(1.0);
    if app.timeline.snapping {
        let targets = collect_snap_targets(original, excluded, app.transport.time());
        let tick = Some(ezdit_editor::tick_interval(pps));
        snap_time(raw.max(0.0), &targets, SNAP_THRESHOLD_PX / pps, tick)
    } else {
        ezdit_editor::SnapResult {
            time: raw.max(0.0),
            target: None,
        }
    }
}
fn trim_move(app: &mut App, d: &mut rune::Drag) {
    let (next, guide) = {
        let Some(Gesture::Trim(drag)) = app.timeline.drag.as_ref() else {
            return;
        };
        let Some(clip) = drag.original.find_clip(&drag.clip_id) else {
            return;
        };
        let pps = app.timeline.pixels_per_second.max(1.0);
        let origin = match drag.edge {
            Edge::Start => clip.start,
            Edge::End => clip.start + clip.duration,
        };
        let raw = (origin + f64::from(d.dx) / pps).max(0.0);
        let excluded: HashSet<ClipId> = [drag.clip_id.clone()].into_iter().collect();
        let snapped = snap_trim(app, &drag.original, raw, &excluded);
        let next = edit::trim_clip(&drag.original, &drag.clip_id, drag.edge, snapped.time);
        (next, snapped.target.map(|target| target.time))
    };
    commit(app, "Trim clip", next);
    app.timeline.guide = guide;
}
fn fade_drag(app: &mut App, d: &mut rune::Drag, clip_id: &ClipId, edge: Edge) {
    match d.phase {
        Phase::Down => {
            select_clip(app, clip_id);
            let origin_fade =
                app.store
                    .project()
                    .find_clip(clip_id)
                    .map_or(0.0, |clip| match edge {
                        Edge::Start => edit::clip_fades(clip).0,
                        Edge::End => edit::clip_fades(clip).1,
                    });
            app.timeline.begin_fade(app.store.project(), origin_fade);
            begin_transaction(app, "Fade clip");
        }
        Phase::Move => {
            let Some(Gesture::Fade(drag)) = app.timeline.drag.as_ref() else {
                return;
            };
            let pps = app.timeline.pixels_per_second.max(1.0);
            let raw = geometry::fade_drag_value(drag.origin_fade, d.dx, pps, edge == Edge::Start);
            let next = edit::set_clip_fade(&drag.original, clip_id, edge, raw);
            commit(app, "Fade clip", next);
        }
        Phase::Up => finish_gesture(app, d.escaped()),
    }
}
pub(crate) fn segment_drag(
    app: &mut App,
    d: &mut rune::Drag,
    target: &SegmentRef,
    edge: Option<Edge>,
) {
    match d.phase {
        Phase::Down => {
            app.timeline.select_segment(target, &mut app.store);
            sync_inspector_selection(app);
            let (start, end) =
                edit::segment_bounds(app.store.project(), target).unwrap_or((0.0, 0.0));
            app.timeline
                .begin_segment(app.store.project(), target.clone(), edge, start, end);
            begin_transaction(app, "Edit block");
        }
        Phase::Move => {
            let (next, guide) = {
                let Some(Gesture::Segment(drag)) = app.timeline.drag.as_ref() else {
                    return;
                };
                let pps = app.timeline.pixels_per_second.max(1.0);
                let raw = match drag.edge {
                    Some(Edge::End) => drag.end_on_timeline + f64::from(d.dx) / pps,
                    _ => drag.start + f64::from(d.dx) / pps,
                };
                let snapped = snap_trim(app, &drag.original, raw, &HashSet::new());
                let next = match drag.edge {
                    Some(edge) => {
                        edit::trim_segment(&drag.original, &drag.target, edge, snapped.time)
                    }
                    None => edit::move_segment(&drag.original, &drag.target, snapped.time),
                };
                (next, snapped.target.map(|target| target.time))
            };
            commit(app, "Edit block", next);
            app.timeline.guide = guide;
        }
        Phase::Up => finish_gesture(app, d.escaped()),
    }
}
pub(crate) fn toggle_mute(app: &mut App, track_id: &TrackId) {
    toggle_track(
        app,
        "Mute track",
        track_id,
        |track| track.muted,
        edit::set_track_muted,
    );
}
pub(crate) fn toggle_sfx_mute(app: &mut App) {
    let muted = sfx_flag(app, |track| track.muted);
    commit(
        app,
        "Mute SFX",
        edit::set_sfx_muted(app.store.project(), !muted),
    );
}
pub(crate) fn toggle_sfx_lock(app: &mut App) {
    let locked = sfx_flag(app, |track| track.locked);
    commit(
        app,
        "Lock SFX",
        edit::set_sfx_locked(app.store.project(), !locked),
    );
}
pub(crate) fn toggle_lock(app: &mut App, track_id: &TrackId) {
    toggle_track(
        app,
        "Lock track",
        track_id,
        |track| track.locked,
        edit::set_track_locked,
    );
}
fn toggle_track(
    app: &mut App,
    label: &'static str,
    track_id: &TrackId,
    flag: fn(&Track) -> bool,
    set: fn(&Project, &TrackId, bool) -> Project,
) {
    let current = app
        .store
        .project()
        .tracks
        .iter()
        .find(|track| &track.id == track_id)
        .is_some_and(flag);
    commit(app, label, set(app.store.project(), track_id, !current));
}
fn sfx_flag(app: &App, flag: fn(&Track) -> bool) -> bool {
    app.store
        .project()
        .tracks
        .iter()
        .filter(|track| geometry::is_sfx_track(track))
        .all(flag)
}
pub(crate) fn add_zoom(app: &mut App) {
    add_block(app, "Add zoom", edit::insert_zoom_at, SegmentRef::Zoom);
}
pub(crate) fn add_camera_focus(app: &mut App) {
    add_block(
        app,
        "Add camera fullscreen",
        edit::insert_camera_focus_at,
        SegmentRef::CameraFocus,
    );
}
pub(crate) fn add_blur(app: &mut App) {
    add_block(app, "Add blur", edit::insert_blur_at, SegmentRef::Blur);
}
pub(crate) fn add_caption(app: &mut App) {
    add_block(
        app,
        "Add caption",
        edit::insert_caption_at,
        SegmentRef::Caption,
    );
}
pub(crate) fn add_keystroke(app: &mut App) {
    add_block(
        app,
        "Add keystroke",
        edit::insert_keystroke_at,
        SegmentRef::Keystroke,
    );
}
fn add_block<I>(
    app: &mut App,
    label: &'static str,
    insert: fn(&Project, f64) -> (Project, I),
    wrap: fn(I) -> SegmentRef,
) {
    let time = app.transport.time();
    let (next, id) = insert(app.store.project(), time);
    commit(app, label, next);
    app.timeline.select_segment(&wrap(id), &mut app.store);
    sync_inspector_selection(app);
}
pub(crate) fn add_track(app: &mut App, kind: TrackKind) {
    let next = ezdit_editor::ops::add_track(app.store.project(), kind, None);
    commit(app, "Add track", next);
}
pub(crate) fn block_span(app: &App, start: f64, end: f64) -> (f32, f32) {
    let pps = app.timeline.pixels_per_second.max(1.0);
    let x = ezdit_editor::time_to_x(start, pps) - app.timeline.scroll_left;
    let width = ((end - start) * pps).max(2.0);
    (x as f32, width as f32)
}
pub(crate) fn crossfade_marks(app: &App, track: &Track, height: f64) -> Vec<El> {
    if track.kind != TrackKind::Video {
        return Vec::new();
    }
    find_crossfades(&track.clips, CROSSFADE_EPSILON)
        .into_iter()
        .map(|mark| {
            el().key(format!("timeline/crossfade/{}", mark.left_clip_id))
                .absolute(app.timeline.x_for_time(mark.time) as f32 - 4.0, 3.0)
                .size(8.0, (height - 6.0) as f32)
                .radius(2.0)
                .fill(palette().steel.alpha(0.22))
        })
        .collect()
}
pub(crate) fn track_colors(project: &Project, track: &Track) -> (Color, Color) {
    if geometry::is_sfx_track(track) {
        return crate::theme::sfx_color();
    }
    let index = project
        .tracks
        .iter()
        .filter(|candidate| candidate.kind == track.kind && !geometry::is_sfx_track(candidate))
        .position(|candidate| candidate.id == track.id)
        .unwrap_or(0);
    match track.kind {
        TrackKind::Video => crate::theme::video_track_color(index),
        TrackKind::Audio => crate::theme::audio_track_color(index),
    }
}
pub(crate) fn tile_label(label: &str) -> El {
    text(label.to_owned())
        .font(TextStyle::new(9.5, 600.0).tracking(0.8))
        .color(palette().faint)
        .truncate()
}
pub(crate) fn lane_action(
    label: &'static str,
    glyph: &'static rune::text::Icon,
    help: &'static str,
    on_press: impl Fn(&mut App) + 'static,
) -> El {
    let p = palette();
    row()
        .role("button")
        .label(label)
        .help(help)
        .focusable(true)
        .h(18.0)
        .px(4.0)
        .gap(3.0)
        .radius(4.0)
        .items_center()
        .hover_fill(p.raised)
        .on_press(move |s: &mut App| on_press(s))
        .child(rune::icon(glyph, 11.0).color(p.ghost))
}
fn fade_pin(clip_id: &ClipId, edge: Edge, center_x: f32, accent: Color, strong: bool) -> El {
    let (slug, label, help) = match edge {
        Edge::Start => ("fade-in", "Fade-in handle", "Drag to adjust the fade-in"),
        Edge::End => ("fade-out", "Fade-out handle", "Drag to adjust the fade-out"),
    };
    let pin_id = clip_id.clone();
    el().key(format!("timeline/clip/{clip_id}/{slug}"))
        .absolute(
            center_x - geometry::FADE_PIN_SIZE * 0.5,
            geometry::FADE_PIN_TOP,
        )
        .size(geometry::FADE_PIN_SIZE, geometry::FADE_PIN_SIZE)
        .radius(geometry::FADE_PIN_SIZE * 0.5)
        .centered()
        .fill(if strong { accent } else { accent.alpha(0.3) })
        .border(1.5, Color::WHITE.alpha(if strong { 0.9 } else { 0.45 }))
        .hover_fill(accent)
        .cursor(rune::Cursor::ResizeEw)
        .hit()
        .label(label)
        .help(help)
        .on_drag(move |s: &mut App, d, _| fade_drag(s, d, &pin_id, edge))
        .child(
            el().size(4.0, 4.0)
                .radius(2.0)
                .fill(Color::WHITE.alpha(0.9)),
        )
}
fn embedded_waveform(
    app: &App,
    track: &Track,
    clip: &Clip,
    accent: Color,
) -> Option<(Arc<Vec<f64>>, std::ops::Range<usize>, Color)> {
    if clip.kind == ezdit_model::ClipKind::Image {
        return None;
    }
    let media_id = clip.media_id.as_ref()?;
    let project = app.store.project();
    let asset = project
        .assets
        .as_deref()
        .unwrap_or_default()
        .iter()
        .find(|asset| &asset.id == media_id)?;
    if !asset.metadata.has_audio {
        return None;
    }
    let peaks = app.waveform_peaks(media_id)?;
    if peaks.is_empty() {
        return None;
    }
    let range = if asset.metadata.duration.is_finite() && asset.metadata.duration > 0.0 {
        let from = (clip.source_in.max(0.0) / asset.metadata.duration * peaks.len() as f64).floor()
            as usize;
        let to = (((clip.source_in + clip.duration).max(clip.source_in) / asset.metadata.duration)
            * peaks.len() as f64)
            .ceil() as usize;
        let from = from.min(peaks.len());
        from..to.max(from + 1).min(peaks.len())
    } else {
        0..peaks.len()
    };
    if range.is_empty() {
        return None;
    }
    let muted = clip.muted || track.muted;
    let color = accent.alpha(if muted { 0.22 } else { 0.55 });
    Some((peaks, range, color))
}
fn block_shell(
    key: String,
    geom: (f32, f32, f32, f32, f32),
    colors: (Color, Color, Color),
    label: String,
    on_drag: impl Fn(&mut App, &mut rune::Drag, &mut rune::Tx) + 'static,
    title_row: El,
) -> El {
    let (x, y, width, height, radius) = geom;
    let (fill, border, accent) = colors;
    el().key(key)
        .absolute(x, y)
        .w(width)
        .h(height)
        .radius(radius)
        .clip_rounded(radius)
        .fill(fill)
        .border(1.0, border)
        .role("button")
        .label(label)
        .focusable(true)
        .on_drag(on_drag)
        .children([
            el().absolute(0.0, 0.0).w(3.0).h_full().fill(accent),
            title_row,
        ])
}
pub(crate) fn clip_view(
    app: &App,
    track: &Track,
    clip: &Clip,
    height: f64,
    colors: (Color, Color),
) -> El {
    let p = palette();
    let (x, width) = block_span(app, clip.start, clip.start + clip.duration);
    let selected = app.timeline.clip_is_selected(&clip.id);
    let (lane, accent) = colors;
    let glyph = match clip.kind {
        ezdit_model::ClipKind::Screen => &crate::icons::Monitor,
        ezdit_model::ClipKind::Webcam => &crate::icons::Video,
        ezdit_model::ClipKind::Video => &crate::icons::Film,
        ezdit_model::ClipKind::Image => &crate::icons::Image,
        ezdit_model::ClipKind::Audio => &crate::icons::Music,
    };
    let clip_id = clip.id.clone();
    let track_id = track.id.clone();
    let duration_label = ezdit_editor::format_duration(clip.duration);
    let body_height = (height - 6.0).max(8.0);
    let title_row = row()
        .absolute(8.0, 0.0)
        .w((width - 12.0).max(0.0))
        .h_full()
        .gap(4.0)
        .items_center()
        .child(
            el().size(14.0, 14.0)
                .radius(3.0)
                .centered()
                .fill(accent.alpha(0.22))
                .child(rune::icon(glyph, 9.0).color(accent)),
        )
        .child(
            text(clip.name.clone())
                .font(TextStyle::new(9.5, 520.0))
                .color(p.ink)
                .trunc_grow(),
        )
        .child(
            text(duration_label.clone())
                .font(TextStyle::new(8.5, 460.0).mono())
                .color(p.muted)
                .truncate(),
        );
    let border = if selected { accent } else { accent.alpha(0.7) };
    let mut block = block_shell(
        format!("timeline/clip/{}", clip.id),
        (x, 3.0, width, body_height as f32, 5.0),
        (lane, border, accent),
        format!("{} clip, {duration_label}", clip.name),
        move |s: &mut App, d: &mut rune::Drag, tx: &mut rune::Tx| {
            clip_drag(s, d, tx, &clip_id, &track_id)
        },
        title_row,
    );
    if let Some((peaks, range, waveform_color)) = embedded_waveform(app, track, clip, accent) {
        let strip_height = (body_height as f32 * 0.42).max(4.0);
        let strip_top = (body_height as f32 - strip_height).max(0.0);
        let waveform_key = format!("timeline/clip/{}/waveform", clip.id);
        block = block.child(
            rune::canvas_with(move |size, _| {
                paint::waveform_shape(size[0], size[1], &peaks[range.clone()], waveform_color)
            })
            .key(waveform_key)
            .absolute(0.0, strip_top)
            .w_full()
            .h(strip_height),
        );
    }
    let (fade_in_s, fade_out_s) = edit::clip_fades(clip);
    let pps = app.timeline.pixels_per_second.max(1.0);
    let (fade_in_px, fade_out_px) = (fade_in_s * pps, fade_out_s * pps);
    if fade_in_s > 0.001 || fade_out_s > 0.001 {
        let ramp_fill = Color::BLACK.alpha(0.38);
        let curve_line = Color::WHITE.alpha(0.85);
        let curve_key = format!("timeline/clip/{}/fade-curve", clip.id);
        block = block.child(
            rune::canvas_with(move |size, _| {
                paint::fade_shape(
                    size[0],
                    size[1],
                    fade_in_px,
                    fade_out_px,
                    ramp_fill,
                    curve_line,
                )
            })
            .key(curve_key)
            .absolute(0.0, 0.0)
            .w_full()
            .h_full(),
        );
    }
    if width >= 24.0 {
        let (in_x, out_x) = geometry::fade_pin_centers(width, fade_in_px, fade_out_px);
        block = block.child(fade_pin(
            &clip.id,
            Edge::Start,
            in_x,
            accent,
            selected || fade_in_s > 0.001,
        ));
        block = block.child(fade_pin(
            &clip.id,
            Edge::End,
            out_x,
            accent,
            selected || fade_out_s > 0.001,
        ));
    }
    if selected {
        block.shadow(6.0, 14.0, accent.alpha(0.45))
    } else {
        block
    }
}
pub(crate) fn segment_view(
    app: &App,
    target: &SegmentRef,
    start: f64,
    end: f64,
    title: String,
    colors: (Color, Color),
    height: f64,
) -> El {
    segment_view_at(
        app,
        target,
        start,
        end,
        title,
        colors,
        (3.0, (height - 6.0).max(10.0)),
    )
}
fn trim_handle(target: SegmentRef, edge: Edge, x: f32) -> El {
    let p = palette();
    el().absolute(x, 0.0)
        .w(5.0)
        .h_full()
        .hit()
        .cursor(rune::Cursor::ResizeEw)
        .fill(Color::default())
        .hover_fill(p.steel.alpha(0.6))
        .on_drag(move |s: &mut App, d, _| segment_drag(s, d, &target, Some(edge)))
}
pub(crate) fn segment_view_at(
    app: &App,
    target: &SegmentRef,
    start: f64,
    end: f64,
    title: String,
    colors: (Color, Color),
    rect: (f64, f64),
) -> El {
    let (y, pill_height) = rect;
    let (bed, tone) = colors;
    let p = palette();
    let (x, width) = block_span(app, start, end);
    let selected = app.timeline.segment_is_selected(target);
    let key = format!("timeline/segment/{}/{}", target.kind(), target.id());
    let target_for_body = target.clone();
    let target_for_start = target.clone();
    let target_for_end = target.clone();
    let title_row = row()
        .absolute(7.0, 0.0)
        .w((width - 13.0).max(0.0))
        .h_full()
        .gap(4.0)
        .items_center()
        .child(el().size(5.0, 5.0).radius(3.0).fill(tone))
        .child(
            text(title.clone())
                .font(TextStyle::new(9.0, 520.0))
                .color(p.ink)
                .truncate(),
        );
    let fill = if selected { bed.mix(tone, 0.15) } else { bed };
    let border = if selected { tone } else { tone.alpha(0.65) };
    let mut block = block_shell(
        key,
        (x, y as f32, width, pill_height.max(10.0) as f32, 4.0),
        (fill, border, tone),
        title,
        move |s: &mut App, d: &mut rune::Drag, _: &mut rune::Tx| {
            segment_drag(s, d, &target_for_body, None)
        },
        title_row,
    );
    block = block
        .child(trim_handle(target_for_start, Edge::Start, 0.0))
        .child(trim_handle(
            target_for_end,
            Edge::End,
            (width - 5.0).max(0.0),
        ));
    if selected {
        block = block.shadow(6.0, 14.0, tone.alpha(0.45));
    }
    block
}
pub(crate) fn keystroke_title(chip: &ezdit_model::KeystrokeChip) -> String {
    ezdit_editor::keys_lane::keystroke_badge(chip)
}
pub(crate) fn zoom_title(zoom: &ezdit_model::ZoomSegment) -> String {
    format!("{:.2}× Zoom", zoom.scale)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::app;
    use ezdit_model::ClipId;
    use rune::{Env, Mods, PhysicalInput, Runtime};
    fn runtime(w: f32, h: f32) -> Runtime<App> {
        let mut rt = Runtime::new(App::new(), app::view, (w, h), Env::new(true, 1.0));
        rt.poll = Some(app::poll);
        rt.frame(0.0);
        rt
    }
    fn click(rt: &mut Runtime<App>, key: &str) {
        crate::testkit::tap(rt, key);
    }
    fn drag(rt: &mut Runtime<App>, key: &str, dx: f32, dy: f32) {
        crate::testkit::drag(rt, key, dx, dy);
    }
    fn mods(rt: &mut Runtime<App>, ctrl: bool, shift: bool) {
        rt.physical_input(PhysicalInput::Modifiers(Mods {
            ctrl,
            shift,
            ..Mods::default()
        }));
        rt.frame(0.02);
    }
    fn proj(rt: &Runtime<App>) -> &Project {
        rt.state.store.project()
    }
    fn history(rt: &Runtime<App>) -> usize {
        rt.state.store.history_len()
    }
    #[test]
    fn selection_marquee_multi_drag_and_delete_are_single_undo_entries() {
        let mut rt = runtime(1440.0, 900.0);
        click(&mut rt, "timeline/clip/clip-screen");
        assert_eq!(rt.state.timeline.selected_clips.len(), 1);
        mods(&mut rt, true, false);
        click(&mut rt, "timeline/clip/clip-webcam");
        assert_eq!(rt.state.timeline.selected_clips.len(), 2);
        click(&mut rt, "timeline/clip/clip-webcam");
        assert_eq!(rt.state.timeline.selected_clips.len(), 1);
        mods(&mut rt, false, false);
        rt.update(|s, _| {
            s.timeline_h_auto = false;
            s.timeline_h = crate::theme::metrics::TIMELINE_MAX;
        });
        rt.frame(0.05);
        click(&mut rt, "timeline/clip/clip-webcam");
        mods(&mut rt, false, true);
        click(&mut rt, "timeline/clip/clip-narration");
        mods(&mut rt, false, false);
        let ids = ["clip-webcam", "clip-screen", "clip-narration"];
        for id in ids {
            assert!(rt.state.timeline.selected_clips.contains(&ClipId::from(id)));
        }
        let mut rt = runtime(1440.0, 900.0);
        rt.update(|s, _| {
            s.timeline_h_auto = false;
            s.timeline_h = crate::theme::metrics::TIMELINE_MAX;
            s.timeline.pixels_per_second = 30.0;
            s.timeline.target_pixels_per_second = 30.0;
            s.timeline.scroll_left = 0.0;
            s.timeline.target_scroll_left = 0.0;
        });
        rt.frame(0.05);
        let mic = rt
            .presented("timeline/track/track-narration")
            .expect("mic")
            .0;
        let webcam = rt
            .presented("timeline/track/track-webcam")
            .expect("webcam")
            .0;
        let clip = rt
            .presented("timeline/clip/clip-narration")
            .expect("clip")
            .0;
        let lanes = rt.presented("timeline/lanes").expect("lanes").0;
        rt.pointer_down(clip[0] + clip[2] + 30.0, mic[1] + mic[3] * 0.5);
        rt.frame(0.02);
        rt.pointer_move(lanes[0] + 320.0, webcam[1] + webcam[3] * 0.5);
        rt.frame(0.05);
        assert!(rt.find("timeline/marquee").is_some());
        rt.pointer_up(lanes[0] + 320.0, webcam[1] + webcam[3] * 0.5);
        rt.frame(0.1);
        assert_eq!(rt.state.timeline.selected_clips.len(), 3);
        assert_eq!(history(&rt), 0);
        rt.update(|s, _| s.timeline.snapping = false);
        rt.frame(0.02);
        let starts = |rt: &Runtime<App>| {
            ids.iter()
                .map(|id| proj(rt).find_clip(&ClipId::from(*id)).expect("clip").start)
                .collect::<Vec<_>>()
        };
        let before = starts(&rt);
        drag(&mut rt, "timeline/clip/clip-screen", 60.0, 0.0);
        let after = starts(&rt);
        let delta = after[1] - before[1];
        assert!(delta > 0.5);
        for (i, id) in ids.iter().enumerate() {
            assert!((after[i] - before[i] - delta).abs() < 1e-6, "{id}");
        }
        assert_eq!(history(&rt), 1);
        rt.state.undo();
        rt.frame(0.2);
        for (i, id) in ids.iter().enumerate() {
            assert!((starts(&rt)[i] - before[i]).abs() < 1e-9, "{id}");
        }
        rt.key(crate::testkit::key_event(rune::Key::Delete));
        rt.frame(0.1);
        for id in ids {
            assert!(proj(&rt).find_clip(&ClipId::from(id)).is_none());
        }
        assert_eq!(history(&rt), 1);
        assert!(rt.state.timeline.selected_clips.is_empty());
        rt.state.undo();
        rt.frame(0.15);
        for id in ids {
            assert!(proj(&rt).find_clip(&ClipId::from(id)).is_some());
        }
    }
    #[test]
    fn scrub_while_playing_pauses_drag_and_resumes_on_release() {
        let mut rt = runtime(1440.0, 900.0);
        rt.update(|s, _| {
            s.timeline.pixels_per_second = 50.0;
            s.timeline.target_pixels_per_second = 50.0;
            s.timeline.scroll_left = 0.0;
            s.timeline.target_scroll_left = 0.0;
            // Pretend the audio engine is already starting so resuming a
            // scrub does not spawn a real audio thread in tests.
            s.audio_starting = true;
            s.transport.play();
            s.transport.seek(2.0);
        });
        rt.frame(0.05);
        assert!(rt.state.transport.is_playing());
        let ruler = rt
            .presented("timeline/ruler-content")
            .expect("ruler-content")
            .0;
        let y = ruler[1] + ruler[3] * 0.5;
        let start_x = ruler[0] + 300.0;
        rt.pointer_down(start_x, y);
        rt.frame(0.02);
        assert!(
            rt.state.timeline.is_scrubbing(),
            "pointer-down starts a scrub"
        );
        assert!(rt.state.timeline.resume_after_scrub);
        assert!(
            !rt.state.transport.is_playing(),
            "scrub start pauses playback so the clock cannot fight the drag"
        );
        let down_time = rt.state.transport.time();
        // Poll frames mid-drag must not advance the playhead away from the pointer.
        rt.frame(0.05);
        rt.frame(0.05);
        assert!(
            (rt.state.transport.time() - down_time).abs() < 1e-9,
            "playhead holds mid-scrub, got {} after {}",
            rt.state.transport.time(),
            down_time
        );
        // Dragging 150px at 50pps moves the playhead exactly 3s, still paused.
        let moved_x = start_x + 150.0;
        rt.pointer_move(moved_x, y);
        rt.frame(0.02);
        let moved_time = rt.state.transport.time();
        assert!(
            (moved_time - down_time - 3.0).abs() < 1e-6,
            "scrub delta follows the pointer: {down_time} -> {moved_time}"
        );
        assert!(!rt.state.transport.is_playing());
        assert_eq!(
            rt.state.timeline.scroll_left, 0.0,
            "no auto-follow mid-scrub"
        );
        // Release resumes playback from the final scrubbed time (the poll
        // frame after resuming may advance the clock by at most one frame).
        rt.pointer_up(moved_x, y);
        rt.frame(0.02);
        assert!(!rt.state.timeline.is_scrubbing());
        assert!(
            rt.state.transport.is_playing(),
            "releasing the scrub resumes playback"
        );
        let resumed_time = rt.state.transport.time();
        assert!(
            resumed_time + 1e-9 >= moved_time && resumed_time - moved_time < 0.1,
            "resume seeks cleanly to the final scrubbed time: {moved_time} -> {resumed_time}"
        );
        // A single click on the ruler while playing jumps and keeps playing.
        rt.pointer_down(start_x, y);
        rt.frame(0.02);
        assert!(!rt.state.transport.is_playing());
        rt.pointer_up(start_x, y);
        rt.frame(0.02);
        assert!(!rt.state.timeline.is_scrubbing());
        assert!(rt.state.transport.is_playing(), "click-jump keeps playing");
        let clicked_time = rt.state.transport.time();
        assert!(
            clicked_time + 1e-9 >= down_time && clicked_time - down_time < 0.1,
            "click lands on the ruler time: {clicked_time} vs {down_time}"
        );
    }
}
