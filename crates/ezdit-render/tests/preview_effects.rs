//! End-to-end preview chain checks: scene build → compositor → readable pixels.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::{SolidSource, pattern_pixels};
use ezdit_model::Project;
use ezdit_render::{CaptionTheme, FrameSource, Overlays, RenderOptions};
use ezdit_scene::{BuildSceneOptions, Scene, SceneBuilder};
const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;
fn checker(cell: u32, key: u64) -> SolidSource {
    SolidSource::rgba(
        pattern_pixels(64, |x, y| {
            let value = if (x / cell + y / cell).is_multiple_of(2) {
                225
            } else {
                35
            };
            [value, 255 - value, 90, 255]
        }),
        64,
        64,
        key,
    )
}
fn project() -> Project {
    serde_json::from_str(
        r##"{ "id": "preview-effects", "name": "Preview effects",
            "canvas": { "width": 640, "height": 360, "fps": 30 }, "background": { "type": "color", "from": "#1b2430", "to": "#1b2430" },
            "captions": [{ "id": "caption-1", "start": 0.0, "end": 10.0, "text": "Preview captions", "words": [{ "text": "Preview", "start": 0.0, "end": 1.0 }, { "text": "captions", "start": 1.0, "end": 2.0 }] }],
            "keystrokeStyle": { "enabled": true, "position": "bottomLeft", "size": 30, "opacity": 0.92 }, "keystrokes": [{ "id": "key-1", "start": 0.0, "end": 10.0, "text": "Cmd + Shift + P", "kind": "shortcut", "keys": ["Cmd", "Shift", "P"] }],
            "blurs": [{ "id": "blur-1", "start": 0.0, "duration": 10.0, "x": 0.28, "y": 0.3, "width": 0.34, "height": 0.3, "strength": 1.0, "feather": 0.08, "follow": "fixed" }], "tracks": [{ "id": "video", "kind": "video", "name": "Screen", "clips": [{ "id": "screen", "kind": "screen", "start": 0.0, "duration": 10.0,
            "transform": { "x": 0.0, "y": 0.0, "width": 640.0, "height": 360.0, "scale": 1.0, "rotation": 0.0, "opacity": 1.0, "radius": 0.0 }, "keyframes": { "scale": [{ "time": 0.0, "value": 1.0 }, { "time": 2.0, "value": 1.6 }] } }] }]
            }"##,
    )
    .expect("the preview effects fixture is valid")
}
fn render_pixels(scene: &Scene, source: &dyn FrameSource, options: &RenderOptions<'_>) -> Vec<u8> {
    common::render(scene, source, options).2
}
fn differing_pixels(left: &[u8], right: &[u8]) -> usize {
    left.as_chunks::<4>()
        .0
        .iter()
        .zip(right.as_chunks::<4>().0)
        .filter(|(a, b)| (0..4).any(|channel| a[channel].abs_diff(b[channel]) > 6))
        .count()
}
fn red_variance(pixels: &[u8]) -> f64 {
    let reds: Vec<f64> = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| f64::from(pixel[0]))
        .collect();
    let mean = reds.iter().sum::<f64>() / reds.len() as f64;
    reds.iter().map(|red| (red - mean).powi(2)).sum::<f64>() / reds.len() as f64
}
#[test]
fn preview_effects_cases() {
    {
        let project = project();
        let source = checker(8, 7);
        let mut builder = SceneBuilder::new(project.canvas.width, project.canvas.height);
        let build = BuildSceneOptions::default();
        let wide = builder.build(&project, 0.0, &build);
        assert!(
            (wide.camera.scale - 1.0).abs() < 1e-3,
            "the wide shot starts at 1x"
        );
        let wide_pixels = render_pixels(wide, &source, &RenderOptions::default());
        let zoomed = builder.build(&project, 2.0, &build);
        assert!(
            zoomed.camera.scale > 1.2,
            "the camera zooms in ({})",
            zoomed.camera.scale
        );
        let zoomed_pixels = render_pixels(zoomed, &source, &RenderOptions::default());
        assert!(
            differing_pixels(&wide_pixels, &zoomed_pixels) > WIDTH as usize,
            "zoom must change the composited frame"
        );
        let scene = builder.build(&project, 1.5, &build);
        let bare = render_pixels(scene, &source, &RenderOptions::default());
        let text_overlays = Overlays {
            captions: &project.captions,
            caption_theme: CaptionTheme::default(),
            keystrokes: project.keystrokes.as_deref().unwrap_or(&[]),
            keystroke_style: project.keystroke_style.as_ref(),
            blurs: &[],
            canvas_width: f64::from(WIDTH),
            canvas_height: f64::from(HEIGHT),
        };
        let text_options = RenderOptions {
            overlays: Some(&text_overlays),
            ..RenderOptions::default()
        };
        let with_text = render_pixels(scene, &source, &text_options);
        assert!(
            differing_pixels(&bare, &with_text) > 200,
            "caption and keystroke pixels must be visible"
        );
        let plain_overlays = Overlays {
            canvas_width: f64::from(WIDTH),
            canvas_height: f64::from(HEIGHT),
            ..Overlays::default()
        };
        let plain_options = RenderOptions {
            overlays: Some(&plain_overlays),
            ..RenderOptions::default()
        };
        let without_blur = render_pixels(scene, &source, &plain_options);
        let blur_overlays = Overlays {
            blurs: project.blurs.as_deref().unwrap_or(&[]),
            canvas_width: f64::from(WIDTH),
            canvas_height: f64::from(HEIGHT),
            ..Overlays::default()
        };
        let blur_options = RenderOptions {
            overlays: Some(&blur_overlays),
            ..RenderOptions::default()
        };
        let with_blur = render_pixels(scene, &source, &blur_options);
        assert!(
            differing_pixels(&without_blur, &with_blur) > 200,
            "the blur block must visibly soften its region"
        );
    }
    {
        let mut project = project();
        project.tracks.clear();
        project.background.kind = ezdit_model::BackgroundType::Image;
        project.background.asset_id = Some(ezdit_model::AssetId::from("background-checker"));
        let source = checker(2, 11);
        let mut builder = SceneBuilder::new(WIDTH, HEIGHT);
        let build = BuildSceneOptions::default();
        let mut variance_for = |blur: f64| {
            project.background.blur = blur;
            let scene = builder.build(&project, 0.0, &build);
            assert_eq!(scene.background.blur, blur);
            red_variance(&render_pixels(scene, &source, &RenderOptions::default()))
        };
        let sharp = variance_for(0.0);
        let soft = variance_for(35.0);
        let softer = variance_for(90.0);
        assert!(
            soft < sharp * 0.75,
            "background blur 35 must visibly soften the checker (sharp={sharp:.1}, soft={soft:.1})"
        );
        assert!(
            softer < soft * 0.5,
            "background blur 90 must soften much more than 35 (soft={soft:.1}, softer={softer:.1})"
        );
    }
}
