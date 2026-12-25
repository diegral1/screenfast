//! Pure waveform helpers: bucket planning and incremental min/max peaks.
pub(crate) const MIN_PEAK_BUCKETS: usize = 64;
pub(crate) const MAX_PEAK_BUCKETS: usize = 2000;
pub(crate) const PEAKS_PER_SECOND: f64 = 32.0;
/// Sensible bucket count for a timeline strip at ~32 peaks per second.
pub fn default_peak_buckets(duration: f64) -> usize {
    if duration.is_nan() || duration <= 0.0 {
        return MIN_PEAK_BUCKETS;
    }
    let buckets = (duration * PEAKS_PER_SECOND).round();
    if !buckets.is_finite() {
        return MAX_PEAK_BUCKETS;
    }
    (buckets.max(0.0) as usize).clamp(MIN_PEAK_BUCKETS, MAX_PEAK_BUCKETS)
}
/// A clamped waveform window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeakRange {
    /// Window start in seconds.
    pub start: f64,
    /// Window end in seconds.
    pub end: f64,
    /// Window length in seconds.
    pub duration: f64,
}
/// Clamp a requested waveform window to the media duration.
pub fn normalize_peak_range(duration: f64, start: f64, end: f64) -> PeakRange {
    let safe = if duration.is_finite() && duration > 0.0 {
        duration
    } else {
        0.0
    };
    let from = if start.is_finite() {
        start.clamp(0.0, safe)
    } else {
        0.0
    };
    let to = if end.is_finite() {
        end.clamp(from, safe)
    } else {
        safe
    };
    PeakRange {
        start: from,
        end: to,
        duration: to - from,
    }
}
/// Accumulates min/max pairs from decoded audio without holding the track in memory.
#[derive(Clone, Debug)]
pub struct PeakAccumulator {
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) sample_rate: u32,
    pub(crate) buckets: usize,
    mins: Vec<f32>,
    maxes: Vec<f32>,
}
impl PeakAccumulator {
    /// Creates an accumulator for a window.
    pub fn new(start: f64, end: f64, sample_rate: u32, buckets: usize) -> Self {
        let buckets = buckets.max(1);
        Self {
            start,
            end: end.max(start),
            sample_rate: sample_rate.max(1),
            buckets,
            mins: vec![1.0; buckets],
            maxes: vec![-1.0; buckets],
        }
    }
    /// Pushes interleaved frames for the given channels, starting at `timestamp`.
    pub fn push_interleaved(&mut self, samples: &[f32], channels: usize, timestamp: f64) {
        if channels == 0 {
            return;
        }
        let span = self.end - self.start;
        if span.is_nan() || span <= 0.0 {
            return;
        }
        let rate = f64::from(self.sample_rate);
        for frame in 0..samples.len() / channels {
            let time = timestamp + frame as f64 / rate;
            if time < self.start || time >= self.end {
                continue;
            }
            let index = (((time - self.start) * self.buckets as f64 / span).floor() as isize)
                .clamp(0, self.buckets as isize - 1) as usize;
            let sum: f32 = (0..channels)
                .map(|ch| samples.get(frame * channels + ch).copied().unwrap_or(0.0))
                .sum();
            let value = sum * (1.0 / channels as f64) as f32;
            self.mins[index] = self.mins[index].min(value);
            self.maxes[index] = self.maxes[index].max(value);
        }
    }
    /// Returns interleaved min/max pairs. Empty buckets are silence (`0, 0`).
    pub fn finish(&self) -> Vec<f32> {
        let mut peaks = vec![0.0; self.buckets * 2];
        for (i, pair) in peaks.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            if self.maxes[i] >= self.mins[i] {
                pair[0] = self.mins[i];
                pair[1] = self.maxes[i];
            }
        }
        peaks
    }
}
