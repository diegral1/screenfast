//! Global recording shortcuts.
//!
//! The shortcut table is pure data so it renders in the settings panel and tests without a
//! display. [`NativeHotkeys`] registers the same table with the OS on Windows, macOS and X11;
//! a Wayland compositor owns global bindings, so the app shows the X11/GNOME shortcut hint
//! instead and the table still documents what the keys are.

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use thiserror::Error;

use crate::recorder::state::Platform;

/// What a global shortcut does to the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyAction {
    /// Begin a take with the current settings.
    Start,
    /// Pause or resume the take.
    TogglePause,
    /// Stop and save the take.
    Stop,
}

impl HotkeyAction {
    /// Every action, in display order.
    pub const ALL: [Self; 3] = [Self::Start, Self::TogglePause, Self::Stop];

    /// The row label in the settings panel.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "Start recording",
            Self::TogglePause => "Pause / resume",
            Self::Stop => "Stop recording",
        }
    }
}

/// The non-modifier key of a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutKey {
    /// Letter key, stored lowercase.
    Letter(char),
    /// Digit key.
    Digit(u8),
    /// The `<`/`>` key.
    Period,
    /// The `;`/`,` key.
    Comma,
    /// Enter / Return.
    Enter,
    /// Space.
    Space,
}

impl ShortcutKey {
    /// The glyph shown in a shortcut label.
    #[must_use]
    pub fn glyph(self, platform: Platform) -> String {
        match self {
            Self::Letter(letter) => letter.to_ascii_uppercase().to_string(),
            Self::Digit(digit) => digit.to_string(),
            Self::Period => ".".to_owned(),
            Self::Comma => ",".to_owned(),
            Self::Enter if platform == Platform::MacOs => "↩".to_owned(),
            Self::Enter => "Enter".to_owned(),
            Self::Space => "Space".to_owned(),
        }
    }

    fn code(self) -> Option<Code> {
        match self {
            Self::Letter('a') => Some(Code::KeyA),
            Self::Letter('b') => Some(Code::KeyB),
            Self::Letter('c') => Some(Code::KeyC),
            Self::Letter('d') => Some(Code::KeyD),
            Self::Letter('e') => Some(Code::KeyE),
            Self::Letter('f') => Some(Code::KeyF),
            Self::Letter('g') => Some(Code::KeyG),
            Self::Letter('h') => Some(Code::KeyH),
            Self::Letter('i') => Some(Code::KeyI),
            Self::Letter('j') => Some(Code::KeyJ),
            Self::Letter('k') => Some(Code::KeyK),
            Self::Letter('l') => Some(Code::KeyL),
            Self::Letter('m') => Some(Code::KeyM),
            Self::Letter('n') => Some(Code::KeyN),
            Self::Letter('o') => Some(Code::KeyO),
            Self::Letter('p') => Some(Code::KeyP),
            Self::Letter('q') => Some(Code::KeyQ),
            Self::Letter('r') => Some(Code::KeyR),
            Self::Letter('s') => Some(Code::KeyS),
            Self::Letter('t') => Some(Code::KeyT),
            Self::Letter('u') => Some(Code::KeyU),
            Self::Letter('v') => Some(Code::KeyV),
            Self::Letter('w') => Some(Code::KeyW),
            Self::Letter('x') => Some(Code::KeyX),
            Self::Letter('y') => Some(Code::KeyY),
            Self::Letter('z') => Some(Code::KeyZ),
            Self::Digit(0) => Some(Code::Digit0),
            Self::Digit(1) => Some(Code::Digit1),
            Self::Digit(2) => Some(Code::Digit2),
            Self::Digit(3) => Some(Code::Digit3),
            Self::Digit(4) => Some(Code::Digit4),
            Self::Digit(5) => Some(Code::Digit5),
            Self::Digit(6) => Some(Code::Digit6),
            Self::Digit(7) => Some(Code::Digit7),
            Self::Digit(8) => Some(Code::Digit8),
            Self::Digit(9) => Some(Code::Digit9),
            Self::Period => Some(Code::Period),
            Self::Comma => Some(Code::Comma),
            Self::Enter => Some(Code::Enter),
            Self::Space => Some(Code::Space),
            Self::Letter(_) | Self::Digit(_) => None,
        }
    }
}

/// One chord. `primary` is Command on macOS and Control elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    /// Command on macOS, Control elsewhere.
    pub primary: bool,
    /// Shift.
    pub shift: bool,
    /// Alt / Option.
    pub alt: bool,
    /// The non-modifier key.
    pub key: ShortcutKey,
}

impl Shortcut {
    /// A primary-modifier chord such as the recorder's defaults.
    #[must_use]
    pub const fn primary_shift(key: ShortcutKey) -> Self {
        Self {
            primary: true,
            shift: true,
            alt: false,
            key,
        }
    }

    /// Parses `CmdOrCtrl+Shift+Period` style strings. Unknown keys are rejected.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut shortcut = Self {
            primary: false,
            shift: false,
            alt: false,
            key: ShortcutKey::Space,
        };
        let mut has_key = false;
        for token in text.split('+') {
            let token = token.trim();
            if token.is_empty() {
                continue;
            }
            match token.to_ascii_lowercase().as_str() {
                "cmdorctrl" | "cmd" | "command" | "meta" | "super" | "ctrl" | "control" => {
                    shortcut.primary = true;
                }
                "shift" => shortcut.shift = true,
                "alt" | "option" | "opt" => shortcut.alt = true,
                "period" | "." => {
                    shortcut.key = ShortcutKey::Period;
                    has_key = true;
                }
                "comma" | "," => {
                    shortcut.key = ShortcutKey::Comma;
                    has_key = true;
                }
                "enter" | "return" => {
                    shortcut.key = ShortcutKey::Enter;
                    has_key = true;
                }
                "space" => {
                    shortcut.key = ShortcutKey::Space;
                    has_key = true;
                }
                other => {
                    let mut chars = other.chars();
                    match (chars.next(), chars.next()) {
                        (Some(ch), None) if ch.is_ascii_alphabetic() => {
                            shortcut.key = ShortcutKey::Letter(ch.to_ascii_lowercase());
                            has_key = true;
                        }
                        (Some(ch), None) if ch.is_ascii_digit() => {
                            shortcut.key = ShortcutKey::Digit(ch as u8 - b'0');
                            has_key = true;
                        }
                        _ => return None,
                    }
                }
            }
        }
        has_key.then_some(shortcut)
    }

    /// The compact label for the settings panel and HUD tooltip.
    #[must_use]
    pub fn label(self, platform: Platform) -> String {
        let glyph = self.key.glyph(platform);
        if platform == Platform::MacOs {
            let mut label = String::new();
            if self.primary {
                label.push('⌘');
            }
            if self.shift {
                label.push('⇧');
            }
            if self.alt {
                label.push('⌥');
            }
            label.push_str(&glyph);
            label
        } else {
            let mut parts = Vec::new();
            if self.primary {
                parts.push("Ctrl");
            }
            if self.shift {
                parts.push("Shift");
            }
            if self.alt {
                parts.push("Alt");
            }
            parts.push(&glyph);
            parts.join("+")
        }
    }

    fn hotkey(self, platform: Platform) -> Option<HotKey> {
        let mut modifiers = Modifiers::empty();
        if self.primary {
            if platform == Platform::MacOs {
                modifiers |= Modifiers::META;
            } else {
                modifiers |= Modifiers::CONTROL;
            }
        }
        if self.shift {
            modifiers |= Modifiers::SHIFT;
        }
        if self.alt {
            modifiers |= Modifiers::ALT;
        }
        Some(HotKey::new(
            (!modifiers.is_empty()).then_some(modifiers),
            self.key.code()?,
        ))
    }
}

/// The three recorder shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotkeyMap {
    /// Begin a take.
    pub start: Shortcut,
    /// Pause or resume.
    pub pause: Shortcut,
    /// Stop and save.
    pub stop: Shortcut,
}

impl Default for HotkeyMap {
    fn default() -> Self {
        Self {
            start: Shortcut::primary_shift(ShortcutKey::Letter('r')),
            pause: Shortcut::primary_shift(ShortcutKey::Comma),
            stop: Shortcut::primary_shift(ShortcutKey::Period),
        }
    }
}

impl HotkeyMap {
    /// Every binding paired with its action.
    #[must_use]
    pub fn bindings(&self) -> [(HotkeyAction, Shortcut); 3] {
        [
            (HotkeyAction::Start, self.start),
            (HotkeyAction::TogglePause, self.pause),
            (HotkeyAction::Stop, self.stop),
        ]
    }

    /// The label for one action.
    #[must_use]
    pub fn label(&self, action: HotkeyAction, platform: Platform) -> String {
        match action {
            HotkeyAction::Start => self.start.label(platform),
            HotkeyAction::TogglePause => self.pause.label(platform),
            HotkeyAction::Stop => self.stop.label(platform),
        }
    }
}

/// Why shortcuts could not be registered.
#[derive(Debug, Error)]
pub enum HotkeyError {
    /// The platform refused the manager (usually no display server).
    #[error("Global shortcuts are unavailable here; use the HUD buttons instead.")]
    Unavailable,
    /// Another application already owns the chord.
    #[error("The shortcut {shortcut} is already used by another app; pick another one.")]
    Taken {
        /// The conflicting chord.
        shortcut: String,
    },
}

/// Registered OS shortcuts.
pub struct NativeHotkeys {
    manager: GlobalHotKeyManager,
    bindings: Vec<(u32, HotkeyAction)>,
    registered: Vec<HotKey>,
    platform: Platform,
}

impl NativeHotkeys {
    /// Registers the map with the OS.
    pub fn install(map: &HotkeyMap, platform: Platform) -> Result<Self, HotkeyError> {
        let manager = GlobalHotKeyManager::new().map_err(|_| HotkeyError::Unavailable)?;
        let mut bindings = Vec::new();
        let mut registered = Vec::new();
        for (action, shortcut) in map.bindings() {
            let Some(hotkey) = shortcut.hotkey(platform) else {
                continue;
            };
            manager.register(hotkey).map_err(|_| HotkeyError::Taken {
                shortcut: shortcut.label(platform),
            })?;
            bindings.push((hotkey.id(), action));
            registered.push(hotkey);
        }
        Ok(Self {
            manager,
            bindings,
            registered,
            platform,
        })
    }

    /// The platform the bindings were resolved for.
    #[must_use]
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Drains pressed events without blocking.
    #[must_use]
    pub fn poll(&self) -> Option<HotkeyAction> {
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state() != HotKeyState::Pressed {
                continue;
            }
            if let Some((_, action)) = self.bindings.iter().find(|(id, _)| *id == event.id()) {
                return Some(*action);
            }
        }
        None
    }

    /// Unregisters every chord. Called when a take ends.
    pub fn release(&self) {
        for hotkey in &self.registered {
            let _ = self.manager.unregister(*hotkey);
        }
    }
}

impl Drop for NativeHotkeys {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_web_shortcuts() {
        let map = HotkeyMap::default();
        assert_eq!(map.stop.label(Platform::MacOs), "⌘⇧.");
        assert_eq!(map.pause.label(Platform::MacOs), "⌘⇧,");
        assert_eq!(map.stop.label(Platform::LinuxX11), "Ctrl+Shift+.");
        assert_eq!(map.start.label(Platform::Windows), "Ctrl+Shift+R");
    }

    #[test]
    fn shortcuts_parse_from_config_strings() {
        let shortcut = Shortcut::parse("CmdOrCtrl+Shift+Period").expect("parses");
        assert_eq!(shortcut, HotkeyMap::default().stop);
        assert_eq!(
            Shortcut::parse("Alt+Space"),
            Some(Shortcut {
                primary: false,
                shift: false,
                alt: true,
                key: ShortcutKey::Space,
            })
        );
        assert_eq!(Shortcut::parse("Shift+Nope"), None);
        assert_eq!(Shortcut::parse("Shift"), None);
    }

    #[test]
    fn every_action_has_a_distinct_chord() {
        let map = HotkeyMap::default();
        let labels = HotkeyAction::ALL.map(|action| map.label(action, Platform::LinuxX11));
        assert_eq!(labels[0], "Ctrl+Shift+R");
        assert_eq!(labels[1], "Ctrl+Shift+,");
        assert_eq!(labels[2], "Ctrl+Shift+.");
    }

    #[test]
    fn hotkeys_convert_to_native_codes() {
        let map = HotkeyMap::default();
        let stop = map.stop.hotkey(Platform::LinuxX11).expect("code exists");
        assert_eq!(stop.key, Code::Period);
        assert!(stop.mods.contains(Modifiers::CONTROL));
        assert!(stop.mods.contains(Modifiers::SHIFT));
    }
}
