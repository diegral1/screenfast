//! Round-trip checks against projects produced by the TypeScript implementation.
use ezdit_model::{Clip, ClipId, Project};
use serde_json::Value;
use std::fs;
fn cases(name: &str) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    let path = format!(
        "{}/../../fixtures/golden/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = fs::read_to_string(path)?;
    Ok(serde_json::from_str(&text)?)
}
fn assert_json_close(actual: &Value, expected: &Value, path: &str) {
    match (actual, expected) {
        (Value::Number(left), Value::Number(right)) => {
            let (Some(left), Some(right)) = (left.as_f64(), right.as_f64()) else {
                assert_eq!(actual, expected, "number changed at `{path}`");
                return;
            };
            let tolerance = 1e-9 * left.abs().max(right.abs()).max(1.0);
            assert!(
                (left - right).abs() <= tolerance,
                "number changed at `{path}`: {left} != {right}"
            );
        }
        (Value::Array(left), Value::Array(right)) => {
            assert_eq!(left.len(), right.len(), "array length changed at `{path}`");
            for (index, (left, right)) in left.iter().zip(right).enumerate() {
                assert_json_close(left, right, &format!("{path}[{index}]"));
            }
        }
        (Value::Object(left), Value::Object(right)) => {
            let mut keys: Vec<&String> = left.keys().chain(right.keys()).collect();
            keys.sort_unstable();
            keys.dedup();
            for key in keys {
                let child = format!("{path}.{key}");
                match (left.get(key), right.get(key)) {
                    (Some(left), Some(right)) => assert_json_close(left, right, &child),
                    (None, None) => {}
                    _ => assert_eq!(
                        left.get(key),
                        right.get(key),
                        "field set changed at `{child}`"
                    ),
                }
            }
        }
        _ => assert_eq!(actual, expected, "value changed at `{path}`"),
    }
}
#[test]
fn schema_roundtrip_cases() -> Result<(), Box<dyn std::error::Error>> {
    {
        for case in cases("state-ops")? {
            let name = case["name"].as_str().unwrap_or("unnamed");
            let expected = &case["output"];
            let project: Project = serde_json::from_value(expected.clone())?;
            let actual = serde_json::to_value(&project)?;
            assert_json_close(&actual, expected, name);
            let reparsed: Project = serde_json::from_value(actual)?;
            assert_eq!(reparsed, project, "project changed for case `{name}`");
        }
    }
    {
        let cases = cases("state-migrations")?;
        let Some(legacy) = cases.iter().find(|case| case["name"] == "legacy") else {
            return Err("legacy fixture missing".into());
        };
        let raw = &legacy["input"]["project"];
        let project: Project = serde_json::from_value(raw.clone())?;
        assert_eq!(project.extra["customField"], "kept");
        let Some(clip): Option<&Clip> = project.find_clip(&ClipId::from("video-clip")) else {
            return Err("legacy clip missing".into());
        };
        assert_eq!(clip.extra["customClipField"], 42);
        let actual = serde_json::to_value(&project)?;
        assert_eq!(actual["customField"], "kept");
        assert_eq!(actual["tracks"][1]["clips"][0]["customClipField"], 42);
        // Defaults are filled in for a minimal v1 document, so re-saving must at least be stable.
        let resaved: Project = serde_json::from_value(actual.clone())?;
        assert_eq!(serde_json::to_value(&resaved)?, actual);
    }
    {
        assert_eq!(ezdit_model::PROJECT_VERSION, 2);
    }
    Ok(())
}
