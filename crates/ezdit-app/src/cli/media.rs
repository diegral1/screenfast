use super::parse::{self, Args, CliError, usage};
use super::{CliResult, Ctx, Globals, Handler, Outcome, asset_json, error, list_outcome};
use ezdit_core::AssetId;
use ezdit_editor::placement;
use ezdit_media::MediaProvider;
use ezdit_model::{AssetMetadata, MediaKind, ProjectAsset};
use ezdit_storage::{FileRegistry, delete_managed_file};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub(crate) const HANDLERS: &[(&str, Handler)] = &[
    ("import", import),
    ("youtube", youtube),
    ("list", list),
    ("remove", remove),
    ("probe", probe_cmd),
];
fn probe_cmd(_globals: &Globals, args: &Args) -> CliResult {
    args.require_positionals(1, "<file>")?;
    let path = PathBuf::from(&args.positionals[0]);
    let m = probe_path(&path)?;
    let human = format!(
        "{}: {} {}x{} · {:.2}s · video {:?} · audio {:?}",
        path.display(),
        super::enum_str(&m.kind),
        m.width,
        m.height,
        m.duration,
        m.video_codec,
        m.audio_codec
    );
    Ok(Outcome::new(
        human,
        json!({"path": path.to_string_lossy(), "kind": super::enum_str(&m.kind),
        "duration": m.duration, "width": m.width, "height": m.height, "fps": m.fps,
        "videoCodec": m.video_codec, "audioCodec": m.audio_codec, "hasVideo": m.has_video,
        "hasAudio": m.has_audio, "rotation": m.rotation, "sampleRate": m.sample_rate,
        "channels": m.channels, "bitrate": m.bitrate, "fileSize": m.file_size,
        "mimeType": m.mime_type}),
    ))
}
fn probe_path(path: &Path) -> Result<AssetMetadata, CliError> {
    let engine = ezdit_media::MediaEngine::new(ezdit_media::MediaEngineOptions::default());
    engine
        .probe(path)
        .map_err(|e| error(format!("could not probe {}: {e}", path.display())))
}
fn fallback_metadata(path: &Path) -> AssetMetadata {
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let (kind, mime): (MediaKind, &str) = match extension.as_str() {
        "mp3" => (MediaKind::Audio, "audio/mpeg"),
        "m4a" => (MediaKind::Audio, "audio/mp4"),
        "aac" => (MediaKind::Audio, "audio/aac"),
        "wav" => (MediaKind::Audio, "audio/wav"),
        "flac" => (MediaKind::Audio, "audio/flac"),
        "ogg" => (MediaKind::Audio, "audio/ogg"),
        "png" => (MediaKind::Image, "image/png"),
        "jpg" | "jpeg" => (MediaKind::Image, "image/jpeg"),
        "webp" => (MediaKind::Image, "image/webp"),
        "gif" => (MediaKind::Image, "image/gif"),
        _ => (MediaKind::Video, "video/mp4"),
    };
    let mut metadata = AssetMetadata::image(0, 0, mime);
    metadata.kind = kind;
    metadata.has_video = kind != MediaKind::Audio;
    metadata.has_audio = kind != MediaKind::Image;
    metadata.file_size = std::fs::metadata(path).map_or(0, |meta| meta.len());
    metadata
}
fn import(globals: &Globals, args: &Args) -> CliResult {
    args.require_positionals(1, "<file>")?;
    let source = PathBuf::from(&args.positionals[0]);
    if !source.is_file() {
        return Err(error(format!(
            "{} is missing; it may have been moved or deleted",
            source.display()
        )));
    }
    let at_flag = parse::opt_f64(args, "at")?;
    let mut ctx = Ctx::load(globals)?;
    import_loaded(
        &mut ctx,
        &source,
        !args.has("no-place"),
        args.get("track"),
        at_flag,
    )
}
fn import_loaded(
    ctx: &mut Ctx,
    source: &Path,
    place: bool,
    track: Option<&str>,
    at_flag: Option<f64>,
) -> CliResult {
    if let Some(track_id) = track {
        super::require_track(&ctx.project, track_id)?;
    }
    let (metadata, probe_warning) = match probe_path(source) {
        Ok(probed) => (probed, None),
        Err(e) => (fallback_metadata(source), Some(e.message().to_owned())),
    };
    let asset_id = AssetId::from(ezdit_model::fresh_id());
    let mut registry = FileRegistry::from_project(ctx.paths(), &ctx.project);
    let mut record = registry
        .register_asset(asset_id.clone(), source, true)
        .map_err(|e| error(format!("{e}")))?;
    record.metadata = metadata.clone();
    {
        let assets = registry.assets().to_vec();
        let mut next = (*ctx.project).clone();
        let list = next.assets.get_or_insert_with(Vec::new);
        list.retain(|entry| entry.id != asset_id);
        list.extend(assets.into_iter().map(|entry| {
            if entry.id == asset_id {
                record.clone()
            } else {
                entry
            }
        }));
        ctx.project = Arc::new(next);
    }
    let (mut placed_clip, mut placed_track): (Option<Value>, Option<String>) = (None, None);
    if place {
        let at = at_flag.unwrap_or_else(|| {
            ctx.project
                .clips()
                .map(|c| c.start + c.duration)
                .fold(0.0_f64, f64::max)
        });
        let placement = placement::PlacementAsset {
            start_offset: 0.0,
            id: asset_id.clone(),
            name: record.name.clone(),
            kind: metadata.kind,
            clip_kind: None,
            duration: (metadata.duration > 0.0).then_some(metadata.duration),
            width: (metadata.width > 0).then_some(metadata.width),
            height: (metadata.height > 0).then_some(metadata.height),
            volume: None,
        };
        let options = |track_id| placement::PlacementOptions {
            at,
            canvas: ctx.project.canvas,
            track_id,
        };
        let result = if let Some(track_id) = track {
            let track = ezdit_core::TrackId::from(track_id);
            let clip =
                placement::create_clip_for_asset(&placement, &options(Some(track.clone())), at);
            let arc = ctx.arc();
            let next = ezdit_model::ops::add_clip(&arc, &track, clip);
            let placed_id = next
                .tracks
                .iter()
                .flat_map(|t| t.clips.iter())
                .find(|c| c.media_id.as_deref() == Some(&asset_id))
                .map(|c| c.id.clone());
            placed_id.map(|clip_id| (next, clip_id, track))
        } else {
            placement::insert_media_asset(&ctx.project, &placement, &options(None))
                .map(|p| (Arc::new(p.project), p.clip_id, p.track_id))
        };
        match result {
            Some((project, clip_id, track_id)) => {
                ctx.project = project;
                placed_track = Some(track_id.as_str().to_owned());
                if let Some(track) = ctx.project.tracks.iter().find(|t| t.id == track_id)
                    && let Some(clip) = track.clips.iter().find(|c| c.id == clip_id)
                {
                    placed_clip = Some(super::clip_json(track, clip));
                }
            }
            None => {
                return Err(error(
                    "there was no room for that clip on the timeline; choose another --at or --track",
                ));
            }
        }
    }
    ctx.save(ctx.project.clone())?;
    let mut human = format!("Imported `{}` as {}", record.name, record.id.as_str());
    if let Some(clip) = &placed_clip {
        human.push_str(&format!(
            " · placed clip {} on track {}",
            clip["id"].as_str().unwrap_or("?"),
            placed_track.as_deref().unwrap_or("?")
        ));
    }
    let mut payload = asset_json(&record);
    if let Some(map) = payload.as_object_mut() {
        map.extend([
            ("clip".to_owned(), placed_clip.unwrap_or(Value::Null)),
            (
                "trackId".to_owned(),
                placed_track.map(Value::from).unwrap_or(Value::Null),
            ),
            (
                "probeWarning".to_owned(),
                probe_warning.map(Value::from).unwrap_or(Value::Null),
            ),
            ("projectId".to_owned(), Value::from(ctx.project.id.as_str())),
            (
                "projectPath".to_owned(),
                Value::from(ctx.root.to_string_lossy().into_owned()),
            ),
        ]);
    }
    Ok(Outcome::new(human, payload))
}
fn youtube(globals: &Globals, args: &Args) -> CliResult {
    use crate::dialogs::youtube::{Mode, validate_youtube_url};
    args.require_positionals(1, "<url>")?;
    if args.has("audio") && args.has("video") {
        return Err(usage(
            "choose only one of --audio or --video; run `screenfast --help` for usage",
        ));
    }
    let mode = if args.has("audio") {
        Mode::Audio
    } else {
        Mode::Video
    };
    let url = validate_youtube_url(&args.positionals[0]).map_err(usage)?;
    let at_flag = parse::opt_f64(args, "at")?;
    let mut ctx = Ctx::load(globals)?;
    let (cancel_tx, cancel_rx) = std::sync::mpsc::channel::<()>();
    let temp_dir = crate::work::create_youtube_temp_dir().map_err(error)?;
    let run = crate::work::download_youtube(
        None,
        0,
        &url,
        mode,
        &temp_dir,
        &ctx.root.join("media"),
        cancel_rx,
    );
    let watcher = run.watcher;
    let destination = match run.outcome {
        crate::work::YoutubeDownload::Done(path) => Ok(path),
        crate::work::YoutubeDownload::Failed(message) => Err(error(message)),
        crate::work::YoutubeDownload::Cancelled => Err(error("the YouTube download was cancelled")),
    };
    let _ = std::fs::remove_dir_all(&temp_dir);
    drop(cancel_tx);
    if let Some(watcher) = watcher {
        let _ = watcher.join();
    }
    let destination = destination?;
    let mut outcome = import_loaded(
        &mut ctx,
        &destination,
        args.has("place"),
        args.get("track"),
        at_flag,
    )?;
    outcome.human = format!("YouTube {}: {}", mode.slug(), outcome.human);
    if let Some(map) = outcome.json.as_object_mut() {
        map.insert("url".to_owned(), Value::from(url.clone()));
        map.insert("mode".to_owned(), Value::from(mode.slug()));
        map.insert("source".to_owned(), Value::from("youtube"));
    }
    Ok(outcome)
}
fn list(globals: &Globals, _args: &Args) -> CliResult {
    let ctx = Ctx::load(globals)?;
    let assets: Vec<Value> = ctx
        .project
        .assets
        .clone()
        .unwrap_or_default()
        .iter()
        .map(asset_json)
        .collect();
    Ok(list_outcome(
        "assets",
        assets,
        "No media in this project yet. Run `screenfast media import <file>` to add some.",
        |a| {
            Some(format!(
                "{}  {}  {:?} · {:.2}s",
                a["id"].as_str()?,
                a["name"].as_str()?,
                a["metadata"]["kind"].as_str()?,
                a["metadata"]["duration"].as_f64()?
            ))
        },
    ))
}
fn remove(globals: &Globals, args: &Args) -> CliResult {
    args.require_positionals(1, "<asset-id>")?;
    let asset_id = AssetId::from(args.positionals[0].clone());
    let mut ctx = Ctx::load(globals)?;
    let Some(asset) = ctx
        .project
        .assets
        .clone()
        .unwrap_or_default()
        .into_iter()
        .find(|entry| entry.id == asset_id)
    else {
        return Err(error(format!(
            "no media asset `{}` exists in this project; run `screenfast media list`",
            args.positionals[0]
        )));
    };
    let mut project = (*ctx.project).clone();
    let mut removed_clips = 0_usize;
    for track in &mut project.tracks {
        let before = track.clips.len();
        track
            .clips
            .retain(|c| c.media_id.as_deref() != Some(&asset_id));
        removed_clips += before - track.clips.len();
    }
    if project.background.asset_id.as_deref() == Some(&asset_id) {
        project.background.asset_id = None;
    }
    if let Some(list) = project.assets.as_mut() {
        list.retain(|e| e.id != asset_id);
    }
    let deleted_file = delete_managed_file(&ctx.paths(), &asset).unwrap_or(false);
    project.updated_at = ezdit_model::now_iso8601();
    let project_id = project.id.as_str().to_owned();
    ctx.save(Arc::new(project))?;
    Ok(Outcome::new(
        format!(
            "Removed asset `{asset_id}` ({removed_clips} clip(s) removed, bundled file {})",
            if deleted_file {
                "deleted"
            } else {
                "kept/linked"
            }
        ),
        json!({"id": asset_id.as_str(), "removed": true, "removedClips": removed_clips,
            "deletedFile": deleted_file, "projectId": project_id}),
    ))
}
pub(crate) fn probed_asset_record(
    path: &Path,
    asset_id: AssetId,
) -> Result<ProjectAsset, CliError> {
    let metadata = probe_path(path).unwrap_or_else(|_| fallback_metadata(path));
    Ok(ProjectAsset {
        id: asset_id,
        name: path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        rel_path: None,
        abs_path: None,
        fingerprint: String::new(),
        metadata,
        extra: Default::default(),
    })
}
