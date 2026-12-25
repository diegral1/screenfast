use super::state::LaneAddMenu;
use super::{
    SegmentRef, add_keystroke, add_track, clip_view, crossfade_marks, lane, lane_action, paint,
    segment_view, tile_label, toggle_lock, toggle_mute,
};
use crate::theme::{
    Palette, blur_color, camera_focus_color, caption_color, keys_color, palette, zoom_color,
};
use crate::ui::{self, ElExt, Size, hrow, spacer, v_divider};
use crate::{app::App, icons};
use ezdit_editor::timeline_math::{
    LABEL_WIDTH as LANE_LABEL_WIDTH, RULER_HEIGHT, TIMELINE_TOOLBAR_HEIGHT,
};
use ezdit_editor::{TrackLayout, TrackLayoutRow, build_ticks, clip_intersects_range};
use ezdit_model::TrackKind;
use rune::tok::TextStyle;
use rune::{El, col, el, row, text};
pub(super) fn toolbar(app: &App) -> El {
    let p = palette();
    let can_split = super::can_split(app);
    let can_delete = super::can_delete(app);
    hrow(5.0)
        .key("timeline/toolbar")
        .w_full()
        .h(TIMELINE_TOOLBAR_HEIGHT as f32)
        .px(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(
            tool_button(
                &icons::Scissors,
                "Split at playhead",
                "timeline/toolbar/split",
                super::split_at_playhead,
            )
            .disabled(!can_split)
            .opacity(if can_split { 1.0 } else { 0.35 }),
        )
        .child(
            tool_button(
                &icons::Trash,
                "Delete selection",
                "timeline/toolbar/delete",
                super::delete_selected,
            )
            .disabled(!can_delete)
            .opacity(if can_delete { 1.0 } else { 0.35 }),
        )
        .children([snap_toggle(app), el().grow(1.0)])
        .child(tool_button(
            &icons::ZoomOut,
            "Zoom out",
            "timeline/toolbar/zoom-out",
            |s: &mut App| s.timeline.zoom_by(0.7, None, s.store.project().duration()),
        ))
        .child(
            ui::slider(
                "timeline/zoom-slider",
                app.timeline.zoom_fraction() as f32,
                0.0,
                1.0,
                |s: &mut App, value| {
                    s.timeline.zoom_fraction_to(
                        f64::from(value),
                        None,
                        s.store.project().duration(),
                    )
                },
            )
            .w(92.0),
        )
        .child(tool_button(
            &icons::ZoomIn,
            "Zoom in",
            "timeline/toolbar/zoom-in",
            |s: &mut App| s.timeline.zoom_by(1.4, None, s.store.project().duration()),
        ))
        .child(tool_button(
            &icons::Maximize,
            "Fit timeline",
            "timeline/toolbar/fit",
            |s: &mut App| s.timeline.fit(s.store.project().duration()),
        ))
        .child(divider(p))
        .child(tool_button(
            &icons::PanelBottom,
            "Collapse timeline",
            "timeline/toolbar/collapse",
            |s: &mut App| s.toggle_timeline(),
        ))
}
fn snap_toggle(app: &App) -> El {
    let p = palette();
    let on = app.timeline.snapping;
    let fill = if on {
        p.steel_soft
    } else {
        rune::Color::default()
    };
    el().irow("timeline/toolbar/snap", "switch", "Magnetic snapping", 24.0)
        .help("Snap clips and blocks to edges, the playhead and the grid")
        .checked(on)
        .w(24.0)
        .radius(6.0)
        .centered()
        .fill(fill)
        .hover_fill(p.raised)
        .on_press(|s: &mut App| s.timeline.snapping = !s.timeline.snapping)
        .child(rune::icon(&icons::Crosshair, 13.0).color(if on { p.steel } else { p.faint }))
}
fn divider(p: &Palette) -> El {
    v_divider(16.0, p.line).mx(2.0)
}
fn tool_button(
    glyph: &'static rune::text::Icon,
    label: &'static str,
    key: &'static str,
    action: impl Fn(&mut App) + 'static,
) -> El {
    ui::icon_button(glyph, label, Size::Sm, action).key(key)
}
pub(super) fn ruler(app: &App) -> El {
    let p = palette();
    let project = app.store.project();
    let duration = project.duration().max(1.0);
    let scroll = app.timeline.scroll_left;
    let pps = app.timeline.pixels_per_second;
    let ticks = build_ticks(duration, pps, Some(app.timeline.visible_range()));
    let ticks_for_paint = ticks.clone();
    let major = p.line_strong;
    let minor = p.line;
    let canvas = rune::canvas_with(move |size, _| {
        paint::ruler_shape(size, &ticks_for_paint, scroll, pps, 0.0, major, minor)
    })
    .key("timeline/ruler-ticks")
    .absolute(0.0, 0.0)
    .w_full()
    .h_full();
    let mut labels = Vec::new();
    let right = if app.timeline.viewport_width > 0.0 {
        f64::from(app.timeline.viewport_width) - LANE_LABEL_WIDTH - 20.0
    } else {
        4000.0
    };
    for tick in ticks.iter().filter(|tick| tick.major) {
        let x = ezdit_editor::time_to_x(tick.time, pps) - scroll;
        if x < -40.0 || x > right {
            continue;
        }
        if let Some(label) = &tick.label {
            labels.push(
                text(label.clone())
                    .font(TextStyle::new(8.5, 460.0).mono())
                    .color(p.faint)
                    .absolute(x as f32 + 3.0, 3.0),
            );
        }
    }
    row()
        .key("timeline/ruler")
        .w_full()
        .h(RULER_HEIGHT as f32)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(
            row()
                .w(LANE_LABEL_WIDTH as f32)
                .h_full()
                .px(8.0)
                .items_center()
                .fill(p.surface)
                .border_sides([0.0, 1.0, 0.0, 0.0], p.line),
        )
        .child(
            el().key("timeline/ruler-content")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .clip_rounded(0.0)
                .cursor(rune::Cursor::ResizeEw)
                .on_drag(|s: &mut App, d, _| super::scrub(s, d))
                .children(labels)
                .child(canvas)
                .child(
                    el().key("timeline/playhead-flag")
                        .absolute(0.0, 0.0)
                        .w(1.0)
                        .h_full()
                        .fill(p.steel)
                        .live_offset(app.timeline.playhead_ruler()),
                )
                .child(
                    el().absolute(0.0, 0.0)
                        .w(7.0)
                        .h(5.0)
                        .radius(1.0)
                        .fill(p.steel)
                        .live_offset(app.timeline.playhead_ruler()),
                ),
        )
}
pub(super) fn effects_lane(app: &App, layout: &TrackLayout, scroll_top: f64) -> El {
    let p = palette();
    let height = layout.effects_height;
    let top = layout.effects_top - scroll_top;
    let label = hrow(6.0)
        .grow(1.0)
        .min_w(0.0)
        .child(rune::icon(&icons::Sparkles, 12.0).color(p.accent_blur))
        .child(tile_label("EFFECTS"))
        .child(el().size(6.0, 6.0).radius(3.0).fill(p.accent_zoom))
        .children([
            el().size(6.0, 6.0).radius(3.0).fill(p.accent_blur),
            spacer(),
        ])
        .child(
            lane_action(
                "Add effect at playhead",
                &icons::Plus,
                "Add a zoom or blur at the playhead",
                |s: &mut App| s.timeline.toggle_add_menu(LaneAddMenu::Effects),
            )
            .key("timeline/lane/effects/add"),
        );
    let mut blocks = Vec::new();
    if !layout.effects_collapsed {
        let range = app.timeline.visible_range();
        let project = app.store.project();
        for (start, end, target, title) in super::effect_blocks(project) {
            if !clip_intersects_range(start, end - start, range) {
                continue;
            }
            let colors = match &target {
                SegmentRef::Zoom(_) => zoom_color(),
                SegmentRef::Blur(_) => blur_color(),
                SegmentRef::CameraFocus(_) => camera_focus_color(),
                SegmentRef::Caption(_) => caption_color(),
                SegmentRef::Keystroke(_) => keys_color(),
            };
            blocks.push(segment_view(
                app, &target, start, end, title, colors, height,
            ));
        }
    }
    lane(
        app,
        "timeline/lane/effects".to_owned(),
        top,
        height,
        label,
        blocks,
    )
}
pub(super) fn strip_lane(
    app: &App,
    key: &'static str,
    title: &'static str,
    top: f64,
    height: f64,
    kind: TrackKind,
) -> El {
    let strip_tone = match kind {
        TrackKind::Video => crate::theme::video_track_color(0).1,
        TrackKind::Audio => crate::theme::audio_track_color(0).1,
    };
    let label = hrow(6.0)
        .grow(1.0)
        .min_w(0.0)
        .children([
            el().size(4.0, 12.0).radius(2.0).fill(strip_tone),
            tile_label(title),
            spacer(),
        ])
        .child(lane_action(
            match kind {
                TrackKind::Video => "Add video track",
                TrackKind::Audio => "Add audio track",
            },
            &icons::Plus,
            "Add a track",
            move |s: &mut App| add_track(s, kind),
        ));
    lane(app, key.to_owned(), top, height, label, Vec::new())
}
fn track_header(
    track_id: ezdit_model::TrackId,
    (glyph, tone): (&'static rune::text::Icon, rune::Color),
    name: &str,
    muted: bool,
    locked: bool,
    on_mute: impl Fn(&mut App) + 'static,
    on_lock: impl Fn(&mut App) + 'static,
) -> El {
    let p = palette();
    hrow(6.0)
        .grow(1.0)
        .min_w(0.0)
        .child(el().size(4.0, 16.0).radius(2.0).fill(tone))
        .child(rune::icon(glyph, 12.0).color(tone))
        .child(
            text(name.to_owned())
                .font(TextStyle::new(10.5, 500.0))
                .color(if locked { p.ghost } else { p.muted })
                .trunc_grow(),
        )
        .child(spacer())
        .child(header_switch(
            format!("timeline/track/{track_id}/mute"),
            format!("Mute {name}"),
            muted,
            if muted {
                p.warning_soft
            } else {
                rune::Color::default()
            },
            text("M")
                .font(TextStyle::new(8.5, 600.0).mono())
                .color(if muted { p.warning } else { p.ghost }),
            on_mute,
        ))
        .child(header_switch(
            format!("timeline/track/{track_id}/lock"),
            format!("Lock {name}"),
            locked,
            rune::Color::default(),
            rune::icon(&icons::Lock, 10.0).color(if locked { p.steel } else { p.ghost }),
            on_lock,
        ))
}
fn header_switch(
    key: String,
    label: String,
    checked: bool,
    fill: rune::Color,
    content: El,
    on_press: impl Fn(&mut App) + 'static,
) -> El {
    let p = palette();
    el().irow(key, "switch", label, 15.0)
        .checked(checked)
        .w(17.0)
        .radius(3.0)
        .centered()
        .fill(fill)
        .hover_fill(p.raised)
        .on_press(move |s: &mut App| on_press(s))
        .child(content)
}
pub(super) fn track_lane(app: &App, row_layout: &TrackLayoutRow, scroll_top: f64) -> El {
    let p = palette();
    let Some(track) = app
        .store
        .project()
        .tracks
        .iter()
        .find(|track| track.id == row_layout.track_id)
    else {
        return el();
    };
    if super::geometry::is_sfx_track(track) {
        return sfx_lane(app, row_layout, scroll_top);
    }
    let top = row_layout.top - scroll_top;
    let height = row_layout.height;
    let glyph = match track.kind {
        TrackKind::Audio => &icons::Mic,
        TrackKind::Video if track.name.eq_ignore_ascii_case("webcam") => &icons::Video,
        TrackKind::Video => &icons::Monitor,
    };
    let colors = super::track_colors(app.store.project(), track);
    let tone = colors.1;
    let (mute_id, lock_id) = (track.id.clone(), track.id.clone());
    let label = track_header(
        track.id.clone(),
        (glyph, tone),
        &track.name,
        track.muted,
        track.locked,
        move |s: &mut App| toggle_mute(s, &mute_id),
        move |s: &mut App| toggle_lock(s, &lock_id),
    );
    let range = app.timeline.visible_range();
    let mut blocks = Vec::new();
    for clip in &track.clips {
        if !clip_intersects_range(clip.start, clip.duration, range) {
            continue;
        }
        blocks.push(clip_view(app, track, clip, height, colors));
    }
    blocks.extend(crossfade_marks(app, track, height));
    if app.timeline.pending_drop_track() == Some(&track.id) {
        blocks.push(
            el().absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .fill(p.steel_soft)
                .border(1.0, p.steel),
        );
    }
    lane(
        app,
        format!("timeline/track/{}", track.id),
        top,
        height,
        label,
        blocks,
    )
}
pub(super) fn sfx_lane(app: &App, row_layout: &TrackLayoutRow, scroll_top: f64) -> El {
    let Some(primary) = app
        .store
        .project()
        .tracks
        .iter()
        .find(|track| track.id == row_layout.track_id)
    else {
        return el();
    };
    let top = row_layout.top - scroll_top;
    let height = row_layout.height;
    let project = app.store.project();
    let sfx_tracks: Vec<&ezdit_model::Track> = project
        .tracks
        .iter()
        .filter(|track| super::geometry::is_sfx_track(track))
        .collect();
    let muted = sfx_tracks.iter().all(|track| track.muted);
    let locked = sfx_tracks.iter().all(|track| track.locked);
    let label = track_header(
        primary.id.clone(),
        (&icons::Volume, palette().accent_sfx),
        "SFX",
        muted,
        locked,
        super::toggle_sfx_mute,
        super::toggle_sfx_lock,
    );
    let range = app.timeline.visible_range();
    let mut blocks = Vec::new();
    for track in sfx_tracks {
        let colors = super::track_colors(project, track);
        for clip in &track.clips {
            if !clip_intersects_range(clip.start, clip.duration, range) {
                continue;
            }
            blocks.push(clip_view(app, track, clip, height, colors));
        }
    }
    lane(
        app,
        "timeline/lane/sfx".to_owned(),
        top,
        height,
        label,
        blocks,
    )
}
pub(super) fn text_lane(app: &App, layout: &TrackLayout, scroll_top: f64) -> El {
    let p = palette();
    let project = app.store.project();
    let height = super::text_lane_height_for(project, layout);
    let top = layout.captions_top - scroll_top;
    let label = hrow(6.0)
        .grow(1.0)
        .min_w(0.0)
        .child(rune::icon(&icons::Captions, 12.0).color(p.accent_caption))
        .child(tile_label("TEXT"))
        .child(el().size(6.0, 6.0).radius(3.0).fill(p.accent_caption))
        .children([
            el().size(6.0, 6.0).radius(3.0).fill(p.accent_keys),
            spacer(),
        ])
        .child(
            lane_action(
                "Add text at playhead",
                &icons::Plus,
                "Add a caption or keystroke at the playhead",
                |s: &mut App| s.timeline.toggle_add_menu(LaneAddMenu::Text),
            )
            .key("timeline/lane/text/add"),
        );
    let mut blocks = Vec::new();
    if !layout.captions_collapsed {
        let range = app.timeline.visible_range();
        let (text_blocks, row_count) = super::text_blocks(project);
        for (start, end, target, title, row) in text_blocks {
            if !clip_intersects_range(start, end - start, range) {
                continue;
            }
            let colors = match &target {
                SegmentRef::Caption(_) => caption_color(),
                SegmentRef::Keystroke(_) => keys_color(),
                SegmentRef::Zoom(_) => zoom_color(),
                SegmentRef::Blur(_) => blur_color(),
                SegmentRef::CameraFocus(_) => camera_focus_color(),
            };
            let rect = super::geometry::text_pill_rect(row, row_count, height);
            blocks.push(super::segment_view_at(
                app, &target, start, end, title, colors, rect,
            ));
        }
    }
    lane(
        app,
        "timeline/lane/text".to_owned(),
        top,
        height,
        label,
        blocks,
    )
}
pub(super) fn add_menu_popover(app: &App) -> Option<El> {
    type AddRow = (
        &'static str,
        &'static rune::text::Icon,
        &'static str,
        &'static str,
        fn(&mut App),
    );
    let menu = app.timeline.add_menu?;
    let (anchor, rows): (&str, &[AddRow]) = match menu {
        LaneAddMenu::Effects => (
            "timeline/lane/effects/add",
            &[
                ("zoom", &icons::ZoomIn, "Add Zoom", "1.25×", super::add_zoom),
                ("blur", &icons::Eye, "Add Blur", "", super::add_blur),
                (
                    "camera-focus",
                    &icons::Maximize,
                    "Add Camera Fullscreen",
                    "4.0s",
                    super::add_camera_focus,
                ),
            ],
        ),
        LaneAddMenu::Text => (
            "timeline/lane/text/add",
            &[
                (
                    "caption",
                    &icons::Captions,
                    "Add caption",
                    "",
                    super::add_caption,
                ),
                (
                    "keystroke",
                    &icons::Keyboard,
                    "Add keystroke",
                    "",
                    add_keystroke,
                ),
                (
                    "generate-captions",
                    &icons::Sparkles,
                    "Generate captions",
                    "Whisper",
                    |s: &mut App| s.open_captions_dialog(),
                ),
            ],
        ),
    };
    let mut content = col().gap(2.0);
    for &(slug, icon, label, hint, action) in rows {
        content = content.child(ui::menu_row(
            format!("timeline/add-menu/{slug}"),
            icon,
            label,
            hint,
            "",
            false,
            move |s: &mut App| {
                s.timeline.add_menu = None;
                action(s);
            },
        ));
    }
    ui::popover(
        anchor,
        true,
        |s: &mut App| s.timeline.add_menu = None,
        content,
    )
}
