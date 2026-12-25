use crate::theme::{metrics, motion, palette};
use crate::ui::{self, ElExt, Size, Variant};
use crate::ui::{caption, hrow, lbl, mono, spacer, title, v_divider, vcol};
use crate::{app::App, icons, inspector::LeftTab};
use rune::{El, Phase, col, el, icon, row};
const PANEL_HEADER_H: f32 = 34.0;
pub(crate) const PANEL_SPLITTER_HIT: f32 = 10.0;
pub(crate) fn wide_splitter(
    id: &'static str,
    vertical: bool,
    on_drag: impl Fn(&mut App, Phase, f32) + 'static,
) -> El {
    ui::splitter_with_hit(id, vertical, PANEL_SPLITTER_HIT, on_drag)
}
pub(crate) fn header(app: &App) -> El {
    let p = palette();
    let project = app.store.project();
    let can_export = project.clips().next().is_some();
    let name_el = lbl(project.name.clone(), p.muted).max_w(240.0).truncate();
    let save_el = caption(app.save_label.clone(), p.faint)
        .max_w(180.0)
        .truncate();
    let menu_btn = hrow(5.0)
        .irow("project-menu", "button", "Project menu", 26.0)
        .has_popup(rune::HasPopup::Menu)
        .px(6.0)
        .radius(5.0)
        .hover_fill(p.raised)
        .motion(motion::CONTROL)
        .on_press(App::toggle_project_menu)
        .child(name_el)
        .child(icon(&icons::ChevronDown, 12.0).color(p.faint));
    let mut bar = hrow(8.0)
        .key("header")
        .h(metrics::HEADER_H)
        .px(10.0)
        .fill(p.panel)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(icon(&icons::LOGO, 24.0).color(p.ink))
        .child(title("ScreenFast", p.ink))
        .children([icon(&icons::ChevronRight, 12.0).color(p.ghost), menu_btn])
        .child(spacer());
    bar = bar
        .child(
            hrow(5.0)
                .px(4.0)
                .child(icon(&icons::Check, 11.0).color(p.success))
                .child(save_el),
        )
        .child(divider())
        .child(
            ui::icon_button(
                &icons::PanelLeft,
                "Options panel",
                Size::Sm,
                App::toggle_media,
            )
            .opacity([0.6, 1.0][s_is_collapsed(app, Panel::Media) as usize]),
        )
        .child(divider())
        .child(hdr_button(
            &icons::Undo,
            "Undo",
            app.store.can_undo(),
            App::undo,
        ))
        .child(hdr_button(
            &icons::Redo,
            "Redo",
            app.store.can_redo(),
            App::redo,
        ))
        .child(divider())
        .child(hdr_button(
            &icons::Help,
            "Keyboard shortcuts",
            true,
            App::open_cheatsheet,
        ))
        .children([divider(), record_button(app)])
        .child(
            ui::button_with_icon(
                &icons::Download,
                "Export",
                Variant::Primary,
                Size::Sm,
                App::open_export,
            )
            .key("header/export")
            .disabled(!can_export)
            .opacity([0.4, 1.0][can_export as usize])
            .help(["Add a clip before exporting", "Export the project"][can_export as usize]),
        );
    bar
}
fn hdr_button(
    glyph: &'static rune::Icon,
    label: &'static str,
    enabled: bool,
    on_press: fn(&mut App),
) -> El {
    ui::icon_button(glyph, label, Size::Sm, on_press)
        .disabled(!enabled)
        .opacity([0.35, 1.0][enabled as usize])
}
fn divider() -> El {
    v_divider(16.0, palette().line).mx(3.0)
}
fn record_button(app: &App) -> El {
    if app.recorder.is_active() {
        return crate::recorder::countdown::recording_strip(&app.recorder, |s: &mut App, msg| {
            s.handle_recorder_msg(msg)
        });
    }
    let p = palette();
    ui::button_with_icon(
        &icons::Dashed,
        "REC",
        Variant::Secondary,
        Size::Sm,
        App::open_recorder_setup,
    )
    .key("recorder/settings")
    .help("Record screen")
    .child(el().size(6.0, 6.0).radius(3.0).fill(p.danger.alpha(0.45)))
}
#[derive(Clone, Copy)]
pub(crate) enum Panel {
    Media,
    Timeline,
}
fn s_is_collapsed(app: &App, panel: Panel) -> bool {
    match panel {
        Panel::Media => app.collapse.media,
        Panel::Timeline => app.collapse.timeline,
    }
}
pub(crate) fn body(app: &App) -> El {
    let p = palette();
    let mut band = row()
        .key("body")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .fill(p.canvas)
        .on_layout(|s: &mut App, rect: [f32; 4]| s.responsive_panel_width(rect[2]))
        .child(options_rail(app));
    if !app.collapse.media {
        band = band.child(left_panel(app)).child(wide_splitter(
            "media-splitter",
            true,
            |s: &mut App, phase, dx| s.resize_panel(Panel::Media, phase, dx),
        ));
    }
    band.child(stage(app))
}
fn options_rail(app: &App) -> El {
    let p = palette();
    let active = app.inspector_ui.left_tab;
    let mut rail = vcol(4.0)
        .key("options-rail")
        .w(metrics::ICON_RAIL_W)
        .h_full()
        .py(8.0)
        .items_center()
        .fill(p.panel)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.line);
    for tab in LeftTab::ALL {
        rail = rail.child(rail_item(tab, tab == active && !app.collapse.media));
    }
    rail.child(spacer())
}
fn rail_item(tab: LeftTab, active: bool) -> El {
    let p = palette();
    let tone = [p.muted, p.steel_bright][active as usize];
    let ink = [p.faint, p.ink][active as usize];
    let content = vcol(3.0)
        .w(56.0)
        .py(7.0)
        .items_center()
        .child(icon(tab.glyph(), 17.0).color(tone))
        .child(caption(tab.label(), ink).truncate());
    ui::pill(
        format!("options-rail/{}", tab.key()),
        "tab",
        tab.label(),
        active,
        8.0,
        move |s: &mut App| s.activate_left_tab(tab),
        content,
    )
}
fn left_panel(app: &App) -> El {
    let p = palette();
    let tab = app.inspector_ui.left_tab;
    let mut panel = col()
        .key("left-panel")
        .w(app.media_w)
        .h_full()
        .min_w(0.0)
        .fill(p.panel)
        .clip_rounded(0.0);
    let context_open = app
        .inspector_ui
        .context
        .as_ref()
        .is_some_and(|context| crate::inspector::context_is_live(app, context));
    if tab == LeftTab::Media && !context_open {
        panel = panel.child(crate::media::panel::view(app));
    } else {
        if !context_open {
            panel = panel.child(options_header(tab));
        }
        panel = panel.child(crate::inspector::options(app, tab));
    }
    panel
}
fn options_header(tab: LeftTab) -> El {
    let p = palette();
    hrow(7.0)
        .key("options-header")
        .h(34.0)
        .px(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(icon(tab.glyph(), 13.0).color(p.steel))
        .children([ui::section_label(tab.title()), spacer()])
        .child(ui::icon_button(
            &icons::ChevronLeft,
            "Collapse options panel",
            Size::Sm,
            App::toggle_media,
        ))
}
fn stage(app: &App) -> El {
    let p = palette();
    let has_clips = app.store.project().clips().next().is_some();
    let mut preview = crate::preview::stage(app);
    if !has_clips {
        preview = preview.child(crate::preview::welcome());
    }
    col()
        .key("stage")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .fill(p.canvas)
        .child(preview_header(app))
        .child(
            el().grow(1.0)
                .min_h(0.0)
                .w_full()
                .padding(8.0)
                .items_stretch()
                .child(preview),
        )
        .child(transport_bar(app))
}
fn view_pill(
    label: &'static str,
    key: &'static str,
    active: bool,
    enabled: bool,
    on_press: impl Fn(&mut App) + 'static,
) -> El {
    let p = palette();
    let tone = [p.faint, p.steel_bright][active as usize];
    ui::pill(
        key,
        "button",
        label,
        active,
        5.0,
        on_press,
        caption(label, tone).truncate(),
    )
    .disabled(!enabled)
    .opacity([0.4, 1.0][enabled as usize])
    .h(20.0)
    .px(7.0)
}
fn has_visual_clip_at(app: &App, time: f64) -> bool {
    app.store.project().clips().any(|clip| {
        clip.kind != ezdit_model::ClipKind::Audio
            && time >= clip.start
            && time < clip.start + clip.duration
    })
}
fn preview_header(app: &App) -> El {
    let p = palette();
    let canvas_enabled = has_visual_clip_at(app, app.transport.time());
    let fill = view_pill(
        "Fill",
        "preview/fill",
        false,
        canvas_enabled,
        App::preview_fill,
    );
    let center = view_pill(
        "Center",
        "preview/center",
        false,
        canvas_enabled,
        App::preview_center,
    );
    hrow(6.0)
        .key("preview/header")
        .h(PANEL_HEADER_H)
        .px(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(icon(&icons::Monitor, 13.0).color(p.steel))
        .child(lbl("Preview", p.muted))
        .children([
            spacer(),
            row().key("preview/zoom").gap(2.0).child(fill).child(center),
        ])
}
fn transport_bar(app: &App) -> El {
    let p = palette();
    let project = app.store.project();
    let duration = project.duration();
    let time = app.transport.time();
    let progress = if duration > 0.0 {
        (time / duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let (glyph, play_label) = if app.transport.is_playing() {
        (&icons::Pause, "Pause")
    } else {
        (&icons::Play, "Play")
    };
    let track = row()
        .grow(1.0)
        .h(4.0)
        .radius(2.0)
        .items_center()
        .fill(p.raised)
        .child(el().w_frac(progress).h(4.0).radius(2.0).fill(p.steel))
        .child(spacer());
    hrow(8.0)
        .key("transport")
        .h(34.0)
        .px(10.0)
        .pr(18.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
        .child(ui::icon_button(glyph, play_label, Size::Sm, App::toggle_play).key("transport/play"))
        .child(mono(timecode(time, project.canvas.fps), p.muted))
        .children([track, mono(timecode(duration, project.canvas.fps), p.faint)])
}
pub(crate) fn timeline(app: &App) -> El {
    crate::timeline::panel(app)
}
pub(crate) fn timecode(time: f64, fps: f64) -> String {
    let fps = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        60.0
    };
    let total = time.max(0.0);
    let whole = total.floor() as u64;
    let f = ((total - total.floor()) * fps).round() as u64;
    let f = f.min(fps.ceil() as u64 - 1);
    let (h, m, s) = (whole / 3600, (whole % 3600) / 60, whole % 60);
    format!("{h:02}:{m:02}:{s:02}:{f:02}")
}
pub(crate) fn perf_overlay(app: &App) -> El {
    let p = palette();
    let rows: [(&str, String); 4] = [
        ("fps", format!("{:.0}", app.perf.fps)),
        ("frame", format!("{:.2} ms", app.perf.frame_ms)),
        (
            "mode",
            ["idle", "playing"][app.transport.is_playing() as usize].into(),
        ),
        ("toasts", format!("{}", app.toasts.len())),
    ];
    let mut card = vcol(4.0)
        .key("perf-overlay")
        .pin(None, Some(metrics::HEADER_H + 10.0), Some(10.0), None)
        .w(184.0)
        .padding(9.0)
        .surface(8.0, p.overlay.alpha(0.94), p.line_strong)
        .shadow(8.0, 22.0, p.scrim)
        .child(
            hrow(5.0)
                .child(icon(&icons::Gauge, 12.0).color(p.steel))
                .child(caption("PERFORMANCE", p.steel)),
        );
    for (label, value) in rows {
        card = card.child(
            hrow(0.0)
                .justify_between()
                .child(caption(label, p.faint))
                .child(mono(value, p.ink)),
        );
    }
    card
}
pub(crate) fn project_menu(app: &App) -> Option<El> {
    crate::projects::menu::view(app)
}
