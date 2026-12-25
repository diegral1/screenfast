//! Project loading: stepwise migrations plus defensive normalisation.
use crate::PROJECT_VERSION;
use crate::schema::{Easing, Project, TrackKind};
use crate::time;
use serde_json::{Map, Value};
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
/// Error returned when stored or imported JSON cannot become a valid project.
pub struct ProjectLoadError {
    message: String,
}
impl ProjectLoadError {
    /// Creates a load error with a user-readable message.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
    /// Returns the message shown to the user.
    pub fn message(&self) -> &str {
        &self.message
    }
}
const NOT_A_PROJECT: &str = "This file does not contain an ezdit project.";
const BAD_VERSION: &str = "This project file is damaged: its format version is invalid.";
const NEWER_VERSION: &str =
    "This project was created with a newer version of ezdit. Update the app to open it.";
const BAD_UPGRADE: &str = "This project could not be upgraded to the current format.";
const BAD_JSON: &str = "This project file is not valid JSON and cannot be opened.";
const BAD_FIELDS: &str = "This project file is damaged: some fields could not be read.";
const CLIP_KINDS: [&str; 5] = ["screen", "webcam", "video", "image", "audio"];
const EASINGS: [&str; 2] = ["linear", "easeInOut"];
const BACKGROUND_TYPES: [&str; 4] = ["gradient", "color", "image", "video"];
const CURSOR_STYLES: [&str; 3] = ["precise", "soft", "outline"];
const KEYSTROKE_KINDS: [&str; 3] = ["shortcut", "typing", "key"];
const KEYSTROKE_POSITIONS: &str = "bottom-left bottom-center bottom-right top-left top-right";
/// Returns the format version stored in a raw project (`0` when absent), or `None` if invalid.
pub fn project_version(raw: &Value) -> Option<u32> {
    let map = raw.as_object()?;
    match map.get("version") {
        None => Some(0),
        Some(v) => version_number(v),
    }
}
fn version_of(map: &Map<String, Value>) -> Option<u32> {
    match map.get("version") {
        None => Some(0),
        Some(v) => version_number(v),
    }
}
fn version_number(value: &Value) -> Option<u32> {
    let n = value.as_f64()?;
    if !n.is_finite() || n.fract() != 0.0 || n < 0.0 || n > f64::from(u32::MAX) {
        return None;
    }
    Some(n as u32)
}
/// Upgrades any stored project JSON to the current schema, preserving unknown fields.
pub fn migrate_project(raw: &Value) -> Result<Project, ProjectLoadError> {
    let Some(map) = raw.as_object() else {
        return Err(ProjectLoadError::new(NOT_A_PROJECT));
    };
    let raw_version = match map.get("version") {
        None => 0.0,
        Some(v) => v
            .as_f64()
            .ok_or_else(|| ProjectLoadError::new(BAD_VERSION))?,
    };
    if !raw_version.is_finite() || raw_version.fract() != 0.0 || raw_version < 0.0 {
        return Err(ProjectLoadError::new(BAD_VERSION));
    }
    let mut version = raw_version as u32;
    if version > PROJECT_VERSION {
        return Err(ProjectLoadError::new(NEWER_VERSION));
    }
    let mut working = map.clone();
    while version < PROJECT_VERSION {
        let Some(next) = migrate_step(version, &working) else {
            return Err(ProjectLoadError::new(format!(
                "This project uses an unsupported format (version {version}) that this build cannot open."
            )));
        };
        let next_version = version_of(&next).ok_or_else(|| ProjectLoadError::new(BAD_UPGRADE))?;
        if next_version <= version {
            return Err(ProjectLoadError::new(BAD_UPGRADE));
        }
        version = next_version;
        working = next;
    }
    normalize_project(&working)
}
/// Parses JSON before migrating; the message is safe to show in the UI.
pub fn migrate_project_json(json: &str) -> Result<Project, ProjectLoadError> {
    let parsed: Value = serde_json::from_str(json).map_err(|_| ProjectLoadError::new(BAD_JSON))?;
    migrate_project(&parsed)
}
fn migrate_step(version: u32, project: &Map<String, Value>) -> Option<Map<String, Value>> {
    if version >= PROJECT_VERSION {
        return None;
    }
    let mut next = project.clone();
    next.insert("version".to_owned(), Value::from(version + 1));
    Some(next)
}
fn put_num(out: &mut Map<String, Value>, key: &str, value: f64) {
    out.insert(key.to_owned(), Value::from(value));
}
fn pnum<F: Fn(f64) -> f64>(out: &mut Map<String, Value>, key: &str, fb: f64, f: F) -> f64 {
    let v = f(number(out.get(key), fb));
    put_num(out, key, v);
    v
}
fn pnum_from<F: Fn(f64) -> f64>(
    out: &mut Map<String, Value>,
    src: Option<&Map<String, Value>>,
    key: &str,
    fb: f64,
    f: F,
) {
    let v = f(number(src.and_then(|m| m.get(key)), fb));
    put_num(out, key, v);
}
fn pstr(out: &mut Map<String, Value>, key: &str, fb: &str) {
    let v = text(out.get(key), fb);
    out.insert(key.to_owned(), Value::String(v));
}
fn pstr_from(out: &mut Map<String, Value>, src: Option<&Map<String, Value>>, key: &str, fb: &str) {
    let v = text(src.and_then(|m| m.get(key)), fb);
    out.insert(key.to_owned(), Value::String(v));
}
fn pbool(out: &mut Map<String, Value>, key: &str, fb: bool) {
    let v = flag(out.get(key), fb);
    out.insert(key.to_owned(), Value::Bool(v));
}
fn pbool_from(out: &mut Map<String, Value>, src: Option<&Map<String, Value>>, key: &str, fb: bool) {
    let v = flag(src.and_then(|m| m.get(key)), fb);
    out.insert(key.to_owned(), Value::Bool(v));
}
fn put_str_if(out: &mut Map<String, Value>, key: &str, value: Option<String>) {
    match value {
        Some(v) if !v.is_empty() => {
            out.insert(key.to_owned(), Value::String(v));
        }
        _ => {
            out.remove(key);
        }
    }
}
macro_rules! nums_from { ($o:ident, $s:expr, $(($k:literal, $fb:expr, $f:expr)),+ $(,)?) => { $( pnum_from(&mut $o, $s, $k, $fb, $f); )+ }; }
macro_rules! nums { ($o:ident, $(($k:literal, $fb:expr, $f:expr)),+ $(,)?) => { $( pnum(&mut $o, $k, $fb, $f); )+ }; }
macro_rules! strs { ($o:ident, $(($k:literal, $fb:expr)),+ $(,)?) => { $( pstr(&mut $o, $k, $fb); )+ }; }
macro_rules! bools { ($o:ident, $(($k:literal, $fb:expr)),+ $(,)?) => { $( pbool(&mut $o, $k, $fb); )+ }; }
macro_rules! bools_from { ($o:ident, $s:expr, $(($k:literal, $fb:expr)),+ $(,)?) => { $( pbool_from(&mut $o, $s, $k, $fb); )+ }; }
fn normalize_project(raw: &Map<String, Value>) -> Result<Project, ProjectLoadError> {
    let now = time::now_iso8601();
    let canvas_raw = record(raw.get("canvas"));
    let canvas_width = number(canvas_raw.and_then(|m| m.get("width")), 1_920.0).max(1.0);
    let canvas_height = number(canvas_raw.and_then(|m| m.get("height")), 1_080.0).max(1.0);
    let mut canvas = Map::new();
    canvas.insert("width".to_owned(), Value::from(canvas_width as u32));
    canvas.insert("height".to_owned(), Value::from(canvas_height as u32));
    pnum_from(&mut canvas, canvas_raw, "fps", 60.0, |v| {
        clamp(v, 1.0, 240.0)
    });
    let mut tracks: Vec<Value> = raw
        .get("tracks")
        .and_then(Value::as_array)
        .map(|ts| {
            ts.iter()
                .enumerate()
                .map(|(i, t)| normalize_track(t, i, canvas_width, canvas_height))
                .collect()
        })
        .unwrap_or_default();
    tracks.sort_by_key(|t| {
        if track_kind(t) == TrackKind::Video {
            0
        } else {
            1
        }
    });
    let mut captions: Vec<Value> = raw
        .get("captions")
        .and_then(Value::as_array)
        .map(|cs| cs.iter().filter_map(normalize_caption).collect())
        .unwrap_or_default();
    sort_by_start(&mut captions);
    let mut keystrokes: Vec<Value> = raw
        .get("keystrokes")
        .and_then(Value::as_array)
        .map(|ks| ks.iter().filter_map(normalize_keystroke).collect())
        .unwrap_or_default();
    sort_by_start(&mut keystrokes);
    let mut out = raw.clone();
    out.insert("version".to_owned(), Value::from(PROJECT_VERSION));
    pstr(&mut out, "id", &crate::factory::fresh_id());
    pstr(&mut out, "name", "Untitled project");
    pstr(&mut out, "createdAt", &now);
    pstr(&mut out, "updatedAt", &now);
    let background = normalize_background(raw.get("background"));
    out.insert("canvas".to_owned(), Value::Object(canvas));
    out.insert("background".to_owned(), background);
    out.insert("tracks".to_owned(), Value::Array(tracks));
    out.insert("captions".to_owned(), Value::Array(captions));
    out.insert("keystrokes".to_owned(), Value::Array(keystrokes));
    match normalize_keystroke_style(raw.get("keystrokeStyle")) {
        Some(style) => {
            out.insert("keystrokeStyle".to_owned(), style);
        }
        None => {
            out.remove("keystrokeStyle");
        }
    }
    serde_json::from_value(Value::Object(out)).map_err(|_| ProjectLoadError::new(BAD_FIELDS))
}
fn normalize_track(raw: &Value, index: usize, canvas_width: f64, canvas_height: f64) -> Value {
    let mut out = record(Some(raw)).cloned().unwrap_or_default();
    let kind = if out.get("kind").and_then(Value::as_str) == Some("audio") {
        TrackKind::Audio
    } else {
        TrackKind::Video
    };
    let mut clips: Vec<Value> = out
        .get("clips")
        .and_then(Value::as_array)
        .map(|cs| {
            cs.iter()
                .map(|c| normalize_clip(c, canvas_width, canvas_height))
                .collect()
        })
        .unwrap_or_default();
    sort_by_start(&mut clips);
    let default_name = match kind {
        TrackKind::Video => format!("Video {}", index + 1),
        TrackKind::Audio => format!("Audio {}", index + 1),
    };
    strs!(out, ("id", &crate::factory::fresh_id()));
    let kind_str = if kind == TrackKind::Audio {
        "audio"
    } else {
        "video"
    };
    out.insert("kind".to_owned(), Value::String(kind_str.to_owned()));
    strs!(out, ("name", &default_name));
    bools!(out, ("muted", false), ("locked", false));
    out.insert("clips".to_owned(), Value::Array(clips));
    Value::Object(out)
}
fn normalize_clip(raw: &Value, canvas_width: f64, canvas_height: f64) -> Value {
    let mut out = record(Some(raw)).cloned().unwrap_or_default();
    let kind = match out.get("kind").and_then(Value::as_str) {
        Some(v) if CLIP_KINDS.contains(&v) => v.to_owned(),
        _ => "video".to_owned(),
    };
    pnum(&mut out, "duration", 1.0, |v| v.max(0.05));
    let keyframes = normalize_keyframes(record(out.get("keyframes")));
    let crossfade = number(out.get("crossfade"), 0.0);
    let default_name = if kind == "audio" { "Audio" } else { "Clip" };
    let transform = normalize_transform(out.get("transform"), canvas_width, canvas_height);
    let effects = normalize_effects(out.get("effects"), &kind);
    let media_id = out
        .get("mediaId")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    strs!(
        out,
        ("id", &crate::factory::fresh_id()),
        ("name", default_name)
    );
    out.insert("kind".to_owned(), Value::String(kind));
    nums!(
        out,
        ("start", 0.0, |v| v.max(0.0)),
        ("sourceIn", 0.0, |v| v.max(0.0))
    );
    out.insert("transform".to_owned(), transform);
    out.insert("keyframes".to_owned(), keyframes);
    nums!(
        out,
        ("volume", 1.0, |v| clamp(v, 0.0, 1.0)),
        ("fadeIn", 0.0, |v| v.max(0.0)),
        ("fadeOut", 0.0, |v| v.max(0.0)),
        ("videoFadeIn", 0.0, |v| v.max(0.0)),
        ("videoFadeOut", 0.0, |v| v.max(0.0))
    );
    bools!(out, ("muted", false));
    out.insert("effects".to_owned(), effects);
    put_str_if(&mut out, "mediaId", media_id);
    if crossfade > 0.0 {
        put_num(&mut out, "crossfade", crossfade);
    } else {
        out.remove("crossfade");
    }
    Value::Object(out)
}
fn normalize_transform(raw: Option<&Value>, canvas_width: f64, canvas_height: f64) -> Value {
    let src = record(raw);
    let mut out = Map::new();
    nums_from!(
        out,
        src,
        ("x", 0.0, |v| v),
        ("y", 0.0, |v| v),
        ("width", canvas_width, |v| v.max(1.0)),
        ("height", canvas_height, |v| v.max(1.0)),
        ("scale", 1.0, |v| v.max(0.01)),
        ("rotation", 0.0, |v| v),
        ("opacity", 1.0, |v| clamp(v, 0.0, 1.0)),
        ("radius", 0.0, |v| v.max(0.0))
    );
    Value::Object(out)
}
fn normalize_effects(raw: Option<&Value>, kind: &str) -> Value {
    let src = record(raw);
    let mut out = Map::new();
    pbool_from(&mut out, src, "cursor", kind == "screen");
    pnum_from(&mut out, src, "motionBlur", 0.0, |v| clamp(v, 0.0, 1.0));
    if let Some(style) = src
        .and_then(|m| m.get("cursorStyle"))
        .and_then(Value::as_str)
        && CURSOR_STYLES.contains(&style)
    {
        out.insert("cursorStyle".to_owned(), Value::String(style.to_owned()));
    }
    let size = number(src.and_then(|m| m.get("cursorSize")), f64::NAN);
    if size.is_finite() {
        put_num(&mut out, "cursorSize", clamp(size, 0.2, 4.0));
    }
    let idle_hide = number(src.and_then(|m| m.get("cursorIdleHide")), f64::NAN);
    if idle_hide.is_finite() {
        put_num(&mut out, "cursorIdleHide", clamp(idle_hide, 0.1, 10.0));
    }
    Value::Object(out)
}
fn normalize_keyframes(raw: Option<&Map<String, Value>>) -> Value {
    let mut out = Map::new();
    for key in ["scale", "x", "y"] {
        if let Some(list) = normalize_keyframe_list(raw.and_then(|m| m.get(key))) {
            out.insert(key.to_owned(), list);
        }
    }
    Value::Object(out)
}
fn normalize_keyframe_list(raw: Option<&Value>) -> Option<Value> {
    let entries = raw?.as_array()?;
    let mut frames: Vec<(f64, f64, Option<Easing>)> = Vec::new();
    for entry in entries {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        let (time, value) = (
            number(entry.get("time"), f64::NAN),
            number(entry.get("value"), f64::NAN),
        );
        if !time.is_finite() || !value.is_finite() {
            continue;
        }
        let easing = match entry.get("easing").and_then(Value::as_str) {
            Some(v) if EASINGS.contains(&v) => Some(if v == "easeInOut" {
                Easing::EaseInOut
            } else {
                Easing::Linear
            }),
            _ => None,
        };
        frames.push((time, value, easing));
    }
    if frames.is_empty() {
        return None;
    }
    frames.sort_by(|a, b| a.0.total_cmp(&b.0));
    let list: Vec<Value> = frames
        .into_iter()
        .map(|(time, value, easing)| {
            let mut frame = Map::new();
            put_num(&mut frame, "time", time);
            put_num(&mut frame, "value", value);
            if let Some(easing) = easing {
                let name = match easing {
                    Easing::Linear => "linear",
                    Easing::EaseInOut => "easeInOut",
                };
                frame.insert("easing".to_owned(), Value::String(name.to_owned()));
            }
            Value::Object(frame)
        })
        .collect();
    Some(Value::Array(list))
}
fn normalize_background(raw: Option<&Value>) -> Value {
    let src = record(raw);
    let kind = match src.and_then(|m| m.get("type")).and_then(Value::as_str) {
        Some(k) if BACKGROUND_TYPES.contains(&k) => k.to_owned(),
        _ => "gradient".to_owned(),
    };
    let url = src
        .and_then(|m| m.get("url"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    // Start from the raw object so newer optional fields survive a load/save cycle.
    let mut out = src.cloned().unwrap_or_default();
    out.insert("type".to_owned(), Value::String(kind));
    strs!(out, ("from", "#0e2a24"), ("to", "#070b12"));
    nums!(out, ("angle", 135.0, |v| v), ("blur", 0.0, |v| v.max(0.0)));
    put_str_if(&mut out, "url", url);
    Value::Object(out)
}
fn normalize_caption(raw: &Value) -> Option<Value> {
    let mut out = raw.as_object()?.clone();
    let words: Vec<Value> = out
        .get("words")
        .and_then(Value::as_array)
        .map(|ws| ws.iter().filter_map(normalize_word).collect())
        .unwrap_or_default();
    let start = pnum(&mut out, "start", 0.0, |v| v.max(0.0));
    pnum(&mut out, "end", start, |v| v.max(start));
    strs!(out, ("id", &crate::factory::fresh_id()), ("text", ""));
    out.insert("words".to_owned(), Value::Array(words));
    Some(Value::Object(out))
}
fn normalize_word(raw: &Value) -> Option<Value> {
    let src = raw.as_object()?;
    let (start, end) = (
        number(src.get("start"), f64::NAN),
        number(src.get("end"), f64::NAN),
    );
    if !start.is_finite() || !end.is_finite() {
        return None;
    }
    let mut out = Map::new();
    pstr_from(&mut out, Some(src), "text", "");
    put_num(&mut out, "start", start);
    put_num(&mut out, "end", end);
    Some(Value::Object(out))
}
fn normalize_keystroke(raw: &Value) -> Option<Value> {
    let src = raw.as_object()?;
    let start = number(src.get("start"), 0.0).max(0.0);
    let end = number(src.get("end"), start + 0.5).max(start + 0.05);
    let keys: Vec<String> = src
        .get("keys")
        .and_then(Value::as_array)
        .map(|ks| {
            ks.iter()
                .filter_map(Value::as_str)
                .filter(|k| !k.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let label = text(src.get("text"), &keys.join(" ")).trim().to_owned();
    if label.is_empty() {
        return None;
    }
    let modifiers = record(src.get("modifiers"));
    let kind = match src.get("kind").and_then(Value::as_str) {
        Some(k) if KEYSTROKE_KINDS.contains(&k) => k.to_owned(),
        _ => "key".to_owned(),
    };
    let mut out = Map::new();
    pstr_from(&mut out, Some(src), "id", &crate::factory::fresh_id());
    put_num(&mut out, "start", start);
    put_num(&mut out, "end", end);
    out.insert("text".to_owned(), Value::String(label.clone()));
    out.insert("kind".to_owned(), Value::String(kind));
    out.insert(
        "keys".to_owned(),
        Value::Array(if keys.is_empty() {
            vec![Value::String(label)]
        } else {
            keys.into_iter().map(Value::String).collect()
        }),
    );
    let mut mods = Map::new();
    bools_from!(
        mods,
        modifiers,
        ("ctrl", false),
        ("shift", false),
        ("alt", false),
        ("meta", false)
    );
    out.insert("modifiers".to_owned(), Value::Object(mods));
    put_num(
        &mut out,
        "keyCount",
        number(src.get("keyCount"), 1.0).floor().max(1.0) as u32 as f64,
    );
    Some(Value::Object(out))
}
fn normalize_keystroke_style(raw: Option<&Value>) -> Option<Value> {
    let src = raw?.as_object()?;
    let position = match src.get("position").and_then(Value::as_str) {
        Some(p) if KEYSTROKE_POSITIONS.split_whitespace().any(|k| k == p) => p.to_owned(),
        _ => "bottom-left".to_owned(),
    };
    let mut out = Map::new();
    pbool_from(&mut out, Some(src), "enabled", true);
    out.insert("position".to_owned(), Value::String(position));
    pnum_from(&mut out, Some(src), "size", 30.0, |v| clamp(v, 10.0, 120.0));
    pnum_from(&mut out, Some(src), "opacity", 0.92, |v| clamp(v, 0.0, 1.0));
    Some(Value::Object(out))
}
fn record(value: Option<&Value>) -> Option<&Map<String, Value>> {
    value.and_then(Value::as_object)
}
fn number(value: Option<&Value>, fallback: f64) -> f64 {
    value
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .unwrap_or(fallback)
}
fn text(value: Option<&Value>, fallback: &str) -> String {
    value
        .and_then(Value::as_str)
        .map_or_else(|| fallback.to_owned(), ToOwned::to_owned)
}
fn flag(value: Option<&Value>, fallback: bool) -> bool {
    value.and_then(Value::as_bool).unwrap_or(fallback)
}
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}
fn track_kind(value: &Value) -> TrackKind {
    if value.get("kind").and_then(Value::as_str) == Some("audio") {
        TrackKind::Audio
    } else {
        TrackKind::Video
    }
}
fn sort_by_start(values: &mut [Value]) {
    values.sort_by(|a, b| start_of(a).total_cmp(&start_of(b)));
}
fn start_of(value: &Value) -> f64 {
    value
        .get("start")
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite())
        .unwrap_or(0.0)
}
