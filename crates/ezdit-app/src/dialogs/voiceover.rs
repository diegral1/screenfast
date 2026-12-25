use super::common;
use crate::theme::palette;
use crate::ui::{self, ElExt, Size, Variant, body, caption, hrow, mono, surface_box, vcol};
use rune::{El, edit::TextEdit};
const BAR_COUNT: usize = 36;
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Take {
    pub(crate) duration: f64,
    pub(crate) bytes: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Phase {
    #[default]
    Ready,
    Recording,
    Review,
}
#[derive(Default)]
pub(crate) struct VoiceoverState {
    pub(crate) open: bool,
    pub(crate) phase: Phase,
    pub(crate) elapsed: f64,
    pub(crate) error: Option<String>,
    pub(crate) take: Option<Take>,
    pub(crate) name: TextEdit,
}
impl VoiceoverState {
    pub(crate) fn new() -> Self {
        Self {
            name: TextEdit::new("Voiceover"),
            ..Self::default()
        }
    }
    pub(crate) fn open(&mut self) {
        self.open = true;
        self.reset();
    }
    pub(crate) fn reset(&mut self) {
        self.phase = Phase::Ready;
        self.elapsed = 0.0;
        self.error = None;
        self.take = None;
        self.name = TextEdit::new("Voiceover");
    }
    pub(crate) fn recording(&mut self) {
        self.phase = Phase::Recording;
        self.elapsed = 0.0;
        self.error = None;
        self.take = None;
    }
    pub(crate) fn stop(&mut self) {
        if self.phase != Phase::Recording {
            return;
        }
        let duration = self.elapsed.max(0.1);
        self.take = Some(Take {
            duration,
            bytes: (duration * 24_000.0 * 2.0) as u64,
        });
        self.phase = Phase::Review;
    }
    pub(crate) fn mic_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
        self.phase = Phase::Ready;
        self.elapsed = 0.0;
        self.take = None;
    }
    pub(crate) fn tick(&mut self, elapsed: f64) {
        if self.phase == Phase::Recording {
            self.elapsed = elapsed.max(0.0);
        }
    }
    pub(crate) fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Start => self.recording(),
            Msg::Stop => self.stop(),
            Msg::Retake => self.reset(),
            Msg::Confirm => {}
        }
    }
    pub(crate) fn take_name(&self) -> String {
        let name = self.name.text.trim();
        if name.is_empty() {
            "Voiceover".to_owned()
        } else {
            name.to_owned()
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Msg {
    Start,
    Stop,
    Retake,
    Confirm,
}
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
pub(crate) fn view<S: 'static>(
    state: &VoiceoverState,
    close: fn(&mut S),
    edit: fn(&mut S) -> &mut TextEdit,
    on: impl Fn(&mut S, Msg) + Clone + 'static,
) -> Option<El> {
    if !state.open {
        return None;
    }
    let p = palette();
    let mut body = vcol(12.0).w_full().child(meter_panel(state));
    if state.phase == Phase::Review {
        if let Some(take) = state.take {
            body = body.child(common::stat_row(vec![
                common::stat("Length", common::clock_precise(take.duration)),
                common::stat("Size", common::bytes(take.bytes)),
                common::stat("Format", "Opus · 24 kHz"),
            ]));
        }
        let name_field = common::text_field(
            "voiceover/name",
            "Take name",
            "Voiceover",
            &state.name,
            rune::tok::TextStyle::new(11.5, 450.0),
            edit,
        );
        body = body.child(common::field("Take name", name_field));
    }
    if let Some(error) = &state.error {
        body = body.child(common::alert(error.clone(), p.danger));
    } else if state.phase != Phase::Review {
        body = body.child(common::note("Uses your default microphone. The timer is measured locally; the file stays on this device until you export."));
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
    let fill = [p.steel.alpha(0.28), p.steel][(state.phase == Phase::Recording) as usize];
    let bars = (0..BAR_COUNT).fold(hrow(3.0).h(48.0), |bars, index| {
        bars.child(
            rune::el()
                .w(3.0)
                .h(bar_height(index, state.phase, state.elapsed))
                .radius(2.0)
                .fill(fill),
        )
    });
    let status = match state.phase {
        Phase::Ready => hrow(6.0).child(body("Ready when you are", p.muted)),
        Phase::Recording => hrow(6.0)
            .children([common::dot(p.danger), caption("REC", p.danger_ink)])
            .child(common::faint_mono(common::clock_precise(state.elapsed))),
        Phase::Review => {
            let duration = common::clock_precise(state.take.map_or(0.0, |take| take.duration));
            hrow(0.0)
                .w_full()
                .justify_between()
                .children([body("Take ready", p.ink), mono(duration, p.muted)])
        }
    };
    surface_box(8.0, p.surface, p.line)
        .key("voiceover/meter")
        .w_full()
        .padding(16.0)
        .centered()
        .child(vcol(12.0).items_center().child(bars).child(status))
}
fn footer<S: 'static>(
    state: &VoiceoverState,
    close: fn(&mut S),
    on: &(impl Fn(&mut S, Msg) + Clone + 'static),
) -> El {
    let p = palette();
    let icon =
        |id: &'static str,
         glyph: &'static rune::text::Icon,
         label: &'static str,
         variant: Variant,
         msg: Msg| { common::keyed_button(id, glyph, label, variant, Size::Sm, on, msg) };
    match state.phase {
        Phase::Ready => common::footer_row(
            ui::button("Cancel", Variant::Ghost, Size::Sm, close),
            icon(
                "voiceover/start",
                &crate::icons::Mic,
                "Start recording",
                Variant::Primary,
                Msg::Start,
            ),
        ),
        Phase::Recording => common::footer_row(
            hrow(6.0)
                .child(common::dot(p.danger))
                .child(caption("Recording", p.muted)),
            icon(
                "voiceover/stop",
                &crate::icons::Close,
                "Stop recording",
                Variant::Danger,
                Msg::Stop,
            ),
        ),
        Phase::Review => common::footer_row(
            icon(
                "voiceover/retake",
                &crate::icons::Undo,
                "Retake",
                Variant::Ghost,
                Msg::Retake,
            ),
            hrow(8.0)
                .child(ui::button("Cancel", Variant::Ghost, Size::Sm, close))
                .child(common::keyed_plain_button(
                    "voiceover/use",
                    "Use voiceover",
                    Variant::Primary,
                    Size::Sm,
                    on,
                    Msg::Confirm,
                )),
        ),
    }
}
