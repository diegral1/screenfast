use super::common::{self, keyed};
use crate::ui::{self, Size, Variant, caption, h_divider, vcol};
use rune::El;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Setting {
    Autosave,
    SafeMargins,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Preferences {
    pub(crate) autosave: bool,
    pub(crate) confirm_delete: bool,
    pub(crate) safe_margins: bool,
    pub(crate) motion_blur: bool,
    pub(crate) burn_captions: bool,
    pub(crate) theme: usize,
    pub(crate) default_fps: usize,
    pub(crate) quality: f32,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            autosave: true,
            confirm_delete: true,
            safe_margins: false,
            motion_blur: false,
            burn_captions: true,
            theme: 0,
            default_fps: 1,
            quality: 80.0,
        }
    }
}
#[derive(Default)]
pub(crate) struct SettingsState {
    pub(crate) open: bool,
    pub(crate) preferences: Preferences,
}
impl SettingsState {
    pub(crate) fn open(&mut self) {
        self.open = true;
    }
    pub(crate) fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Toggle(setting) => match setting {
                Setting::Autosave => self.preferences.autosave = !self.preferences.autosave,
                Setting::SafeMargins => {
                    self.preferences.safe_margins = !self.preferences.safe_margins
                }
            },
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Msg {
    Toggle(Setting),
}
pub(crate) fn view<S: 'static>(
    state: &SettingsState,
    close: fn(&mut S),
    on: impl Fn(&mut S, Msg) + Clone + 'static,
) -> Option<El> {
    if !state.open {
        return None;
    }
    let rows = [
        (
            "Saving",
            "Autosave",
            state.preferences.autosave,
            Setting::Autosave,
            "Save changes automatically while you edit.",
        ),
        (
            "Preview",
            "Safe margins",
            state.preferences.safe_margins,
            Setting::SafeMargins,
            "Show title-safe guides while framing.",
        ),
    ];
    let mut body = vcol(12.0)
        .key("settings/body")
        .w_full()
        .min_h(0.0)
        .max_h(420.0)
        .scroll(rune::ScrollSpec::default());
    for (index, (label, name, checked, setting, hint_text)) in rows.into_iter().enumerate() {
        if index > 0 {
            body = body.child(h_divider(crate::theme::palette().line));
        }
        let handler = on.clone();
        body = body
            .child(common::section(label))
            .child(ui::toggle(name, checked, move |s, _| {
                handler(s, Msg::Toggle(setting))
            }))
            .child(caption(hint_text, crate::theme::palette().faint));
    }
    let footer = keyed(
        "settings/done",
        ui::button("Done", Variant::Primary, Size::Sm, close),
    );
    ui::dialog(true, "Settings", 420.0, body, Some(footer), close)
}
