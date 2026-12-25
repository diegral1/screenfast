use super::common::{
    alert, clock, dot, eta, faint, faint_mono, footer_row, keyed, keyed_button, keyed_plain_button,
    meta_row, note, progress_body, section, stat, status_card, success_body,
};
use crate::theme::palette;
use crate::ui::{self, Size, Variant, caption, hrow, vcol};
use ezdit_ml::{HexError, HexStatus};
use rune::El;
pub(crate) const LANGUAGES: &[(&str, &str)] = &[
    ("auto", "Auto detect"),
    ("en", "English"),
    ("es", "Spanish"),
    ("fr", "French"),
    ("de", "German"),
    ("pt", "Portuguese"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("zh", "Chinese"),
    ("ko", "Korean"),
];
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AudioSummary {
    pub(crate) clips: usize,
    pub(crate) duration: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Phase {
    #[default]
    Setup,
    Working,
    Done,
    Error,
}
pub(crate) type HexProbe = std::result::Result<HexStatus, HexError>;
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Result {
    pub(crate) count: usize,
    pub(crate) words: usize,
    pub(crate) duration: f64,
    pub(crate) language: String,
    pub(crate) warnings: Vec<String>,
}
#[derive(Default)]
pub(crate) struct CaptionsState {
    pub(crate) open: bool,
    pub(crate) phase: Phase,
    pub(crate) language: usize,
    pub(crate) language_open: bool,
    pub(crate) advanced_open: bool,
    pub(crate) status: Option<HexProbe>,
    pub(crate) error: Option<String>,
    pub(crate) summary: Option<AudioSummary>,
    pub(crate) existing: usize,
    pub(crate) progress: f64,
    pub(crate) message: String,
    pub(crate) result: Option<Result>,
}
impl CaptionsState {
    pub(crate) fn new(
        summary: Option<AudioSummary>,
        existing: usize,
        status: Option<HexProbe>,
    ) -> Self {
        Self {
            summary,
            existing,
            status,
            message: "Mixing timeline audio".to_owned(),
            ..Self::default()
        }
    }
    pub(crate) fn open(&mut self) {
        self.open = true;
        self.status = None;
        self.reset();
    }
    pub(crate) fn reset(&mut self) {
        self.phase = Phase::Setup;
        self.error = None;
        self.progress = 0.0;
        self.message = "Mixing timeline audio".to_owned();
        self.result = None;
        self.language_open = false;
        self.advanced_open = false;
    }
    pub(crate) fn ready(&self) -> bool {
        matches!(&self.status, Some(Ok(status)) if status.can_transcribe())
    }
    pub(crate) fn language_code(&self) -> &'static str {
        LANGUAGES
            .get(self.language)
            .map_or("auto", |language| language.0)
    }
    pub(crate) fn language_label(&self) -> &'static str {
        LANGUAGES
            .get(self.language)
            .map_or("Auto detect", |language| language.1)
    }
    pub(crate) fn working(&mut self) {
        self.phase = Phase::Working;
        self.progress = 0.0;
        self.message = "Mixing timeline audio".to_owned();
        self.error = None;
        self.result = None;
    }
    pub(crate) fn tick(&mut self, ratio: f64, message: impl Into<String>) {
        self.progress = ratio.clamp(0.0, 1.0);
        let message = message.into();
        if !message.is_empty() {
            self.message = message;
        }
    }
    pub(crate) fn complete(&mut self, result: Result) {
        self.phase = Phase::Done;
        self.progress = 1.0;
        self.result = Some(result);
    }
    pub(crate) fn fail(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
        self.phase = Phase::Error;
    }
    pub(crate) fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::ToggleAdvanced => self.advanced_open = !self.advanced_open,
            Msg::ToggleLanguage => self.language_open = !self.language_open,
            Msg::CloseLanguage => self.language_open = false,
            Msg::SelectLanguage(index) => {
                if index < LANGUAGES.len() {
                    self.language = index;
                }
                self.language_open = false;
            }
            Msg::GenerateAgain | Msg::Cancel => self.reset(),
            Msg::Refresh | Msg::StartHex => self.status = None,
            Msg::OpenHexDownload => {}
            Msg::Generate | Msg::Retry => self.working(),
        }
    }
    fn title(&self) -> &'static str {
        match self.phase {
            Phase::Setup => "Generate captions",
            Phase::Working => "Generating captions",
            Phase::Done => "Captions ready",
            Phase::Error => "Captions could not be generated",
        }
    }
    fn description(&self) -> Option<&'static str> {
        match self.phase {
            Phase::Setup => Some(
                "ScreenFast uses Hex for local, GPU-accelerated transcription on this device and lays word-level captions onto the track. Nothing is uploaded.",
            ),
            Phase::Working => Some("Mixing the audible clips, then asking Hex to transcribe them."),
            Phase::Done | Phase::Error => None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Msg {
    ToggleLanguage,
    CloseLanguage,
    ToggleAdvanced,
    SelectLanguage(usize),
    Refresh,
    StartHex,
    OpenHexDownload,
    Generate,
    Cancel,
    GenerateAgain,
    Retry,
}
fn generate_label(state: &CaptionsState) -> &'static str {
    if state.existing > 0 {
        "Replace captions"
    } else {
        "Generate captions"
    }
}
pub(crate) fn view<S: 'static>(
    state: &CaptionsState,
    close: fn(&mut S),
    close_language: fn(&mut S),
    on: impl Fn(&mut S, Msg) + Clone + 'static,
) -> Option<El> {
    if !state.open {
        return None;
    }
    let p = palette();
    let body = match state.phase {
        Phase::Setup => setup_body(state, close_language, &on),
        Phase::Working => working_body(state),
        Phase::Done => done_body(state),
        Phase::Error => error_body(state, &on),
    };
    let mut content = vcol(10.0).w_full();
    if let Some(description) = state.description() {
        content = content.child(caption(description, p.faint).wrap());
    }
    content = content.child(body);
    ui::dialog(
        true,
        state.title(),
        540.0,
        content,
        Some(footer(state, close, &on)),
        close,
    )
}
fn summary_card(state: &CaptionsState) -> El {
    let (title, detail) = match state.summary {
        Some(summary) => (
            format!("{} audible clip{} · {}", summary.clips, if summary.clips == 1 { "" } else { "s" }, clock(summary.duration)),
            "The full timeline is mixed to 16 kHz mono before transcription.".to_owned(),
        ),
        None => (
            "No audible audio on the timeline".to_owned(),
            "Import a recording with a microphone or system audio, add a voiceover, or unmute the audio track.".to_owned(),
        ),
    };
    let badge = if state.existing > 0 {
        format!("{} existing", state.existing)
    } else {
        String::new()
    };
    status_card(
        "captions/summary",
        "Audio summary",
        &crate::icons::Music,
        badge,
        palette().warning,
        title,
        detail,
    )
}
fn hex_status_card(state: &CaptionsState) -> El {
    let p = palette();
    let (badge, tone, title, detail) = match &state.status {
        None => ("Checking", p.faint, "Hex".to_owned(), "Looking for the Hex app on PATH…".to_owned()),
        Some(Err(HexError::NotFound)) => (
            "Not found",
            p.danger,
            "ScreenFast transcribes with Hex".to_owned(),
            "ScreenFast uses Hex for local, GPU-accelerated transcription, and Hex isn't installed yet. Download Hex, open it once to install a speech model, then press Check again.".to_owned(),
        ),
        Some(Err(error)) => ("Unavailable", p.warning, "Hex".to_owned(), error.to_string()),
        Some(Ok(status)) => {
            let badge = match (status.running, status.can_transcribe()) {
                (true, true) => "Connected",
                (true, false) => "Model missing",
                (false, _) => "Stopped",
            };
            let tone = match (status.can_transcribe(), status.running) {
                (false, _) => p.warning,
                (true, true) => p.success,
                (true, false) => p.info,
            };
            (badge, tone, status.summary(), status.detail())
        }
    };
    status_card(
        "hex/status",
        "Hex status",
        &crate::icons::Sparkles,
        badge,
        tone,
        title,
        detail,
    )
}
fn hex_needs_action(state: &CaptionsState) -> bool {
    match &state.status {
        Some(Ok(status)) => !status.running || !status.can_transcribe(),
        _ => true,
    }
}
fn hex_actions<S: 'static>(
    state: &CaptionsState,
    on: &(impl Fn(&mut S, Msg) + Clone + 'static),
) -> El {
    let icon =
        |id: &'static str, glyph: &'static rune::text::Icon, label: &'static str, msg: Msg| {
            keyed_button(id, glyph, label, Variant::Primary, Size::Sm, on, msg)
        };
    let mut actions = hrow(8.0).w_full();
    match &state.status {
        Some(Err(HexError::NotFound)) => {
            actions = actions.child(icon(
                "captions/hex-download",
                &crate::icons::Download,
                "Download Hex",
                Msg::OpenHexDownload,
            ))
        }
        Some(Ok(status)) if !status.running || !status.can_transcribe() => {
            actions = actions.child(icon(
                "captions/hex-start",
                &crate::icons::Play,
                "Open Hex",
                Msg::StartHex,
            ))
        }
        _ => {}
    }
    actions.child(keyed_plain_button(
        "captions/hex-refresh",
        "Check again",
        Variant::Ghost,
        Size::Sm,
        on,
        Msg::Refresh,
    ))
}
fn setup_body<S: 'static>(
    state: &CaptionsState,
    close_language: fn(&mut S),
    on: &(impl Fn(&mut S, Msg) + Clone + 'static),
) -> El {
    let p = palette();
    let mut body = vcol(10.0).w_full().child(summary_card(state));
    if state.summary.is_none() {
        return body.child(alert("There is nothing to transcribe yet. A screen-only capture with no microphone has no audio; record again with the mic on, or import a voiceover.", p.warning));
    }
    body = body.child(hex_status_card(state));
    if hex_needs_action(state) {
        body = body.child(hex_actions(state, on));
    }
    let options: Vec<&'static str> = LANGUAGES.iter().map(|language| language.1).collect();
    let (toggle, select, advanced) = (on.clone(), on.clone(), on.clone());
    let language = ui::select_owned(
        "captions/language",
        state.language_label(),
        &options,
        state.language_open,
        move |s| toggle(s, Msg::ToggleLanguage),
        move |s, index| select(s, Msg::SelectLanguage(index)),
        close_language,
    );
    body = body.child(ui::section_header(
        "captions/advanced",
        "Advanced",
        state.advanced_open,
        move |s| advanced(s, Msg::ToggleAdvanced),
    ));
    if state.advanced_open {
        let hint = caption(
            "Auto detect works for most takes. Choose a language if the result mixes them.",
            p.faint,
        )
        .wrap();
        body = body.child(
            vcol(4.0)
                .w_full()
                .children([section("Spoken language"), language])
                .child(hint),
        );
    }
    if state.existing > 0 {
        body = body.child(note(format!("Generating replaces the {} existing caption{} on this project. You can undo it afterwards.", state.existing, if state.existing == 1 { "" } else { "s" })));
    }
    body
}
fn working_body(state: &CaptionsState) -> El {
    let trailing = meta_row(
        faint(eta(None)),
        faint_mono(format!("{}%", (state.progress * 100.0).round() as u32)),
    );
    progress_body(
        state.message.clone(),
        "captions/progress",
        "Caption generation progress",
        state.progress,
        trailing,
        "Hex runs the selected speech model on this device. The audio is removed when the transcription finishes.",
    )
}
fn done_body(state: &CaptionsState) -> El {
    let Some(result) = &state.result else {
        return alert(
            "The transcription finished without a result.",
            palette().warning,
        );
    };
    let stats = vec![
        stat("Language", result.language.clone()),
        stat("Audio", clock(result.duration)),
        stat("Words", result.words.to_string()),
    ];
    let title = format!(
        "{} caption{} on the timeline",
        result.count,
        if result.count == 1 { "" } else { "s" }
    );
    let subtitle = "Word timings are preserved. Double-click a caption block to edit the words, or change style in the inspector.";
    success_body(title, subtitle, stats, &result.warnings, "")
}
fn error_body<S: 'static>(
    state: &CaptionsState,
    on: &(impl Fn(&mut S, Msg) + Clone + 'static),
) -> El {
    let p = palette();
    let message = state
        .error
        .clone()
        .unwrap_or_else(|| "The captions could not be generated.".to_owned());
    let mut body = vcol(10.0).w_full().child(alert(message, p.danger));
    if state.status.is_some() {
        body = body.child(hex_status_card(state));
        if hex_needs_action(state) {
            body = body.child(hex_actions(state, on));
        }
    }
    body.child(note("Hex 3.7 or later must be installed with a transcription model. Open Hex once to finish setup, then try again."))
}
fn footer<S: 'static>(
    state: &CaptionsState,
    close: fn(&mut S),
    on: &(impl Fn(&mut S, Msg) + Clone + 'static),
) -> El {
    let p = palette();
    let icon =
        |id: &'static str, glyph: &'static rune::text::Icon, label: &'static str, msg: Msg| {
            keyed_button(id, glyph, label, Variant::Primary, Size::Sm, on, msg)
        };
    let plain = |id: &'static str, label: &'static str, variant: Variant, msg: Msg| {
        keyed_plain_button(id, label, variant, Size::Sm, on, msg)
    };
    match state.phase {
        Phase::Setup => {
            let cancel = ui::button(
                if state.summary.is_some() {
                    "Cancel"
                } else {
                    "Close"
                },
                Variant::Ghost,
                Size::Sm,
                close,
            );
            let right = if state.summary.is_some() && state.ready() {
                icon(
                    "captions/generate",
                    &crate::icons::Sparkles,
                    generate_label(state),
                    Msg::Generate,
                )
            } else {
                rune::el()
            };
            footer_row(cancel, right)
        }
        Phase::Working => footer_row(
            hrow(8.0)
                .child(dot(p.steel))
                .child(caption("Running on this device · keep the app open", p.faint).truncate()),
            plain(
                "captions/cancel",
                "Cancel transcription",
                Variant::Danger,
                Msg::Cancel,
            ),
        ),
        Phase::Done => footer_row(
            plain(
                "captions/again",
                "Generate again",
                Variant::Ghost,
                Msg::GenerateAgain,
            ),
            hrow(8.0)
                .child(ui::button("Done", Variant::Ghost, Size::Sm, close))
                .child(keyed(
                    "captions/review",
                    ui::button_with_icon(
                        &crate::icons::Check,
                        "Review captions",
                        Variant::Primary,
                        Size::Sm,
                        close,
                    ),
                )),
        ),
        Phase::Error => footer_row(
            ui::button("Close", Variant::Ghost, Size::Sm, close),
            icon(
                "captions/retry",
                &crate::icons::Sparkles,
                "Try again",
                Msg::Retry,
            ),
        ),
    }
}
