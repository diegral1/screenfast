//! Preview playback: chunked decode-ahead feeding the realtime mixer on a control thread.
use crate::clock::{AudioClock, sync_transport_smooth};
use crate::device::{self, OutputDevice, OutputFormat};
use crate::mixer::{MAX_BUFFER_SLOTS, MasterGain, Mixer, MixerCommand, MixerSegment, segment_id};
use crate::plan::schedule::{
    audio_audibility_key, audio_gain_key, audio_structure_key, plan_audio_segment,
    plan_audio_window,
};
use crate::plan::{cmp_f64, finite};
use crate::{AudioBuffer, AudioError, AudioSource};
use crossbeam_channel::RecvTimeoutError;
use ezdit_core::Transport;
use ezdit_model::Project;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tracing::{debug, warn};
pub(crate) const DEFAULT_CHUNK_SECONDS: f64 = 10.0;
pub(crate) const DEFAULT_PRELOAD_SECONDS: f64 = 2.5;
const WORKER_TICK: Duration = Duration::from_millis(20);
const MAX_CHUNKS_PER_WAKE: usize = 3;
const COMMAND_CAPACITY: usize = 256;
const RETIRE_CAPACITY: usize = 64;
const COMMAND_PUSH_BUDGET: Duration = Duration::from_millis(250);
/// Tuning for [`PlaybackEngine`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaybackOptions {
    /// Seconds of audio decoded per chunk.
    pub chunk_seconds: f64,
    /// How far ahead of the playhead decoding starts.
    pub preload_seconds: f64,
    /// Initial master gain.
    pub master_gain: f64,
}
impl Default for PlaybackOptions {
    fn default() -> Self {
        Self {
            chunk_seconds: DEFAULT_CHUNK_SECONDS,
            preload_seconds: DEFAULT_PRELOAD_SECONDS,
            master_gain: 1.0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DecodeAhead {
    chunk_seconds: f64,
    preload_seconds: f64,
    next_chunk: f64,
}
impl DecodeAhead {
    pub(crate) fn new(chunk_seconds: f64, preload_seconds: f64) -> Self {
        let positive = |value: f64, fallback: f64| {
            let value = finite(value, 0.0);
            if value > 0.0 { value } else { fallback }
        };
        Self {
            chunk_seconds: positive(chunk_seconds, DEFAULT_CHUNK_SECONDS),
            preload_seconds: positive(preload_seconds, DEFAULT_PRELOAD_SECONDS),
            next_chunk: 0.0,
        }
    }
    pub(crate) fn reset(&mut self, time: f64) {
        self.next_chunk = finite(time, 0.0).max(0.0);
    }
    pub(crate) fn due(&mut self, now: f64) -> Option<f64> {
        if !now.is_finite() || self.next_chunk > now + self.preload_seconds {
            return None;
        }
        let start = self.next_chunk;
        self.next_chunk += self.chunk_seconds;
        Some(start)
    }
    pub(crate) fn chunk_seconds(&self) -> f64 {
        self.chunk_seconds
    }
}
enum Control {
    Project(Arc<Project>),
    Play,
    Pause,
    Seek(f64),
    AttachTransport(Transport),
    Stop,
}
/// Preview audio playback backed by a cpal stream; dropping it stops and joins the worker.
pub struct PlaybackEngine {
    format: OutputFormat,
    clock: AudioClock,
    control: Option<crossbeam_channel::Sender<Control>>,
    worker: Option<JoinHandle<()>>,
    device: Option<OutputDevice>,
}
impl std::fmt::Debug for PlaybackEngine {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PlaybackEngine")
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}
impl PlaybackEngine {
    /// Opens the default output device and starts the control thread.
    pub fn new(source: Arc<dyn AudioSource>, options: PlaybackOptions) -> Result<Self, AudioError> {
        let (device, supported) = device::default_output()?;
        let format = OutputFormat {
            sample_rate: supported.sample_rate(),
            channels: supported.channels(),
        };
        let (commands, command_rx) = rtrb::RingBuffer::new(COMMAND_CAPACITY);
        let (retired_tx, retired_rx) = rtrb::RingBuffer::new(RETIRE_CAPACITY);
        let clock = AudioClock::new(format.sample_rate);
        let master = MasterGain::new(options.master_gain);
        let (rate, channels) = (format.sample_rate, format.channels);
        let mixer = Mixer::new(
            command_rx,
            retired_tx,
            clock.clone(),
            master.clone(),
            rate,
            channels,
        );
        let output = {
            let mut mixer = mixer;
            Some(device::open_stream(&device, supported, move |block| {
                mixer.process(block)
            })?)
        };
        let (control_tx, control_rx) = crossbeam_channel::unbounded();
        let worker = Worker {
            source: Arc::clone(&source),
            clock: clock.clone(),
            commands,
            retired: retired_rx,
            control: control_rx,
            ahead: DecodeAhead::new(options.chunk_seconds, options.preload_seconds),
            project: None,
            transport: None,
            structure_key: String::new(),
            audibility_key: String::new(),
            gain_key: String::new(),
            active: Vec::new(),
            slot_end: [0.0; MAX_BUFFER_SLOTS],
            buffer_slots: std::collections::HashMap::new(),
        };
        let handle = thread::Builder::new()
            .name("ezdit-audio-playback".to_owned())
            .spawn(move || worker.run())
            .map_err(|error| AudioError::Start {
                message: format!("the audio worker thread could not start: {error}"),
            })?;
        Ok(Self {
            format,
            clock,
            control: Some(control_tx),
            worker: Some(handle),
            device: output,
        })
    }
    /// Returns a handle to the audio clock.
    pub fn clock(&self) -> &AudioClock {
        &self.clock
    }
    /// Sends a new document to the playback worker (cheap; planning happens off-thread).
    pub fn set_project(&self, project: Arc<Project>) {
        self.send(Control::Project(project));
    }
    /// Starts playback at the current clock position, or the transport's time when attached.
    pub fn play(&self) {
        self.send(Control::Play);
    }
    /// Pauses playback, keeping the current position.
    pub fn pause(&self) {
        self.send(Control::Pause);
    }
    /// Seeks to a timeline time while playing or paused.
    pub fn seek(&self, time: f64) {
        self.send(Control::Seek(time));
    }
    /// Makes the engine follow a transport's play/pause state and correct its drift.
    pub fn attach_transport(&self, transport: Transport) {
        self.send(Control::AttachTransport(transport));
    }
    fn send(&self, command: Control) {
        if let Some(control) = &self.control
            && control.send(command).is_err()
        {
            debug!("audio worker is not running; control command dropped");
        }
    }
}
impl Drop for PlaybackEngine {
    fn drop(&mut self) {
        if let Some(control) = self.control.take() {
            let _ = control.send(Control::Stop);
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        self.clock.stop();
        self.device.take();
    }
}
struct ActiveClip {
    segment_id: u64,
    clip_id: ezdit_core::ClipId,
    slot: u16,
    end: f64,
}
struct Worker {
    source: Arc<dyn AudioSource>,
    clock: AudioClock,
    commands: rtrb::Producer<MixerCommand>,
    retired: rtrb::Consumer<AudioBuffer>,
    control: crossbeam_channel::Receiver<Control>,
    ahead: DecodeAhead,
    project: Option<Arc<Project>>,
    transport: Option<Transport>,
    structure_key: String,
    audibility_key: String,
    gain_key: String,
    active: Vec<ActiveClip>,
    slot_end: [f64; MAX_BUFFER_SLOTS],
    buffer_slots: std::collections::HashMap<(String, i64, i64), u16>,
}
impl Worker {
    fn run(mut self) {
        loop {
            self.tick();
            match self.control.recv_timeout(WORKER_TICK) {
                Ok(Control::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(command) => self.handle(command),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        self.clock.stop();
        debug!("audio playback worker stopped");
    }
    fn handle(&mut self, command: Control) {
        match command {
            Control::Project(project) => self.set_project(project),
            Control::Play => {
                let time = self
                    .transport
                    .as_ref()
                    .map_or_else(|| self.clock.time(), Transport::time);
                self.begin(time);
            }
            Control::Pause => self.halt(),
            Control::Seek(time) => {
                if self.clock.is_running() {
                    self.begin(time);
                } else {
                    self.clock.locate(time);
                    self.push_command(MixerCommand::Reset);
                    self.clear_state();
                    self.ahead.reset(time);
                }
            }
            Control::AttachTransport(transport) => {
                if transport.is_playing() {
                    self.begin(transport.time());
                }
                self.transport = Some(transport);
            }
            Control::Stop => {}
        }
    }
    fn clear_state(&mut self) {
        self.active.clear();
        self.slot_end = [0.0; MAX_BUFFER_SLOTS];
        self.buffer_slots.clear();
    }
    fn set_project(&mut self, project: Arc<Project>) {
        let structure = audio_structure_key(&project);
        let audibility = audio_audibility_key(&project);
        let gain = audio_gain_key(&project);
        let (structure_changed, audibility_changed, gain_changed) = (
            structure != self.structure_key,
            audibility != self.audibility_key,
            gain != self.gain_key,
        );
        self.project = Some(project);
        self.structure_key = structure;
        self.audibility_key = audibility;
        self.gain_key = gain;
        if !self.clock.is_running() {
            return;
        }
        if structure_changed || audibility_changed {
            self.begin(self.clock.time());
        } else if gain_changed {
            self.refresh_gains();
        }
    }
    fn begin(&mut self, time: f64) {
        if self.project.is_none() {
            return;
        }
        self.push_command(MixerCommand::Reset);
        self.clear_state();
        self.ahead.reset(time);
        self.clock.start(time);
        self.decode_due();
    }
    fn halt(&mut self) {
        self.clock.stop();
        self.push_command(MixerCommand::Reset);
        self.clear_state();
    }
    fn push_command(&mut self, command: MixerCommand) -> bool {
        let mut command = command;
        let deadline = Instant::now() + COMMAND_PUSH_BUDGET;
        loop {
            match self.commands.push(command) {
                Ok(()) => return true,
                Err(rtrb::PushError::Full(returned)) => {
                    command = returned;
                    if Instant::now() >= deadline {
                        warn!("mixer command ring stayed full; audio command dropped");
                        return false;
                    }
                    std::thread::yield_now();
                }
            }
        }
    }
    fn tick(&mut self) {
        while let Ok(buffer) = self.retired.pop() {
            drop(buffer); // on the control thread, never in the audio callback
        }
        if let Some(transport) = self.transport.clone() {
            if transport.is_playing() && !self.clock.is_running() {
                self.begin(transport.time());
            } else if !transport.is_playing() && self.clock.is_running() {
                self.halt();
            }
        }
        if !self.clock.is_running() {
            return;
        }
        let now = self.clock.time();
        let duration = self
            .transport
            .as_ref()
            .map(Transport::duration)
            .or_else(|| self.project.as_ref().map(|project| project.duration()));
        if duration.is_some_and(|duration| now >= duration) {
            self.halt();
            if let Some(transport) = &self.transport
                && transport.is_playing()
            {
                transport.pause();
            }
            return;
        }
        self.decode_due();
        let _ = self.commands.push(MixerCommand::RetireBefore(now));
        if let Some(transport) = &self.transport {
            sync_transport_smooth(&self.clock, transport);
        }
    }
    fn decode_due(&mut self) {
        let now = self.clock.time();
        for _ in 0..MAX_CHUNKS_PER_WAKE {
            let Some(start) = self.ahead.due(now) else {
                break;
            };
            self.decode_chunk(start);
        }
    }
    fn decode_chunk(&mut self, start: f64) {
        let Some(project) = self.project.clone() else {
            return;
        };
        if start < 0.0 {
            return;
        }
        // Retire against the playhead, never the preloaded chunk (that would cut the prior tail).
        let now = self.clock.time();
        self.active.retain(|active| active.end > now);
        self.push_command(MixerCommand::RetireBefore(now));
        let plan = plan_audio_window(&project, start, self.ahead.chunk_seconds());
        for planned in &plan.clips {
            let (asset, source_start, source_end, end) = (
                &planned.asset_id,
                planned.source_start,
                planned.source_end,
                planned.end,
            );
            let key = decode_key(asset.as_str(), source_start, source_end);
            let cached = self
                .buffer_slots
                .get(&key)
                .copied()
                .filter(|slot| self.slot_end[usize::from(*slot)] > now);
            let slot = if let Some(slot) = cached {
                let i = usize::from(slot);
                self.slot_end[i] = self.slot_end[i].max(end);
                slot
            } else {
                let slot = self.allocate_slot(now, end);
                let buffer = match self.source.decode(asset, source_start, source_end) {
                    Ok(buffer) if !buffer.samples.is_empty() => buffer,
                    Ok(_) => continue,
                    Err(error) => {
                        warn!(clip = %planned.clip_name, %error, "decode failed; clip silent");
                        continue;
                    }
                };
                let loaded = crate::mixer::LoadedBuffer {
                    slot,
                    start: source_start,
                    buffer,
                };
                if !self.push_command(MixerCommand::LoadBuffer(loaded)) {
                    warn!(clip = %planned.clip_name, "decoded audio dropped: mixer ring full");
                    continue;
                }
                self.buffer_slots.insert(key, slot);
                slot
            };
            let id = chunk_segment_id(&planned.clip_id, start);
            let segment = MixerSegment::from_planned_with_id(planned, slot, id);
            if !self.push_command(MixerCommand::AddSegment(segment)) {
                warn!(clip = %planned.clip_name, "segment dropped: mixer ring full");
                continue;
            }
            let clip_id = planned.clip_id.clone();
            self.active.push(ActiveClip {
                segment_id: id,
                clip_id,
                slot,
                end,
            });
        }
    }
    fn allocate_slot(&mut self, now: f64, end: f64) -> u16 {
        let free = self.slot_end.iter().position(|slot_end| *slot_end <= now);
        let index = free.unwrap_or_else(|| {
            (1..MAX_BUFFER_SLOTS)
                .min_by(|a, b| cmp_f64(self.slot_end[*a], self.slot_end[*b]))
                .unwrap_or(0)
        });
        self.buffer_slots
            .retain(|_, cached| *cached != index as u16);
        self.slot_end[index] = end.max(self.slot_end[index]);
        index as u16
    }
    fn refresh_gains(&mut self) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let now = self.clock.time();
        self.active.retain(|active| active.end > now);
        let from = now.max(0.0);
        let updates: Vec<MixerSegment> = self
            .active
            .iter()
            .filter(|active| from < active.end - 1e-3)
            .filter_map(|active| {
                plan_audio_segment(&project, &active.clip_id, from, active.end).map(|planned| {
                    MixerSegment::from_planned_with_id(&planned, active.slot, active.segment_id)
                })
            })
            .collect();
        for segment in updates {
            self.push_command(MixerCommand::AddSegment(segment));
        }
    }
}
fn decode_key(asset: &str, source_start: f64, source_end: f64) -> (String, i64, i64) {
    (
        asset.to_owned(),
        (source_start * 1_000_000.0).round() as i64,
        (source_end * 1_000_000.0).round() as i64,
    )
}
fn chunk_segment_id(clip_id: &ezdit_core::ClipId, chunk_start: f64) -> u64 {
    segment_id(clip_id)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .rotate_left(17)
        ^ finite(chunk_start, 0.0).to_bits()
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{placed, project, track};
    use ezdit_core::AssetId;
    use ezdit_model::{ClipKind, Project, TrackKind};
    struct ConstantSource;
    impl AudioSource for ConstantSource {
        fn decode(&self, asset: &AssetId, start: f64, end: f64) -> Result<AudioBuffer, AudioError> {
            let value = match asset.as_str() {
                "mic" => 0.5,
                "system" => 0.25,
                "sfx-click" => 0.9,
                "sfx-typing" => 0.4,
                _ => 0.0,
            };
            let frames = ((end - start) * 8_000.0).round().max(0.0) as usize;
            Ok(AudioBuffer {
                sample_rate: 8_000,
                channels: 1,
                samples: vec![value; frames],
            })
        }
    }
    fn headless_worker(project: Project, capacity: usize) -> (AudioClock, Mixer, Worker) {
        let (commands, command_rx) = rtrb::RingBuffer::new(capacity);
        let (retired, retired_rx) = rtrb::RingBuffer::new(64);
        let clock = AudioClock::new(8_000);
        let mixer = Mixer::new(
            command_rx,
            retired,
            clock.clone(),
            MasterGain::new(1.0),
            8_000,
            1,
        );
        let (_tx, control_rx) = crossbeam_channel::unbounded();
        let worker = Worker {
            source: Arc::new(ConstantSource),
            clock: clock.clone(),
            commands,
            retired: retired_rx,
            control: control_rx,
            ahead: DecodeAhead::new(DEFAULT_CHUNK_SECONDS, DEFAULT_PRELOAD_SECONDS),
            project: Some(Arc::new(project)),
            transport: None,
            structure_key: String::new(),
            audibility_key: String::new(),
            gain_key: String::new(),
            active: Vec::new(),
            slot_end: [0.0; MAX_BUFFER_SLOTS],
            buffer_slots: std::collections::HashMap::new(),
        };
        (clock, mixer, worker)
    }
    fn clicks() -> Vec<f64> {
        (0..40).map(|i| 0.5 + i as f64 * 0.85).collect()
    }
    fn pl(id: &str, start: f64, dur: f64, asset: &str, src: f64) -> ezdit_model::Clip {
        placed(id, ClipKind::Audio, asset, start, dur, src)
    }
    fn multitrack_project() -> Project {
        let mut sfx: Vec<_> = clicks()
            .iter()
            .enumerate()
            .map(|(i, s)| pl(&format!("click-{i}"), *s, 0.07, "sfx-click", 0.0))
            .collect();
        sfx.extend((0..8).map(|i| {
            pl(
                &format!("typing-{i}"),
                2.0 + i as f64 * 4.0,
                0.8,
                "sfx-typing",
                (i % 4) as f64 * 0.37,
            )
        }));
        project(vec![
            track(
                "mic-track",
                TrackKind::Audio,
                vec![pl("mic", 0.0, 35.0, "mic", 0.0)],
            ),
            track(
                "system-track",
                TrackKind::Audio,
                vec![pl("system", 0.0, 35.0, "system", 0.0)],
            ),
            track("sfx-track", TrackKind::Audio, sfx),
        ])
    }
    #[test]
    fn decode_ahead_and_multitrack_playback() {
        let mut ahead = DecodeAhead::new(10.0, 2.5);
        ahead.reset(0.0);
        assert_eq!(
            (ahead.due(0.0), ahead.due(0.0), ahead.due(7.4)),
            (Some(0.0), None, None)
        );
        assert_eq!(ahead.due(7.5), Some(10.0));
        assert_eq!(
            DecodeAhead::new(-1.0, f64::NAN).chunk_seconds(),
            DEFAULT_CHUNK_SECONDS
        );
        let clip = ezdit_core::ClipId::from("clip");
        assert_ne!(chunk_segment_id(&clip, 0.0), chunk_segment_id(&clip, 10.0));
        let (clock, mut mixer, mut worker) = headless_worker(multitrack_project(), 256);
        worker.begin(0.0);
        let mut samples: Vec<f32> = Vec::with_capacity(35 * 8_000);
        let mut block = [0.0_f32; 256];
        let mut iterations = 0_usize;
        while clock.time() < 35.0 {
            iterations += 1;
            assert!(iterations < 20_000, "playback loop did not terminate");
            worker.tick();
            mixer.process(&mut block);
            samples.extend_from_slice(&block);
        }
        let mut sfx_windows: Vec<(f64, f64)> = clicks().iter().map(|s| (*s, *s + 0.07)).collect();
        sfx_windows.extend((0..8).map(|i| {
            let s = 2.0 + i as f64 * 4.0;
            (s, s + 0.8)
        }));
        let window = 800_usize;
        let mut checked = 0_usize;
        for chunk in samples.chunks(window) {
            if chunk.len() < window {
                break;
            }
            let (from, to) = (checked as f64 * 0.1, (checked + 1) as f64 * 0.1);
            if !sfx_windows
                .iter()
                .any(|(s, e)| *s < to - 0.001 && *e > from + 0.001)
            {
                let mean = chunk.iter().map(|s| s.abs()).sum::<f32>() / window as f32;
                assert!(
                    (mean - 0.75).abs() < 0.05,
                    "silent gap at {from:.2}s: {mean}"
                );
            }
            checked += 1;
        }
        assert!(checked >= 340, "expected ~35 s of audio, got {checked}");
        let mean_between = |from: f64, to: f64| -> f32 {
            let (lo, hi) = (
                (from * 8_000.0) as usize,
                ((to * 8_000.0) as usize).min(samples.len()),
            );
            samples[lo..hi].iter().map(|s| s.abs()).sum::<f32>() / (hi - lo) as f32
        };
        for start in clicks() {
            assert!(
                mean_between(start + 0.015, start + 0.055) > 1.2,
                "click at {start}s silent"
            );
        }
    }
}
