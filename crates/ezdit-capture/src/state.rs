//! Pure recorder phase transitions and the pause-excluding take clock.
use crate::RecorderPhase;
use std::sync::{Arc, Mutex};
fn allowed(from: RecorderPhase) -> &'static [RecorderPhase] {
    match from {
        RecorderPhase::Idle => &[RecorderPhase::Preparing, RecorderPhase::Cancelled],
        RecorderPhase::Preparing => &[RecorderPhase::Countdown, RecorderPhase::Cancelled],
        RecorderPhase::Countdown => &[RecorderPhase::Recording, RecorderPhase::Cancelled],
        RecorderPhase::Recording => &[RecorderPhase::Paused, RecorderPhase::Stopping],
        RecorderPhase::Paused => &[RecorderPhase::Recording, RecorderPhase::Stopping],
        RecorderPhase::Stopping => &[RecorderPhase::Stopped, RecorderPhase::Cancelled],
        RecorderPhase::Stopped | RecorderPhase::Cancelled => &[],
    }
}
fn can_transition(from: RecorderPhase, to: RecorderPhase) -> bool {
    from == to || allowed(from).contains(&to)
}
pub(crate) fn assert_transition(
    from: RecorderPhase,
    to: RecorderPhase,
) -> Result<(), TransitionError> {
    if can_transition(from, to) {
        Ok(())
    } else {
        Err(TransitionError { from, to })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TransitionError {
    pub(crate) from: RecorderPhase,
    pub(crate) to: RecorderPhase,
}
impl std::fmt::Display for TransitionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "cannot go from {:?} to {:?} while recording",
            self.from, self.to
        )
    }
}
impl std::error::Error for TransitionError {}
/// The monotonic time source a session runs on.
pub trait Clock: Send + Sync {
    /// Seconds since an arbitrary fixed origin. Only differences are meaningful.
    fn now(&self) -> f64;
    /// The [`std::time::Instant`] corresponding to a [`now`](Clock::now) reading.
    fn instant_at(&self, _seconds: f64) -> std::time::Instant {
        std::time::Instant::now()
    }
}
#[derive(Clone, Debug)]
/// A monotonic clock backed by [`std::time::Instant`].
pub struct SystemClock {
    origin: std::time::Instant,
}
impl SystemClock {
    /// Starts the clock now.
    pub fn new() -> Self {
        Self {
            origin: std::time::Instant::now(),
        }
    }
}
impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}
impl Clock for SystemClock {
    fn now(&self) -> f64 {
        self.origin.elapsed().as_secs_f64()
    }
    fn instant_at(&self, seconds: f64) -> std::time::Instant {
        if seconds.is_finite() && seconds >= 0.0 {
            self.origin
                .checked_add(std::time::Duration::from_secs_f64(seconds))
                .unwrap_or(self.origin)
        } else {
            self.origin
        }
    }
}
#[derive(Clone, Debug)]
/// A clock the caller advances by hand, used by tests and scripted demos.
pub struct ManualClock {
    now: Arc<Mutex<f64>>,
}
impl ManualClock {
    /// Creates a clock positioned at `seconds`.
    pub fn new(seconds: f64) -> Self {
        Self {
            now: Arc::new(Mutex::new(seconds.max(0.0))),
        }
    }
    /// Moves the clock forward.
    pub fn advance(&self, seconds: f64) {
        if let Ok(mut now) = self.now.lock() {
            *now = (*now + seconds.max(0.0)).max(0.0);
        }
    }
    /// Sets the clock to an absolute value.
    pub fn set(&self, seconds: f64) {
        if let Ok(mut now) = self.now.lock() {
            *now = seconds.max(0.0);
        }
    }
}
impl Clock for ManualClock {
    fn now(&self) -> f64 {
        self.now.lock().map(|now| *now).unwrap_or(0.0)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct RecorderClock {
    pub(crate) started_at: Option<f64>,
    paused_at: Option<f64>,
    paused_total: f64,
}
impl RecorderClock {
    pub(crate) fn idle() -> Self {
        Self::default()
    }
    pub(crate) fn begin(now: f64) -> Self {
        Self {
            started_at: Some(now),
            paused_at: None,
            paused_total: 0.0,
        }
    }
    pub(crate) fn pause(&mut self, now: f64) {
        if self.started_at.is_some() && self.paused_at.is_none() {
            self.paused_at = Some(now);
        }
    }
    pub(crate) fn resume(&mut self, now: f64) {
        if let Some(paused_at) = self.paused_at.take() {
            self.paused_total += (now - paused_at).max(0.0);
        }
    }
    pub(crate) fn elapsed(&self, now: f64) -> f64 {
        self.started_at.map_or(0.0, |s| {
            ((self.paused_at.unwrap_or(now) - s) - self.paused_total).max(0.0)
        })
    }
    pub(crate) fn freeze(&self, now: f64) -> (Self, f64) {
        let mut settled = *self;
        settled.resume(now);
        let duration = settled.elapsed(now);
        (settled, duration)
    }
}
pub(crate) fn countdown_remaining(started_at: f64, now: f64, seconds: f64) -> u32 {
    if !seconds.is_finite() || seconds <= 0.0 {
        return 0;
    }
    (seconds - (now - started_at))
        .clamp(0.0, f64::from(u32::MAX))
        .ceil() as u32
}
/// Formats `m:ss`, or `h:mm:ss` once a take passes an hour.
pub fn format_elapsed(seconds: f64) -> String {
    let safe = seconds
        .is_finite()
        .then_some(seconds.max(0.0))
        .map_or(0, |v| v.floor() as u64);
    let (hours, minutes, secs) = (safe / 3600, (safe % 3600) / 60, safe % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use RecorderPhase::*;
    #[test]
    fn transitions_match_the_reference_table() {
        for (from, to, allowed) in [
            (Idle, Preparing, true),
            (Countdown, Recording, true),
            (Recording, Paused, true),
            (Paused, Recording, true),
            (Stopping, Stopped, true),
            (Idle, Idle, true),
            (Recording, Stopping, true),
            (Stopping, Cancelled, true),
            (Preparing, Recording, false),
            (Idle, Recording, false),
            (Stopped, Idle, false),
            (Countdown, Paused, false),
        ] {
            assert_eq!(can_transition(from, to), allowed, "{from:?} -> {to:?}");
            let ok = assert_transition(from, to).is_ok();
            assert_eq!(ok, allowed, "{from:?} -> {to:?}");
        }
    }
}
