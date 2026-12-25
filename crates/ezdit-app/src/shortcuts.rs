use rune::{Key, KeyEvent};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Palette,
    TogglePlay,
    Export,
    Cheatsheet,
    ToggleMedia,
    ToggleInspector,
    ToggleTimeline,
    TogglePerf,
    Undo,
    Redo,
    Save,
    Import,
    Captions,
    Voiceover,
    Settings,
    Dismiss,
}
pub(crate) fn is_mac() -> bool {
    cfg!(target_os = "macos")
}
pub(crate) fn label(keys: &[&str]) -> String {
    if is_mac() {
        keys.iter()
            .map(|key| match *key {
                "Mod" => "⌘",
                "Shift" => "⇧",
                "Alt" => "⌥",
                "Ctrl" => "⌃",
                other => other,
            })
            .collect()
    } else {
        keys.join(" ")
    }
}
pub(crate) fn action_for(event: &KeyEvent) -> Option<Action> {
    let mods = event.mods;
    match &event.key {
        Key::Command('k') => Some(Action::Palette),
        Key::Command('e') => Some(Action::Export),
        Key::Command('/') => Some(Action::Cheatsheet),
        Key::Command('b') => Some(Action::ToggleMedia),
        Key::Command('i') => Some(Action::ToggleInspector),
        Key::Command('j') => Some(Action::ToggleTimeline),
        Key::Command('z') if mods.shift => Some(Action::Redo),
        Key::Command('z') => Some(Action::Undo),
        Key::Command('y') if !mods.shift => Some(Action::Redo),
        Key::Text(text) if text == "y" && mods.ctrl && !mods.cmd => Some(Action::Redo),
        Key::Command('s') => Some(Action::Save),
        Key::Command('o') => Some(Action::Import),
        Key::Command('c') if mods.shift => Some(Action::Captions),
        Key::Command('v') if mods.shift => Some(Action::Voiceover),
        Key::Command(',') => Some(Action::Settings),
        Key::Function(12) => Some(Action::TogglePerf),
        Key::Escape => Some(Action::Dismiss),
        Key::Text(text) if text == " " && !mods.alt && !mods.ctrl => Some(Action::TogglePlay),
        Key::Text(text) if text == "?" => Some(Action::Cheatsheet),
        _ => None,
    }
}
