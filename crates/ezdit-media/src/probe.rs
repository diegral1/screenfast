//! Container and track probing with FFmpeg.
use crate::ff;
use crate::image_source;
use crate::media_kind;
use crate::{AssetMetadata, MediaError, MediaKind};
use ffmpeg_next as ffmpeg;
use ffmpeg_next::format::stream::Stream;
use ffmpeg_next::media::Type;
use std::path::Path;
const FPS_SAMPLE_PACKETS: usize = 96;
pub(crate) fn probe_file(path: &Path) -> Result<AssetMetadata, MediaError> {
    let kind = media_kind::guess_from_path(path);
    if kind == Some(MediaKind::Image) {
        return image_source::probe_image(path);
    }
    if kind.is_none() {
        return Err(MediaError::unsupported(path));
    }
    let mut input = ff::open(path)?;
    let video = input.streams().best(Type::Video).map(StreamInfo::read);
    let audio = input.streams().best(Type::Audio).map(StreamInfo::read);
    if video.is_none() && audio.is_none() {
        return Err(MediaError::unsupported(path));
    }
    let container_duration = input.duration().max(0) as f64 / 1_000_000.0;
    let mut m = AssetMetadata::image(0, 0, media_kind::mime_for_path(path));
    m.kind = if video.is_some() {
        MediaKind::Video
    } else {
        MediaKind::Audio
    };
    m.has_video = video.is_some();
    m.has_audio = audio.is_some();
    m.file_size = std::fs::metadata(path).map(|v| v.len()).unwrap_or(0);
    if let Some(v) = &video {
        let d = ffmpeg::codec::context::Context::from_parameters(v.parameters.clone())
            .and_then(|c| c.decoder().video())
            .map_err(|e| MediaError::open(path, e))?;
        m.width = d.width();
        m.height = d.height();
        m.rotation = v.rotation;
        m.video_codec = Some(v.codec_name.clone());
        m.fps = packet_fps(&mut input, v.index, v.time_base).or_else(|| rational_fps(v.rate));
        m.duration = v.duration_seconds;
        if v.bit_rate > 0 {
            m.bitrate = Some(v.bit_rate as f64);
        }
    }
    if let Some(a) = &audio {
        if let Ok(d) = ffmpeg::codec::context::Context::from_parameters(a.parameters.clone())
            .and_then(|c| c.decoder().audio())
        {
            m.sample_rate = Some(d.rate());
            m.channels = Some(u32::from(d.channels()));
        }
        m.audio_codec = Some(a.codec_name.clone());
        m.duration = m.duration.max(a.duration_seconds);
        if m.bitrate.is_none() && a.bit_rate > 0 {
            m.bitrate = Some(a.bit_rate as f64);
        }
    }
    if m.duration.is_nan() || m.duration <= 0.0 {
        m.duration = container_duration.max(0.0);
    }
    if (m.duration.is_nan() || m.duration <= 0.0) && m.has_video {
        return Err(MediaError::unsupported(path));
    }
    if m.bitrate.is_none() && input.bit_rate() > 0 {
        m.bitrate = Some(input.bit_rate() as f64);
    }
    Ok(m)
}
struct StreamInfo {
    index: usize,
    time_base: f64,
    duration_seconds: f64,
    rate: Option<f64>,
    rotation: u32,
    codec_name: String,
    bit_rate: i64,
    parameters: ffmpeg::codec::Parameters,
}
impl StreamInfo {
    fn read(s: Stream<'_>) -> Self {
        let tb = f64::from(s.time_base());
        let parameters = s.parameters();
        Self {
            index: s.index(),
            time_base: tb,
            duration_seconds: (s.duration().max(0) as f64 * tb).max(0.0),
            rate: rational_fps(Some(f64::from(s.avg_frame_rate()))),
            rotation: display_rotation(&s)
                .or_else(|| metadata_rotation(&s))
                .unwrap_or(0),
            codec_name: parameters.id().name().to_owned(),
            bit_rate: parameters.bit_rate(),
            parameters,
        }
    }
}
fn rational_fps(rate: Option<f64>) -> Option<f64> {
    rate.filter(|v| v.is_finite() && *v > 0.0)
}
fn packet_fps(input: &mut ffmpeg::format::context::Input, idx: usize, tb: f64) -> Option<f64> {
    let mut times = Vec::with_capacity(FPS_SAMPLE_PACKETS);
    for (stream, packet) in input.packets() {
        if stream.index() == idx
            && let Some(pts) = packet.pts().or_else(|| packet.dts())
        {
            times.push(pts as f64 * tb);
            if times.len() >= FPS_SAMPLE_PACKETS {
                break;
            }
        }
    }
    if times.len() < 2 {
        return None;
    }
    times.sort_by(f64::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let mut deltas: Vec<f64> = times
        .windows(2)
        .map(|p| p[1] - p[0])
        .filter(|d| *d > 1e-6)
        .collect();
    if deltas.is_empty() {
        return None;
    }
    deltas.sort_by(f64::total_cmp);
    let median = deltas[deltas.len() / 2];
    (median > 0.0).then_some(1.0 / median)
}
fn display_rotation(s: &Stream<'_>) -> Option<u32> {
    for side in s.side_data() {
        if side.kind() != ffmpeg::codec::packet::side_data::Type::DisplayMatrix {
            continue;
        }
        let data = side.data();
        if data.len() < 36 {
            continue;
        }
        let mut m = [0_i32; 9];
        for (i, v) in m.iter_mut().enumerate() {
            let b = data.get(i * 4..i * 4 + 4)?;
            *v = i32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
        }
        return Some(normalize_rotation(
            (-(m[1] as f64).atan2(m[0] as f64).to_degrees()).rem_euclid(360.0),
        ));
    }
    None
}
fn metadata_rotation(s: &Stream<'_>) -> Option<u32> {
    Some(normalize_rotation(
        s.metadata().get("rotate")?.parse::<f64>().ok()?,
    ))
}
pub(crate) fn normalize_rotation(degrees: f64) -> u32 {
    if !degrees.is_finite() {
        return 0;
    }
    u32::try_from(((degrees / 90.0).round() as i64 * 90).rem_euclid(360)).unwrap_or(0)
}
