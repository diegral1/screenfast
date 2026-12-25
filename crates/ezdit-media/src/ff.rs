//! Shared FFmpeg open/stream helpers for decode, audio and probe.
use crate::MediaError;
use ffmpeg_next as ffmpeg;
use std::path::Path;
pub(crate) struct BestStream {
    pub index: usize,
    pub time_base: f64,
    pub start_offset: f64,
    pub parameters: ffmpeg::codec::Parameters,
}
pub(crate) fn open(path: &Path) -> Result<ffmpeg::format::context::Input, MediaError> {
    ffmpeg::init().map_err(|error| MediaError::open(path, error))?;
    ffmpeg::format::input(path).map_err(|error| MediaError::open(path, error))
}
pub(crate) fn open_input(
    path: &Path,
    kind: ffmpeg::media::Type,
) -> Result<(ffmpeg::format::context::Input, BestStream), MediaError> {
    let input = open(path)?;
    let name = path.display().to_string();
    let stream = input.streams().best(kind).ok_or_else(|| match kind {
        ffmpeg::media::Type::Audio => MediaError::NoAudio { name: name.clone() },
        _ => MediaError::NoVideo { name },
    })?;
    let time_base = f64::from(stream.time_base());
    let best = BestStream {
        index: stream.index(),
        time_base,
        start_offset: stream.start_time().max(0) as f64 * time_base,
        parameters: stream.parameters(),
    };
    Ok((input, best))
}
pub(crate) fn is_again(error: &ffmpeg::Error) -> bool {
    matches!(error, ffmpeg::Error::Other { errno } if *errno == ffmpeg::util::error::EAGAIN)
}
