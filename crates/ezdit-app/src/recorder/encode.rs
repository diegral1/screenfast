use ezdit_capture::{
    AssetKind, CaptureError, CapturedFrame, EncodedSample, EncoderFactory, RecordedAsset,
    RecordingResult, VideoEncoder as CaptureVideoEncoder, VideoSpec, sample_duration_from_gap,
};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread::JoinHandle;
fn bundled_ffmpeg_in(dir: &std::path::Path) -> Option<PathBuf> {
    let name = if cfg!(target_os = "windows") {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let candidate = dir.join(name);
    candidate.is_file().then_some(candidate)
}
fn ffmpeg_executable() -> PathBuf {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().and_then(bundled_ffmpeg_in));
    if let Some(bundled) = bundled {
        return bundled;
    }
    #[cfg(target_os = "windows")]
    return PathBuf::from("ffmpeg.exe");
    #[cfg(not(target_os = "windows"))]
    PathBuf::from("ffmpeg")
}
fn ffmpeg_command() -> Command {
    #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
    let mut command = Command::new(ffmpeg_executable());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}
fn start(message: impl Into<String>) -> CaptureError {
    CaptureError::Start {
        message: message.into(),
    }
}
const H264_ENCODER_CANDIDATES: &[&str] = &[
    "libx264",
    "libopenh264",
    "h264_mf",
    "h264_videotoolbox",
    "h264_nvenc",
    "h264_qsv",
    "h264_amf",
];
fn encoder_candidates() -> Vec<&'static str> {
    #[cfg(target_os = "windows")]
    let order: [usize; 7] = [1, 2, 0, 3, 4, 5, 6];
    #[cfg(not(target_os = "windows"))]
    let order: [usize; 7] = [0, 1, 2, 3, 4, 5, 6];
    order.iter().map(|&i| H264_ENCODER_CANDIDATES[i]).collect()
}
static WINNING_ENCODER: std::sync::Mutex<Option<&'static str>> = std::sync::Mutex::new(None);
fn cached_encoder() -> Option<&'static str> {
    WINNING_ENCODER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .to_owned()
}
fn remember_encoder(name: &'static str) {
    *WINNING_ENCODER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(name);
}
type ProbeKey = (u32, u32, u64, &'static str);
fn probe_key(width: u32, height: u32, frame_rate: f64, preset: &'static str) -> ProbeKey {
    (width, height, frame_rate.to_bits(), preset)
}
type ProbedExtradata = (Vec<u8>, &'static str);
static PROBED_EXTRADATA: std::sync::LazyLock<std::sync::Mutex<HashMap<ProbeKey, ProbedExtradata>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));
fn extradata_cache() -> std::sync::MutexGuard<'static, HashMap<ProbeKey, ProbedExtradata>> {
    PROBED_EXTRADATA.lock().unwrap_or_else(|p| p.into_inner())
}
fn cached_extradata(key: ProbeKey) -> Option<ProbedExtradata> {
    extradata_cache().get(&key).cloned()
}
fn remember_extradata(key: ProbeKey, extradata: &[u8], name: &'static str) {
    extradata_cache().insert(key, (extradata.to_vec(), name));
}
const PREWARM_WIDTH: u32 = 64;
const PREWARM_HEIGHT: u32 = 64;
const PREWARM_FRAME_RATE: f64 = 30.0;
pub(crate) fn prewarm_encoder() -> bool {
    if cached_encoder().is_some() {
        return true;
    }
    prewarm_probe(PREWARM_WIDTH, PREWARM_HEIGHT, PREWARM_FRAME_RATE)
}
pub(crate) fn prewarm_encoder_for(width: u32, height: u32, frame_rate: f64) -> bool {
    let even_width = (width.max(2) / 2) * 2;
    let even_height = (height.max(2) / 2) * 2;
    let preset = preset_for(even_width, even_height, frame_rate);
    if cached_extradata(probe_key(even_width, even_height, frame_rate, preset)).is_some() {
        return true;
    }
    if cached_encoder().is_none() {
        prewarm_encoder();
    }
    prewarm_probe(even_width, even_height, frame_rate)
}
fn prewarm_probe(width: u32, height: u32, frame_rate: f64) -> bool {
    let started = std::time::Instant::now();
    let preset = preset_for(width, height, frame_rate);
    match probe_extradata(width, height, frame_rate, preset) {
        Ok((_, name)) => {
            tracing::info!(
                encoder = name,
                width,
                height,
                frame_rate,
                elapsed_ms = started.elapsed().as_millis(),
                "recorder encoder prewarmed"
            );
            true
        }
        Err(error) => {
            tracing::warn!(%error, width, height, "recorder encoder prewarm failed; the take will retry");
            false
        }
    }
}
fn extend_args(args: &mut Vec<String>, items: &[&str]) {
    args.extend(items.iter().map(|s| (*s).to_owned()));
}
fn video_args(name: &str, preset: &str, gop: Option<u32>) -> Vec<String> {
    let mut args: Vec<String> = ["-c:v", name].into_iter().map(ToOwned::to_owned).collect();
    if name == "libx264" {
        extend_args(
            &mut args,
            &[
                "-preset",
                preset,
                "-tune",
                "zerolatency",
                "-crf",
                "20",
                "-x264-params",
                "aud=1",
            ],
        );
    } else {
        extend_args(&mut args, &["-b:v", "8M"]);
    }
    if let Some(gop) = gop {
        let gop = gop.to_string();
        extend_args(&mut args, &["-pix_fmt", "yuv420p", "-g", &gop]);
        if name == "libx264" {
            extend_args(&mut args, &["-threads", "0"]);
        }
    }
    args
}
pub(crate) struct FfmpegEncoderFactory;
impl EncoderFactory for FfmpegEncoderFactory {
    fn prewarm(&self) {
        prewarm_encoder();
    }
    fn video(
        &self,
        _kind: AssetKind,
        width: u32,
        height: u32,
        frame_rate: f64,
    ) -> Result<Box<dyn CaptureVideoEncoder>, CaptureError> {
        FfmpegEncoder::new(width, height, frame_rate)
            .map(|encoder| Box::new(encoder) as Box<dyn CaptureVideoEncoder>)
            .map_err(|error| {
                tracing::error!(%error, "recorder encoder failed to start");
                error
            })
    }
}
#[derive(Default)]
struct PendingPts {
    queue: VecDeque<f64>,
    last: Option<f64>,
}
impl PendingPts {
    fn push(&mut self, pts: f64) {
        self.queue.push_back(pts);
    }
    fn len(&self) -> usize {
        self.queue.len()
    }
    fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
    fn pop(&mut self, nominal: f64) -> f64 {
        let step = if nominal.is_finite() && nominal > 0.0 {
            nominal
        } else {
            1.0 / 60.0
        };
        let pts = match self.queue.pop_front() {
            Some(pts) if pts.is_finite() => pts,
            _ => {
                tracing::warn!(
                    "recorder encoder emitted a sample with no capture timestamp; \
                     synthesising the next monotonic PTS"
                );
                self.last.map_or(0.0, |last| last + step)
            }
        };
        let pts = match self.last {
            Some(last) if pts <= last => {
                tracing::warn!(
                    queued_pts = pts,
                    last_pts = last,
                    "recorder encoder PTS went backwards; nudging forward"
                );
                last + ezdit_capture::MIN_SAMPLE_DURATION_SECS
            }
            _ => pts,
        };
        self.last = Some(pts);
        pts
    }
}
struct FfmpegEncoder {
    spec: VideoSpec,
    width: u32,
    height: u32,
    frame_rate: f64,
    stdin: Option<ChildStdin>,
    child: Option<Child>,
    reader: Option<JoinHandle<()>>,
    chunks: Receiver<Vec<u8>>,
    parser: AnnexBParser,
    pending_pts: PendingPts,
    finished: bool,
}
impl FfmpegEncoder {
    fn new(width: u32, height: u32, frame_rate: f64) -> Result<Self, CaptureError> {
        let even_width = (width.max(2) / 2) * 2;
        let even_height = (height.max(2) / 2) * 2;
        let preset = preset_for(width, height, frame_rate);
        let (extradata, encoder_name) =
            probe_extradata(even_width, even_height, frame_rate, preset)?;
        let spec = VideoSpec::new(even_width, even_height, frame_rate, extradata)?;
        let gop = frame_rate.ceil().max(1.0) as u32;
        let mut child = ffmpeg_command()
            .args(["-y", "-hide_banner", "-loglevel", "error", "-nostats"])
            .args(["-f", "rawvideo", "-pix_fmt", "rgba"])
            .args(["-s", &format!("{width}x{height}")])
            .args(["-framerate", &frame_rate.to_string()])
            .args(["-i", "pipe:0"])
            .args(["-an"])
            .args(["-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2"])
            .args(video_args(encoder_name, preset, Some(gop)))
            .args(["-fps_mode", "passthrough"])
            .args(["-f", "h264", "pipe:1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                start(format!(
                    "ffmpeg could not start ({e}); install FFmpeg to record video."
                ))
            })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| start("the recorder encoder did not expose stdin."))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| start("the recorder encoder did not expose stdout."))?;
        let (tx, chunks) = channel::<Vec<u8>>();
        let reader = std::thread::Builder::new()
            .name("ezdit-record-encode".to_owned())
            .spawn(move || {
                let mut buffer = [0_u8; 16 * 1024];
                while let Ok(read) = stdout.read(&mut buffer) {
                    if read == 0 || tx.send(buffer[..read].to_vec()).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| start(format!("the encoder reader thread could not start: {e}")))?;
        tracing::info!(
            encoder = encoder_name,
            width,
            height,
            "recorder encoder ready"
        );
        Ok(Self {
            spec,
            width,
            height,
            frame_rate,
            stdin: Some(stdin),
            child: Some(child),
            reader: Some(reader),
            chunks,
            parser: AnnexBParser::default(),
            pending_pts: PendingPts::default(),
            finished: false,
        })
    }
    fn drain(&mut self) -> Vec<(Vec<u8>, f64, bool)> {
        let mut completed = Vec::new();
        while let Ok(chunk) = self.chunks.try_recv() {
            completed.extend(self.parser.push(&chunk));
        }
        let nominal = self.nominal_duration();
        completed
            .into_iter()
            .map(|(data, keyframe)| {
                let pts = self.pending_pts.pop(nominal);
                (data, pts, keyframe)
            })
            .collect()
    }
    fn nominal_duration(&self) -> f64 {
        if self.frame_rate.is_finite() && self.frame_rate > 0.0 {
            1.0 / self.frame_rate
        } else {
            1.0 / 60.0
        }
    }
    fn to_samples(&self, frames: Vec<(Vec<u8>, f64, bool)>) -> Vec<EncodedSample> {
        Self::samples_from(frames, self.nominal_duration())
    }
    fn samples_from(frames: Vec<(Vec<u8>, f64, bool)>, nominal: f64) -> Vec<EncodedSample> {
        let mut samples = Vec::with_capacity(frames.len());
        let mut last_gap: Option<f64> = None;
        let mut iter = frames.into_iter().peekable();
        while let Some((data, pts, keyframe)) = iter.next() {
            let duration = match iter.peek() {
                Some((_, next_pts, _)) => {
                    let gap = sample_duration_from_gap(pts, *next_pts, nominal);
                    last_gap = Some(gap);
                    gap
                }
                None => last_gap.unwrap_or(nominal),
            };
            samples.push(EncodedSample {
                timestamp: pts,
                duration,
                keyframe,
                data,
            });
        }
        samples
    }
}
impl CaptureVideoEncoder for FfmpegEncoder {
    fn spec(&self) -> &VideoSpec {
        &self.spec
    }
    fn encode(
        &mut self,
        frame: &CapturedFrame,
        pts: f64,
    ) -> Result<Vec<EncodedSample>, CaptureError> {
        if self.finished {
            return Err(start("the recorder encoder was already flushed."));
        }
        let expected = (self.width as usize) * (self.height as usize) * 4;
        if frame.width != self.width || frame.height != self.height || frame.rgba.len() < expected {
            let msg = format!(
                "the capture frame is {}x{} but the encoder expects {}x{}; restart the take.",
                frame.width, frame.height, self.width, self.height
            );
            return Err(start(msg));
        }
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| start("the recorder encoder stdin is closed."))?;
        stdin
            .write_all(&frame.rgba[..expected])
            .map_err(|e| start(format!("ffmpeg stopped reading recording frames: {e}")))?;
        self.pending_pts.push(pts);
        let frames = self.drain();
        Ok(self.to_samples(frames))
    }
    fn flush(&mut self) -> Result<Vec<EncodedSample>, CaptureError> {
        if self.finished {
            return Ok(Vec::new());
        }
        self.finished = true;
        drop(self.stdin.take());
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        let nominal = self.nominal_duration();
        let mut frames = self.drain();
        frames.extend(
            self.parser
                .finish()
                .into_iter()
                .map(|(d, k)| (d, self.pending_pts.pop(nominal), k)),
        );
        if !self.pending_pts.is_empty() {
            tracing::warn!(
                dropped = self.pending_pts.len(),
                "recorder encoder dropped frames at flush"
            );
            self.pending_pts = PendingPts::default();
        }
        if let Some(mut child) = self.child.take()
            && let Err(error) = child.wait()
        {
            return Err(start(format!(
                "the recorder encoder did not finish cleanly: {error}"
            )));
        }
        Ok(self.to_samples(frames))
    }
}
impl Drop for FfmpegEncoder {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MuxOutcome {
    pub(crate) screen_embedded: bool,
    pub(crate) webcam_embedded: bool,
}
pub(crate) fn mux_take_audio(
    result: &mut RecordingResult,
    media_dir: &std::path::Path,
) -> MuxOutcome {
    let mut outcome = MuxOutcome::default();
    if let Some(system_audio) = result.system_audio.clone()
        && mux_audio_into_video(media_dir, &mut result.screen, &system_audio)
    {
        result.system_audio = None;
        outcome.screen_embedded = true;
    }
    if let (Some(mut webcam), Some(mic)) = (result.webcam.clone(), result.mic.clone())
        && mux_audio_into_video(media_dir, &mut webcam, &mic)
    {
        result.webcam = Some(webcam);
        result.mic = None;
        outcome.webcam_embedded = true;
    }
    outcome
}
pub(crate) fn mux_audio_into_video(
    media_dir: &std::path::Path,
    video: &mut RecordedAsset,
    audio: &RecordedAsset,
) -> bool {
    let video_path = media_dir.join(&video.file_name);
    let audio_path = media_dir.join(&audio.file_name);
    if !video_path.is_file() || !audio_path.is_file() {
        tracing::warn!(
            video = %video_path.display(),
            audio = %audio_path.display(),
            "cannot embed recording audio: a source file is missing; keeping separate tracks"
        );
        return false;
    }
    let temp_path = media_dir.join(format!("{}.mux-tmp.mp4", video.file_name));
    let args = mux_args(&video_path, &audio_path, &temp_path, video.start_offset);
    let output = match ffmpeg_command().args(&args).output() {
        Ok(output) => output,
        Err(error) => {
            tracing::warn!(%error, "ffmpeg could not start to embed recording audio; keeping separate tracks");
            let _ = std::fs::remove_file(&temp_path);
            return false;
        }
    };
    let temp_bytes = std::fs::metadata(&temp_path).map_or(0, |meta| meta.len());
    if !output.status.success() || temp_bytes == 0 {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        tracing::warn!("embedding recording audio failed ({detail}); keeping separate tracks");
        let _ = std::fs::remove_file(&temp_path);
        return false;
    }
    if let Err(error) = std::fs::rename(&temp_path, &video_path) {
        tracing::warn!(%error, "could not replace the video file with the audio-embedded version; keeping separate tracks");
        let _ = std::fs::remove_file(&temp_path);
        return false;
    }
    video.bytes = temp_bytes;
    video.has_audio = true;
    let audio_content = (audio.duration - video.start_offset.max(0.0)).max(0.0);
    if audio_content > video.duration {
        video.duration = audio_content;
    }
    true
}
fn mux_args(
    video_path: &std::path::Path,
    audio_path: &std::path::Path,
    output_path: &std::path::Path,
    start_offset: f64,
) -> Vec<String> {
    let mut args: Vec<String> = ["-y", "-hide_banner", "-loglevel", "error", "-nostats", "-i"]
        .into_iter()
        .map(ToOwned::to_owned)
        .collect();
    args.push(video_path.to_string_lossy().into_owned());
    args.push("-i".to_owned());
    args.push(audio_path.to_string_lossy().into_owned());
    args.extend(
        [
            "-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy", "-c:a", "aac", "-b:a", "192k",
        ]
        .into_iter()
        .map(ToOwned::to_owned),
    );
    if start_offset.is_finite() && start_offset > 0.001 {
        args.push("-af".to_owned());
        args.push(format!(
            "atrim=start={start_offset:.6},asetpts=PTS-STARTPTS"
        ));
    }
    args.extend(["-movflags".to_owned(), "+faststart".to_owned()]);
    args.push(output_path.to_string_lossy().into_owned());
    args
}
fn preset_for(width: u32, height: u32, frame_rate: f64) -> &'static str {
    let rate = if frame_rate.is_finite() && frame_rate > 0.0 {
        frame_rate
    } else {
        60.0
    };
    let pixels_per_second = f64::from(width.max(2)) * f64::from(height.max(2)) * rate;
    if pixels_per_second > 160_000_000.0 {
        "ultrafast"
    } else {
        "veryfast"
    }
}
fn probe_extradata(
    width: u32,
    height: u32,
    frame_rate: f64,
    preset: &'static str,
) -> Result<(Vec<u8>, &'static str), CaptureError> {
    let key = probe_key(width, height, frame_rate, preset);
    if let Some(cached) = cached_extradata(key) {
        return Ok(cached);
    }
    let mut candidates: Vec<&'static str> = Vec::with_capacity(H264_ENCODER_CANDIDATES.len() + 1);
    if let Some(cached) = cached_encoder() {
        candidates.push(cached);
    }
    for name in encoder_candidates() {
        if !candidates.contains(&name) {
            candidates.push(name);
        }
    }
    let mut start_error: Option<String> = None;
    for &name in &candidates {
        let output = match ffmpeg_command()
            .args(["-y", "-hide_banner", "-loglevel", "error", "-nostats"])
            .args(["-f", "lavfi"])
            .args([
                "-i",
                &format!("color=c=black:s={width}x{height}:r={frame_rate}"),
            ])
            .args(["-frames:v", "1"])
            .args(["-an"])
            .args(video_args(name, preset, None))
            .args(["-pix_fmt", "yuv420p", "-f", "h264", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
        {
            Ok(output) => output,
            Err(error) => {
                start_error = Some(error.to_string());
                continue;
            }
        };
        if !output.status.success() {
            continue;
        }
        let mut parser = AnnexBParser::default();
        let _ = parser.push(&output.stdout);
        let _ = parser.finish();
        let (Some(sps), Some(pps)) = (
            parser.sps().map(<[u8]>::to_vec),
            parser.pps().map(<[u8]>::to_vec),
        ) else {
            continue;
        };
        if sps.len() >= 4 && !pps.is_empty() {
            remember_encoder(name);
            let avcc = avcc_from(&sps, &pps);
            remember_extradata(key, &avcc, name);
            return Ok((avcc, name));
        }
    }
    if let Some(error) = start_error {
        return Err(start(format!(
            "ffmpeg could not start ({error}); install FFmpeg to record video."
        )));
    }
    Err(start(format!(
        "ffmpeg could not configure the H.264 recorder encoder (tried {}).",
        encoder_candidates().join(", ")
    )))
}
fn avcc_from(sps: &[u8], pps: &[u8]) -> Vec<u8> {
    let mut out = vec![1, sps[1], sps[2], sps[3], 0xFF, 0xE1];
    out.extend_from_slice(&(u16::try_from(sps.len()).unwrap_or(u16::MAX)).to_be_bytes());
    out.extend_from_slice(sps);
    out.push(1);
    out.extend_from_slice(&(u16::try_from(pps.len()).unwrap_or(u16::MAX)).to_be_bytes());
    out.extend_from_slice(pps);
    out
}
#[derive(Default)]
struct AnnexBParser {
    buffer: Vec<u8>,
    offset: usize,
    state: ParserState,
}
#[derive(Default)]
struct ParserState {
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    current: Vec<u8>,
    current_keyframe: bool,
    has_vcl: bool,
    seen_aud: bool,
}
impl AnnexBParser {
    fn sps(&self) -> Option<&[u8]> {
        self.state.sps.as_deref()
    }
    fn pps(&self) -> Option<&[u8]> {
        self.state.pps.as_deref()
    }
    fn drain_nals(&mut self, completed: &mut Vec<(Vec<u8>, bool)>, final_: bool) {
        while let Some((nal_at, consumed)) = take_nal_range(&self.buffer, self.offset, final_) {
            self.offset += consumed;
            let (state, buffer) = (&mut self.state, &self.buffer);
            state.process(&buffer[nal_at], completed);
        }
    }
    fn push(&mut self, bytes: &[u8]) -> Vec<(Vec<u8>, bool)> {
        self.buffer.extend_from_slice(bytes);
        let mut completed = Vec::new();
        self.drain_nals(&mut completed, false);
        self.compact();
        completed
    }
    fn finish(&mut self) -> Vec<(Vec<u8>, bool)> {
        let mut completed = Vec::new();
        self.drain_nals(&mut completed, true);
        self.buffer.clear();
        self.offset = 0;
        self.state.flush_current(&mut completed);
        completed
    }
    fn compact(&mut self) {
        if self.offset == self.buffer.len() {
            self.buffer.clear();
            self.offset = 0;
        } else if self.offset >= 64 * 1024 {
            self.buffer.drain(..self.offset);
            self.offset = 0;
        }
    }
}
impl ParserState {
    fn flush_current(&mut self, completed: &mut Vec<(Vec<u8>, bool)>) {
        if self.has_vcl {
            completed.push((
                std::mem::take(&mut self.current),
                std::mem::take(&mut self.current_keyframe),
            ));
            self.has_vcl = false;
        }
    }
    fn process(&mut self, nal: &[u8], completed: &mut Vec<(Vec<u8>, bool)>) {
        if nal.is_empty() {
            return;
        }
        match nal[0] & 0x1F {
            9 => {
                self.seen_aud = true;
                self.flush_current(completed);
            }
            7 => {
                if self.has_vcl {
                    self.flush_current(completed);
                }
                self.sps = Some(nal.to_vec());
            }
            8 => {
                if self.has_vcl {
                    self.flush_current(completed);
                }
                self.pps = Some(nal.to_vec());
            }
            5 | 1 | 19 | 20 | 21 | 22 => {
                let starts_new_picture = nal.len() >= 2 && (nal[1] & 0x80) != 0;
                if !self.seen_aud && self.has_vcl && starts_new_picture {
                    self.flush_current(completed);
                }
                let len = u32::try_from(nal.len()).unwrap_or(u32::MAX);
                self.current.extend_from_slice(&len.to_be_bytes());
                self.current.extend_from_slice(nal);
                if (nal[0] & 0x1F) == 5 {
                    self.current_keyframe = true;
                }
                self.has_vcl = true;
            }
            6 => {
                if self.has_vcl {
                    self.flush_current(completed);
                }
                let len = u32::try_from(nal.len()).unwrap_or(u32::MAX);
                self.current.extend_from_slice(&len.to_be_bytes());
                self.current.extend_from_slice(nal);
            }
            _ => {}
        }
    }
}
fn take_nal_range(
    buffer: &[u8],
    offset: usize,
    final_: bool,
) -> Option<(std::ops::Range<usize>, usize)> {
    let (first_at, first_len) = find_start_code(buffer, offset)?;
    match find_start_code(buffer, first_at + first_len) {
        Some((second_at, _)) => Some((first_at + first_len..second_at, second_at - offset)),
        None if final_ => {
            let start = (first_at + first_len).min(buffer.len());
            Some((start..buffer.len(), buffer.len() - offset))
        }
        None => None,
    }
}
fn find_start_code(buffer: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut index = from;
    while index + 2 < buffer.len() {
        if buffer[index] == 0 && buffer[index + 1] == 0 {
            if index + 3 < buffer.len() && buffer[index + 2] == 0 && buffer[index + 3] == 1 {
                return Some((index, 4));
            }
            if buffer[index + 2] == 1 {
                return Some((index, 3));
            }
        }
        index += 1;
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;
    fn nal(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![0, 0, 0, 1, kind];
        out.extend_from_slice(body);
        out
    }
    fn au(data: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(data.len())
            .unwrap_or(0)
            .to_be_bytes()
            .to_vec();
        out.extend_from_slice(data);
        out
    }
    fn parse(nals: Vec<Vec<u8>>) -> (AnnexBParser, Vec<(Vec<u8>, bool)>) {
        let mut parser = AnnexBParser::default();
        let mut completed = parser.push(&nals.concat());
        completed.extend(parser.finish());
        (parser, completed)
    }
    #[test]
    fn parser_splits_access_units_into_avcc() {
        let aud = nal(0x09, &[0xF0]);
        let (sps, pps) = (nal(0x67, &[0x42, 0x00, 0x1E, 9]), nal(0x68, &[0xCE]));
        let cases = [
            (
                vec![
                    sps.clone(),
                    pps.clone(),
                    aud.clone(),
                    nal(0x65, &[1, 2, 3]),
                    aud.clone(),
                    nal(0x41, &[4, 5]),
                ],
                true,
                vec![au(&[0x65, 1, 2, 3]), au(&[0x41, 4, 5])],
                vec![true, false],
            ),
            (
                vec![
                    nal(0x67, &[0x42, 0x00, 0x1E, 1]),
                    pps.clone(),
                    nal(0x65, &[0x88, 1]),
                    nal(0x65, &[0x40, 2]),
                    nal(0x41, &[0x88, 3]),
                    sps.clone(),
                    pps.clone(),
                    nal(0x65, &[0x83]),
                ],
                false,
                vec![
                    [au(&[0x65, 0x88, 1]), au(&[0x65, 0x40, 2])].concat(),
                    au(&[0x41, 0x88, 3]),
                    au(&[0x65, 0x83]),
                ],
                vec![true, false, true],
            ),
        ];
        for (stream, seen_aud, units, keys) in cases {
            let (parser, completed) = parse(stream);
            assert_eq!(parser.state.seen_aud, seen_aud);
            assert_eq!(parser.sps(), Some(&[0x67, 0x42, 0x00, 0x1E, 9][..]));
            assert_eq!(
                completed.iter().map(|u| u.0.clone()).collect::<Vec<_>>(),
                units
            );
            assert_eq!(completed.iter().map(|u| u.1).collect::<Vec<_>>(), keys);
        }
        let mut parser = AnnexBParser::default();
        assert!(parser.push(&nal(0x09, &[0xF0])).is_empty());
        assert!(parser.push(&nal(0x41, &[7])).is_empty());
        assert_eq!(parser.finish().len(), 1);
    }
    #[test]
    fn mux_args_copy_video_and_encode_aac_with_faststart() {
        let args = mux_args(
            std::path::Path::new("screen.mp4"),
            std::path::Path::new("system-audio.wav"),
            std::path::Path::new("out.mp4"),
            0.0,
        );
        let want = "-map 0:v:0 1:a:0 -c:v copy -c:a aac -b:a 192k +faststart screen.mp4 system-audio.wav out.mp4";
        for expected in want.split(' ') {
            assert!(args.iter().any(|a| a == expected), "missing {expected}");
        }
        assert!(!args.iter().any(|a| a == "-af"));
        let offset = mux_args(
            std::path::Path::new("webcam.mp4"),
            std::path::Path::new("mic.wav"),
            std::path::Path::new("out.mp4"),
            0.75,
        );
        assert!(offset.iter().any(|a| a.starts_with("atrim=start=0.750000")));
    }
}
