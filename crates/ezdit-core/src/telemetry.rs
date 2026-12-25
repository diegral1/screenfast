//! Canonical input-telemetry contract: times are seconds from recording start, coordinates are normalized to the captured surface, JSON is tagged with `kind`.
use serde::{Deserialize, Serialize};
/// Where a telemetry track came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TelemetrySource {
    /// The desktop input hook inside the app.
    Companion,
    /// Pointer events captured from the shared browser tab.
    Tab,
    /// Cursor position recovered from pixels as a fallback.
    Vision,
}
/// Mouse button involved in a press or release event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseButton {
    /// Primary button.
    Left,
    /// Secondary button.
    Right,
    /// Middle button.
    Middle,
}
/// Modifier state captured with a key event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyModifiers {
    /// Control is held.
    pub ctrl: bool,
    /// Shift is held.
    pub shift: bool,
    /// Alt / Option is held.
    pub alt: bool,
    /// Meta / Command / Windows is held.
    pub meta: bool,
}
impl KeyModifiers {
    /// Returns `true` when no modifier is held.
    pub fn is_empty(&self) -> bool {
        !self.ctrl && !self.shift && !self.alt && !self.meta
    }
}
/// Operating-system family that decides how modifier keys are spelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyLabelOs {
    /// macOS: `⌘`, `⌥`, `⌃`, `⇧`.
    MacOs,
    /// Linux: `Super`, `Alt`, `Ctrl`, `Shift`.
    Linux,
    /// Windows: `Win`, `Alt`, `Ctrl`, `Shift`.
    Windows,
}
impl KeyLabelOs {
    /// The OS this build runs on.
    pub fn current() -> Self {
        match (cfg!(target_os = "macos"), cfg!(target_os = "windows")) {
            (true, _) => Self::MacOs,
            (_, true) => Self::Windows,
            _ => Self::Linux,
        }
    }
    fn labels(self) -> [&'static str; 4] {
        match self {
            Self::MacOs => ["⌃", "⇧", "⌥", "⌘"],
            Self::Linux => ["Ctrl", "Shift", "Alt", "Super"],
            Self::Windows => ["Ctrl", "Shift", "Alt", "Win"],
        }
    }
    /// Label for the Control modifier.
    pub fn ctrl(self) -> &'static str {
        self.labels()[0]
    }
    /// Label for the Shift modifier.
    pub fn shift(self) -> &'static str {
        self.labels()[1]
    }
    /// Label for the Alt / Option modifier.
    pub fn alt(self) -> &'static str {
        self.labels()[2]
    }
    /// Label for the Meta / Command / Super / Windows modifier.
    pub fn meta(self) -> &'static str {
        self.labels()[3]
    }
}
/// Semantic cursor shape reported by the operating system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CursorShape {
    /// Standard arrow.
    Arrow,
    /// Hand / link pointer.
    Pointer,
    /// Text insertion beam.
    Text,
    /// Open hand.
    Grab,
    /// Closed hand.
    Grabbing,
    /// Crosshair.
    Crosshair,
    /// Anything the platform could not classify.
    Other,
}
/// One input event, tagged like the TypeScript union.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TelemetryEvent {
    /// Pointer moved to a normalized position.
    Move {
        /// Seconds from recording start.
        t: f64,
        /// Normalized horizontal position.
        x: f64,
        /// Normalized vertical position.
        y: f64,
    },
    /// Mouse button pressed.
    Down {
        /// Seconds from recording start.
        t: f64,
        /// Normalized horizontal position.
        x: f64,
        /// Normalized vertical position.
        y: f64,
        /// Button that was pressed.
        button: MouseButton,
    },
    /// Mouse button released.
    Up {
        /// Seconds from recording start.
        t: f64,
        /// Normalized horizontal position.
        x: f64,
        /// Normalized vertical position.
        y: f64,
        /// Button that was released.
        button: MouseButton,
    },
    /// Wheel / trackpad scroll.
    Wheel {
        /// Seconds from recording start.
        t: f64,
        /// Normalized horizontal position.
        x: f64,
        /// Normalized vertical position.
        y: f64,
        /// Horizontal scroll delta.
        dx: f64,
        /// Vertical scroll delta.
        dy: f64,
    },
    /// Keyboard event.
    Key {
        /// Seconds from recording start.
        t: f64,
        /// Key label, e.g. `Enter` or `a`.
        key: String,
        /// Physical key code, e.g. `KeyA`.
        code: String,
        /// Modifier state at the time of the event.
        modifiers: KeyModifiers,
        /// `true` for press, `false` for release.
        down: bool,
    },
    /// Cursor shape changed.
    Cursor {
        /// Seconds from recording start.
        t: f64,
        /// Shape at the time of the event.
        shape: CursorShape,
    },
}
impl TelemetryEvent {
    /// Returns the event time in seconds.
    pub fn time(&self) -> f64 {
        match self {
            Self::Move { t, .. }
            | Self::Down { t, .. }
            | Self::Up { t, .. }
            | Self::Wheel { t, .. }
            | Self::Key { t, .. }
            | Self::Cursor { t, .. } => *t,
        }
    }
}
/// A screen-space rectangle sampled over time, used to mask the recorder HUD.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryRect {
    /// Seconds from recording start.
    pub t: f64,
    /// Normalized left edge.
    pub x: f64,
    /// Normalized top edge.
    pub y: f64,
    /// Normalized width.
    pub w: f64,
    /// Normalized height.
    pub h: f64,
}
/// A complete recording telemetry track, persisted next to the media in the project bundle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryTrack {
    /// Contract version; always `1` today.
    #[serde(default = "default_version")]
    pub version: u32,
    /// Where the events came from.
    pub source: TelemetrySource,
    /// Captured surface width in physical pixels.
    pub width: u32,
    /// Captured surface height in physical pixels.
    pub height: u32,
    /// Events sorted by time.
    #[serde(default)]
    pub events: Vec<TelemetryEvent>,
    /// Recorder HUD rectangles over time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hud_rects: Option<Vec<TelemetryRect>>,
}
const fn default_version() -> u32 {
    1
}
impl TelemetryTrack {
    /// Creates an empty track for a captured surface.
    pub fn new(source: TelemetrySource, width: u32, height: u32) -> Self {
        Self {
            version: 1,
            source,
            width,
            height,
            events: Vec::new(),
            hud_rects: None,
        }
    }
    /// Returns `true` when there are no events to fuse.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_uses_kind_tag_and_tracks_round_trip() {
        let event: TelemetryEvent = serde_json::from_value(
            serde_json::json!({"kind": "down", "t": 1.5, "x": 0.25, "y": 0.5, "button": "left"}),
        )
        .expect("event");
        let json = serde_json::to_value(&event).expect("serialises");
        assert_eq!(json["kind"], "down");
        assert_eq!(json["button"], "left");
        let parsed: TelemetryEvent = serde_json::from_value(json).expect("deserialises");
        assert_eq!(parsed, event);
        let mut track = TelemetryTrack::new(TelemetrySource::Tab, 1920, 1080);
        track.events = serde_json::from_value(
            serde_json::json!([{"kind": "move", "t": 0.0, "x": 0.5, "y": 0.5}]),
        )
        .expect("events");
        track.hud_rects = Some(
            serde_json::from_value(
                serde_json::json!([{"t": 0.0, "x": 0.1, "y": 0.1, "w": 0.2, "h": 0.2}]),
            )
            .expect("rects"),
        );
        let json = serde_json::to_string(&track).expect("serialises");
        let parsed: TelemetryTrack = serde_json::from_str(&json).expect("deserialises");
        assert_eq!(parsed, track);
    }
}
