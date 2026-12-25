//! Physical key code to `KeyboardEvent.code` / `key` mapping (US-QWERTY; `key` is unshifted).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KeyInfo {
    pub key: &'static str,
    pub code: &'static str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Modifier {
    Ctrl,
    Shift,
    Alt,
    Meta,
}
const fn info(key: &'static str, code: &'static str) -> KeyInfo {
    KeyInfo { key, code }
}
macro_rules! key_table {
    ($e:expr, $prefix:ident, $( $p:ident => $k:expr, $d:expr );* $(,)?) => {
        match $e { $( $prefix::$p => Some(info($k, $d)), )* _ => None }
    };
}
macro_rules! modifier_table {
    ($e:expr, $prefix:ident, $( $p:ident => $m:expr );* $(,)?) => {
        match $e { $( $prefix::$p => Some($m), )* _ => None }
    };
}
#[cfg(target_os = "linux")]
pub(crate) fn linux_key(code: evdev::KeyCode) -> Option<KeyInfo> {
    use evdev::KeyCode;
    key_table!(code, KeyCode,
        KEY_ESC => "Escape", "Escape"; KEY_TAB => "Tab", "Tab"; KEY_CAPSLOCK => "CapsLock", "CapsLock"; KEY_ENTER => "Enter", "Enter"; KEY_SPACE => " ", "Space"; KEY_BACKSPACE => "Backspace", "Backspace"; KEY_DELETE => "Delete", "Delete"; KEY_INSERT => "Insert", "Insert";
        KEY_HOME => "Home", "Home"; KEY_END => "End", "End"; KEY_PAGEUP => "PageUp", "PageUp"; KEY_PAGEDOWN => "PageDown", "PageDown"; KEY_UP => "ArrowUp", "ArrowUp"; KEY_DOWN => "ArrowDown", "ArrowDown"; KEY_LEFT => "ArrowLeft", "ArrowLeft"; KEY_RIGHT => "ArrowRight", "ArrowRight";
        KEY_LEFTCTRL => "Control", "ControlLeft"; KEY_RIGHTCTRL => "Control", "ControlRight"; KEY_LEFTSHIFT => "Shift", "ShiftLeft"; KEY_RIGHTSHIFT => "Shift", "ShiftRight"; KEY_LEFTALT => "Alt", "AltLeft"; KEY_RIGHTALT => "AltGraph", "AltRight"; KEY_LEFTMETA => "Meta", "MetaLeft"; KEY_RIGHTMETA => "Meta", "MetaRight";
        KEY_SYSRQ => "PrintScreen", "PrintScreen"; KEY_SCROLLLOCK => "ScrollLock", "ScrollLock"; KEY_PAUSE => "Pause", "Pause"; KEY_NUMLOCK => "NumLock", "NumLock"; KEY_MINUS => "-", "Minus"; KEY_EQUAL => "=", "Equal"; KEY_LEFTBRACE => "[", "BracketLeft"; KEY_RIGHTBRACE => "]", "BracketRight";
        KEY_SEMICOLON => ";", "Semicolon"; KEY_APOSTROPHE => "'", "Quote"; KEY_GRAVE => "`", "Backquote"; KEY_BACKSLASH => "\\", "Backslash"; KEY_COMMA => ",", "Comma"; KEY_DOT => ".", "Period"; KEY_SLASH => "/", "Slash"; KEY_1 => "1", "Digit1";
        KEY_2 => "2", "Digit2"; KEY_3 => "3", "Digit3"; KEY_4 => "4", "Digit4"; KEY_5 => "5", "Digit5"; KEY_6 => "6", "Digit6"; KEY_7 => "7", "Digit7"; KEY_8 => "8", "Digit8"; KEY_9 => "9", "Digit9";
        KEY_0 => "0", "Digit0"; KEY_Q => "q", "KeyQ"; KEY_W => "w", "KeyW"; KEY_E => "e", "KeyE"; KEY_R => "r", "KeyR"; KEY_T => "t", "KeyT"; KEY_Y => "y", "KeyY"; KEY_U => "u", "KeyU";
        KEY_I => "i", "KeyI"; KEY_O => "o", "KeyO"; KEY_P => "p", "KeyP"; KEY_A => "a", "KeyA"; KEY_S => "s", "KeyS"; KEY_D => "d", "KeyD"; KEY_F => "f", "KeyF"; KEY_G => "g", "KeyG";
        KEY_H => "h", "KeyH"; KEY_J => "j", "KeyJ"; KEY_K => "k", "KeyK"; KEY_L => "l", "KeyL"; KEY_Z => "z", "KeyZ"; KEY_X => "x", "KeyX"; KEY_C => "c", "KeyC"; KEY_V => "v", "KeyV";
        KEY_B => "b", "KeyB"; KEY_N => "n", "KeyN"; KEY_M => "m", "KeyM"; KEY_F1 => "F1", "F1"; KEY_F2 => "F2", "F2"; KEY_F3 => "F3", "F3"; KEY_F4 => "F4", "F4"; KEY_F5 => "F5", "F5";
        KEY_F6 => "F6", "F6"; KEY_F7 => "F7", "F7"; KEY_F8 => "F8", "F8"; KEY_F9 => "F9", "F9"; KEY_F10 => "F10", "F10"; KEY_F11 => "F11", "F11"; KEY_F12 => "F12", "F12"; KEY_KPENTER => "Enter", "NumpadEnter";
        KEY_KPMINUS => "-", "NumpadSubtract"; KEY_KPPLUS => "+", "NumpadAdd"; KEY_KPASTERISK => "*", "NumpadMultiply"; KEY_KPSLASH => "/", "NumpadDivide"; KEY_KPDOT => ".", "NumpadDecimal"; KEY_KP0 => "0", "Numpad0"; KEY_KP1 => "1", "Numpad1"; KEY_KP2 => "2", "Numpad2";
        KEY_KP3 => "3", "Numpad3"; KEY_KP4 => "4", "Numpad4"; KEY_KP5 => "5", "Numpad5"; KEY_KP6 => "6", "Numpad6"; KEY_KP7 => "7", "Numpad7"; KEY_KP8 => "8", "Numpad8"; KEY_KP9 => "9", "Numpad9")
}
#[cfg(target_os = "linux")]
pub(crate) fn linux_modifier(code: evdev::KeyCode) -> Option<Modifier> {
    use evdev::KeyCode;
    modifier_table!(code, KeyCode,
        KEY_LEFTCTRL => Modifier::Ctrl; KEY_RIGHTCTRL => Modifier::Ctrl;
        KEY_LEFTSHIFT => Modifier::Shift; KEY_RIGHTSHIFT => Modifier::Shift;
        KEY_LEFTALT => Modifier::Alt; KEY_RIGHTALT => Modifier::Alt;
        KEY_LEFTMETA => Modifier::Meta; KEY_RIGHTMETA => Modifier::Meta)
}
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub(crate) fn rdev_key(key: rdev::Key) -> Option<KeyInfo> {
    use rdev::Key;
    key_table!(key, Key,
        Escape => "Escape", "Escape"; Tab => "Tab", "Tab"; CapsLock => "CapsLock", "CapsLock"; Return => "Enter", "Enter"; KpReturn => "Enter", "Enter"; Space => " ", "Space"; Backspace => "Backspace", "Backspace"; Delete => "Delete", "Delete"; KpDelete => "Delete", "Delete";
        Insert => "Insert", "Insert"; Home => "Home", "Home"; End => "End", "End"; PageUp => "PageUp", "PageUp"; PageDown => "PageDown", "PageDown"; UpArrow => "ArrowUp", "ArrowUp"; DownArrow => "ArrowDown", "ArrowDown"; LeftArrow => "ArrowLeft", "ArrowLeft"; RightArrow => "ArrowRight", "ArrowRight";
        ControlLeft => "Control", "ControlLeft"; ControlRight => "Control", "ControlRight"; ShiftLeft => "Shift", "ShiftLeft"; ShiftRight => "Shift", "ShiftRight"; Alt => "Alt", "AltLeft"; AltGr => "AltGraph", "AltRight"; MetaLeft => "Meta", "MetaLeft"; MetaRight => "Meta", "MetaRight"; PrintScreen => "PrintScreen", "PrintScreen";
        ScrollLock => "ScrollLock", "ScrollLock"; Pause => "Pause", "Pause"; NumLock => "NumLock", "NumLock"; Minus => "-", "Minus"; KpMinus => "-", "Minus"; Equal => "=", "Equal"; KpPlus => "=", "Equal"; LeftBracket => "[", "BracketLeft"; RightBracket => "]", "BracketRight";
        SemiColon => ";", "Semicolon"; Quote => "'", "Quote"; BackQuote => "`", "Backquote"; BackSlash => "\\", "Backslash"; IntlBackslash => "\\", "Backslash"; Comma => ",", "Comma"; Dot => ".", "Period"; Slash => "/", "Slash"; KpDivide => "/", "Slash";
        KpMultiply => "*", "NumpadMultiply"; KeyQ => "q", "KeyQ"; KeyW => "w", "KeyW"; KeyE => "e", "KeyE"; KeyR => "r", "KeyR"; KeyT => "t", "KeyT"; KeyY => "y", "KeyY"; KeyU => "u", "KeyU"; KeyI => "i", "KeyI";
        KeyO => "o", "KeyO"; KeyP => "p", "KeyP"; KeyA => "a", "KeyA"; KeyS => "s", "KeyS"; KeyD => "d", "KeyD"; KeyF => "f", "KeyF"; KeyG => "g", "KeyG"; KeyH => "h", "KeyH"; KeyJ => "j", "KeyJ";
        KeyK => "k", "KeyK"; KeyL => "l", "KeyL"; KeyZ => "z", "KeyZ"; KeyX => "x", "KeyX"; KeyC => "c", "KeyC"; KeyV => "v", "KeyV"; KeyB => "b", "KeyB"; KeyN => "n", "KeyN"; KeyM => "m", "KeyM";
        Num1 => "1", "Digit1"; Kp1 => "1", "Digit1"; Num2 => "2", "Digit2"; Kp2 => "2", "Digit2"; Num3 => "3", "Digit3"; Kp3 => "3", "Digit3"; Num4 => "4", "Digit4"; Kp4 => "4", "Digit4"; Num5 => "5", "Digit5";
        Kp5 => "5", "Digit5"; Num6 => "6", "Digit6"; Kp6 => "6", "Digit6"; Num7 => "7", "Digit7"; Kp7 => "7", "Digit7"; Num8 => "8", "Digit8"; Kp8 => "8", "Digit8"; Num9 => "9", "Digit9"; Kp9 => "9", "Digit9";
        Num0 => "0", "Digit0"; Kp0 => "0", "Digit0"; F1 => "F1", "F1"; F2 => "F2", "F2"; F3 => "F3", "F3"; F4 => "F4", "F4"; F5 => "F5", "F5"; F6 => "F6", "F6"; F7 => "F7", "F7";
        F8 => "F8", "F8"; F9 => "F9", "F9"; F10 => "F10", "F10"; F11 => "F11", "F11"; F12 => "F12", "F12")
}
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub(crate) fn rdev_modifier(key: rdev::Key) -> Option<Modifier> {
    use rdev::Key;
    modifier_table!(key, Key,
        ControlLeft => Modifier::Ctrl; ControlRight => Modifier::Ctrl;
        ShiftLeft => Modifier::Shift; ShiftRight => Modifier::Shift;
        Alt => Modifier::Alt; AltGr => Modifier::Alt;
        MetaLeft => Modifier::Meta; MetaRight => Modifier::Meta)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_keys() {
        #[cfg(target_os = "linux")]
        {
            use evdev::KeyCode;
            for (code, expected) in [
                (KeyCode::KEY_A, Some(info("a", "KeyA"))),
                (KeyCode::KEY_LEFTCTRL, Some(info("Control", "ControlLeft"))),
                (KeyCode::KEY_UNKNOWN, None),
            ] {
                assert_eq!(linux_key(code), expected);
            }
            assert_eq!(
                linux_modifier(KeyCode::KEY_LEFTSHIFT),
                Some(Modifier::Shift)
            );
            assert_eq!(linux_modifier(KeyCode::KEY_A), None);
        }
        assert_eq!(rdev_key(rdev::Key::KeyA), Some(info("a", "KeyA")));
        assert_eq!(
            rdev_key(rdev::Key::ControlLeft),
            Some(info("Control", "ControlLeft"))
        );
        assert_eq!(rdev_modifier(rdev::Key::MetaRight), Some(Modifier::Meta));
        assert_eq!(rdev_key(rdev::Key::Unknown(42)), None);
    }
}
