use super::parse::{self, Args, CliError, usage};
use super::{CliResult, Ctx, Globals, Outcome, dispatch, error};
use ezdit_export::{
    ExportFormat, ExportHardwarePreference, ExportQuality, ExportSettings, ExportTarget,
};
use serde_json::json;
use std::{path::PathBuf, sync::Arc};
pub(crate) fn run(globals: &Globals, tail: &[String]) -> CliResult {
    match tail.first().map(String::as_str) {
        Some("probe" | "run") => dispatch(
            globals,
            "export",
            tail,
            &[("probe", probe_cmd), ("run", run_export)],
        ),
        Some(first) if first.starts_with("--") => {
            let args = Args::parse(tail)?;
            run_export(globals, &args)
        }
        Some(other) => Err(usage(format!(
            "unknown export subcommand `{other}`; expected probe, run, or `export --output <file>`"
        ))),
        None => Err(usage(
            "`export` needs a subcommand: probe, run (or pass --output <file> directly)",
        )),
    }
}
fn probe_cmd(_globals: &Globals, _args: &Args) -> CliResult {
    let options = ezdit_export::CapabilityOptions {
        full_probe: Some(true),
        ..Default::default()
    };
    let capabilities = ezdit_export::probe_capabilities(&options);
    let to_json = |plan: &ezdit_export::ProbedCodecPlan| {
        json!({"container": super::enum_str(&plan.container), "videoCodec": plan.video_codec,
            "encoder": plan.encoder, "audioCodec": plan.audio_codec, "label": plan.label,
            "videoSupported": plan.video_supported, "audioSupported": plan.audio_supported,
            "hardwareAcceleration": plan.hardware_acceleration})
    };
    let payload = json!({"available": capabilities.available,
        "chosen": capabilities.chosen.as_ref().map(&to_json),
        "candidates": capabilities.candidates.iter().map(&to_json).collect::<Vec<_>>(),
        "fallbacks": capabilities.fallbacks.iter().map(&to_json).collect::<Vec<_>>(),
        "notes": capabilities.notes});
    let human = if capabilities.available {
        match &capabilities.chosen {
            Some(chosen) => format!(
                "Encoder available: {} ({}) · {} candidate(s)",
                chosen.label,
                chosen.encoder,
                capabilities.candidates.len()
            ),
            None => "Encoders probed.".to_owned(),
        }
    } else {
        "No usable encoder was found on this machine.".to_owned()
    };
    Ok(Outcome::new(human, payload))
}
fn export_format(raw: &str) -> Result<ExportFormat, CliError> {
    use ExportFormat::*;
    parse::parse_choice(
        raw,
        "--format",
        "auto, mp4, webm or gif",
        &[("auto", Auto), ("mp4", Mp4), ("webm", Webm), ("gif", Gif)],
    )
}
fn export_quality(raw: &str) -> Result<ExportQuality, CliError> {
    use ExportQuality::*;
    parse::parse_choice(
        raw,
        "--quality",
        "low, medium, high or lossless",
        &[
            ("low", Low),
            ("medium", Medium),
            ("high", High),
            ("lossless", VeryHigh),
            ("very-high", VeryHigh),
            ("very_high", VeryHigh),
        ],
    )
}
fn export_hw(raw: &str) -> Result<ExportHardwarePreference, CliError> {
    use ExportHardwarePreference::*;
    parse::parse_choice(
        raw,
        "--hw",
        "auto, hardware or software",
        &[
            ("auto", Auto),
            ("hardware", PreferHardware),
            ("hw", PreferHardware),
            ("software", PreferSoftware),
            ("sw", PreferSoftware),
        ],
    )
}
type ExportPreset = (u32, u32, f64, Option<ExportFormat>);
fn export_preset(raw: &str) -> Result<ExportPreset, CliError> {
    parse::parse_choice(
        raw,
        "--preset",
        "1080p, 720p, 4k, vertical, square or gif",
        &[
            ("1080p", (1920, 1080, 60.0, None)),
            ("720p", (1280, 720, 30.0, None)),
            ("4k", (3840, 2160, 30.0, None)),
            ("vertical", (1080, 1920, 60.0, None)),
            ("square", (1080, 1080, 60.0, None)),
            ("gif", (1280, 720, 15.0, Some(ExportFormat::Gif))),
        ],
    )
}
fn run_export(globals: &Globals, args: &Args) -> CliResult {
    let output_raw = args
        .get("output")
        .ok_or_else(|| usage("--output <file> is required for export run"))?
        .to_owned();
    let output = PathBuf::from(&output_raw);
    let ctx = Ctx::load(globals)?;
    if ctx.project.clips().next().is_none() {
        return Err(error(
            "nothing to export: this project has no clips; import or record media first",
        ));
    }
    let preset = args.get("preset").map(export_preset).transpose()?;
    let width = parse::positive_u32(args, "width")?.or_else(|| preset.as_ref().map(|p| p.0));
    let height = parse::positive_u32(args, "height")?.or_else(|| preset.as_ref().map(|p| p.1));
    let fps = parse::positive_f64(args, "fps")?.or_else(|| preset.as_ref().map(|p| p.2));
    let format = match args.get("format") {
        Some(raw) => Some(export_format(raw)?),
        None => preset.and_then(|p| p.3),
    };
    let quality = args.get("quality").map(export_quality).transpose()?;
    let hw = args.get("hw").map(export_hw).transpose()?;
    let export_captions =
        (args.has("captions-srt") || !ctx.project.captions.is_empty()).then_some(true);
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| error(format!("could not create {}: {e}", parent.display())))?;
    }
    let filename = output
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export.mp4".to_owned());
    let settings = ExportSettings {
        width,
        height,
        fps,
        format,
        quality,
        hardware_acceleration: hw,
        filename: Some(filename),
        target: Some(ExportTarget::File {
            path: output.clone(),
        }),
        export_captions,
        ..Default::default()
    };
    let engine = Arc::new(ezdit_media::MediaEngine::new(
        ezdit_media::MediaEngineOptions {
            max_frame_bytes: 32 * 1024 * 1024,
            max_frame_entries: 16,
            look_ahead_frames: 6,
        },
    ));
    super::text::register_project_assets(&engine, &ctx);
    let matte_source = crate::engines::export_matte_source(
        &engine,
        &ctx.project,
        &ctx.app_data.join("models"),
        &Arc::new(std::sync::atomic::AtomicBool::new(false)),
        |_| {},
    )
    .map_err(|e| error(format!("Background blur: {e}")))?;
    let cursor_path = crate::preview::gpu::export_cursor_path(&ctx.project, &engine);
    let media = crate::engines::EngineExportMedia::new(engine);
    let callbacks = ezdit_export::ExportCallbacks {
        on_progress: None,
        on_phase: None,
        on_warning: None,
    };
    let options = ezdit_export::ExportOptions {
        settings,
        media: &media,
        matte_source: if matte_source.is_empty() {
            None
        } else {
            Some(&matte_source)
        },
        cursor: None,
        cursor_path,
        cancel: None,
        scratch_dir: None,
    };
    let project = ctx.project.clone();
    let result = ezdit_export::export_project(&project, &options, &callbacks)
        .map_err(|e| error(format!("{e}")))?;
    let subtitle_path = result.subtitle_path.clone().or_else(|| {
        result
            .path
            .with_extension("srt")
            .is_file()
            .then(|| result.path.with_extension("srt"))
    });
    Ok(Outcome::new(
        format!(
            "Exported {} ({}x{} · {} frames · {} bytes in {:.1}s)",
            result.path.display(),
            result.width,
            result.height,
            result.frames,
            result.bytes,
            result.milliseconds as f64 / 1000.0
        ),
        json!({"path": result.path.to_string_lossy(), "filename": result.filename,
            "container": super::enum_str(&result.container), "codec": result.codec,
            "audioCodec": result.audio_codec, "mimeType": result.mime_type,
            "width": result.width, "height": result.height, "fps": result.fps,
            "frames": result.frames, "durationSeconds": result.duration_seconds,
            "bytes": result.bytes, "milliseconds": result.milliseconds,
            "warnings": result.warnings,
            "subtitlePath": subtitle_path.map(|p| p.to_string_lossy().into_owned()),
            "projectId": ctx.project.id.as_str()}),
    ))
}
