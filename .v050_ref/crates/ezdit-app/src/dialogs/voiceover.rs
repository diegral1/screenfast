//! Voiceover recording: ready, recording and review states.
//!
//! The app owns capture: it opens the microphone on [`Msg::Start`], feeds elapsed seconds, and
//! converts the captured take on [`Msg::Confirm`]. This module owns the visual meter, timer and
//! take naming, and keeps the phases explicit so the card cannot be dismissed mid-recording.

use rune::edit::TextEdit;
use rune::tok::TextStyle;
use rune::{El, col, el, row, text};

use crate::theme::palette;
use crate::ui::{self, Size, Variant};

use super::common;
use super::common::keyed;

/// Number of meter bars.
const BAR_COUNT: usize = 36;

/// A captured take, before it becomes a media asset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Take {
    /// Recorded duration in seconds.
    pub duration: f64,
    /// Encoded size in bytes.
    pub bytes: u64,
}

/// Which state the card is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Phase {
    /// Waiting for the user to start.
    #[default]
    Ready,
    /// The microphone is live.
    Recording,
    /// A take is ready to name and keep.
    Review,
}

/// Everything the voiceover card reads.
pub struct VoiceoverState {
    /// Whether the card is mounted.
    pub open: bool,
    /// Current phase.
    pub phase: Phase,
    /// Seconds recorded so far.
    pub elapsed: f64,
    /// Microphone or capture error.
    pub error: Option<String>,
    /// The captured take in review.
    pub take: Option<Take>,
    /// Editable take name.
    pub name: TextEdit,
}

impl VoiceoverState {
    /// A fresh card.
    pub fn new() -> Self {
        Self {
            open: false,
            phase: Phase::Ready,
            elapsed: 0.0,
            error: None,
            take: None,
            name: TextEdit::new("Voiceover"),
        }
    }

    /// Opens the card on the ready state.
    pub fn open(&mut self) {
        self.open = true;
        self.reset();
    }

    /// Discards the take and returns to ready.
    pub fn reset(&mut self) {
        self.phase = Phase::Ready;
        self.elapsed = 0.0;
        self.error = None;
        self.take = None;
        self.name = TextEdit::new("Voiceover");
    }

    /// Enters recording after the microphone opened.
    pub fn recording(&mut self) {
        self.phase = Phase::Recording;
        self.elapsed = 0.0;
        self.error = None;
        self.take = None;
    }

    /// Stops the timer and holds the take for review.
    pub fn stop(&mut self) {
        if self.phase != Phase::Recording {
            return;
        }
        let duration = self.elapsed.max(0.1);
        // 24 kHz mono Opus is ~3 KB/s; the exact size arrives with the capture.
        let bytes = (duration * 24_000.0 * 2.0) as u64;
        self.take = Some(Take { duration, bytes });
        self.phase = Phase::Review;
    }

    /// Shows a capture failure and returns to ready.
    pub fn mic_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
        self.phase = Phase::Ready;
        self.elapsed = 0.0;
        self.take = None;
    }

    /// Advances the visible timer during capture.
    pub fn tick(&mut self, elapsed: f64) {
        if self.phase == Phase::Recording {
            self.elapsed = elapsed.max(0.0);
        }
    }

    /// Applies local UI messages. The app handles [`Msg::Start`] (open the mic) and
    /// [`Msg::Confirm`] (insert the take as one undo entry).
    pub fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Start => self.recording(),
            Msg::Stop => self.stop(),
            Msg::Retake => self.reset(),
            Msg::Confirm => {}
        }
    }

    /// The take name, trimmed and defaulted.
    pub fn take_name(&self) -> String {
        let name = self.name.text.trim();
        if name.is_empty() {
            String::from("Voiceover")
        } else {
            name.to_string()
        }
    }
}

impl Default for VoiceoverState {
    fn default() -> Self {
        Self::new()
    }
}

/// User intent from the voiceover card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Open the microphone and start recording.
    Start,
    /// Stop recording and review the take.
    Stop,
    /// Throw the take away and record again.
    Retake,
    /// Add the take to the media bin.
    Confirm,
}

/// Bar height for index `index` at `elapsed` seconds. Deterministic, so the headless test tree is
/// stable; the recording variation is a pure function of the clock.
fn bar_height(index: usize, phase: Phase, elapsed: f64) -> f32 {
    let wave = (index as f32 * 0.65).sin().abs() * 0.65 + (index as f32 * 0.21).sin().abs();
    let base = 10.0 + wave.min(1.4) * 26.0;
    match phase {
        Phase::Recording => {
            let ripple = (index as f32 * 0.7 + elapsed as f32 * 6.0).sin() * 0.18 + 0.82;
            (base * ripple).clamp(6.0, 38.0)
        }
        Phase::Ready => base * 0.55,
        Phase::Review => base * 0.42,
    }
}

/// Renders the card. `None` while closed. `edit` resolves the editable take name.
pub fn view<S: 'static>(
    state: &VoiceoverState,
    close: fn(&mut S),
    edit: fn(&mut S) -> &mut TextEdit,
    on: impl Fn(&mut S, Msg) + Clone + 'static,
) -> Option<El> {
    if !state.open {
        return None;
    }
    let p = palette();
    let mut body = col().w_full().gap(12.0).child(meter_panel(state));

    if state.phase == Phase::Review {
        if let Some(take) = state.take {
            body = body.child(common::stat_row(vec![
                common::stat("Length", common::clock_precise(take.duration)),
                common::stat("Size", common::bytes(take.bytes)),
                common::stat("Format", "Opus · 24 kHz"),
            ]));
        }
        body = body.child(common::field(
            "Take name",
            el().h(30.0)
                .px(8.0)
                .radius(6.0)
                .fill(p.field)
                .border(1.0, p.line)
                .items_center()
                .child(
                    rune::text_input(&state.name, TextStyle::new(11.5, 450.0))
                        .key("voiceover/name")
                        .label("Take name")
                        .grow(1.0)
                        .single_line()
                        .placeholder("Voiceover", p.ghost)
                        .on_edit(edit),
                ),
        ));
    }

    if let Some(error) = &state.error {
        body = body.child(common::alert(error.clone(), p.danger));
    } else if state.phase != Phase::Review {
        body = body.child(common::note(
            "Uses your default microphone. The timer is measured locally; the file stays on this \
             device until you export.",
        ));
    }

    ui::dialog(
        true,
        "Record voiceover",
        500.0,
        body,
        Some(footer(state, close, &on)),
        close,
    )
}

fn meter_panel(state: &VoiceoverState) -> El {
    let p = palette();
    let mut bars = row().h(48.0).items_center().gap(3.0);
    for index in 0..BAR_COUNT {
        let height = bar_height(index, state.phase, state.elapsed);
        bars = bars.child(el().w(3.0).h(height).radius(2.0).fill(
            if state.phase == Phase::Recording {
                p.steel
            } else {
                p.steel.alpha(0.28)
            },
        ));
    }

    let status = match state.phase {
        Phase::Ready => row().items_center().gap(6.0).child(
            text("Ready when you are")
                .font(TextStyle::new(11.5, 500.0))
                .color(p.muted),
        ),
        Phase::Recording => row()
            .items_center()
            .gap(6.0)
            .child(common::dot(p.danger))
            .child(
                text("REC")
                    .font(TextStyle::new(11.0, 620.0))
                    .color(p.danger_ink),
            )
            .child(
                text(common::clock_precise(state.elapsed))
                    .font(TextStyle::new(12.0, 480.0).mono())
                    .color(p.ink),
            ),
        Phase::Review => row()
            .items_center()
            .justify_between()
            .child(
                text("Take ready")
                    .font(TextStyle::new(11.5, 520.0))
                    .color(p.ink),
            )
            .child(
                text(common::clock_precise(
                    state.take.map_or(0.0, |take| take.duration),
                ))
                .font(TextStyle::new(11.0, 460.0).mono())
                .color(p.muted),
            ),
    };

    el().key("voiceover/meter")
        .w_full()
        .padding(16.0)
        .radius(8.0)
        .fill(p.surface)
        .border(1.0, p.line)
        .items_center()
        .justify_center()
        .child(col().items_center().gap(12.0).child(bars).child(status))
}

fn footer<S: 'static>(
    state: &VoiceoverState,
    close: fn(&mut S),
    on: &(impl Fn(&mut S, Msg) + Clone + 'static),
) -> El {
    let p = palette();
    let start = on.clone();
    let stop = on.clone();
    let retake = on.clone();
    let confirm = on.clone();
    match state.phase {
        Phase::Ready => row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(ui::button("Cancel", Variant::Ghost, Size::Sm, move |s| {
                close(s)
            }))
            .child(el().grow(1.0))
            .child(keyed(
                "voiceover/start",
                ui::button_with_icon(
                    &crate::icons::Mic,
                    "Start recording",
                    Variant::Primary,
                    Size::Sm,
                    move |s| start(s, Msg::Start),
                ),
            )),
        Phase::Recording => row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(common::dot(p.danger))
            .child(
                text("Recording")
                    .font(TextStyle::new(11.0, 500.0))
                    .color(p.muted),
            )
            .child(el().grow(1.0))
            .child(keyed(
                "voiceover/stop",
                ui::button_with_icon(
                    &crate::icons::Close,
                    "Stop recording",
                    Variant::Danger,
                    Size::Sm,
                    move |s| stop(s, Msg::Stop),
                ),
            )),
        Phase::Review => row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(keyed(
                "voiceover/retake",
                ui::button_with_icon(
                    &crate::icons::Undo,
                    "Retake",
                    Variant::Ghost,
                    Size::Sm,
                    move |s| retake(s, Msg::Retake),
                ),
            ))
            .child(el().grow(1.0))
            .child(ui::button("Cancel", Variant::Ghost, Size::Sm, move |s| {
                close(s)
            }))
            .child(keyed(
                "voiceover/use",
                ui::button("Use voiceover", Variant::Primary, Size::Sm, move |s| {
                    confirm(s, Msg::Confirm)
                }),
            )),
    }
}

#[cfg(test)]
mod tests {
    use rune::{Cx, Env, Runtime, el};

    use super::*;

    struct Harness {
        voiceover: VoiceoverState,
        confirmed: bool,
    }

    fn close(state: &mut Harness) {
        state.voiceover.open = false;
    }

    fn edit(state: &mut Harness) -> &mut TextEdit {
        &mut state.voiceover.name
    }

    fn view(state: &Harness, _cx: &mut Cx<Harness>) -> El {
        let mut root = el().w_full().h_full().fill(palette().canvas);
        if let Some(dialog) = super::view(&state.voiceover, close, edit, |s, msg| {
            s.voiceover.apply(msg);
            if msg == Msg::Confirm {
                s.confirmed = true;
            }
        }) {
            root = root.child(dialog);
        }
        root
    }

    fn runtime() -> Runtime<Harness> {
        let mut voiceover = VoiceoverState::new();
        voiceover.open();
        let mut rt = Runtime::new(
            Harness {
                voiceover,
                confirmed: false,
            },
            view,
            (860.0, 640.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt
    }

    fn tap(rt: &mut Runtime<Harness>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is laid out"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.2);
    }

    #[test]
    fn recording_flow_names_the_take() {
        let mut rt = runtime();
        assert!(rt.find("dialog/Record voiceover").is_some());
        assert!(rt.find("voiceover/start").is_some());

        tap(&mut rt, "voiceover/start");
        assert_eq!(rt.state.voiceover.phase, Phase::Recording);
        assert!(rt.find("voiceover/stop").is_some());

        rt.update(|s, _| s.voiceover.tick(2.4));
        rt.frame(0.3);
        tap(&mut rt, "voiceover/stop");
        assert_eq!(rt.state.voiceover.phase, Phase::Review);
        assert!(rt.find("voiceover/name").is_some());
        assert!(rt.find("voiceover/use").is_some());
        assert!(rt.find("voiceover/retake").is_some());
        let take = rt.state.voiceover.take.expect("a take");
        assert!((take.duration - 2.4).abs() < 0.001);
    }

    #[test]
    fn retake_discards_and_returns_to_ready() {
        let mut rt = runtime();
        tap(&mut rt, "voiceover/start");
        rt.update(|s, _| s.voiceover.tick(1.0));
        rt.frame(0.2);
        tap(&mut rt, "voiceover/stop");
        tap(&mut rt, "voiceover/retake");
        assert_eq!(rt.state.voiceover.phase, Phase::Ready);
        assert!(rt.state.voiceover.take.is_none());
    }

    #[test]
    fn confirm_reports_the_trimmed_name() {
        let mut rt = runtime();
        tap(&mut rt, "voiceover/start");
        rt.update(|s, _| s.voiceover.tick(1.0));
        rt.frame(0.2);
        tap(&mut rt, "voiceover/stop");
        rt.update(|s, _| s.voiceover.name = TextEdit::new("  Intro  "));
        rt.frame(0.3);
        assert_eq!(rt.state.voiceover.take_name(), "Intro");
        tap(&mut rt, "voiceover/use");
        assert!(rt.state.confirmed);
    }

    #[test]
    fn mic_error_keeps_the_card_open() {
        let mut rt = runtime();
        rt.update(|s, _| {
            s.voiceover
                .mic_error("No microphone was found. Connect one and try again.");
        });
        rt.frame(0.2);
        assert!(rt.find("dialog/Record voiceover").is_some());
        assert_eq!(rt.state.voiceover.phase, Phase::Ready);
        assert!(rt.state.voiceover.error.is_some());
    }
}
