//! Idle speed-up: compress inactive, speech-free stretches into a [`SpeedMap`](crate::SpeedMap).
use crate::types::{clamp, smoothstep};
use crate::{SegPrefix, SpeechSpan, SpeedMap, SpeedSegment};
use ezdit_core::{TelemetryEvent, TelemetryTrack};
value_struct! {
    SpeedupOptions; "Tuning for [`plan_speed_segments`]."; default;
    #[derive(Clone, Debug, PartialEq)];
    "Speech ranges, already known (e.g. from Whisper or [`detect_speech_ranges`])." speech: Vec<SpeechSpan> = Vec::new();
    "Explicit recording duration, seconds." end_time: Option<f64> = None;
    "Activity events closer than this belong to the same burst (default `0.5` s)." activity_gap: f64 = 0.5;
    "Shortest idle gap worth speeding up, after padding." min_inactive: f64 = 2.0;
    "Real-time padding kept at both ends of a speed segment." padding: f64 = 0.25;
    "Real-time guard kept at the start and end of the recording." edge_guard: f64 = 0.4;
    "Slowest compression factor." min_speed: f64 = 4.0;
    "Fastest compression factor." max_speed: f64 = 8.0;
    "Ramp length inside each speed segment, seconds." ramp: f64 = 0.35;
}
value_struct! {
    VadOptions; "Tuning for [`detect_speech_ranges`]."; default;
    #[derive(Clone, Copy, Debug, PartialEq)];
    "Analysis window, seconds." window: f64 = 0.03;
    "RMS threshold for speech (linear, `0.02` ≈ −34 dBFS)." threshold: f64 = 0.02;
    "Shortest accepted speech run, seconds." min_speech: f64 = 0.25;
    "Silence required to close a speech run, seconds." min_silence: f64 = 0.3;
    "Speech runs closer than this are merged, seconds." merge_gap: f64 = 0.3;
    "Padding added to each side, seconds." padding: f64 = 0.05;
}
value_struct! {
    SpeechRange; "A simple `[start, end]` range in seconds.";
    #[derive(Clone, Copy, Debug, PartialEq)];
    "Range start, seconds." start: f64; "Range end, seconds." end: f64;
}
fn normalize_spans(spans: &[SpeechSpan]) -> Vec<SpeechRange> {
    let mut ranges = Vec::with_capacity(spans.len());
    for span in spans {
        let (start, end) = span.range();
        if !start.is_finite() || !end.is_finite() || end <= start {
            continue;
        }
        ranges.push(SpeechRange {
            start: start.max(0.0),
            end,
        });
    }
    ranges.sort_by(|a, b| a.start.total_cmp(&b.start));
    ranges
}
fn merge_ranges(ranges: &mut [SpeechRange], join_gap: f64) -> Vec<SpeechRange> {
    let mut merged: Vec<SpeechRange> = Vec::with_capacity(ranges.len());
    for range in ranges.iter() {
        if let Some(last) = merged.last_mut()
            && range.start - last.end <= join_gap
        {
            last.end = last.end.max(range.end);
            continue;
        }
        merged.push(*range);
    }
    merged
}
/// Simple RMS energy VAD with hysteresis. Deterministic and allocation-light.
pub fn detect_speech_ranges(
    samples: &[f32],
    sample_rate: Option<f64>,
    options: &VadOptions,
) -> Vec<SpeechRange> {
    let rate = sample_rate.unwrap_or(48_000.0).max(1.0);
    if samples.is_empty() {
        return Vec::new();
    }
    let window = options.window.max(0.01);
    let threshold = options.threshold.max(1e-5);
    let low = threshold * 0.6;
    let min_speech = options.min_speech.max(0.0);
    let min_silence = options.min_silence.max(0.05);
    let merge_gap = options.merge_gap.max(0.0);
    let padding = options.padding.max(0.0);
    let window_samples = ((window * rate).round() as usize).max(1);
    let hop_samples = ((0.02 * rate).round() as usize).max(1);
    let hop = hop_samples as f64 / rate;
    let duration = samples.len() as f64 / rate;
    let mut ranges: Vec<SpeechRange> = Vec::new();
    let mut speaking = false;
    let mut start = 0.0_f64;
    let mut quiet_run = 0_usize;
    let mut quiet_start = 0.0_f64;
    // Squared-energy sums per hop-sized block: a window starting at any hop
    // boundary is whole blocks plus at most one partial tail block, so each
    // window sum stays exact while costing ~24 KB at 60 s/48 kHz instead of a
    // per-sample prefix array (23 MB).
    let square = |value: &f32| f64::from(*value) * f64::from(*value);
    let blocks: Vec<f64> = samples
        .chunks(hop_samples)
        .map(|chunk| chunk.iter().map(square).sum())
        .collect();
    let mut offset = 0_usize;
    while offset + window_samples <= samples.len() {
        let end = offset + window_samples;
        let mut sum = 0.0_f64;
        let mut pos = offset;
        while pos < end {
            let block = pos / hop_samples;
            let block_end = ((block + 1) * hop_samples).min(samples.len());
            let take = block_end.min(end);
            sum += if pos == block * hop_samples && take == block_end {
                blocks[block]
            } else {
                samples[pos..take].iter().map(square).sum()
            };
            pos = take;
        }
        let rms = (sum / window_samples as f64).sqrt();
        let t = offset as f64 / rate;
        if !speaking {
            if rms >= threshold {
                speaking = true;
                start = t;
                quiet_run = 0;
            }
        } else if rms >= low {
            quiet_run = 0;
        } else {
            if quiet_run == 0 {
                quiet_start = t;
            }
            quiet_run += 1;
            if quiet_run as f64 * hop >= min_silence {
                if quiet_start - start >= min_speech {
                    ranges.push(SpeechRange {
                        start,
                        end: quiet_start,
                    });
                }
                speaking = false;
                quiet_run = 0;
            }
        }
        offset += hop_samples;
    }
    if speaking {
        let end = duration;
        if end - start >= min_speech {
            ranges.push(SpeechRange { start, end });
        }
    }
    let mut padded: Vec<SpeechRange> = ranges
        .into_iter()
        .map(|range| SpeechRange {
            start: (range.start - padding).max(0.0),
            end: (range.end + padding).min(duration),
        })
        .collect();
    merge_ranges(&mut padded, merge_gap)
}
fn collect_activity_times(track: &TelemetryTrack) -> Vec<f64> {
    let mut times: Vec<f64> = track
        .events
        .iter()
        .filter(|event| {
            matches!(
                event,
                TelemetryEvent::Move { .. }
                    | TelemetryEvent::Down { .. }
                    | TelemetryEvent::Up { .. }
                    | TelemetryEvent::Wheel { .. }
                    | TelemetryEvent::Key { .. }
            )
        })
        .map(TelemetryEvent::time)
        .filter(|t| t.is_finite())
        .collect();
    times.sort_by(f64::total_cmp);
    times
}
fn activity_ranges(times: &[f64], join_gap: f64, duration: f64) -> Vec<SpeechRange> {
    let mut points: Vec<SpeechRange> = times
        .iter()
        .filter(|&&t| (0.0..=duration).contains(&t))
        .map(|&t| SpeechRange { start: t, end: t })
        .collect();
    merge_ranges(&mut points, join_gap)
}
fn pick_speed(duration: f64, min_speed: f64, max_speed: f64) -> f64 {
    let low = min_speed.min(max_speed).max(1.0);
    let high = max_speed.max(low);
    if high <= low {
        return low;
    }
    let middle = high.min(6.0_f64.max(low));
    if duration >= 7.0 {
        high
    } else if duration >= 3.5 {
        middle
    } else {
        low
    }
}
/// Plans speed segments from a telemetry track and known speech ranges.
pub fn plan_speed_segments(track: &TelemetryTrack, options: &SpeedupOptions) -> Vec<SpeedSegment> {
    let duration = crate::track_duration(track, options.end_time);
    if duration <= 0.0 {
        return Vec::new();
    }
    let activity_gap = options.activity_gap.max(0.0);
    let min_inactive = options.min_inactive.max(0.1);
    let padding = options.padding.max(0.0);
    let edge_guard = options.edge_guard.max(0.0);
    let min_speed = options.min_speed.max(1.0);
    let max_speed = options.max_speed.max(min_speed);
    let ramp = options.ramp.max(0.0);
    let times = collect_activity_times(track);
    let mut active = activity_ranges(&times, activity_gap, duration);
    active.extend(normalize_spans(&options.speech));
    active.sort_by(|a, b| a.start.total_cmp(&b.start));
    let active = merge_ranges(&mut active, 0.0);
    let limit_start = duration.min(edge_guard);
    let limit_end = (duration - edge_guard).max(limit_start);
    let mut segments: Vec<SpeedSegment> = Vec::new();
    let mut emit_gap = |gap_start: f64, gap_end: f64| {
        let (start, end) = (gap_start + padding, gap_end - padding);
        if end - start >= min_inactive {
            let ramp_len = ramp.min((end - start) * 0.25);
            segments.push(SpeedSegment {
                id: format!("speed-{}", segments.len()),
                start,
                end,
                speed: pick_speed(end - start, min_speed, max_speed),
                ramp_in: ramp_len,
                ramp_out: ramp_len,
            });
        }
    };
    let mut cursor = limit_start;
    for range in &active {
        if range.start > cursor {
            emit_gap(cursor, range.start.min(limit_end));
        }
        cursor = cursor.max(range.end);
        if cursor >= limit_end {
            break;
        }
    }
    if cursor < limit_end {
        emit_gap(cursor, limit_end);
    }
    segments
}
// 8-point Gauss–Legendre nodes/weights on [-1, 1] for the smooth 1/speed integral.
const GAUSS: [(f64, f64); 8] = [
    (-0.960_289_856_5, 0.101_228_536),
    (-0.796_666_477_4, 0.222_381_034_5),
    (-0.525_532_409_9, 0.313_706_645_9),
    (-0.183_434_642_5, 0.362_683_783_4),
    (0.183_434_642_5, 0.362_683_783_4),
    (0.525_532_409_9, 0.313_706_645_9),
    (0.796_666_477_4, 0.222_381_034_5),
    (0.960_289_856_5, 0.101_228_536),
];
fn speed_inside(segment: &SpeedSegment, t: f64) -> f64 {
    let length = segment.end - segment.start;
    if length <= 0.0 {
        return 1.0;
    }
    let local = t - segment.start;
    if segment.ramp_in > 0.0 && local < segment.ramp_in {
        return 1.0 + (segment.speed - 1.0) * smoothstep(local / segment.ramp_in);
    }
    if segment.ramp_out > 0.0 && local > length - segment.ramp_out {
        return 1.0 + (segment.speed - 1.0) * smoothstep((length - local) / segment.ramp_out);
    }
    segment.speed
}
fn integrate_inverse(segment: &SpeedSegment, from: f64, to: f64) -> f64 {
    if to <= from {
        return 0.0;
    }
    let half = (to - from) / 2.0;
    let middle = (from + to) / 2.0;
    let mut sum = 0.0;
    for &(node, weight) in &GAUSS {
        sum += weight / speed_inside(segment, middle + half * node);
    }
    sum * half
}
fn ramp_bounds(segment: &SpeedSegment) -> (f64, f64) {
    let length = segment.end - segment.start;
    let ramp_in = segment.ramp_in.min(length);
    let ramp_out = segment.ramp_out.min(length - ramp_in);
    (ramp_in, length - ramp_out)
}
fn partial_fast(segment: &SpeedSegment, parts: &SegPrefix, t: f64) -> f64 {
    let length = segment.end - segment.start;
    let local = clamp(t - segment.start, 0.0, length);
    let (ramp_in, flat_end) = ramp_bounds(segment);
    if local <= ramp_in {
        integrate_inverse(segment, segment.start, segment.start + local)
    } else if local <= flat_end {
        parts.ramp_in_out + (local - ramp_in) / segment.speed.max(1.0)
    } else {
        parts.flat_out + integrate_inverse(segment, segment.start + flat_end, segment.start + local)
    }
}
fn invert_integral<F: Fn(f64) -> f64>(
    value_at: F,
    segment: &SpeedSegment,
    lo: f64,
    hi: f64,
    target: f64,
) -> f64 {
    if hi <= lo {
        return lo;
    }
    let (mut lo, mut hi) = (lo, hi);
    let mut x = (lo + hi) / 2.0;
    for _ in 0..80 {
        let fx = value_at(x);
        if fx < target {
            lo = x;
        } else {
            hi = x;
        }
        if hi - lo <= 1e-11 * (1.0 + hi.abs()) {
            break;
        }
        let slope = 1.0 / speed_inside(segment, segment.start + x);
        let newton = x + (target - fx) / slope;
        x = if newton > lo && newton < hi {
            newton
        } else {
            (lo + hi) / 2.0
        };
    }
    (lo + hi) / 2.0
}
fn invert_segment(segment: &SpeedSegment, parts: &SegPrefix, delta: f64) -> f64 {
    let (ramp_in, flat_end) = ramp_bounds(segment);
    let length = segment.end - segment.start;
    let local = if delta <= parts.ramp_in_out {
        invert_integral(
            |local| integrate_inverse(segment, segment.start, segment.start + local),
            segment,
            0.0,
            ramp_in.max(0.0),
            delta,
        )
    } else if delta <= parts.flat_out {
        ramp_in + (delta - parts.ramp_in_out) * segment.speed.max(1.0)
    } else {
        invert_integral(
            |local| {
                parts.flat_out
                    + integrate_inverse(segment, segment.start + flat_end, segment.start + local)
            },
            segment,
            flat_end,
            length,
            delta,
        )
    };
    segment.start + local
}
fn sanitize_segments(segments: &[SpeedSegment], total_duration: f64) -> Vec<SpeedSegment> {
    let mut sorted: Vec<&SpeedSegment> = segments.iter().collect();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    let nonneg = |v: f64| if v.is_finite() { v.max(0.0) } else { 0.0 };
    let mut clean = Vec::with_capacity(sorted.len());
    let mut previous_end = 0.0_f64;
    for segment in sorted {
        if !segment.start.is_finite() || !segment.end.is_finite() {
            continue;
        }
        let start = clamp(segment.start.max(previous_end), 0.0, total_duration);
        let end = clamp(segment.end, 0.0, total_duration);
        if end - start <= 0.01 {
            continue;
        }
        let length = end - start;
        let (mut ramp_in, mut ramp_out) = (nonneg(segment.ramp_in), nonneg(segment.ramp_out));
        if ramp_in + ramp_out > length {
            let factor = length / (ramp_in + ramp_out);
            ramp_in *= factor;
            ramp_out *= factor;
        }
        let id = if segment.id.is_empty() {
            format!("speed-{}", clean.len())
        } else {
            segment.id.clone()
        };
        let speed = if segment.speed.is_finite() {
            segment.speed.max(1.0)
        } else {
            1.0
        };
        clean.push(SpeedSegment {
            id,
            start,
            end,
            speed,
            ramp_in,
            ramp_out,
        });
        previous_end = end;
    }
    clean
}
/// Builds the pure time map. Segments are sanitized, overlap is clipped, ramps are fitted inside
pub fn create_speed_map(segments: &[SpeedSegment], total_duration: f64) -> SpeedMap {
    let total = if total_duration.is_finite() {
        total_duration.max(0.0)
    } else {
        0.0
    };
    let clean = sanitize_segments(segments, total);
    let mut output_cursor = 0.0_f64;
    let mut source_cursor = 0.0_f64;
    let mut prefix = Vec::with_capacity(clean.len());
    for segment in &clean {
        output_cursor += (segment.start - source_cursor).max(0.0);
        let (ramp_in, flat_end) = ramp_bounds(segment);
        let ramp_in_out = if ramp_in > 0.0 {
            integrate_inverse(segment, segment.start, segment.start + ramp_in)
        } else {
            0.0
        };
        let parts = SegPrefix {
            out_start: output_cursor,
            out_len: integrate_inverse(segment, segment.start, segment.end),
            ramp_in_out,
            flat_out: ramp_in_out + (flat_end - ramp_in).max(0.0) / segment.speed.max(1.0),
        };
        output_cursor += parts.out_len;
        prefix.push(parts);
        source_cursor = segment.end;
    }
    let output_duration = output_cursor + (total - source_cursor);
    SpeedMap {
        segments: clean,
        total_duration: total,
        output_duration: output_duration.max(0.0),
        prefix,
    }
}
impl crate::SpeedMap {
    /// Playback rate at a source time.
    pub fn speed_at(&self, time: f64) -> f64 {
        let total = self.total_duration;
        if time.is_nan() || time < 0.0 || time > total {
            return 1.0;
        }
        if !self.prefix_valid() {
            return self.rebuilt().speed_at(time);
        }
        // First segment not yet ended; the scan's first-match semantics on sorted segments.
        let index = self.segments.partition_point(|segment| segment.end < time);
        match self.segments.get(index) {
            Some(segment) if time >= segment.start => speed_inside(segment, time),
            _ => 1.0,
        }
    }
    fn rebuilt(&self) -> SpeedMap {
        create_speed_map(&self.segments, self.total_duration)
    }
    /// Maps source seconds to output seconds.
    pub fn source_to_output(&self, time: f64) -> f64 {
        if time.is_nan() || time <= 0.0 {
            return 0.0;
        }
        if !self.prefix_valid() {
            return self.rebuilt().source_to_output(time);
        }
        self.fast_source_to_output(time)
    }
    /// Maps output seconds back to source seconds.
    pub fn output_to_source(&self, time: f64) -> f64 {
        if time.is_nan() || time <= 0.0 {
            return 0.0;
        }
        let total = self.total_duration;
        if time >= self.output_duration {
            return total;
        }
        if !self.prefix_valid() {
            return self.rebuilt().output_to_source(time);
        }
        if self.segments.is_empty() {
            return time.min(total);
        }
        let index = self.prefix.partition_point(|parts| parts.out_start <= time);
        if index == 0 {
            return time;
        }
        let (segment, parts) = (&self.segments[index - 1], &self.prefix[index - 1]);
        let out_end = parts.out_start + parts.out_len;
        if time > out_end {
            return segment.end + (time - out_end);
        }
        invert_segment(segment, parts, time - parts.out_start)
    }
    fn fast_source_to_output(&self, time: f64) -> f64 {
        let index = self
            .segments
            .partition_point(|segment| segment.start <= time);
        if index == 0 {
            return time;
        }
        let (segment, parts) = (&self.segments[index - 1], &self.prefix[index - 1]);
        if time <= segment.end {
            parts.out_start + partial_fast(segment, parts, time)
        } else {
            parts.out_start + parts.out_len + (time - segment.end)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::test_support::{
        achk, assert_case, case, cases, key_event, sweep, telemetry, tone_bursts, value_of,
    };
    use serde_json::json;
    fn seg(id: &str, start: f64, end: f64, speed: f64, ramp: f64) -> SpeedSegment {
        serde_json::from_value(serde_json::json!({"id": id, "start": start, "end": end, "speed": speed, "rampIn": ramp, "rampOut": ramp})).expect("segment")
    }
    #[test]
    fn speech_segments_and_map_cases() {
        let fixture = cases("autoedit-idleSpeedup");
        let expected = &case(&fixture, "detectSpeechRanges")["output"];
        let ranges = |rs: &[SpeechRange]| {
            json!(
                rs.iter()
                    .map(|r| json!({ "start": r.start, "end": r.end }))
                    .collect::<Vec<_>>()
            )
        };
        let burst_opts = VadOptions {
            min_speech: 0.2,
            min_silence: 0.2,
            ..VadOptions::default()
        };
        let merged_opts = VadOptions {
            min_speech: 0.2,
            min_silence: 0.15,
            merge_gap: 0.3,
            ..VadOptions::default()
        };
        let runs: Vec<(&str, Vec<f32>, VadOptions)> = vec![
            ("burst", tone_bursts(&[(1.0, 1.5)], 3.0, 1000.0), burst_opts),
            ("silence", vec![0.0_f32; 3000], VadOptions::default()),
            (
                "merged",
                tone_bursts(&[(1.0, 1.3), (1.5, 1.8)], 3.0, 1000.0),
                merged_opts,
            ),
        ];
        for (label, samples, opts) in runs {
            achk! { ranges(&detect_speech_ranges(&samples, Some(1000.0), &opts)),
            &expected[label], label };
        }
        let fixture = cases("autoedit-idleSpeedup");
        let expected = &case(&fixture, "segments")["output"];
        let options = SpeedupOptions {
            end_time: Some(10.0),
            ..SpeedupOptions::default()
        };
        let segments = plan_speed_segments(&telemetry(sweep(0.1, 0.9, 0.0, 3.0)), &options);
        let map = create_speed_map(&segments, 10.0);
        achk! { value_of(&segments), &expected["segments"], "segments" };
        achk! { value_of(&map), &expected["map"], "map" };
        let mut idle_events = sweep(0.3, 0.3, 0.0, 1.0);
        idle_events.extend(sweep(0.5, 0.5, 6.0, 7.0));
        idle_events.push(key_event(6.2, "a", "KeyA"));
        let idle_segments = plan_speed_segments(&telemetry(idle_events), &options);
        let idle_map = create_speed_map(&idle_segments, 10.0);
        achk! { value_of(&idle_map), &expected["idle"], "idle" };
        let map = create_speed_map(&[seg("speed-0", 1.0, 5.0, 4.0, 0.35)], 6.0);
        for step in 0..=20 {
            let source = f64::from(step) * 0.3;
            let round_trip = map.output_to_source(map.source_to_output(source));
            assert!(
                (round_trip - source).abs() <= 1e-6,
                "drift at {source}: {round_trip}"
            );
        }
        assert!((map.speed_at(3.0) - 4.0).abs() <= 1e-6, "speed_at");
        assert!((map.speed_at(0.0) - 1.0).abs() <= 1e-6, "speed_at start");
        let map = create_speed_map(
            &[seg("a", 1.0, 4.0, 6.0, 0.3), seg("b", 2.0, 8.0, 3.0, 0.2)],
            8.0,
        );
        assert_eq!(map.segments.len(), 2, "overlapping segment is clipped");
        let mut previous = 0.0_f64;
        for step in 0..=80 {
            let output = map.source_to_output(f64::from(step) * 0.1);
            assert!(output >= previous - 1e-9, "not monotonic at {step}");
            previous = output;
        }
    }
}
