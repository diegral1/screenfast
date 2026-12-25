//! Audio clock: sample counter driving timeline time; the callback owns it while running.
use crate::plan::finite;
use ezdit_core::Transport;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
pub(crate) const MIN_SAMPLE_RATE: u32 = 8_000;
pub(crate) const MAX_SAMPLE_RATE: u32 = 192_000;
#[derive(Debug, Default)]
struct ClockInner {
    sample_rate: AtomicU32,
    anchor_bits: AtomicU64,
    frames: AtomicU64,
    running: AtomicBool,
}
/// A lock-free audio clock; cloning shares the same atomics.
#[derive(Clone, Debug)]
pub struct AudioClock(Arc<ClockInner>);
impl AudioClock {
    /// Creates a stopped clock at `sample_rate` Hz, clamped to `8_000..=192_000`.
    pub fn new(sample_rate: u32) -> Self {
        let inner = ClockInner {
            sample_rate: AtomicU32::new(sample_rate.clamp(MIN_SAMPLE_RATE, MAX_SAMPLE_RATE)),
            ..ClockInner::default()
        };
        Self(Arc::new(inner))
    }
    /// Returns the clock rate in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.0.sample_rate.load(Ordering::Relaxed)
    }
    /// Starts at `timeline_time` (non-realtime threads only): resets frames, bumps generation.
    pub fn start(&self, timeline_time: f64) {
        self.locate(timeline_time);
        self.0.running.store(true, Ordering::Release);
    }
    /// Moves the anchor without starting; a paused transport seek continues from here.
    pub fn locate(&self, timeline_time: f64) {
        let time = finite(timeline_time, 0.0).max(0.0);
        self.0.anchor_bits.store(time.to_bits(), Ordering::Release);
        self.0.frames.store(0, Ordering::Release);
    }
    /// Stops the clock, keeping the last published time.
    pub fn stop(&self) {
        self.0.running.store(false, Ordering::Release);
    }
    /// Returns `true` while the callback keeps advancing time.
    pub fn is_running(&self) -> bool {
        self.0.running.load(Ordering::Acquire)
    }
    /// Advances by `frames` rendered frames (the callback half: one atomic add) and returns the total.
    pub fn advance(&self, frames: u64) -> u64 {
        self.0.frames.fetch_add(frames, Ordering::AcqRel) + frames
    }
    /// Returns the frames rendered since the current anchor.
    pub fn frames(&self) -> u64 {
        self.0.frames.load(Ordering::Acquire)
    }
    /// Returns the timeline time the clock currently represents.
    pub fn time(&self) -> f64 {
        self.time_at(self.frames())
    }
    /// Returns the timeline time for an absolute frame count since the anchor.
    pub fn time_at(&self, frames: u64) -> f64 {
        let anchor = f64::from_bits(self.0.anchor_bits.load(Ordering::Acquire));
        anchor + frames as f64 / f64::from(self.sample_rate())
    }
}
/// Continuous presentation time: while running, the clock time clamped to be monotonic and
pub fn presentation_time(clock: &AudioClock, transport: &Transport, last: f64) -> f64 {
    if clock.is_running() {
        clock
            .time()
            .max(finite(last, 0.0).max(0.0))
            .min(transport.duration())
    } else {
        transport.time()
    }
}
pub(crate) fn sync_transport_smooth(clock: &AudioClock, transport: &Transport) -> bool {
    if !transport.is_playing() || !clock.is_running() {
        return false;
    }
    transport.set_time(clock.time());
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presentation_time_glides_without_freeze_or_jump_and_falls_back_when_stopped() {
        let clock = AudioClock::new(48_000);
        assert_eq!(AudioClock::new(1).sample_rate(), MIN_SAMPLE_RATE);
        assert_eq!(AudioClock::new(999_999).sample_rate(), MAX_SAMPLE_RATE);
        clock.start(2.0);
        assert!(clock.is_running());
        assert_eq!(clock.advance(24_000), 24_000);
        assert!((clock.time() - 2.5).abs() < 1e-12);
        clock.start(1.0);
        clock.start(3.0);
        assert_eq!(clock.frames(), 0);
        let transport = Transport::new(10.0);
        transport.play();
        clock.start(0.0);
        let frame = 1.0 / 60.0;
        let mut last = presentation_time(&clock, &transport, 0.0);
        assert_eq!(last, 0.0);
        for _ in 0..180 {
            clock.advance(800);
            assert!(sync_transport_smooth(&clock, &transport));
            let now = presentation_time(&clock, &transport, last);
            let step = now - last;
            assert!(step > 0.0 && (step - frame).abs() < 1e-9);
            last = now;
        }
        assert!((last - 3.0).abs() < 1e-9);
        assert_eq!(transport.time(), last);
        transport.seek(2.5);
        clock.stop();
        assert_eq!(presentation_time(&clock, &transport, 0.0), 2.5);
    }
}
