use super::parse::{self, Args, usage};
use super::{
    CliResult, Ctx, Globals, Handler, Outcome, clip_count, error, list_outcome, open_library,
    record_in_library,
};
use ezdit_model::{Project, factory};
use ezdit_storage::{Bundle, LibraryStore, ProjectBundle, delete_bundle};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
pub(crate) const HANDLERS: &[(&str, Handler)] = &[
    ("list", list),
    ("create", create),
    ("info", info),
    ("rename", rename),
    ("delete", delete),
    ("dump", dump),
];
fn list(globals: &Globals, _args: &Args) -> CliResult {
    let app_data = globals.app_data_dir();
    let library = open_library(&app_data)?;
    let mut entries: Vec<Value> = Vec::new();
    let mut seen_paths: Vec<PathBuf> = Vec::new();
    for entry in library.newest_first() {
        seen_paths.push(entry.path.clone());
        entries.push(json!({"id": entry.id.as_str(), "name": entry.name,
            "path": entry.path.to_string_lossy(), "updatedAt": entry.updated_at,
            "exists": entry.path.is_dir()}));
    }
    let projects_root = crate::engines::projects_root(&app_data);
    if let Ok(read) = std::fs::read_dir(&projects_root) {
        let mut scanned: Vec<PathBuf> = read
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && Bundle::exists(p) && !seen_paths.contains(p))
            .collect();
        scanned.sort();
        for root in scanned {
            if let Ok(bundle) = Bundle::open(&root)
                && let Ok(project) = bundle.load()
            {
                entries.push(json!({"id": project.id.as_str(), "name": project.name,
                    "path": root.to_string_lossy(), "updatedAt": project.updated_at, "exists": true}));
            }
        }
    }
    Ok(list_outcome(
        "projects",
        entries,
        "No projects yet. Run `screenfast project create <name>` to make one.",
        |e| {
            Some(format!(
                "{}  {}  {}",
                e["id"].as_str()?,
                e["name"].as_str()?,
                e["path"].as_str()?
            ))
        },
    ))
}
fn create_root(globals: &Globals, name: &str, args: &Args) -> PathBuf {
    let blank = Project::blank(ezdit_core::ProjectId::from("tmp"), name);
    if let Some(raw) = args.get("path") {
        let path = PathBuf::from(raw);
        if path.extension().is_some_and(|ext| ext == "ezdit") {
            return path;
        }
        return path.join(crate::engines::bundle_folder_name(&blank));
    }
    crate::engines::default_bundle_path(&globals.app_data_dir(), &blank)
}
fn create(globals: &Globals, args: &Args) -> CliResult {
    args.require_positionals(1, "<name>")?;
    let name = args.positionals.join(" ").trim().to_owned();
    if name.is_empty() {
        return Err(usage("project name must not be empty"));
    }
    let mut project = factory::create_empty_project(&name);
    project.canvas.width = parse::positive_u32(args, "width")?.unwrap_or(project.canvas.width);
    project.canvas.height = parse::positive_u32(args, "height")?.unwrap_or(project.canvas.height);
    project.canvas.fps = parse::positive_f64(args, "fps")?.unwrap_or(project.canvas.fps);
    let root = create_root(globals, &name, args);
    Bundle::create(&root, &project).map_err(|e| match e {
        ezdit_storage::StorageError::AlreadyExists { .. } => error(format!(
            "{} already contains a project; open it instead of creating a new one",
            root.display()
        )),
        other => error(format!("{other}")),
    })?;
    record_in_library(&globals.app_data_dir(), &project, &root);
    Ok(Outcome::new(
        format!("Created project `{}` at {}", project.name, root.display()),
        info_json(&project, &root),
    ))
}
fn jvals<T: serde::Serialize>(items: &[T]) -> Vec<Value> {
    items
        .iter()
        .map(|i| serde_json::to_value(i).unwrap_or(Value::Null))
        .collect()
}
pub(crate) fn info_json(project: &Project, root: &Path) -> Value {
    json!({"id": project.id.as_str(), "name": project.name, "path": root.to_string_lossy(),
        "version": project.version, "createdAt": project.created_at,
        "updatedAt": project.updated_at,
        "canvas": {"width": project.canvas.width, "height": project.canvas.height, "fps": project.canvas.fps},
        "background": serde_json::to_value(&project.background).unwrap_or(Value::Null),
        "duration": project.duration(), "trackCount": project.tracks.len(),
        "clipCount": clip_count(project),
        "tracks": project.tracks.iter().map(super::track_json).collect::<Vec<_>>(),
        "captions": jvals(&project.captions), "captionCount": project.captions.len(),
        "zooms": jvals(project.zooms.as_deref().unwrap_or(&[])),
        "zoomCount": project.zooms.as_deref().unwrap_or_default().len(),
        "blurs": jvals(project.blurs.as_deref().unwrap_or(&[])),
        "blurCount": project.blurs.as_deref().unwrap_or_default().len(),
        "keystrokes": jvals(project.keystrokes.as_deref().unwrap_or(&[])),
        "keystrokeCount": project.keystrokes.as_deref().unwrap_or_default().len(),
        "keystrokeStyle": serde_json::to_value(&project.keystroke_style).unwrap_or(Value::Null),
        "assets": project.assets.clone().unwrap_or_default().iter().map(super::asset_json).collect::<Vec<_>>(),
        "assetCount": project.assets.as_deref().unwrap_or_default().len(),
        "extra": project.extra.clone()})
}
fn info(globals: &Globals, _args: &Args) -> CliResult {
    let ctx = Ctx::load(globals)?;
    let value = info_json(&ctx.project, &ctx.root);
    let human = format!(
        "{} ({})\n{}x{} @ {:.0}fps · {:.2}s · {} track(s) · {} clip(s) · {} caption(s) · {} zoom(s) · {} blur(s) · {} keystroke(s) · {} asset(s)\n{}",
        ctx.project.name,
        ctx.project.id.as_str(),
        ctx.project.canvas.width,
        ctx.project.canvas.height,
        ctx.project.canvas.fps,
        ctx.project.duration(),
        ctx.project.tracks.len(),
        clip_count(&ctx.project),
        ctx.project.captions.len(),
        ctx.project.zooms.as_deref().unwrap_or_default().len(),
        ctx.project.blurs.as_deref().unwrap_or_default().len(),
        ctx.project.keystrokes.as_deref().unwrap_or_default().len(),
        ctx.project.assets.as_deref().unwrap_or_default().len(),
        ctx.root.display()
    );
    Ok(Outcome::new(human, value))
}
fn rename(globals: &Globals, args: &Args) -> CliResult {
    args.require_positionals(1, "<new-name>")?;
    let new_name = args.positionals.join(" ").trim().to_owned();
    if new_name.is_empty() {
        return Err(usage("project name must not be empty"));
    }
    let mut ctx = Ctx::load(globals)?;
    let root = ctx.root.clone();
    ctx.mutate_project(|p| {
        p.name.clone_from(&new_name);
        Ok(())
    })?;
    Ok(Outcome::new(
        format!("Renamed project to `{new_name}`"),
        info_json(&ctx.project, &root),
    ))
}
fn delete(globals: &Globals, args: &Args) -> CliResult {
    if !args.has("yes") {
        return Err(usage(
            "deleting a project needs --yes to confirm; run `screenfast project delete <project> --yes`",
        ));
    }
    let reference = if args.positionals.is_empty() {
        globals.project.clone().ok_or_else(|| {
            usage("<project> is required; run `screenfast project delete <project> --yes`")
        })?
    } else {
        args.positionals.join(" ")
    };
    let app_data = globals.app_data_dir();
    let root = super::resolve_project_root(&app_data, Some(&reference))?;
    let id = Bundle::open(&root)
        .and_then(|b| b.load())
        .map(|p| p.id)
        .ok();
    delete_bundle(&root).map_err(|e| error(format!("{e}")))?;
    if let Ok(mut library) = LibraryStore::open(&app_data)
        && let Some(pid) = id.clone()
    {
        library.remove(&pid);
        let _ = library.save();
    }
    Ok(Outcome::new(
        format!("Deleted project at {}", root.display()),
        json!({"deleted": true, "path": root.to_string_lossy(),
            "id": id.map(|v| v.as_str().to_owned())}),
    ))
}
fn dump(globals: &Globals, _args: &Args) -> CliResult {
    let ctx = Ctx::load(globals)?;
    let value = serde_json::to_value(&*ctx.project)
        .map_err(|e| error(format!("could not serialise the project: {e}")))?;
    Ok(Outcome::new(
        serde_json::to_string_pretty(&value).unwrap_or_default(),
        value,
    ))
}
