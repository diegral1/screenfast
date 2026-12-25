use crate::app::App;
use crate::preview::gesture::{
    Gesture, GestureContext, LayerHit, blur_has_chrome, blur_project_rect, body_click_target,
    topmost_layer_hit,
};
use crate::preview::{apply_blur, apply_crop, apply_transforms};
use crate::theme::palette;
use crate::ui::{self, ElExt, Size as UiSize, Variant};
use ezdit_core::{Point, Rect, Size, Viewport};
use ezdit_editor::preview_gestures::{self, Camera, ResizeHandle, SelectableClip, SnapAxis};
use ezdit_model::{BlurBlock, BlurBlockId, Clip, ClipId, ClipKind, CropRect, Project, Transform};
use rune::tok::TextStyle;
use rune::{Color, Cursor, Drag, El, Phase, el, row, text};
const ROTATE_OFFSET: f32 = 28.0;
const HANDLE_HIT: f64 = 9.0;
pub(crate) fn stage(app: &App) -> El {
    let laid_out = app.preview.view.stage.width > 1.0 || app.preview.view.stage.height > 1.0;
    let frame = canvas_frame_rect(app);
    let mut wrapper = el().centered();
    wrapper = if laid_out {
        wrapper
            .key("preview/frame")
            .size(frame.width as f32, frame.height as f32)
    } else {
        wrapper.key("preview/frame-init").w_full().h_full()
    };
    wrapper = wrapper
        .child(
            el().key("preview/canvas")
                .w_full()
                .h_full()
                .radius(6.0)
                .clip_rounded(6.0)
                .border(1.0, palette().line_strong)
                .shadow(18.0, 46.0, palette().scrim)
                .child(el().w_full().h_full().effect(crate::preview::PREVIEW_MARK)),
        )
        .child(overlay(app, frame, laid_out));
    el().key("stage/preview")
        .grow(1.0)
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .centered()
        .on_layout(|s: &mut App, rect: [f32; 4]| {
            s.preview.layout(rect[2], rect[3]);
            s.preview.sync_selection(&s.store);
        })
        .child(wrapper)
        .children(toolbar(app))
}
fn canvas_size(project: &Project) -> Size {
    Size::new(
        f64::from(project.canvas.width.max(1)),
        f64::from(project.canvas.height.max(1)),
    )
}
fn full_crop(clip: &Clip) -> CropRect {
    clip.crop.unwrap_or(CropRect {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    })
}
fn canvas_frame_rect(app: &App) -> Rect {
    let view = &app.preview.view;
    Rect::new(
        view.base.offset_x,
        view.base.offset_y,
        (view.canvas.width * view.base.scale).max(1.0),
        (view.canvas.height * view.base.scale).max(1.0),
    )
}
fn overlay_viewport(app: &App, frame: Rect) -> Viewport {
    let effective = app.preview.view.effective();
    Viewport {
        offset_x: effective.offset_x - frame.x,
        offset_y: effective.offset_y - frame.y,
        scale: effective.scale,
    }
}
fn overlay(app: &App, frame: Rect, laid_out: bool) -> El {
    let p = palette();
    let time = app.transport.time();
    let project = app.store.project();
    let canvas = canvas_size(project);
    let camera = preview_gestures::preview_camera(project, time);
    let viewport = if laid_out {
        overlay_viewport(app, frame)
    } else {
        app.preview.view.effective()
    };
    let mut root = el()
        .key("preview/overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .role("application")
        .label("Preview selection and transform")
        .focusable(true)
        .cursor(Cursor::Move)
        .on_drag(|s: &mut App, drag: &mut Drag, _| {
            let laid_out = s.preview.view.stage.width > 1.0 || s.preview.view.stage.height > 1.0;
            let frame = canvas_frame_rect(s);
            let point = if laid_out {
                Point::new(f64::from(drag.x) + frame.x, f64::from(drag.y) + frame.y)
            } else {
                Point::new(f64::from(drag.x), f64::from(drag.y))
            };
            match drag.phase {
                Phase::Down => begin(s, point),
                Phase::Move => update(s, point),
                Phase::Up => end(s, point, drag.cancelled()),
            }
        });
    for block in visible_blurs(project, time, app.preview.selected_blur.as_ref()) {
        let screen =
            project_rect_to_screen(blur_project_rect(block, canvas), &camera, canvas, viewport);
        let selected = app.preview.selected_blur.as_ref() == Some(&block.id);
        let mut el = el()
            .key(format!("preview/blur/{}", block.id.as_str()))
            .absolute(screen.x as f32, screen.y as f32)
            .size(screen.width as f32, screen.height as f32)
            .rotate((block.rotation as f32).to_radians());
        if blur_has_chrome(selected) {
            let tone = p.steel_bright;
            el = el
                .border(1.5, tone.alpha(0.95))
                .border_dash(4.0, 4.0)
                .fill(tone.alpha(0.08));
            let local = Rect::new(0.0, 0.0, screen.width, screen.height);
            for (_, point) in resize_points(local) {
                el = el.child(handle_dot(point, p.bone, 9.0, 1.5));
            }
            el = el.child(label_chip(
                "Blur",
                Point::new(0.0, screen.height + 4.0),
                tone,
            ));
        }
        root = root.child(el);
    }
    let selected: Vec<&Clip> = app
        .preview
        .selection
        .iter()
        .filter_map(|id| project.find_clip(id))
        .collect();
    let single = selected.len() == 1;
    for clip in &selected {
        let screen = screen_box(&clip.transform, &camera, canvas, viewport);
        let radius = (clip.transform.radius.max(0.0)
            * clip.transform.scale.max(0.01)
            * camera.scale.max(1e-4)
            * viewport.scale) as f32;
        let mut box_el = el()
            .key(format!("preview/box/{}", clip.id.as_str()))
            .absolute(screen.x as f32, screen.y as f32)
            .size(screen.width as f32, screen.height as f32)
            .rotate((clip.transform.rotation as f32).to_radians())
            .radius(radius)
            .border(
                if single { 1.5 } else { 1.0 },
                if single { p.steel } else { p.steel.alpha(0.55) },
            );
        if !single {
            box_el = box_el.border_dash(4.0, 3.0);
        }
        box_el = box_el.child(label_chip(
            &clip.name,
            Point::new(0.0, screen.height + 4.0),
            p.steel,
        ));
        if single {
            let local = Rect::new(0.0, 0.0, screen.width, screen.height);
            for (_, point) in resize_points(local) {
                box_el = box_el.child(handle_dot(point, p.bone, 9.0, 1.5));
            }
            let rotate = rotate_point(local);
            box_el = box_el
                .child(
                    el().absolute((screen.width / 2.0) as f32 - 0.5, -(ROTATE_OFFSET - 8.0))
                        .w(1.0)
                        .h(ROTATE_OFFSET - 8.0)
                        .fill(p.steel.alpha(0.7)),
                )
                .child(
                    el().absolute(
                        (screen.width / 2.0) as f32 - 5.0,
                        (rotate.y - screen.y) as f32 - 5.0,
                    )
                    .size(10.0, 10.0)
                    .radius(5.0)
                    .fill(p.bone)
                    .border(1.5, p.canvas),
                );
        }
        if single && app.preview.crop_edit {
            let crop = full_crop(clip);
            let inner = Rect::new(
                screen.x + crop.x * screen.width,
                screen.y + crop.y * screen.height,
                crop.width * screen.width,
                crop.height * screen.height,
            );
            let mut crop_el = el()
                .key(format!("preview/crop/{}", clip.id.as_str()))
                .absolute((inner.x - screen.x) as f32, (inner.y - screen.y) as f32)
                .size(inner.width as f32, inner.height as f32)
                .border(1.0, p.steel_bright)
                .border_dash(3.0, 3.0)
                .fill(p.canvas.alpha(0.12));
            let local = Rect::new(0.0, 0.0, inner.width, inner.height);
            for (_, point) in crop_points(local) {
                crop_el = crop_el.child(handle_dot(point, p.steel_bright, 7.0, 1.0));
            }
            box_el = box_el.child(crop_el);
        }
        root = root.child(box_el);
    }
    if selected.len() > 1 {
        let rects: Vec<Rect> = selected
            .iter()
            .map(|clip| screen_box(&clip.transform, &camera, canvas, viewport))
            .map(|rect| Rect::new(rect.x, rect.y, rect.width, rect.height))
            .collect();
        if let Some(bounds) = union(&rects) {
            root = root.child(
                el().key("preview/union")
                    .absolute(bounds.x as f32, bounds.y as f32)
                    .size(bounds.width as f32, bounds.height as f32)
                    .border(1.0, p.steel.alpha(0.6))
                    .border_dash(5.0, 3.0)
                    .child(label_chip(
                        &format!("{} clips", selected.len()),
                        Point::new(0.0, -18.0),
                        p.steel,
                    )),
            );
        }
    }
    for guide in &app.preview.guides {
        let project_point = match guide.axis {
            SnapAxis::X => Point::new(guide.position, 0.0),
            SnapAxis::Y => Point::new(0.0, guide.position),
        };
        let mapped = preview_gestures::project_point_to_camera(project_point, &camera, canvas);
        let stage = viewport_project(viewport, mapped);
        root = root.child(match guide.axis {
            SnapAxis::X => el()
                .key("preview/guide-x")
                .absolute(stage.x as f32, 0.0)
                .w(1.0)
                .h_full()
                .fill(p.steel.alpha(0.85)),
            SnapAxis::Y => el()
                .key("preview/guide-y")
                .absolute(0.0, stage.y as f32)
                .w_full()
                .h(1.0)
                .fill(p.steel.alpha(0.85)),
        });
    }
    if let Some(rect) = app.preview.marquee {
        let mapped = preview_gestures::camera_rect(rect, &camera, canvas);
        let screen = Rect::new(
            viewport.offset_x + mapped.x * viewport.scale,
            viewport.offset_y + mapped.y * viewport.scale,
            mapped.width * viewport.scale,
            mapped.height * viewport.scale,
        );
        root = root.child(
            el().key("preview/marquee")
                .absolute(screen.x as f32, screen.y as f32)
                .size(screen.width.max(1.0) as f32, screen.height.max(1.0) as f32)
                .fill(p.steel.alpha(0.1))
                .border(1.0, p.steel.alpha(0.7)),
        );
    }
    if let Some(status) = &app.preview.status {
        root = root.child(
            el().key("preview/status")
                .pin(Some(10.0), Some(10.0), None, None)
                .max_w(280.0)
                .px(8.0)
                .py(6.0)
                .radius(6.0)
                .fill(p.warning_soft)
                .border(1.0, p.warning.alpha(0.4))
                .child(
                    text(status.clone())
                        .font(TextStyle::new(10.5, 450.0))
                        .color(p.warning),
                ),
        );
    }
    root
}
fn toolbar(app: &App) -> Option<El> {
    let p = palette();
    let has_selection = !app.preview.selection.is_empty();
    if !has_selection && !app.preview.view.is_manual() {
        return None;
    }
    let mut bar = row()
        .key("preview/toolbar")
        .pin(None, None, Some(12.0), Some(12.0))
        .gap(4.0)
        .padding(4.0)
        .radius(9.0)
        .fill(p.overlay.alpha(0.94))
        .border(1.0, p.line_strong)
        .shadow(8.0, 22.0, p.scrim);
    if has_selection {
        let crop_variant = if app.preview.crop_edit {
            Variant::Primary
        } else {
            Variant::Ghost
        };
        let lock_variant = if app.preview.aspect_lock {
            Variant::Secondary
        } else {
            Variant::Ghost
        };
        bar = bar
            .child(ui::button(
                "Crop",
                crop_variant,
                UiSize::Sm,
                |s: &mut App| {
                    s.preview.crop_edit = !s.preview.crop_edit;
                    s.preview.request_render();
                },
            ))
            .child(ui::button(
                "Lock ratio",
                lock_variant,
                UiSize::Sm,
                |s: &mut App| {
                    s.preview.aspect_lock = !s.preview.aspect_lock;
                    s.preview.request_render();
                },
            ));
    }
    if app.preview.view.is_manual() {
        bar = bar.child(ui::button(
            "Reset view",
            Variant::Ghost,
            UiSize::Sm,
            |s: &mut App| {
                s.preview.view.reset();
                s.preview.request_render();
            },
        ));
    }
    Some(bar)
}
fn screen_box(transform: &Transform, camera: &Camera, canvas: Size, viewport: Viewport) -> Rect {
    project_rect_to_screen(
        preview_gestures::effective_rect(transform),
        camera,
        canvas,
        viewport,
    )
}
fn project_rect_to_screen(rect: Rect, camera: &Camera, canvas: Size, viewport: Viewport) -> Rect {
    let mapped = preview_gestures::camera_rect(rect, camera, canvas);
    Rect::new(
        viewport.offset_x + mapped.x * viewport.scale,
        viewport.offset_y + mapped.y * viewport.scale,
        mapped.width * viewport.scale,
        mapped.height * viewport.scale,
    )
}
fn viewport_project(viewport: Viewport, point: Point) -> Point {
    Point::new(
        viewport.offset_x + point.x * viewport.scale,
        viewport.offset_y + point.y * viewport.scale,
    )
}
fn center_of(rect: Rect) -> Point {
    Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
}
fn rotate(point: Point, center: Point, radians: f64) -> Point {
    let (sin, cos) = radians.sin_cos();
    let dx = point.x - center.x;
    let dy = point.y - center.y;
    Point::new(
        center.x + dx * cos - dy * sin,
        center.y + dx * sin + dy * cos,
    )
}
fn local(rect: Rect, handle: ResizeHandle) -> Point {
    let (sx, sy) = crate::preview::gesture::handle_signs(handle);
    let center = center_of(rect);
    Point::new(
        center.x + sx * rect.width / 2.0,
        center.y + sy * rect.height / 2.0,
    )
}
fn resize_points(rect: Rect) -> Vec<(ResizeHandle, Point)> {
    preview_gestures::RESIZE_HANDLES
        .iter()
        .map(|handle| (*handle, local(rect, *handle)))
        .collect()
}
fn crop_points(rect: Rect) -> Vec<(ResizeHandle, Point)> {
    resize_points(rect)
}
fn rotate_point(rect: Rect) -> Point {
    let center = center_of(rect);
    Point::new(
        center.x,
        center.y - rect.height / 2.0 - f64::from(ROTATE_OFFSET),
    )
}
fn hit_resize(point: Point, rect: Rect, rotation_deg: f64) -> Option<ResizeHandle> {
    let center = center_of(rect);
    let local_point = rotate(point, center, -rotation_deg.to_radians());
    for (handle, handle_point) in resize_points(rect) {
        if distance(local_point, handle_point) <= HANDLE_HIT {
            return Some(handle);
        }
    }
    None
}
fn distance(a: Point, b: Point) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}
fn inside(point: Point, rect: Rect, rotation_deg: f64) -> bool {
    let center = center_of(rect);
    let local = rotate(point, center, -rotation_deg.to_radians());
    (local.x - center.x).abs() <= rect.width / 2.0
        && (local.y - center.y).abs() <= rect.height / 2.0
}
fn union(rects: &[Rect]) -> Option<Rect> {
    let first = rects.first()?;
    let mut min_x = first.x;
    let mut min_y = first.y;
    let mut max_x = first.x + first.width;
    let mut max_y = first.y + first.height;
    for rect in &rects[1..] {
        min_x = min_x.min(rect.x);
        min_y = min_y.min(rect.y);
        max_x = max_x.max(rect.x + rect.width);
        max_y = max_y.max(rect.y + rect.height);
    }
    Some(Rect::new(min_x, min_y, max_x - min_x, max_y - min_y))
}
fn visible_blurs<'a>(
    project: &'a Project,
    time: f64,
    selected: Option<&BlurBlockId>,
) -> Vec<&'a BlurBlock> {
    project
        .blurs
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter(|block| {
            (time >= block.start && time < block.start + block.duration)
                || selected == Some(&block.id)
        })
        .collect()
}
fn to_world(app: &App, point: Point) -> Point {
    let project = app.store.project();
    let canvas = canvas_size(project);
    let camera = preview_gestures::preview_camera(project, app.transport.time());
    let viewport = app.preview.view.effective();
    let world = Point::new(
        (point.x - viewport.offset_x) / viewport.scale.max(1e-9),
        (point.y - viewport.offset_y) / viewport.scale.max(1e-9),
    );
    preview_gestures::camera_point_to_project(world, &camera, canvas)
}
fn context(app: &App) -> (GestureContext, Viewport) {
    let project = app.store.project();
    let time = app.transport.time();
    let canvas = canvas_size(project);
    let camera = preview_gestures::preview_camera(project, time);
    let viewport = app.preview.view.effective();
    let safe_area = project
        .background
        .padding
        .map(|padding| preview_gestures::content_rect(canvas, padding));
    (
        GestureContext {
            canvas,
            camera,
            viewport,
            safe_area,
            targets: Vec::new(),
        },
        viewport,
    )
}
fn begin(app: &mut App, point: Point) {
    let time = app.transport.time();
    let (mut ctx, viewport) = context(app);
    let world = to_world(app, point);
    let project = app.store.project();
    let canvas = ctx.canvas;
    let camera = ctx.camera;
    let clips = preview_gestures::visible_clips(project, time);
    let blurs: Vec<BlurBlock> = visible_blurs(project, time, app.preview.selected_blur.as_ref())
        .into_iter()
        .cloned()
        .collect();
    let single = if app.preview.selection.len() == 1 {
        app.store
            .project()
            .find_clip(&app.preview.selection[0])
            .cloned()
    } else {
        None
    };
    let blur_layer: Vec<(BlurBlockId, Rect)> = blurs
        .iter()
        .map(|block| (block.id.clone(), blur_project_rect(block, canvas)))
        .collect();
    let clip_layer: Vec<(ClipId, ClipKind, Rect)> = clips
        .iter()
        .map(|clip| {
            (
                clip.id.clone(),
                clip.kind,
                preview_gestures::bounds_of(&clip.transform),
            )
        })
        .collect();
    if let Some(selected_id) = app.preview.selected_blur.clone()
        && let Some(block) = blurs.iter().find(|block| block.id == selected_id)
    {
        let screen =
            project_rect_to_screen(blur_project_rect(block, canvas), &camera, canvas, viewport);
        if let Some(handle) = hit_resize(point, screen, block.rotation) {
            app.store.begin_transaction("Resize blur");
            app.preview.gesture = Some(Gesture::resize_blur(&ctx, world, block.clone(), handle));
            return;
        }
    }
    if let Some(LayerHit::Blur(id)) = topmost_layer_hit(world, &blur_layer, &clip_layer) {
        let Some(block) = blurs.iter().find(|block| block.id == id).cloned() else {
            return;
        };
        app.preview.selected_blur = Some(id.clone());
        app.preview.selection.clear();
        app.preview.crop_edit = false;
        app.store.select_clip(None);
        app.inspector_ui.selected_blur = Some(block.id.clone());
        app.inspector_ui.selected_caption = None;
        app.inspector_ui.selected_keystroke = None;
        app.focus_left_tab();
        app.store.begin_transaction("Move blur");
        app.preview.gesture = Some(Gesture::move_blur(&ctx, world, block));
        app.preview.request_render();
        return;
    }
    app.preview.selected_blur = None;
    app.inspector_ui.selected_blur = None;
    app.inspector_ui.selected_caption = None;
    app.inspector_ui.selected_keystroke = None;
    app.inspector_ui.close_context();
    let selectable: Vec<SelectableClip> = clips
        .iter()
        .filter(|clip| clip.kind == ClipKind::Webcam)
        .chain(clips.iter().filter(|clip| clip.kind != ClipKind::Webcam))
        .map(|clip| SelectableClip {
            id: clip.id.as_str().to_string(),
            transform: clip.transform,
        })
        .collect();
    if let Some(clip) = single {
        let screen = screen_box(&clip.transform, &camera, canvas, viewport);
        if app.preview.crop_edit {
            let crop = full_crop(&clip);
            let inner = Rect::new(
                screen.x + crop.x * screen.width,
                screen.y + crop.y * screen.height,
                crop.width * screen.width,
                crop.height * screen.height,
            );
            if let Some(handle) = hit_resize(point, inner, clip.transform.rotation) {
                let frame = Size::new(
                    clip.transform.width * clip.transform.scale,
                    clip.transform.height * clip.transform.scale,
                );
                app.store.begin_transaction("Crop clip");
                app.preview.gesture = Some(Gesture::crop_clip(
                    &ctx,
                    world,
                    clip.id.clone(),
                    crop,
                    handle,
                    frame,
                ));
                return;
            }
        }
        let rotate = rotate_point(screen);
        if distance(point, rotate) <= 12.0 {
            app.store.begin_transaction("Rotate clip");
            app.preview.gesture = Some(Gesture::rotate_clip(
                &ctx,
                world,
                clip.id.clone(),
                clip.transform,
            ));
            return;
        }
        if let Some(handle) = hit_resize(point, screen, clip.transform.rotation) {
            ctx.targets = clips
                .iter()
                .filter(|other| other.id != clip.id)
                .map(|other| preview_gestures::bounds_of(&other.transform))
                .collect();
            app.store.begin_transaction("Resize clip");
            app.preview.gesture = Some(Gesture::resize_clip(
                &ctx,
                world,
                clip.id.clone(),
                clip.transform,
                handle,
            ));
            return;
        }
        if inside(point, screen, clip.transform.rotation)
            && body_click_target(world, &clip_layer, &clip.id) == Some(clip.id.clone())
        {
            begin_move(app, &ctx, &clips, vec![clip.id.clone()], world);
            return;
        }
    }
    if let Some(hit) = preview_gestures::hit_test_clips(&selectable, world) {
        let id = ClipId::from(hit.id.as_str());
        let selection = if app.preview.selection.contains(&id) {
            app.preview.selection.clone()
        } else {
            vec![id]
        };
        if app.preview.selection != selection {
            app.preview.selection = selection.clone();
            app.store.select_clip(selection.first().cloned());
        }
        app.focus_left_tab();
        let ids: Vec<ClipId> = selection
            .into_iter()
            .filter(|id| clips.iter().any(|clip| &clip.id == id))
            .collect();
        begin_move(app, &ctx, &clips, ids, world);
        return;
    }
    if !app.preview.selection.is_empty() {
        app.preview.selection.clear();
        app.store.select_clip(None);
    }
    app.preview.gesture = Some(Gesture::marquee(&ctx, world, Vec::new(), selectable));
}
fn begin_move(app: &mut App, ctx: &GestureContext, clips: &[Clip], ids: Vec<ClipId>, world: Point) {
    let origins: Vec<(ClipId, Transform)> = ids
        .iter()
        .filter_map(|id| app.store.project().find_clip(id))
        .map(|clip| (clip.id.clone(), clip.transform))
        .collect();
    if origins.is_empty() {
        return;
    }
    let selected: Vec<ClipId> = origins.iter().map(|(id, _)| id.clone()).collect();
    let mut ctx = ctx.clone();
    ctx.targets = clips
        .iter()
        .filter(|clip| !selected.contains(&clip.id))
        .map(|clip| preview_gestures::bounds_of(&clip.transform))
        .collect();
    let bubble = if origins.len() == 1 {
        app.store
            .project()
            .find_clip(&origins[0].0)
            .filter(|clip| clip.kind == ezdit_model::ClipKind::Webcam)
            .map(|clip| clip.id.clone())
    } else {
        None
    };
    app.store.begin_transaction("Move clips");
    app.preview.gesture = Some(Gesture::move_clips(&ctx, world, origins, bubble));
}
fn update(app: &mut App, point: Point) {
    let world = to_world(app, point);
    let keep_aspect = app.preview.keep_aspect();
    let Some(gesture) = app.preview.gesture.as_ref() else {
        return;
    };
    let update = gesture.update(world, keep_aspect);
    match &update.crop {
        Some((id, crop)) => {
            apply_crop(&mut app.store, id, *crop);
        }
        None => {
            if !update.transforms.is_empty() {
                apply_transforms(&mut app.store, &update.transforms);
            }
            if let Some(block) = &update.blur {
                apply_blur(&mut app.store, block.clone());
            }
        }
    }
    app.preview.guides = update.guides;
    app.preview.marquee = update.marquee;
    app.preview.request_render();
}
fn end(app: &mut App, point: Point, cancelled: bool) {
    let Some(gesture) = app.preview.gesture.take() else {
        return;
    };
    let world = to_world(app, point);
    if gesture.is_marquee() {
        app.preview.marquee = None;
        if !cancelled {
            let ids = gesture.marquee_selection(world);
            if ids.is_empty() {
                app.preview.selection.clear();
                app.store.select_clip(None);
            } else {
                app.store.select_clip(ids.first().cloned());
                app.preview.selection = ids;
                app.focus_left_tab();
            }
        }
        app.preview.request_render();
    } else if cancelled {
        app.store.cancel_transaction();
    } else {
        app.store.commit_transaction();
    }
    app.preview.guides.clear();
    app.preview.marquee = None;
    app.preview.request_render();
}
fn handle_dot(point: Point, color: Color, size: f32, border: f32) -> El {
    el().absolute(point.x as f32 - size / 2.0, point.y as f32 - size / 2.0)
        .size(size, size)
        .radius(2.0)
        .fill(color)
        .border(border, palette().canvas)
}
fn label_chip(label: &str, at: Point, tone: Color) -> El {
    row()
        .absolute(at.x as f32, at.y as f32)
        .h(14.0)
        .max_w(180.0)
        .px(5.0)
        .radius(3.0)
        .fill(tone)
        .items_center()
        .child(
            text(label.to_string())
                .font(TextStyle::new(9.5, 520.0))
                .color(palette().canvas)
                .truncate(),
        )
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{self, App};
    use rune::Runtime;
    fn runtime(width: f32, height: f32) -> Runtime<App> {
        crate::testkit::runtime(App::new(), app::view, (width, height))
    }
    fn stage_map(rt: &Runtime<App>) -> (f32, f32, f32) {
        let rect = rt.presented("preview/overlay").expect("overlay").0;
        let frame = canvas_frame_rect(&rt.state);
        let view = rt.state.preview.view.effective();
        (
            rect[0] + (view.offset_x - frame.x) as f32,
            rect[1] + (view.offset_y - frame.y) as f32,
            view.scale as f32,
        )
    }
    fn drag_pts(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32)) {
        rt.pointer_down(from.0, from.1);
        rt.frame(0.04);
        rt.pointer_move(to.0, to.1);
        rt.frame(0.06);
        rt.pointer_up(to.0, to.1);
        rt.frame(0.08);
    }
    fn click_pts(rt: &mut Runtime<App>, at: (f32, f32)) {
        rt.pointer_down(at.0, at.1);
        rt.frame(0.04);
        rt.pointer_up(at.0, at.1);
        rt.frame(0.06);
    }
    fn blur_block(id: &str, cx_px: f64, cy_px: f64) -> BlurBlock {
        serde_json::from_value(serde_json::json!({
            "id": id, "start": 0.0, "duration": 4.0,
            "x": cx_px / 1920.0, "y": cy_px / 1080.0,
            "width": 400.0 / 1920.0, "height": 200.0 / 1080.0,
            "strength": 0.85, "feather": 0.1
        }))
        .expect("blur block")
    }
    fn fullscreen_blur(
        rt: &mut Runtime<App>,
        id: &'static str,
        cx: f64,
        cy: f64,
    ) -> (f32, f32, f32) {
        rt.update(|s, _| {
            s.store.execute(
                "Fullscreen video and blur",
                Box::new(move |project| {
                    if let Some(clip) = project
                        .tracks
                        .iter_mut()
                        .flat_map(|t| t.clips.iter_mut())
                        .find(|c| c.id == ClipId::from("clip-screen"))
                    {
                        clip.transform.x = 0.0;
                        clip.transform.y = 0.0;
                        clip.transform.width = 1920.0;
                        clip.transform.height = 1080.0;
                        clip.transform.scale = 1.0;
                    }
                    project.blurs = Some(vec![blur_block(id, cx, cy)]);
                    true
                }),
            );
            let clip_id = ClipId::from("clip-screen");
            s.store.select_clip(Some(clip_id.clone()));
            s.preview.selection = vec![clip_id];
        });
        rt.frame(0.02);
        stage_map(rt)
    }
    fn blur_rect_of(rt: &Runtime<App>) -> Rect {
        let block = rt.state.store.project().blurs.as_ref().unwrap()[0].clone();
        blur_project_rect(&block, Size::new(1920.0, 1080.0))
    }
    fn at(rt: &Runtime<App>, rect: Rect, x: f64, y: f64) -> (f32, f32) {
        let (ox, oy, scale) = stage_map(rt);
        (
            ox + (rect.x + x) as f32 * scale,
            oy + (rect.y + y) as f32 * scale,
        )
    }
    #[test]
    fn blur_selects_moves_resizes_and_locks_aspect() {
        use ezdit_model::BlurBlockId;
        let mut rt = runtime(1440.0, 900.0);
        rt.update(|s, _| {
            s.store.execute(
                "Add blur",
                Box::new(move |project| {
                    project.blurs = Some(vec![blur_block("blur-1", 600.0, 300.0)]);
                    true
                }),
            );
        });
        rt.frame(0.02);
        assert!(rt.find("preview/blur/blur-1").is_some());
        assert!(!blur_has_chrome(false));
        let (ox, oy, scale) = stage_map(&rt);
        click_pts(&mut rt, (ox + 600.0 * scale, oy + 300.0 * scale));
        assert_eq!(
            rt.state.preview.selected_blur,
            Some(BlurBlockId::from("blur-1"))
        );
        assert!(blur_has_chrome(true));
        let center = (ox + 600.0 * scale, oy + 300.0 * scale);
        drag_pts(
            &mut rt,
            center,
            (center.0 + 40.0 * scale, center.1 + 20.0 * scale),
        );
        let moved = blur_rect_of(&rt);
        assert!(moved.x > 420.0 && moved.y > 210.0);
        let se = at(&rt, moved, moved.width, moved.height);
        drag_pts(&mut rt, se, (se.0 - 50.0 * scale, se.1 - 30.0 * scale));
        let resized = blur_rect_of(&rt);
        assert!(resized.width < moved.width && resized.height < moved.height);
        let mut rt = runtime(1440.0, 900.0);
        let (ox, oy, scale) = fullscreen_blur(&mut rt, "blur-drag", 700.0, 400.0);
        let clip_before = rt
            .state
            .store
            .project()
            .find_clip(&ClipId::from("clip-screen"))
            .expect("clip")
            .transform;
        let centre = (ox + 700.0 * scale, oy + 400.0 * scale);
        drag_pts(
            &mut rt,
            centre,
            (centre.0 + 80.0 * scale, centre.1 + 40.0 * scale),
        );
        assert_eq!(
            rt.state.preview.selected_blur,
            Some(BlurBlockId::from("blur-drag"))
        );
        assert!(rt.state.preview.selection.is_empty() && rt.state.store.selected_clip().is_none());
        let moved = blur_rect_of(&rt);
        assert!((moved.x - 580.0).abs() < 2.0 && (moved.y - 340.0).abs() < 2.0);
        rt.update(|s, _| s.preview.aspect_lock = true);
        rt.frame(0.10);
        let se = at(&rt, moved, moved.width, moved.height);
        drag_pts(&mut rt, se, (se.0 + 100.0 * scale, se.1 + 10.0 * scale));
        let resized = blur_rect_of(&rt);
        assert!(resized.width > moved.width + 50.0);
        assert!(((resized.width / resized.height.max(1.0)) - 2.0).abs() < 0.05);
        assert_eq!(
            rt.state
                .store
                .project()
                .find_clip(&ClipId::from("clip-screen"))
                .expect("clip")
                .transform,
            clip_before
        );
        assert!(rt.state.store.can_undo());
    }
}
