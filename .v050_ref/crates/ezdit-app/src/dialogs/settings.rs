//! The settings card: just the handful of preferences a beginner needs.
//!
//! Everything that can be detected or defaulted well (encoder, hardware, export format,
//! frame rate) is automatic and lives in the export dialog. This card stays small: theme-free,
//! tab-free, and two toggles at most.

use rune::tok::TextStyle;
use rune::{El, col, text};

use crate::theme::palette;
use crate::ui::{self, Size, Variant};

use super::common;
use super::common::keyed;

/// A boolean preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    /// Write the project to disk after every edit.
    Autosave,
    /// Show title/action-safe guides over the preview.
    SafeMargins,
}

/// The saved preferences.
///
/// The card only exposes the beginner-facing toggles. The remaining fields keep their
/// persisted values and drive automatic behaviour (export, captions, theme) without asking.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preferences {
    /// Autosave after each edit.
    pub autosave: bool,
    /// Confirm destructive project actions.
    pub confirm_delete: bool,
    /// Safe-margin guides.
    pub safe_margins: bool,
    /// Export motion blur.
    pub motion_blur: bool,
    /// Burn captions into the export.
    pub burn_captions: bool,
    /// Theme index: 0 dark, 1 dim, 2 follow system.
    pub theme: usize,
    /// Default export frame rate: 30 or 60.
    pub default_fps: usize,
    /// Default export quality, 0–100.
    pub quality: f32,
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

/// Everything the settings card reads.
pub struct SettingsState {
    /// Whether the card is mounted.
    pub open: bool,
    /// Current preferences.
    pub preferences: Preferences,
}

impl SettingsState {
    /// A card with the given preferences.
    pub fn new(preferences: Preferences) -> Self {
        Self {
            open: false,
            preferences,
        }
    }

    /// Opens the card.
    pub fn open(&mut self) {
        self.open = true;
    }

    /// Applies a settings message.
    pub fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Toggle(setting) => {
                let preferences = &mut self.preferences;
                match setting {
                    Setting::Autosave => preferences.autosave = !preferences.autosave,
                    Setting::SafeMargins => preferences.safe_margins = !preferences.safe_margins,
                }
            }
        }
    }
}

impl Default for SettingsState {
    fn default() -> Self {
        Self::new(Preferences::default())
    }
}

/// User intent from the settings card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Msg {
    /// Flip a boolean preference.
    Toggle(Setting),
}

/// Renders the card. `None` while closed.
pub fn view<S: 'static>(
    state: &SettingsState,
    close: fn(&mut S),
    on: impl Fn(&mut S, Msg) + Clone + 'static,
) -> Option<El> {
    if !state.open {
        return None;
    }
    // The card stays compact, but the body can scroll on short windows instead
    // of pushing the footer off the dialog. `max_h` leaves room for the header
    // and footer at the smallest supported window size.
    let body = col()
        .key("settings/body")
        .w_full()
        .min_h(0.0)
        .max_h(420.0)
        .gap(12.0)
        .scroll(rune::ScrollSpec::default())
        .child(common::section("Saving"))
        .child(toggle(
            "Autosave",
            state.preferences.autosave,
            &on,
            Setting::Autosave,
        ))
        .child(hint("Save changes automatically while you edit."))
        .child(ui::hairline())
        .child(common::section("Preview"))
        .child(toggle(
            "Safe margins",
            state.preferences.safe_margins,
            &on,
            Setting::SafeMargins,
        ))
        .child(hint("Show title-safe guides while framing."));
    ui::dialog(true, "Settings", 420.0, body, Some(footer(close)), close)
}

fn toggle<S: 'static>(
    label: &'static str,
    checked: bool,
    on: &(impl Fn(&mut S, Msg) + Clone + 'static),
    setting: Setting,
) -> El {
    let handler = on.clone();
    ui::toggle(label, checked, move |s, _| handler(s, Msg::Toggle(setting)))
}

fn hint(message: &'static str) -> El {
    text(message)
        .font(TextStyle::new(10.0, 430.0))
        .color(palette().faint)
}

fn footer<S: 'static>(close: fn(&mut S)) -> El {
    keyed(
        "settings/done",
        ui::button("Done", Variant::Primary, Size::Sm, close),
    )
}

#[cfg(test)]
mod tests {
    use rune::{Cx, Env, Runtime, el};

    use super::*;

    struct Harness {
        settings: SettingsState,
    }

    fn close(state: &mut Harness) {
        state.settings.open = false;
    }

    fn view(state: &Harness, _cx: &mut Cx<Harness>) -> El {
        let mut root = el().w_full().h_full().fill(palette().canvas);
        if let Some(dialog) = super::view(&state.settings, close, |s, msg| {
            s.settings.apply(msg);
        }) {
            root = root.child(dialog);
        }
        root
    }

    fn runtime() -> Runtime<Harness> {
        let mut settings = SettingsState::default();
        settings.open();
        let mut rt = Runtime::new(
            Harness { settings },
            view,
            (720.0, 560.0),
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
    fn opens_minimal_with_saving_and_preview_toggles() {
        let rt = runtime();
        assert!(rt.find("dialog/Settings").is_some());
        assert!(rt.find("settings/body").is_some());
        assert!(rt.find("toggle/Autosave").is_some());
        assert!(rt.find("toggle/Safe margins").is_some());
        assert!(
            rt.find("segment/1").is_none(),
            "settings no longer asks users to pick tabs or hardware knobs"
        );
    }

    #[test]
    fn toggles_saving_and_safe_margins() {
        let mut rt = runtime();
        tap(&mut rt, "toggle/Autosave");
        assert!(!rt.state.settings.preferences.autosave);
        tap(&mut rt, "toggle/Safe margins");
        assert!(rt.state.settings.preferences.safe_margins);
    }

    #[test]
    fn done_closes_the_card() {
        let mut rt = runtime();
        tap(&mut rt, "settings/done");
        assert!(!rt.state.settings.open);
    }
}
