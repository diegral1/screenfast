//! Golden-fixture coverage for the pure editor crate.
#![allow(clippy::panic, clippy::unwrap_used, clippy::expect_used)]
use ezdit_core::{AssetId, CaptionId, ClipId, KeyModifiers, Point, Rect, Size, TrackId, ZoomId};
use ezdit_editor::pending_ops::{ZoomFocusPatch, ZoomPatch};
use ezdit_editor::*;
use ezdit_model::{Caption, Clip, ClipKind, KeystrokeKind, Project, Transform, ZoomSegment};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::PathBuf;
fn fixture(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/golden")
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| std::panic::panic_any(format!("read {}: {e}", path.display())));
    serde_json::from_str(&text)
        .unwrap_or_else(|e| std::panic::panic_any(format!("parse {}: {e}", path.display())))
}
fn is_uuid(v: &str) -> bool {
    v.len() == 36
        && v.chars().enumerate().all(|(i, ch)| match i {
            8 | 13 | 18 | 23 => ch == '-',
            _ => ch.is_ascii_hexdigit(),
        })
}
fn compare(actual: &Value, expected: &Value, path: &str) {
    match (actual, expected) {
        (Value::Object(a), Value::Object(e)) => {
            for (k, ev) in e {
                compare(
                    a.get(k)
                        .unwrap_or_else(|| std::panic::panic_any(format!("{path}.{k} missing"))),
                    ev,
                    &format!("{path}.{k}"),
                );
            }
            for k in a.keys() {
                assert!(e.contains_key(k), "{path}: unexpected key {k} = {}", a[k]);
            }
        }
        (Value::Array(a), Value::Array(e)) => {
            assert_eq!(a.len(), e.len(), "{path}: array length");
            for (i, (x, y)) in a.iter().zip(e).enumerate() {
                compare(x, y, &format!("{path}[{i}]"));
            }
        }
        (Value::Number(a), Value::Number(e)) => {
            let (a, e) = (
                a.as_f64().unwrap_or(f64::NAN),
                e.as_f64().unwrap_or(f64::NAN),
            );
            assert!((a - e).abs() <= 1e-6, "{path}: expected {e}, got {a}");
        }
        (Value::String(a), Value::String(e)) if e == "<uuid>" => assert!(
            a == "<uuid>" || is_uuid(a),
            "{path}: expected <uuid>, got {a}"
        ),
        (Value::String(a), Value::String(e)) if e == "<timestamp>" => assert!(
            a == "<timestamp>" || a.ends_with('Z'),
            "{path}: expected <timestamp>, got {a}"
        ),
        _ => assert_eq!(actual, expected, "{path}"),
    }
}
fn chk_all(actual: Value, cases: &Value, i: usize, path: &str) {
    compare(&actual, &cases[i]["output"], path);
}
macro_rules! chk {
    ($c:ident $i:literal $v:expr) => {
        chk_all($v, &$c, $i, $c[$i]["name"].as_str().unwrap_or(""))
    };
}
fn de<T: DeserializeOwned>(v: &Value) -> T {
    serde_json::from_value(v.clone()).expect("deserialize")
}
fn value<T: serde::Serialize>(item: &T) -> Value {
    serde_json::to_value(item).expect("serialise")
}
fn sel(id: &str, transform: Transform) -> SelectableClip {
    SelectableClip {
        id: id.into(),
        transform,
    }
}
fn snap_opts(canvas: Size, targets: Vec<Rect>, safe_area: Option<Rect>) -> SnapOptions {
    SnapOptions {
        canvas,
        targets,
        safe_area,
        threshold: 8.0,
    }
}
fn demo_project() -> Project {
    let mut p = fixture("timeline-pendingOps")[0]["output"]["project"].clone();
    if let Some(tracks) = p.get_mut("tracks").and_then(Value::as_array_mut) {
        for t in tracks {
            if t.get("id").and_then(Value::as_str) == Some("track-screen")
                && let Some(o) = t.as_object_mut()
            {
                o.remove("solo");
                o.remove("hidden");
                o.remove("volume");
            }
        }
    }
    de(&p)
}
fn clip_json(
    id: &str,
    kind: &str,
    start: f64,
    duration: f64,
    source_in: f64,
    media_id: &str,
) -> Value {
    json!({"id": id, "name": id, "kind": kind, "start": start, "duration": duration, "sourceIn": source_in, "mediaId": media_id,
        "transform": {"x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 1, "rotation": 0, "opacity": 1, "radius": 0}, "keyframes": {}, "volume": 1, "fadeIn": 0, "fadeOut": 0, "videoFadeIn": 0, "videoFadeOut": 0, "muted": false, "effects": {"cursor": false, "motionBlur": 0}})
}
fn project_json(tracks: Value, captions: Value) -> Project {
    de(
        &json!({"version": 1, "id": "project", "name": "Project", "createdAt": "2026-01-01T00:00:00.000Z",
        "updatedAt": "2026-01-01T00:00:00.000Z", "canvas": {"width": 1920, "height": 1080, "fps": 60}, "background": {"type": "gradient", "from": "#000000", "to": "#111111", "angle": 0, "blur": 0}, "tracks": tracks, "captions": captions}),
    )
}
fn two_clips() -> Project {
    project_json(
        json!([{"id": "track-screen", "kind": "video", "name": "track-screen", "muted": false, "locked": false,
        "clips": [clip_json("clip-a", "screen", 0.0, 10.0, 0.0, "asset-a"), clip_json("clip-b", "screen", 10.0, 10.0, 0.0, "asset-b")]}]),
        json!([]),
    )
}
fn caption_project() -> Project {
    project_json(
        json!([{"id": "track-screen", "kind": "video", "name": "track-screen", "muted": false, "locked": false,
            "clips": [clip_json("clip-a", "screen", 0.0, 2.0, 0.0, "asset-clip-a")]}]),
        json!([{"id": "cap-a", "start": 0, "end": 2, "text": "one two", "words": []},
               {"id": "cap-b", "start": 2, "end": 4, "text": "three four", "words": []}]),
    )
}
fn num(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).unwrap_or(f64::NAN)
}
fn transform(v: &Value) -> Transform {
    Transform {
        x: num(v, "x"),
        y: num(v, "y"),
        width: num(v, "width"),
        height: num(v, "height"),
        scale: num(v, "scale"),
        rotation: num(v, "rotation"),
        opacity: num(v, "opacity"),
        radius: num(v, "radius"),
    }
}
fn point(v: &Value) -> Point {
    serde_json::from_value(v.clone()).expect("point")
}
fn rect(v: &Value) -> Rect {
    serde_json::from_value(v.clone()).expect("rect")
}
fn transform_of(c: &Value, key: &str) -> Transform {
    transform(&c["input"][key])
}
fn asset(id: &str, kind: ezdit_model::MediaKind, clip_kind: Option<ClipKind>) -> PlacementAsset {
    serde_json::from_value(
        json!({"id": id, "name": "Screen take", "kind": kind, "clipKind": clip_kind}),
    )
    .expect("asset")
}
fn opts(at: f64, track: Option<&str>) -> PlacementOptions {
    PlacementOptions {
        at,
        canvas: ezdit_model::Canvas::default(),
        track_id: track.map(TrackId::from),
    }
}
fn summary(project: &Project) -> Value {
    json!({"tracks": project.tracks.iter().map(|track| json!({
        "id": track.id, "kind": track.kind, "clips": track.clips.iter().map(|clip| {
            let mut e = serde_json::Map::new();
            e.insert("id".into(), value(&clip.id)); e.insert("kind".into(), value(&clip.kind));
            e.insert("start".into(), json!(clip.start)); e.insert("duration".into(), json!(clip.duration));
            if let Some(m) = &clip.media_id { e.insert("mediaId".into(), value(m)); }
            Value::Object(e)
        }).collect::<Vec<_>>(),
    })).collect::<Vec<_>>()})
}
static NOTIFICATIONS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
#[test]
fn selection_store_golden() {
    let cases = fixture("timeline-selection");
    let mut store = TimelineSelectionStore::new();
    NOTIFICATIONS.store(0, std::sync::atomic::Ordering::SeqCst);
    let id = store.subscribe(|| {
        NOTIFICATIONS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    let n = || NOTIFICATIONS.load(std::sync::atomic::Ordering::SeqCst);
    let mut events = vec![json!({"action": "subscribe"})];
    store.set(Some(TimelineSelection::Zoom("zoom-1".into())));
    events.push(json!({"action": "set zoom", "value": store.get(), "notifications": n()}));
    store.set(Some(TimelineSelection::Zoom("zoom-1".into())));
    events.push(json!({"action": "set same", "value": store.get(), "notifications": n()}));
    store.set(Some(TimelineSelection::Caption("caption-1".into())));
    events.push(json!({"action": "set caption", "value": store.get(), "notifications": n()}));
    store.unsubscribe(id);
    store.set(None);
    events.push(
        json!({"action": "set null after unsubscribe", "value": store.get(), "notifications": n()}),
    );
    store.set(None);
    chk_all(Value::Array(events), &cases, 0, "selection");
}
#[test]
fn all_editor_golden_cases() {
    let cases = fixture("timeline-timelineMath");
    let demo = demo_project();
    chk! { cases 0 json!({
        "timeToX": [time_to_x(12.5, 70.0), time_to_x(-3.0, 70.0)], "xToTime": [x_to_time(875.0, 70.0), x_to_time(-3.0, 70.0)], "clampPixelsPerSecond": [clamp_pixels_per_second(1.0), clamp_pixels_per_second(10_000.0), clamp_pixels_per_second(f64::NAN)], "timelineWidth": [timeline_width(1.0, 50.0), timeline_width(60.0, 50.0)],
    }) }
    chk! { cases 1 json!({
        "majorTickInterval": [major_tick_interval(70.0, 0.0), major_tick_interval(200.0, 1.0), major_tick_interval(8.0, 2.0)], "ticks": value(&build_ticks(10.0, 70.0, None)), "windowed": value(&build_ticks(600.0, 480.0, Some(TimeRange { start: 120.0, end: 124.0 }))),
    }) }
    let collapsed = TimelineLaneVisibility {
        effects: Some(false),
        captions: Some(false),
    };
    chk! { cases 2 json!({
        "layout": value(&layout_tracks(&demo.tracks, TimelineDensityName::Normal, TimelineLaneVisibility::default())), "compact": value(&layout_tracks(&demo.tracks, TimelineDensityName::Compact, collapsed)), "collapsed": value(&layout_tracks(&demo.tracks, TimelineDensityName::Normal, collapsed)),
        "densities": {"normal": value(&density_metrics(TimelineDensityName::Normal)), "compact": value(&density_metrics(TimelineDensityName::Compact))},
    }) }
    chk! { cases 3 json!({
        "normal": default_timeline_panel_height(&demo.tracks, TimelineDensityName::Normal, collapsed, 900.0), "compact": default_timeline_panel_height(&demo.tracks, TimelineDensityName::Compact, collapsed, 800.0), "short": default_timeline_panel_height(&demo.tracks, TimelineDensityName::Normal, TimelineLaneVisibility::default(), 480.0),
    }) }
    chk! { cases 4 json!({
        "rows": [is_row_visible(100.0, 50.0, 0.0, 200.0, 0.0), is_row_visible(400.0, 50.0, 0.0, 200.0, 0.0), is_row_visible(260.0, 50.0, 0.0, 200.0, 100.0)], "density": value(&[900.0, 860.0, 859.0, 800.0].map(timeline_density)), "visibleRange": value(&visible_time_range(0.0, 1000.0, 70.0, 176.0, 280.0)),
        "intersects": [clip_intersects_range(0.0, 5.0, TimeRange { start: 4.0, end: 6.0 }), clip_intersects_range(0.0, 5.0, TimeRange { start: 6.0, end: 8.0 })],
    }) }
    let targets: Vec<SnapTarget> = de(&cases[5]["input"]["targets"]);
    let empty: Vec<SnapTarget> = Vec::new();
    chk! { cases 5 json!({
        "nearestGridTime": [nearest_grid_time(4.02, 0.5).unwrap_or(f64::NAN), nearest_grid_time(4.02, 0.0).map_or(Value::Null, |t| json!(t))], "snapTime": value(&snap_time(4.02, &targets, 0.1, None)), "snapTimeGrid": value(&snap_time(4.24, &empty, 0.1, Some(0.5))),
        "snapEdge": value(&snap_edge(3.51, &targets, 0.1, None)), "snapMove": value(&snap_move(4.95, 2.0, &targets, 0.1, None)), "snapMoveGrid": value(&snap_move(4.95, 2.0, &empty, 0.1, Some(0.5))), "targets": value(&targets),
    }) }
    let segments: Vec<TimeSegment> = de(&cases[6]["input"]["segments"]);
    let mut cx: Clip = de(&clip_json("x", "screen", 0.0, 2.0, 0.0, "asset-x"));
    cx.video_fade_out = 0.5;
    let mut cy: Clip = de(&clip_json("y", "screen", 1.5, 2.0, 0.0, "asset-y"));
    cy.video_fade_in = 0.5;
    cy.crossfade = Some(0.5);
    let sample = |sl: f64, st: f64| ViewportSample {
        scroll_left: sl,
        scroll_top: st,
        width: 1000.0,
        height: 300.0,
    };
    chk! { cases 6 json!({
        "hits": [hit_test_segment(&segments, 1.0), hit_test_segment(&segments, 2.0), hit_test_segment(&[], 1.0)], "atX": hit_test_segment_at_x(&segments[..1], 70.0, 70.0), "viewportRefresh": [viewport_needs_refresh(sample(0.0, 0.0), sample(50.0, 10.0), 160.0), viewport_needs_refresh(sample(0.0, 0.0), sample(200.0, 0.0), 160.0)], "crossfades": value(&find_crossfades(&[cx, cy], CROSSFADE_EPSILON)),
    }) }
    chk! { cases 7 json!({
        "timeAtCursor": time_at_cursor(200.0, 300.0, 70.0, 176.0), "anchoredScrollLeft": anchored_scroll_left(6.0, 140.0, 300.0, 176.0), "clampFade": [clamp_fade(3.0, 2.0, 0.5), clamp_fade(-1.0, 2.0, 0.0), clamp_fade(f64::NAN, 2.0, 0.0)],
    }) }
    chk! { cases 8 json!({
        "synthetic": synthetic_peaks("clip-screen", 24.0), "fromMinMax": peaks_from_min_max(&[0.2, 0.8, -0.9, 0.1, 0.0, 0.5]),
    }) }
    use ezdit_editor::preview_gestures::*;
    let cases = fixture("preview-gestures");
    let canvas = Size::new(1920.0, 1080.0);
    let first = transform_of(&cases[0], "transform");
    let second = transform_of(&cases[0], "second");
    chk! { cases 0 json!({
        "clipCenter": value(&clip_center(&first)), "effectiveRect": value(&effective_rect(&first)), "boundsOf": value(&bounds_of(&first)), "union": value(&union_bounds(&[first, second])),
        "corners": value(&clip_corners(&first)), "rectCorners": value(&rect_corners(Rect::new(0.0, 0.0, 10.0, 20.0))), "rectFromPoints": value(&rect_from_points(Point::new(4.0, 8.0), Point::new(1.0, 2.0))), "pointInClip": [point_in_clip(&first, Point::new(120.0, 60.0)), point_in_clip(&first, Point::new(10.0, 10.0))],
    }) }
    let hit_clips = [sel("a", first), sel("b", Transform { x: 110.0, ..first })];
    chk! { cases 1 json!({
        "hit": hit_test_clips(&hit_clips, point(&cases[1]["input"]["point"])), "visible": visible_clips(&demo_project(), 1.0).iter().map(|c| c.id.clone()).collect::<Vec<_>>(),
    }) }
    chk! { cases 2 value(&sanitize_transform(&transform_of(
        &cases[2],
        "transform",
    ))) }
    let original = transform_of(&cases[3], "transform");
    chk! { cases 3 json!({
        "translated": value(&translate_transform(&original, 200.0, -40.0)), "nonFinite": value(&translate_transform(&original, f64::NAN, f64::INFINITY)),
        "clamped": value(&clamp_transform_to_canvas(&original, canvas, 0.2)), "clampedFar": value(&clamp_transform_to_canvas(&Transform { x: 5000.0, y: 5000.0, ..original }, canvas, 0.2)), "clampBounds": value(&clamp_bounds_to_canvas(Rect::new(-500.0, -500.0, 100.0, 100.0), canvas, 0.2)),
    }) }
    let original = transform_of(&cases[4], "transform");
    let snapped = resize_transform_snapped(
        &original,
        ResizeHandle::Se,
        Point::new(78.0, 60.0),
        ResizeOptions::default(),
        Some(&snap_opts(canvas, Vec::new(), None)),
    );
    chk! { cases 4 json!({
        "se": value(&resize_transform(&original, ResizeHandle::Se, Point::new(80.0, 60.0), ResizeOptions::default())), "nw": value(&resize_transform(&original, ResizeHandle::Nw, Point::new(20.0, 10.0), ResizeOptions::default())), "eAspect": value(&resize_transform(&original, ResizeHandle::E, Point::new(80.0, 0.0), ResizeOptions { keep_aspect: true, ..Default::default() })),
        "seCentre": value(&resize_transform(&original, ResizeHandle::Se, Point::new(80.0, 60.0), ResizeOptions { from_center: true, ..Default::default() })), "snapped": {"transform": value(&snapped.transform), "guides": value(&snapped.guides)},
    }) }
    let original = transform_of(&cases[5], "transform");
    let (start, current) = (
        point(&cases[5]["input"]["start"]),
        point(&cases[5]["input"]["current"]),
    );
    chk! { cases 5 json!({
        "pointerAngle": pointer_angle(Point::new(0.0, 0.0), Point::new(0.0, 10.0)), "rotate": value(&rotate_transform(&original, start, current, RotateOptions::default())), "snap": value(&rotate_transform(&original, start, current, RotateOptions { snap: true, snap_step: None })),
    }) }
    chk! { cases 6 json!({
        "contentRect": value(&content_rect(canvas, 50.0)), "snapBounds": value(&snap_bounds(Rect::new(4.0, 6.0, 200.0, 100.0), &snap_opts(canvas, vec![Rect::new(500.0, 400.0, 200.0, 100.0)], Some(content_rect(canvas, 50.0))))),
    }) }
    let marquee = &cases[7];
    let clips = [
        sel("a", transform_of(marquee, "transform")),
        sel("b", transform_of(marquee, "second")),
    ];
    let selection = marquee_selection(&clips, rect(&marquee["input"]["marquee"]));
    chk! { cases 7 json!({
        "intersects": polygons_intersect(&clip_corners(&transform_of(marquee, "transform")), &rect_corners(Rect::new(0.0, 0.0, 200.0, 200.0))), "selection": selection, "empty": marquee_selection(&[sel("a", transform_of(marquee, "transform"))], Rect::new(0.0, 0.0, 0.0, 0.0)),
    }) }
    let camera = Camera {
        scale: 2.0,
        center_x: 960.0,
        center_y: 540.0,
        velocity_x: 0.0,
        velocity_y: 0.0,
        velocity_scale: 0.0,
    };
    chk! { cases 8 json!({
        "previewCamera": value(&preview_camera(&demo_project(), 3.0)), "projectPoint": value(&project_point_to_camera(Point::new(100.0, 50.0), &camera, canvas)), "cameraPoint": value(&camera_point_to_project(Point::new(100.0, 50.0), &camera, canvas)), "cameraRect": value(&camera_rect(Rect::new(100.0, 50.0, 200.0, 100.0), &camera, canvas)),
    }) }
    let zoom: ZoomSegment = de(&cases[9]["input"]["zoom"]);
    chk! { cases 9 json!({
        "active": active_zoom(std::slice::from_ref(&zoom), 3.0), "inactive": active_zoom(std::slice::from_ref(&zoom), 1.0), "area": value(&zoomed_area(&zoom, canvas)), "focus": value(&clamp_zoom_focus(Point::new(0.0, 1.0), 2.0, canvas)),
        "focusLegacy": value(&clamp_zoom_focus_with_overscan(Point::new(0.0, 1.0), 2.0, canvas, 0.0)),
        "setFocus": value(&set_zoom_focus(&zoom, Point::new(0.1, 0.9), canvas)), "setScale": value(&set_zoom_scale(&zoom, 4.0, canvas)), "wheel": [zoom_scale_from_wheel(2.0, -100.0), zoom_scale_from_wheel(2.0, 100.0), zoom_scale_from_wheel(4.0, -1000.0)],
    }) }
    let original = transform_of(&cases[10], "transform");
    chk! { cases 10 json!({
        "preset": value(&bubble_preset(canvas, Size::new(360.0, 360.0), BubbleCorner::Ne, 48.0)), "place": value(&place_bubble(&original, canvas, BubbleCorner::Sw, 48.0)), "resize": value(&resize_bubble(&original, 0.8)),
    }) }
    let cases = fixture("preview-viewport");
    let sz = Size::new;
    chk! { cases 0 json!([
        value(&fit_project(1920.0, 1080.0, 1000.0, 700.0, 0.0)),
        value(&fit_project(1920.0, 1080.0, 10.0, 10.0, 32.0)),
    ]) }
    let a = (sz(1920.0, 1080.0), sz(1000.0, 700.0));
    chk! { cases 1 json!([
        value(&fit_viewport(a.0, a.1, 0.0, None)),
        value(&fit_viewport(a.0, a.1, 12.0, Some(Rect::new(200.0, 100.0, 800.0, 600.0)))),
        value(&fit_viewport(sz(f64::NAN, 0.0), sz(0.0, 0.0), f64::NAN, None)),
    ]) }
    let content = rect(&cases[2]["input"]["content"]);
    chk! { cases 2 value(&fit_viewport(a.0, a.1, 0.0, Some(content))) }
    let mut out = ezdit_core::Viewport::default();
    let wide = Rect::new(-100.0, -100.0, 2120.0, 1280.0);
    write_fit_viewport(&mut out, 1920.0, 1080.0, 800.0, 600.0, 24.0, Some(wide));
    chk! { cases 3 value(&out) }
    let values: Vec<Rect> = cases[4]["input"][0]
        .as_array()
        .map(|i| i.iter().map(rect).collect())
        .unwrap_or_default();
    let invalid: Vec<Rect> = cases[4]["input"][2]
        .as_array()
        .map(|i| {
            i.iter()
                .map(|v| Rect::new(num(v, "x"), num(v, "y"), num(v, "width"), num(v, "height")))
                .collect()
        })
        .unwrap_or_default();
    chk! { cases 4 json!([
        largest_rect(&values), largest_rect(&[]), largest_rect(&invalid),
    ]) }
    let viewport = ezdit_core::Viewport::new(10.0, 20.0, 0.5);
    chk! { cases 5 json!({
        "worldToViewport": value(&world_to_viewport(viewport, 100.0, 200.0)), "viewportToWorld": value(&viewport_to_world(viewport, 60.0, 120.0)),
    }) }
    let cases = fixture("timeline-pendingOps");
    let demo = demo_project();
    let extras = TrackExtras {
        solo: Some(true),
        hidden: Some(true),
        volume: Some(0.4),
    };
    let with_extras = set_track_extras(&demo, &TrackId::from("track-screen"), extras);
    let read = with_extras
        .tracks
        .iter()
        .find(|t| t.id == TrackId::from("track-screen"))
        .map(read_track_extras);
    chk! { cases 0 json!({"project": value(&with_extras), "read": read}) }
    let moves: Vec<ClipMove> = de(&cases[1]["input"]["moves"]);
    chk! { cases 1 value(&move_clips(&demo, &moves)) }
    let ids: Vec<ClipId> = de(&cases[2]["input"]["clipIds"]);
    chk! { cases 2 value(&remove_clips(&demo, &ids)) }
    chk! { cases 3 value(&remove_track(&demo, &TrackId::from("track-webcam"))) }
    chk! { cases 4 value(&move_track(&demo, &TrackId::from("track-system"), -1)) }
    let ids: Vec<ClipId> = de(&cases[5]["input"]["clipIds"]);
    chk! { cases 5 json!({
        "splittable": splittable_clips_at_time(&demo, &ids, 10.0), "project": value(&split_clips_at_time(&demo, &ids, 10.0)),
    }) }
    let ids: Vec<ClipId> = de(&cases[6]["input"]["clipIds"]);
    chk! { cases 6 value(&ripple_delete_many(&two_clips(), &ids)) }
    let created = create_zoom_segment(ZoomId::from("zoom-1"), 2.0, 2.5);
    let with_zoom = add_zoom(&demo, created.clone());
    let moved = move_zoom(&with_zoom, &ZoomId::from("zoom-1"), 3.0);
    let trimmed = update_zoom(
        &with_zoom,
        &ZoomId::from("zoom-1"),
        &ZoomPatch {
            scale: Some(2.4),
            focus: Some(ZoomFocusPatch {
                mode: Some(ezdit_model::ZoomFocusMode::Fixed),
                x: Some(0.25),
                y: Some(0.75),
            }),
            ..ZoomPatch::default()
        },
    );
    chk! { cases 7 json!({
        "created": value(&created), "added": value(&with_zoom), "moved": value(&moved), "trimmed": value(&trimmed), "read": value(&read_zooms(&with_zoom)), "removed": value(&remove_zoom(&with_zoom, &ZoomId::from("zoom-1"))),
    }) }
    let caption = create_caption(CaptionId::from("cap-1"), 1.0, 2.5, "Hello world");
    let with_caption = add_caption(&demo, caption.clone());
    let cap_s: Caption = serde_json::from_value(
        json!({"id": "cap-s", "start": 0.0, "end": 4.0, "text": "Hello world", "words": []}),
    )
    .expect("caption");
    let split_result = split_caption(
        &add_caption(&two_clips(), cap_s),
        &CaptionId::from("cap-s"),
        2.0,
    );
    chk! { cases 8 json!({
        "created": value(&caption), "added": value(&with_caption), "edited": value(&update_caption_text(&with_caption, &CaptionId::from("cap-1"), "Hello brave world")), "moved": value(&move_caption(&with_caption, &CaptionId::from("cap-1"), 2.0)), "split": value(&split_result), "removed": value(&remove_caption(&with_caption, &CaptionId::from("cap-1"))),
    }) }
    chk! { cases 9 value(&merge_caption(&caption_project(), &CaptionId::from("cap-a"), None)) }
    let cases = fixture("timeline-timecode");
    let run = |i: usize, f: &dyn Fn(&Value) -> String| {
        let actual: Vec<Value> = cases[i]["input"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|v| Value::String(f(v)))
            .collect();
        chk_all(
            Value::Array(actual),
            &cases,
            i,
            cases[i]["name"].as_str().unwrap_or(""),
        );
    };
    run(0, &|v| {
        format_timecode(v[0].as_f64().unwrap_or(f64::NAN), v[1].as_f64())
    });
    run(1, &|v| {
        let secs = v.get(1).and_then(Value::as_u64).unwrap_or(0) as u32;
        format_ruler_time(v[0].as_f64().unwrap_or(0.0), secs)
    });
    run(2, &|v| format_duration(v.as_f64().unwrap_or(0.0)));
    let cases = fixture("app-media-placement");
    let canvas = ezdit_model::Canvas::default();
    chk! { cases 0 json!({
        "clipKind": [
            clip_kind_for_asset(&asset("a", ezdit_model::MediaKind::Video, None)),
            clip_kind_for_asset(&asset("a", ezdit_model::MediaKind::Image, None)),
            clip_kind_for_asset(&asset("a", ezdit_model::MediaKind::Audio, None)),
            clip_kind_for_asset(&asset("a", ezdit_model::MediaKind::Video, Some(ClipKind::Webcam))),
        ],
        "duration": [
            duration_for_asset(&asset("a", ezdit_model::MediaKind::Image, None)),
            duration_for_asset(&asset("a", ezdit_model::MediaKind::Audio, None)),
            duration_for_asset(&PlacementAsset { duration: Some(42.0), ..asset("a", ezdit_model::MediaKind::Video, None) }),
        ],
        "constants": {"IMAGE_CLIP_DURATION": IMAGE_CLIP_DURATION, "AUDIO_CLIP_DURATION": AUDIO_CLIP_DURATION}, "transforms": {
            "video": value(&default_transform(ClipKind::Video, &canvas, Some((1920, 1080)))), "webcam": value(&default_transform(ClipKind::Webcam, &canvas, Some((1280, 720)))), "audio": value(&default_transform(ClipKind::Audio, &canvas, None)),
        },
    }) }
    let empty = Project {
        tracks: Vec::new(),
        ..demo_project()
    };
    let va = asset("media-screen", ezdit_model::MediaKind::Video, None);
    let video = insert_media_asset(&empty, &va, &opts(4.0, None));
    let aa = asset("media-mic", ezdit_model::MediaKind::Audio, None);
    let audio = insert_media_asset(&empty, &aa, &opts(0.0, None));
    chk! { cases 1 json!({"placed": video.as_ref().map(|p| json!({
    "trackId": p.track_id, "clipId": p.clip_id, "clip": p.project.find_clip(&p.clip_id), "summary": summary(&p.project)}))}) }
    chk! { cases 2 json!({
        "trackId": audio.as_ref().map(|p| p.track_id.clone()), "clipId": audio.as_ref().map(|p| p.clip_id.clone()), "clip": audio.as_ref().and_then(|p| p.project.find_clip(&p.clip_id)), "summary": audio.as_ref().map(|p| summary(&p.project)),
    }) }
    let demo = demo_project();
    let ma = asset("media-audio", ezdit_model::MediaKind::Audio, None);
    let requested = insert_media_asset(&demo, &ma, &opts(60.0, Some("track-mic")));
    let wrong = insert_media_asset(&demo, &ma, &opts(60.0, Some("track-screen")));
    chk! { cases 3 json!({
        "requested": requested.as_ref().map(|p| json!({"trackId": p.track_id, "clipId": p.clip_id, "summary": summary(&p.project)})), "wrong": wrong.as_ref().map(|p| json!({"trackId": p.track_id, "clipId": p.clip_id})),
    }) }
    let takes = [
        asset(
            "take-screen",
            ezdit_model::MediaKind::Video,
            Some(ClipKind::Screen),
        ),
        asset(
            "take-webcam",
            ezdit_model::MediaKind::Video,
            Some(ClipKind::Webcam),
        ),
    ];
    let pair = insert_media_assets(&empty, &takes, &opts(0.0, None));
    let media: Vec<Option<AssetId>> = pair
        .project
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| c.media_id.clone()))
        .collect();
    chk! { cases 4 json!({
        "summary": summary(&pair.project), "media": media, "find": find_clip_id_for_media(&pair.project, &AssetId::from("take-webcam")),
    }) }
    let kid = ezdit_core::KeystrokeId::from("key-1");
    let block = ezdit_editor::keys_lane::create_keystroke_block(
        kid.clone(),
        2.0,
        "Enter",
        KeystrokeKind::Key,
    );
    let with_block = ezdit_editor::keys_lane::add_keystroke_block(&demo_project(), block.clone());
    assert_eq!(
        with_block.keystrokes.as_deref().unwrap_or_default().len(),
        1
    );
    let moved = ezdit_editor::keys_lane::move_keystroke_block(&with_block, &kid, 3.0);
    assert_eq!(
        moved.keystrokes.as_deref().unwrap_or_default()[0].start,
        3.0
    );
    assert!(block.modifiers == KeyModifiers::default());
}
