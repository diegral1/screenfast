#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Integration tests on the small fixture clips in `assets/test-media/`.
use ezdit_media::{
    AudioDecodeOptions, FilmstripOptions, FramePixels, MediaEngine, MediaEngineOptions, MediaKind,
    MediaProvider, WaveformOptions,
};
use std::path::{Path, PathBuf};
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/test-media")
        .join(name)
}
fn engine() -> MediaEngine {
    let mut engine = MediaEngine::new(MediaEngineOptions {
        max_frame_bytes: 32 * 1024 * 1024,
        max_frame_entries: 16,
        look_ahead_frames: 4,
    });
    let cache = std::env::temp_dir().join(format!("ezdit-media-cache-{}", std::process::id()));
    engine.set_cache_dir(Some(cache));
    engine
}
fn imported(name: &str) -> (MediaEngine, ezdit_core::AssetId, ezdit_model::AssetMetadata) {
    let engine = engine();
    let (id, metadata) = engine.import(fixture(name)).unwrap();
    (engine, id, metadata)
}
#[test]
fn engine_probe_decode_filmstrip_waveform_image_and_removal_cases() {
    let (engine, id, metadata) = imported("video.mp4");
    assert_eq!(metadata.kind, MediaKind::Video);
    assert!(metadata.has_video && metadata.has_audio);
    assert_eq!((metadata.width, metadata.height), (160, 90));
    let fps = metadata.fps.unwrap();
    assert!((fps - 10.0).abs() < 0.5, "fps was {fps}");
    assert!((metadata.duration - 1.0).abs() < 0.1);
    assert!(metadata.video_codec.is_some() && metadata.audio_codec.is_some());
    assert_eq!(metadata.sample_rate, Some(48_000));
    let probed = engine.probe(&fixture("video.mp4")).unwrap();
    assert_eq!(probed.width, metadata.width);
    assert!(engine.asset_metadata(&id).is_some());
    let (engine, id, _) = imported("video.mp4");
    let lease = engine.get_frame(&id, 0.45).unwrap();
    assert!(lease.exact);
    assert_eq!(lease.size(), (160, 90));
    match lease.pixels.as_ref() {
        FramePixels::Nv12 { y, uv, .. } => {
            assert_eq!((y.len(), uv.len()), (160 * 90, 160 * 90 / 2))
        }
        other => panic!("expected NV12, got {other:?}"),
    }
    assert_eq!(lease.color.range, ezdit_media::ColorRange::Limited);
    lease.release();
    let (frames, bytes) = engine.frame_stats();
    assert!(frames >= 1 && bytes > 0);
    let cached = engine.get_frame(&id, 0.45).unwrap();
    assert!(cached.exact);
    cached.release();
    let keyframe = engine.scrub_frame(&id, 0.85).unwrap();
    assert!(keyframe.timestamp <= 0.86);
    assert_eq!(keyframe.size(), (160, 90));
    keyframe.release();
    let exact = engine.get_frame(&id, 0.85).unwrap();
    assert!(exact.exact);
    exact.release();
    engine.prefetch(&id, 0.15, 3).unwrap();
    assert!(engine.frame_stats().0 >= 2, "prefetch cached frames");
    let (engine, id, _) = imported("video.mp4");
    let options = FilmstripOptions {
        width: 40,
        height: 0,
        interval: 0.5,
        quality: 0.7,
    };
    let filmstrip = engine.filmstrip(&id, &options).unwrap();
    assert_eq!(
        (filmstrip.width, filmstrip.height, filmstrip.frames.len()),
        (40, 23, 2)
    );
    for frame in &filmstrip.frames {
        assert_eq!(
            frame.png.get(..8),
            Some(&[137, 80, 78, 71, 13, 10, 26, 10][..])
        );
        let decoded = image::load_from_memory(&frame.png).unwrap();
        assert_eq!(
            (decoded.width(), decoded.height()),
            (40, 23),
            "exact requested thumbnail size"
        );
        assert!(
            decoded.to_rgba8().as_raw().iter().any(|&b| b != 0),
            "thumbnail pixels must be valid and non-blank"
        );
        let path = frame.path.as_ref().unwrap();
        assert!(path.exists());
        let _ = std::fs::remove_file(path);
    }
    let (engine, id, metadata) = imported("audio.wav");
    assert_eq!(metadata.kind, MediaKind::Audio);
    assert!(metadata.has_audio);
    let wopts = WaveformOptions {
        buckets: Some(64),
        start: 0.1,
        end: 0.4,
    };
    let waveform = engine.waveform(&id, &wopts).unwrap();
    assert_eq!(waveform.buckets, 64);
    assert_eq!(waveform.peaks.len(), 128);
    assert!(waveform.duration > 0.0);
    let aopts = AudioDecodeOptions {
        start: Some(0.0),
        end: Some(0.25),
    };
    let audio = engine.decode_audio(&id, &aopts).unwrap();
    assert_eq!(audio.sample_rate, 48_000);
    assert!(audio.channels >= 1);
    assert!((audio.duration() - 0.25).abs() < 0.02);
    assert!(audio.samples.iter().any(|sample| *sample != 0.0));
    for name in ["image.png", "image.jpg", "image.webp"] {
        let (engine, id, metadata) = imported(name);
        assert_eq!(metadata.kind, MediaKind::Image, "{name}");
        assert_eq!((metadata.width, metadata.height), (64, 48));
        let lease = engine.get_frame(&id, 5.0).unwrap();
        assert!(lease.exact);
        assert_eq!(lease.size(), (64, 48));
        match lease.pixels.as_ref() {
            FramePixels::Rgba8 { pixels, .. } => assert_eq!(pixels.len(), 64 * 48 * 4),
            other => panic!("expected RGBA, got {other:?}"),
        }
    }
    let (engine, id, _) = imported("video.mp4");
    engine.get_frame(&id, 0.2).unwrap();
    engine.remove_asset(&id);
    assert!(engine.asset_metadata(&id).is_none());
    assert!(engine.get_frame(&id, 0.2).is_err());
    assert_eq!(engine.frame_stats().0, 0);
}
