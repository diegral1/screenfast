//! Reference PNG tests for the overlay and post passes.
//! Run with `UPDATE_RENDER_GOLDEN=1 cargo test -p ezdit-render --test overlay_golden` to refresh
//! the references after an intentional visual change.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
#[path = "common/golden.rs"]
mod golden;
use common::{SolidSource, pattern_pixels, render};
use ezdit_core::{AssetId, ClipId};
use ezdit_model::{BackgroundType, BlurBlock, Caption, KeystrokeChip};
use ezdit_render::{CaptionTheme, Overlays, RenderOptions};
use ezdit_scene::{RenderCursor, Scene, SceneLayer, SceneSpotlight};
use golden::{NoFrames, compare};
fn scene(width: u32, height: u32) -> Scene {
    golden::scene(
        width,
        height,
        0.5,
        "#1b2430",
        ezdit_scene::Camera::centered(f64::from(width), f64::from(height)),
    )
}
fn checker() -> SolidSource {
    SolidSource::rgba(
        pattern_pixels(8, |x, y| {
            let value = if (x + y) % 2 == 0 { 230 } else { 40 };
            [value, 255 - value, 120, 255]
        }),
        8,
        8,
        1,
    )
}
#[test]
fn all_overlay_golden_cases() {
    {
        let mut scene = scene(320, 180);
        scene.cursor_enabled = true;
        let cursor: RenderCursor = serde_json::from_value(serde_json::json!({"x": 0.35, "y": 0.4, "clipId": null, "force": false, "visible": true, "opacity": 1.0, "style": "precise", "shape": "arrow", "size": 3.6, "blurActive": true, "blurAngle": 0.5, "blurStrength": 0.8, "blurLength": 0.5, "rippleActive": true, "rippleX": 0.35, "rippleY": 0.4, "rippleProgress": 0.5, "rippleOpacity": 0.8})).expect("cursor");
        let options = RenderOptions {
            cursor: Some(&cursor),
            ..RenderOptions::default()
        };
        let (width, height, pixels) = render(&scene, &NoFrames, &options);
        compare("overlay_cursor", width, height, &pixels);
    }
    {
        let mut scene = scene(320, 180);
        scene.background.kind = BackgroundType::Gradient;
        scene.background.from = String::from("#0b0f14");
        scene.background.to = String::from("#e0a030");
        scene.spotlight = SceneSpotlight {
            enabled: true,
            center_x: 128.0,
            center_y: 72.0,
            radius: 52.0,
            feather: 22.0,
            dim: 0.65,
        };
        let (width, height, pixels) = render(&scene, &NoFrames, &RenderOptions::default());
        compare("overlay_spotlight", width, height, &pixels);
    }
    {
        let mut scene = scene(960, 540);
        scene.cursor_enabled = false;
        let captions: [Caption; 1] = [serde_json::from_str(
        r#"{"id":"c1","start":0.0,"end":5.0,"text":"Ship it with ezdit","words":[{"text":"Ship","start":0.0,"end":0.4},{"text":"it","start":0.4,"end":0.8},{"text":"with","start":0.8,"end":1.2},{"text":"ezdit","start":1.2,"end":1.6}]}"#,
    )
    .expect("caption")];
        let keystrokes: [KeystrokeChip; 1] = [serde_json::from_str(
        r#"{"id":"k1","start":0.0,"end":5.0,"text":"Cmd+Shift+P","kind":"shortcut","keys":["Cmd","Shift","P"],"keyCount":3}"#,
    )
    .expect("chip")];
        let keystroke_style = ezdit_model::KeystrokeOverlayStyle {
            enabled: true,
            ..ezdit_model::KeystrokeOverlayStyle::default()
        };
        let overlays = Overlays {
            captions: &captions,
            caption_theme: CaptionTheme::default(),
            keystrokes: &keystrokes,
            keystroke_style: Some(&keystroke_style),
            blurs: &[],
            canvas_width: 960.0,
            canvas_height: 540.0,
        };
        let options = RenderOptions {
            overlays: Some(&overlays),
            ..RenderOptions::default()
        };
        let (width, height, pixels) = render(&scene, &NoFrames, &options);
        compare("overlay_text", width, height, &pixels);
    }
    {
        let mut scene = scene(640, 360);
        scene.layers.push(SceneLayer {
            id: ClipId::from("clip"),
            asset_id: AssetId::from("checker"),
            x: 80.0,
            y: 60.0,
            width: 480.0,
            height: 240.0,
            radius: 8.0,
            ..SceneLayer::default()
        });
        scene.layer_count = 1;
        let blurs: [BlurBlock; 1] = [serde_json::from_str(
        r#"{"id":"b1","start":0.0,"duration":5.0,"x":0.5,"y":0.5,"width":0.4,"height":0.3,"rotation":8.0,"strength":1.0,"feather":0.1,"radius":0.2,"follow":"fixed"}"#,
    )
    .expect("blur")];
        let overlays = Overlays {
            blurs: &blurs,
            canvas_width: 640.0,
            canvas_height: 360.0,
            ..Overlays::default()
        };
        let options = RenderOptions {
            overlays: Some(&overlays),
            ..RenderOptions::default()
        };
        let (width, height, pixels) = render(&scene, &checker(), &options);
        compare("overlay_redaction", width, height, &pixels);
    }
    {
        let mut scene = scene(320, 180);
        scene.cursor_enabled = true;
        let cursor: RenderCursor = serde_json::from_value(serde_json::json!({"x": 0.5, "y": 0.5, "clipId": null, "force": false, "visible": true, "opacity": 1.0, "style": "outline", "shape": "arrow", "size": 1.0, "blurActive": false, "blurAngle": 0.0, "blurStrength": 0.0, "blurLength": 0.0, "rippleActive": false, "rippleX": 0.0, "rippleY": 0.0, "rippleProgress": 0.0, "rippleOpacity": 0.0})).expect("cursor");
        let options = RenderOptions {
            cursor: Some(&cursor),
            viewport: Some(ezdit_core::Viewport {
                offset_x: 40.0,
                offset_y: 20.0,
                scale: 0.5,
            }),
            ..RenderOptions::default()
        };
        let (width, height, pixels) = render(&scene, &NoFrames, &options);
        compare("overlay_viewport", width, height, &pixels);
    }
}
