use crate::recorder::state::{Msg, Recorder};
use crate::theme::palette;
use crate::ui::{self, ElExt, Size, Variant, caption, hrow, mono, title, v_divider};
use ezdit_capture::RecorderPhase;
use rune::tok::TextStyle;
use rune::{Color, Curve, Easing, El, Spring, Transition, col, el, text};
pub(crate) fn numeral(countdown: u32) -> (String, &'static str) {
    if countdown == 0 {
        ("GO".to_owned(), "Recording starts now")
    } else {
        (countdown.to_string(), "Get ready to record")
    }
}
pub(crate) fn overlay_view<S: 'static>(
    phase: RecorderPhase,
    countdown: u32,
    on_cancel: impl Fn(&mut S) + 'static,
) -> El {
    if phase != RecorderPhase::Countdown {
        return el().key("recorder/countdown-idle").w_full().h_full();
    }
    let p = palette();
    let (number, label) = numeral(countdown);
    let ring = el()
        .absolute(0.0, 0.0)
        .size(144.0, 144.0)
        .surface(72.0, Color::default(), p.steel.alpha(0.35))
        .motion(Spring::new(0.6, 0.35));
    let inner = el()
        .absolute(20.0, 20.0)
        .size(104.0, 104.0)
        .centered()
        .surface(52.0, p.panel_raised, p.line_strong);
    let card = col()
        .key(format!("recorder/countdown/{number}"))
        .role("dialog")
        .label("Recording countdown")
        .items_center()
        .gap(18.0)
        .transition(Transition::scale(0.86))
        .transition_motion(
            Curve::tween(0.26, Easing::EASE_OUT),
            Curve::tween(0.14, Easing::EASE_IN),
        )
        .child(
            el().size(144.0, 144.0).child(ring).child(inner).child(
                el().absolute(0.0, 0.0)
                    .size(144.0, 144.0)
                    .items_center()
                    .justify_center()
                    .child(
                        text(number)
                            .font(TextStyle::new(64.0, 560.0).mono())
                            .color(p.bone),
                    ),
            ),
        )
        .child(caption(label, p.muted))
        .child(
            ui::button("Cancel", Variant::Secondary, Size::Sm, on_cancel)
                .key("recorder/countdown/cancel"),
        );
    el().key("recorder/countdown")
        .w_full()
        .h_full()
        .centered()
        .fill(p.scrim)
        .modal(true, |_: &mut S| ())
        .child(card)
}
pub(crate) fn preparing_view() -> El {
    let p = palette();
    let card = col()
        .key("recorder/preparing")
        .role("dialog")
        .label("Preparing recording")
        .items_center()
        .gap(10.0)
        .padding(22.0)
        .surface(14.0, p.panel_raised, p.line_strong)
        .child(title("Preparing…", p.ink))
        .child(caption(
            "Pick a screen or window in the system dialog",
            p.muted,
        ));
    el().key("recorder/preparing-layer")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .centered()
        .fill(p.scrim)
        .modal(true, |_: &mut ()| ())
        .child(card)
}
pub(crate) fn recording_strip<S: 'static>(
    recorder: &Recorder,
    on: impl Fn(&mut S, Msg) + 'static,
) -> El {
    let p = palette();
    let (dot, state_label, tone) = if recorder.is_paused() {
        (p.warning, "PAUSE", p.warning)
    } else if recorder.is_preparing() || recorder.is_counting() {
        (p.steel, "READY", p.muted)
    } else {
        (p.danger, "REC", p.danger_ink)
    };
    let clock = if recorder.is_preparing() {
        "Preparing".to_owned()
    } else if recorder.is_counting() {
        recorder.countdown_label()
    } else {
        ezdit_capture::format_elapsed(recorder.elapsed)
    };
    let on = std::rc::Rc::new(on);
    let pause = {
        let on = std::rc::Rc::clone(&on);
        move |s: &mut S| on(s, Msg::TogglePause)
    };
    let stop = move |s: &mut S| on(s, Msg::Stop);
    let label = ["Recording in progress", "Recording paused"][recorder.is_paused() as usize];
    hrow(7.0)
        .key("recorder/strip")
        .role("group")
        .label(label)
        .h(30.0)
        .padding(8.0)
        .surface(7.0, p.panel_raised, p.line_strong)
        .child(el().size(6.0, 6.0).radius(3.0).fill(dot))
        .children([
            caption(state_label, tone),
            mono(clock, p.ink),
            v_divider(15.0, p.line),
        ])
        .child(crate::recorder::hud::pause_button(
            recorder.is_paused(),
            pause,
        ))
        .child(crate::recorder::hud::stop_button(stop))
}
