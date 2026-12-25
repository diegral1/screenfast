//! Phone camera and microphone over LAN: one local HTTPS + WSS server that turns a phone
//! browser into a webcam, a microphone, or both over a single connection. The server is
//! started only while the phone camera and/or the phone microphone is selected, so an
//! unused phone source costs no thread, socket or buffer.
use crate::{AssetKind, AudioSink, CaptureError, CapturedAudio, CapturedFrame, Clock, FrameSink};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
/// Device id of the virtual phone camera in the camera selector.
pub const PHONE_CAMERA_DEVICE_ID: &str = "phone-lan";
/// Label of the virtual phone camera in the camera selector.
pub const PHONE_CAMERA_LABEL: &str = "Phone (Wi-Fi / QR)";
/// Device id of the virtual phone microphone in the microphone selector.
pub const PHONE_MIC_DEVICE_ID: &str = "phone-lan-mic";
/// Label of the virtual phone microphone in the microphone selector.
pub const PHONE_MIC_LABEL: &str = "Phone microphone (Wi-Fi / QR)";
const PHONE_CAMERA_DEFAULT_PORT: u16 = 47471;
const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const FPS_WINDOW: Duration = Duration::from_secs(2);
const CLIENT_READ_TIMEOUT: Duration = Duration::from_millis(250);
/// First byte of a binary audio packet on the phone WebSocket. JPEG video frames always
/// start with `0xFF 0xD8`, so the two kinds never collide and old pages stay compatible.
const AUDIO_TAG: u8 = 0xA1;
/// Audio header: `[tag][sample_rate u32 LE][channels u8]`, then interleaved i16 LE samples.
const AUDIO_HEADER_BYTES: usize = 6;
/// Bounded phone-mic relay: at most this many ~2 KB packets (well under 512 KiB) can queue
/// between the WebSocket thread and the recording worker; a stalled take drops packets
/// instead of growing memory.
const AUDIO_RELAY_CAPACITY: usize = 48;
/// Idle raw-packet buffers retained for reuse by the WebSocket and relay threads.
const AUDIO_POOL_MAX: usize = 8;
/// Sanity cap on frames in one audio packet (the page sends 1024 per packet at 48 kHz).
const MAX_AUDIO_FRAMES_PER_PACKET: usize = 8192;
/// Sample rate hinted to the page and reported by the config endpoint.
const PHONE_AUDIO_SAMPLE_RATE: u32 = 48_000;
/// Arrival timestamps that drift more than this from the sample-continuous timeline are
/// treated as a real capture pause and re-anchor the relay clock.
const AUDIO_TIMESTAMP_RESYNC_SECONDS: f64 = 0.75;
/// Minimum spacing between microphone level notifications to the UI.
const AUDIO_NOTIFY_INTERVAL: Duration = Duration::from_millis(100);
/// Whether `device_id` names the virtual phone camera.
pub fn is_phone_camera_id(device_id: Option<&str>) -> bool {
    device_id.is_some_and(|id| id.trim() == PHONE_CAMERA_DEVICE_ID)
}
/// Whether `device_id` names the virtual phone microphone.
pub fn is_phone_mic_id(device_id: Option<&str>) -> bool {
    device_id.is_some_and(|id| id.trim() == PHONE_MIC_DEVICE_ID)
}
/// Whether `device_id` names either virtual phone source (one shared server serves both).
pub fn is_phone_id(device_id: Option<&str>) -> bool {
    is_phone_camera_id(device_id) || is_phone_mic_id(device_id)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Which phone sources the current pairing is asked to stream: camera only, microphone
/// only, or camera and microphone together over the same connection.
pub struct PhoneSessionMode {
    /// Stream the phone camera as JPEG frames.
    pub cam: bool,
    /// Stream the phone microphone as mono PCM packets.
    pub mic: bool,
}
impl Default for PhoneSessionMode {
    fn default() -> Self {
        // Legacy behaviour before the microphone existed: camera only.
        Self {
            cam: true,
            mic: false,
        }
    }
}
impl PhoneSessionMode {
    /// Camera only.
    pub const CAM_ONLY: Self = Self {
        cam: true,
        mic: false,
    };
    /// Microphone only.
    pub const MIC_ONLY: Self = Self {
        cam: false,
        mic: true,
    };
    /// Camera and microphone together.
    pub const CAM_AND_MIC: Self = Self {
        cam: true,
        mic: true,
    };
    /// Derives the mode from camera/microphone picker ids (`None` means that source is off
    /// or the platform default, never the phone).
    pub fn from_ids(cam_device_id: Option<&str>, mic_device_id: Option<&str>) -> Self {
        Self {
            cam: is_phone_camera_id(cam_device_id),
            mic: is_phone_mic_id(mic_device_id),
        }
    }
    /// Whether either phone source is wanted (the server should be running).
    pub fn any(self) -> bool {
        self.cam || self.mic
    }
    /// Human-readable name for the pairing panel heading.
    pub fn label(self) -> &'static str {
        match (self.cam, self.mic) {
            (true, true) => "Phone camera + microphone",
            (true, false) => "Phone camera",
            (false, true) => "Phone microphone",
            (false, false) => "Phone",
        }
    }
}
fn lan_ipv4() -> Option<Ipv4Addr> {
    for target in ["8.8.8.8:80", "1.1.1.1:80"] {
        let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
            continue;
        };
        if socket.connect(target).is_err() {
            continue;
        } else if let Ok(std::net::SocketAddr::V4(addr)) = socket.local_addr()
            && !addr.ip().is_unspecified()
            && !addr.ip().is_loopback()
        {
            return Some(*addr.ip());
        }
    }
    None
}
fn format_phone_url(ip: Ipv4Addr, port: u16, token: &str, mode: PhoneSessionMode) -> String {
    format!(
        "https://{ip}:{port}/camera?t={token}&cam={}&mic={}",
        u8::from(mode.cam),
        u8::from(mode.mic)
    )
}
/// JSON capability/config document served at `/config` and sent as the WebSocket hello:
/// the page reads `cam`/`mic`/`sampleRate` and (re)starts its media accordingly.
fn phone_config_json(mode: PhoneSessionMode) -> String {
    format!(
        "{{\"cam\":{},\"mic\":{},\"sampleRate\":{}}}",
        mode.cam, mode.mic, PHONE_AUDIO_SAMPLE_RATE
    )
}
/// One classified phone WebSocket message payload.
enum PhonePacket<'a> {
    /// JPEG video frame (always the raw payload, starting `0xFF 0xD8`).
    VideoJpeg(&'a [u8]),
    /// Tagged PCM audio packet (already validated by [`parse_audio_packet`]).
    Audio,
}
/// A validated audio packet header plus its interleaved i16 LE sample bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ParsedAudio<'a> {
    sample_rate: u32,
    channels: u16,
    pcm: &'a [u8],
}
/// Splits a phone payload into a JPEG frame or a PCM audio packet. Returns `None` for
/// anything malformed so a stray or truncated packet can never reach the recorder.
fn classify_phone_packet(bytes: &[u8]) -> Option<PhonePacket<'_>> {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        return Some(PhonePacket::VideoJpeg(bytes));
    }
    parse_audio_packet(bytes).map(|_| PhonePacket::Audio)
}
fn parse_audio_packet(bytes: &[u8]) -> Option<ParsedAudio<'_>> {
    if bytes.first() != Some(&AUDIO_TAG) || bytes.len() <= AUDIO_HEADER_BYTES {
        return None;
    }
    let sample_rate = u32::from_le_bytes(bytes.get(1..5)?.try_into().ok()?);
    let channels = u16::from(bytes.get(5).copied()?);
    if !(8_000..=192_000).contains(&sample_rate) || !(1..=8).contains(&channels) {
        return None;
    }
    let pcm = &bytes[AUDIO_HEADER_BYTES..];
    let frame_bytes = usize::from(channels) * 2;
    if pcm.is_empty() || !pcm.len().is_multiple_of(frame_bytes) {
        return None;
    }
    let frames = pcm.len() / frame_bytes;
    if frames == 0 || frames > MAX_AUDIO_FRAMES_PER_PACKET {
        return None;
    }
    Some(ParsedAudio {
        sample_rate,
        channels,
        pcm,
    })
}
/// Target RMS of AGC-processed phone-mic speech (`-16 dBFS`).
const MIC_TARGET_RMS: f32 = 0.16;
/// Lowest phone-mic AGC gain: already-loud inputs pass through unattenuated.
const MIC_MIN_GAIN: f32 = 1.0;
/// Highest phone-mic AGC gain (`+24 dB`), enough for raw iOS `RemoteIO` captures.
const MIC_MAX_GAIN: f32 = 16.0;
/// Packet RMS below which the AGC gate closes and never ramps gain up, so dead
/// silence and room hiss are not amplified into audible noise.
const MIC_NOISE_FLOOR: f32 = 0.0008;
/// Fast RMS-envelope attack so a sudden shout lowers the gain before clipping.
const MIC_ENVELOPE_ATTACK_SECONDS: f32 = 0.010;
/// Moderate RMS-envelope release while speech continues (~0.4 s).
const MIC_ENVELOPE_RELEASE_SECONDS: f32 = 0.40;
/// Smooth gain-rise time constant (`+24 dB` over ~250 ms without clicks).
const MIC_GAIN_RISE_SECONDS: f32 = 0.060;
/// Faster gain-fall time constant so loud speech returns to near unity quickly.
const MIC_GAIN_FALL_SECONDS: f32 = 0.008;
/// Input magnitude below which [`soft_limit_sample`] stays linear.
const MIC_SOFT_KNEE: f32 = 0.7;
/// Asymptotic ceiling of the soft limiter; strictly inside full scale.
const MIC_CEILING: f32 = 0.98;
/// Smoothly limits a gained sample: linear up to [`MIC_SOFT_KNEE`], then a `tanh`
/// knee that approaches [`MIC_CEILING`] so the output never exceeds `[-1, 1]`.
fn soft_limit_sample(value: f32) -> f32 {
    let magnitude = value.abs();
    if magnitude <= MIC_SOFT_KNEE {
        return value;
    }
    let headroom = MIC_CEILING - MIC_SOFT_KNEE;
    let limited = MIC_SOFT_KNEE + headroom * ((magnitude - MIC_SOFT_KNEE) / headroom).tanh();
    value.signum() * limited
}
/// Zero-allocation adaptive voice AGC for the phone microphone. Raw iPhone Safari
/// audio can arrive around `-44 dBFS` RMS, far below normal recording level, so the
/// gain smoothly tracks speech RMS toward [`MIC_TARGET_RMS`] (bounded to
/// `[MIC_MIN_GAIN, MIC_MAX_GAIN]`) and feeds a soft limiter as the final safety net.
#[derive(Clone, Copy, Debug)]
struct PhoneMicAgc {
    /// Smoothed packet speech RMS envelope (linear full-scale).
    env_rms: f32,
    /// Current smoothed linear gain applied to incoming samples.
    current_gain: f32,
}
impl Default for PhoneMicAgc {
    fn default() -> Self {
        Self {
            env_rms: 0.0,
            current_gain: MIC_MIN_GAIN,
        }
    }
}
impl PhoneMicAgc {
    /// Processes one interleaved i16 LE PCM packet, writing the gained and
    /// soft-limited samples into `out` when provided, and returns the post-AGC peak
    /// level (`0.0..=MIC_CEILING`) for the live meter. All arithmetic is stack-only.
    fn process_pcm_i16(
        &mut self,
        pcm: &[u8],
        sample_rate: u32,
        channels: u16,
        mut out: Option<&mut [u8]>,
    ) -> f32 {
        let channels = usize::from(channels.max(1));
        let frame_bytes = channels * 2;
        if pcm.is_empty() || !pcm.len().is_multiple_of(frame_bytes) {
            return 0.0;
        }
        if out.as_ref().is_some_and(|dst| dst.len() < pcm.len()) {
            return 0.0;
        }
        let frames = pcm.len() / frame_bytes;
        let sample_count = frames * channels;
        let mut sum_sqr = 0.0_f32;
        for pair in pcm.as_chunks::<2>().0 {
            let sample = f32::from(i16::from_le_bytes(*pair)) / 32_768.0;
            sum_sqr += sample * sample;
        }
        let packet_rms = (sum_sqr / sample_count as f32).sqrt();
        let rate = sample_rate.max(1) as f32;
        let block_seconds = frames as f32 / rate;
        let gate_open = packet_rms >= MIC_NOISE_FLOOR;
        let mut target_gain = self.current_gain;
        if gate_open {
            if self.env_rms <= 0.0 {
                // First audible packet establishes the envelope immediately, so a
                // very short packet cannot look artificially quiet.
                self.env_rms = packet_rms;
            } else if packet_rms >= self.env_rms {
                let coeff = 1.0 - (-block_seconds / MIC_ENVELOPE_ATTACK_SECONDS).exp();
                self.env_rms += (packet_rms - self.env_rms) * coeff;
            } else {
                let coeff = 1.0 - (-block_seconds / MIC_ENVELOPE_RELEASE_SECONDS).exp();
                self.env_rms += (packet_rms - self.env_rms) * coeff;
            }
            target_gain =
                (MIC_TARGET_RMS / self.env_rms.max(1e-6)).clamp(MIC_MIN_GAIN, MIC_MAX_GAIN);
        } else if self.env_rms > 0.0 {
            // Gate closed: release the envelope toward silence but hold the gain so
            // dead air and hiss are never boosted.
            let coeff = 1.0 - (-block_seconds / MIC_ENVELOPE_RELEASE_SECONDS).exp();
            self.env_rms -= self.env_rms * coeff;
            if self.env_rms < 1e-7 {
                self.env_rms = 0.0;
            }
        }
        let rise = 1.0 - (-1.0 / (MIC_GAIN_RISE_SECONDS * rate)).exp();
        let fall = 1.0 - (-1.0 / (MIC_GAIN_FALL_SECONDS * rate)).exp();
        let mut peak = 0.0_f32;
        let mut out_slice = out.as_deref_mut();
        for (frame_index, frame) in pcm.chunks_exact(frame_bytes).enumerate() {
            let gain = &mut self.current_gain;
            if *gain < target_gain {
                *gain += (target_gain - *gain) * rise;
            } else if *gain > target_gain {
                *gain += (target_gain - *gain) * fall;
            }
            let gain_value = *gain;
            for (channel, pair) in frame.as_chunks::<2>().0.iter().enumerate() {
                let raw = f32::from(i16::from_le_bytes(*pair)) / 32_768.0;
                let processed = soft_limit_sample(raw * gain_value);
                let magnitude = processed.abs();
                if magnitude > peak {
                    peak = magnitude;
                }
                if let Some(dst) = out_slice.as_deref_mut() {
                    let offset = (frame_index * channels + channel) * 2;
                    // Round to i16 while keeping the quantized magnitude at or below
                    // the soft-limiter ceiling (rounding could otherwise add half an LSB).
                    let ceiling = (MIC_CEILING * 32_768.0).floor() as i32;
                    let quantized = (processed * 32_768.0)
                        .round()
                        .clamp(-ceiling as f32, ceiling as f32)
                        as i16;
                    dst[offset..offset + 2].copy_from_slice(&quantized.to_le_bytes());
                }
            }
        }
        if let Some(dst) = out.as_deref() {
            return pcm_peak(dst);
        }
        peak
    }
}
/// Converts interleaved i16 LE samples into `out` (cleared first), scaled to `[-1, 1]`.
/// Packets reaching the relay have already been AGC-processed and soft-limited.
/// Returns `None` without touching the recorder when the byte count is not frame-aligned.
fn pcm_i16le_to_f32(pcm: &[u8], channels: u16, out: &mut Vec<f32>) -> Option<()> {
    let frame_bytes = usize::from(channels.max(1)) * 2;
    if pcm.is_empty() || !pcm.len().is_multiple_of(frame_bytes) {
        return None;
    }
    out.clear();
    out.resize(pcm.len() / 2, 0.0);
    for (sample, pair) in out.iter_mut().zip(pcm.as_chunks::<2>().0) {
        *sample = f32::from(i16::from_le_bytes(*pair)) / 32_768.0;
    }
    Some(())
}
/// Peak absolute level (`0.0..=1.0`) of already-processed interleaved i16 LE samples,
/// for the mic meter.
fn pcm_peak(pcm: &[u8]) -> f32 {
    pcm.as_chunks::<2>()
        .0
        .iter()
        .map(|pair| (f32::from(i16::from_le_bytes(*pair)) / 32_768.0).abs())
        .fold(0.0_f32, f32::max)
}
fn query_token(query: &str) -> Option<String> {
    for pair in query.strip_prefix('?').unwrap_or(query).split('&') {
        let (key, value) = pair.split_once('=')?;
        if key == "t" {
            return (!value.is_empty()).then(|| value.trim().to_owned());
        }
    }
    None
}
fn validate_token(expected: &str, provided: Option<&str>) -> bool {
    let Some(provided) = provided.filter(|p| !expected.is_empty() && p.len() == expected.len())
    else {
        return false;
    };
    expected
        .bytes()
        .zip(provided.bytes())
        .fold(0_u8, |d, (a, b)| d | (a ^ b))
        == 0
}
#[derive(Clone, Debug, Default, PartialEq)]
/// Live state of the phone pairing server, mirrored into the recorder UI.
pub struct PhoneCameraStatus {
    /// The listener is bound and accepting connections.
    pub running: bool,
    /// A phone browser is streaming frames.
    pub connected: bool,
    /// Width of the latest frame, or 0 before the first frame.
    pub width: u32,
    /// Height of the latest frame, or 0 before the first frame.
    pub height: u32,
    /// Measured frame rate over the last [`FPS_WINDOW`].
    pub fps: f64,
    /// Total JPEG frames received by this server instance.
    pub frames_received: u64,
    /// The pairing URL (QR payload), when the listener is bound.
    pub url: Option<String>,
    /// Why the server is not running, when it failed to start.
    pub error: Option<String>,
    /// Which phone sources this pairing streams (camera, microphone, or both).
    pub mode: PhoneSessionMode,
    /// The phone has delivered microphone packets.
    pub mic_connected: bool,
    /// Latest microphone peak level, `0.0..=1.0`, for the setup meter.
    pub mic_level: f32,
    /// Total PCM audio packets received by this server instance.
    pub audio_packets_received: u64,
    /// Audio packets dropped because the bounded relay was full.
    pub audio_packets_dropped: u64,
    /// Sample rate of the latest microphone packet, or 0 before the first.
    pub audio_sample_rate: u32,
    /// Channel count of the latest microphone packet, or 0 before the first.
    pub audio_channels: u16,
}
impl PhoneCameraStatus {
    /// One-line human-readable state for the setup dialog status badge.
    pub fn label(&self) -> String {
        if let Some(error) = &self.error {
            return error.clone();
        }
        if self.connected && self.width > 0 && self.height > 0 {
            let mut label = format!(
                "Phone connected · {}×{} · {} fps",
                self.width,
                self.height,
                self.fps.round() as u64
            );
            if self.mode.mic && self.audio_sample_rate > 0 {
                label.push_str(&format!(" · mic {} Hz", self.audio_sample_rate));
            }
            label
        } else if self.mode.mic && self.mic_connected {
            format!(
                "Phone mic connected · mic {} Hz · {}%",
                self.audio_sample_rate,
                (self.mic_level * 100.0).round() as u64
            )
        } else if !self.running {
            "Phone server is off".to_owned()
        } else if self.connected && self.mode.mic && !self.mode.cam {
            "Phone connected · waiting for mic…".to_owned()
        } else {
            "Waiting for phone…".to_owned()
        }
    }
}
struct ClientSocket {
    peer: std::net::SocketAddr,
    stream: TcpStream,
}
/// Dedupe key for status publications: connected, size, fps, mic state/level bucket, mode.
type StatusKey = (bool, u32, u32, u64, bool, u64, bool, bool);
/// One queued microphone packet travelling from the WebSocket thread to the relay thread.
struct QueuedAudio {
    packet: Vec<u8>,
    timestamp: f64,
    sample_rate: u32,
    channels: u16,
}
struct Shared {
    token: String,
    started: Instant,
    running: bool,
    url: Option<String>,
    endpoint: Option<(Ipv4Addr, u16)>,
    mode: PhoneSessionMode,
    connected: bool,
    width: u32,
    height: u32,
    frame_times: VecDeque<Instant>,
    frames_received: u64,
    sink: Option<FrameSink>,
    clock: Option<Arc<dyn Clock>>,
    clients: Vec<ClientSocket>,
    subscribers: Vec<std::sync::mpsc::Sender<PhoneCameraStatus>>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    notified_key: Option<StatusKey>,
    mic_connected: bool,
    mic_level: f32,
    audio_packets_received: u64,
    audio_packets_dropped: u64,
    audio_sample_rate: u32,
    audio_channels: u16,
    last_audio_notify: Option<Instant>,
    audio_tx: Option<std::sync::mpsc::SyncSender<QueuedAudio>>,
    audio_join: Option<std::thread::JoinHandle<()>>,
    audio_pool: Vec<Vec<u8>>,
    mic_agc: PhoneMicAgc,
}
impl Shared {
    fn new(
        token: String,
        url: Option<String>,
        running: bool,
        endpoint: Option<(Ipv4Addr, u16)>,
    ) -> Self {
        Self {
            token,
            started: Instant::now(),
            running,
            url,
            endpoint,
            mode: PhoneSessionMode::default(),
            connected: false,
            width: 0,
            height: 0,
            frame_times: VecDeque::new(),
            frames_received: 0,
            sink: None,
            clock: None,
            clients: Vec::new(),
            subscribers: Vec::new(),
            wake: None,
            notified_key: None,
            mic_connected: false,
            mic_level: 0.0,
            audio_packets_received: 0,
            audio_packets_dropped: 0,
            audio_sample_rate: 0,
            audio_channels: 0,
            last_audio_notify: None,
            audio_tx: None,
            audio_join: None,
            audio_pool: Vec::new(),
            mic_agc: PhoneMicAgc::default(),
        }
    }
    fn now(&self) -> f64 {
        match &self.clock {
            Some(clock) => clock.now(),
            None => self.started.elapsed().as_secs_f64(),
        }
    }
    fn status(&self) -> PhoneCameraStatus {
        PhoneCameraStatus {
            running: self.running,
            connected: self.connected,
            width: self.width,
            height: self.height,
            fps: self.measured_fps(Instant::now()),
            frames_received: self.frames_received,
            url: self.url.clone(),
            error: None,
            mode: self.mode,
            mic_connected: self.mic_connected,
            mic_level: self.mic_level,
            audio_packets_received: self.audio_packets_received,
            audio_packets_dropped: self.audio_packets_dropped,
            audio_sample_rate: self.audio_sample_rate,
            audio_channels: self.audio_channels,
        }
    }
    fn measured_fps(&self, now: Instant) -> f64 {
        let Some(first) = self.frame_times.front() else {
            return 0.0;
        };
        let span = now.duration_since(*first).as_secs_f64();
        if self.frame_times.len() < 2 || span < 0.2 {
            return 0.0; // too little data for a rate yet
        }
        (self.frame_times.len() as f64 - 1.0) / span
    }
    fn observe(&mut self, frame: &CapturedFrame) {
        self.connected = true;
        self.width = frame.width;
        self.height = frame.height;
        self.frames_received += 1;
        let now = Instant::now();
        self.frame_times.push_back(now);
        while self
            .frame_times
            .front()
            .is_some_and(|f| now.duration_since(*f) > FPS_WINDOW)
        {
            self.frame_times.pop_front();
        }
        self.notify_if_changed();
    }
    fn observe_audio(&mut self, sample_rate: u32, channels: u16, level: f32) {
        self.connected = true;
        let was_connected = self.mic_connected;
        self.mic_connected = true;
        self.audio_packets_received += 1;
        self.audio_sample_rate = sample_rate;
        self.audio_channels = channels;
        self.mic_level = level.clamp(0.0, 1.0);
        let now = Instant::now();
        let due = self
            .last_audio_notify
            .is_none_or(|last| now.duration_since(last) >= AUDIO_NOTIFY_INTERVAL);
        if !was_connected || due {
            self.last_audio_notify = Some(now);
            self.notify_if_changed();
        }
    }
    fn key(&self) -> StatusKey {
        (
            self.connected,
            self.width,
            self.height,
            self.measured_fps(Instant::now()).round() as u64,
            self.mic_connected,
            (self.mic_level * 10.0).round() as u64,
            self.mode.cam,
            self.mode.mic,
        )
    }
    fn notify_if_changed(&mut self) {
        let key = self.key();
        if self.notified_key == Some(key) {
            return;
        }
        self.notified_key = Some(key);
        self.publish();
    }
    fn publish(&mut self) {
        if self.subscribers.is_empty() && self.wake.is_none() {
            return;
        }
        let status = self.status();
        self.subscribers
            .retain(|tx| tx.send(status.clone()).is_ok());
        if let Some(wake) = &self.wake {
            wake();
        }
    }
    fn register_client(&mut self, stream: &TcpStream) {
        if let (Ok(peer), Ok(clone)) = (stream.peer_addr(), stream.try_clone()) {
            self.clients.push(ClientSocket {
                peer,
                stream: clone,
            });
        }
    }
    fn unregister_client(&mut self, peer: std::net::SocketAddr) {
        self.clients.retain(|client| client.peer != peer);
    }
}
/// The local HTTPS/WSS pairing server. One instance lives while "Phone (Wi-Fi / QR)" is picked
pub struct PhoneCameraServer {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    join: Mutex<Option<std::thread::JoinHandle<()>>>,
    client_count: Arc<(Mutex<usize>, Condvar)>,
}
impl PhoneCameraServer {
    /// Starts the pairing server on the PC's LAN address, persisting (or reusing) its TLS
    pub fn start(cert_dir: impl Into<PathBuf>) -> Result<Arc<Self>, CaptureError> {
        Self::start_on_port(cert_dir, PHONE_CAMERA_DEFAULT_PORT)
    }
    #[allow(deprecated)]
    fn start_on_port(
        cert_dir: impl Into<PathBuf>,
        preferred_port: u16,
    ) -> Result<Arc<Self>, CaptureError> {
        let cert_dir = cert_dir.into();
        let ip = lan_ipv4().unwrap_or(Ipv4Addr::LOCALHOST);
        let (certs, key) = load_or_create_cert(&cert_dir, ip)?;
        let _ = rustls::crypto::ring::default_provider().install_default();
        let config = Arc::new(
            rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(certs, key)
                .map_err(|error| {
                    CaptureError::start(format!(
                        "the phone camera TLS configuration is invalid: {error}"
                    ))
                })?,
        );
        let listener = bind_listener(ip, preferred_port)?;
        let port = listener
            .local_addr()
            .map_err(|e| {
                CaptureError::start(format!(
                    "the phone camera listener address could not be read: {e}"
                ))
            })?
            .port();
        let token = generate_token();
        let url = format_phone_url(ip, port, &token, PhoneSessionMode::default());
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(Shared::new(
            token,
            Some(url),
            true,
            Some((ip, port)),
        )));
        let client_count = Arc::new((Mutex::new(0_usize), Condvar::new()));
        let accept_shared = Arc::clone(&shared);
        let accept_stop = Arc::clone(&stop);
        let accept_clients = Arc::clone(&client_count);
        let join = std::thread::Builder::new()
            .name("ezdit-phone-camera".to_owned())
            .spawn(move || {
                accept_loop(listener, config, accept_shared, accept_stop, accept_clients)
            })
            .map_err(|error| {
                CaptureError::start(format!(
                    "the phone camera server thread could not start: {error}"
                ))
            })?;
        Ok(Arc::new(Self {
            shared,
            stop,
            join: Mutex::new(Some(join)),
            client_count,
        }))
    }
    #[cfg(test)]
    pub(crate) fn detached(token: String, ip: Ipv4Addr, port: u16) -> Arc<Self> {
        let url = format_phone_url(ip, port, &generate_token(), PhoneSessionMode::default());
        Arc::new(Self {
            shared: Arc::new(Mutex::new(Shared::new(
                token,
                Some(url),
                false,
                Some((ip, port)),
            ))),
            stop: Arc::new(AtomicBool::new(true)),
            join: Mutex::new(None),
            client_count: Arc::new((Mutex::new(0_usize), Condvar::new())),
        })
    }
    pub(crate) fn url(&self) -> Option<String> {
        self.shared
            .lock()
            .ok()
            .and_then(|shared| shared.url.clone())
    }
    pub(crate) fn status(&self) -> PhoneCameraStatus {
        self.shared
            .lock()
            .map_or_else(|_| PhoneCameraStatus::default(), |shared| shared.status())
    }
    /// Subscribes to status transitions (connecting / connected / resolution / FPS /
    pub fn subscribe(&self) -> std::sync::mpsc::Receiver<PhoneCameraStatus> {
        let (tx, rx) = std::sync::mpsc::channel();
        if let Ok(mut shared) = self.shared.lock() {
            let status = shared.status();
            shared.subscribers.push(tx);
            shared.notified_key = Some(shared.key());
            let _ = shared.subscribers.last().map(|sender| sender.send(status));
        }
        rx
    }
    /// Sets a callback invoked after every status publication — the shell wires its UI waker
    pub fn set_wake_callback(&self, wake: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.wake = Some(Arc::new(wake));
        }
    }
    #[cfg(test)]
    pub(crate) fn attach(&self, sink: FrameSink, clock: Arc<dyn Clock>) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.sink = Some(sink);
            shared.clock = Some(clock);
        }
    }
    /// Sets which phone sources this pairing streams and republishes the pairing URL
    /// (the QR payload gains `cam`/`mic` flags, and an already-open page picks the new
    /// mode up from `/config` or the next WebSocket hello). No second server is started:
    /// camera and microphone always share this one connection.
    pub fn set_mode(&self, mode: PhoneSessionMode) {
        if let Ok(mut shared) = self.shared.lock() {
            if shared.mode == mode {
                return;
            }
            shared.mode = mode;
            if let Some((ip, port)) = shared.endpoint {
                shared.url = Some(format_phone_url(ip, port, &shared.token, mode));
            }
            shared.notified_key = None;
            shared.publish();
        }
    }
    /// Attaches a recording session: the frame sink when the camera is wanted, the audio
    /// sink (via the bounded relay) when the microphone is wanted, and nothing else.
    pub(crate) fn attach_session(
        &self,
        frame: Option<FrameSink>,
        audio: Option<AudioSink>,
        mode: PhoneSessionMode,
        clock: Arc<dyn Clock>,
    ) {
        self.set_mode(mode);
        if let Ok(mut shared) = self.shared.lock() {
            shared.sink = frame;
            shared.clock = Some(clock);
        }
        match audio {
            Some(sink) => self.attach_audio(sink),
            None => self.detach_audio(),
        }
    }
    /// Starts the bounded phone-mic relay thread feeding `sink`. Only called while a take
    /// records the phone microphone, so an unused phone mic costs no thread or buffer.
    pub(crate) fn attach_audio(&self, mut sink: AudioSink) {
        self.detach_audio();
        let (tx, rx) = std::sync::mpsc::sync_channel::<QueuedAudio>(AUDIO_RELAY_CAPACITY);
        let shared = Arc::clone(&self.shared);
        let spawned = std::thread::Builder::new()
            .name("ezdit-phone-mic".to_owned())
            .spawn(move || {
                let mut scratch: Vec<f32> = Vec::with_capacity(2048);
                let mut next_timestamp: Option<f64> = None;
                let mut last_format = (0_u32, 0_u16);
                while let Ok(queued) = rx.recv() {
                    let pcm = &queued.packet[AUDIO_HEADER_BYTES..];
                    if pcm_i16le_to_f32(pcm, queued.channels, &mut scratch).is_some() {
                        let frames = scratch.len() / usize::from(queued.channels.max(1));
                        let block_seconds = frames as f64 / f64::from(queued.sample_rate.max(1));
                        let format = (queued.sample_rate, queued.channels);
                        // Phone packets are stamped when the WebSocket thread reads them, so
                        // decode/scheduling jitter must not be mistaken for a capture gap
                        // (which WavAssetWriter would fill with silence, stretching the WAV).
                        // Advance by sample count; only re-anchor on a real pause.
                        let timestamp = match next_timestamp {
                            Some(next)
                                if last_format == format
                                    && queued.timestamp.is_finite()
                                    && (queued.timestamp - next).abs()
                                        <= AUDIO_TIMESTAMP_RESYNC_SECONDS =>
                            {
                                next
                            }
                            _ => queued.timestamp,
                        };
                        if timestamp.is_finite() {
                            next_timestamp = Some(timestamp + block_seconds);
                            last_format = format;
                        } else {
                            next_timestamp = None;
                        }
                        sink(CapturedAudio {
                            timestamp,
                            sample_rate: queued.sample_rate,
                            channels: queued.channels,
                            // The scratch buffer is reused for the next packet; the chunk
                            // handed to the recorder owns its samples, like local capture.
                            samples: scratch.clone(),
                        });
                    }
                    if let Ok(mut state) = shared.lock()
                        && state.audio_pool.len() < AUDIO_POOL_MAX
                    {
                        state.audio_pool.push(queued.packet);
                    }
                }
            });
        match spawned {
            Ok(join) => {
                if let Ok(mut shared) = self.shared.lock() {
                    shared.audio_tx = Some(tx);
                    shared.audio_join = Some(join);
                }
            }
            Err(error) => {
                tracing::warn!(%error, "phone microphone relay thread could not start");
            }
        }
    }
    /// Stops the phone-mic relay (draining queued packets into the sink first) and forgets
    /// the audio sink. The join happens without the shared lock held, since the relay
    /// briefly locks it to return packet buffers to the pool.
    pub(crate) fn detach_audio(&self) {
        let (tx, join) = match self.shared.lock() {
            Ok(mut shared) => (shared.audio_tx.take(), shared.audio_join.take()),
            Err(_) => (None, None),
        };
        drop(tx);
        if let Some(join) = join {
            let _ = join.join();
        }
        if let Ok(mut shared) = self.shared.lock() {
            shared.mic_connected = false;
            shared.mic_level = 0.0;
            shared.last_audio_notify = None;
            shared.mic_agc = PhoneMicAgc::default();
            shared.publish();
        }
    }
    pub(crate) fn detach(&self) {
        // Stop and drain the microphone relay while the take clock is still attached:
        // clearing the clock first made late packets fall back to the server's uptime
        // timestamp, which inserted minutes of silence and stretched the WAV past the
        // camera track.
        self.detach_audio();
        if let Ok(mut shared) = self.shared.lock() {
            shared.sink = None;
            shared.clock = None;
        }
    }
    /// Stops the server immediately: sets the stop flag, wakes the blocking accept with a
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.detach_audio();
        if let Ok(mut shared) = self.shared.lock() {
            shared.running = false;
            shared.connected = false;
            shared.mic_connected = false;
            shared.mic_level = 0.0;
            for client in shared.clients.drain(..) {
                let _ = client.stream.shutdown(Shutdown::Both);
            }
            shared.publish();
        }
        if let Some(url) = self.url()
            && let Some((ip, port)) = url_endpoint(&url)
        {
            let _ = TcpStream::connect((ip, port));
        }
        if let Ok(mut join) = self.join.lock()
            && let Some(handle) = join.take()
        {
            let _ = handle.join();
        }
        let (lock, condvar) = &*self.client_count;
        if let Ok(mut count) = lock.lock() {
            let deadline = Instant::now() + Duration::from_secs(2);
            while *count > 0 {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    tracing::debug!(
                        clients = *count,
                        "phone camera stopped with a connection thread still winding down"
                    );
                    break;
                }
                count = condvar
                    .wait_timeout(count, remaining)
                    .map_or_else(|e| e.into_inner().0, |(g, _)| g);
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn ingest_jpeg_at(
        &self,
        jpeg: &[u8],
        timestamp: f64,
    ) -> Result<CapturedFrame, CaptureError> {
        let frame = decode_jpeg_frame(jpeg, timestamp)?;
        let (width, height) = (frame.width, frame.height);
        Ok(match forward_decoded(&self.shared, frame) {
            Some(frame) => frame,
            None => CapturedFrame {
                timestamp,
                kind: AssetKind::Webcam,
                width,
                height,
                rgba: Vec::new(),
            },
        })
    }
    #[cfg(test)]
    pub(crate) fn ingest_audio_packet_at(&self, packet: &[u8], timestamp: f64) -> bool {
        forward_audio_packet(&self.shared, packet, timestamp)
    }
}
/// Validates one PCM packet, updates the live mic status, and queues a copy for the relay
/// thread when a take is recording the phone microphone (dropping when the bounded queue
/// is full so a stalled recorder can never grow memory). Returns whether it parsed.
fn forward_audio_packet(shared: &Arc<Mutex<Shared>>, packet: &[u8], timestamp: f64) -> bool {
    let Some(parsed) = parse_audio_packet(packet) else {
        return false;
    };
    let Ok(mut state) = shared.lock() else {
        return false;
    };
    let Some(tx) = state.audio_tx.clone() else {
        let level =
            state
                .mic_agc
                .process_pcm_i16(parsed.pcm, parsed.sample_rate, parsed.channels, None);
        state.observe_audio(parsed.sample_rate, parsed.channels, level);
        return true;
    };
    let mut buffer = state.audio_pool.pop().unwrap_or_default();
    buffer.clear();
    buffer.extend_from_slice(packet);
    let level = state.mic_agc.process_pcm_i16(
        parsed.pcm,
        parsed.sample_rate,
        parsed.channels,
        Some(&mut buffer[AUDIO_HEADER_BYTES..]),
    );
    state.observe_audio(parsed.sample_rate, parsed.channels, level);
    match tx.try_send(QueuedAudio {
        packet: buffer,
        timestamp,
        sample_rate: parsed.sample_rate,
        channels: parsed.channels,
    }) {
        Ok(()) => true,
        Err(std::sync::mpsc::TrySendError::Full(queued)) => {
            state.audio_packets_dropped += 1;
            if state.audio_pool.len() < AUDIO_POOL_MAX {
                state.audio_pool.push(queued.packet);
            }
            true
        }
        Err(std::sync::mpsc::TrySendError::Disconnected(queued)) => {
            state.audio_tx = None;
            if state.audio_pool.len() < AUDIO_POOL_MAX {
                state.audio_pool.push(queued.packet);
            }
            true
        }
    }
}
impl Drop for PhoneCameraServer {
    fn drop(&mut self) {
        self.stop();
    }
}
fn decode_jpeg_frame(jpeg: &[u8], timestamp: f64) -> Result<CapturedFrame, CaptureError> {
    let image = image::load_from_memory(jpeg).map_err(|e| CaptureError::start(format!("a phone camera frame could not be decoded ({e}); keep the phone on the same Wi-Fi and try again.")))?;
    let rgba = image.to_rgba8();
    let (width, height) = (rgba.width(), rgba.height());
    if width == 0 || height == 0 {
        return Err(CaptureError::start(
            "the phone sent an empty camera frame; reopen the pairing page on the phone."
                .to_owned(),
        ));
    }
    Ok(CapturedFrame {
        timestamp,
        kind: AssetKind::Webcam,
        width,
        height,
        rgba: rgba.into_raw(),
    })
}
fn generate_token() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mut state = nanos
        ^ (u64::from(std::process::id()) << 32)
        ^ COUNTER.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
    let mut token = String::with_capacity(32);
    for _ in 0..2 {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = [(30, 0xBF58_476D_1CE4_E5B9_u64), (27, 0x94D0_49BB_1331_11EB)]
            .into_iter()
            .fold(state, |z, (s, m)| (z ^ (z >> s)).wrapping_mul(m));
        token.push_str(&format!("{:016x}", z ^ (z >> 31)));
    }
    token
}
fn bind_listener(ip: Ipv4Addr, preferred_port: u16) -> Result<TcpListener, CaptureError> {
    match TcpListener::bind((ip, preferred_port)) {
        Ok(listener) => Ok(listener),
        Err(error) if preferred_port != 0 && error.kind() == std::io::ErrorKind::AddrInUse => {
            tracing::info!(
                preferred_port,
                "phone camera port is busy; using an ephemeral port"
            );
            TcpListener::bind((ip, 0)).map_err(|e| CaptureError::start(format!("the phone camera server could not bind a port on this network ({e}); check that no firewall blocks inbound LAN connections.")))
        }
        Err(error) => Err(CaptureError::start(format!(
            "the phone camera server could not bind port {preferred_port} ({error}); check that no firewall blocks inbound LAN connections."
        ))),
    }
}
fn load_or_create_cert(
    dir: &Path,
    ip: Ipv4Addr,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), CaptureError> {
    std::fs::create_dir_all(dir).map_err(|error| CaptureError::start(format!(
            "the phone camera certificate folder could not be created ({error}); pick the phone again to retry."
        )))?;
    let cert_path = dir.join("cert.pem");
    let key_path = dir.join("key.pem");
    let ip_path = dir.join("ip.txt");
    let stored_ip = std::fs::read_to_string(&ip_path)
        .map(|text| text.trim().to_owned())
        .unwrap_or_default();
    if stored_ip == ip.to_string()
        && let (Ok(cert_pem), Ok(key_pem)) = (
            std::fs::read_to_string(&cert_path),
            std::fs::read_to_string(&key_path),
        )
        && let Some(cert) = pem_block(&cert_pem, "CERTIFICATE")
        && let Some(key) = pem_private_key(&key_pem)
    {
        return Ok((vec![CertificateDer::from(cert)], key));
    }
    let certified =
        rcgen::generate_simple_self_signed(vec![ip.to_string(), "localhost".to_owned()]).map_err(
            |error| {
                CaptureError::start(format!(
                    "the phone camera certificate could not be created: {error}"
                ))
            },
        )?;
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();
    let write_file = |path: &Path, contents: &str, what: &str| {
        std::fs::write(path, contents).map_err(|error| {
            CaptureError::start(format!(
                "the phone camera {what} could not be saved ({error})."
            ))
        })
    };
    write_file(&cert_path, &cert_pem, "certificate")?;
    write_file(&key_path, &key_pem, "key")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600));
    }
    let _ = std::fs::write(&ip_path, ip.to_string());
    let cert = pem_block(&cert_pem, "CERTIFICATE").ok_or_else(|| {
        CaptureError::start("the phone camera certificate could not be read back.".to_owned())
    })?;
    let key = pem_private_key(&key_pem).ok_or_else(|| {
        CaptureError::start("the phone camera key could not be read back.".to_owned())
    })?;
    Ok((vec![CertificateDer::from(cert)], key))
}
fn pem_block(pem: &str, label: &str) -> Option<Vec<u8>> {
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let start = pem.find(&begin)? + begin.len();
    let stop = pem[start..].find(&end)? + start;
    base64_decode(&pem[start..stop])
}
fn pem_private_key(pem: &str) -> Option<PrivateKeyDer<'static>> {
    for (label, kind) in [
        ("PRIVATE KEY", 0_u8),
        ("RSA PRIVATE KEY", 1_u8),
        ("EC PRIVATE KEY", 2_u8),
    ] {
        if let Some(der) = pem_block(pem, label) {
            return Some(match kind {
                0 => PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(der)),
                1 => PrivateKeyDer::Pkcs1(rustls::pki_types::PrivatePkcs1KeyDer::from(der)),
                _ => PrivateKeyDer::Sec1(rustls::pki_types::PrivateSec1KeyDer::from(der)),
            });
        }
    }
    None
}
fn base64_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .fold(0_u32, |acc, &b| (acc << 8) | u32::from(b))
            << (8 * (3 - chunk.len()));
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(match (i, chunk.len()) {
                (2, 1) | (3, 1) | (3, 2) => '=',
                _ => ALPHABET[(n >> shift) as usize & 63] as char,
            });
        }
    }
    out
}
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    fn value(byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some(u32::from(byte - b'A')),
            b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::new();
    let mut acc = 0_u32;
    let mut bits = 0_u32;
    for byte in text.bytes() {
        if byte.is_ascii_whitespace() || byte == b'=' {
            continue;
        }
        acc = (acc << 6) | value(byte)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut block = Vec::with_capacity(data.len() + 72);
    block.extend_from_slice(data);
    block.push(0x80);
    while block.len() % 64 != 56 {
        block.push(0);
    }
    block.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in block.as_chunks::<64>().0 {
        let mut w = [0_u32; 80];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate().take(16) {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999_u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let tmp = [f, e, k, word]
                .iter()
                .fold(a.rotate_left(5), |acc, &v| acc.wrapping_add(v));
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, tmp);
        }
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *slot = slot.wrapping_add(v);
        }
    }
    let mut out = [0_u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}
fn websocket_accept(key: &str) -> String {
    let joined = format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64_encode(&sha1(joined.as_bytes()))
}
fn url_endpoint(url: &str) -> Option<(Ipv4Addr, u16)> {
    let authority = url.strip_prefix("https://")?.split('/').next()?;
    let (host, port) = authority.rsplit_once(':')?;
    Some((host.parse().ok()?, port.parse().ok()?))
}
fn dec_clients(counter: &Arc<(Mutex<usize>, Condvar)>) {
    if let Ok(mut count) = counter.0.lock() {
        *count = count.saturating_sub(1);
    }
    counter.1.notify_all();
}
fn accept_loop(
    listener: TcpListener,
    config: Arc<rustls::ServerConfig>,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    client_count: Arc<(Mutex<usize>, Condvar)>,
) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(mut count) = client_count.0.lock() {
                    *count += 1;
                }
                let shared = Arc::clone(&shared);
                let stop = Arc::clone(&stop);
                let config = Arc::clone(&config);
                let counter = Arc::clone(&client_count);
                let spawned = std::thread::Builder::new()
                    .name("ezdit-phone-client".to_owned())
                    .spawn(move || {
                        serve_connection(stream, config, shared, stop);
                        dec_clients(&counter);
                    });
                if let Err(error) = spawned {
                    dec_clients(&client_count);
                    tracing::warn!(%error, "phone camera client thread could not start");
                }
            }
            Err(error) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                tracing::warn!(%error, "phone camera accept failed");
            }
        }
    }
}
fn read_exact_until_stopped<S: Read>(
    stream: &mut S,
    buf: &mut [u8],
    stop: &AtomicBool,
) -> Option<()> {
    let mut filled = 0;
    while filled < buf.len() {
        match stream.read(&mut buf[filled..]) {
            Ok(0) => return None,
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if stop.load(Ordering::SeqCst) {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
    Some(())
}
fn serve_connection(
    stream: TcpStream,
    config: Arc<rustls::ServerConfig>,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
) {
    let peer = stream.peer_addr().ok();
    if let Ok(mut state) = shared.lock() {
        state.register_client(&stream);
    }
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(CLIENT_READ_TIMEOUT));
    serve_connection_inner(stream, config, &shared, &stop);
    if let (Some(peer), Ok(mut state)) = (peer, shared.lock()) {
        state.unregister_client(peer);
    }
}
fn respond<S: Write>(stream: &mut S, status: &str, body: &str) {
    respond_typed(stream, status, "text/html; charset=utf-8", body);
}
fn respond_typed<S: Write>(stream: &mut S, status: &str, content_type: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}
fn serve_connection_inner(
    stream: TcpStream,
    config: Arc<rustls::ServerConfig>,
    shared: &Arc<Mutex<Shared>>,
    stop: &AtomicBool,
) {
    let Ok(tls) = rustls::ServerConnection::new(config) else {
        return;
    };
    let mut stream = rustls::StreamOwned::new(tls, stream);
    let Some(head) = read_http_head(&mut stream, stop) else {
        return;
    };
    let (request_line, websocket_key) = parse_head(&head);
    let mut parts = request_line.split_whitespace();
    let _method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let token_ok = shared
        .lock()
        .is_ok_and(|shared| validate_token(&shared.token, query_token(query).as_deref()));
    match path {
        "/camera" => {
            let (status, body) = if token_ok {
                ("200 OK", PAGE_HTML)
            } else {
                (
                    "403 Forbidden",
                    "<!doctype html><title>Phone camera</title><p style='font-family:sans-serif'>This pairing link is invalid or has expired. Scan the QR code again.</p>",
                )
            };
            respond(&mut stream, status, body);
        }
        "/config" if token_ok => {
            let mode = shared
                .lock()
                .map_or_else(|_| PhoneSessionMode::default(), |state| state.mode);
            respond_typed(
                &mut stream,
                "200 OK",
                "application/json",
                &phone_config_json(mode),
            );
        }
        "/config" => respond(&mut stream, "403 Forbidden", ""),
        "/ws" if token_ok => {
            let Some(key) = websocket_key.as_deref() else {
                return;
            };
            let response = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                websocket_accept(key)
            );
            if stream.write_all(response.as_bytes()).is_err() {
                return;
            }
            let _ = stream.flush();
            // Hello with the requested capabilities, so a page opened from an older QR
            // payload (or with both sources toggled since) resyncs before capturing.
            let mode = shared
                .lock()
                .map_or_else(|_| PhoneSessionMode::default(), |state| state.mode);
            if write_ws_frame(&mut stream, 1, phone_config_json(mode).as_bytes()).is_err() {
                return;
            }
            let _ = stream.flush();
            websocket_loop(&mut stream, shared, stop);
        }
        "/ws" => respond(&mut stream, "403 Forbidden", ""),
        _ => respond(&mut stream, "404 Not Found", ""),
    }
    if let Ok(mut shared) = shared.lock() {
        shared.connected = false;
        shared.mic_connected = false;
        shared.mic_level = 0.0;
        shared.publish();
    }
}
fn read_http_head<S: Read>(stream: &mut S, stop: &AtomicBool) -> Option<String> {
    let mut head = Vec::with_capacity(1024);
    while head.len() < MAX_HEADER_BYTES {
        let mut byte = [0_u8; 1];
        read_exact_until_stopped(stream, &mut byte, stop)?;
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") || head.ends_with(b"\n\n") {
            return String::from_utf8(head).ok();
        }
    }
    None
}
fn parse_head(head: &str) -> (String, Option<String>) {
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default().trim().to_owned();
    let key = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("sec-websocket-key"))
        .map(|(_, value)| value.trim().to_owned());
    (request_line, key)
}
struct WsFrame {
    fin: bool,
    opcode: u8,
}
fn read_ws_frame<S: Read>(
    stream: &mut S,
    payload: &mut Vec<u8>,
    stop: &AtomicBool,
) -> Option<WsFrame> {
    let mut head = [0_u8; 2];
    read_exact_until_stopped(stream, &mut head, stop)?;
    let fin = head[0] & 0x80 != 0;
    let opcode = head[0] & 0x0F;
    let masked = head[1] & 0x80 != 0;
    let mut len = u64::from(head[1] & 0x7F);
    if len == 126 {
        let mut ext = [0_u8; 2];
        read_exact_until_stopped(stream, &mut ext, stop)?;
        len = u64::from(u16::from_be_bytes(ext));
    } else if len == 127 {
        let mut ext = [0_u8; 8];
        read_exact_until_stopped(stream, &mut ext, stop)?;
        len = u64::from_be_bytes(ext);
    }
    if len > MAX_FRAME_BYTES as u64 {
        return None;
    }
    let mut mask = [0_u8; 4];
    if masked {
        read_exact_until_stopped(stream, &mut mask, stop)?;
    }
    payload.clear();
    payload.resize(len as usize, 0);
    if !payload.is_empty() {
        read_exact_until_stopped(stream, payload, stop)?;
    }
    if masked {
        payload
            .iter_mut()
            .enumerate()
            .for_each(|(i, b)| *b ^= mask[i % 4]);
    }
    Some(WsFrame { fin, opcode })
}
fn write_ws_frame<S: Write>(stream: &mut S, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut head = vec![0x80 | opcode];
    if payload.len() < 126 {
        head.push(payload.len() as u8);
    } else if payload.len() <= u16::MAX as usize {
        head.push(126);
        head.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        head.push(127);
        head.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    stream.write_all(&head)?;
    stream.write_all(payload)
}
fn websocket_loop<S: Read + Write>(stream: &mut S, shared: &Arc<Mutex<Shared>>, stop: &AtomicBool) {
    if let Ok(mut shared) = shared.lock() {
        shared.connected = true;
        shared.publish();
    }
    let mut payload: Vec<u8> = Vec::with_capacity(64 * 1024);
    let mut fragments: Vec<u8> = Vec::with_capacity(64 * 1024);
    while !stop.load(Ordering::SeqCst) {
        let Some(frame) = read_ws_frame(stream, &mut payload, stop) else {
            break;
        };
        match frame.opcode {
            8 => break,
            9 => {
                if write_ws_frame(stream, 10, &payload).is_err() || stream.flush().is_err() {
                    break;
                }
            }
            10 => {}
            0..=2 => {
                fragments.extend_from_slice(&payload);
                if fragments.len() > MAX_FRAME_BYTES {
                    break;
                }
                if frame.fin {
                    let timestamp = shared.lock().map_or(0.0, |shared| shared.now());
                    match classify_phone_packet(&fragments) {
                        Some(PhonePacket::VideoJpeg(jpeg)) => {
                            match decode_jpeg_frame(jpeg, timestamp) {
                                Ok(d) => {
                                    let _ = forward_decoded(shared, d);
                                }
                                Err(error) => {
                                    tracing::debug!(%error, "dropping an undecodable phone camera frame")
                                }
                            }
                        }
                        Some(PhonePacket::Audio) => {
                            forward_audio_packet(shared, &fragments, timestamp);
                        }
                        None => {
                            tracing::debug!("dropping an unrecognised phone packet")
                        }
                    }
                    fragments.clear();
                }
            }
            _ => {}
        }
    }
}
fn forward_decoded(shared: &Arc<Mutex<Shared>>, frame: CapturedFrame) -> Option<CapturedFrame> {
    let mut sink = {
        let Ok(mut shared) = shared.lock() else {
            return Some(frame);
        };
        shared.observe(&frame);
        shared.sink.take()
    };
    let mut frame = Some(frame);
    if let Some(attached) = sink.as_mut()
        && let Some(decoded) = frame.take()
    {
        attached(decoded);
    }
    if sink.is_some()
        && let Ok(mut shared) = shared.lock()
        && shared.sink.is_none()
    {
        shared.sink = sink.take();
    }
    frame
}
const PAGE_HTML: &str = r##"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>ScreenFast Phone Camera</title><style>
html,body{margin:0;height:100%;background:#111;color:#eee;font-family:-apple-system,system-ui,sans-serif;overflow:hidden}#stage{position:fixed;inset:0;display:flex;align-items:center;justify-content:center;background:#000}video{width:100%;height:100%;object-fit:cover;background:#000}#bar{position:fixed;top:calc(env(safe-area-inset-top,0px) + 10px);left:10px;right:10px;display:flex;gap:8px;align-items:center;justify-content:center;flex-wrap:wrap}#badge{padding:6px 10px;border-radius:999px;background:rgba(20,20,20,.78);border:1px solid rgba(255,255,255,.25);font-size:13px}#badge.on{border-color:#4caf7d;color:#b9f4d4}#controls{position:fixed;left:10px;right:10px;bottom:calc(env(safe-area-inset-bottom,0px) + 12px);display:flex;gap:8px;justify-content:center;flex-wrap:wrap}button{appearance:none;border:1px solid rgba(255,255,255,.35);background:rgba(28,28,28,.85);color:#eee;border-radius:999px;padding:10px 16px;font-size:15px}button:active{background:rgba(70,90,110,.9)}button[aria-pressed="true"]{background:#d8d8d8;color:#111}#hint{position:fixed;left:10px;right:10px;bottom:calc(env(safe-area-inset-bottom,0px) + 64px);text-align:center;font-size:13px;color:#bbb;text-shadow:0 1px 3px #000}
#micbar{position:fixed;top:calc(env(safe-area-inset-top,0px) + 52px);left:50%;transform:translateX(-50%);display:none;gap:8px;align-items:center;padding:6px 10px;border-radius:999px;background:rgba(20,20,20,.78);border:1px solid rgba(255,255,255,.25);font-size:13px}#micfill{height:100%;width:0%;background:#4caf7d;border-radius:999px}#mictrack{width:90px;height:8px;border-radius:999px;background:rgba(255,255,255,.18);overflow:hidden}#nomedia{position:absolute;inset:0;display:none;align-items:center;justify-content:center;text-align:center;padding:24px;color:#bbb;font-size:15px;line-height:1.5}</style></head><body><div id="stage"><video id="v" autoplay playsinline muted></video><div id="nomedia">Camera is off for this pairing.<br>Your microphone is streaming to ScreenFast.</div></div><div id="bar"><span id="badge">Connecting…</span></div><div id="micbar"><span id="micstate">Mic</span><div id="mictrack"><div id="micfill"></div></div></div><div id="controls"><button id="flip" type="button">Flip camera</button><button id="res720" type="button" aria-pressed="true">720p</button><button id="res1080" type="button" aria-pressed="false">1080p</button></div><div id="hint"></div><script>
(function () {
var video = document.getElementById('v'), badge = document.getElementById('badge'), hint = document.getElementById('hint');
var canvas = document.createElement('canvas'), ctx = canvas.getContext('2d');
var facing = 'user', width = 1280, height = 720;
var stream = null, ws = null, wakeLock = null, sent = 0, sentAt = performance.now();
var params = new URLSearchParams(location.search);
var wantCam = params.get('cam') !== '0', wantMic = params.get('mic') === '1';
var curCam = null, curMic = null, audioCtx = null, audioNodes = [], pending = new Float32Array(1024), pendingLen = 0;
var micFill = document.getElementById('micfill'), micState = document.getElementById('micstate'), micBar = document.getElementById('micbar');
var camText = '', micLive = false;
var VIDEO_BUFFER_LIMIT = 65536, AUDIO_BUFFER_LIMIT = 1048576;
var mediaGen = 0, mediaStarting = false, mediaQueued = false;
var audioGen = 0, workletSeq = 0;
var pumpId = 0, encoding = false, encodingId = 0;
function setBadge(text, on) { badge.textContent = text; badge.className = on ? 'on' : ''; }
function refreshBadge(on) { var parts = []; if (wantCam && camText) parts.push(camText); if (wantMic) parts.push(micLive ? 'Mic live' : 'Mic starting…'); setBadge(parts.length ? parts.join(' · ') : 'Connecting…', on); }
function setMicLevel(peak) { if (micFill) micFill.style.width = Math.min(100, Math.round(peak * 100)) + '%'; }
function updateModeUI() { document.getElementById('nomedia').style.display = wantCam ? 'none' : 'flex'; video.style.display = wantCam ? '' : 'none'; micBar.style.display = wantMic ? 'flex' : 'none'; ['flip', 'res720', 'res1080'].forEach(function (id) { document.getElementById(id).style.display = wantCam ? '' : 'none'; }); if (micState) micState.textContent = wantMic ? 'Mic' : ''; refreshBadge(true); }
async function keepAwake() { try { if ('wakeLock' in navigator && !wakeLock) { wakeLock = await navigator.wakeLock.request('screen'); wakeLock.addEventListener('release', function () { wakeLock = null; }); } } catch (e) { /* wake lock is best-effort */ } }
document.addEventListener('visibilitychange', function () { if (document.visibilityState === 'visible') keepAwake(); });
function scheduleTick(id) {
  if (id !== pumpId) return;
  if ('requestVideoFrameCallback' in video) video.requestVideoFrameCallback(function () { tick(id); });
  else setTimeout(function () { tick(id); }, 33);
}
function startPump() {
  var id = ++pumpId;
  encoding = false;
  encodingId = 0;
  scheduleTick(id);
}
function tick(id) {
  if (id !== pumpId) return;
  if (ws && ws.readyState === 1 && !encoding && ws.bufferedAmount <= VIDEO_BUFFER_LIMIT && video.readyState >= 2 && video.videoWidth > 0) {
    if (canvas.width !== video.videoWidth) canvas.width = video.videoWidth;
    if (canvas.height !== video.videoHeight) canvas.height = video.videoHeight;
    ctx.drawImage(video, 0, 0, canvas.width, canvas.height);
    encoding = true;
    encodingId = id;
    canvas.toBlob(function (blob) {
      if (encodingId === id) encoding = false;
      if (id !== pumpId || !blob || !ws || ws.readyState !== 1 || ws.bufferedAmount > VIDEO_BUFFER_LIMIT) return;
      blob.arrayBuffer().then(function (buf) {
        if (id !== pumpId || !ws || ws.readyState !== 1 || ws.bufferedAmount > VIDEO_BUFFER_LIMIT) return;
        ws.send(new Uint8Array(buf)); sent += 1;
        var now = performance.now();
        if (now - sentAt >= 1000) { var fps = Math.round(sent * 1000 / (now - sentAt)); camText = 'Connected · ' + video.videoWidth + '×' + video.videoHeight + ' · ' + fps + ' fps'; refreshBadge(true); sent = 0; sentAt = now; }
      });
    }, 'image/jpeg', 0.82);
  }
  scheduleTick(id);
}
function connectWs() { var url = (location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + '/ws' + location.search; ws = new WebSocket(url); ws.binaryType = 'arraybuffer'; ws.onopen = function () { refreshBadge(true); fetchConfig(); }; ws.onmessage = function (ev) { try { var m = JSON.parse(ev.data); if (m && typeof m.cam === 'boolean') applyMode(m.cam, m.mic); } catch (e) { /* binary frames are uploads, not server messages */ } }; ws.onclose = function () { setBadge('Disconnected — reopening…', false); setTimeout(connectWs, 1000); }; ws.onerror = function () { try { ws.close(); } catch (e) {} }; }
function stopMedia() { pumpId += 1; encoding = false; encodingId = 0; stopAudio(); video.srcObject = null; if (stream) stream.getTracks().forEach(function (t) { t.stop(); }); stream = null; }
async function tryMedia(list) { var lastErr = null; for (var i = 0; i < list.length; i++) { try { return await navigator.mediaDevices.getUserMedia(list[i]); } catch (e) { lastErr = e; } } throw lastErr; }
async function startMedia() {
  if (mediaStarting) { mediaQueued = true; return; }
  mediaStarting = true;
  try {
    var gen = ++mediaGen;
    stopMedia();
    var videoC = wantCam ? { facingMode: facing, width: { ideal: width }, height: { ideal: height }, frameRate: { ideal: 60 } } : false;
    var audioStrict = { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1, sampleRate: 48000 };
    var attempts = [];
    if (wantCam && wantMic) attempts = [{ video: videoC, audio: audioStrict }, { video: videoC, audio: true }, { video: videoC, audio: false }, { video: false, audio: audioStrict }];
    else if (wantCam) attempts = [{ video: videoC, audio: false }];
    else if (wantMic) attempts = [{ video: false, audio: audioStrict }, { video: false, audio: true }];
    else attempts = [{ video: false, audio: false }];
    var got = null;
    try { got = await tryMedia(attempts); } catch (e) { if (gen !== mediaGen) return; setBadge('Blocked — allow camera/mic in the browser', false); hint.textContent = String(e && e.message ? e.message : e); micLive = false; return; }
    if (gen !== mediaGen) { got.getTracks().forEach(function (t) { t.stop(); }); return; }
    stream = got;
    video.srcObject = stream;
    if (wantCam && stream.getVideoTracks().length) { try { await video.play(); } catch (e) {} if (gen !== mediaGen) return; startPump(); }
    if (wantMic && stream.getAudioTracks().length) startAudio(stream); else stopAudio();
    hint.textContent = ''; refreshBadge(true);
  } finally {
    mediaStarting = false;
    if (mediaQueued) { mediaQueued = false; startMedia(); }
  }
}
function applyMode(cam, mic) { cam = !!cam; mic = !!mic; if (curCam === cam && curMic === mic && (stream || mediaStarting)) return; curCam = cam; curMic = mic; wantCam = cam; wantMic = mic; updateModeUI(); startMedia(); }
async function fetchConfig() { try { var r = await fetch('/config' + location.search, { cache: 'no-store' }); if (r.ok) { var c = await r.json(); applyMode(c.cam, c.mic); } } catch (e) { /* keep the URL params */ } }
function stopAudio() { audioGen += 1; audioNodes.forEach(function (n) { try { n.disconnect(); } catch (e) {} if (n.port) { n.port.onmessage = null; try { n.port.close(); } catch (e) {} } if (n.onaudioprocess !== undefined) n.onaudioprocess = null; }); audioNodes = []; pendingLen = 0; micLive = false; }
function sendPcm(f32s) { if (!ws || ws.readyState !== 1 || ws.bufferedAmount > AUDIO_BUFFER_LIMIT) return; var rate = Math.round(audioCtx && audioCtx.sampleRate ? audioCtx.sampleRate : 48000); if (!(rate > 0)) rate = 48000; var bytes = new Uint8Array(6 + f32s.length * 2); var dv = new DataView(bytes.buffer); bytes[0] = 0xA1; dv.setUint32(1, rate, true); bytes[5] = 1; for (var i = 0; i < f32s.length; i++) { var s = Math.max(-1, Math.min(1, f32s[i])); dv.setInt16(6 + i * 2, Math.round(s * 32767), true); } ws.send(bytes); }
function pushSamples(floats) { var peak = 0; for (var i = 0; i < floats.length; i++) { var a = Math.abs(floats[i]); if (a > peak) peak = a; } setMicLevel(peak); var off = 0; while (off < floats.length) { var n = Math.min(1024 - pendingLen, floats.length - off); pending.set(floats.subarray(off, off + n), pendingLen); pendingLen += n; off += n; if (pendingLen === 1024) { sendPcm(pending); pendingLen = 0; } } }
async function startAudio(mediaStream) {
  stopAudio();
  var gen = audioGen;
  try {
    if (!audioCtx || audioCtx.state === 'closed') audioCtx = new (window.AudioContext || window.webkitAudioContext)();
    if (audioCtx.state === 'suspended') { var resumed = audioCtx.resume(); if (resumed && resumed.catch) resumed.catch(function () {}); }
    var src = audioCtx.createMediaStreamSource(mediaStream);
    var used = false;
    if (audioCtx.audioWorklet) {
      try {
        var name = 'ezdit-pcm-' + (++workletSeq);
        var code = "class P extends AudioWorkletProcessor{process(i){var c=i[0]&&i[0][0];if(c)this.port.postMessage(c.slice(0));return true}}registerProcessor('" + name + "',P);";
        var url = URL.createObjectURL(new Blob([code], { type: 'text/javascript' }));
        try { await audioCtx.audioWorklet.addModule(url); } finally { URL.revokeObjectURL(url); }
        if (gen !== audioGen) { try { src.disconnect(); } catch (e) {} return; }
        var node = new AudioWorkletNode(audioCtx, name);
        var muted = audioCtx.createGain(); muted.gain.value = 0;
        node.port.onmessage = function (e) { if (gen !== audioGen) return; pushSamples(e.data); };
        src.connect(node); node.connect(muted); muted.connect(audioCtx.destination);
        audioNodes = [src, node, muted]; used = true;
      } catch (e) { /* fall through to ScriptProcessor */ }
    }
    if (!used) {
      if (gen !== audioGen) { try { src.disconnect(); } catch (e) {} return; }
      var sp = audioCtx.createScriptProcessor(4096, 1, 1);
      var sinkGain = audioCtx.createGain(); sinkGain.gain.value = 0;
      sp.onaudioprocess = function (e) { if (gen !== audioGen) return; pushSamples(e.inputBuffer.getChannelData(0)); };
      src.connect(sp); sp.connect(sinkGain); sinkGain.connect(audioCtx.destination);
      audioNodes = [src, sp, sinkGain];
    }
    if (gen !== audioGen) return;
    micLive = true; setMicLevel(0); refreshBadge(true);
  } catch (e) { if (gen !== audioGen) return; micLive = false; if (micState) micState.textContent = 'Mic blocked'; refreshBadge(false); }
}
function wakeAudio() { if (audioCtx && audioCtx.state === 'suspended') { var resumed = audioCtx.resume(); if (resumed && resumed.catch) resumed.catch(function () {}); } }
document.addEventListener('touchstart', wakeAudio, { passive: true });
document.addEventListener('click', wakeAudio, { passive: true });
document.getElementById('flip').addEventListener('click', function () { facing = facing === 'user' ? 'environment' : 'user'; startMedia(); });
function setRes(w, h, btn) { width = w; height = h; document.getElementById('res720').setAttribute('aria-pressed', btn === 'res720' ? 'true' : 'false'); document.getElementById('res1080').setAttribute('aria-pressed', btn === 'res1080' ? 'true' : 'false'); startMedia(); }
document.getElementById('res720').addEventListener('click', function () { setRes(1280, 720, 'res720'); });
document.getElementById('res1080').addEventListener('click', function () { setRes(1920, 1080, 'res1080'); });
keepAwake(); updateModeUI(); applyMode(wantCam, wantMic); connectWs(); fetchConfig(); setInterval(fetchConfig, 3000);
})();
</script></body></html>
"##;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ManualClock;
    fn test_jpeg(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbImage::from_pixel(width, height, image::Rgb([200, 40, 90]));
        let mut bytes = Vec::new();
        use image::ImageEncoder;
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .write_image(
                image.as_raw(),
                width,
                height,
                image::ExtendedColorType::Rgb8,
            )
            .expect("encode test jpeg");
        bytes
    }
    fn started_server(tag: &str) -> (Arc<PhoneCameraServer>, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("ezdit-phone-camera-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let server = PhoneCameraServer::start_on_port(&dir, 0).expect("server starts");
        (server, dir)
    }
    #[test]
    fn jpeg_frames_ingest_into_status_and_the_attached_sink() {
        let frame = decode_jpeg_frame(&test_jpeg(16, 12), 1.5).expect("jpeg decodes");
        assert_eq!(
            (frame.kind, frame.width, frame.height, frame.rgba.len()),
            (AssetKind::Webcam, 16, 12, 16 * 12 * 4)
        );
        assert!((frame.timestamp - 1.5).abs() < f64::EPSILON);
        assert!(decode_jpeg_frame(b"not a jpeg", 0.0).is_err());
        let server = PhoneCameraServer::detached("tok".to_owned(), Ipv4Addr::LOCALHOST, 47471);
        let received = Arc::new(Mutex::new(Vec::<(u32, u32, f64)>::new()));
        let sink_received = Arc::clone(&received);
        server.attach(
            Box::new(move |frame| {
                sink_received.lock().expect("sink lock").push((
                    frame.width,
                    frame.height,
                    frame.timestamp,
                ));
            }),
            Arc::new(ManualClock::new(5.0)),
        );
        let frame = server
            .ingest_jpeg_at(&test_jpeg(8, 6), 5.25)
            .expect("ingest");
        assert_eq!((frame.width, frame.height), (8, 6));
        let status = server.status();
        assert!(status.connected);
        assert_eq!(
            (status.width, status.height, status.frames_received),
            (8, 6, 1)
        );
        assert!(status.label().starts_with("Phone connected · 8×6"));
        assert_eq!(
            received.lock().expect("received").as_slice(),
            &[(8, 6, 5.25)]
        );
        server.detach();
        server
            .ingest_jpeg_at(&test_jpeg(8, 6), 5.5)
            .expect("ingest after detach");
        assert_eq!(received.lock().expect("received").len(), 1);
        assert_eq!(server.status().frames_received, 2);
    }
    #[derive(Debug)]
    struct AcceptAnyCert;
    #[allow(deprecated)]
    impl rustls::client::danger::ServerCertVerifier for AcceptAnyCert {
        fn verify_server_cert(
            &self,
            _end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _server_name: &rustls::pki_types::ServerName<'_>,
            _ocsp_response: &[u8],
            _now: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _message: &[u8],
            _cert: &CertificateDer<'_>,
            _dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(
            &self,
            _message: &[u8],
            _cert: &CertificateDer<'_>,
            _dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            rustls::crypto::ring::default_provider()
                .signature_verification_algorithms
                .supported_schemes()
        }
    }
    #[allow(deprecated)]
    fn tls_client(
        ip: Ipv4Addr,
        port: u16,
    ) -> rustls::StreamOwned<rustls::ClientConnection, TcpStream> {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let config = rustls::ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAnyCert))
            .with_no_client_auth();
        let server_name = rustls::pki_types::ServerName::IpAddress(ip.into());
        let conn = rustls::ClientConnection::new(Arc::new(config), server_name).expect("client");
        let tcp = TcpStream::connect((ip, port)).expect("tcp connect");
        rustls::StreamOwned::new(conn, tcp)
    }
    fn read_until_head<S: Read>(stream: &mut S) -> String {
        let mut out = Vec::new();
        let mut buf = [0_u8; 512];
        while !out.windows(4).any(|w| w == b"\r\n\r\n") && out.len() < 64 * 1024 {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(read) => out.extend_from_slice(&buf[..read]),
                Err(_) => break,
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }
    #[test]
    fn live_pairing_page_and_websocket_round_trip() {
        let (server, dir) = started_server("live");
        let url = server.url().expect("url");
        let (ip, port) = url_endpoint(&url).expect("endpoint");
        let token = query_token(url.split('?').nth(1).unwrap_or_default()).expect("token");
        let get = |target: &str| {
            let mut client = tls_client(ip, port);
            write!(
                client,
                "GET {target} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
            )
            .expect("write request");
            client.flush().expect("flush request");
            let head = read_until_head(&mut client);
            let mut body = String::new();
            let _ = client.read_to_string(&mut body);
            format!("{head}{body}")
        };
        assert!(get("/camera?t=nope").starts_with("HTTP/1.1 403"));
        let page = get(&format!("/camera?t={token}"));
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(page.contains("getUserMedia") && page.contains("bufferedAmount"));
        let mut ws = tls_client(ip, port);
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        write!(ws, "GET /ws?t={token} HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").expect("write upgrade");
        ws.flush().expect("flush upgrade");
        let head = read_until_head(&mut ws);
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        assert!(head.contains(&websocket_accept(key)), "{head}");
        let jpeg = test_jpeg(16, 12);
        let mask = [1_u8, 2, 3, 4];
        let mut frame_bytes = vec![0x82_u8];
        if jpeg.len() < 126 {
            frame_bytes.push(0x80 | jpeg.len() as u8);
        } else {
            frame_bytes.push(0x80 | 126);
            frame_bytes.extend_from_slice(&(jpeg.len() as u16).to_be_bytes());
        }
        frame_bytes.extend_from_slice(&mask);
        frame_bytes.extend(jpeg.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        ws.write_all(&frame_bytes).expect("write frame");
        ws.flush().expect("flush frame");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let status = server.status();
            if status.frames_received >= 1 && status.connected {
                assert_eq!((status.width, status.height), (16, 12));
                break;
            }
            assert!(Instant::now() < deadline, "frame never arrived: {status:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
        let stopped_at = Instant::now();
        server.stop();
        assert!(stopped_at.elapsed() < Duration::from_secs(2));
        assert!(!server.status().running);
        drop(ws);
        let _ = std::fs::remove_dir_all(&dir);
    }
    fn audio_packet(sample_rate: u32, channels: u8, samples: &[i16]) -> Vec<u8> {
        let mut packet = Vec::with_capacity(AUDIO_HEADER_BYTES + samples.len() * 2);
        packet.push(AUDIO_TAG);
        packet.extend_from_slice(&sample_rate.to_le_bytes());
        packet.push(channels);
        for sample in samples {
            packet.extend_from_slice(&sample.to_le_bytes());
        }
        packet
    }
    #[test]
    fn audio_packets_classify_convert_and_reject_malformed() {
        let jpeg = test_jpeg(8, 6);
        assert!(matches!(
            classify_phone_packet(&jpeg),
            Some(PhonePacket::VideoJpeg(_))
        ));
        let packet = audio_packet(48_000, 1, &[0, 16_384, -32_768, 32_767]);
        let parsed = parse_audio_packet(&packet).expect("valid packet parses");
        assert_eq!((parsed.sample_rate, parsed.channels), (48_000, 1));
        let mut samples = vec![9.0_f32];
        pcm_i16le_to_f32(parsed.pcm, parsed.channels, &mut samples).expect("converts");
        assert_eq!(samples.len(), 4);
        assert!((samples[0] - 0.0).abs() < 1e-6);
        assert!((samples[1] - 0.5).abs() < 1e-4);
        assert!((samples[2] + 1.0).abs() < 1e-6);
        assert!((samples[3] - 32_767.0 / 32_768.0).abs() < 1e-6);
        assert!((pcm_peak(parsed.pcm) - 1.0).abs() < 1e-6);
        // Stereo interleaving converts sample-for-sample.
        let stereo = audio_packet(44_100, 2, &[1000, -1000, 2000, -2000]);
        let parsed = parse_audio_packet(&stereo).expect("stereo parses");
        let mut samples = Vec::new();
        pcm_i16le_to_f32(parsed.pcm, parsed.channels, &mut samples).expect("converts");
        assert_eq!(samples.len(), 4);
        assert!((samples[1] + samples[2]).abs() > 0.0);
        // Malformed packets never reach the recorder.
        for bad in [
            Vec::new(),
            vec![AUDIO_TAG],
            audio_packet(0, 1, &[1]),
            audio_packet(48_000, 0, &[1]),
            audio_packet(48_000, 1, &[1])[..AUDIO_HEADER_BYTES + 1].to_vec(),
            audio_packet(48_000, 2, &[1, 2, 3]),
            {
                let mut packet = audio_packet(48_000, 1, &[1]);
                packet[0] = 0xA2;
                packet
            },
        ] {
            assert!(parse_audio_packet(&bad).is_none(), "{bad:?}");
            assert!(classify_phone_packet(&bad).is_none(), "{bad:?}");
        }
        let oversized = audio_packet(48_000, 1, &vec![7_i16; MAX_AUDIO_FRAMES_PER_PACKET + 1]);
        assert!(parse_audio_packet(&oversized).is_none());
        let mut scratch = Vec::new();
        assert!(pcm_i16le_to_f32(&[1], 1, &mut scratch).is_none());
        assert!(pcm_i16le_to_f32(&[], 1, &mut scratch).is_none());
    }
    const MIC_TEST_RATE: u32 = 48_000;
    /// Runs `signal` (mono, 48 kHz) through the phone AGC in packet-sized blocks,
    /// returning the processed samples and their peak level.
    fn run_agc(signal: &[i16], agc: &mut PhoneMicAgc) -> (Vec<i16>, f32) {
        let mut processed = Vec::with_capacity(signal.len());
        let mut peak = 0.0_f32;
        for chunk in signal.chunks(480) {
            let packet = audio_packet(MIC_TEST_RATE, 1, chunk);
            let parsed = parse_audio_packet(&packet).expect("packet parses");
            let mut out = vec![0_u8; parsed.pcm.len()];
            let block_peak = agc.process_pcm_i16(
                parsed.pcm,
                parsed.sample_rate,
                parsed.channels,
                Some(&mut out),
            );
            peak = peak.max(block_peak);
            for pair in out.as_chunks::<2>().0 {
                processed.push(i16::from_le_bytes(*pair));
            }
        }
        (processed, peak)
    }
    fn rms_of(samples: &[i16]) -> f32 {
        let sum: f64 = samples
            .iter()
            .map(|sample| {
                let value = f64::from(*sample) / 32_768.0;
                value * value
            })
            .sum();
        (sum / samples.len().max(1) as f64).sqrt() as f32
    }
    fn peak_of(samples: &[i16]) -> f32 {
        samples
            .iter()
            .map(|sample| (f32::from(*sample) / 32_768.0).abs())
            .fold(0.0_f32, f32::max)
    }
    /// Quiet speech-like signal (syllabic tone bursts) at RMS ~0.005 / peak ~0.0165.
    fn quiet_speech_signal(seconds: f32) -> Vec<i16> {
        let total = (MIC_TEST_RATE as f32 * seconds) as usize;
        let mut signal = Vec::with_capacity(total);
        for index in 0..total {
            let phase = index % 1_000;
            let value = if phase < 180 {
                let t = index as f32 * 2.0 * std::f32::consts::PI * 220.0 / MIC_TEST_RATE as f32;
                0.0165_f32 * t.sin()
            } else {
                let t = index as f32 * 2.0 * std::f32::consts::PI * 83.0 / MIC_TEST_RATE as f32;
                0.002_f32 * t.sin()
            };
            signal.push((value * 32_768.0).round() as i16);
        }
        signal
    }
    #[test]
    fn agc_boosts_quiet_iphone_speech_to_broadcast_level() {
        let input = quiet_speech_signal(1.5);
        let input_rms = rms_of(&input);
        let input_peak = peak_of(&input);
        assert!(
            (0.0045..=0.0058).contains(&input_rms),
            "test input rms {input_rms}"
        );
        assert!(
            (0.014..=0.018).contains(&input_peak),
            "test input peak {input_peak}"
        );
        let mut agc = PhoneMicAgc::default();
        let (processed, peak) = run_agc(&input, &mut agc);
        // Measure the steady-state output after the smooth gain ramp settles.
        let steady = &processed[processed.len() / 2..];
        let output_rms = rms_of(steady);
        let output_peak = peak_of(steady);
        assert!(
            output_rms >= 0.08,
            "quiet speech should reach >= 0.08 rms, got {output_rms}"
        );
        assert!(
            (0.25..=0.98).contains(&output_peak),
            "quiet speech peak should sit in 0.25..0.98, got {output_peak}"
        );
        assert!(peak <= 1.0);
        assert!(
            processed
                .iter()
                .all(|sample| *sample != i16::MIN && *sample != i16::MAX),
            "no clipping allowed"
        );
        assert!(
            agc.current_gain > 12.0,
            "quiet capture should use substantial makeup gain, got {}",
            agc.current_gain
        );
    }
    #[test]
    fn agc_gate_keeps_dead_air_and_room_hiss_quiet() {
        let mut agc = PhoneMicAgc::default();
        let hiss: Vec<i16> = (0..MIC_TEST_RATE as usize / 2)
            .map(|index| {
                let t = index as f32 * 2.0 * std::f32::consts::PI * 317.0 / MIC_TEST_RATE as f32;
                (0.0002_f32 * t.sin() * 32_768.0).round() as i16
            })
            .collect();
        assert!(rms_of(&hiss) < 0.0005);
        let (processed, peak) = run_agc(&hiss, &mut agc);
        assert!(
            agc.current_gain <= 1.0001,
            "silence must not ramp gain up: {}",
            agc.current_gain
        );
        assert!(
            rms_of(&processed) < 0.0005 && peak < 0.001,
            "hiss was amplified: rms {} peak {peak}",
            rms_of(&processed)
        );
        let silence = vec![0_i16; 4_800];
        let (processed, peak) = run_agc(&silence, &mut agc);
        assert!(peak == 0.0 && processed.iter().all(|sample| *sample == 0));
        assert!(agc.current_gain <= 1.0001);
        // Even after speech boosted the gain, a sudden silence never ramps it higher.
        let speech = quiet_speech_signal(0.8);
        let mut boosted = PhoneMicAgc::default();
        let _ = run_agc(&speech, &mut boosted);
        let gain_before = boosted.current_gain;
        assert!(gain_before > 10.0);
        let (quiet, quiet_peak) = run_agc(&hiss, &mut boosted);
        assert!(
            boosted.current_gain <= gain_before + 1e-6,
            "gain climbed during silence: {gain_before} -> {}",
            boosted.current_gain
        );
        assert!(
            quiet_peak < 0.01 && rms_of(&quiet) < 0.005,
            "hiss after speech became loud: rms {} peak {quiet_peak}",
            rms_of(&quiet)
        );
    }
    #[test]
    fn agc_keeps_loud_speech_near_unity_and_never_clips_shouts() {
        let mut agc = PhoneMicAgc::default();
        let mut loud = Vec::with_capacity(MIC_TEST_RATE as usize);
        for index in 0..MIC_TEST_RATE as usize {
            let t = index as f32 * 2.0 * std::f32::consts::PI * 180.0 / MIC_TEST_RATE as f32;
            // rms ~0.25, peak ~0.354
            loud.push((0.354_f32 * t.sin() * 32_768.0).round() as i16);
        }
        let (processed, peak) = run_agc(&loud, &mut agc);
        assert!(
            (0.95..=1.05).contains(&agc.current_gain),
            "loud speech should stay near 1x, got {}",
            agc.current_gain
        );
        assert!((rms_of(&processed) - 0.25).abs() < 0.01);
        assert!(peak <= MIC_CEILING + 1e-4, "loud peak {peak}");
        assert!(processed.iter().all(|sample| {
            let value = f32::from(*sample) / 32_768.0;
            (-0.98..=0.98).contains(&value)
        }));
        // A sudden shout after the AGC has boosted quiet speech is caught by the
        // fast envelope attack and soft limiter, never exceeding the ceiling.
        let mut boosted = PhoneMicAgc::default();
        let _ = run_agc(&quiet_speech_signal(0.8), &mut boosted);
        assert!(boosted.current_gain > 10.0);
        let shout: Vec<i16> = (0..4_800)
            .map(|index| {
                let t = index as f32 * 2.0 * std::f32::consts::PI * 440.0 / MIC_TEST_RATE as f32;
                (0.9_f32 * t.sin() * 32_768.0).round() as i16
            })
            .collect();
        let (shout_out, shout_peak) = run_agc(&shout, &mut boosted);
        assert!(shout_peak <= MIC_CEILING + 1e-4, "shout peak {shout_peak}");
        assert!(shout_out.iter().all(|sample| {
            let value = f32::from(*sample) / 32_768.0;
            (-0.98..=0.98).contains(&value)
        }));
        assert!(
            boosted.current_gain < 1.1,
            "attack should bring gain back near unity, got {}",
            boosted.current_gain
        );
    }
    #[test]
    fn soft_limiter_is_continuous_and_bounded() {
        assert!((soft_limit_sample(0.5) - 0.5).abs() < 1e-6);
        let at_knee = soft_limit_sample(MIC_SOFT_KNEE + 1e-4);
        assert!((at_knee - MIC_SOFT_KNEE).abs() < 2e-4);
        for value in [0.8, 1.0, 4.0, 16.0, -4.0, -16.0] {
            let limited = soft_limit_sample(value);
            assert!(limited.abs() <= MIC_CEILING + 1e-6, "{value} -> {limited}");
            assert!(limited.abs() >= MIC_SOFT_KNEE);
        }
    }
    #[test]
    fn pairing_page_enables_ios_voice_processing() {
        // Enabling echo cancellation activates iOS Safari's VoiceProcessingIO
        // AudioUnit, which is required for hardware AGC + noise suppression.
        assert!(PAGE_HTML.contains(
            "audioStrict = { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1, sampleRate: 48000 }"
        ));
        assert!(!PAGE_HTML.contains("echoCancellation: false"));
        // The AudioWorklet and ScriptProcessor both read channel 0 with unity gain.
        assert!(PAGE_HTML.contains("i[0]&&i[0][0]"));
        assert!(PAGE_HTML.contains("e.inputBuffer.getChannelData(0)"));
    }
    #[test]
    fn phone_session_modes_from_picker_ids() {
        assert_eq!(
            PhoneSessionMode::from_ids(Some(&format!(" {PHONE_CAMERA_DEVICE_ID} ")), None),
            PhoneSessionMode::CAM_ONLY
        );
        assert_eq!(
            PhoneSessionMode::from_ids(None, Some(PHONE_MIC_DEVICE_ID)),
            PhoneSessionMode::MIC_ONLY
        );
        assert_eq!(
            PhoneSessionMode::from_ids(Some(PHONE_CAMERA_DEVICE_ID), Some(PHONE_MIC_DEVICE_ID)),
            PhoneSessionMode::CAM_AND_MIC
        );
        let off = PhoneSessionMode::from_ids(Some("0"), Some("default"));
        assert!(!off.any());
        assert!(PhoneSessionMode::CAM_AND_MIC.any());
        assert_eq!(PhoneSessionMode::CAM_ONLY.label(), "Phone camera");
        assert_eq!(PhoneSessionMode::MIC_ONLY.label(), "Phone microphone");
        assert_eq!(
            PhoneSessionMode::CAM_AND_MIC.label(),
            "Phone camera + microphone"
        );
        assert!(is_phone_id(Some(PHONE_CAMERA_DEVICE_ID)));
        assert!(is_phone_id(Some(PHONE_MIC_DEVICE_ID)));
        assert!(is_phone_mic_id(Some(PHONE_MIC_DEVICE_ID)));
        assert!(!is_phone_mic_id(Some(PHONE_CAMERA_DEVICE_ID)));
        assert!(!is_phone_id(None));
    }
    #[test]
    fn audio_packets_ingest_into_status_and_the_relay_sink() {
        let server = PhoneCameraServer::detached("tok".to_owned(), Ipv4Addr::LOCALHOST, 47471);
        server.set_mode(PhoneSessionMode::MIC_ONLY);
        assert!(server.url().expect("url").contains("cam=0&mic=1"));
        let (tx, rx) = std::sync::mpsc::channel::<CapturedAudio>();
        server.attach_audio(Box::new(move |chunk| {
            let _ = tx.send(chunk);
        }));
        let packet = audio_packet(48_000, 1, &[0, 16_384, -16_384, 8_192]);
        assert!(server.ingest_audio_packet_at(&packet, 2.5));
        assert!(!server.ingest_audio_packet_at(b"not audio", 2.6));
        let chunk = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("relay delivers the packet");
        assert_eq!((chunk.sample_rate, chunk.channels), (48_000, 1));
        assert!((chunk.timestamp - 2.5).abs() < f64::EPSILON);
        assert_eq!(chunk.samples.len(), 4);
        // Already-loud input bypasses the AGC at unity gain.
        assert!((chunk.samples[1] - 0.5).abs() < 1e-4);
        let status = server.status();
        assert!(status.connected && status.mic_connected);
        assert_eq!(
            (
                status.audio_packets_received,
                status.audio_sample_rate,
                status.audio_channels
            ),
            (1, 48_000, 1)
        );
        assert!((status.mic_level - 0.5).abs() < 1e-4, "{status:?}");
        assert!(
            status
                .label()
                .starts_with("Phone mic connected · mic 48000 Hz")
        );
        server.detach_audio();
        assert!(!server.status().mic_connected);
    }
    #[test]
    fn live_phone_microphone_round_trip() {
        let (server, dir) = started_server("live-mic");
        server.set_mode(PhoneSessionMode::CAM_AND_MIC);
        let url = server.url().expect("url");
        assert!(url.contains("cam=1&mic=1"), "{url}");
        let (ip, port) = url_endpoint(&url).expect("endpoint");
        let token = query_token(url.split('?').nth(1).unwrap_or_default()).expect("token");
        let mut client = tls_client(ip, port);
        write!(
            client,
            "GET /config?t={token} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
        )
        .expect("write config");
        client.flush().expect("flush config");
        let config = read_until_head(&mut client).to_lowercase();
        assert!(config.starts_with("http/1.1 200"), "{config}");
        let mut page_client = tls_client(ip, port);
        write!(
            page_client,
            "GET /camera?t={token} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
        )
        .expect("write page");
        page_client.flush().expect("flush page");
        let head = read_until_head(&mut page_client);
        let mut body = String::new();
        let _ = page_client.read_to_string(&mut body);
        let page = format!("{head}{body}");
        assert!(
            page.contains("getUserMedia")
                && page.contains("AudioWorklet")
                && page.contains("48000")
                && page.contains("micfill"),
            "page offers camera and microphone streaming"
        );
        let mut ws = tls_client(ip, port);
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        write!(ws, "GET /ws?t={token} HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").expect("write upgrade");
        ws.flush().expect("flush upgrade");
        let head = read_until_head(&mut ws);
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        let packet = audio_packet(48_000, 1, &[1000, -2000, 3000, -4000, 5000, -6000]);
        let mask = [5_u8, 6, 7, 8];
        let mut frame_bytes = vec![0x82_u8, 0x80 | packet.len() as u8];
        frame_bytes.extend_from_slice(&mask);
        frame_bytes.extend(packet.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        ws.write_all(&frame_bytes).expect("write audio frame");
        ws.flush().expect("flush audio frame");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let status = server.status();
            if status.audio_packets_received >= 1 && status.mic_connected {
                assert_eq!(status.audio_sample_rate, 48_000);
                assert!(
                    status.label().contains("mic 48000 Hz"),
                    "{}",
                    status.label()
                );
                break;
            }
            assert!(Instant::now() < deadline, "audio never arrived: {status:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
        server.stop();
        drop(ws);
        drop(client);
        drop(page_client);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn audio_relay_smooths_jitter_and_resyncs_after_a_real_gap() {
        let server = PhoneCameraServer::detached("tok".to_owned(), Ipv4Addr::LOCALHOST, 47471);
        let (tx, rx) = std::sync::mpsc::channel::<CapturedAudio>();
        server.attach_audio(Box::new(move |chunk| {
            let _ = tx.send(chunk);
        }));
        let samples = vec![1000_i16; 480];
        let packet = audio_packet(48_000, 1, &samples);
        for timestamp in [5.0, 5.05, 5.2, 7.0, 7.005] {
            assert!(server.ingest_audio_packet_at(&packet, timestamp));
        }
        let mut emitted = Vec::new();
        for _ in 0..5 {
            let chunk = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("relay delivers queued packets in order");
            emitted.push(chunk.timestamp);
        }
        for (actual, expected) in emitted.iter().zip([5.0, 5.01, 5.02, 7.0, 7.01]) {
            assert!(
                (actual - expected).abs() < 1e-9,
                "emitted {actual}, expected {expected} in {emitted:?}"
            );
        }
    }
    #[test]
    fn audio_relay_preserves_44100hz_mono_and_stereo_formats() {
        let server = PhoneCameraServer::detached("tok".to_owned(), Ipv4Addr::LOCALHOST, 47471);
        let (tx, rx) = std::sync::mpsc::channel::<CapturedAudio>();
        server.attach_audio(Box::new(move |chunk| {
            let _ = tx.send(chunk);
        }));
        let mono = audio_packet(44_100, 1, &[0_i16; 441]);
        let stereo = audio_packet(44_100, 2, &[0_i16; 441 * 2]);
        assert!(server.ingest_audio_packet_at(&mono, 1.0));
        assert!(server.ingest_audio_packet_at(&stereo, 1.5));
        let first = rx.recv_timeout(Duration::from_secs(5)).expect("mono");
        let second = rx.recv_timeout(Duration::from_secs(5)).expect("stereo");
        assert_eq!((first.sample_rate, first.channels), (44_100, 1));
        assert_eq!(first.samples.len(), 441);
        assert_eq!((second.sample_rate, second.channels), (44_100, 2));
        assert_eq!(second.samples.len(), 441 * 2);
        assert!((first.timestamp - 1.0).abs() < f64::EPSILON);
        assert!((second.timestamp - 1.5).abs() < f64::EPSILON);
    }
    #[test]
    fn audio_packets_before_attach_are_not_replayed_into_the_take() {
        let server = PhoneCameraServer::detached("tok".to_owned(), Ipv4Addr::LOCALHOST, 47471);
        let packet = audio_packet(48_000, 1, &[0, 16_384, -16_384, 8_192]);
        assert!(server.ingest_audio_packet_at(&packet, 1.0));
        assert!(server.ingest_audio_packet_at(&packet, 1.1));
        let (tx, rx) = std::sync::mpsc::channel::<CapturedAudio>();
        server.attach_audio(Box::new(move |chunk| {
            let _ = tx.send(chunk);
        }));
        assert!(
            rx.recv_timeout(Duration::from_millis(120)).is_err(),
            "pre-take packets must not be replayed after attach"
        );
        assert!(server.ingest_audio_packet_at(&packet, 2.0));
        let chunk = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("live packet");
        assert!((chunk.timestamp - 2.0).abs() < f64::EPSILON);
    }
    #[test]
    fn detach_drains_audio_while_the_take_clock_is_still_attached() {
        let server = PhoneCameraServer::detached("tok".to_owned(), Ipv4Addr::LOCALHOST, 47471);
        server.attach(
            Box::new(|_| {}),
            Arc::new(ManualClock::new(5.0)) as Arc<dyn Clock>,
        );
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let first = Arc::new(AtomicBool::new(true));
        let seen = Arc::new(Mutex::new(Vec::<bool>::new()));
        let seen_sink = Arc::clone(&seen);
        let server_sink = Arc::clone(&server);
        server.attach_audio(Box::new(move |_| {
            if let Ok(shared) = server_sink.shared.lock() {
                seen_sink
                    .lock()
                    .expect("seen lock")
                    .push(shared.clock.is_some());
            }
            if first.swap(false, Ordering::SeqCst) {
                let _ = started_tx.send(());
                let _ = release_rx.recv_timeout(Duration::from_secs(5));
            }
        }));
        let packet = audio_packet(48_000, 1, &[100_i16; 480]);
        assert!(server.ingest_audio_packet_at(&packet, 1.0));
        started_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("relay reaches the sink");
        assert!(server.ingest_audio_packet_at(&packet, 1.01));
        let detach_server = Arc::clone(&server);
        let handle = std::thread::spawn(move || detach_server.detach());
        std::thread::sleep(Duration::from_millis(50));
        let _ = release_tx.send(());
        handle.join().expect("detach thread");
        let seen = seen.lock().expect("seen lock");
        assert_eq!(seen.len(), 2, "both queued packets drained during detach");
        assert!(
            seen.iter().all(|present| *present),
            "clock was cleared before draining: {seen:?}"
        );
    }
    #[test]
    fn high_fps_video_and_audio_interleave_without_drops() {
        let server = PhoneCameraServer::detached("tok".to_owned(), Ipv4Addr::LOCALHOST, 47471);
        let frames = Arc::new(Mutex::new(Vec::<f64>::new()));
        let frames_sink = Arc::clone(&frames);
        server.attach(
            Box::new(move |frame| {
                frames_sink
                    .lock()
                    .expect("frames lock")
                    .push(frame.timestamp);
            }),
            Arc::new(ManualClock::new(10.0)) as Arc<dyn Clock>,
        );
        let (tx, rx) = std::sync::mpsc::channel::<CapturedAudio>();
        server.attach_audio(Box::new(move |chunk| {
            let _ = tx.send(chunk);
        }));
        let jpeg = test_jpeg(8, 6);
        let packet = audio_packet(48_000, 1, &vec![1000_i16; 800]);
        for index in 0..60 {
            let timestamp = 10.0 + f64::from(index) / 60.0;
            server.ingest_jpeg_at(&jpeg, timestamp).expect("jpeg frame");
            assert!(server.ingest_audio_packet_at(&packet, timestamp));
            let chunk = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("audio packet stays in order without drops");
            let expected = 10.0 + f64::from(index) / 60.0;
            assert!(
                (chunk.timestamp - expected).abs() < 1e-9,
                "audio {index}: {} vs {expected}",
                chunk.timestamp
            );
            assert_eq!(chunk.samples.len(), 800);
        }
        let received = frames.lock().expect("frames lock");
        assert_eq!(received.len(), 60);
        assert!((received[59] - (10.0 + 59.0 / 60.0)).abs() < 1e-9);
        let status = server.status();
        assert_eq!(
            (status.frames_received, status.audio_packets_received),
            (60, 60)
        );
    }
    #[test]
    fn pairing_page_requests_high_fps_and_guards_audio_startup() {
        assert!(PAGE_HTML.contains("getUserMedia"));
        assert!(PAGE_HTML.contains("bufferedAmount"));
        assert!(PAGE_HTML.contains("AudioWorklet"));
        assert!(PAGE_HTML.contains("48000"));
        assert!(PAGE_HTML.contains("micfill"));
        assert!(PAGE_HTML.contains("frameRate: { ideal: 60 }"));
        assert!(PAGE_HTML.contains("AUDIO_BUFFER_LIMIT"));
        assert!(PAGE_HTML.contains("mediaStarting"));
        assert!(PAGE_HTML.contains("workletSeq"));
        assert!(PAGE_HTML.contains("URL.revokeObjectURL"));
        assert!(!PAGE_HTML.contains("await audioCtx.resume"));
    }
}
