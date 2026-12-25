//! The playback transport: atomic state outside the UI tree, plain-callback listeners.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
pub(crate) const MIN_TRANSPORT_DURATION: f64 = 0.1;
type Listener = Arc<dyn Fn() + Send + Sync>;
struct ListenerEntry {
    id: u64,
    callback: Listener,
}
struct TransportInner {
    time_bits: AtomicU64,
    duration_bits: AtomicU64,
    rate_bits: AtomicU64,
    playing: AtomicBool,
    next_listener: AtomicU64,
    listeners: Mutex<Vec<ListenerEntry>>,
}
/// A cloneable handle to the shared transport.
#[derive(Clone)]
pub struct Transport(Arc<TransportInner>);
/// Removes a listener when dropped.
pub struct Subscription {
    id: u64,
    inner: Arc<TransportInner>,
}
impl Drop for Subscription {
    fn drop(&mut self) {
        let mut listeners = self
            .inner
            .listeners
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        listeners.retain(|entry| entry.id != self.id);
    }
}
impl Default for Transport {
    fn default() -> Self {
        Self::new(27.0)
    }
}
impl Transport {
    /// Creates a paused transport with a duration in seconds.
    pub fn new(duration: f64) -> Self {
        let duration = if duration.is_finite() {
            duration.max(MIN_TRANSPORT_DURATION)
        } else {
            MIN_TRANSPORT_DURATION
        };
        Self(Arc::new(TransportInner {
            time_bits: AtomicU64::new(0.0f64.to_bits()),
            duration_bits: AtomicU64::new(duration.to_bits()),
            rate_bits: AtomicU64::new(1.0f64.to_bits()),
            playing: AtomicBool::new(false),
            next_listener: AtomicU64::new(1),
            listeners: Mutex::new(Vec::new()),
        }))
    }
    /// Returns the current playhead in seconds.
    pub fn time(&self) -> f64 {
        f64::from_bits(self.0.time_bits.load(Ordering::Acquire))
    }
    /// Returns the transport duration in seconds.
    pub fn duration(&self) -> f64 {
        f64::from_bits(self.0.duration_bits.load(Ordering::Acquire))
    }
    /// Returns the playback rate multiplier (`1.0` is normal speed).
    pub fn rate(&self) -> f64 {
        f64::from_bits(self.0.rate_bits.load(Ordering::Acquire))
    }
    /// Returns `true` while playback is running.
    pub fn is_playing(&self) -> bool {
        self.0.playing.load(Ordering::Acquire)
    }
    fn store_time(&self, time: f64) {
        self.0.time_bits.store(time.to_bits(), Ordering::Release);
    }
    /// Moves the playhead, clamped to the transport duration.
    pub fn seek(&self, time: f64) {
        let time = time.clamp(0.0, self.duration());
        self.store_time(time);
        self.emit();
    }
    /// Moves the playhead silently (never emits), clamped to the duration.
    pub fn set_time(&self, time: f64) {
        let time = if time.is_finite() {
            time.clamp(0.0, self.duration())
        } else {
            0.0
        };
        self.store_time(time);
    }
    /// Replaces the duration and clamps the playhead.
    pub fn set_duration(&self, duration: f64) {
        let duration = if duration.is_finite() {
            duration.max(MIN_TRANSPORT_DURATION)
        } else {
            MIN_TRANSPORT_DURATION
        };
        self.0
            .duration_bits
            .store(duration.to_bits(), Ordering::Release);
        if self.time() > duration {
            self.store_time(duration);
        }
        self.emit();
    }
    /// Starts playback, rewinding first when parked at the end.
    pub fn play(&self) {
        if self.is_playing() {
            return;
        }
        if self.time() >= self.duration() {
            self.store_time(0.0);
        }
        self.0.playing.store(true, Ordering::Release);
        self.emit();
    }
    /// Pauses playback.
    pub fn pause(&self) {
        if !self.is_playing() {
            return;
        }
        self.0.playing.store(false, Ordering::Release);
        self.emit();
    }
    /// Toggles between play and pause.
    pub fn toggle(&self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play();
        }
    }
    /// Advances the playhead while playing, stopping at the end.
    pub fn advance(&self, delta_seconds: f64) -> bool {
        if !self.is_playing() {
            return false;
        }
        let delta = if delta_seconds.is_finite() {
            delta_seconds
        } else {
            0.0
        };
        let next = self.time() + delta * self.rate();
        if next >= self.duration() {
            self.store_time(self.duration());
            self.0.playing.store(false, Ordering::Release);
            self.emit();
            false
        } else {
            self.store_time(next);
            self.emit();
            true
        }
    }
    /// Registers a listener invoked on every transport change.
    pub fn subscribe(&self, callback: impl Fn() + Send + Sync + 'static) -> Subscription {
        let id = self.0.next_listener.fetch_add(1, Ordering::Relaxed);
        let entry = ListenerEntry {
            id,
            callback: Arc::new(callback),
        };
        self.0
            .listeners
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(entry);
        Subscription {
            id,
            inner: Arc::clone(&self.0),
        }
    }
    fn emit(&self) {
        let listeners: Vec<Listener> = self
            .0
            .listeners
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|entry| Arc::clone(&entry.callback))
            .collect();
        for listener in listeners {
            listener();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    fn ticker(transport: &Transport) -> (Arc<AtomicUsize>, Subscription) {
        let ticks = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&ticks);
        let sub = transport.subscribe(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        (ticks, sub)
    }
    #[test]
    fn transport_behaviour() {
        let transport = Transport::new(4.0);
        let (ticks, _sub) = ticker(&transport);
        transport.set_time(1.25);
        assert_eq!(transport.time(), 1.25);
        transport.set_time(99.0);
        assert_eq!(transport.time(), 4.0, "set_time clamps to the duration");
        assert_eq!(ticks.load(Ordering::Relaxed), 0, "set_time never emits");
        transport.seek(10.0);
        transport.seek(-1.0);
        assert_eq!((transport.time(), ticks.load(Ordering::Relaxed)), (0.0, 2));
        let transport = Transport::new(2.0);
        let (ticks, subscription) = ticker(&transport);
        transport.play();
        assert!(transport.advance(1.0) && !transport.advance(5.0));
        assert!(!transport.is_playing());
        assert_eq!((transport.time(), ticks.load(Ordering::Relaxed)), (2.0, 3));
        drop(subscription);
        transport.play();
        assert_eq!(transport.time(), 0.0, "play rewinds from the end");
        assert!(transport.is_playing());
        assert_eq!(
            ticks.load(Ordering::Relaxed),
            3,
            "dropped listener never fires"
        );
        transport.set_duration(-3.0);
        assert_eq!(transport.duration(), MIN_TRANSPORT_DURATION);
        assert_eq!(Transport::new(0.0).duration(), MIN_TRANSPORT_DURATION);
    }
}
