#![allow(clippy::panic, clippy::unwrap_used, clippy::expect_used)]
//! Golden fixtures from the TypeScript reference (`fixtures/golden/*.json`, tolerance 1e-6).
use ezdit_core::Point;
use ezdit_model::{Clip, ClipKeyframes, DeviceFrameKind, Easing, Keyframe, MaskShape, Project};
use ezdit_scene::blur::{
    BlurBlockInit, BlurContext, BlurSample, DEFAULT_BLUR_RADIUS, create_blur_block,
    normalize_blur_block, resolve_blur_follow, sample_blur_at, smooth_follow_point,
    write_blur_bounds, write_blur_sample,
};
use ezdit_scene::captions::{
    CaptionLayoutOptions, active_word_index, caption_at, caption_block_font, caption_fade_alpha,
    captions_at, captions_opacity_at, layout_caption_blocks, layout_caption_lines,
    resolve_caption_style,
};
use ezdit_scene::keystrokes::{
    DEFAULT_KEYSTROKE_OPACITY, DEFAULT_KEYSTROKE_THEME, KEYSTROKE_FONT_STACK,
    KEYSTROKE_REFERENCE_WIDTH, KeystrokeLayoutOptions, active_keystrokes, display_keystroke_text,
    keystroke_font, keystrokes_opacity_at, layout_keystroke_chips, resolve_keystroke_style,
};
use ezdit_scene::layout::{
    MaskResolution, clip_alpha_at, clip_blackout_at, crossfade_duration, crossfade_window,
    device_frame_index, fit_cover_uv, frame_pad_for, mask_kind_index, padding_scale,
    select_camera_clip, write_mask_resolution, write_spotlight,
};
use ezdit_scene::math::MotionBlurSample;
use ezdit_scene::math::{
    Interpolation, camera_from_keyframes, ease_in_out, evaluate_keyframes, log_lerp,
    motion_blur_sample, smoothstep, write_camera, write_motion_blur_sample,
};
use ezdit_scene::{
    BuildSceneOptions, Camera, ClipPlacement, Scene, ZoomSpotlightSample, build_scene,
    write_clip_placement,
};
use serde_json::{Value, json};
use std::path::PathBuf;
fn fixture(name: &str) -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/golden")
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {name}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}
fn case<'a>(fixture: &'a [Value], name: &str) -> &'a Value {
    fixture
        .iter()
        .find(|e| e.get("name").and_then(Value::as_str) == Some(name))
        .unwrap_or_else(|| panic!("missing case {name}"))
        .get("output")
        .unwrap_or_else(|| panic!("case {name} has no output"))
}
fn assert_close(path: &str, expected: &Value, actual: &Value) {
    match (expected, actual) {
        (Value::Number(l), Value::Number(r)) => assert!(
            (l.as_f64().unwrap_or(f64::NAN) - r.as_f64().unwrap_or(f64::NAN)).abs() <= 1e-6,
            "{path}: expected {l}, got {r}"
        ),
        (Value::String(l), Value::String(r)) => assert_eq!(l, r, "{path}: string mismatch"),
        (Value::Bool(l), Value::Bool(r)) => assert_eq!(l, r, "{path}: bool mismatch"),
        (Value::Null, Value::Null) => {}
        (Value::Array(l), Value::Array(r)) => {
            assert_eq!(l.len(), r.len(), "{path}: length mismatch");
            for (i, (l, r)) in l.iter().zip(r).enumerate() {
                assert_close(&format!("{path}[{i}]"), l, r);
            }
        }
        (Value::Object(l), Value::Object(r)) => {
            let keys: std::collections::BTreeSet<_> = l.keys().chain(r.keys()).collect();
            assert_eq!(keys.len(), l.len(), "{path}: key mismatch");
            assert_eq!(keys.len(), r.len(), "{path}: key mismatch");
            for key in keys {
                assert_close(&format!("{path}.{key}"), &l[key], &r[key]);
            }
        }
        _ => panic!("{path}: shape mismatch: expected {expected}, got {actual}"),
    }
}
fn check(name: &str, case_name: &str, actual: &Value) {
    let fixture = fixture(name);
    assert_close(
        &format!("{name}/{case_name}"),
        case(&fixture, case_name),
        actual,
    );
}
macro_rules! chk {
    ($f:literal $c:literal $v:expr) => {
        check($f, $c, $v)
    };
    ($f:literal $c:ident $v:expr) => {
        check($f, $c, $v)
    };
}
fn to_value<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("serialise golden value")
}
fn demo_project() -> Project {
    serde_json::from_str(r##"{"id":"demo","name":"Demo — Ship faster","createdAt":"2026-01-01T00:00:00.000Z","updatedAt":"2026-01-01T00:00:00.000Z","canvas":{"width":1920,"height":1080,"fps":60},"background":{"type":"gradient","from":"#151513","to":"#10100f","angle":135,"blur":0,"padding":0},"zooms":[],"tracks":[{"id":"track-webcam","kind":"video","name":"Webcam","clips":[{"id":"clip-webcam","name":"Webcam","kind":"webcam","start":0,"duration":27,"fadeIn":0.15,"fadeOut":0.15,"transform":{"x":1512,"y":672,"width":360,"height":360,"scale":1,"rotation":0,"opacity":1,"radius":18},"mask":{"shape":"circle","feather":2,"borderWidth":3,"borderColor":"#ffffff"},"shadow":{"opacity":0.45}}]},{"id":"track-screen","kind":"video","name":"Screen","clips":[{"id":"clip-screen","name":"Screen recording","kind":"screen","start":0,"duration":27,"fadeIn":0.15,"fadeOut":0.15,"effects":{"cursor":true},"transform":{"x":0,"y":0,"width":1920,"height":1080,"scale":1,"rotation":0,"opacity":1,"radius":0}}]},{"id":"track-mic","kind":"audio","name":"Microphone","clips":[{"id":"clip-mic","name":"Narration","kind":"audio","start":0,"duration":27,"fadeIn":0.15,"fadeOut":0.15,"transform":{"x":0,"y":0,"width":0,"height":0,"scale":1,"rotation":0,"opacity":1,"radius":18}}]},{"id":"track-system","kind":"audio","name":"System audio","clips":[]}]}"##).expect("demo project")
}
fn kf(time: f64, value: f64) -> Keyframe {
    serde_json::from_value(json!({"time": time, "value": value})).expect("keyframe")
}
fn camera_keys() -> ClipKeyframes {
    serde_json::from_value(json!({"scale": [kf(0.0, 1.0), kf(1.0, 2.0)], "x": [kf(0.0, 0.0), kf(1.0, 100.0)], "y": [kf(0.0, 100.0), kf(1.0, 200.0)]})).expect("camera keys")
}
fn fill_screen_clip(id: &str, start: f64, duration: f64, crossfade: Option<f64>) -> Clip {
    let mut clip = demo_project().tracks[1].clips[0].clone();
    clip.id = id.into();
    clip.name = id.into();
    clip.start = start;
    clip.duration = duration;
    clip.crossfade = crossfade;
    clip.effects = ezdit_model::ClipEffects::default();
    (clip.fade_in, clip.fade_out) = (0.0, 0.0);
    clip
}
fn measure(text: &str, style: &ezdit_scene::ResolvedCaptionStyle) -> f64 {
    text.chars().count() as f64 * style.size * 0.5
}
fn base_caption() -> ezdit_model::Caption {
    serde_json::from_value(json!({
        "id": "caption-1", "start": 1.0, "end": 4.0, "text": "Hello world again", "words": [
            {"text": "Hello", "start": 1.0, "end": 1.4},
            {"text": "world", "start": 1.4, "end": 1.8},
            {"text": "again", "start": 1.8, "end": 2.2},
        ]
    }))
    .expect("caption")
}
fn captions() -> Vec<ezdit_model::Caption> {
    let base = base_caption();
    let mut a = base.clone();
    a.id = "a".into();
    a.start = 1.0;
    a.end = 2.0;
    let mut b = base.clone();
    b.id = "b".into();
    b.start = 2.0;
    b.end = 3.0;
    let mut c = base;
    c.id = "c".into();
    c.start = 2.5;
    c.end = 4.0;
    vec![a, b, c]
}
fn chip(id: &str, start: f64, end: f64, text: &str) -> ezdit_model::KeystrokeChip {
    serde_json::from_value(json!({"id": id, "start": start, "end": end, "text": text, "kind": "shortcut", "keys": [text], "keyCount": 1})).expect("chip")
}
fn chips() -> Vec<ezdit_model::KeystrokeChip> {
    vec![
        chip("a", 1.0, 2.0, "Ctrl+P"),
        chip("b", 2.0, 3.5, "hello"),
        chip("c", 3.0, 4.0, "Enter"),
        chip("d", 4.0, 5.0, "⌘⇧P"),
    ]
}
fn ks_style(position: ezdit_model::KeystrokePosition) -> ezdit_model::KeystrokeOverlayStyle {
    serde_json::from_value(json!({"enabled": true, "position": position, "size": 30.0, "opacity": 0.92, "margin": null})).expect("keystroke style")
}
fn measure_for(font_size: f64) -> impl Fn(&str) -> f64 {
    move |text: &str| text.chars().count() as f64 * font_size * 0.62
}
fn chip_summary(layout: &[ezdit_scene::KeystrokeChipLayout<'_>]) -> Value {
    Value::Array(layout.iter().map(|item| json!({ "id": item.block.id.to_string(), "text": item.text, "x": item.x, "y": item.y, "width": item.width, "height": item.height, "fontSize": item.font_size, "paddingX": item.padding_x, "paddingY": item.padding_y, "radius": item.radius })).collect())
}
fn blur_block() -> ezdit_model::BlurBlock {
    create_blur_block(&BlurBlockInit {
        id: Some("blur-1".into()),
        start: Some(1.0),
        duration: Some(4.0),
        x: Some(0.5),
        y: Some(0.5),
        width: Some(0.25),
        height: Some(0.2),
        rotation: Some(0.0),
        strength: Some(1.0),
        feather: Some(0.08),
        radius: Some(DEFAULT_BLUR_RADIUS),
        follow: Some(ezdit_model::BlurFollowMode::Fixed),
        fade: Some(0.0),
    })
}
fn find_layer<'a>(scene: &'a Scene, id: &str) -> Option<&'a ezdit_scene::SceneLayer> {
    scene
        .active_layers()
        .iter()
        .find(|layer| layer.id.as_str() == id)
}
#[test]
fn all_scene_golden_cases() {
    chk! { "render-math" "primitives" &json!({
        "easeInOut": ([0.0, 0.5, 1.0, 1.5].map(ease_in_out)), "smoothstep": smoothstep(0.0, 1.0, 0.25), "logLerp": [log_lerp(1.0, 4.0, 0.5), log_lerp(2.0, 2.0, 0.7)],
    }) }
    let track = [kf(0.0, 1.0), kf(1.0, 3.0), kf(2.0, 5.0)];
    let scaling = [kf(0.0, 1.0), kf(1.0, 9.0)];
    let eased = [
        Keyframe {
            time: 0.0,
            value: 0.0,
            easing: Some(Easing::EaseInOut),
        },
        kf(1.0, 10.0),
    ];
    chk! { "render-math" "evaluateKeyframes" &json!({
        "fallback": evaluate_keyframes(None, 0.5, 7.0, Interpolation::Linear), "clamped": ([-1.0, 9.0].map(|time| evaluate_keyframes(Some(&track), time, 0.0, Interpolation::Linear))),
        "scaling": [evaluate_keyframes(Some(&scaling), 0.5, 1.0, Interpolation::Linear), evaluate_keyframes(Some(&scaling), 0.5, 1.0, Interpolation::Log)], "eased": evaluate_keyframes(Some(&eased), 0.25, 0.0, Interpolation::Linear),
    }) }
    let keys = camera_keys();
    let camera = camera_from_keyframes(Some(&keys), 0.5, 1920.0, 1080.0, None);
    let velocity = camera_from_keyframes(Some(&keys), 0.5, 1920.0, 1080.0, Some(0.25));
    let mut written = Camera::centered(960.0, 540.0);
    write_camera(&mut written, Some(&keys), 0.5, 1920.0, 1080.0, Some(0.25));
    chk! { "render-math" "camera"
        &json!({ "camera": to_value(&camera), "velocity": to_value(&velocity), "written": to_value(&written) })
    }
    chk! { "render-math" "motionBlur" &json!({
        "motionBlurSample": to_value(&motion_blur_sample(&velocity, 1.0 / 60.0, 1.0, 1.0, 1920.0, 1080.0, 1.0)), "still": to_value(&motion_blur_sample(&Camera::centered(960.0, 540.0), 1.0 / 60.0, 1.0, 1.0, 1920.0, 1080.0, 1.0)), "gain": to_value(&motion_blur_sample(&velocity, 1.0 / 60.0, 1.0, 1.0, 1920.0, 1080.0, 0.25)),
    }) }
    let crop: ezdit_model::CropRect =
        serde_json::from_value(json!({"x": 0.0, "y": 0.0, "width": 0.5, "height": 1.0}))
            .expect("crop");
    chk! { "render-layout" "cover" &json!({
        "cover": to_value(&fit_cover_uv(1600.0, 900.0, 900.0, 900.0, None)), "crop": to_value(&fit_cover_uv(1600.0, 900.0, 900.0, 900.0, Some(&crop))), "invalid": to_value(&fit_cover_uv(0.0, 0.0, 100.0, 100.0, None)),
    }) }
    chk! { "render-layout" "paddingAndIds" &json!({
        "padding": [padding_scale(None), padding_scale(Some(50.0)), padding_scale(Some(100.0))], "masks": [mask_kind_index(MaskShape::Rounded), mask_kind_index(MaskShape::Circle), mask_kind_index(MaskShape::Square), mask_kind_index(MaskShape::Rectangle), mask_kind_index(MaskShape::Full)],
        "frames": [device_frame_index(None), device_frame_index(Some(DeviceFrameKind::Macos)), device_frame_index(Some(DeviceFrameKind::Browser)), device_frame_index(Some(DeviceFrameKind::Laptop)), device_frame_index(Some(DeviceFrameKind::Phone))], "framePad": [frame_pad_for(None, 1920.0, 1080.0), frame_pad_for(Some(DeviceFrameKind::Macos), 1920.0, 1080.0)],
    }) }
    let fixture = fixture("render-layout");
    let input = fixture
        .iter()
        .find(|e| e.get("name").and_then(Value::as_str) == Some("crossfades"))
        .and_then(|e| e.get("input"))
        .expect("crossfade input");
    let previous: Clip = serde_json::from_value(input["previous"].clone()).expect("previous clip");
    let next: Clip = serde_json::from_value(input["next"].clone()).expect("next clip");
    let mut track = demo_project().tracks[1].clone();
    track.id = "track-video".into();
    track.name = "track-video".into();
    track.clips = vec![previous.clone(), next.clone()];
    let (explicit_left, explicit_right) = (
        fill_screen_clip("left", 0.0, 4.0, None),
        fill_screen_clip("right", 3.0, 4.0, Some(1.0)),
    );
    let mut explicit = track.clone();
    explicit.clips = vec![explicit_left.clone(), explicit_right.clone()];
    chk! { "render-layout" "crossfades" &json!({
        "duration": crossfade_duration(&previous, &next), "window": to_value(&crossfade_window(&previous, &next)), "alphas": [
            clip_alpha_at(&track, &previous, 1.5), clip_alpha_at(&track, &next, 1.5),
            clip_alpha_at(&track, &previous, 2.0), clip_alpha_at(&track, &next, 2.0),
            clip_alpha_at(&track, &previous, 2.5), clip_alpha_at(&track, &next, 2.5),
            clip_alpha_at(&track, &previous, 1.75), clip_alpha_at(&track, &next, 2.25),
        ],
        "blackout": [
            clip_blackout_at(&track, &previous, 1.9), clip_blackout_at(&track, &previous, 2.0), clip_blackout_at(&track, &previous, 2.1),
            clip_blackout_at(&track, &next, 1.9), clip_blackout_at(&track, &next, 2.0), clip_blackout_at(&track, &next, 2.1),
        ],
        "explicit": {
            "duration": crossfade_duration(&explicit_left, &explicit_right), "alphaLeft": clip_alpha_at(&explicit, &explicit_left, 3.5), "alphaRight": clip_alpha_at(&explicit, &explicit_right, 3.5),
        },
    }) }
    let demo = demo_project();
    let options = BuildSceneOptions::default();
    let scenes: Vec<Scene> = [0.0, 3.0, 14.0, 27.0]
        .into_iter()
        .map(|time| build_scene(&demo, time, &options))
        .collect();
    chk! { "render-layout" "scene" &json!({
        "scenes": (scenes.iter().map(to_value).collect::<Vec<_>>()), "cameraClip": select_camera_clip(&demo, 3.0).map(|clip| clip.id.to_string()),
    }) }
    let mut masked = MaskResolution::default();
    write_mask_resolution(
        &mut masked,
        Some(
            &serde_json::from_value(json!({"shape": "rounded", "radius": 42.0, "feather": 6.0}))
                .expect("mask style"),
        ),
        0.0,
    );
    let mut spotlight_scene = build_scene(&demo, 3.0, &options);
    write_spotlight(
        &mut spotlight_scene.spotlight,
        Some(&ZoomSpotlightSample {
            intensity: 1.0,
            radius: 0.5,
            feather: 0.35,
        }),
        &Camera {
            center_x: 960.0,
            center_y: 540.0,
            ..Camera::identity()
        },
        1920.0,
        1080.0,
        0.4 * 1920.0,
        0.6 * 1080.0,
    );
    chk! { "render-layout" "placement"
        &json!({ "mask": to_value(&masked), "spotlight": to_value(&spotlight_scene.spotlight) })
    }
    let caption = base_caption();
    let captions = captions();
    let at: Vec<Vec<String>> = [0.99, 1.0, 2.0, 2.5, 3.0, 4.0]
        .iter()
        .map(|time| {
            captions_at(&captions, *time)
                .into_iter()
                .map(|c| c.id.to_string())
                .collect()
        })
        .collect();
    chk! { "captions-layout" "activity" &json!({
        "at": at, "one": ([2.0, 4.0].map(|time| caption_at(&captions, time).map(|c| c.id.to_string()))), "words": ([1.1, 1.5, 1.9, 2.1].map(|time| active_word_index(&caption, time))), "fade": ([0.99, 1.0, 1.06, 1.5, 3.94, 4.0].map(|time| caption_fade_alpha(&caption, time, 0.12))), "opacity": ([0.99, 1.06, 2.5].map(|time| captions_opacity_at(&captions, time, 0.12))),
    }) }
    let mut styled = caption.clone();
    styled.style = Some(
        serde_json::from_value(
            json!({"font": "sans", "size": 42.0, "position": "bottom", "highlightWord": false}),
        )
        .expect("style"),
    );
    chk! { "captions-layout" "style" &json!({
        "scaled": ([1920.0, 960.0, 1280.0].map(|width| to_value(&resolve_caption_style(&styled, width, 1.0)))), "defaults": to_value(&resolve_caption_style(&caption, 1920.0, 1.5)),
    }) }
    let resolved = resolve_caption_style(&caption, 1920.0, 1.0);
    let mut hard_break = caption.clone();
    hard_break.text = "one\ntwo three four five six".into();
    chk! { "captions-layout" "lines" &json!({
        "lines": to_value(&layout_caption_lines(&caption, &resolved, 260.0, &measure, 3)), "hardBreak": to_value(&layout_caption_lines(&hard_break, &resolved, 260.0, &measure, 2)),
    }) }
    let options = CaptionLayoutOptions::new(1920.0, 1080.0, &measure);
    let blocks = layout_caption_blocks(&captions, &options);
    let single = layout_caption_blocks(std::slice::from_ref(&caption), &options);
    chk! { "captions-layout" "blocks"
        &json!({ "blocks": to_value(&blocks), "font": caption_block_font(single.first().expect("caption block")) })
    }
    let style = ks_style(ezdit_model::KeystrokePosition::BottomLeft);
    let mut custom = ks_style(ezdit_model::KeystrokePosition::TopRight);
    custom.size = 48.0;
    custom.opacity = 0.5;
    let mut clamped = style.clone();
    clamped.size = 1.0;
    clamped.opacity = 2.0;
    let mut scaled = style.clone();
    scaled.opacity = 0.9;
    let resolved = resolve_keystroke_style(Some(&style), 1920.0);
    chk! { "keystrokes" "style" &json!({
        "defaults": to_value(&resolve_keystroke_style(None, KEYSTROKE_REFERENCE_WIDTH)), "custom": to_value(&resolve_keystroke_style(Some(&custom), 1920.0)), "clamped": to_value(&resolve_keystroke_style(Some(&clamped), 1920.0)), "scaled": to_value(&resolve_keystroke_style(Some(&scaled), 3840.0)),
        "font": keystroke_font(&resolved), "fontStack": KEYSTROKE_FONT_STACK, "theme": to_value(&DEFAULT_KEYSTROKE_THEME), "defaultOpacity": DEFAULT_KEYSTROKE_OPACITY,
    }) }
    chk! { "keystrokes" "display"
        &json!(["⌘K", "⌘⇧P", "Ctrl+P", "hello", "⌘ K", "", "⏎"].map(display_keystroke_text))
    }
    let chips = chips();
    chk! { "keystrokes" "active" &json!([0.99, 1.0, 1.5, 2.0, 3.99, 4.0].map(|time| {
        active_keystrokes(&chips, time)
            .into_iter()
            .map(|b| b.id.to_string())
            .collect::<Vec<_>>()
    })) }
    chk! { "keystrokes" "opacity" &json!(
        [0.99, 1.0, 1.04, 1.08, 1.5, 1.96, 2.0]
            .map(|time| keystrokes_opacity_at(&chips, time, 0.08))
    ) }
    let chips = crate::chips();
    use ezdit_model::KeystrokePosition as KP;
    let check_layout = |position: KP,
                        case: &str,
                        canvas: (f64, f64),
                        measure_size: f64,
                        max_chips: usize,
                        slice: &[ezdit_model::KeystrokeChip]| {
        let resolved = resolve_keystroke_style(Some(&ks_style(position)), canvas.0);
        let measure = measure_for(measure_size);
        let mut options = KeystrokeLayoutOptions::new(canvas.0, canvas.1, &measure);
        options.max_chips = max_chips;
        chk! { "keystrokes-layout" case &chip_summary(&layout_keystroke_chips(slice, &resolved, &options)) }
    };
    check_layout(
        KP::BottomLeft,
        "bottom-left",
        (1920.0, 1080.0),
        30.0,
        3,
        &chips,
    );
    check_layout(KP::TopRight, "top-right", (1920.0, 1080.0), 30.0, 2, &chips);
    check_layout(
        KP::BottomCenter,
        "bottom-center-scaled",
        (960.0, 540.0),
        15.0,
        3,
        &chips[..2],
    );
    let long = [chip(
        "long",
        1.0,
        2.0,
        "this is a very long keystroke label that must be truncated",
    )];
    check_layout(KP::BottomLeft, "truncated", (640.0, 360.0), 10.0, 3, &long);
    chk! { "effects-blur" "create" &json!({
        "defaults": to_value(&create_blur_block(&BlurBlockInit { id: Some("demo".into()), ..BlurBlockInit::default() })),
        "clamped": to_value(&create_blur_block(&BlurBlockInit { id: Some("clamped".into()), start: Some(-4.0), duration: Some(-1.0), x: Some(-1.0), y: Some(2.0), width: Some(0.0), height: Some(99.0), strength: Some(4.0), feather: Some(2.0), radius: Some(-3.0), fade: Some(5.0), ..BlurBlockInit::default() })),
    }) }
    let mut normalize = BlurBlockInit::from_block(&blur_block());
    normalize.x = Some(4.0);
    normalize.width = Some(-2.0);
    chk! { "effects-blur" "normalize"
        &to_value(&normalize_blur_block(&create_blur_block(&normalize)))
    }
    let block = blur_block();
    let mut faded_init = BlurBlockInit::from_block(&block);
    faded_init.start = Some(2.0);
    faded_init.duration = Some(4.0);
    faded_init.fade = Some(0.4);
    let faded = create_blur_block(&faded_init);
    chk! { "effects-blur" "weight" &json!({
        "noFade": ([0.999, 1.0, 4.9, 5.0].map(|time| ezdit_scene::blur::blur_weight_at(&block, time))), "fade": ([2.0, 2.2, 2.4, 2.6, 4.8].map(|time| ezdit_scene::blur::blur_weight_at(&faded, time))),
    }) }
    let context = BlurContext {
        width: 1920.0,
        height: 1080.0,
        cursor: Some(Point::new(0.2, 0.3)),
        zoom_focus: Some(Point::new(0.6, 0.4)),
    };
    let mut cursor_block = block.clone();
    cursor_block.follow = ezdit_model::BlurFollowMode::Cursor;
    let mut zoom_block = block.clone();
    zoom_block.follow = ezdit_model::BlurFollowMode::Zoom;
    let smooth = smooth_follow_point(
        &|time, out| {
            out.x = time * 0.5;
            out.y = time * 0.25;
        },
        0.5,
        ezdit_scene::blur::SmoothFollowOptions::default(),
    );
    chk! { "effects-blur" "follow" &json!({
        "fixed": to_value(&resolve_blur_follow(&block, &context)), "cursor": to_value(&resolve_blur_follow(&cursor_block, &context)), "zoom": to_value(&resolve_blur_follow(&zoom_block, &context)), "smooth": to_value(&smooth),
    }) }
    let mut written = BlurSample::default();
    write_blur_sample(&mut written, &block, 2.0, &context);
    let mut bounds = ezdit_scene::blur::BlurBounds::default();
    write_blur_bounds(
        &mut bounds,
        written.center_x,
        written.center_y,
        written.half_width,
        written.half_height,
        written.rotation,
        8.0,
    );
    chk! { "effects-blur" "sample"
        &json!({ "sample": to_value(&sample_blur_at(&block, 2.0, &context)), "written": to_value(&written), "bounds": to_value(&bounds), })
    }
    let project = demo_project();
    let scene = build_scene(&project, 3.0, &BuildSceneOptions::default());
    let placed = scene.active_layers().first().expect("visible layer");
    let mut placement = ClipPlacement::default();
    assert!(write_clip_placement(&scene, &placed.id, &mut placement));
    let mut expected = ClipPlacement::default();
    ezdit_scene::layout::write_scene_layer_placement(&mut expected, placed);
    assert_eq!(placement, expected);
    let missing = ezdit_core::ClipId::from("missing");
    assert!(!write_clip_placement(&scene, &missing, &mut placement));
    let project = demo_project();
    let plain = build_scene(&project, 3.0, &BuildSceneOptions::default());
    let cam: Camera = serde_json::from_value(json!({"scale": 2.0, "centerX": 640.0, "centerY": 360.0, "velocityX": 0.0, "velocityY": 0.0, "velocityScale": 0.0})).expect("camera");
    let zoom_opts = BuildSceneOptions {
        camera: Some(cam),
        ..BuildSceneOptions::default()
    };
    let zoomed = build_scene(&project, 3.0, &zoom_opts);
    let (screen_before, screen_after) = (
        find_layer(&plain, "clip-screen").expect("screen layer"),
        find_layer(&zoomed, "clip-screen").expect("screen layer"),
    );
    assert!(
        (screen_after.width - screen_before.width * 2.0).abs() < 1e-6
            && (screen_after.height - screen_before.height * 2.0).abs() < 1e-6,
        "screen scales with zoom"
    );
    assert_ne!(
        (screen_after.x, screen_after.y),
        (screen_before.x, screen_before.y),
        "screen pans with the zoom focus"
    );
    let rect = |layer: &ezdit_scene::SceneLayer| {
        (layer.x, layer.y, layer.width, layer.height, layer.radius)
    };
    assert_eq!(
        rect(find_layer(&plain, "clip-webcam").expect("webcam layer")),
        rect(find_layer(&zoomed, "clip-webcam").expect("webcam layer")),
        "webcam bubble is invariant under zoom"
    );
    let camera = camera_from_keyframes(Some(&camera_keys()), 0.5, 1920.0, 1080.0, Some(0.25));
    let mut sample = MotionBlurSample::default();
    write_motion_blur_sample(
        &mut sample,
        &camera,
        1.0 / 60.0,
        1.0,
        1.0,
        1920.0,
        1080.0,
        1.0,
    );
    assert_eq!(
        sample,
        motion_blur_sample(&camera, 1.0 / 60.0, 1.0, 1.0, 1920.0, 1080.0, 1.0)
    );
}
