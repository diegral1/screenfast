//! Golden fixtures shared with the TypeScript reference (`fixtures/golden/telemetry-*.json`).
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]
use ezdit_telemetry::{
    CapturedSurface, CompanionDisplay, CompanionEvent, FusionOptions, MonitorGeometry,
    VisionSample, fuse_track, normalize_point, resolve_monitor,
};
use serde_json::{Value, json};
use std::path::PathBuf;
fn fixture(name: &str) -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/golden")
        .join(format!("{name}.json"));
    let t =
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()));
    serde_json::from_str(&t).unwrap_or_else(|e| panic!("cannot parse {}: {e}", p.display()))
}
fn assert_number(actual: &Value, expected: &Value) {
    match (actual.as_f64(), expected.as_f64()) {
        (Some(a), Some(e)) => assert!((a - e).abs() <= 1e-6, "value {a} != fixture {e}"),
        _ => assert_eq!(actual, expected, "value shape differs from fixture"),
    }
}
fn assert_events(actual: &Value, expected: &Value) {
    let (actual, expected) = (
        actual.as_array().expect("actual"),
        expected.as_array().expect("expected"),
    );
    assert_eq!(actual.len(), expected.len(), "event list length");
    for (a, e) in actual.iter().zip(expected) {
        assert_eq!(a["kind"], e["kind"], "event kind");
        for key in ["t", "x", "y", "dx", "dy"] {
            if !e.get(key).is_none_or(Value::is_null) {
                assert_number(&a[key], &e[key]);
            }
        }
        for key in ["button", "shape"] {
            if let Some(v) = e.get(key).filter(|v| !v.is_null()) {
                assert_eq!(&a[key], v, "{key} differs");
            }
        }
    }
}
fn geometry(v: &Value) -> MonitorGeometry {
    serde_json::from_value(v.clone()).expect("geometry")
}
struct Mulberry32(i32);
impl Mulberry32 {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5_u32 as i32);
        let s = self.0 as u32;
        let mut t = (s ^ (s >> 15)).wrapping_mul(1 | s);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}
fn truth(t: f64) -> (f64, f64) {
    (0.2 + 0.05 * t, 0.35 + 0.028 * t)
}
fn relative_path(duration: f64) -> Vec<CompanionEvent> {
    let mut events = Vec::new();
    let mut t = 0.01;
    while t < duration {
        let (fx, fy) = truth(t - 0.01);
        let (tx, ty) = truth(t);
        let rel: CompanionEvent = serde_json::from_value(json!({"kind": "rel", "t": t, "dx": (tx - fx) * 1280.0 * 1.06, "dy": (ty - fy) * 720.0 * 1.06})).expect("rel");
        events.push(rel);
        t += 0.01;
    }
    events
}
fn vision_path(duration: f64, seed: i32, noise: f64) -> Vec<VisionSample> {
    let mut random = Mulberry32(seed);
    let mut samples = Vec::new();
    let mut t = 0.0;
    while t < duration {
        let (x, y) = truth(t);
        let sample: VisionSample = serde_json::from_value(json!({"t": t, "x": x + (random.next() - 0.5) * noise, "y": y + (random.next() - 0.5) * noise, "confidence": 0.9, "shape": "arrow"})).expect("sample");
        samples.push(sample);
        t += 1.0 / 30.0;
    }
    samples
}
fn summary(result: &ezdit_telemetry::FusionResult) -> Value {
    let events = &result.events;
    let pick = |ev: &[ezdit_core::TelemetryEvent]| {
        ev.iter()
            .map(|e| serde_json::to_value(e).expect("event"))
            .collect::<Vec<_>>()
    };
    let first = pick(&events[..events.len().min(4)]);
    let last = pick(&events[events.len().saturating_sub(4)..]);
    let down = events
        .iter()
        .find(|e| matches!(e, ezdit_core::TelemetryEvent::Down { .. }))
        .map(|e| serde_json::to_value(e).expect("event"));
    serde_json::json!({ "count": events.len(), "first": first, "last": last, "down": down })
}
#[test]
fn telemetry_golden_cases() {
    {
        let cases = fixture("telemetry-screenMap");
        let (normalize, input) = (&cases[0], &cases[0]["input"]);
        let monitor = geometry(&input["monitor"]);
        let points = normalize["output"]["points"].as_array().expect("points");
        for (index, point) in input["points"]
            .as_array()
            .expect("input points")
            .iter()
            .enumerate()
        {
            let expected = &points[index];
            match (point[0].as_f64(), point[1].as_f64()) {
                (Some(x), Some(y)) => match normalize_point(x, y, &monitor) {
                    Some(a) => {
                        assert!(!expected.is_null(), "point {index} should be outside");
                        assert_number(&Value::from(a.x), &expected["x"]);
                        assert_number(&Value::from(a.y), &expected["y"]);
                    }
                    None => assert!(expected.is_null(), "point {index} should normalize"),
                },
                _ => assert!(expected.is_null(), "non-finite point {index} must be null"),
            }
        }
        let zero_w = geometry(&json!({"x": 0.0, "y": 0.0, "width": 0.0, "height": 100.0}));
        assert!(normalize_point(100.0, 100.0, &zero_w).is_none());
        let resolve = &cases[1];
        let displays: Vec<CompanionDisplay> = resolve["input"]["displays"]
            .as_array()
            .expect("displays")
            .iter()
            .map(|d| serde_json::from_value(d.clone()).expect("display"))
            .collect();
        let output = &resolve["output"];
        let surface = |w: u32, h: u32| CapturedSurface {
            width: w,
            height: h,
        };
        let checks = [
            (
                "second",
                resolve_monitor(&displays, Some(surface(1280, 800))),
            ),
            (
                "first",
                resolve_monitor(&displays, Some(surface(1920, 1080))),
            ),
            ("empty", resolve_monitor(&[], Some(surface(800, 600)))),
        ];
        for (name, actual) in checks {
            let a = actual.expect("monitor");
            let got = json!({"x": a.x, "y": a.y, "width": a.width, "height": a.height});
            for key in ["x", "y", "width", "height"] {
                assert_number(&got[key], &output[name][key]);
            }
        }
        let retina: CompanionDisplay = serde_json::from_value(
            json!({"x": 0.0, "y": 0.0, "width": 1440.0, "height": 900.0, "scale": 2.0}),
        )
        .expect("retina");
        assert_number(
            &Value::from(
                resolve_monitor(&[retina], Some(surface(2880, 1800)))
                    .expect("retina")
                    .width,
            ),
            &output["retina"]["width"],
        );
        assert!(resolve_monitor(&[], None).is_none());
        assert!(resolve_monitor(&displays[1..], None).is_some());
    }
    {
        let cases = fixture("telemetry-fuse");
        let mut inputs = relative_path(0.6);
        for t in [0.3, 0.38] {
            let down: CompanionEvent =
                serde_json::from_value(json!({"kind": "down", "t": t, "button": "left"}))
                    .expect("down");
            inputs.push(down);
        }
        let options = FusionOptions {
            width: 1280,
            height: 720,
            ..Default::default()
        };
        let fused = fuse_track(&inputs, &vision_path(0.6, 7, 0.003), options);
        let relative_only = fuse_track(&inputs, &[], options);
        for (result, case) in [(&fused, &cases[0]), (&relative_only, &cases[1])] {
            let output = &case["output"];
            let actual = summary(result);
            assert_eq!(
                actual["count"].as_u64(),
                output["events"]["count"].as_u64(),
                "count for {}",
                case["name"]
            );
            assert_events(&actual["first"], &output["events"]["first"]);
            assert_events(&actual["last"], &output["events"]["last"]);
            assert_events(
                &Value::Array(vec![actual["down"].clone()]),
                &Value::Array(vec![output["events"]["down"].clone()]),
            );
            let stats = serde_json::to_value(result.stats).expect("stats");
            for key in [
                "moves",
                "clicks",
                "visionSamples",
                "visionClicks",
                "relativeEvents",
            ] {
                assert_eq!(stats[key].as_u64(), output["stats"][key].as_u64(), "{key}");
            }
            assert_number(&stats["visionCoverage"], &output["stats"]["visionCoverage"]);
        }
        let mv: Vec<CompanionEvent> =
            serde_json::from_value(json!([{"kind": "move", "t": 0.0, "x": 0.5, "y": 0.5}]))
                .expect("move");
        let opts = FusionOptions {
            width: 1000,
            height: 500,
            ..Default::default()
        };
        let single = fuse_track(&mv, &[], opts);
        assert_events(
            &serde_json::to_value(&single.events).expect("events"),
            &cases[2]["output"]["events"],
        );
        assert_number(
            &serde_json::to_value(single.stats).expect("stats")["visionCoverage"],
            &cases[2]["output"]["stats"]["visionCoverage"],
        );
    }
}
