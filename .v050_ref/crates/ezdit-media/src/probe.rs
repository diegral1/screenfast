//! Container and track probing with FFmpeg.

use crate::image_source;
use crate::media_kind;
use crate::{AssetMetadata, MediaError, MediaKind};
use ffmpeg_next as ffmpeg;
use ffmpeg_next::format::stream::Stream;
use ffmpeg_next::media::Type;
use std::path::Path;

const FPS_SAMPLE_PACKETS: usize = 96;

/// Probes a file without keeping it open or decoding whole frames.
pub(crate) fn probe_file(path: &Path) -> Result<AssetMetadata, MediaError> {
    let kind = media_kind::guess_from_path(path);
    if kind == Some(MediaKind::Image) {
        return image_source::probe_image(path);
    }
    if kind.is_none() {
        return Err(MediaError::Unsupported {
            path: path.display().to_string(),
        });
    }

    ffmpeg::init().map_err(|error| MediaError::open(path, error))?;
    let mut input = ffmpeg::format::input(path).map_err(|error| MediaError::open(path, error))?;

    let video = best_stream(&input, Type::Video).map(StreamInfo::read);
    let audio = best_stream(&input, Type::Audio).map(StreamInfo::read);
    if video.is_none() && audio.is_none() {
        return Err(MediaError::Unsupported {
            path: path.display().to_string(),
        });
    }

    let file_size = std::fs::metadata(path)
        .map(|value| value.len())
        .unwrap_or(0);
    let mime_type = media_kind::mime_for_path(path).to_owned();
    let container_duration = input.duration().max(0) as f64 / 1_000_000.0;

    let mut metadata = AssetMetadata {
        kind: if video.is_some() {
            MediaKind::Video
        } else {
            MediaKind::Audio
        },
        duration: 0.0,
        width: 0,
        height: 0,
        fps: None,
        video_codec: None,
        audio_codec: None,
        has_video: video.is_some(),
        has_audio: audio.is_some(),
        rotation: 0,
        sample_rate: None,
        channels: None,
        bitrate: None,
        file_size,
        mime_type,
    };

    if let Some(video) = &video {
        let decoder =
            ffmpeg_next::codec::context::Context::from_parameters(video.parameters.clone())
                .map_err(|error| MediaError::open(path, error))?
                .decoder()
                .video()
                .map_err(|error| MediaError::open(path, error))?;
        metadata.width = decoder.width();
        metadata.height = decoder.height();
        metadata.rotation = video.rotation;
        metadata.video_codec = Some(video.codec_name.clone());
        metadata.fps = packet_fps(&mut input, video.index, video.time_base)
            .or_else(|| rational_fps(video.rate));
        metadata.duration = video.duration_seconds;
        if video.bit_rate > 0 {
            metadata.bitrate = Some(video.bit_rate as f64);
        }
    }

    if let Some(audio) = &audio {
        if let Ok(decoder) =
            ffmpeg_next::codec::context::Context::from_parameters(audio.parameters.clone())
                .and_then(|context| context.decoder().audio())
        {
            metadata.sample_rate = Some(decoder.rate());
            metadata.channels = Some(u32::from(decoder.channels()));
        }
        metadata.audio_codec = Some(audio.codec_name.clone());
        metadata.duration = metadata.duration.max(audio.duration_seconds);
        if metadata.bitrate.is_none() && audio.bit_rate > 0 {
            metadata.bitrate = Some(audio.bit_rate as f64);
        }
    }

    if metadata.duration.is_nan() || metadata.duration <= 0.0 {
        metadata.duration = container_duration.max(0.0);
    }
    if (metadata.duration.is_nan() || metadata.duration <= 0.0) && metadata.has_video {
        return Err(MediaError::Unsupported {
            path: path.display().to_string(),
        });
    }
    if metadata.bitrate.is_none() {
        let bit_rate = input.bit_rate();
        if bit_rate > 0 {
            metadata.bitrate = Some(bit_rate as f64);
        }
    }

    Ok(metadata)
}

struct StreamInfo {
    index: usize,
    time_base: f64,
    duration_seconds: f64,
    rate: Option<f64>,
    rotation: u32,
    codec_name: String,
    bit_rate: i64,
    parameters: ffmpeg_next::codec::Parameters,
}

impl StreamInfo {
    fn read(stream: Stream<'_>) -> Self {
        let time_base = f64::from(stream.time_base());
        let rate = rational_fps(Some(f64::from(stream.avg_frame_rate())));
        let duration_seconds = (stream.duration().max(0) as f64 * time_base).max(0.0);
        let rotation = display_rotation(&stream)
            .or_else(|| metadata_rotation(&stream))
            .unwrap_or(0);
        let parameters = stream.parameters();
        let codec_name = parameters.id().name().to_owned();
        let bit_rate = parameters.bit_rate();
        Self {
            index: stream.index(),
            time_base,
            duration_seconds,
            rate,
            rotation,
            codec_name,
            bit_rate,
            parameters,
        }
    }
}

fn best_stream<'a>(input: &'a ffmpeg::format::context::Input, kind: Type) -> Option<Stream<'a>> {
    input.streams().best(kind)
}

fn rational_fps(rate: Option<f64>) -> Option<f64> {
    rate.filter(|value| value.is_finite() && *value > 0.0)
}

/// Estimates the frame rate from packet timestamps (median inter-frame delta).
fn packet_fps(
    input: &mut ffmpeg::format::context::Input,
    stream_index: usize,
    time_base: f64,
) -> Option<f64> {
    let mut times = Vec::with_capacity(FPS_SAMPLE_PACKETS);
    for (stream, packet) in input.packets() {
        if stream.index() != stream_index {
            continue;
        }
        if let Some(pts) = packet.pts().or_else(|| packet.dts()) {
            times.push(pts as f64 * time_base);
            if times.len() >= FPS_SAMPLE_PACKETS {
                break;
            }
        }
    }
    if times.len() < 2 {
        return None;
    }
    times.sort_by(|left, right| left.total_cmp(right));
    times.dedup_by(|left, right| (*left - *right).abs() < 1e-6);

    let mut deltas: Vec<f64> = times
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|delta| *delta > 1e-6)
        .collect();
    if deltas.is_empty() {
        return None;
    }
    deltas.sort_by(|left, right| left.total_cmp(right));
    let median = deltas[deltas.len() / 2];
    if median > 0.0 {
        Some(1.0 / median)
    } else {
        None
    }
}

/// Reads the MP4 display matrix and snaps it to a clockwise 0/90/180/270 rotation.
fn display_rotation(stream: &Stream<'_>) -> Option<u32> {
    for side_data in stream.side_data() {
        if side_data.kind() != ffmpeg_next::codec::packet::side_data::Type::DisplayMatrix {
            continue;
        }
        let data = side_data.data();
        if data.len() < 36 {
            continue;
        }
        let mut matrix = [0_i32; 9];
        for (index, value) in matrix.iter_mut().enumerate() {
            let start = index * 4;
            let bytes = data.get(start..start + 4)?;
            *value = i32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        }
        let degrees = (matrix[1] as f64).atan2(matrix[0] as f64).to_degrees();
        let clockwise = (-degrees).rem_euclid(360.0);
        return Some(normalize_rotation(clockwise));
    }
    None
}

fn metadata_rotation(stream: &Stream<'_>) -> Option<u32> {
    let metadata = stream.metadata();
    let value = metadata.get("rotate")?;
    Some(normalize_rotation(value.parse::<f64>().ok()?))
}

/// Snaps any angle to the closest display rotation.
#[must_use]
pub(crate) fn normalize_rotation(degrees: f64) -> u32 {
    if !degrees.is_finite() {
        return 0;
    }
    let snapped = ((degrees / 90.0).round() as i64 * 90).rem_euclid(360);
    u32::try_from(snapped).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_snaps_to_right_angles() {
        assert_eq!(normalize_rotation(0.0), 0);
        assert_eq!(normalize_rotation(91.0), 90);
        assert_eq!(normalize_rotation(179.0), 180);
        assert_eq!(normalize_rotation(-90.0), 270);
        assert_eq!(normalize_rotation(450.0), 90);
        assert_eq!(normalize_rotation(f64::NAN), 0);
    }
}
