#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Golden fixtures ported from the TypeScript media math.
use ezdit_core::AssetId;
use ezdit_media::filmstrip_math::plan_filmstrip_times;
use ezdit_media::frame_math::{
    clamp_time, estimate_frame_bytes, frame_covers, frame_key, plan_prefetch_times,
};
use ezdit_media::waveform_math::{PeakAccumulator, default_peak_buckets, normalize_peak_range};
use serde_json::Value;
use std::path::Path;
fn golden(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/golden")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}
fn floats(values: &Value) -> Vec<f64> {
    values
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}
#[test]
fn media_math_cases() {
    {
        let fixture = golden("media-frameMath.json");
        let cases = fixture.as_array().unwrap();
        assert_eq!(
            estimate_frame_bytes(1920, 1080),
            cases[0]["output"][0].as_u64().unwrap() as usize
        );
        assert_eq!(estimate_frame_bytes(0, 0), 1);
        let covers = &cases[1];
        let frame = &covers["input"]["frame"];
        let span = ezdit_media::frame_math::FrameSpan {
            timestamp: frame["timestamp"].as_f64().unwrap(),
            duration: frame["duration"].as_f64().unwrap(),
        };
        for (index, time) in covers["input"]["times"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            assert_eq!(
                frame_covers(span, time.as_f64().unwrap()),
                covers["output"][index].as_bool().unwrap()
            );
        }
        assert_eq!(clamp_time(-2.0, 10.0), 0.0);
        assert!((clamp_time(20.0, 10.0) - 9.9999).abs() < 1e-9);
        assert_eq!(clamp_time(5.0, 10.0), 5.0);
        let expected = cases[2]["output"]["prefetch"].as_array().unwrap();
        for (value, expected) in plan_prefetch_times(1.0 / 30.0, 30.0, 3)
            .iter()
            .zip(expected)
        {
            assert!((value - expected.as_f64().unwrap()).abs() < 1e-5);
        }
        assert_eq!(frame_key(&AssetId::from("a"), 1.000_000_1), "a#1000000");
    }
    {
        let fixture = golden("media-filmstripMath.json");
        let cases = fixture.as_array().unwrap();
        assert_eq!(
            plan_filmstrip_times(10.0, None, None),
            floats(&cases[0]["output"])
        );
        assert_eq!(
            plan_filmstrip_times(10.0, Some(4), None),
            floats(&cases[1]["output"])
        );
        assert_eq!(
            plan_filmstrip_times(3600.0, None, None).len(),
            cases[3]["output"]["maxFrames"].as_u64().unwrap() as usize
        );
        assert_eq!(plan_filmstrip_times(0.0, None, None), vec![0.0]);
    }
    {
        let fixture = golden("media-waveformMath.json");
        let cases = fixture.as_array().unwrap();
        let range = normalize_peak_range(10.0, -2.0, 20.0);
        assert_eq!((range.start, range.end), (0.0, 10.0));
        let empty = normalize_peak_range(10.0, 4.0, 2.0);
        assert_eq!((empty.start, empty.end, empty.duration), (4.0, 4.0, 0.0));
        for (duration, expected) in [0.0, 1.0, 10.0, 10_000.0]
            .into_iter()
            .zip(cases[1]["output"]["counts"].as_array().unwrap())
        {
            assert_eq!(
                default_peak_buckets(duration),
                expected.as_u64().unwrap() as usize
            );
        }
        let mut accumulator = PeakAccumulator::new(0.0, 1.0, 10, 4);
        accumulator.push_interleaved(&[1.0, -1.0, 0.5, -0.5], 1, 0.0);
        let peaks = accumulator.finish();
        assert_eq!(peaks.len(), 8);
        assert_eq!(&peaks[0..2], &[-1.0, 1.0]);
        assert_eq!(&peaks[2..4], &[-0.5, -0.5]);
    }
}
