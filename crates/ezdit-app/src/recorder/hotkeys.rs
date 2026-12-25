use crate::recorder::state::Platform;
use global_hotkey as _;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HotkeyAction {
    Start,
    TogglePause,
    Stop,
}
impl HotkeyAction {
    pub(crate) const ALL: [Self; 3] = [Self::Start, Self::TogglePause, Self::Stop];
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShortcutKey {
    Letter(char),
    Period,
    Comma,
}
impl ShortcutKey {
    pub(crate) fn glyph(self, _platform: Platform) -> String {
        match self {
            Self::Letter(letter) => letter.to_ascii_uppercase().to_string(),
            Self::Period => ".".to_owned(),
            Self::Comma => ",".to_owned(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shortcut {
    pub(crate) primary: bool,
    pub(crate) shift: bool,
    pub(crate) alt: bool,
    pub(crate) key: ShortcutKey,
}
impl Shortcut {
    pub(crate) const fn primary_shift(key: ShortcutKey) -> Self {
        Self {
            primary: true,
            shift: true,
            alt: false,
            key,
        }
    }
    pub(crate) fn label(self, platform: Platform) -> String {
        let mac = platform == Platform::MacOs;
        let mut parts: Vec<&str> = Vec::new();
        if self.primary {
            parts.push(["Ctrl", "⌘"][mac as usize]);
        }
        if self.shift {
            parts.push(["Shift", "⇧"][mac as usize]);
        }
        if self.alt {
            parts.push(["Alt", "⌥"][mac as usize]);
        }
        let glyph = self.key.glyph(platform);
        parts.push(&glyph);
        if mac { parts.concat() } else { parts.join("+") }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HotkeyMap {
    pub(crate) start: Shortcut,
    pub(crate) pause: Shortcut,
    pub(crate) stop: Shortcut,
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
    pub(crate) fn label(&self, action: HotkeyAction, platform: Platform) -> String {
        match action {
            HotkeyAction::Start => self.start.label(platform),
            HotkeyAction::TogglePause => self.pause.label(platform),
            HotkeyAction::Stop => self.stop.label(platform),
        }
    }
}
