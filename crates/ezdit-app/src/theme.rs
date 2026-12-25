use rune::{Color, color::hex};
use std::sync::LazyLock;
fn css(value: &str) -> Color {
    hex(value).unwrap_or_default()
}
macro_rules! palette_fields {
    ($($doc:literal $name:ident = $hex:literal),+ $(,)?) => {
        #[doc = "Every colour the shell uses, resolved once (mirrors the PWA `@theme` tokens)."]
        #[derive(Clone, Copy, Debug)]
        pub(crate) struct Palette {
            $(#[doc = $doc] pub $name: Color,)+
            pub(crate) video_lanes: [Color; 4],
            pub(crate) video_accents: [Color; 4],
            pub(crate) audio_lanes: [Color; 4],
            pub(crate) audio_accents: [Color; 4],
        }
        pub(crate) static PALETTE: LazyLock<Palette> = LazyLock::new(|| Palette {
            $($name: css($hex),)+
            video_lanes: [css("#172b63"), css("#073b2f"), css("#06374a"), css("#2a2160")],
            video_accents: [css("#5b9dff"), css("#2fe0a5"), css("#38d9f5"), css("#9a8cff")],
            audio_lanes: [css("#3a1a63"), css("#5e2a05"), css("#5e1224"), css("#2e4a07")],
            audio_accents: [css("#c77dff"), css("#ff9e45"), css("#ff6b7a"), css("#a3e635")],
        });
    };
}
palette_fields! {
    "App background." canvas = "#080807", "A panel below the header." surface = "#0c0c0b",
    "Header, rail and status bar." panel = "#10100f",
    "A raised panel section." panel_raised = "#151513",
    "Hovered rows and pressed toggles." raised = "#1b1b18", "Hover wash." hover = "#22221f",
    "Floating surfaces." overlay = "#262521", "Input fields." field = "#0a0a09",
    "Sunken wells." sunken = "#090908",
    "Scrim behind dialogs." scrim = "#050504cc", "Default hairline." line = "#ffffff0f",
    "Emphasised divider." line_strong = "#ffffff1c", "Control outline." line_control = "#6b6459",
    "Accent-tinted divider." line_accent = "#a9bcc93d", "Primary text." ink = "#f2efe9",
    "Secondary text." muted = "#ada79d", "Tertiary text." faint = "#827c72",
    "Disabled text and icons." ghost = "#5a544b", "Primary action fill." bone = "#e9e4d8",
    "Primary action hover." bone_hover = "#f4f0e6", "Text on bone." bone_ink = "#141310",
    "Steel signal (selection, focus, links)." steel = "#a9bcc9",
    "Steel highlight." steel_bright = "#c4d4de", "Steel dim." steel_dim = "#8598a6",
    "Text on steel." steel_ink = "#0b1014", "Soft steel wash." steel_soft = "#a9bcc91f",
    "Destructive signal." danger = "#c97a6b", "Destructive text on dark." danger_ink = "#e0a396",
    "Soft destructive wash." danger_soft = "#c97a6b1f",
    "Recording / warning signal." warning = "#c9a25f",
    "Soft warning wash." warning_soft = "#c9a25f1f", "Success signal." success = "#8fae96",
    "Soft success wash." success_soft = "#8fae961f", "Informational signal." info = "#93a9b8",
    "Webcam track lane fill." lane_webcam = "#073b2f",
    "Caption lane fill." lane_caption = "#0b364e", "Zoom lane fill." lane_zoom = "#574006",
    "Blur / effects lane fill." lane_blur = "#57091d",
    "Keystroke lane fill." lane_keys = "#0a4a2a", "SFX lane fill." lane_sfx = "#5c0e44",
    "Webcam clip accent." accent_webcam = "#2fe0a5",
    "Caption accent." accent_caption = "#7dd3fc",
    "Zoom accent." accent_zoom = "#ffcf3f", "Blur / effects accent." accent_blur = "#ff3355",
    "Keystroke accent." accent_keys = "#63f2b3", "SFX accent." accent_sfx = "#ff4fd8",
}
pub(crate) fn palette() -> &'static Palette {
    &PALETTE
}
fn track_pair(lanes: &[Color; 4], accents: &[Color; 4], index: usize) -> (Color, Color) {
    let slot = index % lanes.len();
    (lanes[slot], accents[slot])
}
pub(crate) fn video_track_color(index: usize) -> (Color, Color) {
    let p = palette();
    track_pair(&p.video_lanes, &p.video_accents, index)
}
pub(crate) fn audio_track_color(index: usize) -> (Color, Color) {
    let p = palette();
    track_pair(&p.audio_lanes, &p.audio_accents, index)
}
macro_rules! lane_pair {
    ($($name:ident => $lane:ident / $accent:ident),+ $(,)?) => {
        $(
            pub(crate) fn $name() -> (Color, Color) {
                let p = palette();
                (p.$lane, p.$accent)
            }
        )+
    };
}
lane_pair! {
    sfx_color => lane_sfx / accent_sfx, zoom_color => lane_zoom / accent_zoom,
    blur_color => lane_blur / accent_blur, camera_focus_color => lane_webcam / accent_webcam,
    caption_color => lane_caption / accent_caption, keys_color => lane_keys / accent_keys,
}
pub(crate) mod metrics {
    macro_rules! metrics {
        ($($doc:literal $name:ident = $val:literal),+ $(,)?) => { $(#[doc = $doc] pub(crate) const $name: f32 = $val;)+ };
    }
    metrics! {
        "Header height." HEADER_H = 48.0, "Status bar height." STATUS_H = 24.0,
        "Collapsed panel rail width." RAIL_W = 40.0,
        "The vertical icon rail that switches the consolidated options panel." ICON_RAIL_W = 68.0,
        "Consolidated left options panel default width." MEDIA_W = 360.0,
        "Consolidated left options panel minimum width." MEDIA_MIN = 300.0,
        "Consolidated left options panel maximum width." MEDIA_MAX = 460.0,
        "Timeline default height." TIMELINE_H = 304.0,
        "Timeline minimum height." TIMELINE_MIN = 168.0,
        "Timeline maximum height." TIMELINE_MAX = 520.0,
    }
}
pub(crate) mod motion {
    use rune::Spring;
    pub(crate) const CONTROL: Spring = Spring::new(0.2, 0.0);
    pub(crate) const OVERLAY: Spring = Spring::new(0.26, 0.12);
}
