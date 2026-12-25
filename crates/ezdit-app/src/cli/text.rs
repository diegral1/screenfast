use super::parse::{self, Args, CliError, NumRule, Setting, usage};
use super::{
    CliResult, Ctx, Globals, Handler, Outcome, SortedItem, enum_str, error, extra_object, obj_bool,
    obj_f64, obj_string, opt_json, regenerate_all, sorted_add, sorted_list, sorted_remove,
    sorted_update,
};
use crate::flows::recording::AutoEditOptions;
use crate::inspector::pure::{
    create_keystroke, default_keystroke_style, resolve_caption_style, retext_caption,
    retext_keystroke, retime_caption,
};
use ezdit_model::{
    Caption, CaptionFont, CaptionId, CaptionPosition, CaptionStyle, KeystrokeChip, KeystrokeKind,
    KeystrokePosition,
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, sync::atomic::AtomicBool};
const CAPTION_STYLE_KEY: &str = ezdit_model::LEGACY_CAPTION_STYLE_KEY;
fn caption_json(caption: &Caption) -> Value {
    let mut value = serde_json::to_value(caption).unwrap_or(Value::Null);
    if let Some(map) = value.as_object_mut() {
        let style = resolve_caption_style(caption);
        map.insert(
            "resolvedStyle".to_owned(),
            serde_json::to_value(&style).unwrap_or(Value::Null),
        );
    }
    value
}
fn spread_words(text: &str, start: f64, end: f64) -> Vec<ezdit_model::CaptionWord> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    let slice = (end - start).max(0.1) / tokens.len() as f64;
    tokens
        .iter()
        .enumerate()
        .map(|(i, token)| ezdit_model::CaptionWord {
            text: (*token).to_owned(),
            start: start + slice * i as f64,
            end: start + slice * (i + 1) as f64,
        })
        .collect()
}
impl SortedItem for Caption {
    const LIST_KEY: &'static str = "captions";
    const JSON_KEY: &'static str = "caption";
    const NOUN: &'static str = "caption";
    const ERROR_NOUN: &'static str = "caption";
    const LIST_CMD: &'static str = "captions list";
    const ID_ARG: &'static str = "<cue-id>";
    const EMPTY: &'static str =
        "No captions yet. Run `screenfast captions add …` or `captions generate`.";
    fn items(project: &ezdit_model::Project) -> Vec<Self> {
        project.captions.clone()
    }
    fn setter(project: &Arc<ezdit_model::Project>, items: Vec<Self>) -> Arc<ezdit_model::Project> {
        ezdit_model::ops::set_project_captions(project, items)
    }
    fn id_of(&self) -> &str {
        self.id.as_str()
    }
    fn to_json(&self) -> Value {
        caption_json(self)
    }
    fn list_row(&self) -> String {
        let id = self.id.as_str();
        format!("{id}  {:.2}s..{:.2}s  {}", self.start, self.end, self.text)
    }
    fn human_added(&self) -> String {
        let (id, start, end) = (self.id.as_str(), self.start, self.end);
        format!("Added caption {id} ({start:.2}s..{end:.2}s)")
    }
    fn build(args: &Args, project: &ezdit_model::Project) -> Result<Self, CliError> {
        let (start, end) = parse::require_range(args)?;
        let text = parse::require_text(args, "text")?;
        Ok(Caption {
            id: CaptionId::from(ezdit_model::fresh_id()),
            start,
            end,
            text: text.clone(),
            words: spread_words(&text, start, end),
            style: project.caption_style(),
            extra: Default::default(),
        })
    }
    fn apply_update(&mut self, args: &Args) -> Result<(), CliError> {
        let start = parse::opt_f64(args, "start")?.unwrap_or(self.start);
        let end = parse::opt_f64(args, "end")?.unwrap_or(self.end);
        parse::non_negative("start", start)?;
        if end <= start {
            return Err(usage("--end must be after --start"));
        }
        if let Some(text) = args.get("text") {
            if text.trim().is_empty() {
                return Err(usage("--text must not be empty"));
            }
            let retexted = retext_caption(self, text);
            self.start = start;
            self.end = end;
            self.text = retexted.text;
            self.words = retexted.words;
        } else if start != self.start || end != self.end {
            let retimed = retime_caption(self, start, end);
            self.start = retimed.start;
            self.end = retimed.end;
            self.words = retimed.words;
        } else {
            self.start = start;
            self.end = end;
        }
        Ok(())
    }
}
fn caption_position(raw: &str) -> Result<CaptionPosition, CliError> {
    use CaptionPosition::*;
    parse::parse_choice(
        raw,
        "--position",
        "tl|tc|tr|ml|c|mr|bl|bc|br",
        &[
            ("tl", TopLeft),
            ("top-left", TopLeft),
            ("topleft", TopLeft),
            ("tc", Top),
            ("top", Top),
            ("top-center", Top),
            ("topcentre", Top),
            ("tr", TopRight),
            ("top-right", TopRight),
            ("topright", TopRight),
            ("ml", MiddleLeft),
            ("middle-left", MiddleLeft),
            ("c", Middle),
            ("center", Middle),
            ("centre", Middle),
            ("middle", Middle),
            ("mr", MiddleRight),
            ("middle-right", MiddleRight),
            ("bl", BottomLeft),
            ("bottom-left", BottomLeft),
            ("bottomleft", BottomLeft),
            ("bc", Bottom),
            ("bottom", Bottom),
            ("bottom-center", Bottom),
            ("bottomcentre", Bottom),
            ("br", BottomRight),
            ("bottom-right", BottomRight),
            ("bottomright", BottomRight),
        ],
    )
}
fn keystroke_position(raw: &str) -> Result<KeystrokePosition, CliError> {
    use KeystrokePosition::*;
    parse::parse_choice(
        raw,
        "--position",
        "tl|tc|tr|ml|c|mr|bl|bc|br",
        &[
            ("tl", TopLeft),
            ("top-left", TopLeft),
            ("topleft", TopLeft),
            ("tc", TopCenter),
            ("top-center", TopCenter),
            ("topcentre", TopCenter),
            ("tr", TopRight),
            ("top-right", TopRight),
            ("topright", TopRight),
            ("ml", MiddleLeft),
            ("middle-left", MiddleLeft),
            ("c", MiddleCenter),
            ("center", MiddleCenter),
            ("centre", MiddleCenter),
            ("middle-center", MiddleCenter),
            ("mr", MiddleRight),
            ("middle-right", MiddleRight),
            ("bl", BottomLeft),
            ("bottom-left", BottomLeft),
            ("bottomleft", BottomLeft),
            ("bc", BottomCenter),
            ("bottom-center", BottomCenter),
            ("bottomcentre", BottomCenter),
            ("br", BottomRight),
            ("bottom-right", BottomRight),
            ("bottomright", BottomRight),
        ],
    )
}
fn caption_font(raw: &str) -> Result<CaptionFont, CliError> {
    use CaptionFont::*;
    parse::parse_choice(
        raw,
        "--font",
        "sans, serif or mono",
        &[
            ("sans", Sans),
            ("serif", Serif),
            ("mono", Mono),
            ("monospace", Mono),
        ],
    )
}
pub(crate) const CAPTION_HANDLERS: &[(&str, Handler)] = &[
    ("list", sorted_list::<Caption>),
    ("add", sorted_add::<Caption>),
    ("update", sorted_update::<Caption>),
    ("remove", sorted_remove::<Caption>),
    ("generate", caption_generate),
    ("style", caption_style),
    ("export-srt", caption_export_srt),
    ("export-vtt", caption_export_vtt),
];
fn caption_font_assign(style: &mut CaptionStyle, raw: &str) -> Result<(), CliError> {
    style.font = caption_font(raw)?;
    Ok(())
}
fn caption_position_assign(style: &mut CaptionStyle, raw: &str) -> Result<(), CliError> {
    style.position = caption_position(raw)?;
    Ok(())
}
fn caption_style(globals: &Globals, args: &Args) -> CliResult {
    let mut ctx = Ctx::load(globals)?;
    let mut style = ctx.project.caption_style().unwrap_or_else(|| {
        let mut style = ctx
            .project
            .captions
            .first()
            .map_or_else(CaptionStyle::default, resolve_caption_style);
        if let Some(map) = extra_object(&ctx.project, CAPTION_STYLE_KEY) {
            if let Some(font) = obj_string(&map, "font") {
                style.font = caption_font(&font).unwrap_or(style.font);
            }
            if let Some(size) = obj_f64(&map, "size") {
                style.size = size;
            }
            if let Some(position) = obj_string(&map, "position") {
                style.position = caption_position(&position).unwrap_or(style.position);
            }
            if let Some(margin) = obj_f64(&map, "margin") {
                style.margin = Some(margin);
            }
            style.highlight_word = obj_bool(&map, "highlightWord").unwrap_or(style.highlight_word);
        }
        style
    });
    let changed = parse::mutate_settings(
        args,
        &mut style,
        &[
            Setting::Str("font", caption_font_assign),
            Setting::Num("size", |s, v| s.size = v, NumRule::Positive),
            Setting::Str("position", caption_position_assign),
            Setting::Bool("highlight-word", |s, v| s.highlight_word = v),
            Setting::Num(
                "margin",
                |s, v| s.margin = Some(v),
                NumRule::Range(
                    0.0,
                    ezdit_model::MAX_EDGE_MARGIN,
                    "--margin must be between 0 and 200",
                ),
            ),
        ],
    )?;
    let position = args.get("position").map(caption_position).transpose()?;
    let margin = style.margin.filter(|_| args.get("margin").is_some());
    if changed {
        let mut project = (*ctx.project).clone();
        project.set_caption_style(Some(style.clone()));
        if !project.captions.is_empty() {
            if let Some(position) = position {
                let arc = Arc::new(project.clone());
                project = (*ezdit_model::ops::set_all_caption_positions(&arc, position)).clone();
            }
            for caption in &mut project.captions {
                let mut next_style = resolve_caption_style(caption);
                next_style.font = style.font;
                next_style.size = style.size;
                next_style.highlight_word = style.highlight_word;
                if let Some(margin) = margin {
                    next_style.margin = Some(margin);
                }
                caption.style = Some(next_style);
            }
        }
        project.updated_at = ezdit_model::now_iso8601();
        ctx.save(Arc::new(project))?;
    }
    Ok(Outcome::new(
        format!(
            "captions style: font={} size={} position={} highlightWord={} margin={}",
            enum_str(&style.font),
            style.size,
            enum_str(&style.position),
            style.highlight_word,
            style.margin_value()
        ),
        json!({"style": serde_json::to_value(&style).unwrap_or(Value::Null)}),
    ))
}
fn caption_generate(globals: &Globals, args: &Args) -> CliResult {
    let language = args.get("language").map(ToOwned::to_owned);
    let mut ctx = Ctx::load(globals)?;
    let client = ezdit_ml::HexClient::detect()
        .map_err(|e| error(format!("Hex transcription is unavailable: {e}")))?;
    let engine = Arc::new(ezdit_media::MediaEngine::new(
        ezdit_media::MediaEngineOptions::default(),
    ));
    register_project_assets(&engine, &ctx);
    let audio = crate::engines::EngineAudioSource::new(engine);
    let options = crate::flows::captions::CaptionOptions {
        language,
        layout: Default::default(),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let generated =
        crate::flows::captions::generate(&ctx.project, &audio, &client, &options, &cancel, |_| {})
            .map_err(|e| error(format!("{e}")))?;
    let captions = generated.captions.clone();
    let before = ctx.arc();
    let next = ezdit_model::ops::set_project_captions(&before, captions.clone());
    ctx.save_arc(&before, next)?;
    Ok(Outcome::new(
        format!(
            "Generated {} caption(s) with {} word(s)",
            captions.len(),
            generated.words()
        ),
        json!({"captions": captions.iter().map(caption_json).collect::<Vec<_>>(),
            "count": captions.len(), "words": generated.words(),
            "language": generated.transcript.language, "model": generated.transcript.model}),
    ))
}
pub(crate) fn register_project_assets(engine: &ezdit_media::MediaEngine, ctx: &Ctx) {
    let bundle_root = ctx.root.clone();
    for asset in ctx.project.assets.clone().unwrap_or_default() {
        let path = asset
            .rel_path
            .as_deref()
            .map(|rel| bundle_root.join(rel))
            .filter(|p| p.is_file())
            .or_else(|| asset.abs_path.as_deref().map(PathBuf::from))
            .filter(|p| p.is_file());
        if let Some(path) = path {
            let _ = engine.register(asset.id.clone(), &path, asset.metadata.clone());
        }
    }
    let _ = crate::engines::ensure_bundled_sfx_registered(engine, &ctx.app_data);
    let _ = crate::engines::ensure_bundled_backgrounds_registered(engine, &ctx.app_data);
}
fn caption_export_srt(globals: &Globals, args: &Args) -> CliResult {
    caption_export(globals, args, false)
}
fn caption_export_vtt(globals: &Globals, args: &Args) -> CliResult {
    caption_export(globals, args, true)
}
fn caption_export(globals: &Globals, args: &Args, vtt: bool) -> CliResult {
    args.require_positionals(1, if vtt { "<output.vtt>" } else { "<output.srt>" })?;
    let output = PathBuf::from(&args.positionals[0]);
    let ctx = Ctx::load(globals)?;
    let range_end = ctx
        .project
        .captions
        .iter()
        .map(|c| c.end)
        .fold(ctx.project.duration(), f64::max);
    let cues = ezdit_export::project_captions(&ctx.project.captions, 0.0, range_end);
    let content = if vtt {
        ezdit_export::to_vtt(&cues)
    } else {
        ezdit_export::to_srt(&cues)
    };
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| error(format!("could not create {}: {e}", parent.display())))?;
    }
    std::fs::write(&output, &content)
        .map_err(|e| error(format!("could not write {}: {e}", output.display())))?;
    Ok(Outcome::new(
        format!("Wrote {} caption(s) to {}", cues.len(), output.display()),
        json!({"path": output.to_string_lossy(), "cues": cues.len()}),
    ))
}
impl SortedItem for KeystrokeChip {
    const LIST_KEY: &'static str = "keystrokes";
    const JSON_KEY: &'static str = "keystroke";
    const NOUN: &'static str = "keystroke";
    const ERROR_NOUN: &'static str = "keystroke";
    const LIST_CMD: &'static str = "keys list";
    const ID_ARG: &'static str = "<key-id>";
    const EMPTY: &'static str = "No keystroke chips yet. Run `keys add …` or `keys generate`.";
    fn items(project: &ezdit_model::Project) -> Vec<Self> {
        project.keystrokes.clone().unwrap_or_default()
    }
    fn setter(project: &Arc<ezdit_model::Project>, items: Vec<Self>) -> Arc<ezdit_model::Project> {
        ezdit_model::ops::set_project_keystrokes(project, items)
    }
    fn id_of(&self) -> &str {
        self.id.as_str()
    }
    fn to_json(&self) -> Value {
        keystroke_json(self)
    }
    fn list_row(&self) -> String {
        let id = self.id.as_str();
        format!("{id}  {:.2}s..{:.2}s  {}", self.start, self.end, self.text)
    }
    fn human_added(&self) -> String {
        let id = self.id.as_str();
        format!("Added keystroke {id} `{}`", self.text)
    }
    fn build(args: &Args, _project: &ezdit_model::Project) -> Result<Self, CliError> {
        let (start, end) = parse::require_range(args)?;
        let label = parse::require_text(args, "label")?;
        let mut chip = create_keystroke(start);
        chip.start = start;
        chip.end = end;
        chip = retext_keystroke(&chip, &label);
        chip.kind = match (label.contains('+'), label.split_whitespace().count() > 1) {
            (true, _) => KeystrokeKind::Shortcut,
            (_, true) => KeystrokeKind::Typing,
            _ => KeystrokeKind::Key,
        };
        Ok(chip)
    }
}
fn keystroke_json(chip: &KeystrokeChip) -> Value {
    let mut value = serde_json::to_value(chip).unwrap_or(Value::Null);
    if let Some(map) = value.as_object_mut() {
        map.insert("kind".to_owned(), json!(enum_str(&chip.kind)));
    }
    value
}
pub(crate) const KEY_HANDLERS: &[(&str, Handler)] = &[
    ("list", sorted_list::<KeystrokeChip>),
    ("add", sorted_add::<KeystrokeChip>),
    ("remove", sorted_remove::<KeystrokeChip>),
    ("generate", key_generate),
    ("style", key_style),
];
fn key_generate(globals: &Globals, _args: &Args) -> CliResult {
    let mut ctx = Ctx::load(globals)?;
    let summary = regenerate_all(
        &mut ctx,
        AutoEditOptions {
            auto_zoom: false,
            keystrokes: true,
            sfx: false,
            ..Default::default()
        },
        "keystrokes",
        |r| (r.keystrokes_added, 0),
    )?;
    let chips = opt_json(&ctx.project.keystrokes, keystroke_json);
    Ok(Outcome::new(
        format!("Generated {} keystroke chip(s)", summary.first),
        json!({"added": summary.first, "keystrokes": chips, "warnings": summary.warnings}),
    ))
}
fn key_style(globals: &Globals, args: &Args) -> CliResult {
    let mut ctx = Ctx::load(globals)?;
    let original = ctx
        .project
        .keystroke_style
        .clone()
        .unwrap_or_else(default_keystroke_style);
    let mut style = original.clone();
    let changed = parse::mutate_settings(
        args,
        &mut style,
        &[
            Setting::Bool("enabled", |s, v| s.enabled = v),
            Setting::Num("size", |s, v| s.size = v, NumRule::Positive),
            Setting::Num(
                "opacity",
                |s, v| s.opacity = v,
                NumRule::Range(0.0, 1.0, "--opacity must be between 0 and 1"),
            ),
            Setting::Num(
                "margin",
                |s, v| s.margin = Some(v),
                NumRule::Range(
                    0.0,
                    ezdit_model::MAX_EDGE_MARGIN,
                    "--margin must be between 0 and 200",
                ),
            ),
        ],
    )?;
    let position = args.get("position").map(keystroke_position).transpose()?;
    if changed || position.is_some() {
        let patch = ezdit_model::KeystrokeStylePatch {
            enabled: (style.enabled != original.enabled).then_some(style.enabled),
            position: None,
            size: (style.size != original.size).then_some(style.size),
            opacity: (style.opacity != original.opacity).then_some(style.opacity),
            margin: (style.margin != original.margin)
                .then_some(style.margin)
                .flatten(),
        };
        let before = ctx.arc();
        let mut next = if patch != ezdit_model::KeystrokeStylePatch::default() {
            ezdit_model::ops::update_keystroke_style(&before, patch)
        } else {
            before.clone()
        };
        if let Some(position) = position {
            next = ezdit_model::ops::set_all_keystroke_positions(&next, position);
            style.position = position;
        }
        ctx.save_arc(&before, next)?;
    }
    Ok(Outcome::new(
        format!(
            "keys style: enabled={} position={} size={} opacity={} margin={}",
            style.enabled,
            enum_str(&style.position),
            style.size,
            style.opacity,
            style.margin_value()
        ),
        json!({"style": serde_json::to_value(&style).unwrap_or(Value::Null)}),
    ))
}
