use crate::{
    CancelToken, ExportCallbacks, ExportError, ExportMedia, ExportOptions, ExportResult,
    ExportSettings, ExportTarget, export_project,
};
use ezdit_core::{AssetId, ClipId, ProjectId, TrackId};
use ezdit_media::{
    AudioBuffer, AudioDecodeOptions, ColorInfo, FrameLease, FramePixels, MediaError,
};
use ezdit_model::{Clip, ClipEffects, ClipKind, Project, Track, TrackKind, Transform};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
struct TestMedia {
    width: u32,
    height: u32,
}
impl ExportMedia for TestMedia {
    fn frame_lease(&self, asset: &AssetId, source_time: f64) -> Result<FrameLease, MediaError> {
        let (w, h) = (self.width, self.height);
        let mut pixels = vec![0_u8; (w * h * 4) as usize];
        let shift = ((source_time * 60.0) as u8) % 64;
        for (i, px) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            px.copy_from_slice(&[
                (x * 255 / w.max(1)) as u8,
                (y * 255 / h.max(1)) as u8,
                40 + shift,
                255,
            ]);
        }
        Ok(FrameLease {
            asset_id: asset.clone(),
            timestamp: source_time,
            duration: 0.0,
            exact: true,
            pixels: Arc::new(FramePixels::Rgba8 {
                width: w,
                height: h,
                pixels,
            }),
            color: ColorInfo::default(),
        })
    }
    fn decode_audio(
        &self,
        _asset: &AssetId,
        options: &AudioDecodeOptions,
    ) -> Result<AudioBuffer, MediaError> {
        let frames = (((options.end.unwrap_or(0.0) - options.start.unwrap_or(0.0)).max(0.0)
            * 48_000.0)
            .ceil() as usize)
            .max(1);
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let value = (frame as f64 / 48_000.0 * 440.0 * std::f64::consts::TAU).sin() * 0.1;
            samples.extend([value as f32, value as f32]);
        }
        Ok(AudioBuffer {
            sample_rate: 48_000,
            channels: 2,
            samples,
        })
    }
    fn prefetch(&self, _asset: &AssetId, _from: f64, _frames: usize) -> Result<(), MediaError> {
        Ok(())
    }
}
fn clip(id: &str, kind: ClipKind) -> Clip {
    let mut c = ezdit_model::create_demo_project()
        .find_clip(&ClipId::from("clip-screen"))
        .expect("demo clip")
        .clone();
    c.id = ClipId::from(id);
    c.name = id.to_owned();
    c.kind = kind;
    c.duration = 1.0;
    c.media_id = Some(AssetId::from(format!("asset-{id}")));
    c.transform = Transform::default();
    c.fade_in = 0.0;
    c.fade_out = 0.0;
    c.effects = ClipEffects::default();
    c
}
fn track(id: &str, kind: TrackKind, name: &str, clip: Clip) -> Track {
    Track {
        id: TrackId::from(id),
        kind,
        name: name.to_owned(),
        clips: vec![clip],
        ..Track::default()
    }
}
fn project() -> Project {
    let mut project = Project::blank(ProjectId::from("test"), "Export Test");
    project.canvas.width = 320;
    project.canvas.height = 180;
    project.canvas.fps = 30.0;
    project.tracks = vec![
        track(
            "video",
            TrackKind::Video,
            "Screen",
            clip("screen", ClipKind::Screen),
        ),
        track(
            "audio",
            TrackKind::Audio,
            "Mic",
            clip("voice", ClipKind::Audio),
        ),
    ];
    project
}
fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
fn ffprobe(path: &std::path::Path) -> serde_json::Value {
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=codec_name,width,height,nb_frames,r_frame_rate",
    ]);
    cmd.args(["-show_entries", "format=duration", "-of", "json"])
        .arg(path);
    let out = cmd.output().expect("run ffprobe");
    assert!(
        out.status.success(),
        "ffprobe failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("ffprobe json")
}
fn temp_output(name: &str, ext: &str) -> PathBuf {
    std::env::temp_dir()
        .join("ezdit-export-tests")
        .join(format!(
            "{name}-{}.{}",
            std::process::id(),
            ext.trim_start_matches('.')
        ))
}
fn base_settings(path: PathBuf, fps: f64, format: crate::ExportFormat) -> ExportSettings {
    serde_json::from_value(serde_json::json!({"width": 320, "height": 180, "fps": fps, "range": {"start": 0.0, "end": 1.0}, "format": format, "target": {"type": "file", "path": path}})).expect("settings")
}
fn test_media(w: u32, h: u32) -> TestMedia {
    TestMedia {
        width: w,
        height: h,
    }
}
fn run_or_skip(
    project: &Project,
    media: &TestMedia,
    settings: ExportSettings,
    what: &str,
) -> Option<ExportResult> {
    let options = ExportOptions {
        settings,
        media,
        matte_source: None,
        cursor: None,
        cursor_path: None,
        cancel: None,
        scratch_dir: None,
    };
    match export_project(project, &options, &ExportCallbacks::default()) {
        Ok(result) => Some(result),
        Err(ExportError::Unsupported { message }) => {
            eprintln!("skipping: no {what} encoder available ({message})");
            None
        }
        Err(error) => panic!("export failed: {error}"),
    }
}
#[test]
fn golden_and_gif_exports() {
    if !ffmpeg_available() {
        eprintln!("skipping: ffmpeg is not on PATH");
        return;
    }
    let media = test_media(320, 180);
    let path = temp_output("golden", "mp4");
    let _ = std::fs::remove_file(&path);
    let mut settings = base_settings(path.clone(), 10.0, crate::ExportFormat::Mp4);
    settings.audio = Some(true);
    settings.audio_settings = Some(serde_json::from_value(serde_json::json!({"bitrate": 192000, "sampleRate": 48000, "channels": 2, "masterVolume": 1.0})).expect("audio settings"));
    settings.hardware_acceleration = Some(crate::ExportHardwarePreference::PreferSoftware);
    let Some(result) = run_or_skip(&project(), &media, settings, "software") else {
        return;
    };
    assert_eq!(result.frames, 10);
    assert!(result.bytes > 0 && path.exists());
    let probe = ffprobe(&path);
    let stream = &probe["streams"][0];
    assert_eq!(stream["codec_name"], result.codec.as_str());
    assert!(matches!(result.codec.as_str(), "h264" | "hevc" | "av1"));
    assert_eq!(
        (
            stream["width"].as_u64(),
            stream["height"].as_u64(),
            stream["nb_frames"].as_str(),
            stream["r_frame_rate"].as_str()
        ),
        (Some(320), Some(180), Some("10"), Some("10/1"))
    );
    let duration = probe["format"]["duration"]
        .as_str()
        .and_then(|v| v.parse::<f64>().ok())
        .expect("duration");
    assert!((duration - 1.0).abs() < 0.11, "duration was {duration}");
    result.cleanup().expect("cleanup");
    let _ = std::fs::remove_file(&path);
    let path = temp_output("gif", "gif");
    let _ = std::fs::remove_file(&path);
    let settings = base_settings(path.clone(), 60.0, crate::ExportFormat::Gif);
    let Some(result) = run_or_skip(&project(), &media, settings, "GIF") else {
        return;
    };
    assert_eq!(
        (result.container, result.codec.as_str(), result.fps),
        (crate::ExportContainer::Gif, "gif", 15.0)
    );
    let header = std::fs::read(&path).expect("read gif");
    assert!(header.starts_with(b"GIF89a") || header.starts_with(b"GIF87a"));
    result.cleanup().expect("cleanup");
    let _ = std::fs::remove_file(&path);
}
#[test]
fn sidecar_scratch_cancel_and_progress_cases() {
    if ffmpeg_available() {
        let mut proj = project();
        proj.captions = vec![serde_json::from_value(serde_json::json!({"id": "cap-1", "start": 0.1, "end": 0.6, "text": "Hello export", "words": []})).expect("caption")];
        let path = temp_output("sidecar", "mp4");
        let srt_path = path.with_extension("srt");
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&srt_path);
        let mut settings = base_settings(path.clone(), 10.0, crate::ExportFormat::Mp4);
        settings.hardware_acceleration = Some(crate::ExportHardwarePreference::PreferSoftware);
        settings.export_captions = Some(true);
        let media = test_media(320, 180);
        if let Some(result) = run_or_skip(&proj, &media, settings, "software") {
            assert_eq!(result.subtitle_path, None);
            assert!(
                !srt_path.exists(),
                "no .srt sidecar next to the exported video"
            );
        }
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&srt_path);
    }
    let directory = std::env::temp_dir().join("ezdit-export-scratch-tests");
    let plan = crate::resolve_output(Some(&ExportTarget::Auto), "clip.mp4", Some(&directory))
        .expect("resolve");
    assert!(plan.temporary);
    std::fs::write(&plan.path, b"data").expect("write");
    crate::sink::remove_quiet(&plan.path);
    assert!(!plan.path.exists());
    let media = test_media(64, 36);
    let token = CancelToken::new();
    token.cancel();
    let path = temp_output("cancelled", "mp4");
    let mut settings = base_settings(path.clone(), 10.0, crate::ExportFormat::Mp4);
    settings.width = Some(64);
    settings.height = Some(36);
    let options = ExportOptions {
        settings,
        media: &media,
        matte_source: None,
        cursor: None,
        cursor_path: None,
        cancel: Some(&token),
        scratch_dir: None,
    };
    assert!(matches!(
        export_project(&project(), &options, &ExportCallbacks::default()).expect_err("cancelled"),
        ExportError::Cancelled
    ));
    assert!(!path.exists());
    for (phase, frame, af, at, expected) in [
        (crate::ExportPhase::Preparing, 0, 0, 0, 0.0),
        (crate::ExportPhase::Audio, 0, 50, 100, 0.035),
        (crate::ExportPhase::Video, 50, 0, 0, 0.5),
        (crate::ExportPhase::Video, 100, 0, 0, 0.95),
        (crate::ExportPhase::Done, 100, 0, 0, 1.0),
    ] {
        let got = crate::overall_percent(phase, frame, 100, af, at);
        assert!(
            (got - expected).abs() < 1e-9,
            "{phase:?} frame={frame}: {got}"
        );
    }
    for (force, ms, prev, now, expected) in [
        (true, 0, 0.5, 0.5, true),
        (false, 10, 0.50, 0.501, false),
        (false, 33, 0.50, 0.505, true),
        (false, 500, 0.50, 0.50, false),
    ] {
        assert_eq!(crate::progress_due(force, ms, prev, now), expected);
    }
}
struct NoFrames;
impl ezdit_render::FrameSource for NoFrames {
    fn frame<'a>(
        &'a self,
        _asset: &AssetId,
        _source_time: f64,
    ) -> Option<ezdit_render::FrameRef<'a>> {
        None
    }
}
fn nv12_frame(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    view: &wgpu::TextureView,
    w: u32,
    h: u32,
) -> Vec<u8> {
    let mut pipeline = crate::Nv12Pipeline::new(device, queue, view, w, h).expect("pipeline");
    let slot = pipeline.free_slot().expect("slot");
    pipeline.submit(slot, view).expect("submit");
    pipeline.wait_idle().expect("wait");
    let mut frame = Vec::new();
    pipeline.write_frame(slot, &mut frame).expect("readback");
    frame
}
#[test]
fn nv12_export_matches_preview_and_round_trips() {
    let context = ezdit_render::GpuContext::new().expect("headless gpu");
    let (device, queue) = context.parts();
    let mut project = Project::blank(ProjectId::from("frame"), "Frame");
    project.canvas.width = 64;
    project.canvas.height = 36;
    let scene = ezdit_scene::build_scene(&project, 0.0, &Default::default());
    let target =
        ezdit_render::OffscreenTarget::new(&device, 64, 36, wgpu::TextureFormat::Rgba8Unorm)
            .expect("target");
    let mut compositor = ezdit_render::Compositor::new(device.clone(), queue.clone());
    compositor.resize(64, 36).expect("resize");
    let opts = ezdit_render::RenderOptions::default();
    compositor
        .render(&scene, &NoFrames, &opts, &target.render_target())
        .expect("render");
    let preview = target.read_rgba(&device, &queue);
    let frame = nv12_frame(&device, &queue, &target.view, 64, 36);
    let exported = ezdit_render::yuv::nv12_to_rgba(&frame[..64 * 36], &frame[64 * 36..], 64, 36)
        .expect("convert");
    assert_eq!(preview.len(), exported.len());
    let total: u64 = preview
        .iter()
        .zip(exported.iter())
        .map(|(l, r)| u64::from(l.abs_diff(*r)))
        .sum();
    let mean = total as f64 / preview.len() as f64;
    assert!(mean < 8.0, "mean channel error was {mean}");
    let (w, h) = (64_u32, 32_u32);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nv12-test"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let pixels = vec![200_u8; (w * h * 4) as usize];
    let dst = wgpu::TexelCopyTextureInfo {
        texture: &texture,
        mip_level: 0,
        origin: wgpu::Origin3d::ZERO,
        aspect: wgpu::TextureAspect::All,
    };
    let layout = wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(w * 4),
        rows_per_image: Some(h),
    };
    queue.write_texture(
        dst,
        &pixels,
        layout,
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    let frame = nv12_frame(&device, &queue, &view, w, h);
    assert_eq!(frame.len(), (w * h * 3 / 2) as usize);
    let rgba = ezdit_render::yuv::nv12_to_rgba(
        &frame[..(w * h) as usize],
        &frame[(w * h) as usize..],
        w,
        h,
    )
    .expect("convert");
    for channel in &rgba[..3] {
        assert!((i32::from(*channel) - 200).abs() <= 6, "{:?}", &rgba[..4]);
    }
}
