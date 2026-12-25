//! Pure waveform helpers: bucket planning and incremental min/max peaks.

/// Smallest bucket count used for a waveform strip.
pub const MIN_PEAK_BUCKETS: usize = 64;
/// Largest bucket count used for a waveform strip.
pub const MAX_PEAK_BUCKETS: usize = 2000;
/// Target peaks per second of audio.
pub const PEAKS_PER_SECOND: f64 = 32.0;

/// Sensible bucket count for a timeline strip at ~32 peaks per second.
#[must_use]
pub fn default_peak_buckets(duration: f64) -> usize {
    if duration.is_nan() || duration <= 0.0 {
        return MIN_PEAK_BUCKETS;
    }
    let buckets = (duration * PEAKS_PER_SECOND).round();
    if !buckets.is_finite() {
        return MAX_PEAK_BUCKETS;
    }
    let buckets = buckets.max(0.0) as usize;
    buckets.clamp(MIN_PEAK_BUCKETS, MAX_PEAK_BUCKETS)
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
#[must_use]
pub fn normalize_peak_range(duration: f64, start: f64, end: f64) -> PeakRange {
    let safe_duration = if duration.is_finite() && duration > 0.0 {
        duration
    } else {
        0.0
    };
    let from = if start.is_finite() {
        start.clamp(0.0, safe_duration)
    } else {
        0.0
    };
    let to = if end.is_finite() {
        end.clamp(from, safe_duration)
    } else {
        safe_duration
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
    /// Window start in seconds.
    pub start: f64,
    /// Window end in seconds.
    pub end: f64,
    /// Source sample rate.
    pub sample_rate: u32,
    /// Number of buckets allocated.
    pub buckets: usize,
    mins: Vec<f32>,
    maxes: Vec<f32>,
}

impl PeakAccumulator {
    /// Creates an accumulator for a window.
    #[must_use]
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
    ///
    /// Every channel is averaged to mono before min/max tracking.
    pub fn push_interleaved(&mut self, samples: &[f32], channels: usize, timestamp: f64) {
        if channels == 0 {
            return;
        }
        let span = self.end - self.start;
        if span.is_nan() || span <= 0.0 {
            return;
        }
        let frames = samples.len() / channels;
        let bucket_scale = self.buckets as f64 / span;
        let inverse_channels = 1.0 / channels as f64;
        let rate = f64::from(self.sample_rate);

        for frame in 0..frames {
            let time = timestamp + frame as f64 / rate;
            if time < self.start || time >= self.end {
                continue;
            }
            let index = (((time - self.start) * bucket_scale).floor() as isize)
                .clamp(0, self.buckets as isize - 1) as usize;
            let base = frame * channels;
            let mut value = 0.0_f32;
            for channel in 0..channels {
                value += samples.get(base + channel).copied().unwrap_or(0.0);
            }
            value *= inverse_channels as f32;

            if value < self.mins[index] {
                self.mins[index] = value;
            }
            if value > self.maxes[index] {
                self.maxes[index] = value;
            }
        }
    }

    /// Returns interleaved min/max pairs. Empty buckets are silence (`0, 0`).
    #[must_use]
    pub fn finish(&self) -> Vec<f32> {
        let mut peaks = vec![0.0; self.buckets * 2];
        let (pairs, _) = peaks.as_chunks_mut::<2>();
        for (index, pair) in pairs.iter_mut().enumerate() {
            let min = self.mins[index];
            let max = self.maxes[index];
            if max < min {
                continue;
            }
            pair[0] = min;
            pair[1] = max;
        }
        peaks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_count_is_clamped() {
        assert_eq!(default_peak_buckets(0.0), MIN_PEAK_BUCKETS);
        assert_eq!(default_peak_buckets(1.0), MIN_PEAK_BUCKETS);
        assert_eq!(default_peak_buckets(10.0), 320);
        assert_eq!(default_peak_buckets(10_000.0), MAX_PEAK_BUCKETS);
    }

    #[test]
    fn range_is_clamped_to_duration() {
        let range = normalize_peak_range(10.0, -2.0, 99.0);
        assert_eq!(range.start, 0.0);
        assert_eq!(range.end, 10.0);
        assert_eq!(range.duration, 10.0);

        let empty = normalize_peak_range(10.0, 5.0, 2.0);
        assert_eq!(empty.start, 5.0);
        assert_eq!(empty.end, 5.0);
    }

    #[test]
    fn peaks_track_extremes_per_bucket() {
        let mut peaks = PeakAccumulator::new(0.0, 1.0, 10, 2);
        let samples = [-1.0, 1.0, -0.5, 0.5, 0.25, -0.25];
        peaks.push_interleaved(&samples, 1, 0.0);
        let values = peaks.finish();
        assert_eq!(values, vec![-1.0, 1.0, -0.25, -0.25]);
    }
}
