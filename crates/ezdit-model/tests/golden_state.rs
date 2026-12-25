//! Golden-fixture parity for `fixtures/golden/state-ops.json` and `state-migrations.json`.
//! The fixtures were exported from the TypeScript reference at project format v1. The Rust port
//! runs format v2, so the comparison normalises the `version` key to the current version and
//! scrubs wall-clock timestamps and generated UUIDs to the same `<timestamp>` / `<uuid>` sentinels
//! the export uses. Everything else is compared exactly (numbers with a 1e-6 absolute tolerance).
#![allow(clippy::expect_used, clippy::panic)]
use ezdit_model::ops::{
    ClipFades, ClipPatch, TrackPatch, TransformPatch, TrimEdge, add_crossfade, add_track,
    duplicate_clip, move_clip, remove_crossfade, ripple_delete, set_clip_fades, set_clip_transform,
    set_clip_volume, split_clip, trim_clip, update_clip, update_track,
};
use ezdit_model::{
    AssetId, ClipEffects, ClipId, ClipKeyframes, PROJECT_VERSION, Project, ProjectId, TrackId,
    TrackKind, create_track, migrate_project, migrate_project_json, project_version,
};
use serde_json::{Value, json};
use std::sync::Arc;
const OPS_FIXTURES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/golden/state-ops.json"
));
const MIGRATION_FIXTURES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/golden/state-migrations.json"
));
fn cases(raw: &str) -> Vec<Value> {
    serde_json::from_str(raw).expect("fixture array")
}
fn case<'a>(cases: &'a [Value], name: &str) -> &'a Value {
    cases
        .iter()
        .find(|c| c["name"].as_str() == Some(name))
        .unwrap_or_else(|| panic!("missing fixture {name}"))
}
fn demo() -> Arc<Project> {
    Arc::new(ezdit_model::create_demo_project())
}
fn two_clips() -> Arc<Project> {
    let clip = |id: &str, start: f64, media: &str| {
        let mut c = demo()
            .find_clip(&ClipId::from("clip-screen"))
            .expect("screen clip")
            .clone();
        c.id = ClipId::from(id);
        c.name = id.to_owned();
        c.start = start;
        c.duration = 10.0;
        c.source_in = 0.0;
        c.media_id = Some(AssetId::from(media));
        c.transform.radius = 0.0;
        c.fade_in = 0.0;
        c.fade_out = 0.0;
        c.effects = ClipEffects::default();
        c
    };
    let mut project = Project::blank(ProjectId::from("project"), "Project");
    project.created_at = "2026-01-01T00:00:00.000Z".to_owned();
    project.updated_at = "2026-01-01T00:00:00.000Z".to_owned();
    project.background = serde_json::from_value(
        json!({"type": "gradient", "from": "#000000", "to": "#111111", "angle": 0.0, "blur": 0.0}),
    )
    .expect("background");
    let mut track = create_track(TrackKind::Video, 1, Some(TrackId::from("track-screen")));
    track.name = "track-screen".to_owned();
    track.clips = vec![
        clip("clip-a", 0.0, "asset-a"),
        clip("clip-b", 10.0, "asset-b"),
    ];
    project.tracks = vec![track];
    Arc::new(project)
}
fn tid() -> TrackId {
    TrackId::from("track-screen")
}
fn cid(id: &str) -> ClipId {
    ClipId::from(id)
}
fn run_op(name: &str) -> Arc<Project> {
    let demo = demo();
    let screen = || ClipId::from("clip-screen");
    match name {
        "splitClip" => split_clip(&demo, &screen(), 10.0),
        "trimClip/start" => trim_clip(&demo, &screen(), TrimEdge::Start, 5.0),
        "setClipFades" => set_clip_fades(
            &demo,
            &screen(),
            ClipFades {
                fade_in: Some(0.4),
                fade_out: Some(0.8),
            },
        ),
        "setClipTransform" => set_clip_transform(
            &demo,
            &screen(),
            TransformPatch {
                x: Some(120.0),
                y: Some(40.0),
                width: Some(800.0),
                height: Some(600.0),
                scale: Some(1.4),
                rotation: Some(12.0),
                opacity: Some(0.6),
                radius: Some(24.0),
            },
        ),
        "setClipVolume" => set_clip_volume(&demo, &ClipId::from("clip-mic"), 0.35),
        "updateClip/keyframes" => {
            let keys: ClipKeyframes = serde_json::from_value(json!({"scale": [{"time": 0.0, "value": 1.0}, {"time": 10.0, "value": 1.4, "easing": "easeInOut"}, {"time": 20.0, "value": 1.1}]})).expect("keyframes");
            update_clip(
                &demo,
                &screen(),
                ClipPatch {
                    keyframes: Some(keys),
                    ..ClipPatch::default()
                },
            )
        }
        "moveClip" => move_clip(
            &demo,
            &ClipId::from("clip-webcam"),
            &TrackId::from("track-screen"),
            3.0,
        ),
        "updateTrack" => update_track(
            &demo,
            &TrackId::from("track-mic"),
            TrackPatch {
                name: None,
                muted: Some(true),
                locked: Some(true),
            },
        ),
        "addTrack" => add_track(&demo, TrackKind::Video, None),
        "addCrossfade" => add_crossfade(&two_clips(), &tid(), &cid("clip-a"), &cid("clip-b"), 0.5),
        "removeCrossfade" => {
            let with = add_crossfade(&two_clips(), &tid(), &cid("clip-a"), &cid("clip-b"), 0.5);
            remove_crossfade(&with, &cid("clip-b"))
        }
        "rippleDelete" => ripple_delete(&two_clips(), &ClipId::from("clip-a")),
        "duplicateClip" => duplicate_clip(&demo, &screen()),
        other => panic!("no driver for op {other}"),
    }
}
#[test]
fn ops_match_golden_fixtures() {
    for fixture in &cases(OPS_FIXTURES) {
        let name = fixture["name"].as_str().expect("name");
        let actual = serde_json::to_value(&*run_op(name)).expect("serialise");
        assert_json_eq(&actual, &fixture["output"], name);
    }
}
#[test]
fn migrations_match_golden_fixtures() {
    let fixtures = cases(MIGRATION_FIXTURES);
    let legacy = &case(&fixtures, "legacy")["input"]["project"];
    let migrated = migrate_project(legacy).expect("legacy project");
    let actual = json!({ "version": project_version(legacy), "project": serde_json::to_value(&migrated).expect("serialise") });
    assert_json_eq(&actual, &case(&fixtures, "legacy")["output"], "legacy");
    for name in ["cursorSettings", "unsortedClips", "json"] {
        let fixture = case(&fixtures, name);
        let project = if name == "json" {
            migrate_project_json(fixture["input"]["json"].as_str().expect("json"))
                .expect("json project")
        } else {
            migrate_project(&fixture["input"]["project"]).expect("project")
        };
        assert_json_eq(
            &serde_json::to_value(&project).expect("serialise"),
            &fixture["output"],
            name,
        );
    }
    let future = migrate_project(&json!({ "version": PROJECT_VERSION + 1 })).expect_err("future");
    let damaged = migrate_project(&json!({ "version": -1 })).expect_err("damaged");
    let bad_json = migrate_project_json("{ nope").expect_err("json");
    let actual = json!({
        "futureError": future.message(), "damagedError": damaged.message(),
        "damagedIsProjectLoadError": true, "jsonError": bad_json.message(),
    });
    assert_json_eq(&actual, &case(&fixtures, "errors")["output"], "errors");
}
// -- comparison -------------------------------------------------------------------------------
fn assert_json_eq(actual: &Value, expected: &Value, path: &str) {
    let (mut actual, mut expected) = (actual.clone(), expected.clone());
    scrub(&mut actual);
    scrub(&mut expected);
    compare(&actual, &expected, path);
}
fn compare(actual: &Value, expected: &Value, path: &str) {
    match (actual, expected) {
        (Value::Number(a), Value::Number(e)) => {
            let (Some(x), Some(y)) = (a.as_f64(), e.as_f64()) else {
                panic!("{path}: non-f64 number")
            };
            assert!((x - y).abs() <= 1e-6, "{path}: {x} != {y}");
        }
        (Value::Array(a), Value::Array(e)) => {
            assert_eq!(a.len(), e.len(), "{path}: array length");
            for (i, (x, y)) in a.iter().zip(e).enumerate() {
                compare(x, y, &format!("{path}[{i}]"));
            }
        }
        (Value::Object(a), Value::Object(e)) => {
            for (k, x) in a {
                match e.get(k) {
                    Some(y) => compare(x, y, &format!("{path}.{k}")),
                    None => assert!(x.is_null(), "{path}.{k}: unexpected {x}"),
                }
            }
            for (k, y) in e {
                if !a.contains_key(k) {
                    assert!(y.is_null(), "{path}.{k}: missing {y}");
                }
            }
        }
        _ => assert_eq!(actual, expected, "{path}"),
    }
}
fn scrub(value: &mut Value) {
    match value {
        Value::String(t) => {
            if is_uuid(t) {
                *t = "<uuid>".to_owned();
            } else if is_iso8601(t) {
                *t = "<timestamp>".to_owned();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(scrub),
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if k == "version" && v.is_number() {
                    *v = Value::from(PROJECT_VERSION);
                } else {
                    scrub(v);
                }
            }
        }
        _ => {}
    }
}
fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn is_iso8601(text: &str) -> bool {
    text.len() == 24
        && text.ends_with('Z')
        && text.bytes().take(23).enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            10 => b == b'T',
            13 | 16 => b == b':',
            19 => b == b'.',
            _ => b.is_ascii_digit(),
        })
}
