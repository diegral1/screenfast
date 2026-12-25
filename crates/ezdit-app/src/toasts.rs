use crate::ui::{self, ElExt, Size, caption, lbl};
use crate::{icons, theme::palette};
use rune::{Color, El, Transition, col, el, icon, row};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Info,
    Success,
    Warning,
    Error,
}
impl Tone {
    fn color(self) -> Color {
        let p = palette();
        match self {
            Tone::Info => p.info,
            Tone::Success => p.success,
            Tone::Warning => p.warning,
            Tone::Error => p.danger_ink,
        }
    }
    fn glyph(self) -> &'static rune::Icon {
        match self {
            Tone::Info => &icons::Help,
            Tone::Success => &icons::Check,
            Tone::Warning | Tone::Error => &icons::Warning,
        }
    }
}
#[derive(Clone, Debug)]
pub(crate) struct Toast {
    pub(crate) id: u64,
    pub(crate) tone: Tone,
    pub(crate) title: String,
    pub(crate) body: Option<String>,
    pub(crate) created: f64,
    pub(crate) ttl: f64,
}
#[derive(Default)]
pub(crate) struct Toasts {
    items: Vec<Toast>,
    next: u64,
}
macro_rules! tone_fn {
    ($($(#[$doc:meta])* $name:ident => $tone:expr),+ $(,)?) => {
        $( $(#[$doc])* pub(crate) fn $name(&mut self, title: impl Into<String>, body: Option<String>, now: f64) {
            self.push($tone, title, body, now);
        } )+
    };
}
impl Toasts {
    fn push(&mut self, tone: Tone, title: impl Into<String>, body: Option<String>, now: f64) {
        self.next += 1;
        let ttl = if tone == Tone::Error { 8.0 } else { 4.5 };
        self.items.push(Toast {
            id: self.next,
            tone,
            title: title.into(),
            body,
            created: now,
            ttl,
        });
        if self.items.len() > 4 {
            self.items.remove(0);
        }
    }
    tone_fn! {
        info => Tone::Info,
        success => Tone::Success,
        warning => Tone::Warning,
        error => Tone::Error,
    }
    pub(crate) fn dismiss(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|toast| toast.id != id);
        self.items.len() != before
    }
    pub(crate) fn tick(&mut self, now: f64) -> bool {
        let before = self.items.len();
        self.items.retain(|toast| now - toast.created < toast.ttl);
        self.items.len() != before
    }
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }
    pub(crate) fn stack<S: 'static>(&self, on_dismiss: fn(&mut S, u64)) -> Option<El> {
        if self.items.is_empty() {
            return None;
        }
        let p = palette();
        let mut stack = col().key("toasts").w(340.0).gap(8.0).items_end();
        for toast in &self.items {
            let tone = toast.tone;
            let chip = el()
                .mt(1.0)
                .size(18.0, 18.0)
                .radius(9.0)
                .centered()
                .fill(tone.color().alpha(0.14))
                .child(icon(tone.glyph(), 12.0).color(tone.color()));
            let texts = col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(lbl(toast.title.clone(), p.ink).wrap())
                .children(
                    toast
                        .body
                        .as_ref()
                        .map(|body| caption(body.clone(), p.muted).wrap()),
                );
            let mut card = row()
                .key(format!("toast/{}", toast.id))
                .role("status")
                .label(toast.title.clone())
                .w_full()
                .padding(10.0)
                .gap(9.0)
                .surface(9.0, p.overlay, tone.color().alpha(0.32))
                .shadow(8.0, 20.0, p.scrim)
                .motion(crate::theme::motion::OVERLAY)
                .transition(Transition::scale(0.96))
                .transition_motion(
                    rune::Curve::tween(0.24, rune::Easing::EASE_OUT),
                    rune::Curve::tween(0.14, rune::Easing::EASE_IN),
                )
                .child(chip)
                .child(texts);
            let id = toast.id;
            card = card.child(ui::icon_button(
                &icons::Close,
                "Dismiss",
                Size::Sm,
                move |s| on_dismiss(s, id),
            ));
            stack = stack.child(card);
        }
        Some(stack)
    }
}
