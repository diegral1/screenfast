//! Per-asset FFmpeg decoder workers: one thread owns each demuxer+decoder.
use crate::color::ColorInfo;
use crate::ff;
use crate::frame_math::{FrameSpan, frame_covers};
use crate::{FramePixels, MediaError};
use ffmpeg_next as ffmpeg;
use ffmpeg_next::format::Pixel;
use ffmpeg_next::software::scaling::{Context as Scaler, Flags};
use ffmpeg_next::util::frame::video::Video;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread::{self, JoinHandle};
pub(crate) const MAX_SEQUENTIAL_GAP: f64 = 2.0;
const MAX_ADVANCE_FRAMES: usize = 64;
const RETAINED_PREFETCH_FRAMES: usize = 16;
#[derive(Clone, Debug)]
pub(crate) struct DecodedFrame {
    pub timestamp: f64,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<FramePixels>,
    pub color: ColorInfo,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SeekMode {
    Exact,
    Keyframe,
}
enum Command {
    Frame(f64, SeekMode, SyncSender<Result<DecodedFrame, MediaError>>),
    PreviewBatch(
        f64,
        f64,
        f64,
        usize,
        SyncSender<Result<Vec<DecodedFrame>, MediaError>>,
    ),
    Prefetch(
        f64,
        usize,
        SyncSender<Result<Vec<DecodedFrame>, MediaError>>,
    ),
    #[cfg(test)]
    SeekCount(SyncSender<u64>),
    Stop,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrameAtPlan {
    RepeatCurrent,
    Retained,
    Advance,
    Seek,
}
pub(crate) fn plan_frame_at(last: Option<FrameSpan>, retained: bool, target: f64) -> FrameAtPlan {
    if last.is_some_and(|s| frame_covers(s, target)) {
        return FrameAtPlan::RepeatCurrent;
    }
    if retained {
        return FrameAtPlan::Retained;
    }
    if let Some(s) = last {
        let end = s.timestamp + s.duration.max(0.0);
        if target >= s.timestamp && target <= end + MAX_SEQUENTIAL_GAP {
            return FrameAtPlan::Advance;
        }
    }
    FrameAtPlan::Seek
}
fn span(ts: f64, dur: f64) -> FrameSpan {
    FrameSpan {
        timestamp: ts,
        duration: dur,
    }
}
pub(crate) struct DecodeWorker {
    sender: Sender<Command>,
    handle: Option<JoinHandle<()>>,
}
impl DecodeWorker {
    pub(crate) fn spawn(
        path: PathBuf,
        duration: f64,
        fps: f64,
        w: u32,
        h: u32,
    ) -> Result<Self, MediaError> {
        Self::spawn_sized(path, duration, fps, w, h, None)
    }
    pub(crate) fn spawn_sized(
        path: PathBuf,
        duration: f64,
        fps: f64,
        w: u32,
        h: u32,
        out: Option<(u32, u32)>,
    ) -> Result<Self, MediaError> {
        let (sender, receiver) = mpsc::channel();
        let thread_path = path.clone();
        let handle = thread::Builder::new()
            .name(format!("ezdit-decode-{}", path.display()))
            .spawn(move || match VideoSession::open(&thread_path, duration, fps, w, h, out) {
                Ok(session) => run(session, receiver),
                Err(error) => tracing::error!(path = %thread_path.display(), %error, "could not open the media decoder"),
            })
            .map_err(|e| MediaError::open(&path, e))?;
        Ok(Self {
            sender,
            handle: Some(handle),
        })
    }
    pub(crate) fn frame(&self, time: f64, mode: SeekMode) -> Result<DecodedFrame, MediaError> {
        self.roundtrip(time, |reply| Command::Frame(time, mode, reply))
    }
    pub(crate) fn preview_batch(
        &self,
        start: f64,
        horizon: f64,
        min_keep: f64,
        max: usize,
    ) -> Result<Vec<DecodedFrame>, MediaError> {
        self.roundtrip(start, |reply| {
            Command::PreviewBatch(start, horizon, min_keep, max, reply)
        })
    }
    pub(crate) fn prefetch(
        &self,
        from: f64,
        count: usize,
    ) -> Result<Vec<DecodedFrame>, MediaError> {
        self.roundtrip(from, |reply| Command::Prefetch(from, count, reply))
    }
    #[cfg(test)]
    pub(crate) fn seek_count(&self) -> u64 {
        let (reply, answer) = mpsc::sync_channel(1);
        if self.send(Command::SeekCount(reply)).is_err() {
            return 0;
        }
        answer.recv().unwrap_or(0)
    }
    fn roundtrip<T>(
        &self,
        time: f64,
        make: impl FnOnce(SyncSender<Result<T, MediaError>>) -> Command,
    ) -> Result<T, MediaError> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.send(make(reply))?;
        answer
            .recv()
            .map_err(|_| MediaError::decode(time, "The decoder stopped unexpectedly."))?
    }
    fn send(&self, command: Command) -> Result<(), MediaError> {
        self.sender
            .send(command)
            .map_err(|_| MediaError::decode(0.0, "The decoder is no longer running."))
    }
}
impl Drop for DecodeWorker {
    fn drop(&mut self) {
        let _ = self.sender.send(Command::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
fn run(mut session: VideoSession, receiver: Receiver<Command>) {
    while let Ok(command) = receiver.recv() {
        match command {
            Command::Frame(time, mode, reply) => {
                let r = match mode {
                    SeekMode::Exact => session.frame_at(time),
                    SeekMode::Keyframe => session.keyframe_at(time),
                };
                let _ = reply.send(r);
            }
            Command::PreviewBatch(start, horizon, min_keep, max, reply) => {
                let _ = reply.send(session.playback_batch(start, horizon, min_keep, max));
            }
            Command::Prefetch(from, count, reply) => {
                let _ = reply.send(session.prefetch(from, count));
            }
            #[cfg(test)]
            Command::SeekCount(reply) => {
                let _ = reply.send(session.seeks);
            }
            Command::Stop => break,
        }
    }
}
struct VideoSession {
    input: ffmpeg::format::context::Input,
    decoder: ffmpeg::decoder::Video,
    scaler: Option<Scaler>,
    scaler_key: Option<(Pixel, u32, u32, u32, u32)>,
    converted: Video,
    stream_index: usize,
    time_base: f64,
    start_offset: f64,
    decoded: Video,
    incoming: Video,
    decoded_valid: bool,
    eof: bool,
    fps: f64,
    duration: f64,
    width: u32,
    height: u32,
    position: Option<f64>,
    last_span: Option<FrameSpan>,
    retained: VecDeque<DecodedFrame>,
    seeks: u64,
    scaled: Option<(u32, u32)>,
    pack_y: Vec<u8>,
    pack_uv: Vec<u8>,
}
impl VideoSession {
    fn open(
        path: &Path,
        duration: f64,
        fps: f64,
        w: u32,
        h: u32,
        scaled: Option<(u32, u32)>,
    ) -> Result<Self, MediaError> {
        let (input, best) = ff::open_input(path, ffmpeg::media::Type::Video)?;
        let decoder = open_decoder(best.parameters, path, w, h, fps)?;
        let (width, height) = (decoder.width() & !1, decoder.height() & !1);
        if width == 0 || height == 0 {
            return Err(MediaError::unsupported(path));
        }
        let fps = if fps.is_finite() && fps > 0.0 {
            fps
        } else {
            decoder
                .frame_rate()
                .map(f64::from)
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(30.0)
        };
        Ok(Self {
            input,
            decoder,
            scaler: None,
            scaler_key: None,
            converted: Video::empty(),
            stream_index: best.index,
            time_base: best.time_base,
            start_offset: best.start_offset,
            decoded: Video::empty(),
            incoming: Video::empty(),
            decoded_valid: false,
            eof: false,
            fps,
            duration,
            width,
            height,
            position: None,
            last_span: None,
            retained: VecDeque::new(),
            seeks: 0,
            scaled,
            pack_y: Vec::new(),
            pack_uv: Vec::new(),
        })
    }
    fn playback_batch(
        &mut self,
        start: f64,
        horizon: f64,
        min_keep: f64,
        max: usize,
    ) -> Result<Vec<DecodedFrame>, MediaError> {
        let limit = max.clamp(1, MAX_ADVANCE_FRAMES);
        let sequential = self
            .position
            .is_some_and(|p| start >= p - 1e-3 && start <= p + MAX_SEQUENTIAL_GAP);
        let mut frames = Vec::with_capacity(limit);
        if !sequential {
            let first = self.frame_at(start)?;
            let last_ts = first.timestamp + first.duration;
            frames.push(first);
            if last_ts >= horizon {
                return Ok(frames);
            }
        }
        let mut catchup = 0usize;
        while frames.len() < limit {
            let Some((ts, dur)) = self.receive_frame()? else {
                break;
            };
            self.position = Some(ts);
            if ts + dur < min_keep && catchup < MAX_ADVANCE_FRAMES {
                catchup += 1;
                continue;
            }
            frames.push(self.convert(ts, dur)?);
            if ts + dur >= horizon {
                break;
            }
        }
        if frames.is_empty() && catchup > 0 {
            frames.push(self.convert(self.frame_timestamp(), self.frame_duration())?);
        }
        Ok(frames)
    }
    fn frame_at(&mut self, target: f64) -> Result<DecodedFrame, MediaError> {
        let retained_hit = self
            .retained
            .iter()
            .find(|f| frame_covers(span(f.timestamp, f.duration), target))
            .cloned();
        match plan_frame_at(self.last_span, retained_hit.is_some(), target) {
            FrameAtPlan::RepeatCurrent => match self.last_span.filter(|_| self.decoded_valid) {
                Some(s) => {
                    self.position = Some(s.timestamp);
                    self.convert(s.timestamp, s.duration)
                }
                None => self.seek_then_decode(target),
            },
            FrameAtPlan::Retained => retained_hit.map_or_else(|| self.seek_then_decode(target), Ok),
            FrameAtPlan::Advance => self.decode_until(target),
            FrameAtPlan::Seek => self.seek_then_decode(target),
        }
    }
    fn seek_then_decode(&mut self, target: f64) -> Result<DecodedFrame, MediaError> {
        self.seek_before(target)?;
        self.decode_until(target)
    }
    fn decode_until(&mut self, target: f64) -> Result<DecodedFrame, MediaError> {
        if self.decoded_valid
            && let Some(s) = self.last_span
            && frame_covers(s, target)
        {
            self.position = Some(s.timestamp);
            return self.convert(s.timestamp, s.duration);
        }
        let mut saw = false;
        loop {
            match self.receive_frame()? {
                Some((ts, dur)) => {
                    saw = true;
                    self.position = Some(ts);
                    if frame_covers(span(ts, dur), target) || ts >= target {
                        return self.convert(ts, dur);
                    }
                }
                None => {
                    if saw {
                        return self.convert(self.frame_timestamp(), self.frame_duration());
                    }
                    return Err(MediaError::decode(
                        target,
                        "No frame is available at this position.",
                    ));
                }
            }
        }
    }
    fn keyframe_at(&mut self, target: f64) -> Result<DecodedFrame, MediaError> {
        self.seek_before(target)?;
        self.next_frame()?
            .ok_or_else(|| MediaError::decode(target, "No keyframe is available at this position."))
    }
    fn prefetch(&mut self, from: f64, count: usize) -> Result<Vec<DecodedFrame>, MediaError> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let first = self.frame_at(from)?;
        let mut frames = Vec::with_capacity(count);
        let mut ts = first.timestamp + first.duration.max(1.0 / self.fps);
        frames.push(first);
        while frames.len() < count && ts < self.duration.max(0.0) {
            match self.next_frame()? {
                Some(f) => {
                    ts = f.timestamp + f.duration.max(1.0 / self.fps);
                    frames.push(f);
                }
                None => break,
            }
        }
        // Retain Arc clones (refcount only): a racing exact request inside this
        // batch must not seek back to reach it.
        for old in std::mem::take(&mut self.retained) {
            self.recycle(old);
        }
        self.retained = frames
            .iter()
            .take(RETAINED_PREFETCH_FRAMES)
            .cloned()
            .collect();
        Ok(frames)
    }
    fn recycle(&mut self, frame: DecodedFrame) {
        if self.pack_y.capacity() > 0 {
            return;
        }
        if let Ok(mut pixels) = Arc::try_unwrap(frame.pixels)
            && let FramePixels::Nv12 { y, uv, .. } = &mut pixels
        {
            self.pack_y = std::mem::take(y);
            self.pack_uv = std::mem::take(uv);
        }
    }
    fn seek_before(&mut self, seconds: f64) -> Result<(), MediaError> {
        let ts = ((seconds + self.start_offset).max(0.0) * 1_000_000.0).round() as i64;
        self.input
            .seek(ts, ..ts.max(1))
            .map_err(|e| MediaError::decode(seconds, e))?;
        self.decoder.flush();
        self.eof = false;
        self.seeks += 1;
        self.position = None;
        self.last_span = None;
        // Frames decoded before the seek are no longer reachable: never convert them.
        self.decoded_valid = false;
        for old in std::mem::take(&mut self.retained) {
            self.recycle(old);
        }
        Ok(())
    }
    fn receive_frame(&mut self) -> Result<Option<(f64, f64)>, MediaError> {
        loop {
            // Decode into a scratch frame: FFmpeg unrefs the destination on entry, so
            // passing `self.decoded` would leave it empty (0×0, `Pixel::None`) on
            // EOF/EAGAIN while `last_span` still pointed at it.
            match self.decoder.receive_frame(&mut self.incoming) {
                Ok(()) => {
                    std::mem::swap(&mut self.decoded, &mut self.incoming);
                    self.decoded_valid = true;
                    let (ts, dur) = (self.frame_timestamp(), self.frame_duration());
                    self.last_span = Some(span(ts, dur));
                    return Ok(Some((ts, dur)));
                }
                Err(ffmpeg::Error::Eof) => return Ok(None),
                Err(e) if ff::is_again(&e) => {
                    if self.eof {
                        return Ok(None);
                    }
                    self.feed_packet()?;
                }
                Err(e) => return Err(MediaError::decode(self.source_time(), e)),
            }
        }
    }
    fn run_scaler(&mut self, target: (u32, u32), timestamp: f64) -> Result<(u32, u32), MediaError> {
        if !self.decoded_valid {
            return Err(MediaError::decode(
                timestamp,
                "The decoder returned an empty frame.",
            ));
        }
        let (format, source_width, source_height) = (
            self.decoded.format(),
            self.decoded.width(),
            self.decoded.height(),
        );
        if format == Pixel::None || source_width == 0 || source_height == 0 {
            return Err(MediaError::decode(
                timestamp,
                "The decoder returned an empty frame.",
            ));
        }
        let key = (format, source_width, source_height, target.0, target.1);
        if self.scaler_key != Some(key) {
            let get = Scaler::get(
                format,
                source_width,
                source_height,
                Pixel::NV12,
                target.0,
                target.1,
                Flags::BILINEAR,
            );
            self.scaler = Some(get.map_err(|e| MediaError::decode(timestamp, e))?);
            self.scaler_key = Some(key);
        }
        let scaler = self
            .scaler
            .as_mut()
            .ok_or_else(|| MediaError::decode(timestamp, "scaler unavailable"))?;
        scaler
            .run(&self.decoded, &mut self.converted)
            .map_err(|e| MediaError::decode(timestamp, e))?;
        Ok((self.converted.width(), self.converted.height()))
    }
    fn next_frame(&mut self) -> Result<Option<DecodedFrame>, MediaError> {
        let Some((ts, dur)) = self.receive_frame()? else {
            return Ok(None);
        };
        self.position = Some(ts);
        self.convert(ts, dur).map(Some)
    }
    fn convert(&mut self, timestamp: f64, duration: f64) -> Result<DecodedFrame, MediaError> {
        if !self.decoded_valid
            || self.decoded.format() == Pixel::None
            || self.decoded.width() == 0
            || self.decoded.height() == 0
        {
            return Err(MediaError::decode(
                timestamp,
                "The decoder has no frame to convert.",
            ));
        }
        let color = ColorInfo::from_stream(
            self.decoded.color_space(),
            self.decoded.color_transfer_characteristic(),
            self.decoded.color_range(),
            self.width,
            self.height,
        );
        let fmt = self.decoded.format();
        let sized = self.decoded.width() == self.width && self.decoded.height() == self.height;
        let (mut y, mut uv) = (
            std::mem::take(&mut self.pack_y),
            std::mem::take(&mut self.pack_uv),
        );
        let err = |s: String| MediaError::decode(timestamp, s);
        let direct =
            self.scaled.is_none() && sized && (fmt == Pixel::NV12 || fmt == Pixel::YUV420P);
        let (width, height) = if direct {
            if fmt == Pixel::NV12 {
                pack_nv12(&self.decoded, &mut y, &mut uv).map_err(err)?;
            } else {
                pack_yuv420p(&self.decoded, &mut y, &mut uv).map_err(err)?;
            }
            (self.width, self.height)
        } else {
            let target = self.scaled.unwrap_or((self.width, self.height));
            let (sw, sh) = self.run_scaler(target, timestamp)?;
            pack_nv12(&self.converted, &mut y, &mut uv).map_err(err)?;
            (sw, sh)
        };
        Ok(DecodedFrame {
            timestamp,
            duration,
            width,
            height,
            color,
            pixels: Arc::new(FramePixels::Nv12 {
                width,
                height,
                y,
                uv,
            }),
        })
    }
    fn feed_packet(&mut self) -> Result<(), MediaError> {
        loop {
            match self.input.packets().next() {
                Some((stream, packet)) if stream.index() == self.stream_index => {
                    self.decoder
                        .send_packet(&packet)
                        .map_err(|e| MediaError::decode(0.0, e))?;
                    return Ok(());
                }
                Some(_) => {}
                None => {
                    self.decoder
                        .send_eof()
                        .map_err(|e| MediaError::decode(0.0, e))?;
                    self.eof = true;
                    return Ok(());
                }
            }
        }
    }
    fn source_time(&self) -> f64 {
        self.decoded.pts().unwrap_or(0) as f64 * self.time_base - self.start_offset
    }
    fn frame_timestamp(&self) -> f64 {
        self.source_time().max(0.0)
    }
    fn frame_duration(&self) -> f64 {
        let d = self.decoded.duration() as f64 * self.time_base;
        if d > 0.0 { d } else { 1.0 / self.fps.max(1.0) }
    }
}
pub(crate) fn decoder_thread_count(w: u32, h: u32, fps: f64, cores: usize) -> usize {
    let pixels = u64::from(w) * u64::from(h);
    let low_fps = fps.is_finite() && fps > 0.0 && fps <= 15.0;
    let budget = if pixels <= 1280 * 720 || low_fps {
        2
    } else if pixels >= 2560 * 1440 {
        4
    } else {
        3
    };
    budget.min(cores.max(1)).max(1)
}
fn open_decoder(
    p: ffmpeg::codec::Parameters,
    path: &Path,
    w: u32,
    h: u32,
    fps_hint: f64,
) -> Result<ffmpeg::decoder::Video, MediaError> {
    let mut ctx = ffmpeg::codec::context::Context::from_parameters(p)
        .map_err(|e| MediaError::open(path, e))?;
    let fps = if fps_hint.is_finite() && fps_hint > 0.0 {
        fps_hint
    } else {
        f64::from(ctx.frame_rate())
    };
    let cores = thread::available_parallelism()
        .map(|v| v.get())
        .unwrap_or(1);
    let count = decoder_thread_count(w, h, fps, cores);
    tracing::debug!(path = %path.display(), w, h, fps, threads = count, "capping decoder threads");
    ctx.set_threading(ffmpeg::codec::threading::Config {
        kind: ffmpeg::codec::threading::Type::Frame,
        count,
    });
    ctx.decoder().video().map_err(|e| MediaError::open(path, e))
}
fn copy_rows(d: &[u8], s: usize, w: usize, r: usize, o: &mut Vec<u8>) -> Result<(), String> {
    o.clear();
    o.reserve(w.saturating_mul(r));
    for row in 0..r {
        let start = row * s;
        let slice = d
            .get(start..start + w)
            .ok_or_else(|| "a decoded plane is shorter than expected".to_owned())?;
        o.extend_from_slice(slice);
    }
    Ok(())
}
fn interleave_uv(
    u: &[u8],
    us: usize,
    v: &[u8],
    vs: usize,
    uw: usize,
    uh: usize,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    out.clear();
    out.resize(uw * uh * 2, 0);
    for row in 0..uh {
        let (a, b) = (row * us, row * vs);
        let u_row = u
            .get(a..a + uw)
            .ok_or_else(|| "the U chroma plane is shorter than expected".to_owned())?;
        let v_row = v
            .get(b..b + uw)
            .ok_or_else(|| "the V chroma plane is shorter than expected".to_owned())?;
        let dst = &mut out[row * uw * 2..(row + 1) * uw * 2];
        for (pair, (&uu, &vv)) in dst
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(u_row.iter().zip(v_row.iter()))
        {
            pair[0] = uu;
            pair[1] = vv;
        }
    }
    Ok(())
}
fn pack_nv12(frame: &Video, y: &mut Vec<u8>, uv: &mut Vec<u8>) -> Result<(), String> {
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    copy_rows(frame.data(0), frame.stride(0), w, h, y)?;
    copy_rows(frame.data(1), frame.stride(1), w, h / 2, uv)
}
fn pack_yuv420p(frame: &Video, y: &mut Vec<u8>, uv: &mut Vec<u8>) -> Result<(), String> {
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    copy_rows(frame.data(0), frame.stride(0), w, h, y)?;
    interleave_uv(
        frame.data(1),
        frame.stride(1),
        frame.data(2),
        frame.stride(2),
        w / 2,
        h / 2,
        uv,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use FrameAtPlan::*;
    #[test]
    fn decoder_threads_frame_plan_and_pack_helpers() {
        for (w, h, fps, cores, expected) in [
            (1280, 720, 60.0, 16, 2),
            (0, 0, 0.0, 16, 2),
            (0, 0, f64::NAN, 16, 2),
            (1920, 1080, 10.0, 16, 2),
            (1920, 1080, 42.0, 16, 3),
            (1920, 1080, f64::NAN, 16, 3),
            (2560, 1440, 60.0, 16, 4),
            (3840, 2160, 60.0, 16, 4),
            (1600, 900, 30.0, 16, 3),
            (1920, 1080, 60.0, 2, 2),
            (1920, 1080, 60.0, 0, 1),
        ] {
            let got = decoder_thread_count(w, h, fps, cores);
            assert_eq!(got, expected, "{w}×{h}@{fps}");
        }
        let s = FrameSpan {
            timestamp: 1.0,
            duration: 1.0 / 30.0,
        };
        let end = s.timestamp + s.duration;
        for (last, retained, target, expected) in [
            (Some(s), false, 1.0, RepeatCurrent),
            (Some(s), false, 1.0 + 1.0 / 60.0, RepeatCurrent),
            (Some(s), true, 1.5, Retained),
            (None, true, 1.5, Retained),
            (Some(s), false, end + 1.0 / 60.0, Advance),
            (Some(s), false, end + 2.1, Seek),
            (Some(s), false, 0.5, Seek),
            (None, false, 0.0, Seek),
        ] {
            let got = plan_frame_at(last, retained, target);
            assert_eq!(got, expected, "target {target}");
        }

        let mut y = Vec::new();
        copy_rows(&[1, 2, 9, 9, 3, 4, 9, 9], 4, 2, 2, &mut y).unwrap();
        assert_eq!(y, [1, 2, 3, 4]);
        assert!(copy_rows(&[1], 4, 2, 2, &mut y).is_err());
        let mut uv = Vec::new();
        let (u1, v1) = (&[10, 20, 99, 30, 40, 99][..], &[1, 2, 99, 3, 4, 99][..]);
        interleave_uv(u1, 3, v1, 3, 2, 2, &mut uv).unwrap();
        assert_eq!(uv, [10, 1, 20, 2, 30, 3, 40, 4]);
        let cap = uv.capacity();
        interleave_uv(&[7, 8], 2, &[9, 10], 2, 2, 1, &mut uv).unwrap();
        assert_eq!(uv, [7, 9, 8, 10]);
        assert!(uv.capacity() >= cap);
        assert!(interleave_uv(&[1], 2, &[1, 2], 2, 2, 1, &mut uv).is_err());
    }
    #[test]
    fn sequential_frame_at_never_seeks_and_prefetch_retains_its_batch() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/test-media/video.mp4");
        let mut session =
            VideoSession::open(&path, 1.0, 10.0, 160, 90, None).expect("fixture session opens");
        let first = session.frame_at(0.0).expect("first frame");
        assert_eq!(first.timestamp, 0.0);
        assert_eq!(session.seeks, 1, "the first frame positions the decoder");
        for target in [1.0 / 60.0, 0.05, 0.15, 0.15 + 1.0 / 60.0] {
            let f = session.frame_at(target).expect("sequential frame");
            assert!(
                frame_covers(span(f.timestamp, f.duration), target),
                "frame covers {target}"
            );
            assert_eq!(session.seeks, 1, "no seek for sequential target {target}");
        }
        let batch = session.prefetch(0.25, 3).expect("prefetch batch");
        assert_eq!(batch.len(), 3);
        assert_eq!(session.seeks, 1, "a sequential prefetch never seeks");
        let retained = session.frame_at(0.35).expect("retained frame");
        assert!(
            (retained.timestamp - 0.3).abs() < 1e-9,
            "{}",
            retained.timestamp
        );
        assert_eq!(session.seeks, 1, "a retained hit never seeks");
        let repeated = session.frame_at(0.45).expect("repeated frame");
        assert!(
            (repeated.timestamp - 0.4).abs() < 1e-9,
            "{}",
            repeated.timestamp
        );
        assert_eq!(session.seeks, 1);
        let back = session.frame_at(0.05).expect("seeked-back frame");
        assert_eq!(back.timestamp, 0.0);
        assert_eq!(session.seeks, 2);
    }
    #[test]
    fn empty_and_eof_frames_never_reach_the_scaler() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/test-media/video.mp4");
        // A freshly opened session has no decoded frame. Converting one used to pass a
        // 0×0 `Pixel::None` frame to libswscale, whose `av_assert0` aborts the process.
        let mut empty =
            VideoSession::open(&path, 1.0, 10.0, 160, 90, None).expect("fixture session opens");
        assert!(!empty.decoded_valid);
        assert!(empty.run_scaler((160, 90), 0.0).is_err());
        assert!(empty.convert(0.0, 0.1).is_err());

        // Drain to EOF. The last successfully received frame stays valid and the
        // repeat path keeps serving it instead of an unref'd scratch frame.
        let mut session =
            VideoSession::open(&path, 1.0, 10.0, 160, 90, None).expect("fixture session opens");
        let mut seen = 0usize;
        while session.receive_frame().expect("decode").is_some() {
            seen += 1;
        }
        assert!(seen > 1, "the fixture decodes several frames");
        assert!(session.decoded_valid);
        let last = session
            .convert(session.frame_timestamp(), session.frame_duration())
            .expect("the last frame survives EOF");
        assert!(last.width > 0 && last.height > 0);
        let repeated = session
            .frame_at(last.timestamp)
            .expect("repeat after EOF never scales an empty frame");
        assert_eq!(repeated.timestamp, last.timestamp);
    }
}
