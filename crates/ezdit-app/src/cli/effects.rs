use super::media;
use super::parse::{self, Args, CliError, NumRule, Setting, usage};
use super::{
    CliResult, CliSettings, Ctx, Globals, Handler, Outcome, SortedItem, enum_str, error,
    extra_object, obj_bool, obj_f64, obj_string, opt_json, put_extra_object, regenerate_all,
    settings_get, settings_set, sorted_add, sorted_list, sorted_remove, sorted_update,
};
use crate::engines::{
    BUNDLED_BACKGROUND_IMAGES, BUNDLED_BACKGROUND_VIDEOS, BundledBackground, bundled_background,
};
use crate::flows::recording::AutoEditOptions;
use crate::inspector::pure::{BACKGROUND_PRESETS, ZOOM_DEFAULT_SCALE, create_zoom_segment};
use ezdit_core::BlurBlockId;
use ezdit_model::{
    BackgroundType, BlurBlock, CursorStyle, GradientPreset, MediaKind, Project, ZoomEffect,
    ZoomFocusMode, ZoomSegment,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
const CURSOR_KEY: &str = "cliCursor";
const AUDIO_KEY: &str = "cliAudio";
const ZOOM_KEY: &str = "cliZoomSettings";
fn bg_kind(kind: MediaKind) -> BackgroundType {
    if kind == MediaKind::Image {
        BackgroundType::Image
    } else {
        BackgroundType::Video
    }
}
pub(crate) const CANVAS_HANDLERS: &[(&str, Handler)] = &[
    ("get", canvas_get),
    ("set", canvas_set),
    ("background", canvas_background),
    ("presets", presets_cmd),
];
fn canvas_get(globals: &Globals, _args: &Args) -> CliResult {
    let ctx = Ctx::load(globals)?;
    Ok(Outcome::new(
        canvas_human(&ctx.project),
        canvas_json(&ctx.project),
    ))
}
fn canvas_human(project: &Project) -> String {
    format!(
        "{}x{} @ {:.0}fps",
        project.canvas.width, project.canvas.height, project.canvas.fps
    )
}
fn canvas_json(project: &Project) -> Value {
    json!({"width": project.canvas.width, "height": project.canvas.height,
        "fps": project.canvas.fps, "aspect": aspect_label(project.canvas.width, project.canvas.height),
        "background": background_json(project)})
}
fn aspect_label(width: u32, height: u32) -> String {
    if width == 0 || height == 0 {
        return "0:0".to_owned();
    }
    let divisor = gcd(width, height);
    format!("{}:{}", width / divisor, height / divisor)
}
fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}
fn canvas_set(globals: &Globals, args: &Args) -> CliResult {
    let aspect = args.get("aspect").map(aspect_preset).transpose()?;
    let width = parse::positive_u32(args, "width")?;
    let height = parse::positive_u32(args, "height")?;
    let fps = parse::positive_f64(args, "fps")?;
    let mut ctx = Ctx::load(globals)?;
    let project = ctx.mutate_project(|p| {
        if let Some((w, h)) = aspect {
            p.canvas.width = w;
            p.canvas.height = h;
        }
        if let Some(w) = width {
            p.canvas.width = w;
        }
        if let Some(h) = height {
            p.canvas.height = h;
        }
        if let Some(fps) = fps {
            p.canvas.fps = fps;
        }
        Ok(())
    })?;
    Ok(Outcome::new(canvas_human(&project), canvas_json(&project)))
}
fn aspect_preset(raw: &str) -> Result<(u32, u32), CliError> {
    parse::parse_choice(
        raw.trim(),
        "--aspect",
        "16:9, 9:16, 1:1 or 4:3",
        &[
            ("16:9", (1920, 1080)),
            ("9:16", (1080, 1920)),
            ("1:1", (1080, 1080)),
            ("4:3", (1440, 1080)),
        ],
    )
}
pub(crate) fn background_kind_name(kind: BackgroundType) -> &'static str {
    match kind {
        BackgroundType::Color => "solid",
        BackgroundType::Gradient => "gradient",
        BackgroundType::Image => "image",
        BackgroundType::Video => "video",
    }
}
fn background_json(project: &Project) -> Value {
    let bg = &project.background;
    json!({"kind": background_kind_name(bg.kind), "type": enum_str(&bg.kind),
        "from": bg.from, "to": bg.to, "angle": bg.angle, "url": bg.url, "blur": bg.blur,
        "gradient": bg.gradient.map(|g| enum_str(&g)), "preset": bg.preset.map(|p| enum_str(&p)),
        "assetId": bg.asset_id.as_ref().map(|id| id.as_str()), "duration": bg.duration,
        "padding": bg.padding})
}
fn slugify(value: &str) -> String {
    let s: String = value
        .to_ascii_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    s.trim_matches('-').to_owned()
}
fn animated_preset(raw: &str) -> Option<GradientPreset> {
    match raw.to_ascii_lowercase().as_str() {
        "aurora" => Some(GradientPreset::Aurora),
        "mesh" => Some(GradientPreset::Mesh),
        "waves" | "wave" => Some(GradientPreset::Waves),
        "plasma" => Some(GradientPreset::Plasma),
        "sunset" => Some(GradientPreset::Sunset),
        "silk" => Some(GradientPreset::Silk),
        _ => None,
    }
}
fn bg_color_assign(bg: &mut ezdit_model::Background, raw: &str) -> Result<(), CliError> {
    bg.from = raw.to_owned();
    if bg.kind == BackgroundType::Color {
        bg.to = raw.to_owned();
    }
    Ok(())
}
fn bg_from_assign(bg: &mut ezdit_model::Background, raw: &str) -> Result<(), CliError> {
    bg.from = raw.to_owned();
    Ok(())
}
fn bg_to_assign(bg: &mut ezdit_model::Background, raw: &str) -> Result<(), CliError> {
    bg.to = raw.to_owned();
    Ok(())
}
fn canvas_background(globals: &Globals, args: &Args) -> CliResult {
    let mut ctx = Ctx::load(globals)?;
    let mut project = (*ctx.project).clone();
    let mut imported_asset: Option<ezdit_model::ProjectAsset> = None;
    let mut asset_kind: Option<BackgroundType> = None;
    if let Some(raw) = args.get("asset") {
        let raw_path = std::path::Path::new(raw);
        let resolved = if raw_path.is_file() {
            let asset_id = ezdit_core::AssetId::from(ezdit_model::fresh_id());
            let mut registry = ezdit_storage::FileRegistry::from_project(ctx.paths(), &project);
            let mut record = registry
                .register_asset(asset_id.clone(), raw_path, true)
                .map_err(|e| error(format!("{e}")))?;
            if let Ok(probed) = media::probed_asset_record(raw_path, asset_id.clone()) {
                record.metadata = probed.metadata;
            }
            let resolved = (
                None,
                bg_kind(record.metadata.kind),
                (record.metadata.duration > 0.0).then_some(record.metadata.duration),
            );
            imported_asset = Some(record);
            Some(resolved)
        } else if let Some(preset) = bundled_background(&ezdit_core::AssetId::from(raw)) {
            project.background.url = None;
            Some((
                Some(ezdit_core::AssetId::from(preset.asset_id)),
                bg_kind(preset.kind),
                (preset.duration > 0.0).then_some(preset.duration),
            ))
        } else if let Some(asset) = project
            .assets
            .clone()
            .unwrap_or_default()
            .iter()
            .find(|e| e.id.as_str() == raw || e.name == raw)
            .cloned()
        {
            Some((
                Some(asset.id.clone()),
                bg_kind(asset.metadata.kind),
                (asset.metadata.duration > 0.0).then_some(asset.metadata.duration),
            ))
        } else {
            return Err(error(format!(
                "no background asset `{raw}` was found; pass a project asset id, a built-in preset id, or a file path"
            )));
        };
        if let Some((asset_id, kind, duration)) = resolved {
            if let Some(asset_id) = asset_id {
                project.background.asset_id = Some(asset_id);
            }
            asset_kind = Some(kind);
            project.background.duration = duration;
        }
    }
    if let Some(kind_raw) = args.get("kind") {
        project.background.kind = match kind_raw.to_ascii_lowercase().as_str() {
            "solid" | "color" => BackgroundType::Color,
            "gradient" => BackgroundType::Gradient,
            "animated" => BackgroundType::Gradient,
            "image" => BackgroundType::Image,
            "video" => BackgroundType::Video,
            other => {
                return Err(usage(format!(
                    "--kind must be solid, gradient, animated, image or video, got `{other}`"
                )));
            }
        };
        if kind_raw.eq_ignore_ascii_case("animated") && project.background.preset.is_none() {
            project.background.preset = Some(GradientPreset::Aurora);
        }
    } else if let Some(kind) = asset_kind {
        project.background.kind = kind;
    }
    if let Some(preset_raw) = args.get("preset") {
        apply_background_preset(&mut project, preset_raw)?;
    }
    parse::mutate_settings(
        args,
        &mut project.background,
        &[
            Setting::Str("color", bg_color_assign),
            Setting::Str("from", bg_from_assign),
            Setting::Str("to", bg_to_assign),
            Setting::Num("padding", |b, v| b.padding = Some(v), NumRule::NonNegative),
            Setting::Num("blur", |b, v| b.blur = v, NumRule::NonNegative),
        ],
    )?;
    if let Some(record) = imported_asset {
        let list = project.assets.get_or_insert_with(Vec::new);
        list.retain(|entry| entry.id != record.id);
        list.push(record);
    }
    project.updated_at = ezdit_model::now_iso8601();
    let value = background_json(&project);
    let human = format!(
        "Background: {} {} → {}",
        value["kind"].as_str().unwrap_or("?"),
        project.background.from,
        project.background.to
    );
    ctx.save(Arc::new(project))?;
    Ok(Outcome::new(
        human,
        json!({"background": background_json(&ctx.project),
        "projectId": ctx.project.id.as_str()}),
    ))
}
fn apply_background_preset(project: &mut Project, raw: &str) -> Result<(), CliError> {
    let wanted = slugify(raw);
    for preset in BUNDLED_BACKGROUND_IMAGES
        .iter()
        .chain(BUNDLED_BACKGROUND_VIDEOS.iter())
    {
        let stem = preset
            .file_name
            .trim_end_matches(".webp")
            .trim_end_matches(".mp4");
        if preset.asset_id == raw || slugify(preset.name) == wanted || slugify(stem) == wanted {
            project.background.kind = bg_kind(preset.kind);
            project.background.asset_id = Some(ezdit_core::AssetId::from(preset.asset_id));
            project.background.url = None;
            project.background.duration = (preset.duration > 0.0).then_some(preset.duration);
            return Ok(());
        }
    }
    for preset in BACKGROUND_PRESETS {
        if slugify(preset.name) == wanted {
            project.background.kind = BackgroundType::Gradient;
            project.background.from = preset.from.to_owned();
            project.background.to = preset.to.to_owned();
            project.background.angle = preset.angle;
            project.background.preset = preset.motion;
            return Ok(());
        }
    }
    if let Some(motion) = animated_preset(raw) {
        project.background.kind = BackgroundType::Gradient;
        project.background.preset = Some(motion);
        return Ok(());
    }
    Err(usage(format!(
        "unknown background preset `{raw}`; run `screenfast canvas presets` for the list"
    )))
}
fn presets_cmd(_globals: &Globals, _args: &Args) -> CliResult {
    Ok(Outcome::new(presets_human(), presets_json()))
}
fn presets_json() -> Value {
    let gradient: Vec<Value> = BACKGROUND_PRESETS
        .iter()
        .map(|p| {
            json!({"name": p.name, "slug": slugify(p.name), "from": p.from, "to": p.to,
            "angle": p.angle, "motion": p.motion.map(|m| enum_str(&m))})
        })
        .collect();
    let animated: Vec<Value> = ["aurora", "mesh", "waves", "plasma", "sunset", "silk"]
        .iter()
        .map(|name| json!({"name": name}))
        .collect();
    let bundled = |presets: &[BundledBackground]| -> Vec<Value> {
        presets
            .iter()
            .map(|p| {
                json!({"id": p.asset_id, "name": p.name, "slug": slugify(p.name),
                "fileName": p.file_name, "kind": enum_str(&p.kind), "duration": p.duration,
                "width": p.width, "height": p.height, "from": p.from, "to": p.to})
            })
            .collect()
    };
    json!({"gradient": gradient, "animated": animated,
        "image": bundled(BUNDLED_BACKGROUND_IMAGES),
        "video": bundled(BUNDLED_BACKGROUND_VIDEOS),
        "solid": [{"name": "Graphite", "color": "#151513"}, {"name": "Emerald", "color": "#022c22"},
            {"name": "Aurora", "color": "#083344"}, {"name": "Cobalt", "color": "#172554"},
            {"name": "Sunset", "color": "#831843"}, {"name": "Orchid", "color": "#3b0764"},
            {"name": "Bone", "color": "#f2efe9"}]})
}
fn presets_human() -> String {
    let mut lines = vec!["Gradient presets:".to_owned()];
    for p in BACKGROUND_PRESETS {
        lines.push(format!("  {} ({} → {})", p.name, p.from, p.to));
    }
    lines.push("Animated presets: aurora, mesh, waves, plasma, sunset, silk".to_owned());
    for (title, presets) in [
        ("Built-in images:", BUNDLED_BACKGROUND_IMAGES),
        ("Built-in videos:", BUNDLED_BACKGROUND_VIDEOS),
    ] {
        lines.push(title.to_owned());
        for p in presets {
            lines.push(format!("  {} ({})", p.name, p.asset_id));
        }
    }
    lines.join("\n")
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ZoomSettings {
    enabled: bool,
    default_scale: f64,
    spotlight: bool,
    motion_blur: f64,
    effect: ZoomEffect,
}
fn parse_zoom_effect(value: &str) -> Result<ZoomEffect, CliError> {
    serde_json::from_value::<ZoomEffect>(Value::String(value.to_owned())).map_err(|_| {
        usage(format!("unknown zoom effect `{value}`; expected classic, tilt-3d, dynamic-3d, dolly, float or lens")) })
}
impl Default for ZoomSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            default_scale: ZOOM_DEFAULT_SCALE,
            spotlight: false,
            motion_blur: 0.0,
            effect: ZoomEffect::Classic,
        }
    }
}
fn zoom_effect_assign(settings: &mut ZoomSettings, raw: &str) -> Result<(), CliError> {
    settings.effect = parse_zoom_effect(raw)?;
    Ok(())
}
impl CliSettings for ZoomSettings {
    const WRAP: &'static str = "settings";
    const SETTINGS: &'static [Setting<Self>] = &[
        Setting::Bool("enabled", |s, v| s.enabled = v),
        Setting::Num(
            "default-scale",
            |s, v| s.default_scale = v,
            NumRule::AtLeast(1.0),
        ),
        Setting::Bool("spotlight", |s, v| s.spotlight = v),
        Setting::Str("effect", zoom_effect_assign),
        Setting::Num(
            "motion-blur",
            |s, v| s.motion_blur = v,
            NumRule::NonNegative,
        ),
    ];
    fn load(project: &Project) -> Self {
        let extra = extra_object(project, ZOOM_KEY);
        let mut settings: ZoomSettings = extra
            .clone()
            .map(Value::Object)
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        if extra.is_none_or(|map| !map.contains_key("effect")) {
            settings.effect = project.zoom_effect();
        }
        settings
    }
    fn json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
    fn human(&self) -> String {
        format!(
            "zoom: enabled={} defaultScale={} spotlight={} motionBlur={} effect={}",
            self.enabled,
            self.default_scale,
            self.spotlight,
            self.motion_blur,
            self.effect.as_str()
        )
    }
    fn persist(&self, project: &mut Project) {
        put_extra_object(project, ZOOM_KEY, self.json());
        project.set_zoom_effect(self.effect);
    }
}
fn zoom_json(segment: &ZoomSegment) -> Value {
    let mut value = serde_json::to_value(segment).unwrap_or(Value::Null);
    if let Some(map) = value.as_object_mut() {
        map.insert("focusX".to_owned(), json!(segment.focus.x));
        map.insert("focusY".to_owned(), json!(segment.focus.y));
    }
    value
}
fn focus_x(s: &mut ZoomSegment, v: f64) {
    s.focus.x = v;
    s.focus.mode = ZoomFocusMode::Fixed;
}
fn focus_y(s: &mut ZoomSegment, v: f64) {
    s.focus.y = v;
    s.focus.mode = ZoomFocusMode::Fixed;
}
impl SortedItem for ZoomSegment {
    const LIST_KEY: &'static str = "zooms";
    const JSON_KEY: &'static str = "zoom";
    const NOUN: &'static str = "zoom";
    const ERROR_NOUN: &'static str = "zoom segment";
    const LIST_CMD: &'static str = "zoom list";
    const ID_ARG: &'static str = "<zoom-id>";
    const EMPTY: &'static str = "No zoom segments.";
    fn items(project: &Project) -> Vec<Self> {
        project.zooms.clone().unwrap_or_default()
    }
    fn setter(project: &Arc<Project>, items: Vec<Self>) -> Arc<Project> {
        ezdit_model::ops::set_project_zooms(project, items)
    }
    fn id_of(&self) -> &str {
        self.id.as_str()
    }
    fn to_json(&self) -> Value {
        zoom_json(self)
    }
    fn list_row(&self) -> String {
        let (id, start, end, scale) = (self.id.as_str(), self.start, self.end, self.scale);
        format!("{id}  {start:.2}s..{end:.2}s  x{scale}")
    }
    fn human_added(&self) -> String {
        let (id, start, end, scale) = (self.id.as_str(), self.start, self.end, self.scale);
        format!("Added zoom {id} ({start:.2}s..{end:.2}s x{scale})")
    }
    fn sort_key(&self) -> Option<f64> {
        Some(self.start)
    }
    fn build(args: &Args, project: &Project) -> Result<Self, CliError> {
        let (start, end) = parse::require_range(args)?;
        let settings = ZoomSettings::load(project);
        let scale = parse::opt_f64(args, "scale")?.unwrap_or(settings.default_scale);
        if scale < 1.0 {
            return Err(usage("--scale must be >= 1"));
        }
        let mut segment = create_zoom_segment(start, end - start, scale);
        segment.end = end;
        parse::apply_num(args, "x", &mut segment, focus_x, NumRule::Unit)?;
        parse::apply_num(args, "y", &mut segment, focus_y, NumRule::Unit)?;
        segment.spotlight = Some(ezdit_model::ZoomSpotlight {
            enabled: settings.spotlight,
            dim: 0.5,
            radius: 0.32,
            feather: 0.2,
        });
        Ok(segment)
    }
    fn apply_update(&mut self, args: &Args) -> Result<(), CliError> {
        parse::mutate_settings(
            args,
            self,
            &[
                Setting::Num("start", |s, v| s.start = v, NumRule::NonNegativeGot),
                Setting::Num("end", |s, v| s.end = v, NumRule::Any),
                Setting::Num("scale", |s, v| s.scale = v, NumRule::AtLeast(1.0)),
                Setting::Num("x", focus_x, NumRule::Unit),
                Setting::Num("y", focus_y, NumRule::Unit),
            ],
        )?;
        if self.end <= self.start {
            return Err(usage("--end must be after --start"));
        }
        if let Some(effect) = args.get("effect") {
            self.effect = if effect == "inherit" {
                None
            } else {
                Some(parse_zoom_effect(effect)?)
            };
        }
        Ok(())
    }
}
pub(crate) const ZOOM_HANDLERS: &[(&str, Handler)] = &[
    ("list", sorted_list::<ZoomSegment>),
    ("add", sorted_add::<ZoomSegment>),
    ("update", sorted_update::<ZoomSegment>),
    ("remove", sorted_remove::<ZoomSegment>),
    ("auto", zoom_auto),
    ("settings", settings_set::<ZoomSettings>),
];
fn zoom_auto(globals: &Globals, _args: &Args) -> CliResult {
    let mut ctx = Ctx::load(globals)?;
    let summary = regenerate_all(
        &mut ctx,
        AutoEditOptions {
            auto_zoom: true,
            keystrokes: false,
            sfx: false,
            ..Default::default()
        },
        "zoom",
        |r| (r.auto_zoom_added, 0),
    )?;
    let zooms = opt_json(&ctx.project.zooms, zoom_json);
    let clips = summary.clips.len();
    Ok(Outcome::new(
        format!(
            "Generated {} auto-zoom segment(s) for {} clip(s)",
            summary.first, clips
        ),
        json!({"added": summary.first, "clips": summary.clips, "warnings": summary.warnings, "zooms": zooms}),
    ))
}
fn blur_json(block: &BlurBlock) -> Value {
    let mut value = serde_json::to_value(block).unwrap_or(Value::Null);
    if let Some(map) = value.as_object_mut() {
        map.insert("end".to_owned(), json!(block.start + block.duration));
        map.insert("intensity".to_owned(), json!(block.strength));
        let style = block
            .extra
            .get("style")
            .and_then(Value::as_str)
            .unwrap_or("gaussian")
            .to_owned();
        map.insert("style".to_owned(), json!(style));
    }
    value
}
impl SortedItem for BlurBlock {
    const LIST_KEY: &'static str = "blurs";
    const JSON_KEY: &'static str = "blur";
    const NOUN: &'static str = "blur";
    const ERROR_NOUN: &'static str = "blur block";
    const LIST_CMD: &'static str = "blur list";
    const ID_ARG: &'static str = "<blur-id>";
    const EMPTY: &'static str = "No blur blocks.";
    fn items(project: &Project) -> Vec<Self> {
        project.blurs.clone().unwrap_or_default()
    }
    fn setter(project: &Arc<Project>, items: Vec<Self>) -> Arc<Project> {
        ezdit_model::ops::set_project_blurs(project, items)
    }
    fn id_of(&self) -> &str {
        self.id.as_str()
    }
    fn to_json(&self) -> Value {
        blur_json(self)
    }
    fn list_row(&self) -> String {
        let (id, start, end, x, y, w, h) = (
            self.id.as_str(),
            self.start,
            self.start + self.duration,
            self.x,
            self.y,
            self.width,
            self.height,
        );
        format!("{id}  {start:.2}s..{end:.2}s  ({x:.2},{y:.2} {w:.2}x{h:.2})")
    }
    fn human_added(&self) -> String {
        let (id, start, end) = (self.id.as_str(), self.start, self.start + self.duration);
        format!("Added blur {id} ({start:.2}s..{end:.2}s)")
    }
    fn sort_key(&self) -> Option<f64> {
        Some(self.start)
    }
    fn build(args: &Args, _project: &Project) -> Result<Self, CliError> {
        let (start, end) = parse::require_range(args)?;
        let x = parse::req_num(args, "x", NumRule::Unit)?;
        let y = parse::req_num(args, "y", NumRule::Unit)?;
        let width = parse::req_num(args, "width", NumRule::UnitPositive)?;
        let height = parse::req_num(args, "height", NumRule::UnitPositive)?;
        let strength = parse::opt_f64(args, "intensity")?.unwrap_or(0.85);
        NumRule::Range(0.0, 1.0, "--intensity must be between 0 and 1")
            .check("intensity", strength)?;
        let style = args
            .get("style")
            .map(blur_style)
            .transpose()?
            .unwrap_or_else(|| "gaussian".to_owned());
        let mut extra = serde_json::Map::new();
        extra.insert("style".to_owned(), json!(style));
        Ok(BlurBlock {
            id: BlurBlockId::from(ezdit_model::fresh_id()),
            start,
            duration: end - start,
            x,
            y,
            width,
            height,
            rotation: 0.0,
            strength,
            feather: 0.12,
            radius: Some(0.22),
            follow: Default::default(),
            fade: None,
            extra,
        })
    }
    fn apply_update(&mut self, args: &Args) -> Result<(), CliError> {
        parse::mutate_settings(
            args,
            self,
            &[
                Setting::Num("start", |b, v| b.start = v, NumRule::NonNegativeGot),
                Setting::Num("x", |b, v| b.x = v, NumRule::Unit),
                Setting::Num("y", |b, v| b.y = v, NumRule::Unit),
                Setting::Num("width", |b, v| b.width = v, NumRule::UnitPositive),
                Setting::Num("height", |b, v| b.height = v, NumRule::UnitPositive),
                Setting::Num(
                    "intensity",
                    |b, v| b.strength = v,
                    NumRule::Range(0.0, 1.0, "--intensity must be between 0 and 1"),
                ),
            ],
        )?;
        if let Some(end) = parse::opt_f64(args, "end")? {
            if end <= self.start {
                return Err(usage("--end must be after --start"));
            }
            self.duration = end - self.start;
        }
        if let Some(raw) = args.get("style") {
            let style = blur_style(raw)?;
            self.extra.insert("style".to_owned(), json!(style));
        }
        Ok(())
    }
}
pub(crate) const BLUR_HANDLERS: &[(&str, Handler)] = &[
    ("list", sorted_list::<BlurBlock>),
    ("add", sorted_add::<BlurBlock>),
    ("update", sorted_update::<BlurBlock>),
    ("remove", sorted_remove::<BlurBlock>),
];
fn blur_style(raw: &str) -> Result<String, CliError> {
    match raw.to_ascii_lowercase().as_str() {
        "gaussian" | "pixelate" | "solid" => Ok(raw.to_ascii_lowercase()),
        other => Err(usage(format!(
            "--style must be gaussian, pixelate or solid, got `{other}`"
        ))),
    }
}
#[derive(Clone, Debug)]
struct CursorState {
    enabled: bool,
    style: String,
    style_explicit: bool,
    size: f64,
    smoothing: f64,
    click_highlight: bool,
    hide_idle_seconds: f64,
    motion_blur: f64,
}
impl Default for CursorState {
    fn default() -> Self {
        Self {
            enabled: false,
            style: "precise".to_owned(),
            style_explicit: false,
            size: 1.0,
            smoothing: 0.3,
            click_highlight: true,
            hide_idle_seconds: 1.5,
            motion_blur: 0.0,
        }
    }
}
fn cursor_style_assign(state: &mut CursorState, raw: &str) -> Result<(), CliError> {
    state.style = enum_str(&parse_cursor_style(raw)?);
    state.style_explicit = true;
    Ok(())
}
fn cursor_hide_idle_assign(state: &mut CursorState, raw: &str) -> Result<(), CliError> {
    state.hide_idle_seconds = match raw.trim().parse::<f64>() {
        Ok(seconds) if seconds >= 0.0 => seconds,
        Ok(seconds) => return Err(usage(format!("--hide-idle must be >= 0, got {seconds}"))),
        Err(_) => {
            if parse::parse_bool("hide-idle", raw)? {
                1.5
            } else {
                0.0
            }
        }
    };
    Ok(())
}
impl CliSettings for CursorState {
    const WRAP: &'static str = "cursor";
    const SETTINGS: &'static [Setting<Self>] = &[
        Setting::Bool("enabled", |s, v| s.enabled = v),
        Setting::Str("style", cursor_style_assign),
        Setting::Num("size", |s, v| s.size = v, NumRule::Positive),
        Setting::Num("smoothing", |s, v| s.smoothing = v, NumRule::Unit),
        Setting::Bool("click-highlight", |s, v| s.click_highlight = v),
        Setting::Str("hide-idle", cursor_hide_idle_assign),
        Setting::Num(
            "motion-blur",
            |s, v| s.motion_blur = v,
            NumRule::NonNegative,
        ),
    ];
    fn load(project: &Project) -> Self {
        let mut state = CursorState::default();
        if let Some(clip) = project.clips().find(|c| {
            matches!(
                c.kind,
                ezdit_model::ClipKind::Screen | ezdit_model::ClipKind::Video
            )
        }) {
            let e = clip.effects;
            state.enabled = e.cursor;
            state.style = e
                .cursor_style
                .map(|s| enum_str(&s))
                .unwrap_or_else(|| "precise".to_owned());
            state.size = e.cursor_size.unwrap_or(1.0);
            state.hide_idle_seconds = e.cursor_idle_hide.unwrap_or(1.5);
            state.motion_blur = e.motion_blur;
        }
        if let Some(map) = extra_object(project, CURSOR_KEY) {
            state.enabled = obj_bool(&map, "enabled").unwrap_or(state.enabled);
            if let Some(style) = obj_string(&map, "style") {
                state.style = style;
            }
            state.size = obj_f64(&map, "size").unwrap_or(state.size);
            state.smoothing = obj_f64(&map, "smoothing").unwrap_or(state.smoothing);
            state.click_highlight =
                obj_bool(&map, "clickHighlight").unwrap_or(state.click_highlight);
            state.hide_idle_seconds =
                obj_f64(&map, "hideIdleSeconds").unwrap_or(state.hide_idle_seconds);
            state.motion_blur = obj_f64(&map, "motionBlur").unwrap_or(state.motion_blur);
        }
        state
    }
    fn json(&self) -> Value {
        json!({"enabled": self.enabled, "style": self.style, "size": self.size, "smoothing": self.smoothing,
            "clickHighlight": self.click_highlight, "hideIdle": self.hide_idle_seconds > 0.0,
            "hideIdleSeconds": self.hide_idle_seconds, "motionBlur": self.motion_blur})
    }
    fn human(&self) -> String {
        format!(
            "cursor: enabled={} style={} size={} smoothing={} clickHighlight={} hideIdle={}s motionBlur={}",
            self.enabled,
            self.style,
            self.size,
            self.smoothing,
            self.click_highlight,
            self.hide_idle_seconds,
            self.motion_blur
        )
    }
    fn persist(&self, project: &mut Project) {
        put_extra_object(project, CURSOR_KEY, self.json());
        let parsed_style = if self.style_explicit {
            parse_cursor_style(&self.style).ok()
        } else {
            None
        };
        for track in &mut project.tracks {
            for clip in &mut track.clips {
                if matches!(
                    clip.kind,
                    ezdit_model::ClipKind::Screen | ezdit_model::ClipKind::Video
                ) {
                    clip.effects.cursor = self.enabled;
                    if parsed_style.is_some() {
                        clip.effects.cursor_style = parsed_style;
                    }
                    clip.effects.cursor_size = Some(self.size);
                    clip.effects.cursor_idle_hide = Some(self.hide_idle_seconds);
                    clip.effects.motion_blur = self.motion_blur;
                }
            }
        }
    }
}
fn parse_cursor_style(raw: &str) -> Result<CursorStyle, CliError> {
    match raw.to_ascii_lowercase().as_str() {
        "precise" => Ok(CursorStyle::Precise),
        "soft" | "soft-dot" | "dot" => Ok(CursorStyle::Soft),
        "outline" => Ok(CursorStyle::Outline),
        "native" => Ok(CursorStyle::Native),
        other => Err(usage(format!(
            "--style must be precise, soft, outline or native, got `{other}`"
        ))),
    }
}
pub(crate) const CURSOR_HANDLERS: &[(&str, Handler)] = &[
    ("get", settings_get::<CursorState>),
    ("set", settings_set::<CursorState>),
];
#[derive(Clone, Debug, Default)]
struct AudioState {
    master_volume: f64,
    click_volume: f64,
    click_mute: bool,
    typing_volume: f64,
    typing_mute: bool,
}
impl AudioState {
    fn new() -> Self {
        Self {
            master_volume: 1.0,
            click_volume: 1.0,
            typing_volume: 1.0,
            ..Self::default()
        }
    }
}
fn sfx_family(clip: &ezdit_model::Clip, track_name: &str) -> Option<&'static str> {
    if clip.kind != ezdit_model::ClipKind::Audio {
        return None;
    }
    let media = clip.media_id.as_ref().map_or("", |id| id.as_str());
    let track = track_name.to_ascii_lowercase();
    if media == "sfx-typing" || track.contains("keys") {
        return Some("typing");
    }
    if media == "sfx-click" || track.contains("sfx") {
        return Some("click");
    }
    None
}
impl CliSettings for AudioState {
    const WRAP: &'static str = "audio";
    const SETTINGS: &'static [Setting<Self>] = &[
        Setting::Num(
            "master-volume",
            |s, v| s.master_volume = v,
            NumRule::NonNegative,
        ),
        Setting::Num(
            "click-volume",
            |s, v| s.click_volume = v,
            NumRule::NonNegative,
        ),
        Setting::Bool("click-mute", |s, v| s.click_mute = v),
        Setting::Num(
            "typing-volume",
            |s, v| s.typing_volume = v,
            NumRule::NonNegative,
        ),
        Setting::Bool("typing-mute", |s, v| s.typing_mute = v),
    ];
    fn load(project: &Project) -> Self {
        let mut state = AudioState::new();
        for track in &project.tracks {
            for clip in &track.clips {
                match sfx_family(clip, &track.name) {
                    Some("click") => {
                        state.click_volume = clip.volume;
                        state.click_mute = clip.muted;
                    }
                    Some("typing") => {
                        state.typing_volume = clip.volume;
                        state.typing_mute = clip.muted;
                    }
                    _ => {}
                }
            }
        }
        if let Some(map) = extra_object(project, AUDIO_KEY) {
            state.master_volume = obj_f64(&map, "masterVolume").unwrap_or(state.master_volume);
            state.click_volume = obj_f64(&map, "clickVolume").unwrap_or(state.click_volume);
            state.click_mute = obj_bool(&map, "clickMute").unwrap_or(state.click_mute);
            state.typing_volume = obj_f64(&map, "typingVolume").unwrap_or(state.typing_volume);
            state.typing_mute = obj_bool(&map, "typingMute").unwrap_or(state.typing_mute);
        }
        state
    }
    fn json(&self) -> Value {
        json!({"masterVolume": self.master_volume, "clickVolume": self.click_volume,
            "clickMute": self.click_mute, "typingVolume": self.typing_volume, "typingMute": self.typing_mute})
    }
    fn human(&self) -> String {
        let click_mute = if self.click_mute { " (muted)" } else { "" };
        let typing_mute = if self.typing_mute { " (muted)" } else { "" };
        format!(
            "audio: master={} click={}{} typing={}{}",
            self.master_volume, self.click_volume, click_mute, self.typing_volume, typing_mute
        )
    }
    fn persist(&self, project: &mut Project) {
        put_extra_object(project, AUDIO_KEY, self.json());
        for track in &mut project.tracks {
            for clip in &mut track.clips {
                match sfx_family(clip, &track.name.clone()) {
                    Some("click") => {
                        clip.volume = self.click_volume;
                        clip.muted = self.click_mute;
                    }
                    Some("typing") => {
                        clip.volume = self.typing_volume;
                        clip.muted = self.typing_mute;
                    }
                    _ => {}
                }
            }
        }
    }
}
pub(crate) const AUDIO_HANDLERS: &[(&str, Handler)] = &[
    ("get", settings_get::<AudioState>),
    ("set", settings_set::<AudioState>),
    ("sfx-generate", audio_sfx_generate),
];
fn audio_sfx_generate(globals: &Globals, _args: &Args) -> CliResult {
    let mut ctx = Ctx::load(globals)?;
    let summary = regenerate_all(
        &mut ctx,
        AutoEditOptions {
            auto_zoom: false,
            keystrokes: false,
            sfx: true,
            ..Default::default()
        },
        "SFX",
        |r| (r.sfx_clicks, r.sfx_bursts),
    )?;
    Ok(Outcome::new(
        format!(
            "Generated {} click and {} typing SFX clip(s)",
            summary.first, summary.second
        ),
        json!({"clicks": summary.first, "bursts": summary.second, "warnings": summary.warnings}),
    ))
}
