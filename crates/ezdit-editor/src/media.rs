//! Media-hook types the timeline consumes (thumbnails/peaks from the media engine).
#[derive(Clone, Debug, Default, PartialEq)]
/// Normalised waveform peaks.
pub struct WaveformData {
    /// Normalised amplitude per bucket.
    pub peaks: Vec<f64>,
}
/// Converts interleaved min/max PCM peaks into one positive amplitude per bucket.
pub fn from_engine_waveform(peaks: &[f64]) -> WaveformData {
    let (pairs, tail) = peaks.as_chunks::<2>();
    WaveformData {
        peaks: pairs
            .iter()
            .map(|p| p[0].abs().max(p[1].abs()).min(1.0))
            .chain(tail.first().map(|v| v.abs().min(1.0)))
            .collect(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interleaved_min_max_becomes_one_amplitude() {
        let w = from_engine_waveform(&[0.2, 0.8, -0.9, 0.1, -0.3]);
        assert_eq!(w.peaks.len(), 3);
        assert!(
            (w.peaks[0] - 0.8).abs() < 1e-9
                && (w.peaks[1] - 0.9).abs() < 1e-9
                && (w.peaks[2] - 0.3).abs() < 1e-9
        );
    }
}
