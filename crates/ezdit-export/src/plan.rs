//! Pure export planning: size, range, frame count, bitrate, crop and filenames.
use crate::sink::{container_extension, sanitize_stem};
use crate::{
    CapabilityOptions, ExportAspect, ExportContainer, ExportError, ExportFormat, ExportQuality,
    ExportSettings,
};
use ezdit_autoedit::types::ZoomPlan;
use ezdit_autoedit::{ReframeKeyframe, camera_at, reframe_size, sample_reframe};
use ezdit_model::{Project, ZoomSegment};
use serde::{Deserialize, Serialize};
value_struct! {
    ExportSize; "Resolved output size.";
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Output width in pixels." width: u32; "Output height in pixels." height: u32;
    "Output aspect ratio (width / height)." aspect: f64;
}
value_struct! {
    ExportRangePlan; "Timeline range an export covers.";
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Range start in seconds." start: f64; "Range end in seconds." end: f64;
    "Range duration in seconds." duration: f64;
}
value_struct! {
    ResolvedAudioSettings; "Audio settings after defaults and clamping.";
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Whether audio is enabled." enabled: bool; "Audio bitrate in bits per second." bitrate: u64;
    "Sample rate in Hz." sample_rate: u32; "Channel count." channels: u16;
    "Master volume gain." master_volume: f64;
    "Mixdown chunk length in seconds." chunk_seconds: f64;
    "Decode window length in seconds." decode_seconds: f64;
}
value_struct! {
    CropBox; "A rectangle in project pixels.";
    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Left edge in pixels." x: f64; "Top edge in pixels." y: f64; "Width in pixels." width: f64;
    "Height in pixels." height: f64;
}
#[derive(Clone, Debug)]
pub(crate) struct CropSampler {
    source_width: f64,
    source_height: f64,
    aspect: f64,
    keyframes: Option<Vec<ReframeKeyframe>>,
    scratch: ReframeKeyframe,
}
impl CropSampler {
    pub(crate) fn sample(&mut self, time: f64) -> CropBox {
        let (sw, sh, aspect) = (self.source_width, self.source_height, self.aspect);
        let Some(kf) = self.keyframes.as_deref().filter(|k| !k.is_empty()) else {
            return centred_crop(sw, sh, aspect);
        };
        self.scratch = sample_reframe(kf, time);
        let wpx = (self.scratch.w * sw)
            .min(self.scratch.h * sh * aspect)
            .max(1.0);
        let fitted = fit_crop_to_source(wpx, wpx / aspect, sw, sh);
        let cx = clamp(self.scratch.cx * sw, 0.0, sw);
        let cy = clamp(self.scratch.cy * sh, 0.0, sh);
        CropBox {
            x: clamp(cx - fitted.0 / 2.0, 0.0, (sw - fitted.0).max(0.0)),
            y: clamp(cy - fitted.1 / 2.0, 0.0, (sh - fitted.1).max(0.0)),
            width: fitted.0,
            height: fitted.1,
        }
    }
}
value_struct! {
    ExportPlan; "A complete, resolved export plan.";
    #[derive(Clone, Debug, PartialEq)];
    "Output width in pixels." width: u32; "Output height in pixels." height: u32;
    "Output aspect ratio." aspect: f64; "Range start in seconds." start: f64;
    "Range end in seconds." end: f64; "Range duration in seconds." duration: f64;
    "Output frame rate." fps: f64; "Output frame count." frames: u64;
    "Seconds per output frame." frame_duration: f64;
    "Crop keyframes, when reframing." reframe: Option<Vec<ReframeKeyframe>>;
    "Crop at the range start." crop: CropBox; "Output container." container: ExportContainer;
    "Video codec name, once selected." video_codec: Option<String>;
    "Audio codec name, once selected." audio_codec: Option<String>;
    "Whether an audio track is included." audio: bool;
    "Video bitrate in bits per second." video_bitrate: u64;
    "Audio bitrate in bits per second." audio_bitrate: u64;
    "Audio sample rate in Hz." audio_sample_rate: u32; "Audio channel count." audio_channels: u16;
    "Estimated output size in bytes." estimated_bytes: u64;
}
const BITS_PER_PIXEL_LOW: f64 = 0.04;
const BITS_PER_PIXEL_MEDIUM: f64 = 0.07;
const BITS_PER_PIXEL_HIGH: f64 = 0.1;
const BITS_PER_PIXEL_VERY_HIGH: f64 = 0.14;
const MIN_VIDEO_BITRATE: f64 = 1_000_000.0;
const MAX_VIDEO_BITRATE: f64 = 80_000_000.0;
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    if value.is_finite() {
        value.max(min).min(max)
    } else {
        min
    }
}
fn finite(value: Option<f64>, fallback: f64) -> f64 {
    match value {
        Some(value) if value.is_finite() => value,
        _ => fallback,
    }
}
pub(crate) fn round_dimension(value: f64) -> u32 {
    (((value.round().max(4.0) as u32) / 4) * 4).max(4)
}
fn r4(value: u32) -> u32 {
    round_dimension(f64::from(value))
}
pub(crate) fn aspect_ratio(aspect: Option<ExportAspect>, project: &Project) -> f64 {
    match aspect {
        None | Some(ExportAspect::Source) => {
            f64::from(project.canvas.width.max(1)) / f64::from(project.canvas.height.max(1))
        }
        Some(ExportAspect::Wide) => 16.0 / 9.0,
        Some(ExportAspect::Vertical) => 9.0 / 16.0,
        Some(ExportAspect::Square) => 1.0,
    }
}
pub(crate) fn resolve_export_size(project: &Project, settings: &ExportSettings) -> ExportSize {
    let aspect = aspect_ratio(settings.aspect, project);
    let (width, height) = match (settings.width, settings.height) {
        (Some(w), Some(h)) => (r4(w), r4(h)),
        (Some(w), None) => (r4(w), round_dimension(f64::from(w) / aspect)),
        (None, Some(h)) => (round_dimension(f64::from(h) * aspect), r4(h)),
        (None, None) => {
            let preset = settings
                .resolution
                .filter(|_| settings.aspect.is_some_and(|a| a != ExportAspect::Source));
            if let Some(preset) = preset {
                let (short, long) = preset.dimensions();
                if aspect < 1.0 {
                    (short, long)
                } else if (aspect - 1.0).abs() < 1e-9 {
                    (short, short)
                } else {
                    (long, short)
                }
            } else if aspect >= 1.0 {
                let height = r4(project.canvas.height);
                (round_dimension(f64::from(height) * aspect), height)
            } else {
                let width = r4(project.canvas.height);
                (width, round_dimension(f64::from(width) / aspect))
            }
        }
    };
    let (width, height) = (width.max(4), height.max(4));
    let aspect = f64::from(width.max(1)) / f64::from(height.max(1));
    ExportSize {
        width,
        height,
        aspect,
    }
}
pub(crate) fn normalize_fps(fps: Option<f64>, fallback: f64) -> Result<f64, ExportError> {
    let value = finite(fps, fallback);
    let scaled = (clamp(value, 1.0, 240.0) * 1000.0).round() / 1000.0;
    (value > 0.0)
        .then_some(scaled)
        .ok_or(ExportError::InvalidFps)
}
pub(crate) fn resolve_export_range(
    project: &Project,
    range: Option<crate::ExportRange>,
) -> Result<ExportRangePlan, ExportError> {
    let total = project.duration();
    let start = clamp(finite(range.and_then(|r| r.start), 0.0), 0.0, total);
    let end = clamp(finite(range.and_then(|r| r.end), total), 0.0, total);
    if end <= start {
        return Err(ExportError::InvalidRange);
    }
    Ok(ExportRangePlan {
        start,
        end,
        duration: end - start,
    })
}
pub(crate) fn frame_count(duration: f64, fps: f64) -> u64 {
    if duration <= 0.0 || fps <= 0.0 {
        1
    } else {
        (((duration * fps - 1e-6).ceil()) as u64).max(1)
    }
}
pub(crate) fn resolve_key_frame_interval(settings: &ExportSettings, _plan: &ExportPlan) -> f64 {
    settings.key_frame_interval.unwrap_or(2.0).max(0.25)
}
pub(crate) fn resolve_audio_settings(settings: &ExportSettings) -> ResolvedAudioSettings {
    let audio = settings.audio_settings.unwrap_or_default();
    let channels = audio.channels.map_or(2, |c| c.clamp(1, 8));
    let bitrate = audio
        .bitrate
        .map_or(if channels == 1 { 128_000 } else { 192_000 }, |b| {
            b.clamp(32_000, 512_000)
        });
    let bounded = |v: Option<f64>, d: f64, lo: f64, hi: f64| clamp(finite(v, d), lo, hi);
    ResolvedAudioSettings {
        enabled: settings.audio.unwrap_or(true),
        bitrate,
        sample_rate: audio
            .sample_rate
            .map_or(48_000, |r| r.clamp(8_000, 192_000)),
        channels,
        master_volume: bounded(audio.master_volume, 1.0, 0.0, 8.0),
        chunk_seconds: bounded(audio.chunk_seconds, 0.5, 0.05, 10.0),
        decode_seconds: bounded(audio.decode_seconds, 8.0, 0.25, 30.0),
    }
}
pub(crate) fn has_audible_audio(project: &Project, start: f64, end: f64) -> bool {
    end > start
        && !ezdit_audio::plan::plan_audio_window(project, start, end - start)
            .clips
            .is_empty()
}
fn centred_crop(sw: f64, sh: f64, aspect: f64) -> CropBox {
    let (w, h) = reframe_size(sw, sh, aspect);
    let fitted = fit_crop_to_source(w * sw, h * sh, sw, sh);
    CropBox {
        x: (sw - fitted.0) / 2.0,
        y: (sh - fitted.1) / 2.0,
        width: fitted.0,
        height: fitted.1,
    }
}
fn fit_crop_to_source(w0: f64, h0: f64, sw: f64, sh: f64) -> (f64, f64) {
    let aspect = if h0 > 0.0 { w0 / h0 } else { 1.0 };
    let (mut w, mut h) = (w0.max(2.0), h0.max(2.0));
    (w, h) = if w / h > aspect {
        (h * aspect, h)
    } else {
        (w, w / aspect)
    };
    (w, h) = if w > sw { (sw, sw / aspect) } else { (w, h) };
    (w, h) = if h > sh { (h * aspect, sh) } else { (w, h) };
    (w.max(1.0), h.max(1.0))
}
fn sampler(project: &Project, aspect: f64, keyframes: Option<&[ReframeKeyframe]>) -> CropSampler {
    let source_width = f64::from(project.canvas.width.max(1));
    let source_height = f64::from(project.canvas.height.max(1));
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        source_width / source_height
    };
    let keyframes = keyframes.map(<[ReframeKeyframe]>::to_vec);
    let scratch = sample_reframe(&[], 0.0);
    CropSampler {
        source_width,
        source_height,
        aspect,
        keyframes,
        scratch,
    }
}
pub(crate) fn create_crop_sampler_for_aspect(
    project: &Project,
    aspect: f64,
    keyframes: Option<&[ReframeKeyframe]>,
) -> CropSampler {
    sampler(project, aspect, keyframes)
}
pub(crate) fn build_auto_reframe(
    zooms: Option<&[ZoomSegment]>,
    duration: f64,
    source_width: f64,
    source_height: f64,
    target_aspect: f64,
    sample_rate: f64,
) -> Vec<ReframeKeyframe> {
    let Some(zooms) = zooms.filter(|z| !z.is_empty()) else {
        return Vec::new();
    };
    if duration <= 0.0 {
        return Vec::new();
    }
    let (w, h) = reframe_size(source_width, source_height, target_aspect);
    let rate = clamp(sample_rate, 2.0, 120.0);
    let count = ((duration * rate).ceil() as usize + 1).max(2);
    let plan = ZoomPlan {
        segments: zooms.to_vec(),
        duration,
        ..ZoomPlan::default()
    };
    let (mut camera, mut frames) = (
        ezdit_autoedit::types::CameraState::default(),
        Vec::with_capacity(count),
    );
    for index in 0..count {
        let t = (index as f64 / rate).min(duration);
        camera_at(&plan, t, &mut camera);
        let (cx, cy) = if camera.scale > 1.02 {
            (camera.cx, camera.cy)
        } else {
            (0.5, 0.5)
        };
        frames.push(ReframeKeyframe { t, cx, cy, w, h });
    }
    frames
}
pub(crate) fn create_export_reframe(
    project: &Project,
    width: u32,
    height: u32,
    reframe: Option<&crate::ReframeChoice>,
) -> Option<Vec<ReframeKeyframe>> {
    match reframe {
        Some(crate::ReframeChoice::Mode(mode)) if mode == "auto" => {
            let aspect = f64::from(width.max(1)) / f64::from(height.max(1));
            let (sw, sh) = (
                f64::from(project.canvas.width.max(1)),
                f64::from(project.canvas.height.max(1)),
            );
            let frames = build_auto_reframe(
                project.zooms.as_deref(),
                project.duration(),
                sw,
                sh,
                aspect,
                10.0,
            );
            (!frames.is_empty()).then_some(frames)
        }
        Some(crate::ReframeChoice::Keyframes(frames)) => Some(frames.clone()),
        _ => None,
    }
}
fn round_kbps(bits: f64) -> u64 {
    ((bits / 1000.0).round() as u64) * 1000
}
pub(crate) fn estimate_video_bitrate(
    width: u32,
    height: u32,
    fps: f64,
    quality: ExportQuality,
) -> u64 {
    use ExportQuality::{Balanced, Best, Draft, High, Low, Medium, VeryHigh};
    let bpp = match quality {
        Low | Draft => BITS_PER_PIXEL_LOW,
        Medium => BITS_PER_PIXEL_MEDIUM,
        Balanced | High => BITS_PER_PIXEL_HIGH,
        VeryHigh | Best => BITS_PER_PIXEL_VERY_HIGH,
    };
    let raw = f64::from(width.max(1)) * f64::from(height.max(1)) * fps.max(1.0) * bpp;
    round_kbps(clamp(raw, MIN_VIDEO_BITRATE, MAX_VIDEO_BITRATE))
}
pub(crate) fn resolve_video_bitrate(
    br: Option<u64>,
    w: u32,
    h: u32,
    fps: f64,
    q: ExportQuality,
) -> u64 {
    match br {
        Some(b) if b > 0 => round_kbps((b as f64).clamp(100_000.0, MAX_VIDEO_BITRATE)),
        _ => estimate_video_bitrate(w, h, fps, q),
    }
}
pub(crate) fn estimate_export_bytes(
    video_bitrate: u64,
    audio_bitrate: u64,
    duration: f64,
    audio: bool,
) -> u64 {
    let bits = video_bitrate.saturating_add(if audio { audio_bitrate } else { 0 });
    (((bits as f64 / 8.0) * duration.max(0.0) * 1.02).ceil() as u64).saturating_add(128 * 1024)
}
pub(crate) fn capability_options(
    plan: &ExportPlan,
    settings: &ExportSettings,
) -> CapabilityOptions {
    serde_json::from_value(serde_json::json!({"width": plan.width, "height": plan.height, "fps": plan.fps, "bitrate": plan.video_bitrate, "format": settings.format, "quality": settings.quality, "hardwareAcceleration": settings.hardware_acceleration, "audio": plan.audio, "audioBitrate": plan.audio_bitrate, "audioSampleRate": plan.audio_sample_rate, "audioChannels": plan.audio_channels, "keyFrameInterval": settings.key_frame_interval})).unwrap_or_default()
}
pub(crate) const GIF_MAX_FPS: f64 = 15.0;
pub(crate) const GIF_MAX_LONG_EDGE: u32 = 1280;
pub(crate) fn cap_gif_size(width: u32, height: u32) -> (u32, u32) {
    let long_edge = width.max(height);
    if long_edge <= GIF_MAX_LONG_EDGE {
        return (width, height);
    }
    let scale = f64::from(GIF_MAX_LONG_EDGE) / f64::from(long_edge);
    (
        round_dimension(f64::from(width) * scale),
        round_dimension(f64::from(height) * scale),
    )
}
/// Builds a concrete export plan from a project and user settings.
pub fn plan_export(
    project: &Project,
    settings: &ExportSettings,
) -> Result<ExportPlan, ExportError> {
    let container = match settings.format {
        Some(ExportFormat::Gif) => ExportContainer::Gif,
        Some(ExportFormat::Webm) => ExportContainer::Webm,
        _ => ExportContainer::Mp4,
    };
    let is_gif = container == ExportContainer::Gif;
    let size = resolve_export_size(project, settings);
    let (width, height) = if is_gif {
        cap_gif_size(size.width, size.height)
    } else {
        (size.width, size.height)
    };
    let aspect = f64::from(width.max(1)) / f64::from(height.max(1));
    let size = ExportSize {
        width,
        height,
        aspect,
    };
    let range = resolve_export_range(project, settings.range)?;
    let fps = normalize_fps(settings.fps, project.canvas.fps)?;
    let fps = if is_gif { fps.min(GIF_MAX_FPS) } else { fps };
    let audio_settings = resolve_audio_settings(settings);
    let audio =
        !is_gif && audio_settings.enabled && has_audible_audio(project, range.start, range.end);
    let quality = settings.quality.unwrap_or_default();
    let video_bitrate =
        resolve_video_bitrate(settings.bitrate, size.width, size.height, fps, quality);
    let reframe =
        create_export_reframe(project, size.width, size.height, settings.reframe.as_ref());
    let mut crop_sampler = create_crop_sampler_for_aspect(project, size.aspect, reframe.as_deref());
    let crop = crop_sampler.sample(range.start);
    let frames = frame_count(range.duration, fps);
    let estimated =
        estimate_export_bytes(video_bitrate, audio_settings.bitrate, range.duration, audio);
    Ok(ExportPlan {
        width: size.width,
        height: size.height,
        aspect: size.aspect,
        start: range.start,
        end: range.end,
        duration: range.duration,
        fps,
        frames,
        frame_duration: 1.0 / fps,
        reframe,
        crop,
        container,
        video_codec: None,
        audio_codec: None,
        audio,
        video_bitrate,
        audio_bitrate: audio_settings.bitrate,
        audio_sample_rate: audio_settings.sample_rate,
        audio_channels: audio_settings.channels,
        estimated_bytes: estimated,
    })
}
pub(crate) fn apply_codec_selection(
    plan: &ExportPlan,
    selection: &crate::ProbedCodecPlan,
) -> ExportPlan {
    let mut next = plan.clone();
    let audio = plan.audio && selection.audio_codec.is_some();
    next.container = selection.container;
    next.video_codec = Some(selection.video_codec.clone());
    next.audio_codec = audio.then(|| selection.audio_codec.clone()).flatten();
    if selection.audio_codec.as_deref() == Some("opus") {
        next.audio_sample_rate = 48_000;
    }
    next.audio = audio;
    next.estimated_bytes =
        estimate_export_bytes(next.video_bitrate, next.audio_bitrate, next.duration, audio);
    next
}
/// Builds a safe default export filename with the container extension.
pub fn export_filename(project_name: &str, container: ExportContainer) -> String {
    let mapped: String = sanitize_stem(project_name)
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let stem = mapped.trim_matches('-');
    let stem = if stem.is_empty() { "export" } else { stem };
    let base: String = stem.chars().take(80).collect();
    format!("{base}.{}", container_extension(container))
}
pub(crate) fn ensure_export_extension(name: &str, container: ExportContainer) -> String {
    let lower = name.to_ascii_lowercase();
    let known = [".mp4", ".webm", ".mov", ".mkv", ".gif"];
    let strip = known.iter().any(|s| lower.ends_with(s));
    let base = if strip {
        name.rsplit_once('.').map_or(name, |(b, _)| b)
    } else {
        name
    };
    format!("{base}.{}", container_extension(container))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn project() -> Project {
        Project::blank(ezdit_core::ProjectId::from("test"), "My Demo")
    }
    fn clip(id: &str, start: f64, duration: f64) -> ezdit_model::Clip {
        let mut c = ezdit_model::create_demo_project()
            .find_clip(&ezdit_core::ClipId::from("clip-screen"))
            .expect("demo clip")
            .clone();
        c.id = ezdit_core::ClipId::from(id);
        c.name = id.to_owned();
        c.kind = ezdit_model::ClipKind::Screen;
        c.start = start;
        c.duration = duration;
        c.source_in = 0.0;
        c.media_id = Some(ezdit_core::AssetId::from("asset"));
        c.volume = 1.0;
        c.muted = false;
        c
    }
    fn project_with_clip(duration: f64) -> Project {
        let mut project = project();
        let mut track = ezdit_model::create_demo_project()
            .tracks
            .first()
            .expect("demo track")
            .clone();
        track.clips = vec![clip("c", 0.0, duration)];
        project.tracks = vec![track];
        project
    }
    #[test]
    fn size_resolution_rounds_and_derives() {
        let p = project();
        let s1: ExportSettings =
            serde_json::from_value(serde_json::json!({"width": 1919, "height": 1081}))
                .expect("settings");
        let z1 = resolve_export_size(&p, &s1);
        assert_eq!((z1.width, z1.height), (1916, 1080));
        let s3: ExportSettings =
            serde_json::from_value(serde_json::json!({"resolution": "1080p", "aspect": "9:16"}))
                .expect("settings");
        let z3 = resolve_export_size(&p, &s3);
        assert_eq!((z3.width, z3.height), (1080, 1920));

        assert_eq!(frame_count(1.0, 60.0), 60);
        assert_eq!(frame_count(1.0 / 60.0, 60.0), 1);
        assert_eq!(frame_count(0.0, 60.0), 1);

        let proj = project_with_clip(2.0);
        let range = crate::ExportRange {
            start: Some(-5.0),
            end: Some(99.0),
        };
        let range = resolve_export_range(&proj, Some(range)).expect("valid range");
        assert!((range.start - 0.0).abs() < 1e-9);
        assert!((range.end - 2.0).abs() < 1e-9);
        let empty = crate::ExportRange {
            start: Some(1.0),
            end: Some(1.0),
        };
        let error = resolve_export_range(&proj, Some(empty)).expect_err("empty range");
        assert_eq!(error.to_string(), "The export range is empty.");

        let hi = estimate_video_bitrate(1920, 1080, 60.0, ExportQuality::High);
        let lo = estimate_video_bitrate(1920, 1080, 60.0, ExportQuality::Low);
        assert!(hi > lo);
        let resolved = resolve_video_bitrate(Some(12_000_000), 1280, 720, 30.0, ExportQuality::Low);
        assert_eq!(resolved, 12_000_000);

        let name = export_filename("Demo — Ship faster", ExportContainer::Mp4);
        assert_eq!(name, "Demo---Ship-faster.mp4");
        let forced = ensure_export_extension("clip.mov", ExportContainer::Webm);
        assert_eq!(forced, "clip.webm");

        let mut project = project();
        let segment: ZoomSegment = serde_json::from_str(r#"{"id":"z1","start":0.0,"end":2.0,"scale":2.0,"focus":{"mode":"fixed","x":0.25,"y":0.75},"rampIn":0.01,"rampOut":0.01}"#).expect("zoom segment");
        project.zooms = Some(vec![segment]);
        let frames = build_auto_reframe(
            project.zooms.as_deref(),
            2.0,
            1920.0,
            1080.0,
            9.0 / 16.0,
            10.0,
        );
        assert!(!frames.is_empty());
        let middle = frames.get(frames.len() / 2).expect("middle frame");
        assert!(middle.cx < 0.5);

        let project = project_with_clip(2.0);
        let settings: ExportSettings = serde_json::from_value(serde_json::json!({"width": 3840, "height": 2160, "fps": 60.0, "format": "gif", "audio": true})).expect("settings");
        let plan = plan_export(&project, &settings).expect("gif plan");
        assert_eq!(plan.container, ExportContainer::Gif);
        assert_eq!(plan.fps, GIF_MAX_FPS);
        assert_eq!((plan.width, plan.height), (1280, 720));
        assert!(!plan.audio);
        assert_eq!(cap_gif_size(320, 180), (320, 180));
        let gif_name = export_filename("Demo", ExportContainer::Gif);
        assert_eq!(gif_name, "Demo.gif");
        let forced = ensure_export_extension("clip.mp4", ExportContainer::Gif);
        assert_eq!(forced, "clip.gif");
    }
}
