//! Headless render tests against reference PNGs.
//! Run with `UPDATE_RENDER_GOLDEN=1 cargo test -p ezdit-render --test render_golden` to refresh the
//! references after an intentional visual change. Every other run compares with a per-channel mean
//! absolute error tolerance so driver rounding (lavapipe vs. hardware) does not flake.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
#[path = "common/golden.rs"]
mod golden;
use common::{SolidSource, pattern_pixels, render};
use ezdit_core::{AssetId, ClipId};
use ezdit_model::BackgroundType;
use ezdit_render::targets::OffscreenTarget;
use ezdit_render::{Compositor, FrameRef, FrameSource, RenderOptions};
use ezdit_scene::{Scene, SceneLayer};
use golden::{NoFrames, compare};
fn scene(width: u32, height: u32) -> Scene {
    golden::scene(
        width,
        height,
        0.0,
        "#000000",
        ezdit_scene::Camera::identity(),
    )
}
struct TwoSource {
    screen: Vec<u8>,
    webcam: Vec<u8>,
}
impl TwoSource {
    fn lens() -> Self {
        Self {
            screen: pattern_pixels(64, |x, y| {
                let value = if (x / 4 + y / 4) % 2 == 0 { 240 } else { 24 };
                [value, 255 - value, 128, 255]
            }),
            webcam: pattern_pixels(64, |x, _y| {
                let stripe = if (x / 2) % 2 == 0 { 230 } else { 30 };
                [stripe, 90, 255 - stripe, 255]
            }),
        }
    }
}
impl FrameSource for TwoSource {
    fn frame<'a>(&'a self, asset: &AssetId, _time: f64) -> Option<FrameRef<'a>> {
        let pixels = if asset.as_str() == "webcam-asset" {
            &self.webcam
        } else {
            &self.screen
        };
        Some(FrameRef::rgba(pixels, 64, 64))
    }
    fn frame_key(&self, _asset: &AssetId, _time: f64) -> Option<u64> {
        Some(1)
    }
}
fn make_compositor(
    context: &ezdit_render::GpuContext,
    width: u32,
    height: u32,
) -> (OffscreenTarget, Compositor) {
    let target = OffscreenTarget::new(
        &context.device,
        width,
        height,
        wgpu::TextureFormat::Rgba8Unorm,
    )
    .expect("target");
    let mut compositor = Compositor::new(context.device.clone(), context.queue.clone());
    compositor.resize(width, height).expect("resize");
    (target, compositor)
}
fn checker() -> SolidSource {
    SolidSource::rgba(
        pattern_pixels(4, |x, y| {
            let value = if (x + y) % 2 == 0 { 240 } else { 24 };
            [value, 255 - value, 128, 255]
        }),
        4,
        4,
        1,
    )
}
fn noise() -> SolidSource {
    SolidSource::rgba(
        pattern_pixels(64, |x, y| {
            let value = if (x.wrapping_mul(31) ^ y.wrapping_mul(17) ^ (x * y * 7)) % 5 < 2 {
                240
            } else {
                24
            };
            [value, 255 - value, 128, 255]
        }),
        64,
        64,
        1,
    )
}
fn layer(asset: &str) -> SceneLayer {
    SceneLayer {
        id: ClipId::from("clip"),
        asset_id: AssetId::from(asset),
        x: 40.0,
        y: 13.0,
        width: 80.0,
        height: 64.0,
        rotation: 0.12,
        radius: 14.0,
        shadow_opacity: 0.35,
        shadow_blur: 12.0,
        shadow_offset_y: 4.0,
        mask_radius: 14.0,
        ..SceneLayer::default()
    }
}
fn render_default(scene: &Scene, source: &dyn FrameSource) -> (u32, u32, Vec<u8>) {
    render(scene, source, &RenderOptions::default())
}
struct TestMatte {
    frame: ezdit_scene::MatteFrame,
}
impl ezdit_scene::MatteSource for TestMatte {
    fn matte(&self, _clip: &ClipId, _source_time: f64) -> Option<&ezdit_scene::MatteFrame> {
        Some(&self.frame)
    }
}
fn two_layer_scene() -> Scene {
    let mut scene = scene(200, 120);
    let mut screen = layer("screen-asset");
    screen.x = 0.0;
    screen.y = 0.0;
    screen.width = 200.0;
    screen.height = 120.0;
    screen.rotation = 0.0;
    screen.radius = 0.0;
    screen.shadow_opacity = 0.0;
    let mut webcam = layer("webcam-asset");
    webcam.is_webcam = true;
    webcam.x = 150.0;
    webcam.y = 10.0;
    webcam.width = 40.0;
    webcam.height = 30.0;
    webcam.rotation = 0.0;
    webcam.radius = 0.0;
    webcam.mask_radius = 0.0;
    webcam.shadow_opacity = 0.0;
    scene.layers = vec![screen, webcam];
    scene.layer_count = 2;
    scene
}
fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let start = ((y * width + x) * 4) as usize;
    pixels[start..start + 4].try_into().expect("pixel")
}
fn webcam_max_diff(plain: &[u8], other: &[u8], width: u32) -> i32 {
    let mut max_diff = 0i32;
    for y in 16..34u32 {
        for x in 158..182u32 {
            let a = pixel(plain, width, x, y);
            let b = pixel(other, width, x, y);
            for channel in 0..4 {
                max_diff = max_diff.max((i32::from(a[channel]) - i32::from(b[channel])).abs());
            }
        }
    }
    max_diff
}
fn differing_samples(
    plain: &[u8],
    other: &[u8],
    width: u32,
    ys: std::ops::Range<u32>,
    xs: std::ops::Range<u32>,
) -> (u32, u32) {
    let (mut differing, mut sampled) = (0u32, 0u32);
    for y in ys.step_by(4) {
        for x in xs.clone().step_by(4) {
            sampled += 1;
            let a = pixel(plain, width, x, y);
            let b = pixel(other, width, x, y);
            if a.iter()
                .zip(b.iter())
                .any(|(p, q)| (*p as i32 - *q as i32).abs() > 8)
            {
                differing += 1;
            }
        }
    }
    (differing, sampled)
}
fn check_webcam_split(
    label: &str,
    mutate: impl Fn(&mut Scene),
    ys: std::ops::Range<u32>,
    xs: std::ops::Range<u32>,
) {
    let source = TwoSource::lens();
    let plain = two_layer_scene();
    let mut altered = two_layer_scene();
    mutate(&mut altered);
    let (width, _height, plain_pixels) = render_default(&plain, &source);
    let (_, _, other_pixels) = render_default(&altered, &source);
    let max_diff = webcam_max_diff(&plain_pixels, &other_pixels, width);
    assert!(
        max_diff <= 1,
        "webcam pixels must not be {label} (max channel diff {max_diff})"
    );
    let (differing, sampled) = differing_samples(&plain_pixels, &other_pixels, width, ys, xs);
    assert!(
        differing > sampled / 2,
        "the effect must change the screen layer ({differing}/{sampled} samples differ)"
    );
}
#[test]
fn all_render_golden_cases() {
    {
        let mut scene = scene(160, 90);
        scene.background.from = String::from("#3366cc");
        let (width, height, pixels) = render_default(&scene, &NoFrames);
        compare("solid_background", width, height, &pixels);
        let centre = ((height / 2 * width + width / 2) * 4) as usize;
        let pixel = &pixels[centre..centre + 4];
        for (channel, expected) in [51i16, 102, 204].into_iter().enumerate() {
            assert!(
                (i16::from(pixel[channel]) - expected).abs() <= 1,
                "channel {channel}"
            );
        }
    }
    {
        let mut scene = scene(160, 90);
        scene.background.kind = BackgroundType::Gradient;
        scene.background.from = String::from("#000000");
        scene.background.to = String::from("#ffffff");
        scene.background.angle = 0.4;
        let (width, height, pixels) = render_default(&scene, &NoFrames);
        compare("gradient_background", width, height, &pixels);
    }
    {
        let mut scene = scene(160, 90);
        scene.time = 1.5;
        scene.background.kind = BackgroundType::Gradient;
        scene.background.from = String::from("#101820");
        scene.background.to = String::from("#f0a020");
        scene.background.preset = 0;
        let (width, height, pixels) = render_default(&scene, &NoFrames);
        compare("preset_aurora", width, height, &pixels);
    }
    {
        let mut scene = scene(160, 90);
        scene.layers.push(layer("asset-a"));
        scene.layer_count = 1;
        let (width, height, pixels) = render_default(&scene, &checker());
        compare("sdf_layer", width, height, &pixels);
    }
    {
        let mut scene = scene(160, 90);
        scene.layers.push(layer("asset-nv12"));
        scene.layer_count = 1;
        let nv12 = SolidSource {
            pixels: Vec::new(),
            nv12: Some((vec![128; 16], vec![128; 8])),
            width: 4,
            height: 4,
            key: 1,
        };
        let (width, height, pixels) = render_default(&scene, &nv12);
        compare("nv12_layer", width, height, &pixels);
    }
    {
        let mut scene = scene(160, 90);
        scene.background.from = String::from("#ffffff");
        scene.blackout = 0.5;
        let (_width, height, pixels) = render_default(&scene, &NoFrames);
        let width = 160;
        let centre = ((height / 2 * width + width / 2) * 4) as usize;
        let pixel = &pixels[centre..centre + 4];
        for (channel, value) in pixel.iter().take(3).enumerate() {
            assert!((i16::from(*value) - 128).abs() <= 2, "channel {channel}");
        }
    }
    {
        let mut scene = scene(160, 90);
        scene.background.kind = BackgroundType::Video;
        scene.background.asset_id = Some(AssetId::from("asset-bg"));
        scene.background.blur = 60.0;
        let (width, height, pixels) = render_default(&scene, &checker());
        compare("blurred_media_background", width, height, &pixels);
    }
    {
        fn green_stddev(pixels: &[u8], width: u32) -> f64 {
            let (mut n, mut mean, mut m2) = (0.0, 0.0, 0.0);
            for y in 25..65 {
                for x in 50..110 {
                    let v = f64::from(pixels[((y * width + x) * 4 + 1) as usize]);
                    n += 1.0;
                    let d = v - mean;
                    mean += d / n;
                    m2 += d * (v - mean);
                }
            }
            (m2 / n).sqrt()
        }
        let make_scene = |alpha: u8| {
            let mut scene = scene(160, 90);
            scene.background.from = String::from("#3366cc");
            let mut layer = layer("asset-a");
            layer.matte = true;
            layer.background_blur = true;
            layer.background_blur_strength = 1.0;
            layer.matte_softness = 0.1;
            layer.rotation = 0.0;
            layer.radius = 0.0;
            scene.layers.push(layer);
            scene.layer_count = 1;
            let matte = TestMatte {
                frame: ezdit_scene::MatteFrame {
                    width: 4,
                    height: 4,
                    alpha: vec![alpha; 16],
                },
            };
            (scene, matte)
        };
        let source = noise();
        let (scene, matte) = make_scene(255);
        let options = RenderOptions {
            matte_source: Some(&matte),
            ..RenderOptions::default()
        };
        let (width, _height, sharp_pixels) = render(&scene, &source, &options);
        let (_, _, plain_pixels) = render(&scene, &source, &RenderOptions::default());
        assert_eq!(
            sharp_pixels, plain_pixels,
            "the speaker must render sharp under background blur"
        );
        let sharp = green_stddev(&sharp_pixels, width);
        let (scene, matte) = make_scene(0);
        let options = RenderOptions {
            matte_source: Some(&matte),
            ..RenderOptions::default()
        };
        let (width, _height, blurred_pixels) = render(&scene, &source, &options);
        let blurred = green_stddev(&blurred_pixels, width);
        assert!(
            blurred < sharp * 0.6,
            "background should blur (stddev {blurred:.1} < sharp {sharp:.1} x 0.6)"
        );
    }
    {
        check_webcam_split(
            "lens-warped",
            |scene| {
                scene.lens = ezdit_scene::SceneLens {
                    distortion: 0.45,
                    vignette: 0.8,
                    center_x: 0.0,
                    center_y: 0.0,
                };
            },
            50..90,
            10..60,
        );
    }
    {
        check_webcam_split(
            "spotlight-dimmed",
            |scene| {
                scene.spotlight = ezdit_scene::SceneSpotlight {
                    enabled: true,
                    center_x: 0.0,
                    center_y: 0.0,
                    radius: 25.0,
                    feather: 15.0,
                    dim: 0.85,
                };
            },
            60..110,
            80..140,
        );
    }
    {
        let scene = scene(16, 16);
        let context = ezdit_render::GpuContext::new().expect("headless adapter");
        let (target, mut compositor) = make_compositor(&context, 16, 16);
        let mut render_target = target.render_target();
        render_target.format = wgpu::TextureFormat::Rgba32Float;
        let error = compositor
            .render(&scene, &NoFrames, &RenderOptions::default(), &render_target)
            .expect_err("unsupported format");
        assert!(error.to_string().contains("not supported"));
    }
}
