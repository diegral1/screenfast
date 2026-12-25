//! Reading/writing the telemetry track stored next to a screen recording (`telemetry/<assetId>.json`).
use crate::atomic::{ensure_dir, read_file, write_atomic_with};
use crate::{BundlePaths, StorageError};
use ezdit_core::{AssetId, TelemetryTrack};
use ezdit_model::{ClipId, ClipKind, Project};
use std::path::PathBuf;
/// Validates a stored track and sorts its events by time; incompatible payloads are errors.
pub fn parse_telemetry(bytes: &[u8]) -> Result<TelemetryTrack, StorageError> {
    let bad = |message: String| StorageError::InvalidTelemetry { message };
    let mut track: TelemetryTrack =
        serde_json::from_slice(bytes).map_err(|error| bad(error.to_string()))?;
    if track.version != 1 {
        return Err(bad(format!(
            "it uses unsupported track version {}",
            track.version
        )));
    }
    if track.width == 0 || track.height == 0 {
        return Err(bad("the captured surface has no size".to_owned()));
    }
    if track.events.iter().any(|event| !event.time().is_finite()) {
        return Err(bad("an event has an invalid time".to_owned()));
    }
    track.events.sort_by(|a, b| a.time().total_cmp(&b.time()));
    Ok(track)
}
fn media_telemetry_path(paths: &BundlePaths, asset: &AssetId) -> PathBuf {
    let id = asset.as_str();
    let base = id.strip_suffix("-screen").unwrap_or(id);
    paths.media_dir().join(format!("{base}-telemetry.json"))
}
/// Loads the telemetry track for an asset (canonical path, then the legacy media-folder sidecar).
pub fn load_telemetry(
    paths: &BundlePaths,
    asset: &AssetId,
) -> Result<TelemetryTrack, StorageError> {
    let path = paths.telemetry_path(asset);
    let fallback = media_telemetry_path(paths, asset);
    let path = if !path.is_file() && fallback.is_file() {
        fallback
    } else {
        path
    };
    parse_telemetry(&read_file(&path)?)
}
/// Writes the telemetry track for an asset atomically (streamed, no full copy in RAM).
pub fn save_telemetry(
    paths: &BundlePaths,
    asset: &AssetId,
    track: &TelemetryTrack,
) -> Result<PathBuf, StorageError> {
    ensure_dir(&paths.telemetry_dir())?;
    let path = paths.telemetry_path(asset);
    write_atomic_with(&path, |writer| {
        serde_json::to_writer(writer, track).map_err(std::io::Error::other)
    })?;
    Ok(path)
}
/// Telemetry track for a screen clip, or `None` when missing/damaged (never blocks preview/export).
pub fn telemetry_for_clip(
    project: &Project,
    clip_id: &ClipId,
    paths: &BundlePaths,
) -> Option<TelemetryTrack> {
    let clip = project.find_clip(clip_id)?;
    if clip.kind != ClipKind::Screen {
        return None;
    }
    load_telemetry(paths, clip.media_id.as_ref()?).ok()
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::fixture;
    use ezdit_core::{ProjectId, TelemetrySource};
    use ezdit_model::Clip;
    use std::fs;
    fn track() -> TelemetryTrack {
        let mut track = TelemetryTrack::new(TelemetrySource::Companion, 1920, 1080);
        track.events = serde_json::from_value(serde_json::json!([{"kind": "move", "t": 2.0, "x": 0.5, "y": 0.5}, {"kind": "down", "t": 1.0, "x": 0.25, "y": 0.75, "button": "left"}])).expect("events");
        track
    }
    #[test]
    fn save_load_and_clip_lookup_cases() {
        let (_dir, paths) = fixture();
        let a1 = AssetId::from("a1");
        let path = save_telemetry(&paths, &a1, &track()).expect("save");
        assert_eq!(path, paths.telemetry_dir().join("a1.json"));
        let loaded = load_telemetry(&paths, &a1).expect("load");
        assert_eq!(loaded.width, 1920);
        assert_eq!(loaded.events.len(), 2);
        assert!(loaded.events[0].time() <= loaded.events[1].time());
        // Takes recorded before the canonical sidecar existed only wrote `media/<session>-telemetry.json`.
        let sidecar_asset = AssetId::from("rec-42-screen");
        let bytes = serde_json::to_vec(&track()).expect("json");
        fs::write(paths.media_dir().join("rec-42-telemetry.json"), bytes)
            .expect("write media sidecar");
        let loaded = load_telemetry(&paths, &sidecar_asset).expect("media sidecar loads");
        assert_eq!(loaded.events.len(), 2);
        fs::write(paths.telemetry_path(&a1), b"{ nope").expect("write");
        let error = load_telemetry(&paths, &a1).expect_err("must fail");
        assert!(matches!(error, StorageError::InvalidTelemetry { .. }));
        assert!(
            error
                .to_string()
                .starts_with("This recording's input data is damaged")
        );
        let (_dir, paths) = fixture();
        let asset = AssetId::from("a1");
        save_telemetry(&paths, &asset, &track()).expect("save");
        let mut project = Project::blank(ProjectId::from("p1"), "Demo");
        let clip: Clip = serde_json::from_value(serde_json::json!({"id": "c1", "name": "Screen", "kind": ClipKind::Screen, "start": 0.0, "duration": 5.0, "mediaId": asset.to_string()})).expect("clip");
        let track: ezdit_model::Track = serde_json::from_value(serde_json::json!({
            "id": "t1", "kind": "video", "clips": [serde_json::to_value(&clip).expect("clip json")],
        }))
        .expect("track");
        project.tracks.push(track);
        assert_eq!(
            telemetry_for_clip(&project, &ClipId::from("c1"), &paths)
                .expect("track")
                .events
                .len(),
            2
        );
        assert!(telemetry_for_clip(&project, &ClipId::from("nope"), &paths).is_none());
    }
}
