use super::common::{
    alert, bytes, dot, eta, faint_mono, field, footer_row, keyed_button, keyed_plain_button, note,
    option_tile, progress_bar, text_field,
};
use crate::theme::palette;
use crate::ui::{self, ElExt, Size, Variant, body, caption, hrow, surface_col, vcol};
use rune::{El, Transition};
use rune::{edit::TextEdit, tok::TextStyle};
use std::{collections::HashMap, path::Path};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Video,
    Audio,
}
impl Mode {
    const INFO: [(&'static str, &'static str, &'static str); 2] = [
        ("video", "Video (Max quality)", "Best video + audio · MP4"),
        ("audio", "Audio (Max quality)", "Best audio · M4A"),
    ];
    fn info(self) -> &'static (&'static str, &'static str, &'static str) {
        &Self::INFO[self as usize]
    }
    pub(crate) fn slug(self) -> &'static str {
        self.info().0
    }
    pub(crate) fn tile_title(self) -> &'static str {
        self.info().1
    }
    pub(crate) fn tile_subtitle(self) -> &'static str {
        self.info().2
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stage {
    #[default]
    FetchingInfo,
    DownloadingVideo,
    DownloadingAudio,
    Downloading,
    Merging,
    ExtractingAudio,
    Importing,
}
impl Stage {
    pub(crate) fn label(self) -> &'static str {
        [
            "Fetching info…",
            "Downloading video…",
            "Downloading audio…",
            "Downloading…",
            "Merging video and audio…",
            "Extracting audio…",
            "Importing…",
        ][self as usize]
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ProgressUpdate {
    pub(crate) ratio: Option<f64>,
    pub(crate) stage: Stage,
    pub(crate) message: String,
    pub(crate) speed_bps: Option<f64>,
    pub(crate) eta_seconds: Option<f64>,
    pub(crate) downloaded_bytes: Option<u64>,
    pub(crate) total_bytes: Option<u64>,
}
impl ProgressUpdate {
    fn new(stage: Stage) -> Self {
        Self {
            stage,
            message: stage.label().to_owned(),
            ..Self::default()
        }
    }
}
pub(crate) fn should_emit_progress(
    prev: &ProgressUpdate,
    next: &ProgressUpdate,
    secs_since: f64,
) -> bool {
    if prev.stage != next.stage || prev.message != next.message {
        return true;
    }
    let stepped = match (prev.ratio, next.ratio) {
        (None, Some(_)) => true,
        (Some(a), Some(b)) => (b - a).abs() >= 0.005,
        _ => false,
    };
    if stepped {
        return secs_since >= 0.04
            || (next.ratio.unwrap_or(0.0) - prev.ratio.unwrap_or(0.0)).abs() >= 0.02;
    }
    secs_since >= 0.25 && prev != next
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Phase {
    #[default]
    Setup,
    Downloading,
    Done,
    Error,
}
#[derive(Default)]
pub(crate) struct YoutubeState {
    pub(crate) open: bool,
    pub(crate) phase: Phase,
    pub(crate) url: TextEdit,
    pub(crate) mode: Mode,
    pub(crate) error: Option<String>,
    pub(crate) progress: Option<f64>,
    pub(crate) message: String,
    pub(crate) stage: Stage,
    pub(crate) speed_bps: Option<f64>,
    pub(crate) eta_seconds: Option<f64>,
    pub(crate) downloaded_bytes: Option<u64>,
    pub(crate) total_bytes: Option<u64>,
}
impl YoutubeState {
    pub(crate) fn new() -> Self {
        Self {
            message: "Downloading…".to_owned(),
            ..Self::default()
        }
    }
    pub(crate) fn open(&mut self) {
        self.open = true;
        self.reset();
    }
    pub(crate) fn reset(&mut self) {
        let open = self.open;
        *self = Self::new();
        self.open = open;
    }
    pub(crate) fn floating_visible(&self) -> bool {
        !self.open && matches!(self.phase, Phase::Downloading | Phase::Error)
    }
    pub(crate) fn detail_line(&self) -> String {
        let sizes = match (self.downloaded_bytes, self.total_bytes) {
            (Some(d), Some(t)) => Some(format!("{} / {}", bytes(d), bytes(t))),
            _ => None,
        };
        let parts = [
            sizes,
            self.speed_bps.filter(|s| *s > 0.0).map(format_speed),
            (self.phase == Phase::Downloading).then(|| eta(self.eta_seconds)),
        ];
        parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
    pub(crate) fn try_start(&mut self) -> Option<(String, Mode)> {
        match validate_youtube_url(&self.url.text) {
            Ok(url) => {
                self.phase = Phase::Downloading;
                self.error = None;
                self.progress = None;
                self.stage = Stage::FetchingInfo;
                self.message = Stage::FetchingInfo.label().to_owned();
                self.speed_bps = None;
                self.eta_seconds = None;
                self.downloaded_bytes = None;
                self.total_bytes = None;
                Some((url, self.mode))
            }
            Err(reason) => {
                self.phase = Phase::Setup;
                self.error = Some(reason);
                None
            }
        }
    }
    pub(crate) fn tick_progress(&mut self, update: &ProgressUpdate) {
        if self.phase != Phase::Downloading {
            return;
        }
        self.stage = update.stage;
        if !update.message.is_empty() {
            self.message.clone_from(&update.message);
        }
        if let Some(ratio) = update.ratio {
            let ratio = ratio.clamp(0.0, 1.0);
            self.progress = Some(self.progress.map_or(ratio, |previous| previous.max(ratio)));
        }
        self.speed_bps = update.speed_bps.or(self.speed_bps);
        self.eta_seconds = update.eta_seconds.or(self.eta_seconds);
        self.downloaded_bytes = update.downloaded_bytes.or(self.downloaded_bytes);
        self.total_bytes = update.total_bytes.or(self.total_bytes);
    }
    pub(crate) fn complete(&mut self) {
        self.phase = Phase::Done;
        self.progress = Some(1.0);
        self.stage = Stage::Importing;
        self.speed_bps = None;
        self.eta_seconds = None;
        self.error = None;
    }
    pub(crate) fn fail(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
        self.phase = Phase::Error;
        self.speed_bps = None;
        self.eta_seconds = None;
    }
    pub(crate) fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::SelectMode(mode) => {
                if self.phase == Phase::Setup || self.phase == Phase::Error {
                    self.mode = mode;
                    self.error = None;
                }
            }
            Msg::Import => {
                let _ = self.try_start();
            }
            Msg::Cancel | Msg::Dismiss => self.reset(),
        }
    }
    fn title(&self) -> &'static str {
        match self.phase {
            Phase::Setup => "Import from YouTube",
            Phase::Downloading => "Importing from YouTube",
            Phase::Done => "YouTube import ready",
            Phase::Error => "YouTube import failed",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Msg {
    Import,
    Cancel,
    Dismiss,
    SelectMode(Mode),
}
pub(crate) fn yt_dlp_program() -> &'static str {
    "yt-dlp"
}
const YOUTUBE_HOSTS: &[&str] = &[
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtu.be",
    "www.youtu.be",
];
fn valid_video_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
}
fn invalid_link() -> String {
    "That does not look like a YouTube video link. Paste a youtube.com/watch, youtube.com/shorts or youtu.be link and try again.".to_owned()
}
pub(crate) fn validate_youtube_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(
            "Paste a YouTube link first — for example https://www.youtube.com/watch?v=… ."
                .to_owned(),
        );
    }
    if trimmed.starts_with('-')
        || trimmed
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(invalid_link());
    }
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let rest = match without_fragment.split_once("://") {
        Some((scheme, rest)) => {
            if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
                return Err(invalid_link());
            }
            rest
        }
        None => without_fragment,
    };
    let (authority, path_and_query) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    if authority.is_empty() || authority.contains('@') || authority.contains(':') {
        return Err(invalid_link());
    }
    let host = authority.to_ascii_lowercase();
    if !YOUTUBE_HOSTS.contains(&host.as_str()) {
        return Err(invalid_link());
    }
    let (path, query) = match path_and_query.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (path_and_query, None),
    };
    let with_query = |normalized: String| match query {
        Some(query) if !query.is_empty() => format!("{normalized}?{query}"),
        _ => normalized,
    };
    if host == "youtu.be" || host == "www.youtu.be" {
        let id = path.trim_matches('/');
        if !valid_video_id(id) || id.contains('/') {
            return Err(invalid_link());
        }
        return Ok(with_query(format!("https://youtu.be/{id}")));
    }
    if path == "/watch" {
        let video_id = query.unwrap_or("").split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == "v").then_some(value)
        });
        return match video_id {
            Some(id) if valid_video_id(id) => Ok(with_query(format!("https://{host}/watch"))),
            _ => Err(invalid_link()),
        };
    }
    for prefix in ["/shorts/", "/live/", "/embed/"] {
        if let Some(id) = path.strip_prefix(prefix) {
            let id = id.trim_matches('/');
            if valid_video_id(id) && !id.contains('/') {
                return Ok(with_query(format!("https://{host}{prefix}{id}")));
            }
            return Err(invalid_link());
        }
    }
    Err(invalid_link())
}
pub(crate) fn output_template(output_dir: &Path) -> String {
    output_dir
        .join("%(title).80s.%(ext)s")
        .to_string_lossy()
        .into_owned()
}
pub(crate) const PROGRESS_TEMPLATE: &str = "download:EZYT|%(progress.status)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(progress.filename)s";
pub(crate) fn build_yt_dlp_args(url: &str, output_dir: &Path, mode: Mode) -> Vec<String> {
    let prefix: &[&str] = match mode {
        Mode::Video => &["-f", "bv*+ba/b", "--merge-output-format", "mp4"],
        Mode::Audio => &[
            "-f",
            "bestaudio/best",
            "-x",
            "--audio-format",
            "m4a",
            "--audio-quality",
            "0",
        ],
    };
    let template = output_template(output_dir);
    prefix
        .iter()
        .copied()
        .chain([
            "--no-playlist",
            "--no-part",
            "--newline",
            "--progress-template",
            PROGRESS_TEMPLATE,
            "-o",
            &template,
            "--print",
            "after_move:filepath",
            url,
        ])
        .map(ToOwned::to_owned)
        .collect()
}
pub(crate) fn parse_download_percent(line: &str) -> Option<f64> {
    parse_progress_line(line).ratio
}
pub(crate) fn format_speed(bytes_per_sec: f64) -> String {
    let value = bytes_per_sec.max(0.0);
    for (unit, scale, prec) in [
        ("B/s", 1.0, 0),
        ("KiB/s", 1024.0, 0),
        ("MiB/s", 1024.0_f64.powi(2), 1),
        ("GiB/s", 1024.0_f64.powi(3), 2),
    ] {
        let scaled = value / scale;
        if scaled < 1024.0 || unit == "GiB/s" {
            return format!("{scaled:.prec$} {unit}", prec = prec);
        }
    }
    String::new()
}
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RawProgressLine {
    pub(crate) ratio: Option<f64>,
    pub(crate) filename: Option<String>,
    pub(crate) is_destination: bool,
    pub(crate) finished: bool,
    pub(crate) speed_bps: Option<f64>,
    pub(crate) eta_seconds: Option<f64>,
    pub(crate) downloaded_bytes: Option<u64>,
    pub(crate) total_bytes: Option<u64>,
    pub(crate) stage: Option<Stage>,
}
fn stage_hint(line: &str) -> Option<Stage> {
    if line.contains("[Merger]") || line.contains("Merging formats") {
        Some(Stage::Merging)
    } else if line.contains("[ExtractAudio]") {
        Some(Stage::ExtractingAudio)
    } else if line.contains("[youtube]")
        || line.contains("[info]")
        || line.contains("Downloading webpage")
        || line.contains("Downloading video info")
        || line.contains("Fetching video info")
    {
        Some(Stage::FetchingInfo)
    } else {
        None
    }
}
fn parse_number_or_none(field: &str) -> Option<f64> {
    let field = field.trim();
    if field.is_empty() || field == "NA" || field == "None" {
        return None;
    }
    field.parse::<f64>().ok().filter(|value| value.is_finite())
}
fn parse_bytes_or_none(field: &str) -> Option<u64> {
    parse_number_or_none(field).map(|value| value.max(0.0) as u64)
}
fn parse_size_bytes(token: &str) -> Option<u64> {
    let token = token.trim().trim_end_matches(',');
    let split = token
        .find(|ch: char| !(ch.is_ascii_digit() || matches!(ch, '.' | '-' | '+')))
        .unwrap_or(token.len());
    let (number, unit) = token.split_at(split);
    let scale = match unit {
        "TiB" => 1024_f64.powi(4),
        "GiB" => 1024_f64.powi(3),
        "MiB" => 1024_f64.powi(2),
        "KiB" => 1024.0,
        "TB" => 1000_f64.powi(4),
        "GB" => 1000_f64.powi(3),
        "MB" => 1000_f64.powi(2),
        "KB" => 1000.0,
        "B" | "" => 1.0,
        _ => return None,
    };
    number
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| (v * scale).max(0.0) as u64)
}
fn parse_clock_seconds(token: &str) -> Option<f64> {
    let token = token.trim().trim_end_matches(',');
    token
        .split(':')
        .try_fold(0.0, |total, part| {
            part.parse::<f64>().ok().map(|v| total * 60.0 + v)
        })
        .filter(|v| v.is_finite())
}
pub(crate) fn parse_progress_line(line: &str) -> RawProgressLine {
    let trimmed = line.trim();
    let mut raw = RawProgressLine {
        stage: stage_hint(trimmed),
        ..RawProgressLine::default()
    };
    let template_rest = trimmed
        .strip_prefix("download:EZYT|")
        .or_else(|| trimmed.strip_prefix("EZYT|"));
    if let Some(rest) = template_rest {
        let mut fields = rest.splitn(7, '|');
        let status = fields.next().unwrap_or("").trim();
        raw.downloaded_bytes = fields.next().and_then(parse_bytes_or_none);
        let total = fields.next().and_then(parse_bytes_or_none);
        let estimate = fields.next().and_then(parse_bytes_or_none);
        raw.total_bytes = total.or(estimate);
        raw.speed_bps = fields.next().and_then(parse_number_or_none);
        raw.eta_seconds = fields.next().and_then(parse_number_or_none);
        let filename = fields.next().unwrap_or("").trim();
        raw.filename = (!filename.is_empty() && filename != "NA").then(|| filename.to_owned());
        raw.finished = status.eq_ignore_ascii_case("finished");
        raw.ratio = match (raw.downloaded_bytes, raw.total_bytes) {
            (Some(d), Some(t)) if t > 0 => Some((d as f64 / t as f64).clamp(0.0, 1.0)),
            _ if raw.finished => Some(1.0),
            _ => None,
        };
        return raw;
    }
    if let Some(destination) = trimmed
        .strip_prefix("[download] Destination:")
        .map(str::trim)
    {
        raw.is_destination = true;
        raw.filename = (!destination.is_empty()).then(|| destination.to_owned());
        return raw;
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    for (index, token) in tokens.iter().enumerate() {
        if let Some(number) = token.strip_suffix('%')
            && let Ok(percent) = number.parse::<f64>()
        {
            raw.ratio = Some((percent / 100.0).clamp(0.0, 1.0));
            raw.finished = raw.ratio.is_some_and(|ratio| ratio >= 0.999);
        }
        if matches!(*token, "of" | "~") {
            if let Some(size) = tokens.get(index + 1) {
                raw.total_bytes = parse_size_bytes(size);
            } else if *token == "of"
                && let Some(size) = tokens.get(index + 2)
            {
                raw.total_bytes = parse_size_bytes(size);
            }
        }
        if *token == "at"
            && let Some(speed) = tokens.get(index + 1)
        {
            raw.speed_bps = speed
                .strip_suffix("/s")
                .and_then(parse_size_bytes)
                .map(|b| b as f64)
                .or_else(|| speed.parse::<f64>().ok());
        }
        if *token == "ETA"
            && let Some(eta_token) = tokens.get(index + 1)
        {
            raw.eta_seconds = parse_clock_seconds(eta_token);
        }
    }
    if let (Some(ratio), Some(total)) = (raw.ratio, raw.total_bytes) {
        raw.downloaded_bytes = Some((ratio * total as f64).round() as u64);
    }
    raw
}
#[derive(Debug, Default)]
pub(crate) struct YoutubeProgressTracker {
    mode: Mode,
    current_file: Option<String>,
    finished: Vec<String>,
    last_ratio: f64,
    streams: HashMap<String, (u64, Option<u64>)>,
}
impl YoutubeProgressTracker {
    pub(crate) fn new(mode: Mode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }
    fn expected_segments(&self) -> f64 {
        match self.mode {
            Mode::Video => 2.0,
            Mode::Audio => 1.0,
        }
    }
    fn segment_key(&self, raw: &RawProgressLine) -> String {
        if let Some(filename) = &raw.filename {
            return filename.clone();
        }
        self.current_file
            .clone()
            .unwrap_or_else(|| format!("#{}", self.finished.len()))
    }
    fn downloading_stage(&self) -> Stage {
        match self.mode {
            Mode::Audio => Stage::DownloadingAudio,
            Mode::Video => match self.finished.len() {
                0 => Stage::DownloadingVideo,
                1 => Stage::DownloadingAudio,
                _ => Stage::Downloading,
            },
        }
    }
    fn finish_current(&mut self, key: String) {
        if self.current_file.as_deref() != Some(key.as_str()) {
            if let Some(previous) = self.current_file.clone()
                && previous != key
                && !self.finished.contains(&previous)
            {
                self.finished.push(previous);
            }
            self.current_file = Some(key);
        }
    }
    fn emit(&self, stage: Stage, ratio: Option<f64>) -> ProgressUpdate {
        let mut update = ProgressUpdate::new(stage);
        update.ratio = ratio;
        self.fill_byte_totals(&mut update);
        update
    }
    fn last_ratio(&self) -> Option<f64> {
        Some(self.last_ratio).filter(|ratio| *ratio > 0.0)
    }
    pub(crate) fn observe(&mut self, line: &str) -> ProgressUpdate {
        let raw = parse_progress_line(line);
        match raw.stage {
            Some(Stage::Merging | Stage::ExtractingAudio) => {
                if let Some(current) = self.current_file.clone()
                    && !self.finished.contains(&current)
                {
                    self.finished.push(current);
                }
                self.last_ratio = self.last_ratio.max(0.9);
                return self.emit(raw.stage.unwrap_or(Stage::Merging), Some(self.last_ratio));
            }
            Some(Stage::FetchingInfo) if self.current_file.is_none() => {
                return self.emit(Stage::FetchingInfo, self.last_ratio());
            }
            _ => {}
        }
        if raw.is_destination {
            self.finish_current(self.segment_key(&raw));
            return self.emit(self.downloading_stage(), self.last_ratio());
        }
        if raw.ratio.is_none() && raw.downloaded_bytes.is_none() && raw.stage.is_none() {
            let stage = if self.current_file.is_some() {
                self.downloading_stage()
            } else {
                Stage::FetchingInfo
            };
            return self.emit(stage, self.last_ratio());
        }
        let key = self.segment_key(&raw);
        self.finish_current(key.clone());
        let entry = self.streams.entry(key.clone()).or_insert((0, None));
        if let Some(downloaded) = raw.downloaded_bytes {
            entry.0 = downloaded;
        } else if let (Some(ratio), Some(total)) = (raw.ratio, entry.1.or(raw.total_bytes)) {
            entry.0 = (ratio * total as f64).round() as u64;
        }
        if let Some(total) = raw.total_bytes {
            entry.1 = Some(total);
        }
        let current_finished = raw.finished || raw.ratio.is_some_and(|ratio| ratio >= 0.999);
        let already_finished = self.finished.contains(&key);
        if current_finished && !already_finished {
            self.finished.push(key.clone());
        }
        let completed_before = self
            .finished
            .iter()
            .filter(|name| name.as_str() != key.as_str())
            .count() as f64;
        let segment = raw.ratio.unwrap_or(0.0);
        let effective = if already_finished || current_finished {
            completed_before + 1.0
        } else {
            completed_before + segment
        };
        let mut overall = (effective / self.expected_segments() * 0.9).clamp(0.0, 0.9);
        if self.finished.len() as f64 >= self.expected_segments()
            && (already_finished || current_finished)
        {
            overall = overall.max(0.9);
        }
        overall = overall.max(self.last_ratio);
        if overall > self.last_ratio {
            self.last_ratio = overall;
        }
        let mut update = ProgressUpdate::new(self.downloading_stage());
        update.ratio = Some(overall);
        update.speed_bps = raw.speed_bps;
        update.eta_seconds = self.overall_eta(&raw, completed_before, segment);
        self.fill_byte_totals(&mut update);
        update
    }
    fn fill_byte_totals(&self, update: &mut ProgressUpdate) {
        if self.streams.is_empty() {
            return;
        }
        update.downloaded_bytes = Some(self.streams.values().map(|(done, _)| *done).sum());
        if self.streams.values().all(|(_, total)| total.is_some()) {
            update.total_bytes = Some(self.streams.values().filter_map(|(_, total)| *total).sum());
        }
    }
    fn overall_eta(
        &self,
        raw: &RawProgressLine,
        completed_before: f64,
        segment_ratio: f64,
    ) -> Option<f64> {
        let segments_after = (self.expected_segments() - completed_before - 1.0).max(0.0);
        if let (Some(speed), Some(total)) = (raw.speed_bps.filter(|s| *s > 0.0), raw.total_bytes) {
            let downloaded = raw
                .downloaded_bytes
                .unwrap_or((segment_ratio * total as f64) as u64);
            let remaining_now = total.saturating_sub(downloaded) as f64;
            let (sum, count) = self
                .streams
                .values()
                .filter_map(|(_, total)| *total)
                .map(|t| t as f64)
                .fold((0.0, 0usize), |(sum, count), total| {
                    (sum + total, count + 1)
                });
            let average = if count == 0 {
                total as f64
            } else {
                sum / count as f64
            };
            return Some(((remaining_now + average * segments_after) / speed).max(0.0));
        }
        raw.eta_seconds
            .map(|eta| eta * (1.0 + segments_after / (1.0 - segment_ratio).clamp(0.05, 1.0)))
    }
}
pub(crate) fn view<S: 'static>(
    state: &YoutubeState,
    close: fn(&mut S),
    edit: fn(&mut S) -> &mut TextEdit,
    on: impl Fn(&mut S, Msg) + Clone + 'static,
) -> Option<El> {
    if !state.open {
        return None;
    }
    let body = match state.phase {
        Phase::Setup => setup_body::<S>(state, edit, &on),
        Phase::Downloading => downloading_body(state),
        Phase::Done => note("Downloaded. The file is in your media bin and on the timeline."),
        Phase::Error => alert(
            state
                .error
                .clone()
                .unwrap_or_else(|| "The download could not be finished.".to_owned()),
            palette().danger,
        ),
    };
    ui::dialog(
        true,
        state.title(),
        520.0,
        body,
        Some(footer(state, close, &on)),
        close,
    )
}
fn setup_body<S: 'static>(
    state: &YoutubeState,
    edit: fn(&mut S) -> &mut TextEdit,
    on: &(impl Fn(&mut S, Msg) + Clone + 'static),
) -> El {
    let p = palette();
    let mut tiles = hrow(8.0)
        .key("youtube/mode")
        .role("radiogroup")
        .label("Download mode")
        .w_full();
    for mode in [Mode::Video, Mode::Audio] {
        let handler = on.clone();
        let tile = option_tile(
            format!("youtube/mode/{}", mode.slug()),
            mode.tile_title(),
            mode.tile_subtitle(),
            state.mode == mode,
            true,
            move |s| handler(s, Msg::SelectMode(mode)),
        );
        tiles = tiles.child(tile);
    }
    let mut body = vcol(10.0).w_full()
        .child(field("YouTube URL", text_field("youtube/url", "YouTube URL", "https://www.youtube.com/watch?v=…", &state.url, TextStyle::new(11.5, 450.0), edit)))
        .child(caption("Supports youtube.com/watch, youtu.be and youtube.com/shorts links. The download runs locally with yt-dlp; nothing is uploaded.", p.faint).wrap())
        .child(tiles);
    if let Some(error) = &state.error {
        body = body.child(alert(error.clone(), p.danger));
    }
    body
}
fn progress_block(state: &YoutubeState, bar_id: &'static str, fallback: El) -> El {
    if let Some(ratio) = state.progress {
        let mut block =
            vcol(6.0)
                .w_full()
                .child(progress_bar(bar_id, "YouTube download progress", ratio));
        let detail = state.detail_line();
        if !detail.is_empty() {
            block = block.child(faint_mono(detail));
        }
        block
    } else {
        fallback
    }
}
fn downloading_body(state: &YoutubeState) -> El {
    let p = palette();
    let fallback =
        note("yt-dlp is downloading at the best available quality. Long videos can take a while.");
    let status = hrow(8.0)
        .key("youtube/status")
        .child(dot(p.steel))
        .child(body(state.message.clone(), p.ink).trunc_grow());
    vcol(12.0)
        .w_full()
        .children([status, progress_block(state, "youtube/progress", fallback)])
        .child(note(
            "Keep the app open. Cancelling stops the download and removes the partial file.",
        ))
}
pub(crate) fn floating_view<S: 'static>(
    state: &YoutubeState,
    on: impl Fn(&mut S, Msg) + Clone + 'static,
) -> Option<El> {
    if !state.floating_visible() {
        return None;
    }
    let p = palette();
    let failures = state.phase == Phase::Error;
    let tone = if failures { p.danger } else { p.steel };
    let heading = if failures {
        "YouTube import failed".to_owned()
    } else {
        state.message.clone()
    };
    let header = hrow(7.0)
        .w_full()
        .child(rune::icon(&crate::icons::Youtube, 14.0).color(tone))
        .child(body(heading, p.ink).trunc_grow());
    let mut card = surface_col(10.0, p.overlay, tone.alpha(0.35), 12.0, 8.0)
        .key("youtube/floating")
        .role("status")
        .w(320.0)
        .shadow(8.0, 24.0, p.scrim)
        .motion(crate::theme::motion::OVERLAY)
        .label(if failures {
            "YouTube import failed"
        } else {
            "Importing from YouTube"
        })
        .transition(Transition::scale(0.97))
        .transition_motion(
            rune::Curve::tween(0.24, rune::Easing::EASE_OUT),
            rune::Curve::tween(0.14, rune::Easing::EASE_IN),
        )
        .child(header);
    if failures {
        let message = state
            .error
            .clone()
            .unwrap_or_else(|| "The download could not be finished.".to_owned());
        card = card.child(caption(message, p.muted).wrap());
    } else {
        card = card.child(progress_block(
            state,
            "youtube/floating-progress",
            caption("Starting yt-dlp…", p.faint).wrap(),
        ));
    }
    let plain = |id: &'static str, label: &'static str, variant: Variant, msg: Msg| {
        keyed_plain_button(id, label, variant, Size::Sm, &on, msg)
    };
    let actions = if failures {
        let dismiss = plain(
            "youtube/floating-dismiss",
            "Dismiss",
            Variant::Ghost,
            Msg::Dismiss,
        );
        let retry = keyed_button(
            "youtube/floating-retry",
            &crate::icons::Download,
            "Try again",
            Variant::Primary,
            Size::Sm,
            &on,
            Msg::Import,
        );
        footer_row(dismiss, retry)
    } else {
        let cancel = plain(
            "youtube/floating-cancel",
            "Cancel download",
            Variant::Danger,
            Msg::Cancel,
        );
        footer_row(cancel, rune::el())
    };
    Some(card.child(actions))
}
fn footer<S: 'static>(
    state: &YoutubeState,
    close: fn(&mut S),
    on: &(impl Fn(&mut S, Msg) + Clone + 'static),
) -> El {
    let icon = |id: &'static str, label: &'static str, msg: Msg| {
        keyed_button(
            id,
            &crate::icons::Download,
            label,
            Variant::Primary,
            Size::Sm,
            on,
            msg,
        )
    };
    let plain = |id: &'static str, label: &'static str, variant: Variant, msg: Msg| {
        keyed_plain_button(id, label, variant, Size::Sm, on, msg)
    };
    match state.phase {
        Phase::Setup => {
            let import = icon("youtube/import", "Import", Msg::Import);
            footer_row(
                ui::button("Cancel", Variant::Ghost, Size::Sm, close),
                import,
            )
        }
        Phase::Downloading => {
            let cancel = plain(
                "youtube/cancel",
                "Cancel download",
                Variant::Danger,
                Msg::Cancel,
            );
            footer_row(cancel, rune::el())
        }
        Phase::Done => footer_row(
            rune::el(),
            ui::button_with_icon(
                &crate::icons::Check,
                "Close",
                Variant::Primary,
                Size::Sm,
                close,
            ),
        ),
        Phase::Error => {
            let retry = icon("youtube/retry", "Try again", Msg::Import);
            footer_row(ui::button("Close", Variant::Ghost, Size::Sm, close), retry)
        }
    }
}
