//! Realtime mixer: fixed inline storage, no heap/locks/callbacks on the audio thread.
use crate::AudioBuffer;
use crate::clock::AudioClock;
use crate::plan::schedule::PlannedAudioClip;
use crate::plan::{cmp_f64, finite, schedule::GainPoint};
use ezdit_core::ClipId;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
pub(crate) const MAX_SEGMENTS: usize = 128;
pub(crate) const MAX_ENVELOPE_POINTS: usize = 64;
pub(crate) const MAX_BUFFER_SLOTS: usize = 8;
pub(crate) const MAX_COMMANDS_PER_BLOCK: usize = 64;
/// One point on a segment's gain curve, relative to the segment start.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MixerGainPoint {
    /// The `time`.
    pub time: f64,
    /// The `gain`.
    pub gain: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
/// One planned clip as the realtime mixer sees it; `Copy` with a fixed envelope so adds never allocate.
pub struct MixerSegment {
    /// Stable id derived from the clip id; an update replaces the segment with the same id.
    pub id: u64,
    /// Timeline second where audible output starts.
    pub start: f64,
    /// Timeline second where audible output stops.
    pub end: f64,
    /// Source-media second that maps to `start`.
    pub source_in: f64,
    /// Decoded-buffer slot, or [`u16::MAX`] while still decoding.
    pub buffer: u16,
    /// Number of valid points in `envelope`.
    pub envelope_len: u16,
    /// Piecewise-linear gain, times relative to `start`.
    pub envelope: [MixerGainPoint; MAX_ENVELOPE_POINTS],
}
impl Default for MixerSegment {
    fn default() -> Self {
        Self {
            id: 0,
            start: 0.0,
            end: 0.0,
            source_in: 0.0,
            buffer: u16::MAX,
            envelope_len: 0,
            envelope: [MixerGainPoint::default(); MAX_ENVELOPE_POINTS],
        }
    }
}
impl MixerSegment {
    pub(crate) fn from_planned_with_id(planned: &PlannedAudioClip, slot: u16, id: u64) -> Self {
        let mut segment = Self {
            id,
            start: planned.start,
            end: planned.end,
            source_in: planned.source_start,
            buffer: slot,
            ..Self::default()
        };
        segment.set_envelope(&planned.envelope);
        segment
    }
    /// Copies (and, when needed, decimates evenly) a gain envelope into the fixed-size array.
    pub fn set_envelope(&mut self, points: &[GainPoint]) {
        let count = points.len().min(MAX_ENVELOPE_POINTS);
        self.envelope_len = count as u16;
        for (index, slot) in self.envelope[..count].iter_mut().enumerate() {
            let point = if points.len() <= MAX_ENVELOPE_POINTS {
                points[index]
            } else {
                points[index * (points.len() - 1) / (MAX_ENVELOPE_POINTS - 1)]
            };
            *slot = MixerGainPoint {
                time: point.time,
                gain: point.gain,
            };
        }
    }
}
pub(crate) fn segment_id(clip_id: &ClipId) -> u64 {
    clip_id
        .as_str()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
}
#[derive(Debug)]
/// A decoded PCM buffer together with the source second of its first frame.
pub struct LoadedBuffer {
    /// Destination slot.
    pub slot: u16,
    /// Source second of frame 0.
    pub start: f64,
    /// Decoded interleaved PCM.
    pub buffer: AudioBuffer,
}
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
/// Commands the control thread sends to the mixer; pushed at most once per chunk.
pub enum MixerCommand {
    /// Clears every segment, keeping decoded buffers for reuse.
    Reset,
    /// Adds a segment, replacing any segment with the same id.
    AddSegment(MixerSegment),
    /// Loads decoded PCM into a slot, replacing and retiring the previous buffer.
    LoadBuffer(LoadedBuffer),
    /// Drops segments ending at or before this second and retires unreferenced buffers.
    RetireBefore(f64),
}
#[derive(Clone, Debug)]
/// The master gain, shared without locks so level changes apply on the next block.
pub struct MasterGain(Arc<AtomicU64>);
impl Default for MasterGain {
    fn default() -> Self {
        Self::new(1.0)
    }
}
impl MasterGain {
    /// Creates a gain handle clamped to `0..=4` (non-finite means unity).
    pub fn new(gain: f64) -> Self {
        Self(Arc::new(AtomicU64::new(
            finite(gain, 1.0).clamp(0.0, 4.0).to_bits(),
        )))
    }
    /// Returns the current gain.
    pub fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }
}
struct BufferSlot {
    start: f64,
    buffer: AudioBuffer,
}
/// The realtime mixer; create it on the control thread and move it into the stream callback.
pub struct Mixer {
    commands: rtrb::Consumer<MixerCommand>,
    retired: rtrb::Producer<AudioBuffer>,
    clock: AudioClock,
    master: MasterGain,
    sample_rate: u32,
    channels: u16,
    segments: [MixerSegment; MAX_SEGMENTS],
    env_cursors: [u16; MAX_SEGMENTS],
    segment_count: usize,
    buffers: [Option<BufferSlot>; MAX_BUFFER_SLOTS],
    retired_overflows: u64,
}
impl Mixer {
    /// Wires a mixer to its command and retirement queues.
    pub fn new(
        commands: rtrb::Consumer<MixerCommand>,
        retired: rtrb::Producer<AudioBuffer>,
        clock: AudioClock,
        master: MasterGain,
        sample_rate: u32,
        channels: u16,
    ) -> Self {
        Self {
            commands,
            retired,
            clock,
            master,
            sample_rate: sample_rate.max(1),
            channels: channels.max(1),
            segments: [MixerSegment::default(); MAX_SEGMENTS],
            env_cursors: [0; MAX_SEGMENTS],
            segment_count: 0,
            buffers: std::array::from_fn(|_| None),
            retired_overflows: 0,
        }
    }
    /// Returns the number of live segments.
    pub fn segment_count(&self) -> usize {
        self.segment_count
    }
    /// Renders one interleaved block. Real-time safe: no allocation, no locks, no callbacks.
    pub fn process(&mut self, output: &mut [f32]) {
        let channels = self.channels as usize;
        if channels == 0 || output.is_empty() {
            return;
        }
        let frames = output.len() / channels;
        if frames == 0 {
            output.fill(0.0);
            return;
        }
        self.drain_commands();
        if !self.clock.is_running() {
            output.fill(0.0);
            return;
        }
        let base = self.clock.time();
        let rate = f64::from(self.sample_rate);
        let master = self.master.get();
        output.fill(0.0);
        if master > 0.0 && self.segment_count > 0 {
            let block_end = base + frames as f64 / rate;
            for index in 0..self.segment_count {
                let (start, end) = (self.segments[index].start, self.segments[index].end);
                if end <= base || start >= block_end {
                    continue;
                }
                self.mix_segment(index, output, frames, base, rate, master);
            }
        }
        self.clock.advance(frames as u64);
    }
    fn mix_segment(
        &mut self,
        index: usize,
        out: &mut [f32],
        frames: usize,
        base: f64,
        rate: f64,
        master: f64,
    ) {
        let s = &self.segments[index];
        if s.buffer == u16::MAX {
            return;
        }
        let Some(slot) = self.buffers[usize::from(s.buffer)].as_ref() else {
            return;
        };
        let buffer = &slot.buffer;
        let src_ch = usize::from(buffer.channels.max(1));
        let src_frames = buffer.samples.len() / src_ch;
        if src_frames == 0 || buffer.sample_rate == 0 {
            return;
        }
        let samples = &buffer.samples[..src_frames * src_ch];
        let src_rate = f64::from(buffer.sample_rate);
        let channels = self.channels as usize;
        let points = &s.envelope[..usize::from(s.envelope_len)];
        let cursor = &mut self.env_cursors[index];
        let lo = (((s.start - base) * rate).floor() as i64).clamp(0, frames as i64) as usize;
        let hi = (((s.end - base) * rate).ceil() as i64).clamp(0, frames as i64) as usize;
        if lo >= hi {
            return;
        }
        let inv_rate = 1.0 / rate;
        let mut time = base + lo as f64 * inv_rate;
        let mut local = time - s.start;
        let mut position = (s.source_in + local - slot.start) * src_rate;
        let step = src_rate * inv_rate;
        // Cached envelope interval: per frame this is one compare + one FMA until the span ends.
        sample_envelope_cursor(points, cursor, local);
        let mut gain: f64;
        let at = usize::from(*cursor);
        let (mut span_left, mut span_right, mut gain_left, mut gain_span, mut inv_span) =
            span_at(points, at, local).unwrap_or((0.0, f64::NEG_INFINITY, 0.0, 0.0, 0.0));
        for frame in lo..hi {
            if time >= s.start && time < s.end {
                if local > span_right || local.is_nan() {
                    gain = sample_envelope_cursor(points, cursor, local) * master;
                    match span_at(points, usize::from(*cursor), local) {
                        Some((l, r, gl, gs, inv)) => {
                            (span_left, span_right, gain_left, gain_span, inv_span) =
                                (l, r, gl, gs, inv)
                        }
                        None => span_right = f64::NEG_INFINITY,
                    }
                } else {
                    gain = (gain_left + gain_span * ((local - span_left) * inv_span)) * master;
                }
                if gain > 0.0
                    && position.is_finite()
                    && position >= 0.0
                    && position < src_frames as f64
                {
                    let first = position.floor() as usize;
                    let second = (first + 1).min(src_frames - 1);
                    let fraction = (position - first as f64) as f32;
                    let gain = gain as f32;
                    let offset = frame * channels;
                    let i0 = first * src_ch;
                    let i1 = second * src_ch;
                    if channels == 2 && src_ch >= 2 {
                        let src0 = &samples[i0..i0 + 2];
                        let src1 = &samples[i1..i1 + 2];
                        let dst = &mut out[offset..offset + 2];
                        dst[0] += (src0[0] + (src1[0] - src0[0]) * fraction) * gain;
                        dst[1] += (src0[1] + (src1[1] - src0[1]) * fraction) * gain;
                    } else {
                        for ch in 0..channels {
                            let sc = ch.min(src_ch - 1);
                            let a = samples[i0 + sc];
                            let b = samples[i1 + sc];
                            out[offset + ch] += (a + (b - a) * fraction) * gain;
                        }
                    }
                }
            }
            time += inv_rate;
            local += inv_rate;
            position += step;
        }
    }
    fn drain_commands(&mut self) {
        for _ in 0..MAX_COMMANDS_PER_BLOCK {
            let Ok(command) = self.commands.pop() else {
                break;
            };
            match command {
                MixerCommand::Reset => {
                    self.segment_count = 0;
                    self.env_cursors.fill(0);
                }
                MixerCommand::AddSegment(segment) => self.add_segment(segment),
                MixerCommand::LoadBuffer(loaded) => self.load_buffer(loaded),
                MixerCommand::RetireBefore(time) => self.retire_before(time),
            }
        }
    }
    fn add_segment(&mut self, segment: MixerSegment) {
        let existing = self.segments[..self.segment_count]
            .iter()
            .position(|s| s.id == segment.id);
        if let Some(index) = existing {
            self.segments[index] = segment;
            self.env_cursors[index] = 0;
            return;
        }
        if segment.end <= segment.start {
            return;
        }
        if self.segment_count < MAX_SEGMENTS {
            let index = self.segment_count;
            self.segments[index] = segment;
            self.env_cursors[index] = 0;
            self.segment_count += 1;
            return;
        }
        // Full: evict the earliest-finishing segment that ends before the newcomer and is not
        // playing now; if every candidate is playing, drop the newcomer rather than silence audio.
        let now = self.clock.time();
        let victim = (0..self.segment_count)
            .filter(|&index| {
                let candidate = &self.segments[index];
                !(candidate.start <= now && now < candidate.end) && candidate.end <= segment.start
            })
            .min_by(|&a, &b| cmp_f64(self.segments[a].end, self.segments[b].end));
        if let Some(index) = victim {
            self.segments[index] = segment;
            self.env_cursors[index] = 0;
        }
    }
    fn drop_at(&mut self, index: usize) {
        self.segment_count -= 1;
        let last = self.segment_count;
        self.segments[index] = self.segments[last];
        self.env_cursors[index] = self.env_cursors[last];
    }
    fn retain(&mut self, keep: impl Fn(&MixerSegment) -> bool) {
        let mut index = 0;
        while index < self.segment_count {
            if keep(&self.segments[index]) {
                index += 1;
            } else {
                self.drop_at(index);
            }
        }
    }
    fn load_buffer(&mut self, loaded: LoadedBuffer) {
        let slot = usize::from(loaded.slot);
        if slot >= MAX_BUFFER_SLOTS {
            self.retire_buffer(loaded.buffer);
            return;
        }
        if let Some(previous) = self.buffers[slot].take() {
            self.retire_buffer(previous.buffer);
        }
        self.buffers[slot] = Some(BufferSlot {
            start: loaded.start,
            buffer: loaded.buffer,
        });
    }
    fn retire_before(&mut self, time: f64) {
        self.retain(|segment| segment.end > time);
        let mut referenced = [false; MAX_BUFFER_SLOTS];
        for segment in &self.segments[..self.segment_count] {
            if let Some(slot) = referenced.get_mut(usize::from(segment.buffer)) {
                *slot = true;
            }
        }
        for slot in 0..MAX_BUFFER_SLOTS {
            if !referenced[slot]
                && let Some(previous) = self.buffers[slot].take()
            {
                self.retire_buffer(previous.buffer);
            }
        }
    }
    fn retire_buffer(&mut self, buffer: AudioBuffer) {
        if let Err(rtrb::PushError::Full(buffer)) = self.retired.push(buffer) {
            self.retired_overflows = self.retired_overflows.saturating_add(1);
            drop(buffer);
        }
    }
}
fn span_at(points: &[MixerGainPoint], at: usize, local: f64) -> Option<(f64, f64, f64, f64, f64)> {
    let ok = points.len() >= 2
        && at + 1 < points.len()
        && points[at + 1].time > points[at].time
        && local <= points[at + 1].time;
    ok.then(|| {
        let (l, r) = (points[at], points[at + 1]);
        (
            l.time,
            r.time,
            l.gain,
            r.gain - l.gain,
            1.0 / (r.time - l.time),
        )
    })
}
fn sample_envelope_cursor(points: &[MixerGainPoint], cursor: &mut u16, time: f64) -> f64 {
    let count = points.len();
    if count == 0 {
        return 1.0;
    }
    if count == 1 {
        *cursor = 0;
        return points[0].gain;
    }
    let eval = |i: usize| {
        let (l, r) = (points[i], points[i + 1]);
        let span = r.time - l.time;
        if span > 0.0 {
            l.gain + (r.gain - l.gain) * ((time - l.time) / span)
        } else {
            r.gain
        }
    };
    let mut index = (*cursor as usize).min(count - 2);
    if time >= points[index].time {
        while index + 1 < count && time > points[index + 1].time {
            index += 1;
        }
        if index + 1 < count && time <= points[index + 1].time {
            *cursor = index as u16;
            return eval(index);
        }
    }
    if time <= points[0].time {
        *cursor = 0;
        return points[0].gain;
    }
    if time >= points[count - 1].time {
        *cursor = (count - 2) as u16;
        return points[count - 1].gain;
    }
    for i in 0..count - 1 {
        if time <= points[i + 1].time {
            *cursor = i as u16;
            return eval(i);
        }
    }
    points[count - 1].gain
}
#[cfg(test)]
mod tests {
    use super::*;
    fn gp(time: f64, gain: f64) -> MixerGainPoint {
        MixerGainPoint { time, gain }
    }
    fn rig(rate: u32, ch: u16) -> (AudioClock, Mixer, rtrb::Producer<MixerCommand>) {
        let (tx, rx) = rtrb::RingBuffer::new(8);
        let (rt, _rx) = rtrb::RingBuffer::new(4);
        let clock = AudioClock::new(rate);
        let master = MasterGain::new(1.0);
        let mixer = Mixer::new(rx, rt, clock.clone(), master, rate, ch);
        (clock, mixer, tx)
    }
    fn segment(id: u64, start: f64, end: f64, slot: u16) -> MixerSegment {
        MixerSegment {
            id,
            start,
            end,
            source_in: 0.0,
            buffer: slot,
            ..MixerSegment::default()
        }
    }
    fn buffer(rate: u32, ch: u16, samples: Vec<f32>) -> AudioBuffer {
        crate::test_support::audio_buffer(rate, ch, samples)
    }
    fn loaded(buf: AudioBuffer) -> MixerCommand {
        MixerCommand::LoadBuffer(LoadedBuffer {
            slot: 0,
            start: 0.0,
            buffer: buf,
        })
    }
    fn push(tx: &mut rtrb::Producer<MixerCommand>, cmd: MixerCommand) {
        tx.push(cmd).expect("queue space");
    }
    fn render(
        rate: u32,
        out_ch: u16,
        src: AudioBuffer,
        seg: MixerSegment,
        at: f64,
        frames: usize,
    ) -> Vec<f32> {
        let (clock, mut mixer, mut tx) = rig(rate, out_ch);
        clock.start(at);
        push(&mut tx, loaded(src));
        push(&mut tx, MixerCommand::AddSegment(seg));
        let mut out = vec![0.0; frames * usize::from(out_ch)];
        mixer.process(&mut out);
        out
    }
    #[test]
    fn silence_unity_and_table_driven_mixes() {
        let (_clock, mut mixer, _tx) = rig(8, 2);
        let mut out = vec![1.0; 8];
        mixer.process(&mut out);
        assert!(out.iter().all(|s| *s == 0.0));
        let out = render(
            8,
            2,
            buffer(8, 2, vec![0.5; 16]),
            segment(1, 0.0, 1.0, 0),
            0.0,
            4,
        );
        assert!(out.iter().all(|s| (*s - 0.5).abs() < 1e-6));

        let mut stereo = Vec::new();
        for _ in 0..4 {
            stereo.extend([0.25, 0.75]);
        }
        let cases = [
            (
                8,
                2,
                stereo,
                2,
                vec![0.25, 0.75, 0.25, 0.75, 0.25, 0.75, 0.25, 0.75],
            ),
            (4, 1, vec![0.0, 1.0], 1, vec![0.0, 0.5, 1.0, 1.0]),
        ];
        for (rate, src_ch, samples, out_ch, expected) in cases {
            let buf = buffer(rate, src_ch, samples);
            let frames = expected.len() / usize::from(out_ch);
            let out = render(8, out_ch, buf, segment(1, 0.0, 1.0, 0), 0.0, frames);
            assert_eq!(out.len(), expected.len());
            for (got, want) in out.iter().zip(&expected) {
                assert!((*got - want).abs() < 1e-6, "{got} != {want}");
            }
        }
    }
    #[test]
    fn envelope_cursor_matches_full_scan_and_resyncs_on_seek() {
        let points: Vec<MixerGainPoint> = (0..64)
            .map(|i| gp(i as f64 / 16.0, i as f64 / 63.0))
            .collect();
        let mut cursor = 0_u16;
        let scan = |time: f64| sample_envelope_cursor(&points, &mut 0, time);
        for step in 0..=256 {
            let time = step as f64 / 64.0;
            assert_eq!(
                sample_envelope_cursor(&points, &mut cursor, time),
                scan(time)
            );
        }
        assert!(cursor > 0);
        for step in (0..=64).rev() {
            let time = step as f64 / 64.0;
            assert_eq!(
                sample_envelope_cursor(&points, &mut cursor, time),
                scan(time)
            );
        }
        let simple = [gp(0.0, 0.0), gp(2.0, 1.0)];
        for (time, want) in [(-1.0, 0.0), (1.0, 0.5), (3.0, 1.0)] {
            assert_eq!(sample_envelope_cursor(&simple, &mut 0, time), want);
        }
        assert_eq!(sample_envelope_cursor(&[], &mut 0, 1.0), 1.0);
        let many: Vec<GainPoint> = (0..200)
            .map(|i| GainPoint {
                time: i as f64 / 100.0,
                gain: i as f64 / 199.0,
            })
            .collect();
        let mut seg = MixerSegment::default();
        seg.set_envelope(&many);
        assert_eq!(usize::from(seg.envelope_len), MAX_ENVELOPE_POINTS);
        assert_eq!(
            segment_id(&ClipId::from("clip-a")),
            segment_id(&ClipId::from("clip-a"))
        );
    }
}
