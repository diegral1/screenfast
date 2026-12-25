//! 1080p60 frame-budget check for the preview compositor.
//! The contract is CPU < 2 ms and GPU < 4 ms per frame with every effect enabled. Debug builds
//! run the compositor unoptimised, so the budgets are only asserted in release builds; every run
//! still prints the measured numbers and the adapter name.
//! Run it with the numbers visible:
//! ```bash
//! cargo test -p ezdit-render --release --test frame_budget -- --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use ezdit_core::{AssetId, Viewport};
use ezdit_model::Project;
use ezdit_render::caption_pass::CaptionTheme;
use ezdit_render::{
    Compositor, FrameRef, FrameSource, GpuContext, OffscreenTarget, Overlays, RenderOptions,
};
use ezdit_scene::{BuildSceneOptions, RenderCursor, SceneBuilder};
use std::time::Instant;
const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
const WARMUP: u32 = 8;
const FRAMES: u32 = 60;
struct StaticSource {
    pixels: Vec<u8>,
}
impl StaticSource {
    fn new() -> Self {
        let mut pixels = vec![0u8; (WIDTH * HEIGHT * 4) as usize];
        for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i as u32 % WIDTH, i as u32 / WIDTH);
            p.copy_from_slice(&[(x % 256) as u8, (y % 256) as u8, ((x ^ y) % 256) as u8, 255]);
        }
        Self { pixels }
    }
}
impl FrameSource for StaticSource {
    fn frame<'a>(&'a self, _asset: &AssetId, _source_time: f64) -> Option<FrameRef<'a>> {
        Some(FrameRef::rgba(&self.pixels, WIDTH, HEIGHT))
    }
    fn frame_key(&self, _asset: &AssetId, _source_time: f64) -> Option<u64> {
        Some(1)
    }
}
fn project() -> Project {
    serde_json::from_str(
        r##"{ "id": "perf-budget", "name": "1080p budget",
            "canvas": { "width": 1920, "height": 1080, "fps": 60 }, "background": { "type": "gradient", "from": "#1b1f2a", "to": "#07090d", "angle": 135, "padding": 0.08 },
            "captions": [{ "id": "caption-1", "start": 0.0, "end": 60.0, "text": "Ship the demo without leaving the editor", "words": [{ "text": "Ship", "start": 0.0, "end": 0.4 }, { "text": "the", "start": 0.4, "end": 0.6 }, { "text": "demo", "start": 0.6, "end": 1.0 }],
            "style": { "size": 44.0, "highlightWord": true } }], "keystrokes": [{ "id": "key-1", "start": 0.0, "end": 60.0, "text": "Cmd + Shift + 5", "kind": "shortcut", "keys": ["Cmd", "Shift", "5"] }],
            "blurs": [{ "id": "blur-1", "start": 0.0, "duration": 60.0, "x": 0.2, "y": 0.3, "width": 0.4, "height": 0.25, "strength": 0.8, "feather": 12.0, "follow": "fixed" }], "tracks": [{ "id": "video", "kind": "video", "name": "Screen", "clips": [
            { "id": "screen", "kind": "screen", "start": 0.0, "duration": 60.0, "videoFadeIn": 0.4, "videoFadeOut": 0.4, "effects": { "motionBlur": 0.5, "cursor": true },
            "transform": { "x": 420.0, "y": 110.0, "width": 1600.0, "height": 900.0, "scale": 1.0, "rotation": 0.0, "opacity": 1.0, "radius": 18.0 }, "keyframes": { "scale": [{ "time": 0.0, "value": 1.0 }, { "time": 5.0, "value": 1.25 }] },
            "crop": { "x": 0.0, "y": 0.0, "width": 1.0, "height": 1.0 }, "shadow": { "opacity": 0.35, "blur": 40.0, "offsetY": 20.0 },
            "mask": { "shape": "rounded", "radius": 16.0 } }, { "id": "webcam", "kind": "webcam", "start": 0.0, "duration": 60.0, "mediaId": "asset-webcam", "crossfade": 0.6,
            "transform": { "x": 120.0, "y": 700.0, "width": 480.0, "height": 270.0, "scale": 1.0, "rotation": 0.0, "opacity": 1.0, "radius": 24.0 } } ] }]
            }"##,
    )
    .expect("the budget fixture is valid")
}
fn stamp(d: &wgpu::Device, q: &wgpu::Queue, qs: &wgpu::QuerySet, i: u32, label: &str) {
    let mut e = d.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
    e.write_timestamp(qs, i);
    q.submit(Some(e.finish()));
}
fn measure(d: &wgpu::Device, q: &wgpu::Queue, ts: Option<&wgpu::QuerySet>) -> (f64, Option<f64>) {
    let project = project();
    let source = StaticSource::new();
    let cursor: RenderCursor = serde_json::from_value(serde_json::json!({"x": 960.0, "y": 540.0, "clipId": null, "force": false, "visible": true, "opacity": 1.0, "style": "precise", "shape": "arrow", "size": 1.0, "blurActive": true, "blurAngle": 0.0, "blurStrength": 0.0, "blurLength": 0.2, "rippleActive": true, "rippleX": 0.0, "rippleY": 0.0, "rippleProgress": 0.0, "rippleOpacity": 0.0})).expect("cursor");
    let overlays = Overlays {
        captions: &project.captions,
        caption_theme: CaptionTheme::default(),
        keystrokes: project.keystrokes.as_deref().unwrap_or(&[]),
        keystroke_style: project.keystroke_style.as_ref(),
        blurs: project.blurs.as_deref().unwrap_or(&[]),
        canvas_width: 1920.0,
        canvas_height: 1080.0,
    };
    let viewport = Viewport::new(0.0, 0.0, 1.0);
    let options = RenderOptions {
        viewport: Some(viewport),
        cursor: Some(&cursor),
        captions: true,
        caption_scale: 1.0,
        keystrokes: true,
        keystroke_scale: 1.0,
        matte_source: None,
        overlays: Some(&overlays),
        fps: 60.0,
    };
    let target = OffscreenTarget::new(d, WIDTH, HEIGHT, wgpu::TextureFormat::Rgba8Unorm)
        .expect("the budget target is valid");
    let render_target = target.render_target();
    let mut compositor = Compositor::new(d.clone(), q.clone());
    let mut builder = SceneBuilder::new(WIDTH, HEIGHT);
    let build = BuildSceneOptions::default();
    for frame in 0..WARMUP {
        let scene = builder.build(&project, f64::from(frame) / 60.0, &build);
        compositor
            .render(scene, &source, &options, &render_target)
            .expect("warm-up frame");
    }
    wait_for_gpu(d);
    let mut cpu_ms = 0.0;
    let mut gpu_ms = 0.0;
    let mut gpu_frames = 0u32;
    for frame in 0..FRAMES {
        let time = f64::from(WARMUP + frame) / 60.0;
        let scene = builder.build(&project, time, &build);
        if let Some(queries) = ts {
            stamp(d, q, queries, 0, "ezdit-budget-start");
        }
        let cpu_start = Instant::now();
        compositor
            .render(scene, &source, &options, &render_target)
            .expect("steady frame");
        cpu_ms += cpu_start.elapsed().as_secs_f64() * 1000.0;
        if let Some(queries) = ts {
            stamp(d, q, queries, 1, "ezdit-budget-end");
            wait_for_gpu(d);
            gpu_ms += elapsed_gpu_ms(d, q, queries);
            gpu_frames += 1;
        }
    }
    (
        cpu_ms / f64::from(FRAMES),
        (gpu_frames > 0).then(|| gpu_ms / f64::from(gpu_frames)),
    )
}
fn wait_for_gpu(device: &wgpu::Device) {
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
}
fn buffer(d: &wgpu::Device, size: u64, usage: wgpu::BufferUsages, label: &str) -> wgpu::Buffer {
    let desc = wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    };
    d.create_buffer(&desc)
}
fn elapsed_gpu_ms(device: &wgpu::Device, queue: &wgpu::Queue, queries: &wgpu::QuerySet) -> f64 {
    use wgpu::BufferUsages as BU;
    let resolved = buffer(
        device,
        16,
        BU::QUERY_RESOLVE | BU::COPY_SRC,
        "ezdit-budget-times",
    );
    let staging = buffer(
        device,
        16,
        BU::COPY_DST | BU::MAP_READ,
        "ezdit-budget-readback",
    );
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("ezdit-budget-resolve"),
    });
    encoder.resolve_query_set(queries, 0..2, &resolved, 0);
    encoder.copy_buffer_to_buffer(&resolved, 0, &staging, 0, 16);
    queue.submit(Some(encoder.finish()));
    let slice = staging.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        sender.send(result).ok();
    });
    wait_for_gpu(device);
    if receiver.recv().ok().and_then(Result::ok).is_none() {
        return 0.0;
    }
    let Ok(data) = slice.get_mapped_range() else {
        staging.unmap();
        return 0.0;
    };
    let mut ticks = [0u64; 2];
    for (slot, bytes) in ticks.iter_mut().zip(data.as_chunks::<8>().0) {
        let mut raw = [0u8; 8];
        raw.copy_from_slice(bytes);
        *slot = u64::from_ne_bytes(raw);
    }
    drop(data);
    staging.unmap();
    let period = f64::from(queue.get_timestamp_period());
    (ticks[1].saturating_sub(ticks[0]) as f64 * period) / 1_000_000.0
}
#[test]
fn preview_1080p60_stays_within_budget() {
    let context = GpuContext::new().expect("a GPU adapter is required for the budget test");
    let info = context.adapter.get_info();
    let timestamp_features =
        wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
    let timestamps_available = context.adapter.features().contains(timestamp_features);
    let (device, queue, queries) = if timestamps_available {
        let (device, queue) =
            pollster::block_on(context.adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("ezdit-budget"),
                required_features: timestamp_features,
                ..Default::default()
            }))
            .expect("the adapter accepts timestamp queries");
        let queries = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("ezdit-budget-queries"),
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        });
        (device, queue, Some(queries))
    } else {
        let (device, queue) = context.parts();
        (device, queue, None)
    };
    let (cpu_ms, gpu_ms) = measure(&device, &queue, queries.as_ref());
    let software = info.device_type == wgpu::DeviceType::Cpu;
    println!(
        "adapter: {} ({:?}, {:?}) cpu {:.3} ms/frame gpu {}",
        info.name,
        info.backend,
        info.device_type,
        cpu_ms,
        gpu_ms.map_or_else(
            || String::from("unavailable"),
            |ms| format!("{ms:.3} ms/frame")
        )
    );
    if cfg!(debug_assertions) {
        return;
    }
    assert!(
        cpu_ms < 2.0,
        "CPU took {cpu_ms:.3} ms per 1080p frame, budget is 2 ms"
    );
    if let Some(gpu_ms) = gpu_ms
        && !software
    {
        assert!(
            gpu_ms < 4.0,
            "GPU took {gpu_ms:.3} ms per 1080p frame, budget is 4 ms"
        );
    }
}
