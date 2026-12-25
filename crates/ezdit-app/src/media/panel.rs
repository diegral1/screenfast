use super::library::{BinAsset, Filter, LibraryStatus, MediaLibrary};
use crate::icons;
use crate::theme::{metrics, motion, palette};
use crate::ui::{self, ElExt, Size, Variant, hrow, spacer, surface_box, vcol};
use ezdit_model::{AssetId, MediaKind};
use rune::tok::TextStyle;
use rune::{Color, El, Phase, SurfaceFit, col, el, icon, row, text};
pub(crate) trait MediaHost: 'static {
    fn media(&self) -> &MediaLibrary;
    fn media_mut(&mut self) -> &mut MediaLibrary;
    fn close_relink(&mut self);
    fn open_youtube_import(&mut self) {}
    fn insert_selected_media(&mut self) {}
    fn insert_media(&mut self, id: &AssetId) {
        self.media_mut().select(Some(id.clone()));
        self.insert_selected_media();
    }
    fn delete_media(&mut self, id: &AssetId) {
        self.media_mut().select(Some(id.clone()));
        self.delete_selected_media();
    }
    fn delete_selected_media(&mut self) {
        if let Some(id) = self.media().selected.clone() {
            self.media_mut().remove(&id);
        }
    }
}
pub(crate) fn asset_key(id: &str) -> String {
    id.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                ch
            } else {
                '-'
            }
        })
        .collect()
}
fn glyph_for(kind: MediaKind) -> &'static rune::text::Icon {
    match kind {
        MediaKind::Video => &icons::Film,
        MediaKind::Image => &icons::Image,
        MediaKind::Audio => &icons::Music,
    }
}
fn kind_label(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Video => "Video",
        MediaKind::Image => "Image",
        MediaKind::Audio => "Audio",
    }
}
fn txt(s: impl Into<String>, size: f32, weight: f32, c: Color) -> El {
    text(s.into()).font(TextStyle::new(size, weight)).color(c)
}
fn mono_txt(s: impl Into<String>, size: f32, weight: f32, c: Color) -> El {
    text(s.into())
        .font(TextStyle::new(size, weight).mono())
        .color(c)
}
pub(crate) fn view<S: MediaHost>(host: &S) -> El {
    let p = palette();
    let media = host.media();
    let counts = media.counts();
    let mut header = hrow(6.0)
        .key("media/header")
        .h(34.0)
        .px(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(ui::section_label("MEDIA"))
        .child(mono_txt(counts.all.to_string(), 10.0, 520.0, p.ghost));
    if media.status == LibraryStatus::Importing {
        header = header.child(txt("Importing", 10.5, 440.0, p.muted));
    }
    header = header
        .child(spacer())
        .child(
            ui::button_with_icon(
                &icons::Youtube,
                "YouTube",
                Variant::Ghost,
                Size::Sm,
                |s: &mut S| s.open_youtube_import(),
            )
            .key("media/youtube"),
        )
        .child(ui::icon_button(
            &icons::Upload,
            "Import media",
            Size::Sm,
            |s: &mut S| s.media_mut().request_import(),
        ));
    let mut body = col().w_full().min_h(0.0).grow(1.0);
    if !media.assets.is_empty() {
        body = body.child(filter_tabs::<S>(media, counts));
    }
    body = body.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(10.0)
            .gap(10.0)
            .scroll(rune::ScrollSpec::default())
            .child(grid::<S>(media)),
    );
    if let Some(selected) = media.selected_asset() {
        body = body.child(selected_footer(selected));
    }
    let mut panel = col()
        .key("media-panel")
        .role("region")
        .label("Media")
        .w_full()
        .h_full()
        .min_w(0.0)
        .fill(p.panel)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.line)
        .clip_rounded(0.0)
        .focusable(true)
        .on_layout(|s: &mut S, rect| s.media_mut().set_panel_rect(rect))
        .on_key(|s: &mut S, event, _| match &event.key {
            rune::Key::Delete | rune::Key::Backspace if s.media().selected.is_some() => {
                s.delete_selected_media();
                true
            }
            _ => false,
        })
        .child(header)
        .child(body);
    if media.dragging {
        panel = panel.child(drop_overlay());
    }
    if let Some(dialog) = relink_dialog::<S>(media) {
        panel = panel.child(dialog);
    }
    if let Some(ghost) = drag_ghost(host) {
        panel = panel.child(ghost);
    }
    panel
}
fn filter_tabs<S: MediaHost>(media: &MediaLibrary, counts: super::library::Counts) -> El {
    let p = palette();
    let mut tabs = row()
        .key("media/filters")
        .role("tablist")
        .label("Filter media")
        .w_full()
        .h(34.0)
        .px(8.0)
        .gap(2.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line);
    for filter in Filter::ALL {
        let active = filter == media.filter;
        let count = counts.for_filter(filter);
        let fill = if active { p.raised } else { Color::default() };
        let ink = if active { p.ink } else { p.faint };
        tabs = tabs.child(
            hrow(4.0)
                .irow(
                    format!("media/filter/{}", filter.key()),
                    "tab",
                    filter.label(),
                    24.0,
                )
                .checked(active)
                .px(7.0)
                .radius(6.0)
                .fill(fill)
                .hover_fill(if active { p.raised } else { p.hover })
                .motion(motion::CONTROL)
                .on_press(move |s: &mut S| s.media_mut().set_filter(filter))
                .child(txt(filter.label(), 11.0, 500.0, ink))
                .child(mono_txt(count.to_string(), 9.5, 460.0, p.ghost)),
        );
    }
    tabs
}
fn grid<S: MediaHost>(media: &MediaLibrary) -> El {
    let mut column = col().w_full().gap(10.0);
    let mut line: Option<El> = None;
    let mut in_line = 0usize;
    let mut any = false;
    for asset in media
        .assets
        .iter()
        .filter(|asset| media.filter.matches(asset))
    {
        any = true;
        if in_line == 0 {
            line = Some(row().w_full().gap(8.0).items_start());
        }
        if let Some(current) = line {
            line = Some(current.child(asset_card::<S>(asset, media)));
        }
        in_line += 1;
        if in_line == 2 {
            if let Some(finished) = line.take() {
                column = column.child(finished);
            }
            in_line = 0;
        }
    }
    if !any {
        return empty_state::<S>(media);
    }
    if let Some(line) = line {
        column = column.child(line.child(el().grow(1.0)));
    }
    column
}
fn asset_texts(asset: &BinAsset, name_size: f32, subtitle: String) -> El {
    let p = palette();
    vcol(1.0)
        .w_full()
        .min_w(0.0)
        .child(txt(asset.name.clone(), name_size, 500.0, p.ink).truncate())
        .child(txt(subtitle, 9.5, 420.0, p.faint).truncate())
}
struct ThumbSpec<'a> {
    surface: Option<&'a rune::NativeSurface>,
    width: Option<f32>,
    height: f32,
    radius: f32,
    icon_px: f32,
    thumb_key: Option<String>,
    still_key: Option<String>,
}
fn thumb_el(asset: &BinAsset, spec: ThumbSpec<'_>) -> El {
    let ThumbSpec {
        surface,
        width,
        height,
        radius,
        icon_px,
        thumb_key,
        still_key,
    } = spec;
    let p = palette();
    let fill = if asset.missing {
        p.danger_soft
    } else {
        p.sunken
    };
    let mut thumb = surface_box(radius, fill, p.line)
        .h(height)
        .clip_rounded(radius)
        .centered();
    thumb = match width {
        Some(w) => thumb.w(w),
        None => thumb.w_full(),
    };
    if let Some(key) = thumb_key {
        thumb = thumb.key(key);
    }
    if let Some(surface) = surface {
        let mut still = el()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .native_surface(surface, SurfaceFit::Fill);
        if let Some(key) = still_key {
            still = still.key(key);
        }
        thumb.child(still)
    } else {
        thumb.child(
            icon(
                if asset.missing {
                    &icons::Warning
                } else {
                    glyph_for(asset.kind)
                },
                icon_px,
            )
            .color(if asset.missing { p.danger_ink } else { p.faint }),
        )
    }
}
fn empty_state<S: MediaHost>(media: &MediaLibrary) -> El {
    let p = palette();
    let filtered = !media.assets.is_empty();
    col()
        .key("media/empty")
        .w_full()
        .min_h(if filtered { 220.0 } else { 150.0 })
        .padding(12.0)
        .gap(7.0)
        .items_center()
        .justify_center()
        .radius(8.0)
        .border(1.0, p.line_strong)
        .border_dash(4.0, 4.0)
        .child(
            el().size(34.0, 34.0)
                .radius(8.0)
                .centered()
                .fill(p.raised)
                .child(icon(&icons::Upload, 16.0).color(p.muted)),
        )
        .child(txt(
            if filtered {
                "Nothing in this filter"
            } else {
                "Drop a recording"
            },
            12.0,
            560.0,
            p.ink,
        ))
        .child(ui::caption(
            if filtered {
                "Switch filters or import another file."
            } else {
                "Video, image or audio. It stays on this device."
            },
            p.faint,
        ))
        .child(if filtered {
            ui::button("Show all media", Variant::Ghost, Size::Sm, |s: &mut S| {
                s.media_mut().set_filter(Filter::All)
            })
        } else {
            ui::button_with_icon(
                &icons::Upload,
                "Import media",
                Variant::Secondary,
                Size::Sm,
                |s: &mut S| s.media_mut().request_import(),
            )
        })
}
fn asset_card<S: MediaHost>(asset: &BinAsset, media: &MediaLibrary) -> El {
    let p = palette();
    let playing = media
        .preview
        .playing()
        .filter(|active| active.id == asset.id);
    let duration = asset.duration_label();
    let hovered = media.is_hovered(&asset.id);
    let surface = media.thumbs.surface(&asset.id);
    let id = asset.id.clone();
    let scrub_id = asset.id.clone();
    let insert_id = asset.id.clone();
    let hover_id = asset.id.clone();
    let leave_id = asset.id.clone();
    let delete_id = asset.id.clone();
    let key = asset_key(asset.id.as_str());
    let mut thumb = thumb_el(
        asset,
        ThumbSpec {
            surface,
            width: None,
            height: 72.0,
            radius: 6.0,
            icon_px: 18.0,
            thumb_key: Some(format!("media/thumb/{key}")),
            still_key: Some(format!("media/still/{key}")),
        },
    );
    if hovered && !asset.missing {
        thumb = thumb.child(
            ui::icon_button(
                &icons::Trash,
                format!("Remove {}", asset.name),
                Size::Sm,
                move |s: &mut S| s.delete_media(&delete_id),
            )
            .key(format!("media/delete/{key}"))
            .pin(Some(4.0), Some(4.0), None, None)
            .fill(p.scrim),
        );
    }
    if let Some(active) = playing {
        let progress = active.progress();
        thumb = thumb.child(
            row()
                .pin(Some(5.0), None, Some(5.0), Some(5.0))
                .h(3.0)
                .radius(2.0)
                .fill(p.raised)
                .child(
                    el().w_frac(progress.clamp(0.02, 1.0))
                        .h(3.0)
                        .radius(2.0)
                        .fill(if active.audible() {
                            p.steel_bright
                        } else {
                            p.steel
                        }),
                ),
        );
    }
    let mut caption = asset_texts(asset, 11.0, asset.subtitle());
    if asset.missing {
        caption = caption.child(ui::badge("Missing", p.danger_ink));
    }
    let mut card = col()
        .key(format!("media/asset/{key}"))
        .role("button")
        .label(format!("{}, {}", asset.name, kind_label(asset.kind)))
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .padding(5.0)
        .gap(4.0)
        .radius(7.0)
        .hover_fill(p.raised)
        .motion(motion::CONTROL)
        .on_press(move |s: &mut S| {
            s.media_mut().select(Some(id.clone()));
            s.media_mut().preview.stop();
        })
        .on_hover_change(move |s: &mut S, inside, tx| {
            if inside {
                s.media_mut().set_hovered(Some(hover_id.clone()));
                s.media_mut().hover_enter(&hover_id, tx.clock());
            } else {
                s.media_mut().clear_hovered(&leave_id);
                s.media_mut().hover_leave();
            }
        })
        .on_drag(move |s: &mut S, d, _| match d.phase {
            Phase::Down => {
                d.data = 0.0;
                s.media_mut().end_card_drag();
            }
            Phase::Move => {
                s.media_mut().update_card_drag(&scrub_id, d.window_point());
                if s.media().panel_contains(d.window_point()) {
                    let fraction = (d.data + d.dx / d.w.max(1.0)) as f64;
                    s.media_mut().scrub(&scrub_id, fraction);
                }
            }
            Phase::Up => {
                s.media_mut().end_card_drag();
                let moved = d.dx.abs() > 6.0 || d.dy.abs() > 6.0;
                let outside = !s.media().panel_contains(d.window_point());
                if (outside && moved) || d.clicks >= 2 {
                    s.insert_media(&insert_id);
                }
                s.media_mut().preview.stop();
            }
        })
        .child(thumb)
        .child(caption);
    if media.is_dragging_card(&asset.id) {
        card = card.opacity(0.45);
    }
    let mut top = hrow(4.0).w_full();
    top = top
        .child(
            text(kind_label(asset.kind).to_uppercase())
                .font(TextStyle::new(8.5, 620.0).tracking(0.8))
                .color(p.muted),
        )
        .child(spacer());
    if let Some(duration) = duration {
        top = top.child(mono_txt(duration, 9.0, 460.0, p.faint));
    }
    card = card.child(top);
    card
}
fn selected_footer(asset: &BinAsset) -> El {
    let p = palette();
    col()
        .key("media/selected")
        .w_full()
        .padding(10.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
        .child(
            hrow(7.0)
                .w_full()
                .child(
                    el().size(28.0, 28.0)
                        .radius(6.0)
                        .centered()
                        .fill(p.raised)
                        .child(icon(glyph_for(asset.kind), 14.0).color(p.muted)),
                )
                .child(col().grow(1.0).min_w(0.0).child(asset_texts(
                    asset,
                    11.5,
                    asset.subtitle(),
                ))),
        )
}
pub(crate) fn drag_ghost<S: MediaHost>(host: &S) -> Option<El> {
    let media = host.media();
    let drag = media.card_drag.as_ref()?;
    let asset = media.assets.iter().find(|asset| asset.id == drag.id)?;
    let p = palette();
    let (width, height) = if drag.outside {
        (188.0, 86.0)
    } else {
        (188.0, 60.0)
    };
    let [panel_x, panel_y, panel_w, panel_h] =
        media
            .panel_rect()
            .unwrap_or([0.0, 0.0, metrics::MEDIA_W, f32::MAX]);
    let margin = 8.0;
    let x = (drag.point[0] - panel_x + 16.0).clamp(margin, (panel_w - width - margin).max(margin));
    let y = (drag.point[1] - panel_y + 14.0).clamp(margin, (panel_h - height - margin).max(margin));
    let thumb = thumb_el(
        asset,
        ThumbSpec {
            surface: media.thumbs.surface(&asset.id),
            width: Some(48.0),
            height: 34.0,
            radius: 5.0,
            icon_px: 16.0,
            thumb_key: None,
            still_key: None,
        },
    );
    let meta = asset
        .duration_label()
        .unwrap_or_else(|| kind_label(asset.kind).to_owned());
    let detail = vcol(1.0)
        .grow(1.0)
        .min_w(0.0)
        .child(txt(asset.name.clone(), 11.5, 540.0, p.ink).truncate())
        .child(mono_txt(meta, 9.5, 450.0, p.muted).truncate());
    let mut ghost = col()
        .key("media/drag-ghost")
        .pin(Some(x), Some(y), None, None)
        .w(width)
        .padding(7.0)
        .gap(6.0)
        .radius(9.0)
        .fill(p.panel_raised)
        .border(1.0, p.steel)
        .shadow(14.0, 32.0, p.scrim)
        .child(
            row()
                .w_full()
                .gap(7.0)
                .items_center()
                .child(thumb)
                .child(detail),
        );
    if drag.outside {
        ghost = ghost.child(
            row()
                .key("media/drag-ghost/badge")
                .h(20.0)
                .px(7.0)
                .gap(4.0)
                .radius(10.0)
                .items_center()
                .fill(p.steel_soft)
                .border(1.0, p.steel)
                .child(icon(&icons::PanelBottom, 11.0).color(p.steel_bright))
                .child(txt("Drop on timeline", 10.0, 560.0, p.steel_bright)),
        );
    }
    Some(ghost)
}
fn drop_overlay() -> El {
    let p = palette();
    el().key("media/drop-target")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .items_center()
        .justify_center()
        .padding(14.0)
        .fill(p.scrim)
        .child(
            col()
                .w_full()
                .padding(18.0)
                .gap(6.0)
                .radius(9.0)
                .border(1.0, p.steel)
                .border_dash(5.0, 5.0)
                .fill(p.steel_soft)
                .items_center()
                .child(icon(&icons::Upload, 20.0).color(p.steel_bright))
                .child(txt("Drop to import", 12.0, 560.0, p.ink))
                .child(txt("Video, image or audio", 10.0, 420.0, p.muted)),
        )
}
fn relink_dialog<S: MediaHost>(media: &MediaLibrary) -> Option<El> {
    let relink = media.relink.as_ref()?;
    let p = palette();
    let mut list = col().w_full().gap(4.0);
    for entry in &relink.entries {
        let id = entry.id.clone();
        let chosen = entry
            .chosen
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "No file chosen".to_owned());
        list = list.child(
            row()
                .key(format!("relink/{}", asset_key(entry.id.as_str())))
                .w_full()
                .gap(8.0)
                .items_center()
                .padding(6.0)
                .radius(6.0)
                .fill(p.field)
                .border(1.0, p.line)
                .child(icon(&icons::Warning, 14.0).color(p.danger_ink))
                .child(
                    vcol(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .child(txt(entry.name.clone(), 11.0, 500.0, p.ink).truncate())
                        .child(txt(chosen, 9.5, 420.0, p.faint).truncate()),
                )
                .child(ui::button(
                    "Choose…",
                    Variant::Ghost,
                    Size::Sm,
                    move |s: &mut S| {
                        if let Some(relink) = s.media_mut().relink.as_mut() {
                            relink.picking = Some(id.clone());
                        }
                    },
                )),
        );
    }
    let body = vcol(8.0)
        .child(txt(
            "These files moved or were deleted. Point each one at its new location.",
            11.0,
            430.0,
            p.muted,
        ))
        .child(list)
        .child(if let Some(error) = &relink.error {
            txt(error.clone(), 10.5, 460.0, p.danger_ink)
        } else {
            text("")
        });
    let footer = hrow(8.0)
        .child(ui::button(
            "Cancel",
            Variant::Ghost,
            Size::Sm,
            |s: &mut S| {
                S::close_relink(s);
            },
        ))
        .child(ui::button(
            "Relink",
            Variant::Primary,
            Size::Sm,
            |s: &mut S| {
                s.media_mut().confirm_relink();
            },
        ));
    ui::dialog(
        true,
        "Relink missing media",
        440.0,
        body,
        Some(footer),
        S::close_relink,
    )
}
