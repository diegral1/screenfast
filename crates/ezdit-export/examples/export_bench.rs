//! Real end-to-end export benchmark: a 5 s 1080p60 clip through the same
use ezdit_core::{AssetId, ClipId, ProjectId, TrackId};
use ezdit_media::{
    AudioBuffer, AudioDecodeOptions, FrameLease, MediaEngine, MediaEngineOptions, MediaError,
    MediaProvider,
};
use ezdit_model::Project;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;
struct EngineMedia {
    engine: Arc<MediaEngine>,
}
impl ezdit_export::ExportMedia for EngineMedia {
    fn frame_lease(&self, asset: &AssetId, source_time: f64) -> Result<FrameLease, MediaError> {
        self.engine.frame_lease(asset, source_time)
    }
    fn decode_audio(
        &self,
        asset: &AssetId,
        options: &AudioDecodeOptions,
    ) -> Result<AudioBuffer, MediaError> {
        self.engine.decode_audio(asset, options)
    }
    fn prefetch(&self, asset: &AssetId, from: f64, frames: usize) -> Result<(), MediaError> {
        self.engine.prefetch(asset, from, frames)
    }
}
fn peak_rss_mb() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb = status
        .lines()
        .filter_map(|line| line.strip_prefix("VmHWM:"))
        .next()
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.0);
    kb / 1024.0
}
fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let input = PathBuf::from(
        args.next()
            .unwrap_or_else(|| "/tmp/test_1080p60.mp4".to_owned()),
    );
    let output = PathBuf::from(
        args.next()
            .unwrap_or_else(|| "/tmp/opencode/export-bench-out.mp4".to_owned()),
    );
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    // Lean export decode cache: sequential export only ever needs the
    // current frame plus the decode-ahead ring (~8 frames), never the
    // 192 MiB random-access seek cache the interactive preview uses. This
    // bounds the media cache at ~32 MiB instead of letting it grow to fill
    // 192 MiB of decoded frames the export will never revisit.
    let engine = Arc::new(MediaEngine::new(MediaEngineOptions {
        max_frame_bytes: 32 * 1024 * 1024,
        max_frame_entries: 16,
        look_ahead_frames: 6,
    }));
    let (asset_id, meta) = engine
        .import(&input)
        .map_err(|error| format!("could not import {}: {error}", input.display()))?;
    let seconds = 5.0_f64.min(meta.duration.max(0.1));
    println!(
        "EXPORT_BENCH input={} {}x{} fps={:?} exporting {seconds:.2}s of {:.2}s",
        input.display(),
        meta.width,
        meta.height,
        meta.fps,
        meta.duration
    );
    let mut project = Project::blank(ProjectId::from("export-bench"), "Export Bench");
    project.canvas.width = meta.width.max(16);
    project.canvas.height = meta.height.max(16);
    project.canvas.fps = meta.fps.unwrap_or(60.0);
    let demo = ezdit_model::create_demo_project();
    let Some(demo_clip) = demo.find_clip(&ClipId::from("clip-screen")) else {
        return Err("demo clip missing".to_owned());
    };
    let mut clip = demo_clip.clone();
    clip.duration = seconds;
    clip.media_id = Some(asset_id.clone());
    clip.transform.width = f64::from(project.canvas.width);
    clip.transform.height = f64::from(project.canvas.height);
    clip.transform.scale = 1.0;
    let Some(mut video_track) = demo.tracks.into_iter().next() else {
        return Err("demo track missing".to_owned());
    };
    video_track.id = TrackId::from("track-video");
    video_track.name = "Screen".to_owned();
    video_track.clips = vec![clip];
    project.tracks = vec![video_track];
    let media = EngineMedia { engine };
    let settings = ezdit_export::ExportSettings {
        width: Some(project.canvas.width),
        height: Some(project.canvas.height),
        fps: Some(project.canvas.fps),
        range: Some(ezdit_export::ExportRange {
            start: Some(0.0),
            end: Some(seconds),
        }),
        audio: Some(false),
        format: Some(ezdit_export::ExportFormat::Mp4),
        hardware_acceleration: Some(ezdit_export::ExportHardwarePreference::Auto),
        target: Some(ezdit_export::ExportTarget::File {
            path: output.clone(),
        }),
        ..ezdit_export::ExportSettings::default()
    };
    let options = ezdit_export::ExportOptions {
        settings,
        media: &media,
        matte_source: None,
        cursor: None,
        cursor_path: None,
        cancel: None,
        scratch_dir: None,
    };
    let started = Instant::now();
    let result = ezdit_export::export_project(
        &project,
        &options,
        &ezdit_export::ExportCallbacks::default(),
    )
    .map_err(|error| error.to_string())?;
    let wall_ms = started.elapsed().as_secs_f64() * 1000.0;
    println!(
        "EXPORT_DONE wall_ms={wall_ms:.0} total_ms={} probe_ms={} gpu_init_ms={} render_ms={} decode_wait_ms={} encode_wait_ms={} audio_ms={} finalize_ms={} frames={} bytes={} codec={} encoder={} peak_rss_mb={:.1} path={}",
        result.timings.total_ms,
        result.timings.probe_ms,
        result.timings.gpu_init_ms,
        result.timings.render_ms,
        result.timings.decode_wait_ms,
        result.timings.encode_wait_ms,
        result.timings.audio_ms,
        result.timings.finalize_ms,
        result.frames,
        result.bytes,
        result.codec,
        result.codec,
        peak_rss_mb(),
        result.path.display()
    );
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("export_bench: {error}");
            ExitCode::FAILURE
        }
    }
}
