//! Headless, agent-controllable CLI for ScreenFast.
mod effects;
mod export;
mod media;
mod parse;
mod project;
mod record;
mod text;
mod timeline;
use ezdit_model::{Clip, ClipKind, Project, Track};
use ezdit_storage::{Bundle, LibraryStore, ProjectBundle};
pub(crate) use parse::CliError;
use parse::{Args, Setting, error, usage};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
const SUBCOMMANDS: &[&str] = &[
    "project", "media", "track", "clip", "canvas", "zoom", "blur", "cursor", "audio", "captions",
    "keys", "export", "record",
];
#[derive(Clone, Debug)]
pub(crate) struct Globals {
    pub(crate) json: bool,
    pub(crate) project: Option<String>,
    pub(crate) app_data: Option<PathBuf>,
}
impl Globals {
    pub(crate) fn app_data_dir(&self) -> PathBuf {
        if let Some(dir) = &self.app_data {
            return dir.clone();
        }
        if let Some(dir) = ["SCREENFAST_APP_DATA_DIR", "EZDIT_APP_DATA_DIR"]
            .into_iter()
            .find_map(|var| {
                std::env::var(var)
                    .ok()
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            })
        {
            return dir;
        }
        crate::engines::app_data_dir()
    }
}
pub(crate) struct Ctx {
    pub(crate) root: PathBuf,
    pub(crate) bundle: Bundle,
    pub(crate) project: Arc<Project>,
    pub(crate) app_data: PathBuf,
}
impl Ctx {
    pub(crate) fn load(globals: &Globals) -> Result<Self, CliError> {
        let app_data = globals.app_data_dir();
        let root = resolve_project_root(&app_data, globals.project.as_deref())?;
        Self::load_at(root, app_data)
    }
    pub(crate) fn load_at(root: PathBuf, app_data: PathBuf) -> Result<Self, CliError> {
        let bundle = Bundle::open(&root).map_err(|e| error(format!("{e}")))?;
        let project = bundle.load().map_err(|e| error(format!("{e}")))?;
        Ok(Self {
            root,
            bundle,
            project: Arc::new(project),
            app_data,
        })
    }
    pub(crate) fn arc(&self) -> Arc<Project> {
        self.project.clone()
    }
    pub(crate) fn save(&mut self, project: Arc<Project>) -> Result<(), CliError> {
        self.bundle
            .save(&project)
            .map_err(|e| error(format!("{e}")))?;
        self.project = project;
        record_in_library(&self.app_data, &self.project, &self.root);
        Ok(())
    }
    pub(crate) fn save_arc(
        &mut self,
        before: &Arc<Project>,
        next: Arc<Project>,
    ) -> Result<bool, CliError> {
        if Arc::ptr_eq(before, &next) {
            return Ok(false);
        }
        self.save(next)?;
        Ok(true)
    }
    pub(crate) fn mutate_project(
        &mut self,
        edit: impl FnOnce(&mut Project) -> Result<(), CliError>,
    ) -> Result<Arc<Project>, CliError> {
        let mut project = (*self.project).clone();
        edit(&mut project)?;
        project.updated_at = ezdit_model::now_iso8601();
        let project = Arc::new(project);
        self.save(project.clone())?;
        Ok(project)
    }
    pub(crate) fn paths(&self) -> ezdit_storage::BundlePaths {
        self.bundle.paths().clone()
    }
}
pub(crate) fn record_in_library(app_data: &Path, project: &Project, root: &Path) {
    if let Ok(mut library) = LibraryStore::open(app_data) {
        library.record_saved(project, root, None);
        library.mark_opened(&project.id);
        if let Err(e) = library.save() {
            tracing::warn!(%e, "could not update the project library index");
        }
    }
}
pub(crate) fn open_library(app_data: &Path) -> Result<LibraryStore, CliError> {
    LibraryStore::open(app_data).map_err(|e| error(format!("{e}")))
}
pub(crate) fn resolve_project_root(
    app_data: &Path,
    reference: Option<&str>,
) -> Result<PathBuf, CliError> {
    if let Some(reference) = reference.map(str::trim).filter(|value| !value.is_empty()) {
        let path = Path::new(reference);
        if path.is_dir() && Bundle::exists(path) {
            return Ok(path.to_path_buf());
        }
        if path.is_file()
            && path.file_name().is_some_and(|name| name == "project.json")
            && let Some(parent) = path.parent()
        {
            return Ok(parent.to_path_buf());
        }
        if path.exists() {
            return Err(error(format!(
                "{} is not a project bundle; pass a .ezdit folder or a library project name",
                path.display()
            )));
        }
        let library = open_library(app_data)?;
        let matches: Vec<&ezdit_storage::LibraryEntry> = library
            .index()
            .entries
            .iter()
            .filter(|entry| {
                entry.id.as_str() == reference
                    || entry.name == reference
                    || entry.path.to_string_lossy() == reference
            })
            .collect();
        if matches.len() > 1 {
            return Err(error(format!(
                "project `{reference}` is ambiguous; pass a project id or bundle path instead"
            )));
        }
        if let Some(entry) = matches.first()
            && entry.path.is_dir()
        {
            return Ok(entry.path.clone());
        }
        return Err(error(format!(
            "no project `{reference}` was found; run `screenfast project list` or pass a .ezdit bundle path with --project"
        )));
    }
    let library = open_library(app_data)?;
    let last_opened = library.last_opened().and_then(|last| {
        library
            .index()
            .entries
            .iter()
            .find(|entry| &entry.id == last)
            .filter(|entry| entry.path.is_dir())
            .map(|entry| entry.path.clone())
    });
    let newest = library
        .newest_first()
        .into_iter()
        .find(|entry| entry.path.is_dir() && Bundle::exists(&entry.path))
        .map(|entry| entry.path.clone());
    last_opened
        .or(newest)
        .or_else(|| newest_scanned_bundle(app_data))
        .ok_or_else(|| {
            error(
                "no project specified and the library is empty; pass --project <path|id|name> or run `screenfast project create <name>`",
            )
        })
}
pub(crate) fn newest_scanned_bundle(app_data: &Path) -> Option<PathBuf> {
    let root = crate::engines::projects_root(app_data);
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in std::fs::read_dir(&root).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() && Bundle::exists(&path) {
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(time, _)| modified > *time) {
                best = Some((modified, path));
            }
        }
    }
    best.map(|(_, path)| path)
}
pub(crate) struct Outcome {
    pub(crate) human: String,
    pub(crate) json: Value,
}
impl Outcome {
    pub(crate) fn new(human: impl Into<String>, json: Value) -> Self {
        Self {
            human: human.into(),
            json,
        }
    }
}
pub(crate) type CliResult = Result<Outcome, CliError>;
pub(crate) type Handler = fn(&Globals, &Args) -> CliResult;
pub(crate) fn dispatch(
    globals: &Globals,
    entity: &str,
    tail: &[String],
    handlers: &[(&str, Handler)],
) -> CliResult {
    let names: Vec<&str> = handlers.iter().map(|(name, _)| *name).collect();
    let expected = names.join(", ");
    let Some(command) = tail.first() else {
        return Err(usage(format!("`{entity}` needs a subcommand: {expected}")));
    };
    let args = Args::parse(&tail[1..])?;
    for (name, handler) in handlers {
        if *name == command.as_str() {
            return handler(globals, &args);
        }
    }
    Err(usage(format!(
        "unknown {entity} subcommand `{command}`; expected {expected}"
    )))
}
pub(crate) fn list_outcome(
    key: &str,
    items: Vec<Value>,
    empty: &str,
    fmt: impl Fn(&Value) -> Option<String>,
) -> Outcome {
    let count = items.len();
    let human = if items.is_empty() {
        empty.to_owned()
    } else {
        items.iter().filter_map(&fmt).collect::<Vec<_>>().join("\n")
    };
    let mut map = serde_json::Map::new();
    map.insert(key.to_owned(), Value::from(items));
    map.insert("count".to_owned(), json!(count));
    Outcome::new(human, Value::Object(map))
}
pub(crate) trait CliSettings: Sized + 'static {
    const WRAP: &'static str;
    const SETTINGS: &'static [Setting<Self>];
    fn load(project: &Project) -> Self;
    fn json(&self) -> Value;
    fn human(&self) -> String;
    fn persist(&self, project: &mut Project);
}
pub(crate) fn settings_get<T: CliSettings>(globals: &Globals, _args: &Args) -> CliResult {
    let ctx = Ctx::load(globals)?;
    let state = T::load(&ctx.project);
    Ok(Outcome::new(state.human(), state.json()))
}
pub(crate) fn settings_set<T: CliSettings>(globals: &Globals, args: &Args) -> CliResult {
    let mut ctx = Ctx::load(globals)?;
    let mut state = T::load(&ctx.project);
    if parse::mutate_settings(args, &mut state, T::SETTINGS)? {
        ctx.mutate_project(|project| {
            state.persist(project);
            Ok(())
        })?;
    }
    Ok(Outcome::new(state.human(), keyed(T::WRAP, state.json())))
}
pub(crate) fn keyed(key: &str, value: Value) -> Value {
    let mut map = serde_json::Map::new();
    map.insert(key.to_owned(), value);
    Value::Object(map)
}
pub(crate) fn opt_json<T>(items: &Option<Vec<T>>, to_json: fn(&T) -> Value) -> Vec<Value> {
    items
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(to_json)
        .collect()
}
pub(crate) trait SortedItem: Clone + Sized {
    const LIST_KEY: &'static str;
    const JSON_KEY: &'static str;
    const NOUN: &'static str;
    const ERROR_NOUN: &'static str;
    const LIST_CMD: &'static str;
    const ID_ARG: &'static str;
    const EMPTY: &'static str;
    fn items(project: &Project) -> Vec<Self>;
    fn setter(project: &Arc<Project>, items: Vec<Self>) -> Arc<Project>;
    fn id_of(&self) -> &str;
    fn to_json(&self) -> Value;
    fn list_row(&self) -> String;
    fn human_added(&self) -> String;
    fn sort_key(&self) -> Option<f64> {
        None
    }
    fn build(args: &Args, project: &Project) -> Result<Self, CliError>;
    fn apply_update(&mut self, _args: &Args) -> Result<(), CliError> {
        Err(usage("update is not supported for this entity"))
    }
}
fn sort_items<T: SortedItem>(items: &mut [T]) {
    if items.first().is_some_and(|item| item.sort_key().is_some()) {
        items.sort_by(|a, b| {
            a.sort_key()
                .unwrap_or(0.0)
                .total_cmp(&b.sort_key().unwrap_or(0.0))
        });
    }
}
pub(crate) fn sorted_list<T: SortedItem>(globals: &Globals, _args: &Args) -> CliResult {
    let ctx = Ctx::load(globals)?;
    let items = T::items(&ctx.project);
    let human = if items.is_empty() {
        T::EMPTY.to_owned()
    } else {
        items
            .iter()
            .map(|item| item.list_row())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut map = serde_json::Map::new();
    map.insert(
        T::LIST_KEY.to_owned(),
        Value::from(items.iter().map(|i| i.to_json()).collect::<Vec<_>>()),
    );
    map.insert("count".to_owned(), json!(items.len()));
    Ok(Outcome::new(human, Value::Object(map)))
}
pub(crate) fn sorted_add<T: SortedItem>(globals: &Globals, args: &Args) -> CliResult {
    let mut ctx = Ctx::load(globals)?;
    let item = T::build(args, &ctx.project)?;
    let mut items = T::items(&ctx.project);
    items.push(item.clone());
    sort_items(&mut items);
    let before = ctx.arc();
    let next = T::setter(&before, items);
    ctx.save_arc(&before, next)?;
    Ok(Outcome::new(
        item.human_added(),
        keyed(T::JSON_KEY, item.to_json()),
    ))
}
pub(crate) fn sorted_remove<T: SortedItem>(globals: &Globals, args: &Args) -> CliResult {
    let id = args.pos(T::ID_ARG)?;
    let mut ctx = Ctx::load(globals)?;
    let mut items = T::items(&ctx.project);
    let message = format!(
        "no {} `{id}` exists; run `screenfast {}`",
        T::ERROR_NOUN,
        T::LIST_CMD
    );
    remove_or_error(&mut items, &id, message, |item: &T| item.id_of())?;
    sort_items(&mut items);
    let before = ctx.arc();
    let next = T::setter(&before, items);
    ctx.save_arc(&before, next)?;
    Ok(Outcome::new(
        format!("Removed {} {id}", T::NOUN),
        json!({"id": id, "removed": true}),
    ))
}
pub(crate) fn sorted_update<T: SortedItem>(globals: &Globals, args: &Args) -> CliResult {
    let id = args.pos(T::ID_ARG)?;
    let mut ctx = Ctx::load(globals)?;
    let mut items = T::items(&ctx.project);
    let message = format!(
        "no {} `{id}` exists; run `screenfast {}`",
        T::ERROR_NOUN,
        T::LIST_CMD
    );
    let updated = {
        let item = find_mut_or_error(&mut items, &id, message, |item: &T| item.id_of())?;
        item.apply_update(args)?;
        item.to_json()
    };
    sort_items(&mut items);
    let before = ctx.arc();
    let next = T::setter(&before, items);
    ctx.save_arc(&before, next)?;
    Ok(Outcome::new(
        format!("Updated {} {id}", T::NOUN),
        keyed(T::JSON_KEY, updated),
    ))
}
pub(crate) fn find_mut_or_error<'a, T>(
    items: &'a mut [T],
    id: &str,
    message: String,
    id_of: impl Fn(&T) -> &str,
) -> Result<&'a mut T, CliError> {
    items
        .iter_mut()
        .find(|item| id_of(item) == id)
        .ok_or_else(|| error(message))
}
pub(crate) fn remove_or_error<T>(
    items: &mut Vec<T>,
    id: &str,
    message: String,
    id_of: impl Fn(&T) -> &str,
) -> Result<(), CliError> {
    if !items.iter().any(|item| id_of(item) == id) {
        return Err(error(message));
    }
    items.retain(|item| id_of(item) != id);
    Ok(())
}
pub(crate) struct RegenSummary {
    pub(crate) first: usize,
    pub(crate) second: usize,
    pub(crate) clips: Vec<String>,
    pub(crate) warnings: Vec<String>,
}
pub(crate) fn regenerate_all<F>(
    ctx: &mut Ctx,
    options: crate::flows::recording::AutoEditOptions,
    noun: &str,
    counter: F,
) -> Result<RegenSummary, CliError>
where
    F: Fn(&crate::flows::recording::AutoEditResult) -> (usize, usize),
{
    let paths = ctx.paths();
    let screen_clips: Vec<ezdit_core::ClipId> = ctx
        .project
        .clips()
        .filter(|clip| clip.kind == ClipKind::Screen)
        .map(|clip| clip.id.clone())
        .collect();
    if screen_clips.is_empty() {
        return Err(error(format!(
            "no screen clip exists to generate {noun} from; import a screen recording with telemetry first"
        )));
    }
    let mut summary = RegenSummary {
        first: 0,
        second: 0,
        clips: Vec::new(),
        warnings: Vec::new(),
    };
    for clip_id in &screen_clips {
        let Some(telemetry) = ezdit_storage::telemetry_for_clip(&ctx.project, clip_id, &paths)
        else {
            summary.warnings.push(format!(
                "clip {} has no telemetry sidecar",
                clip_id.as_str()
            ));
            continue;
        };
        let result = crate::flows::recording::regenerate_auto_edit(
            &ctx.project,
            clip_id,
            &telemetry,
            &options,
        );
        let (first, second) = counter(&result);
        summary.first += first;
        summary.second += second;
        summary.clips.push(clip_id.as_str().to_owned());
        if let Some(warning) = result.warning {
            summary.warnings.push(warning);
        }
        ctx.project = Arc::new(result.project);
    }
    if summary.clips.is_empty() {
        return Err(error(
            "no telemetry was found for any screen clip; record with ScreenFast or place a telemetry sidecar in the bundle first",
        ));
    }
    Arc::make_mut(&mut ctx.project).updated_at = ezdit_model::now_iso8601();
    ctx.save(ctx.project.clone())?;
    Ok(summary)
}
pub(crate) struct CliRun {
    pub(crate) code: i32,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}
/// Returns `true` when `argv` (including program name) selects CLI mode.
pub fn should_run_cli(argv: &[String]) -> bool {
    let tokens: Vec<String> = argv.iter().skip(1).cloned().collect();
    if tokens.is_empty() {
        return false;
    }
    let Ok((_, rest)) = extract_globals(&tokens) else {
        return true;
    };
    for arg in &rest {
        match arg.as_str() {
            "--snap" | "--tree" | "--script" => return false,
            "--help" | "-h" | "--version" | "-V" => return true,
            _ if SUBCOMMANDS.contains(&arg.as_str()) => return true,
            _ if arg.starts_with('-') => continue,
            _ => return !arg.ends_with(".ezdit") && !Path::new(arg).exists(),
        }
    }
    true
}
pub(crate) fn run_cli(argv: &[String]) -> CliRun {
    match run_inner(argv) {
        Ok((code, stdout, stderr)) => CliRun {
            code,
            stdout,
            stderr,
        },
        Err((code, stderr)) => CliRun {
            code,
            stdout: String::new(),
            stderr,
        },
    }
}
/// Runs the CLI and prints its captured output; returns the process exit code.
pub fn main_entry(argv: &[String]) -> i32 {
    let run = run_cli(argv);
    if !run.stdout.is_empty() {
        print!("{}", run.stdout);
    }
    if !run.stderr.is_empty() {
        eprint!("{}", run.stderr);
    }
    run.code
}
fn run_inner(argv: &[String]) -> Result<(i32, String, String), (i32, String)> {
    let tokens: Vec<String> = argv.iter().skip(1).cloned().collect();
    let (globals, rest) = extract_globals(&tokens)?;
    if rest.iter().any(|t| t == "--help" || t == "-h") {
        let json_text = globals
            .json
            .then(|| serde_json::to_string_pretty(&json!({"help": HELP_TEXT})).unwrap_or_default());
        return Ok((
            0,
            match json_text {
                Some(text) => format!("{text}\n"),
                None => HELP_TEXT.to_owned(),
            },
            String::new(),
        ));
    }
    if rest.iter().any(|t| t == "--version" || t == "-V") {
        let version = env!("CARGO_PKG_VERSION");
        let stdout = if globals.json {
            format!("{}\n", json!({"name": "screenfast", "version": version}))
        } else {
            format!("screenfast {version}\n")
        };
        return Ok((0, stdout, String::new()));
    }
    match route(&globals, &rest) {
        Ok(outcome) => {
            let stdout = if globals.json {
                match serde_json::to_string_pretty(&outcome.json) {
                    Ok(text) => format!("{text}\n"),
                    Err(e) => return Err((1, format_error_json(&error(e.to_string())))),
                }
            } else if outcome.human.is_empty() {
                String::new()
            } else if outcome.human.ends_with('\n') {
                outcome.human
            } else {
                format!("{}\n", outcome.human)
            };
            Ok((0, stdout, String::new()))
        }
        Err(e) => Err((e.exit_code(), format_error(&globals, &e))),
    }
}
fn format_error(globals: &Globals, e: &CliError) -> String {
    if globals.json {
        format_error_json(e)
    } else {
        format!("error: {}\n", e.message())
    }
}
fn format_error_json(e: &CliError) -> String {
    let value = json!({"ok": false, "error": e.message(), "code": e.code()});
    match serde_json::to_string_pretty(&value) {
        Ok(text) => format!("{text}\n"),
        Err(_) => format!("error: {}\n", e.message()),
    }
}
fn extract_globals(tokens: &[String]) -> Result<(Globals, Vec<String>), (i32, String)> {
    let mut globals = Globals {
        json: false,
        project: None,
        app_data: None,
    };
    let mut rest: Vec<String> = Vec::with_capacity(tokens.len());
    let mut index = 0_usize;
    while index < tokens.len() {
        let token = &tokens[index];
        if token == "--json" {
            globals.json = true;
            index += 1;
        } else if token == "--project" || token == "--app-data" {
            let name = &token[2..];
            let Some(value) = tokens.get(index + 1).filter(|v| !v.starts_with("--")) else {
                let e = usage(format!(
                    "--{name} needs a value; run `screenfast --help` for usage"
                ));
                return Err((e.exit_code(), format_error(&globals, &e)));
            };
            if name == "project" {
                globals.project = Some(value.clone());
            } else {
                globals.app_data = Some(PathBuf::from(value));
            }
            index += 2;
        } else if let Some(value) = token.strip_prefix("--project=") {
            globals.project = Some(value.to_owned());
            index += 1;
        } else if let Some(value) = token.strip_prefix("--app-data=") {
            globals.app_data = Some(PathBuf::from(value));
            index += 1;
        } else {
            rest.push(token.clone());
            index += 1;
        }
    }
    Ok((globals, rest))
}
fn route(globals: &Globals, rest: &[String]) -> CliResult {
    let Some(command) = rest.first() else {
        return Err(usage(
            "no command given; run `screenfast --help` for usage (or launch screenfast with no arguments for the GUI)",
        ));
    };
    let tail = &rest[1..];
    match command.as_str() {
        "project" => dispatch(globals, "project", tail, project::HANDLERS),
        "media" => dispatch(globals, "media", tail, media::HANDLERS),
        "track" => dispatch(globals, "track", tail, timeline::TRACK_HANDLERS),
        "clip" => dispatch(globals, "clip", tail, timeline::CLIP_HANDLERS),
        "canvas" => dispatch(globals, "canvas", tail, effects::CANVAS_HANDLERS),
        "zoom" => dispatch(globals, "zoom", tail, effects::ZOOM_HANDLERS),
        "blur" => dispatch(globals, "blur", tail, effects::BLUR_HANDLERS),
        "cursor" => dispatch(globals, "cursor", tail, effects::CURSOR_HANDLERS),
        "audio" => dispatch(globals, "audio", tail, effects::AUDIO_HANDLERS),
        "captions" => dispatch(globals, "captions", tail, text::CAPTION_HANDLERS),
        "keys" => dispatch(globals, "keys", tail, text::KEY_HANDLERS),
        "export" => export::run(globals, tail),
        "record" => dispatch(globals, "record", tail, record::HANDLERS),
        other => Err(usage(format!(
            "unknown command `{other}`; run `screenfast --help` for usage"
        ))),
    }
}
pub(crate) fn enum_str<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value).map_or_else(
        |_| String::new(),
        |v| v.as_str().map_or_else(|| v.to_string(), str::to_owned),
    )
}
pub(crate) fn clip_json(track: &Track, clip: &Clip) -> Value {
    let speed = clip
        .extra
        .get("speed")
        .and_then(Value::as_f64)
        .unwrap_or(1.0);
    json!({
        "id": clip.id.as_str(), "name": clip.name, "kind": enum_str(&clip.kind),
        "trackId": track.id.as_str(), "trackKind": enum_str(&track.kind),
        "start": clip.start, "duration": clip.duration, "end": clip.start + clip.duration,
        "sourceIn": clip.source_in, "mediaId": clip.media_id.as_ref().map(|id| id.as_str()),
        "volume": clip.volume, "muted": clip.muted, "speed": speed,
        "fadeIn": clip.fade_in, "fadeOut": clip.fade_out,
        "videoFadeIn": clip.video_fade_in, "videoFadeOut": clip.video_fade_out,
        "transform": {"x": clip.transform.x, "y": clip.transform.y,
            "width": clip.transform.width, "height": clip.transform.height,
            "scale": clip.transform.scale, "rotation": clip.transform.rotation,
            "opacity": clip.transform.opacity, "radius": clip.transform.radius},
        "effects": {"cursor": clip.effects.cursor,
            "cursorStyle": clip.effects.cursor_style.map(|s| enum_str(&s)),
            "cursorSize": clip.effects.cursor_size, "cursorIdleHide": clip.effects.cursor_idle_hide,
            "motionBlur": clip.effects.motion_blur, "matte": clip.effects.matte,
            "matteSoftness": clip.effects.matte_softness},
        "shadow": serde_json::to_value(clip.shadow).unwrap_or(Value::Null),
        "mask": serde_json::to_value(&clip.mask).unwrap_or(Value::Null),
        "frame": serde_json::to_value(&clip.frame).unwrap_or(Value::Null),
        "crop": serde_json::to_value(clip.crop).unwrap_or(Value::Null),
        "extra": clip.extra.clone(),
    })
}
pub(crate) fn track_json(track: &Track) -> Value {
    json!({
        "id": track.id.as_str(), "kind": enum_str(&track.kind), "name": track.name,
        "muted": track.muted, "locked": track.locked, "clipCount": track.clips.len(),
        "clips": track.clips.iter().map(|clip| clip_json(track, clip)).collect::<Vec<_>>(),
    })
}
pub(crate) fn track_json_by_id(project: &Project, track_id: &str) -> Value {
    project
        .tracks
        .iter()
        .find(|track| track.id.as_str() == track_id)
        .map(track_json)
        .unwrap_or(Value::Null)
}
pub(crate) fn asset_json(asset: &ezdit_model::ProjectAsset) -> Value {
    json!({
        "id": asset.id.as_str(), "name": asset.name, "relPath": asset.rel_path,
        "absPath": asset.abs_path, "fingerprint": asset.fingerprint,
        "metadata": serde_json::to_value(&asset.metadata).unwrap_or(Value::Null),
    })
}
pub(crate) fn extra_object(project: &Project, key: &str) -> Option<serde_json::Map<String, Value>> {
    project.extra.get(key).and_then(Value::as_object).cloned()
}
pub(crate) fn put_extra_object(project: &mut Project, key: &str, value: Value) -> bool {
    let previous = project.extra.get(key).cloned();
    if previous.as_ref() == Some(&value) {
        return false;
    }
    project.extra.insert(key.to_owned(), value);
    true
}
pub(crate) fn obj_f64(map: &serde_json::Map<String, Value>, key: &str) -> Option<f64> {
    map.get(key)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
}
pub(crate) fn obj_bool(map: &serde_json::Map<String, Value>, key: &str) -> Option<bool> {
    map.get(key).and_then(Value::as_bool)
}
pub(crate) fn obj_string(map: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    map.get(key).and_then(Value::as_str).map(str::to_owned)
}
pub(crate) fn require_clip<'a>(
    project: &'a Project,
    clip_id: &str,
) -> Result<(&'a Track, &'a Clip), CliError> {
    let id = ezdit_core::ClipId::from(clip_id);
    let Some(track) = project.find_track_of_clip(&id) else {
        return Err(error(format!(
            "no clip `{clip_id}` exists in this project; run `screenfast clip list`"
        )));
    };
    let clip = project
        .find_clip(&id)
        .ok_or_else(|| error(format!("no clip `{clip_id}` exists in this project")))?;
    Ok((track, clip))
}
pub(crate) fn require_track<'a>(
    project: &'a Project,
    track_id: &str,
) -> Result<&'a Track, CliError> {
    project
        .tracks
        .iter()
        .find(|track| track.id.as_str() == track_id)
        .ok_or_else(|| {
            error(format!(
                "no track `{track_id}` exists; run `screenfast track list`"
            ))
        })
}
pub(crate) fn clip_count(project: &Project) -> usize {
    project.tracks.iter().map(|track| track.clips.len()).sum()
}
pub(crate) const HELP_TEXT: &str = "\
screenfast — ScreenFast desktop editor, headless CLI

Usage:
  screenfast <command> [arguments] [--json] [--project <path|id|name>] [--app-data <dir>]
  screenfast --help | --version
  screenfast                       (no arguments: launches the GUI)
  screenfast <bundle.ezdit>        (opens the GUI on a project)

Global options (accepted anywhere):
  --json                    Machine-readable JSON on stdout (errors are JSON on stderr)
  --project <p>             .ezdit bundle path, library project id, or project name
  --app-data <dir>          App-data dir holding the library (default: platform app data)
  Exit codes: 0 ok, 1 error, 2 usage

Commands:
  project list
  project create <name> [--path <dir>] [--width 1920] [--height 1080] [--fps 60]
  project info [--project <p>]
  project rename <new-name> [--project <p>]
  project delete <project> --yes
  project dump [--project <p>]

  media import <file> [--project <p>] [--track <id>] [--at <sec>] [--no-place]
  media youtube <url> [--audio|--video] [--place] [--project <p>] [--track <id>] [--at <sec>]
  media list [--project <p>]
  media remove <asset-id> [--project <p>]
  media probe <file>

  track list [--project <p>]
  track add <video|audio|webcam|sfx> [--name <n>] [--project <p>]
  track remove <track-id> [--project <p>]
  track set <track-id> [--mute true|false] [--lock true|false] [--name <n>] [--project <p>]

  clip list [--project <p>]
  clip move <clip-id> --start <sec> [--track <id>] [--project <p>]
  clip trim <clip-id> [--in <sec>] [--out <sec>] [--duration <sec>] [--project <p>]
  clip split <clip-id> --at <sec> [--project <p>]
  clip delete <clip-id> [--project <p>]
  clip set <clip-id> [--speed <f>] [--volume <f>] [--mute true|false] [--fade-in <sec>] [--fade-out <sec>]
             [--opacity <f>] [--rotate <deg>] [--x <px>] [--y <px>] [--width <px>] [--height <px>]
             [--radius <px>] [--shadow <f>] [--frame none|browser|window|macos|phone|laptop]
             [--webcam-shape rect|rounded|circle|square|full] [--webcam-matte true|false] [--project <p>]
  clip fill <clip-id> [--project <p>]
  clip center <clip-id> [--project <p>]

  canvas get [--project <p>]
  canvas set [--aspect 16:9|9:16|1:1|4:3] [--width <px>] [--height <px>] [--fps <f>] [--project <p>]
  canvas background [--kind solid|gradient|animated|image|video] [--color <#hex>] [--from <#hex>] [--to <#hex>]
                    [--preset <name>] [--asset <id-or-path>] [--padding <px>] [--blur <f>] [--project <p>]
  canvas presets

  zoom list [--project <p>]
  zoom add --start <sec> --end <sec> [--scale <f>] [--x <0..1>] [--y <0..1>] [--project <p>]
  zoom update <zoom-id> [--start <sec>] [--end <sec>] [--scale <f>] [--x <0..1>] [--y <0..1>] [--project <p>]
  zoom remove <zoom-id> [--project <p>]
  zoom auto [--project <p>]
  zoom settings [--enabled true|false] [--default-scale <f>] [--spotlight true|false] [--motion-blur <f>] [--project <p>]

  blur list [--project <p>]
  blur add --start <sec> --end <sec> --x <0..1> --y <0..1> --width <0..1> --height <0..1>
           [--intensity <f>] [--style gaussian|pixelate|solid] [--project <p>]
  blur update <blur-id> [--start <sec>] [--end <sec>] [--x <0..1>] [--y <0..1>] [--width <0..1>] [--height <0..1>]
            [--intensity <f>] [--style <s>] [--project <p>]
  blur remove <blur-id> [--project <p>]

  cursor get [--project <p>]
  cursor set [--enabled true|false] [--style precise|soft|outline] [--size <f>] [--smoothing <f>]
             [--click-highlight true|false] [--hide-idle true|false|<sec>] [--motion-blur <f>] [--project <p>]

  audio get [--project <p>]
  audio set [--master-volume <f>] [--click-volume <f>] [--click-mute true|false]
            [--typing-volume <f>] [--typing-mute true|false] [--project <p>]
  audio sfx-generate [--project <p>]

  captions list [--project <p>]
  captions add --start <sec> --end <sec> --text <str> [--project <p>]
  captions update <cue-id> [--start <sec>] [--end <sec>] [--text <str>] [--project <p>]
  captions remove <cue-id> [--project <p>]
  captions generate [--language <lang>] [--project <p>]
  captions style [--font sans|serif|mono] [--size <px>] [--position tl|tc|tr|ml|c|mr|bl|bc|br]
                 [--highlight-word true|false] [--project <p>]
  captions export-srt <output.srt> [--project <p>]
  captions export-vtt <output.vtt> [--project <p>]

  keys list [--project <p>]
  keys add --start <sec> --end <sec> --label <str> [--project <p>]
  keys remove <key-id> [--project <p>]
  keys generate [--project <p>]
  keys style [--enabled true|false] [--position tl|tc|tr|ml|c|mr|bl|bc|br] [--size <f>] [--opacity <f>] [--project <p>]

  export probe [--json]
  export run [--project <p>] --output <file> [--format auto|mp4|webm|gif]
             [--preset 1080p|720p|4k|vertical|square|gif] [--width <px>] [--height <px>] [--fps <f>]
             [--quality low|medium|high|lossless] [--hw auto|hardware|software] [--captions-srt] [--json]
  export --project <p> --output <file> ...            (shorthand for `export run`)

  record devices [--json]
  record hex-status [--json]

Examples:
  screenfast project create \"Launch demo\" --json
  screenfast --project \"Launch demo\" media import take.mp4 --at 0 --json
  screenfast --project ./Launch.ezdit clip set <clip-id> --speed 1.5 --volume 0.8
  screenfast --project <id> captions add --start 1 --end 3 --text \"Hello world\"
  screenfast --project <id> export run --output out.mp4 --preset 1080p --quality high --json
  screenfast record devices --json
";
#[cfg(test)]
pub(super) mod test_cli {
    pub(crate) fn tokens(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }
    pub(super) fn split_shell(cmd: &str) -> Vec<String> {
        let mut out = Vec::new();
        let (mut cur, mut quoted, mut has) = (String::new(), false, false);
        for ch in cmd.chars() {
            match ch {
                '"' => {
                    quoted = !quoted;
                    has = true;
                }
                ' ' if !quoted && has => {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
                _ => {
                    cur.push(ch);
                    has = true;
                }
            }
        }
        if has {
            out.push(cur);
        }
        out
    }
}
#[cfg(test)]
mod tests {
    use super::test_cli::{split_shell, tokens};
    use super::*;
    #[test]
    fn gui_paths_stay_gui_and_cli_paths_go_cli() {
        for (tail, expected) in [
            ("", false),
            ("--snap /tmp/x.png", false),
            ("--tree /tmp/t.json", false),
            ("--script /tmp/e.json", false),
            ("/tmp/Demo.ezdit", false),
            ("bogus", true),
            ("--help", true),
            ("--version", true),
            ("project list", true),
            ("--json project list", true),
            ("export --output x.mp4", true),
            ("--app-data /tmp/appdata project create Dbg", true),
            ("--app-data /tmp/appdata --project Dbg clip list", true),
            ("--project=/tmp/Demo.ezdit clip list", true),
            ("--project /tmp/Demo.ezdit --json export probe", true),
        ] {
            let mut argv = vec!["screenfast".to_owned()];
            argv.extend(split_shell(tail));
            assert_eq!(should_run_cli(&argv), expected, "{tail}");
        }
    }
    #[test]
    fn help_and_version_exit_zero() {
        let help = run_cli(&tokens(&["screenfast", "--help"]));
        assert_eq!(help.code, 0);
        assert!(help.stdout.contains("project create"));
        let version = run_cli(&tokens(&["screenfast", "--version", "--json"]));
        assert_eq!(version.code, 0);
        let parsed: Value = serde_json::from_str(&version.stdout).unwrap();
        assert_eq!(parsed["name"], "screenfast");
    }
}
