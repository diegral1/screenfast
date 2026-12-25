//! Speech-activity detection: adaptive RMS threshold from the recording's noise floor
use crate::{SpeechRange, VadOptions, round_ms};
#[derive(Clone, Copy, Debug)]
struct FrameStats {
    time: f64,
    rms: f64,
    zcr: f64,
}
fn negative(sample: f32) -> bool {
    sample < 0.0 || sample.is_nan()
}
fn frame_stats(
    samples: &[f32],
    sample_rate: u32,
    frame_ms: f64,
    hop_ms: f64,
) -> (Vec<FrameStats>, f64) {
    let rate = f64::from(sample_rate);
    let frame_length = ((frame_ms / 1000.0) * rate).round().max(1.0) as usize;
    let hop_length = ((hop_ms / 1000.0) * rate).round().max(1.0) as usize;
    let frames = (0..samples.len())
        .step_by(hop_length)
        .map(|offset| {
            let window = &samples[offset..(offset + frame_length).min(samples.len())];
            let energy: f64 = window.iter().map(|s| f64::from(*s).powi(2)).sum();
            let crossings = window
                .windows(2)
                .filter(|w| negative(w[0]) != negative(w[1]))
                .count();
            let length = window.len();
            FrameStats {
                time: offset as f64 / rate,
                rms: (energy / length as f64).sqrt(),
                zcr: if length > 1 {
                    crossings as f64 / (length - 1) as f64
                } else {
                    0.0
                },
            }
        })
        .collect();
    (frames, hop_length as f64 / rate)
}
pub(crate) fn merge_ranges(ranges: &[SpeechRange], min_gap_seconds: f64) -> Vec<SpeechRange> {
    let mut merged: Vec<SpeechRange> = Vec::new();
    for range in ranges.iter().copied() {
        if let Some(previous) = merged.last_mut()
            && range.start - previous.end <= min_gap_seconds
        {
            previous.end = previous.end.max(range.end);
            continue;
        }
        merged.push(range);
    }
    merged
}
pub(crate) fn detect_speech(
    samples: &[f32],
    sample_rate: u32,
    options: &VadOptions,
) -> Vec<SpeechRange> {
    if samples.is_empty() || sample_rate == 0 {
        return Vec::new();
    }
    let frame_ms = options.frame_ms.unwrap_or(20.0);
    let hop_ms = options.hop_ms.unwrap_or(10.0);
    let absolute_floor = options.absolute_floor.unwrap_or(0.004);
    let threshold_factor = options.threshold_factor.unwrap_or(3.0);
    let hangover_ms = options.hangover_ms.unwrap_or(220.0);
    let min_speech_ms = options.min_speech_ms.unwrap_or(200.0);
    let min_gap_ms = options.min_gap_ms.unwrap_or(300.0);
    let padding_ms = options.padding_ms.unwrap_or(80.0);
    let max_zcr = options.max_zcr.unwrap_or(0.45);
    let (frames, hop_seconds) = frame_stats(samples, sample_rate, frame_ms, hop_ms);
    if frames.is_empty() {
        return Vec::new();
    }
    // One sort serves both percentiles.
    let mut rms: Vec<f64> = frames.iter().map(|frame| frame.rms).collect();
    rms.sort_by(f64::total_cmp);
    let pick =
        |fraction: f64| rms[((fraction * rms.len() as f64).floor() as usize).min(rms.len() - 1)];
    let noise_floor = 1e-5_f64.max(pick(0.1));
    let loud_level = pick(0.9);
    // A clip with no silence at all has a noise floor that looks loud; fall back
    // to a level relative to its own loud frames.
    let has_silence = loud_level > 0.0 && noise_floor < loud_level * 0.25;
    let enter_threshold = if has_silence {
        (noise_floor * threshold_factor)
            .max(absolute_floor)
            .min(loud_level * 0.6)
    } else {
        (loud_level * 0.15).max(absolute_floor)
    };
    let exit_threshold = (absolute_floor * 0.6).max(enter_threshold * 0.55);
    let hangover_frames = ((hangover_ms / hop_ms).round() as usize).max(1);
    let (mut raw, mut in_speech, mut start, mut silence_frames) = (Vec::new(), false, 0.0, 0_usize);
    for frame in &frames {
        let threshold = if in_speech {
            exit_threshold
        } else {
            enter_threshold
        };
        let active =
            frame.rms >= threshold && (frame.zcr <= max_zcr || frame.rms >= enter_threshold * 2.5);
        if active {
            silence_frames = 0;
            if !in_speech {
                in_speech = true;
                start = frame.time;
            }
        } else if in_speech {
            silence_frames += 1;
            if silence_frames >= hangover_frames {
                let end = frame.time - (silence_frames - 1) as f64 * hop_seconds;
                if end > start {
                    raw.push(SpeechRange { start, end });
                }
                in_speech = false;
            }
        }
    }
    if in_speech && let Some(last) = frames.last() {
        raw.push(SpeechRange {
            start,
            end: last.time + hop_seconds,
        });
    }
    let duration = samples.len() as f64 / f64::from(sample_rate);
    let mut padded: Vec<SpeechRange> = raw
        .into_iter()
        .filter(|range| range.end - range.start >= min_speech_ms / 1000.0)
        .map(|range| SpeechRange {
            start: (range.start - padding_ms / 1000.0).max(0.0),
            end: (range.end + padding_ms / 1000.0).min(duration),
        })
        .collect();
    padded.sort_by(|left, right| left.start.total_cmp(&right.start));
    merge_ranges(&padded, min_gap_ms / 1000.0)
        .into_iter()
        .map(|range| SpeechRange {
            start: round_ms(range.start),
            end: round_ms(range.end),
        })
        .collect()
}
/// Complement of speech, filtered to real idle stretches. Auto-edit uses these
pub fn detect_idle(
    samples: &[f32],
    sample_rate: u32,
    options: &VadOptions,
    min_idle_ms: Option<f64>,
) -> Vec<SpeechRange> {
    if samples.is_empty() || sample_rate == 0 {
        return Vec::new();
    }
    let duration = samples.len() as f64 / f64::from(sample_rate);
    let min_idle = min_idle_ms.unwrap_or(500.0) / 1000.0;
    let (mut idle, mut cursor) = (Vec::new(), 0.0);
    let push_idle = |idle: &mut Vec<SpeechRange>, start: f64, end: f64| {
        if end - start >= min_idle {
            idle.push(SpeechRange {
                start: round_ms(start),
                end: round_ms(end),
            });
        }
    };
    for range in detect_speech(samples, sample_rate, options) {
        push_idle(&mut idle, cursor, range.start);
        cursor = cursor.max(range.end);
    }
    push_idle(&mut idle, cursor, duration);
    idle
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::test_support::{golden, golden_case};
    use serde_json::Value;
    const SR: u32 = 16_000;
    fn tone(seconds: f64, amplitude: f32, frequency: f32, rate: u32) -> Vec<f32> {
        let len = (seconds * f64::from(rate)).round() as usize;
        (0..len)
            .map(|i| (std::f32::consts::TAU * frequency * i as f32 / rate as f32).sin() * amplitude)
            .collect()
    }
    fn silence(seconds: f64, rate: u32) -> Vec<f32> {
        vec![0.0; (seconds * f64::from(rate)).round() as usize]
    }
    fn noise(seconds: f64, amplitude: f32, rate: u32) -> Vec<f32> {
        let len = (seconds * f64::from(rate)).round() as usize;
        let mut seed: i64 = 123_456_789;
        (0..len)
            .map(|_| {
                seed = (seed * 1_103_515_245 + 12_345) % 2_147_483_648;
                ((seed as f64 / 2_147_483_648.0) * 2.0 - 1.0) as f32 * amplitude
            })
            .collect()
    }
    fn concat(parts: &[Vec<f32>]) -> Vec<f32> {
        parts.iter().flatten().copied().collect()
    }
    fn sil(seconds: f64) -> Vec<f32> {
        silence(seconds, SR)
    }
    fn ton(seconds: f64) -> Vec<f32> {
        tone(seconds, 0.3, 220.0, SR)
    }
    fn ranges(value: &Value) -> Vec<SpeechRange> {
        serde_json::from_value(value.clone()).expect("ranges")
    }
    #[test]
    fn golden_cases() {
        let fixture = golden("ml-vad.json");
        let output = &golden_case(&fixture, "detectSpeech")["output"];
        let default = VadOptions::default();
        let phrases = concat(&[sil(0.3), ton(0.5), sil(0.6), ton(0.4), sil(0.3)]);
        let other = concat(&[
            silence(0.2, 48_000),
            tone(0.5, 0.3, 180.0, 48_000),
            silence(0.2, 48_000),
        ]);
        let blip = concat(&[sil(0.2), ton(0.05), sil(0.5)]);
        let merged = concat(&[sil(0.2), ton(0.4), sil(0.25), ton(0.4), sil(0.2)]);
        let cases = [
            ("silence", detect_speech(&silence(2.0, SR), SR, &default)),
            ("noise", detect_speech(&noise(2.0, 0.001, SR), SR, &default)),
            ("phrases", detect_speech(&phrases, SR, &default)),
            ("blip", detect_speech(&blip, SR, &default)),
            ("merged", detect_speech(&merged, SR, &default)),
            ("otherRate", detect_speech(&other, 48_000, &default)),
        ];
        for (name, actual) in cases {
            assert_eq!(actual, ranges(&output[name]), "case {name}");
        }
        assert!(detect_speech(&[], SR, &default).is_empty());
        let audio = concat(&[sil(0.4), ton(0.4), sil(0.8), ton(0.4), sil(0.4)]);
        assert_eq!(
            detect_idle(&audio, SR, &VadOptions::default(), Some(200.0)),
            ranges(&golden_case(&fixture, "detectIdle")["output"]["idle"])
        );
    }
}
