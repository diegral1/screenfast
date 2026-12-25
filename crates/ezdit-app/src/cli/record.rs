use super::parse::Args;
use super::{CliResult, Globals, Handler, Outcome};
use serde_json::{Value, json};
pub(crate) const HANDLERS: &[(&str, Handler)] =
    &[("devices", devices_cmd), ("hex-status", hex_cmd)];
fn device_list(devices: &[ezdit_capture::DeviceOption]) -> Vec<Value> {
    devices
        .iter()
        .map(|d| json!({"id": d.id, "label": d.label}))
        .collect()
}
fn devices_cmd(_globals: &Globals, _args: &Args) -> CliResult {
    let catalog = ezdit_capture::list_devices();
    let payload = json!({"cameras": device_list(&catalog.cameras),
        "microphones": device_list(&catalog.microphones),
        "systemAudio": device_list(&catalog.system_audio)});
    let mut lines = Vec::new();
    for (title, devices) in [
        ("Cameras", &catalog.cameras),
        ("Microphones", &catalog.microphones),
        ("System audio", &catalog.system_audio),
    ] {
        lines.push(format!("{title} ({}):", devices.len()));
        for d in devices.iter() {
            lines.push(format!("  {}  {}", d.id, d.label));
        }
    }
    Ok(Outcome::new(lines.join("\n"), payload))
}
fn hex_cmd(_globals: &Globals, _args: &Args) -> CliResult {
    match ezdit_ml::hex_status_with_pipeline() {
        Ok(status) => {
            let payload = json!({"available": true, "binary": status.binary.to_string_lossy(),
                "appVersion": status.app_version, "running": status.running,
                "model": status.model.as_ref().map(|m| json!({"name": m.name,
                    "language": m.language, "installed": m.installed, "backend": m.backend,
                    "device": m.device})),
                "vocabularyCount": status.vocabulary_count, "labs": status.labs,
                "summary": status.summary(), "detail": status.detail(),
                "pipeline": status.pipeline_detail()});
            Ok(Outcome::new(status.summary(), payload))
        }
        Err(e) => {
            let message = e.to_string();
            Ok(Outcome::new(
                message.clone(),
                json!({"available": false, "error": message}),
            ))
        }
    }
}
