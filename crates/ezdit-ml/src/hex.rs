//! Integration with the external [Hex](https://anoma.ly/hex) transcription app: raw
use crate::transcript::is_speech_word;
use crate::vad::{detect_speech, merge_ranges};
use crate::{SpeechRange, Transcript, VadOptions, normalize_language, round_ms};
use ezdit_model::CaptionWord;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;
use thiserror::Error;
pub(crate) const HEX_ENV: &str = "EZDIT_HEX_BIN";
/// Official Hex download page (`pacman -Qi hex-bin` reports `https://github.com/anomalyco/hex`).
pub const HEX_DOWNLOAD_URL: &str = "https://anoma.ly/hex";
pub(crate) const HEX_STOPPED_EXIT_CODE: i32 = 3;
const MIN_WORD_DURATION: f64 = 0.02;
const CANCEL_POLL: Duration = Duration::from_millis(40);
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
/// The model Hex currently has selected.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HexModel {
    /// Stable model id, e.g. `fluid_speech_pro`.
    pub id: String,
    /// Display name, e.g. `Fluid Speech Pro`.
    pub name: String,
    /// Model language, usually `auto`.
    pub language: Option<String>,
    /// Whether the model weights are installed locally.
    pub installed: bool,
    /// Inference backend kind, e.g. `vulkan` or `metal`.
    pub backend: Option<String>,
    /// GPU or device Hex selected for the backend.
    pub device: Option<String>,
}
/// A snapshot of the Hex installation reported by `hex status --json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HexStatus {
    /// Absolute path to the `hex` executable that answered.
    pub binary: PathBuf,
    /// App version, e.g. `3.7.0`.
    pub app_version: Option<String>,
    /// Whether the background daemon is running. Transcription works either way.
    pub running: bool,
    /// The selected model, when Hex reported one.
    pub model: Option<HexModel>,
    /// Number of custom-vocabulary terms, when a probe read them (needs the running daemon).
    #[serde(default)]
    pub vocabulary_count: Option<usize>,
    /// Labs features Hex reports as on, e.g. `spoken-formatting`. Empty when stopped/unknown.
    #[serde(default)]
    pub labs: Vec<String>,
}
impl HexStatus {
    /// The one-line label shown in the captions dialog, e.g. `Hex 3.7.0 · Fluid Speech Pro (Vulkan)`.
    pub fn summary(&self) -> String {
        let version = self
            .app_version
            .as_deref()
            .map_or_else(|| String::from("Hex"), |v| format!("Hex {v}"));
        match (&self.model, self.running) {
            (Some(m), _) => {
                let backend = m
                    .backend
                    .as_deref()
                    .map_or_else(String::new, |b| format!(" ({})", capitalize(b)));
                format!("{version} · {}{backend}", m.name)
            }
            (None, true) => format!("{version} · no model selected"),
            (None, false) => format!("{version} installed · daemon stopped"),
        }
    }
    /// A sentence explaining the current state and what, if anything, to fix.
    pub fn detail(&self) -> String {
        if !self.running {
            return String::from(
                "Hex is installed but its background daemon is stopped. Start Hex to load your vocabulary and formatting. Transcription still works in the meantime, with the raw model text.",
            );
        }
        let Some(model) = &self.model else {
            return String::from("Hex is running; choose a transcription model in Hex settings.");
        };
        if !model.installed {
            return format!(
                "{} needs to be installed once in Hex → Settings → Model.",
                model.name
            );
        }
        let base = model.device.as_deref().map_or_else(
            || String::from("Model ready."),
            |d| format!("Model ready on {d}."),
        );
        match self.pipeline_detail() {
            Some(pipeline) => format!("{base} {pipeline}"),
            None => base,
        }
    }
    /// One sentence on which parts of Hex's dictation pipeline ScreenFast will mirror.
    pub fn pipeline_detail(&self) -> Option<String> {
        if !self.running {
            return Some(String::from(
                "Start Hex and your vocabulary and spoken formatting will be applied.",
            ));
        }
        let mut parts: Vec<String> = Vec::new();
        if let Some(count) = self.vocabulary_count {
            parts.push(format!(
                "{count} vocabulary term{}",
                if count == 1 { "" } else { "s" }
            ));
        }
        let features: Vec<&str> = [
            ("spoken-formatting", "spoken formatting"),
            ("spoken-symbols", "spoken symbols"),
            ("filler-words", "filler cleanup"),
        ]
        .into_iter()
        .filter(|(lab, _)| self.labs.iter().any(|a| a == lab))
        .map(|(_, label)| label)
        .collect();
        if !features.is_empty() {
            parts.push(features.join(", "));
        }
        (!parts.is_empty()).then(|| format!("Your Hex pipeline applies: {}.", parts.join(" · ")))
    }
    /// Whether Hex can accept a transcription request. A stopped daemon still
    pub fn can_transcribe(&self) -> bool {
        self.model.as_ref().is_none_or(|m| m.installed)
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HexSegment {
    pub(crate) text: String,
    pub(crate) start: f64,
    pub(crate) end: f64,
    #[serde(default)]
    pub(crate) words: Vec<CaptionWord>,
}
/// The parsed reply from `hex transcribe --json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HexTranscript {
    pub(crate) text: String,
    pub(crate) language: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) duration: Option<f64>,
    #[serde(default)]
    pub(crate) segments: Vec<HexSegment>,
    #[serde(default)]
    pub(crate) words: Vec<CaptionWord>,
}
impl HexTranscript {
    pub(crate) fn with_speech_alignment(mut self, samples: &[f32], sample_rate: u32) -> Self {
        let dur = if sample_rate > 0 {
            samples.len() as f64 / f64::from(sample_rate)
        } else {
            0.0
        };
        if self.words.is_empty() {
            let speech = detect_speech(samples, sample_rate, &VadOptions::default());
            self.words = align_words_to_speech(&self.text, &speech, dur);
        }
        if self.duration.is_none() && dur > 0.0 {
            self.duration = Some(dur);
        }
        self
    }
    pub(crate) fn with_text_pipeline(mut self, pipeline: &HexTextPipeline) -> Self {
        if pipeline.is_empty() {
            return self;
        }
        self.text = apply_text_pipeline(&self.text, pipeline);
        let apply_words = |words: &mut Vec<CaptionWord>| {
            if !words.is_empty() {
                *words = apply_pipeline_to_words(std::mem::take(words), pipeline);
            }
        };
        apply_words(&mut self.words);
        for segment in &mut self.segments {
            segment.text = apply_text_pipeline(&segment.text, pipeline);
            apply_words(&mut segment.words);
        }
        self
    }
    /// Converts the reply into ezdit's shared [`Transcript`] shape.
    pub fn into_transcript(self, fallback_duration: f64) -> Transcript {
        Transcript {
            text: self.text,
            words: self.words,
            language: self.language,
            model: self.model.unwrap_or_else(|| String::from("hex")),
            duration: self.duration.unwrap_or(fallback_duration),
        }
    }
}
/// Custom vocabulary entry for Hex transcription.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HexVocabularyEntry {
    /// Canonical term.
    pub term: String,
    /// Spoken aliases mapped to `term`.
    #[serde(default)]
    pub sounds_like: Vec<String>,
}
/// Phrase replacement rule for Hex post-processing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HexTextReplacement {
    /// Spoken phrase to replace.
    pub matched_phrase: String,
    /// Replacement text.
    pub output: String,
}
/// Text post-processing pipeline configured from Hex settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HexTextPipeline {
    /// Custom vocabulary entries.
    pub vocabulary: Vec<HexVocabularyEntry>,
    /// Whether vocabulary rewriting is enabled.
    pub vocabulary_enabled: bool,
    /// Explicit phrase replacements.
    pub replacements: Vec<HexTextReplacement>,
    /// Whether spoken formatting commands are expanded.
    pub spoken_formatting: bool,
    /// Whether spoken symbol names are converted.
    pub spoken_symbols: bool,
    /// Whether filler words are removed.
    pub filler_words: bool,
}
impl HexTextPipeline {
    pub(crate) fn is_empty(&self) -> bool {
        (!self.vocabulary_enabled || self.vocabulary.is_empty())
            && self.replacements.is_empty()
            && !self.spoken_formatting
            && !self.spoken_symbols
            && !self.filler_words
    }
}
type Rule<'a> = (&'a str, Cow<'a, [u8]>, &'a str, u8);
fn lower_cow(text: &str) -> Cow<'_, [u8]> {
    if text.as_bytes().iter().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(text.as_bytes().to_ascii_lowercase())
    } else {
        Cow::Borrowed(text.as_bytes())
    }
}
fn phrases(p: &HexTextPipeline) -> Vec<Rule<'_>> {
    let mut out = Vec::new();
    if p.vocabulary_enabled {
        for e in &p.vocabulary {
            for s in &e.sounds_like {
                let t = s.trim();
                if !t.is_empty() && !t.eq_ignore_ascii_case(&e.term) {
                    out.push((t, lower_cow(t), e.term.as_str(), 0));
                }
            }
        }
    }
    for r in &p.replacements {
        let t = r.matched_phrase.trim();
        if !t.is_empty() {
            out.push((t, lower_cow(t), &r.output, 1));
        }
    }
    out
}
/// Applies vocabulary, phrase replacement, spoken formatting, and filler rules.
pub fn apply_text_pipeline(text: &str, pipeline: &HexTextPipeline) -> String {
    if pipeline.is_empty() {
        return text.to_owned();
    }
    let rules = phrases(pipeline);
    let mut output = if rules.is_empty() {
        text.to_owned()
    } else {
        replace_phrases(text, &rules)
    };
    if pipeline.filler_words || pipeline.spoken_symbols || pipeline.spoken_formatting {
        output = apply_token_pipeline(&output, pipeline);
    }
    output.trim().to_owned()
}
fn replace_phrases(text: &str, rules: &[Rule<'_>]) -> String {
    let bytes = text.as_bytes();
    let lower: Vec<u8> = bytes.iter().map(|b| b.to_ascii_lowercase()).collect();
    let mut buckets: [Vec<usize>; 256] = std::array::from_fn(|_| Vec::new());
    for (i, rule) in rules.iter().enumerate() {
        if !rule.1.is_empty() {
            buckets[rule.1[0] as usize].push(i);
        }
    }
    for bucket in &mut buckets {
        bucket.sort_by_key(|&i| (rules[i].3, Reverse(rules[i].1.len()), i));
    }
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let (mut out, mut cursor, mut i) = (String::with_capacity(text.len()), 0_usize, 0_usize);
    while i < bytes.len() {
        let mut matched: Option<&Rule<'_>> = None;
        if i == 0 || !is_word(bytes[i - 1]) {
            for &ri in &buckets[lower[i] as usize] {
                let rule = &rules[ri];
                let end = i + rule.1.len();
                let hit = end <= bytes.len()
                    && lower[i..end] == rule.1[..]
                    && (end == bytes.len() || !is_word(bytes[end]));
                if hit {
                    matched = Some(rule);
                    break;
                }
            }
        }
        match matched {
            Some(rule) => {
                out.push_str(&text[cursor..i]);
                push_adapted(&mut out, &text[i..i + rule.1.len()], rule.2);
                i += rule.1.len();
                cursor = i;
            }
            None => i += 1,
        }
    }
    out.push_str(&text[cursor..]);
    out
}
fn push_adapted(out: &mut String, matched: &str, replacement: &str) {
    let cap = matched
        .chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| c.is_uppercase());
    let mut chars = replacement.chars();
    match (cap, chars.next()) {
        (true, Some(first)) if first.is_lowercase() => {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
        _ => out.push_str(replacement),
    }
}
fn core_slice(token: &str) -> &str {
    token.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
}
fn core_eq(core: &str, lit: &str) -> bool {
    core.eq_ignore_ascii_case(lit)
}
const FILLER_WORDS: &[&str] = &["um", "uh", "uhh", "umm", "uhm", "er", "erm", "hmm"];
fn is_filler(core: &str) -> bool {
    FILLER_WORDS.iter().any(|f| core_eq(core, f))
}
const SPOKEN_WORDS: &str = "comma colon semicolon period fullstop hyphen underscore";
const SPOKEN_SYMBOLS: &str = ", : ; . . - _";
fn spoken_symbol(core: &str) -> Option<&'static str> {
    let index = SPOKEN_WORDS
        .split_whitespace()
        .position(|w| core_eq(core, w))?;
    SPOKEN_SYMBOLS.split_whitespace().nth(index)
}
fn pair_symbol(core: &str, next: &str) -> Option<&'static str> {
    let pairs = [
        ("question", "mark", "?"),
        ("exclamation", "mark", "!"),
        ("exclamation", "point", "!"),
        ("full", "stop", "."),
    ];
    pairs
        .iter()
        .find(|(a, b, _)| core_eq(core, a) && core_eq(next, b))
        .map(|(_, _, symbol)| *symbol)
}
#[derive(Default)]
struct TokenWriter {
    out: String,
    space: bool,
    tight: bool,
}
impl TokenWriter {
    fn word(&mut self, prefix: &str, word: &str) {
        if self.space && !self.out.is_empty() && !self.out.ends_with('\n') && !self.tight {
            self.out.push(' ');
        }
        self.out.push_str(prefix);
        self.out.push_str(word);
        self.space = true;
        self.tight = false;
    }
    fn attach(&mut self, symbol: &str) {
        self.out.push_str(symbol);
        self.space = true;
    }
}
fn apply_token_pipeline(text: &str, p: &HexTextPipeline) -> String {
    let (fmt, sym, fill) = (p.spoken_formatting, p.spoken_symbols, p.filler_words);
    let mut tokens = text.split_whitespace().peekable();
    let mut w = TokenWriter::default();
    let mut prefix = "";
    while let Some(token) = tokens.next() {
        let core = core_slice(token);
        let next = core_slice(tokens.peek().copied().unwrap_or_default());
        if fmt && core_eq(core, "new") && (core_eq(next, "paragraph") || core_eq(next, "line")) {
            w.out.push_str(if core_eq(next, "paragraph") {
                "\n\n"
            } else {
                "\n"
            });
            w.space = false;
            w.tight = false;
            tokens.next();
            continue;
        }
        if fmt && core_eq(core, "open") && (core_eq(next, "quote") || core_eq(next, "quotes")) {
            if w.space && !w.out.is_empty() && !w.out.ends_with('\n') {
                w.out.push(' ');
            }
            w.out.push('"');
            w.space = false;
            tokens.next();
            continue;
        }
        if fmt && core_eq(core, "close") && (core_eq(next, "quote") || core_eq(next, "quotes")) {
            w.out.push('"');
            w.space = true;
            tokens.next();
            continue;
        }
        if sym && let Some(symbol) = pair_symbol(core, next) {
            w.attach(symbol);
            tokens.next();
            continue;
        }
        if fill && is_filler(core) {
            continue;
        }
        if fmt && core_eq(core, "newline") {
            w.out.push('\n');
            w.space = false;
            w.tight = false;
            continue;
        }
        if sym && core_eq(core, "hashtag") {
            prefix = "#";
            continue;
        }
        if sym && let Some(symbol) = spoken_symbol(core) {
            w.attach(symbol);
            if core_eq(core, "hyphen") || core_eq(core, "underscore") {
                w.tight = true;
            }
            continue;
        }
        let pre = std::mem::take(&mut prefix);
        w.word(pre, token);
    }
    w.out.trim().to_owned()
}
fn apply_pipeline_to_words(words: Vec<CaptionWord>, p: &HexTextPipeline) -> Vec<CaptionWord> {
    let cores: Vec<&str> = words.iter().map(|word| core_slice(&word.text)).collect();
    let mut ordered = phrases(p);
    ordered.sort_by(|a, b| a.3.cmp(&b.3).then_with(|| b.0.len().cmp(&a.0.len())));
    let mut rules: Vec<(Vec<Cow<'_, [u8]>>, &str)> = ordered
        .iter()
        .map(|r| {
            (
                r.0.split_whitespace()
                    .map(|t| lower_cow(core_slice(t)))
                    .collect(),
                r.2,
            )
        })
        .collect();
    rules.sort_by_key(|(parts, _)| Reverse(parts.len()));
    let (mut out, mut i): (Vec<CaptionWord>, usize) = (Vec::with_capacity(words.len()), 0);
    while i < words.len() {
        let core = cores[i];
        if p.filler_words && is_filler(core) {
            i += 1;
            continue;
        }
        if p.spoken_symbols {
            let next = cores.get(i + 1).copied().unwrap_or_default();
            if let Some(symbol) = pair_symbol(core, next) {
                if let Some(prev) = out.last_mut() {
                    prev.text.push_str(symbol);
                }
                i += 2;
                continue;
            }
            if let Some(symbol) = spoken_symbol(core)
                && matches!(symbol, "," | ":" | ";" | ".")
            {
                if let Some(prev) = out.last_mut() {
                    prev.text.push_str(symbol);
                }
                i += 1;
                continue;
            }
        }
        let matched = rules.iter().find(|(parts, _)| {
            !parts.is_empty()
                && i + parts.len() <= cores.len()
                && parts
                    .iter()
                    .enumerate()
                    .all(|(o, part)| cores[i + o].as_bytes().eq_ignore_ascii_case(part))
        });
        if let Some((parts, replacement)) = matched {
            let (first, last) = (&words[i], &words[i + parts.len() - 1]);
            let suffix = &last.text[last
                .text
                .trim_end_matches(|c: char| !c.is_alphanumeric() && c != '\'')
                .len()..];
            let mut text = String::new();
            push_adapted(&mut text, &first.text, replacement);
            text.push_str(suffix);
            out.push(CaptionWord {
                text,
                start: first.start,
                end: last.end,
            });
            i += parts.len();
            continue;
        }
        out.push(words[i].clone());
        i += 1;
    }
    out
}
/// Hex integration errors. Every message is one actionable sentence for the UI.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum HexError {
    /// No `hex` executable was found on this machine.
    #[error(
        "ScreenFast uses Hex for local, GPU-accelerated transcription, and Hex isn't installed yet. Download Hex 3.7 or later from https://anoma.ly/hex, open it once to install a speech model, then press Check again."
    )]
    NotFound,
    /// The binary exists but could not be launched.
    #[error("Hex could not be started: {message}")]
    Launch {
        /// Underlying operating-system message.
        message: String,
    },
    /// Hex replied with JSON this client does not understand.
    #[error("Hex sent an unexpected reply: {message}")]
    Protocol {
        /// Underlying operating-system message.
        message: String,
    },
    /// Hex rejected the transcription request.
    #[error("Hex could not transcribe this audio: {message}")]
    Transcribe {
        /// Underlying operating-system message.
        message: String,
    },
    /// The user cancelled while Hex was running.
    #[error("Caption generation was cancelled.")]
    Cancelled,
}
/// A detected Hex installation. Cheap to clone and safe to share with workers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HexClient {
    binary: PathBuf,
    model: Option<String>,
}
impl HexClient {
    /// Wraps a known `hex` path without probing it.
    pub fn new(binary: impl Into<PathBuf>) -> Self {
        Self {
            binary: binary.into(),
            model: None,
        }
    }
    /// Locates Hex on this machine.
    pub fn detect() -> Result<Self, HexError> {
        detect_hex().map(Self::new).ok_or(HexError::NotFound)
    }
    fn run_args(&self, args: &[&str]) -> Result<(String, String, i32), HexError> {
        let out = Command::new(&self.binary)
            .args(args)
            .stdin(Stdio::null())
            .output();
        let out = out.map_err(|e| HexError::Launch {
            message: format!("could not run {}: {e}", self.binary.display()),
        })?;
        Ok((
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
            out.status.code().unwrap_or(-1),
        ))
    }
    /// reply cannot be parsed. Exit code 3 is not an error: Hex is installed but stopped.
    pub fn status(&self) -> Result<HexStatus, HexError> {
        let (out, _, code) = self.run_args(&["status", "--json"])?;
        parse_status(&out, code, &self.binary)
    }
    pub(crate) fn status_with_vocabulary(&self) -> Result<HexStatus, HexError> {
        let mut status = self.status()?;
        if status.running {
            status.vocabulary_count = self.vocabulary().ok().map(|e| e.len());
        }
        Ok(status)
    }
    pub(crate) fn start(&self) -> Result<(), HexError> {
        let (out, err, code) = self.run_args(&["start", "--json"])?;
        parse_start(&out, &err, code)
    }
    pub(crate) fn vocabulary(&self) -> Result<Vec<HexVocabularyEntry>, HexError> {
        let (out, _, code) = self.run_args(&["vocabulary", "list", "--json"])?;
        parse_vocabulary(&out, code)
    }
    pub(crate) fn settings(&self) -> Result<Settings, HexError> {
        let (out, _, code) = self.run_args(&["settings", "list", "--json"])?;
        parse_settings(&out, code)
    }
    pub(crate) fn text_pipeline(&self) -> HexTextPipeline {
        let vocabulary = self.vocabulary().unwrap_or_default();
        let settings = self.settings().unwrap_or_default();
        let boost = settings
            .get("vocabulary_boost")
            .and_then(Value::as_str)
            .is_none_or(|b| b != "off");
        pipeline_from_parts(vocabulary, boost, &settings)
    }
    pub(crate) fn transcribe_file_with_cancel(
        &self,
        path: impl AsRef<Path>,
        lang: Option<&str>,
        model: Option<&str>,
        cancel: Option<&AtomicBool>,
    ) -> Result<HexTranscript, HexError> {
        let path = path.as_ref();
        if !path.is_file() {
            return Err(transcribe_err(format!(
                "the audio file {} is missing.",
                path.display()
            )));
        }
        let mut cmd = Command::new(&self.binary);
        cmd.arg("transcribe").arg("--json");
        if let Some(lang) = normalize_language(lang) {
            cmd.arg("--language").arg(lang);
        }
        if let Some(model) = model.filter(|m| !m.is_empty()).or(self.model.as_deref()) {
            cmd.arg("--model").arg(model);
        }
        cmd.arg(path);
        let out = run_command(&mut cmd, cancel)?;
        let text = parse_transcribe(
            &String::from_utf8_lossy(&out.stdout),
            &String::from_utf8_lossy(&out.stderr),
            out.status.code().unwrap_or(-1),
        )?;
        if cancel.is_some_and(|f| f.load(Ordering::Relaxed)) {
            return Err(HexError::Cancelled);
        }
        let pipeline = self.text_pipeline();
        Ok(text.with_text_pipeline(&pipeline))
    }
    /// Writes 16 kHz mono samples to a temporary WAV and transcribes them, aligning
    pub fn transcribe_samples(
        &self,
        samples: &[f32],
        rate: u32,
        lang: Option<&str>,
        cancel: Option<&AtomicBool>,
    ) -> Result<HexTranscript, HexError> {
        if samples.is_empty() || rate == 0 {
            return Err(transcribe_err(String::from(
                "there is no audio to send to Hex.",
            )));
        }
        let bytes = wav_bytes(samples, rate)?;
        let path = temp_audio_path();
        fs::write(&path, bytes).map_err(|e| {
            transcribe_err(format!("could not write the temporary audio file: {e}"))
        })?;
        let transcript = self.transcribe_file_with_cancel(&path, lang, None, cancel);
        let _ = fs::remove_file(&path);
        Ok(transcript?.with_speech_alignment(samples, rate))
    }
}
pub(crate) fn detect_hex() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(HEX_ENV) {
        let path = PathBuf::from(path);
        return is_executable(&path).then_some(path);
    }
    let mut candidates: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| {
            std::env::split_paths(&path)
                .map(|d| d.join(executable_name()))
                .collect()
        })
        .unwrap_or_default();
    candidates.extend(platform_candidates());
    first_executable(candidates)
}
fn first_executable(candidates: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().find(|p| is_executable(p))
}
/// Reads Hex status enriched with the vocabulary count, when Hex is running.
pub fn hex_status_with_pipeline() -> Result<HexStatus, HexError> {
    HexClient::detect()?.status_with_vocabulary()
}
/// Starts the detected Hex (`hex start`) and waits until it answers.
pub fn start_hex() -> Result<(), HexError> {
    HexClient::detect()?.start()
}
pub(crate) fn align_words_to_speech(
    text: &str,
    speech: &[SpeechRange],
    dur: f64,
) -> Vec<CaptionWord> {
    let words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| is_speech_word(w))
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut spans = merge_spans(speech, dur);
    if spans.is_empty() {
        let duration = if dur > 0.0 {
            dur
        } else {
            words.iter().map(|w| word_weight(w)).sum::<f64>() * 0.08
        };
        spans.push(SpeechRange {
            start: 0.0,
            end: duration.max(0.2),
        });
    }
    let total_speech: f64 = spans.iter().map(|s| s.end - s.start).sum();
    if total_speech <= 0.0 {
        return Vec::new();
    }
    let weights: Vec<f64> = words.iter().map(|w| word_weight(w)).collect();
    let total_weight: f64 = weights.iter().sum::<f64>().max(1.0);
    let (mut out, mut cum, mut prev_end) = (Vec::with_capacity(words.len()), 0.0_f64, 0.0_f64);
    for (word, weight) in words.iter().zip(&weights) {
        let start_pos = cum / total_weight * total_speech;
        cum += weight;
        let end_pos = cum / total_weight * total_speech;
        let (raw_start, _) = locate(&spans, start_pos);
        let (raw_end, _) = locate(&spans, end_pos);
        let (_, span_idx) = locate(&spans, (start_pos + end_pos) / 2.0);
        let span = spans[span_idx];
        let start = raw_start.max(span.start).max(prev_end);
        let mut end = raw_end.min(span.end);
        if end - start < MIN_WORD_DURATION {
            end = (start + MIN_WORD_DURATION).min(span.end);
        }
        if end <= start {
            end = span.end;
            let adjusted = (end - MIN_WORD_DURATION).max(span.start).max(prev_end);
            if adjusted < end {
                push_word(&mut out, word, adjusted, end);
                prev_end = end;
                continue;
            }
        }
        push_word(&mut out, word, start, end);
        prev_end = end;
    }
    out
}
fn executable_name() -> &'static str {
    if cfg!(windows) { "hex.exe" } else { "hex" }
}
fn platform_candidates() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = [
        "/usr/bin/hex",
        "/usr/local/bin/hex",
        "/opt/homebrew/bin/hex",
        "/Applications/Hex.app/Contents/MacOS/hex",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();
    paths.extend(std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin/hex")));
    if cfg!(windows) {
        for var in ["LOCALAPPDATA", "PROGRAMFILES"] {
            if let Some(dir) = std::env::var_os(var) {
                paths.push(PathBuf::from(dir).join("Hex").join("hex.exe"));
            }
        }
    }
    paths
}
fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}
type Settings = BTreeMap<String, Value>;
macro_rules! raw {
    ($name:ident { $($(#[$attr:meta])* $f:ident: $t:ty),* $(,)? }) => {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct $name { $($(#[$attr])* $f: $t,)* }
    };
}
raw! { RawBackend { kind: Option<String>, device: Option<String> } }
raw! { RawModel { id: Option<String>, name: Option<String>, language: Option<String>, installed: bool, backend: Option<RawBackend> } }
raw! { RawSetting { key: Option<String>, value: Option<Value> } }
raw! { RawVocabEntry { term: Option<String>, sounds_like: Vec<Value> } }
raw! { RawReplacement { matched_phrase: Option<String>, output: Option<String> } }
raw! { RawMode { replacements: Vec<RawReplacement> } }
raw! { RawWord {
    text: Option<String>, word: Option<String>, timestamp: Option<[Option<f64>; 2]>,
    #[serde(alias = "start_time", alias = "startTime")] start: Option<f64>,
    #[serde(alias = "end_time", alias = "endTime")] end: Option<f64>,
} }
raw! { RawSegment {
    text: Option<String>, timestamp: Option<[Option<f64>; 2]>,
    #[serde(alias = "start_time", alias = "startTime")] start: Option<f64>,
    #[serde(alias = "end_time", alias = "endTime")] end: Option<f64>,
    words: Vec<RawWord>,
} }
raw! { RawReply {
    status: Option<String>, message: Option<String>, app_version: Option<String>,
    model: Option<Value>, labs: Vec<Value>, entries: Vec<RawVocabEntry>,
    settings: Vec<RawSetting>, text: Option<String>, language: Option<String>,
    duration: Option<f64>, audio_duration: Option<f64>, words: Vec<RawWord>, segments: Vec<RawSegment>,
} }
fn clean(text: Option<&str>) -> Option<String> {
    text.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty())
}
fn err_text(message: Option<String>, fallbacks: &[&str], code: i32) -> String {
    clean(message.as_deref())
        .or_else(|| fallbacks.iter().find_map(|f| clean(Some(f))))
        .unwrap_or_else(|| format!("Hex exited with code {code}."))
}
fn protocol(message: String) -> HexError {
    HexError::Protocol { message }
}
fn transcribe_err(message: String) -> HexError {
    HexError::Transcribe { message }
}
fn launch_err(message: String) -> HexError {
    HexError::Launch { message }
}
fn kind_err(kind: &str, message: String) -> HexError {
    match kind {
        "transcribe" => transcribe_err(message),
        "start" => launch_err(message),
        _ => protocol(message),
    }
}
fn msg(raw: &Option<RawReply>) -> Option<String> {
    raw.as_ref().and_then(|r| r.message.clone())
}
fn fail(code: i32, m: Option<String>, fb: &[&str], kind: &str) -> HexError {
    kind_err(kind, err_text(m, fb, code))
}
fn ensure_ok(raw: &RawReply, unknown: &str, kind: &str) -> Result<(), HexError> {
    if raw.status.as_deref() == Some("error") {
        let text = clean(raw.message.as_deref()).unwrap_or_else(|| unknown.to_owned());
        Err(kind_err(kind, text))
    } else {
        Ok(())
    }
}
fn reply(out: &str) -> Option<RawReply> {
    serde_json::from_str(out.trim()).ok()
}
fn gate(
    out: &str,
    fallbacks: &[&str],
    code: i32,
    kind: &str,
    cmd: &str,
) -> Result<RawReply, HexError> {
    let raw = reply(out);
    if code != 0 {
        return Err(fail(code, msg(&raw), fallbacks, kind));
    }
    raw.ok_or_else(|| protocol(format!("`hex {cmd} --json` did not return JSON.")))
}
fn parse_status(out: &str, code: i32, binary: &Path) -> Result<HexStatus, HexError> {
    if code == HEX_STOPPED_EXIT_CODE {
        return Ok(status_from(reply(out).unwrap_or_default(), binary, false));
    }
    let raw = gate(out, &[out], code, "", "status")?;
    ensure_ok(&raw, "Hex reported an unknown status error.", "")?;
    Ok(status_from(raw, binary, true))
}
fn status_from(raw: RawReply, binary: &Path, running: bool) -> HexStatus {
    let model = raw
        .model
        .and_then(|v| serde_json::from_value::<RawModel>(v).ok())
        .and_then(|m| {
            let id = clean(m.id.as_deref())?;
            let backend = m.backend.unwrap_or_default();
            Some(HexModel {
                name: clean(m.name.as_deref()).unwrap_or_else(|| id.clone()),
                id,
                language: clean(m.language.as_deref()),
                installed: m.installed,
                backend: clean(backend.kind.as_deref()),
                device: clean(backend.device.as_deref()),
            })
        });
    HexStatus {
        binary: binary.to_path_buf(),
        app_version: clean(raw.app_version.as_deref()),
        running,
        model,
        vocabulary_count: None,
        labs: raw
            .labs
            .iter()
            .filter_map(|l| l.as_str().map(str::to_owned))
            .collect(),
    }
}
fn parse_start(out: &str, err: &str, code: i32) -> Result<(), HexError> {
    let raw = reply(out);
    if code != 0 {
        return Err(fail(code, msg(&raw), &[err, out], "start"));
    }
    if let Some(raw) = raw {
        ensure_ok(&raw, "Hex reported an unknown start error.", "start")?;
    }
    Ok(())
}
fn parse_vocabulary(out: &str, code: i32) -> Result<Vec<HexVocabularyEntry>, HexError> {
    if code == HEX_STOPPED_EXIT_CODE {
        return Err(protocol(
            "Hex is not running, so its vocabulary cannot be read yet.".to_owned(),
        ));
    }
    let raw = gate(out, &[out], code, "", "vocabulary list")?;
    ensure_ok(&raw, "Hex reported an unknown vocabulary error.", "")?;
    Ok(raw
        .entries
        .into_iter()
        .filter_map(|e| {
            let term = clean(e.term.as_deref())?;
            let sounds_like = e
                .sounds_like
                .iter()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect();
            Some(HexVocabularyEntry { term, sounds_like })
        })
        .collect())
}
fn parse_settings(out: &str, code: i32) -> Result<Settings, HexError> {
    if code == HEX_STOPPED_EXIT_CODE {
        return Err(protocol(
            "Hex is not running, so its settings cannot be read yet.".to_owned(),
        ));
    }
    let raw = gate(out, &[out], code, "", "settings list")?;
    Ok(raw
        .settings
        .into_iter()
        .filter_map(|s| Some((clean(s.key.as_deref())?, s.value?)))
        .collect())
}
fn pipeline_from_parts(v: Vec<HexVocabularyEntry>, on: bool, s: &Settings) -> HexTextPipeline {
    let flag = |k: &str| s.get(k).and_then(Value::as_bool).unwrap_or(false);
    let convert = |r: RawReplacement| {
        Some(HexTextReplacement {
            matched_phrase: clean(r.matched_phrase.as_deref())?,
            output: clean(r.output.as_deref())?,
        })
    };
    let from_mode = |m: RawMode| m.replacements.into_iter().filter_map(convert).collect();
    let replacements: Vec<HexTextReplacement> = s
        .get("dictation_processing.default_mode")
        .and_then(|m| serde_json::from_value::<RawMode>(m.clone()).ok())
        .map_or_else(Vec::new, from_mode);
    HexTextPipeline {
        vocabulary: v,
        vocabulary_enabled: on,
        replacements,
        spoken_formatting: flag("labs.spoken_formatting"),
        spoken_symbols: flag("labs.spoken_symbols"),
        filler_words: flag("labs.filler_words") || flag("clean_up_what_i_say"),
    }
}
fn pair(ts: Option<[Option<f64>; 2]>, start: Option<f64>, end: Option<f64>) -> Option<(f64, f64)> {
    if let Some([Some(s), Some(e)]) = ts
        && s.is_finite()
        && e.is_finite()
        && e > s
    {
        return Some((s, e));
    }
    let (s, e) = (start?, end?);
    (s.is_finite() && e.is_finite() && e > s).then_some((s, e))
}
fn model_label(value: Option<Value>) -> Option<String> {
    match value {
        Some(Value::String(s)) => Some(s),
        Some(Value::Object(fields)) => clean(fields.get("name").and_then(Value::as_str))
            .or_else(|| clean(fields.get("id").and_then(Value::as_str))),
        _ => None,
    }
}
fn convert_words(raw: Vec<RawWord>) -> Vec<CaptionWord> {
    let mut words: Vec<CaptionWord> = raw
        .iter()
        .filter_map(|w| {
            let text = clean(w.text.as_deref()).or_else(|| clean(w.word.as_deref()))?;
            if !is_speech_word(&text) {
                return None;
            }
            let (start, end) = pair(w.timestamp, w.start, w.end)?;
            Some(CaptionWord { text, start, end })
        })
        .collect();
    words.sort_by(|a, b| a.start.total_cmp(&b.start));
    words
}
fn convert_segments(raw: Vec<RawSegment>) -> Vec<HexSegment> {
    raw.into_iter()
        .filter_map(|seg| {
            let text = clean(seg.text.as_deref())?;
            let (start, end) = pair(seg.timestamp, seg.start, seg.end).unwrap_or((0.0, 0.0));
            let mut words = convert_words(seg.words);
            if words.is_empty() && end > start {
                words = distribute_words(&text, start, end);
            }
            Some(HexSegment {
                text,
                start,
                end,
                words,
            })
        })
        .collect()
}
fn parse_transcribe(out: &str, err: &str, code: i32) -> Result<HexTranscript, HexError> {
    let raw = gate(out, &[err, out], code, "transcribe", "transcribe")?;
    ensure_ok(&raw, "Hex reported an unknown error.", "transcribe")?;
    let mut words = convert_words(raw.words);
    let segments = convert_segments(raw.segments);
    if words.is_empty() {
        words = segments
            .iter()
            .flat_map(|s| s.words.iter().cloned())
            .collect();
    }
    let text = clean(raw.text.as_deref()).unwrap_or_else(|| {
        words
            .iter()
            .map(|w| w.text.trim())
            .collect::<Vec<_>>()
            .join(" ")
    });
    if text.is_empty() && segments.is_empty() {
        return Err(protocol(
            "Hex returned a transcript without text.".to_owned(),
        ));
    }
    Ok(HexTranscript {
        text,
        language: raw.language,
        model: model_label(raw.model),
        duration: raw
            .duration
            .or(raw.audio_duration)
            .filter(|d| d.is_finite() && *d > 0.0),
        segments,
        words,
    })
}
fn distribute_words(text: &str, start: f64, end: f64) -> Vec<CaptionWord> {
    let tokens: Vec<&str> = text
        .split_whitespace()
        .filter(|w| is_speech_word(w))
        .collect();
    if tokens.is_empty() || end <= start {
        return Vec::new();
    }
    let total: f64 = tokens.iter().map(|w| word_weight(w)).sum::<f64>().max(1.0);
    let span = end - start;
    let (mut cum, mut out) = (0.0_f64, Vec::with_capacity(tokens.len()));
    for w in &tokens {
        let ws = start + cum / total * span;
        cum += word_weight(w);
        let we = start + cum / total * span;
        push_word(&mut out, w, ws, we.max(ws + MIN_WORD_DURATION).min(end));
    }
    out
}
fn push_word(out: &mut Vec<CaptionWord>, word: &str, start: f64, end: f64) {
    out.push(CaptionWord {
        text: word.to_owned(),
        start: round_ms(start),
        end: round_ms(end),
    });
}
fn word_weight(word: &str) -> f64 {
    word.chars()
        .filter(|c| c.is_alphanumeric() || *c == '\'')
        .count()
        .max(1) as f64
        + 1.0
}
fn merge_spans(speech: &[SpeechRange], dur: f64) -> Vec<SpeechRange> {
    let mut spans: Vec<SpeechRange> = speech
        .iter()
        .copied()
        .filter(|s| s.start.is_finite() && s.end.is_finite() && s.end > s.start)
        .map(|s| SpeechRange {
            start: s.start.max(0.0),
            end: if dur > 0.0 { s.end.min(dur) } else { s.end },
        })
        .filter(|s| s.end > s.start)
        .collect();
    spans.sort_by(|a, b| a.start.total_cmp(&b.start));
    merge_ranges(&spans, 0.0)
}
fn locate(spans: &[SpeechRange], target: f64) -> (f64, usize) {
    let mut remaining = target.max(0.0);
    for (i, span) in spans.iter().enumerate() {
        let len = span.end - span.start;
        if remaining <= len {
            return (span.start + remaining.min(len), i);
        }
        remaining -= len;
    }
    match spans.last() {
        Some(span) => (span.end, spans.len().saturating_sub(1)),
        None => (0.0, 0),
    }
}
fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
struct CommandOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}
fn run_command(cmd: &mut Command, cancel: Option<&AtomicBool>) -> Result<CommandOutput, HexError> {
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = child.map_err(|e| HexError::Launch {
        message: format!("could not start Hex: {e}"),
    })?;
    let stdout = spawn_reader(child.stdout.take());
    let stderr = spawn_reader(child.stderr.take());
    let status = loop {
        if cancel.is_some_and(|f| f.load(Ordering::Relaxed)) {
            let _ = child.kill();
            let _ = child.wait();
            join_reader(stdout);
            join_reader(stderr);
            return Err(HexError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => thread::sleep(CANCEL_POLL),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(HexError::Launch {
                    message: format!("could not wait for Hex: {e}"),
                });
            }
        }
    };
    Ok(CommandOutput {
        status,
        stdout: join_reader(stdout),
        stderr: join_reader(stderr),
    })
}
fn spawn_reader<T: Read + Send + 'static>(r: Option<T>) -> Option<thread::JoinHandle<Vec<u8>>> {
    r.map(|mut r| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = r.read_to_end(&mut buf);
            buf
        })
    })
}
fn join_reader(h: Option<thread::JoinHandle<Vec<u8>>>) -> Vec<u8> {
    h.and_then(|h| h.join().ok()).unwrap_or_default()
}
fn temp_audio_path() -> PathBuf {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |e| e.as_nanos());
    std::env::temp_dir().join(format!(
        "ezdit-hex-{}-{counter}-{nanos}.wav",
        std::process::id()
    ))
}
fn wav_bytes(samples: &[f32], rate: u32) -> Result<Vec<u8>, HexError> {
    if rate == 0 {
        return Err(HexError::Transcribe {
            message: String::from("the mixdown has no sample rate."),
        });
    }
    let data = samples
        .len()
        .checked_mul(2)
        .and_then(|n| u32::try_from(n).ok());
    let Some(data_bytes) = data else {
        return Err(HexError::Transcribe {
            message: String::from("the mixdown is too long for Hex."),
        });
    };
    let mut bytes = Vec::with_capacity(44 + data_bytes as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&36_u32.saturating_add(data_bytes).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&[1, 0, 1, 0]);
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&rate.saturating_mul(2).to_le_bytes());
    bytes.extend_from_slice(&[2, 0, 16, 0]);
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());
    for sample in samples
        .iter()
        .map(|s| (f64::from(s.clamp(-1.0, 1.0)) * f64::from(i16::MAX)).round() as i16)
    {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    Ok(bytes)
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    const RUNNING_STATUS: &str = r#"{"version":6,"status":"status","app_version":"3.7.0","pid":1469,"listener":{"running":true,"status":"Enabled"},"model":{"id":"fluid_speech_pro","name":"Fluid Speech Pro","language":"auto","installed":true,"backend":{"kind":"vulkan","device":"NVIDIA GeForce RTX 3070 Laptop GPU"}}}"#;
    fn bin() -> PathBuf {
        PathBuf::from("/usr/bin/hex")
    }
    fn parsed(json: &str) -> HexTranscript {
        parse_transcribe(json, "", 0).expect("transcript")
    }
    fn r(start: f64, end: f64) -> SpeechRange {
        SpeechRange { start, end }
    }
    fn vocab(term: &str, sounds: &[&str]) -> HexVocabularyEntry {
        serde_json::from_value(serde_json::json!({"term": term, "soundsLike": sounds}))
            .expect("vocab entry")
    }
    fn pipeline() -> HexTextPipeline {
        HexTextPipeline {
            vocabulary: vec![
                vocab("deepseek", &["deep six", "dep sick"]),
                vocab("t3", &["the three"]),
            ],
            vocabulary_enabled: true,
            replacements: vec![HexTextReplacement {
                matched_phrase: "excalibur".into(),
                output: "Excalidraw".into(),
            }],
            spoken_formatting: true,
            spoken_symbols: true,
            filler_words: true,
        }
    }
    #[cfg(unix)]
    fn write_executable(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let binary = dir.join("hex");
        fs::write(&binary, body).expect("write fake");
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).expect("chmod");
        binary
    }
    #[test]
    fn hex_pipeline_and_binary_cases() {
        let s = parse_status(RUNNING_STATUS, 0, &bin()).expect("status");
        let m = s.model.as_ref().expect("model");
        assert_eq!(
            (
                s.app_version.as_deref(),
                s.running,
                s.can_transcribe(),
                m.id.as_str()
            ),
            (Some("3.7.0"), true, true, "fluid_speech_pro")
        );
        assert_eq!(s.summary(), "Hex 3.7.0 · Fluid Speech Pro (Vulkan)");
        assert!(s.detail().contains("RTX 3070"));
        let stopped = parse_status("", HEX_STOPPED_EXIT_CODE, &bin()).expect("status");
        assert!(stopped.summary() == "Hex installed · daemon stopped" && stopped.can_transcribe());
        assert!(matches!(
            parse_status("", 1, &bin()).unwrap_err(),
            HexError::Protocol { .. }
        ));
        let t = parsed(
            r#"{"version":6,"status":"transcript","text":"Hello there.","language":"en","model":"fluid_speech_pro","duration":2.4,"words":[{"text":"Hello","start":0.2,"end":0.5},{"text":"there.","start":0.55,"end":0.9}]}"#,
        );
        assert_eq!(
            (t.words.len(), t.words[0].start, t.words[1].end, t.duration),
            (2, 0.2, 0.9, Some(2.4))
        );
        let t = parsed(
            r#"{"version":6,"status":"transcript","text":"Hello there.","segments":[{"text":"Hello there.","start":1.0,"end":2.0}]}"#,
        );
        assert_eq!(
            (t.segments.len(), t.words[0].start, t.words[1].end),
            (1, 1.0, 2.0)
        );
        assert!(matches!(
            parse_transcribe(
                r#"{"status":"error","message":"couldn't read clip"}"#,
                "",
                1
            )
            .unwrap_err(),
            HexError::Transcribe { .. }
        ));
        let speech = vec![r(0.5, 1.0), r(2.0, 2.6)];
        let words = align_words_to_speech("Hello there. General Kenobi.", &speech, 3.0);
        assert_eq!(words.len(), 4);
        assert!(words.iter().all(|w| {
            w.end > w.start
                && speech
                    .iter()
                    .any(|sp| w.start >= sp.start - 1e-6 && w.end <= sp.end + 1e-6)
        }));
        assert!(words[2].start - words[1].end >= 0.9, "pause survives");
        let words = align_words_to_speech("one two three four", &[], 4.0);
        assert!(
            words.len() == 4 && words[0].start.abs() < 1e-6 && (words[3].end - 4.0).abs() < 1e-6
        );
        assert!(align_words_to_speech("   ", &[], 1.0).is_empty());
        let aligned = parsed(r#"{"text":"Hello there from Hex."}"#)
            .with_speech_alignment(&vec![0.0_f32; 32_000], 16_000);
        assert_eq!((aligned.words.len(), aligned.duration), (4, Some(2.0)));
        let shared = parsed(r#"{"text":"Hello","language":"en"}"#)
            .with_speech_alignment(&vec![0.0_f32; 16_000], 16_000)
            .into_transcript(1.0);
        assert_eq!(
            (
                shared.text.as_str(),
                shared.model.as_str(),
                shared.words.len()
            ),
            ("Hello", "hex", 1)
        );
        let bytes = wav_bytes(&[0.0, 0.5, -0.5], 16_000).expect("wav");
        assert!(
            bytes.starts_with(b"RIFF")
                && &bytes[8..12] == b"WAVE"
                && &bytes[36..40] == b"data"
                && bytes.len() == 50
        );
        assert_eq!(
            u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]),
            16_000
        );

        let p = pipeline();
        for (input, expected) in [
            (
                "I asked deep six about the three and excalibur.",
                "I asked deepseek about t3 and Excalidraw.",
            ),
            (
                "um hello comma world new line hashtag t3",
                "hello, world\n#t3",
            ),
            ("open quote hello there close quote", "\"hello there\""),
            (
                "is that true question mark yes exclamation point",
                "is that true? yes!",
            ),
            (
                "first part new paragraph second part",
                "first part\n\nsecond part",
            ),
        ] {
            assert_eq!(apply_text_pipeline(input, &p), expected);
        }
        let mut p = pipeline();
        p.vocabulary_enabled = false;
        assert_eq!(apply_text_pipeline("deep six", &p), "deep six");
        let transcript = parsed(
            r#"{"text":"um deep six rocks","words":[{"text":"um","start":0.0,"end":0.1},{"text":"deep","start":0.2,"end":0.4},{"text":"six","start":0.4,"end":0.6},{"text":"rocks","start":0.7,"end":1.0}]}"#,
        );
        let t = transcript.with_text_pipeline(&pipeline());
        assert_eq!(
            (
                t.text.as_str(),
                t.words.len(),
                t.words[0].start,
                t.words[0].end
            ),
            ("deepseek rocks", 2, 0.2, 0.6)
        );
        let entries = parse_vocabulary(
            r#"{"entries":[{"term":"deepseek","sounds_like":["deep six"]}]}"#,
            0,
        )
        .expect("vocabulary");
        assert_eq!((entries.len(), entries[0].term.as_str()), (1, "deepseek"));
        assert!(matches!(
            parse_vocabulary("", HEX_STOPPED_EXIT_CODE).unwrap_err(),
            HexError::Protocol { .. }
        ));
        let settings = parse_settings(r#"{"settings":[{"key":"labs.filler_words","value":true},{"key":"dictation_processing.default_mode","value":{"replacements":[{"matched_phrase":"excalibur","output":"Excalidraw"}]}}]}"#, 0).expect("settings");
        let p = pipeline_from_parts(vec![vocab("t3", &["the three"])], true, &settings);
        assert_eq!(
            (p.filler_words, p.replacements[0].output.as_str()),
            (true, "Excalidraw")
        );
        parse_start(r#"{"status":"done"}"#, "", 0).expect("start");
        assert!(matches!(
            parse_start("", "", 1).unwrap_err(),
            HexError::Launch { .. }
        ));

        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().expect("tempdir");
            let script = format!(
                "#!/bin/sh\ncase \"$1\" in\nstatus) cat <<'JSON'\n{RUNNING_STATUS}\nJSON\n;;\ntranscribe) echo '{{\"version\":6,\"status\":\"transcript\",\"text\":\"Hello from Hex.\"}}' ;;\n*) exit 2 ;;\nesac\n"
            );
            let client = HexClient::new(write_executable(dir.path(), &script));
            assert_eq!(
                client.status().expect("status").app_version.as_deref(),
                Some("3.7.0")
            );
            let audio = dir.path().join("audio.wav");
            fs::write(&audio, b"RIFF").expect("audio");
            assert_eq!(
                client
                    .transcribe_file_with_cancel(&audio, Some("en"), None, None)
                    .expect("transcribe")
                    .text,
                "Hello from Hex."
            );
            let stopped = HexClient::new(write_executable(dir.path(), "#!/bin/sh\nexit 3\n"))
                .status()
                .expect("status");
            assert!(!stopped.running && stopped.summary() == "Hex installed · daemon stopped");
            let cancel = std::sync::Arc::new(AtomicBool::new(true));
            let slow = HexClient::new(write_executable(dir.path(), "#!/bin/sh\nsleep 30\n"));
            assert!(matches!(
                slow.transcribe_file_with_cancel(&audio, None, None, Some(&cancel))
                    .unwrap_err(),
                HexError::Cancelled
            ));
        }
    }
}
