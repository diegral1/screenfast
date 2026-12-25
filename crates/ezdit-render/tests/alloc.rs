//! Counting-allocator guard: steady-state overlay planning must not allocate for 300 frames.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use ezdit_model::{BlurBlock, Caption, KeystrokeChip};
use ezdit_render::blur_pass::BlurDraw;
use ezdit_render::cursor_pass::CursorDrawInput;
use ezdit_render::post::PostParams;
use ezdit_scene::blur::BlurContext;
use ezdit_scene::math::{MotionBlurSample, write_motion_blur_sample};
use ezdit_scene::{BlurSample, RenderCursor, Scene, SceneLayer, write_blur_sample};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
struct CountingAllocator;
// SAFETY: delegates every allocation to the system allocator and only increments a counter.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: `layout` comes straight from the allocator contract.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: `pointer` was allocated by `System` with the same layout.
        unsafe { System.dealloc(pointer, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;
fn scene() -> Scene {
    Scene {
        width: 1920,
        height: 1080,
        time: 1.0,
        motion_blur: 0.6,
        cursor_enabled: true,
        camera: serde_json::from_value(serde_json::json!({"scale": 1.4, "centerX": 900.0, "centerY": 500.0, "velocityX": 120.0, "velocityY": -80.0, "velocityScale": 0.1})).expect("camera"),
        spotlight: serde_json::from_value(serde_json::json!({"enabled": true, "centerX": 800.0, "centerY": 450.0, "radius": 300.0, "feather": 90.0, "dim": 0.5})).expect("spotlight"),
        ..Scene::default()
    }
}
fn caption() -> Caption {
    serde_json::from_value(serde_json::json!({"id": "c1", "start": 0.0, "end": 5.0, "text": "steady state", "words": [{"text": "steady", "start": 0.0, "end": 1.0}, {"text": "state", "start": 1.0, "end": 2.0}]})).expect("caption fixture")
}
fn chip() -> KeystrokeChip {
    serde_json::from_value(serde_json::json!({"id": "k1", "start": 0.0, "end": 5.0, "text": "Cmd+P", "kind": "shortcut", "keys": ["Cmd", "P"], "keyCount": 2})).expect("chip fixture")
}
fn blur_block() -> BlurBlock {
    serde_json::from_value(serde_json::json!({"id": "b1", "start": 0.0, "duration": 5.0, "x": 0.4, "y": 0.5, "width": 0.3, "height": 0.2, "rotation": 4.0, "strength": 1.0, "feather": 0.1, "radius": 0.2, "follow": "fixed"})).expect("blur fixture")
}
#[test]
fn overlay_planning_does_not_allocate_over_300_frames() {
    let scene = scene();
    let caption = caption();
    let chip = chip();
    let block = blur_block();
    let cursor: RenderCursor = serde_json::from_value(serde_json::json!({"x": 0.4, "y": 0.45, "clipId": null, "force": false, "visible": true, "opacity": 1.0, "style": "precise", "shape": "arrow", "size": 1.0, "blurActive": true, "blurAngle": 0.4, "blurStrength": 0.8, "blurLength": 0.4, "rippleActive": true, "rippleX": 0.4, "rippleY": 0.45, "rippleProgress": 0.5, "rippleOpacity": 0.7})).expect("cursor");
    let viewport = ezdit_core::Viewport {
        offset_x: 0.0,
        offset_y: 0.0,
        scale: 1.0,
    };
    let mut input = CursorDrawInput::default();
    let mut params = PostParams::default();
    let mut sample = MotionBlurSample::default();
    let mut blur = BlurSample::default();
    let mut draw = BlurDraw::default();
    let mut context = BlurContext {
        width: 1920.0,
        height: 1080.0,
        cursor: Some(ezdit_core::Point::new(0.4, 0.45)),
        zoom_focus: Some(ezdit_core::Point::new(0.47, 0.46)),
    };
    let mut step = |time: f64| {
        input.write(&scene, viewport, &cursor, 1920, 1080);
        write_motion_blur_sample(
            &mut sample,
            &scene.camera,
            1.0 / 60.0,
            1.0,
            1.0,
            1920.0,
            1080.0,
            scene.motion_blur,
        );
        params.write_motion_blur(&sample, 1920, 1080);
        params.write_spotlight(&scene.spotlight, 0.0, 0.0, 1.0);
        context.cursor = Some(ezdit_core::Point::new(0.4, 0.45));
        write_blur_sample(&mut blur, &block, time, &context);
        draw.write(&blur, 0.0, 0.0, 1.0, 1920, 1080);
        let _ = ezdit_render::caption_pass::caption_fingerprint(&caption, 1);
        let _ = ezdit_render::keystroke_pass::chip_fingerprint(&chip);
    };
    step(1.0);
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    for frame in 0..300 {
        step(1.0 + f64::from(frame) * 0.001);
    }
    let allocated = ALLOCATIONS.load(Ordering::Relaxed) - before;
    assert_eq!(
        allocated, 0,
        "overlay planning allocated {allocated} times over 300 frames"
    );
    let caption_json: Caption = serde_json::from_str(
        r#"{"id":"caption-1","start":0.0,"end":6.0,"text":"Ship the demo without leaving the editor","words":[{"text":"Ship","start":0.0,"end":0.4},{"text":"the","start":0.4,"end":0.6},{"text":"demo","start":0.6,"end":1.0}],"style":{"size":44.0,"highlightWord":true}}"#,
    )
    .expect("caption fixture");
    let chip_json: KeystrokeChip = serde_json::from_str(
        r#"{"id":"key-1","start":0.0,"end":2.0,"text":"Cmd + Shift + 5","kind":"shortcut","keys":["Cmd","Shift","5"]}"#,
    )
    .expect("chip fixture");
    let block_json: BlurBlock = serde_json::from_str(
        r#"{"id":"blur-1","start":0.0,"duration":4.0,"x":0.2,"y":0.3,"width":0.4,"height":0.25,"strength":0.8,"feather":12.0,"follow":"cursor"}"#,
    )
    .expect("blur fixture");
    let scene2 = Scene {
        layers: vec![SceneLayer::default()],
        layer_count: 1,
        motion_blur: 0.5,
        camera: ezdit_scene::Camera::identity(),
        ..scene
    };
    let viewport2 = ezdit_core::Viewport {
        offset_x: 0.0,
        offset_y: 0.0,
        scale: 0.5,
    };
    let mut cursor2: RenderCursor = serde_json::from_value(serde_json::json!({"x": 960.0, "y": 540.0, "clipId": null, "force": false, "visible": true, "opacity": 1.0, "style": "precise", "shape": "arrow", "size": 1.0, "blurActive": true, "blurAngle": 0.0, "blurStrength": 0.0, "blurLength": 0.2, "rippleActive": true, "rippleX": 0.0, "rippleY": 0.0, "rippleProgress": 0.0, "rippleOpacity": 0.0, "blurActive": true, "blurLength": 0.2, "rippleActive": true})).expect("cursor");
    let context2 = BlurContext {
        width: 1920.0,
        height: 1080.0,
        cursor: None,
        zoom_focus: Some(ezdit_core::Point::new(0.5, 0.5)),
    };
    let mut input2 = CursorDrawInput::default();
    let mut blur2 = BlurSample::default();
    let mut motion2 = MotionBlurSample::default();
    let mut step2 = |step: u32| {
        let time = f64::from(step) / 60.0;
        cursor2.x = 900.0 + f64::from(step);
        input2.write(&scene2, viewport2, &cursor2, 1920, 1080);
        std::hint::black_box(ezdit_render::caption_pass::caption_fingerprint(
            &caption_json,
            (step % 4) as i32,
        ));
        std::hint::black_box(ezdit_render::keystroke_pass::chip_fingerprint(&chip_json));
        write_blur_sample(&mut blur2, &block_json, time, &context2);
        write_motion_blur_sample(
            &mut motion2,
            &scene2.camera,
            1.0 / 60.0,
            viewport2.scale,
            viewport2.scale,
            1920.0,
            1080.0,
            scene2.motion_blur,
        );
    };
    for step in 0..30 {
        step2(step);
    }
    let before2 = ALLOCATIONS.load(Ordering::Relaxed);
    for step in 0..300 {
        step2(step);
    }
    let allocated2 = ALLOCATIONS.load(Ordering::Relaxed) - before2;
    assert_eq!(
        allocated2, 0,
        "JSON-fixture frame inputs allocated {allocated2} times over 300 frames"
    );
}
