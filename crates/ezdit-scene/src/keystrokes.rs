//! Keystroke overlay math: style resolution, glyph spacing and chip layout.
pub use ezdit_core::KeyLabelOs;
use ezdit_model::{KeystrokeChip, KeystrokeOverlayStyle, KeystrokePosition};
use serde::Serialize;
/// Overlay sizes are authored against the 1080p reference width.
pub const KEYSTROKE_REFERENCE_WIDTH: f64 = 1920.0;
/// Monospace stack used by the keystroke chips.
pub const KEYSTROKE_FONT_STACK: &str =
    "\"Geist Mono\", ui-monospace, \"SF Mono\", SFMono-Regular, Menlo, monospace";
/// Default chip opacity when the overlay style does not set one.
pub const DEFAULT_KEYSTROKE_OPACITY: f64 = 0.92;
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// Resolved keystroke overlay style for a concrete canvas width.
pub struct ResolvedKeystrokeStyle {
    #[serde(serialize_with = "serialize_position")]
    /// Anchor position on screen.
    pub position: KeystrokePosition,
    /// Scaled font size in pixels.
    pub size: f64,
    /// Overlay opacity in `0..=1`.
    pub opacity: f64,
    /// Edge margin in pixels.
    pub margin: f64,
}
fn serialize_position<S>(position: &KeystrokePosition, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str(keystroke_position_str(*position))
}
pub(crate) fn keystroke_position_str(position: KeystrokePosition) -> &'static str {
    use KeystrokePosition::*;
    const TABLE: [(KeystrokePosition, &str); 9] = [
        (BottomLeft, "bottom-left"),
        (BottomCenter, "bottom-center"),
        (BottomRight, "bottom-right"),
        (TopLeft, "top-left"),
        (TopRight, "top-right"),
        (TopCenter, "top-center"),
        (MiddleLeft, "middle-left"),
        (MiddleCenter, "middle-center"),
        (MiddleRight, "middle-right"),
    ];
    TABLE
        .iter()
        .find(|(p, _)| *p == position)
        .map_or("", |(_, s)| s)
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// Graphite & Bone chip palette.
pub struct KeystrokeTheme {
    /// Primary key text color.
    pub text: &'static str,
    /// Secondary/muted text color.
    pub muted: &'static str,
    /// Chip plate fill color.
    pub plate: &'static str,
    /// Chip plate border stroke color.
    pub plate_stroke: &'static str,
}
/// Default keystroke chip theme.
pub const DEFAULT_KEYSTROKE_THEME: KeystrokeTheme = KeystrokeTheme {
    text: "#f2efe9",
    muted: "#ada79d",
    plate: "rgba(8, 8, 7, 0.74)",
    plate_stroke: "rgba(233, 228, 216, 0.14)",
};
/// Resolves the authored overlay style for a concrete canvas width.
pub fn resolve_keystroke_style(
    style: Option<&KeystrokeOverlayStyle>,
    reference_width: f64,
) -> ResolvedKeystrokeStyle {
    let scale = reference_width.max(0.01) / KEYSTROKE_REFERENCE_WIDTH;
    let size = style.map_or(30.0, |style| style.size);
    let opacity = style.map_or(DEFAULT_KEYSTROKE_OPACITY, |style| style.opacity);
    let margin = style.map_or(ezdit_model::DEFAULT_KEYSTROKE_MARGIN, |style| {
        style.margin_value()
    });
    ResolvedKeystrokeStyle {
        position: style.map_or(KeystrokePosition::BottomLeft, |style| style.position),
        size: (crate::math::clamp(size, 10.0, 120.0) * scale).max(6.0),
        opacity: crate::math::clamp(opacity, 0.0, 1.0),
        margin: margin * scale,
    }
}
/// Canvas font shorthand for a resolved overlay style.
pub fn keystroke_font(style: &ResolvedKeystrokeStyle) -> String {
    format!("500 {}px {}", style.size, KEYSTROKE_FONT_STACK)
}
fn is_modifier_glyph(character: char) -> bool {
    matches!(character, '⌘' | '⌃' | '⌥' | '⇧' | '⌫' | '⏎')
}
/// Spaces out modifier glyphs so a shortcut reads as separate keys: `⌘K` becomes `⌘ K`.
pub fn display_keystroke_text(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(text.len());
    let mut previous: Option<char> = None;
    for character in text.chars() {
        if let Some(previous) = previous
            && !out.ends_with(' ')
            && character != ' '
            && (is_modifier_glyph(previous) || is_modifier_glyph(character))
        {
            out.push(' ');
        }
        out.push(character);
        previous = Some(character);
    }
    out
}
fn modifier_label(token: &str, os: KeyLabelOs) -> Option<&'static str> {
    match token.trim().to_ascii_lowercase().as_str() {
        "ctrl" | "control" | "⌃" => Some(os.ctrl()),
        "shift" | "⇧" => Some(os.shift()),
        "alt" | "option" | "opt" | "⌥" => Some(os.alt()),
        "meta" | "super" | "win" | "windows" | "cmd" | "command" | "⌘" => Some(os.meta()),
        _ => None,
    }
}
/// Rewrites a keystroke label for one OS: `Meta+Alt+Tab` becomes `⌘ ⌥ Tab` on macOS,
pub fn format_keystroke_text(text: &str, os: KeyLabelOs) -> String {
    if text.is_empty() {
        return String::new();
    }
    let chunks: Vec<&str> = if text.contains('+') {
        text.split('+').collect()
    } else {
        vec![text]
    };
    let mut tokens: Vec<String> = Vec::new();
    for chunk in chunks {
        for word in chunk.split_whitespace() {
            let mut buffer = String::new();
            for character in word.chars() {
                if matches!(character, '⌘' | '⌃' | '⌥' | '⇧') {
                    if !buffer.is_empty() {
                        tokens.push(std::mem::take(&mut buffer));
                    }
                    tokens.push(character.to_string());
                } else {
                    buffer.push(character);
                }
            }
            if !buffer.is_empty() {
                tokens.push(buffer);
            }
        }
    }
    let mapped: Vec<String> = tokens
        .into_iter()
        .map(|token| modifier_label(&token, os).map_or(token, str::to_owned))
        .collect();
    mapped.join(if os == KeyLabelOs::MacOs { " " } else { "+" })
}
/// Chips visible at `time` (`start <= t < end`).
pub fn active_keystrokes(blocks: &[KeystrokeChip], time: f64) -> Vec<&KeystrokeChip> {
    blocks
        .iter()
        .filter(|block| time >= block.start && time < block.end)
        .collect()
}
fn edge_alpha(start: f64, end: f64, time: f64, fade: f64) -> f64 {
    let span = (end - start).max(0.001);
    let edge = fade.clamp(0.001, span / 2.0);
    if time < start + edge {
        crate::math::clamp((time - start) / edge, 0.0, 1.0)
    } else if time > end - edge {
        crate::math::clamp((end - time) / edge, 0.0, 1.0)
    } else {
        1.0
    }
}
/// Smallest edge fade of the active chips; `1` when nothing is visible.
pub fn keystrokes_opacity_at(blocks: &[KeystrokeChip], time: f64, fade: f64) -> f64 {
    blocks
        .iter()
        .filter(|block| time >= block.start && time < block.end)
        .fold(1.0, |opacity, block| {
            opacity.min(edge_alpha(block.start, block.end, time, fade))
        })
}
pub(crate) type KeystrokeMeasure<'a> = dyn Fn(&str) -> f64 + 'a;
#[derive(Clone, Debug, PartialEq)]
/// One laid-out chip.
pub struct KeystrokeChipLayout<'a> {
    /// Backing keystroke chip model.
    pub block: &'a KeystrokeChip,
    /// Formatted display text.
    pub text: String,
    /// Left coordinate in pixels.
    pub x: f64,
    /// Top coordinate in pixels.
    pub y: f64,
    /// Chip width in pixels.
    pub width: f64,
    /// Chip height in pixels.
    pub height: f64,
    /// Font size in pixels.
    pub font_size: f64,
    /// Horizontal inner padding in pixels.
    pub padding_x: f64,
    /// Vertical inner padding in pixels.
    pub padding_y: f64,
    /// Corner radius in pixels.
    pub radius: f64,
}
#[allow(missing_docs)]
/// Options for [`layout_keystroke_chips`].
pub struct KeystrokeLayoutOptions<'a> {
    pub canvas_width: f64,
    pub canvas_height: f64,
    pub scale: f64,
    pub max_chips: usize,
    pub margin_x: f64,
    pub margin_y: f64,
    pub max_width_ratio: f64,
    pub measure_text: &'a KeystrokeMeasure<'a>,
}
impl<'a> KeystrokeLayoutOptions<'a> {
    /// Creates options with the reference defaults and a measurement callback.
    pub fn new(
        canvas_width: f64,
        canvas_height: f64,
        measure_text: &'a KeystrokeMeasure<'a>,
    ) -> Self {
        Self {
            canvas_width,
            canvas_height,
            scale: 1.0,
            max_chips: 3,
            margin_x: 0.06,
            margin_y: 0.08,
            max_width_ratio: 0.46,
            measure_text,
        }
    }
}
fn truncate(text: &str, max_width: f64, measure: &KeystrokeMeasure<'_>) -> String {
    if measure(text) <= max_width {
        return text.to_owned();
    }
    let ellipsis_width = measure("…");
    let chars: Vec<char> = text.chars().collect();
    let (mut low, mut high) = (0usize, chars.len());
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        let candidate: String = chars[..middle].iter().collect();
        if measure(&candidate) + ellipsis_width <= max_width {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    format!(
        "{}{}",
        chars[..low].iter().collect::<String>().trim_end(),
        "…"
    )
}
/// Lays out the visible chips (bottom anchors stack upward newest-first, top anchors downward; dragged chips sit at their drop point).
pub fn layout_keystroke_chips<'a>(
    blocks: &'a [KeystrokeChip],
    style: &ResolvedKeystrokeStyle,
    options: &KeystrokeLayoutOptions<'_>,
) -> Vec<KeystrokeChipLayout<'a>> {
    if blocks.is_empty() {
        return Vec::new();
    }
    let canvas_width = options.canvas_width.max(1.0);
    let canvas_height = options.canvas_height.max(1.0);
    let scale = if options.scale > 0.0 {
        options.scale
    } else {
        1.0
    };
    let font_size = (style.size * scale).max(6.0);
    let geom = |size: f64| {
        let (px, py) = (size * 0.62, size * 0.3);
        let h = size + py * 2.0;
        (px, py, h, (size * 0.34).min(h / 2.0))
    };
    let (padding_x, padding_y, height, radius) = geom(font_size);
    let gap = font_size * 0.34;
    let margin_x = options.margin_x.clamp(0.0, 0.45) * canvas_width;
    let margin_y = options.margin_y.clamp(0.0, 0.45) * canvas_height;
    let max_chip_width =
        (font_size * 4.0).max(options.max_width_ratio.clamp(0.1, 1.0) * canvas_width);
    let measure = options.measure_text;
    let mut recent: Vec<&KeystrokeChip> = blocks.iter().collect();
    recent.sort_by(|a, b| a.start.total_cmp(&b.start));
    let recent: Vec<&KeystrokeChip> =
        recent.split_off(recent.len().saturating_sub(options.max_chips.max(1)));
    let (align_x, align_y) = (style.position.align_x(), style.position.align_y());
    let stack_total = recent.len() as f64 * height + recent.len().saturating_sub(1) as f64 * gap;
    let middle_start = ((canvas_height - stack_total) / 2.0).max(0.0);
    let (edge_x, edge_y) = (
        style.margin.clamp(0.0, canvas_width),
        style.margin.clamp(0.0, canvas_height),
    );
    let mut chips = Vec::with_capacity(recent.len());
    for (index, block) in recent.iter().rev().enumerate() {
        if let Some(placement) = block.placement() {
            let scaled_size = (font_size * placement.scale).max(6.0);
            let (scaled_padding_x, scaled_padding_y, scaled_height, scaled_radius) =
                geom(scaled_size);
            let scaled_max_width =
                (scaled_size * 4.0).max(options.max_width_ratio.clamp(0.1, 1.0) * canvas_width);
            let text = truncate(
                &display_keystroke_text(&block.text),
                scaled_max_width - scaled_padding_x * 2.0,
                measure,
            );
            let width = scaled_max_width.min(measure(&text) + scaled_padding_x * 2.0);
            let min_x = margin_x.min((canvas_width - width).max(0.0));
            let max_x = (canvas_width - margin_x - width).max(min_x);
            let min_y = margin_y.min((canvas_height - scaled_height).max(0.0));
            let max_y = (canvas_height - margin_y - scaled_height).max(min_y);
            let x = (placement.x * canvas_width - width / 2.0).clamp(min_x, max_x);
            let y = (placement.y * canvas_height - scaled_height / 2.0).clamp(min_y, max_y);
            chips.push(KeystrokeChipLayout {
                block,
                text,
                x,
                y,
                width,
                height: scaled_height,
                font_size: scaled_size,
                padding_x: scaled_padding_x,
                padding_y: scaled_padding_y,
                radius: scaled_radius,
            });
            continue;
        }
        let text = truncate(
            &display_keystroke_text(&block.text),
            max_chip_width - padding_x * 2.0,
            measure,
        );
        let width = max_chip_width.min(measure(&text) + padding_x * 2.0);
        let x = crate::math::anchored_x(canvas_width, width, align_x, edge_x);
        let offset = index as f64 * (height + gap);
        let y = if align_y < 0.25 {
            edge_y + offset
        } else if (align_y - 0.5).abs() < 0.01 {
            middle_start + offset
        } else {
            (canvas_height - edge_y - height - offset).max(0.0)
        };
        chips.push(KeystrokeChipLayout {
            block,
            text,
            x,
            y,
            width,
            height,
            font_size,
            padding_x,
            padding_y,
            radius,
        });
    }
    chips
}
#[cfg(test)]
mod tests {
    use super::*;
    fn chip(id: &str, start: f64) -> KeystrokeChip {
        serde_json::from_value(serde_json::json!({"id": id, "start": start, "end": start + 0.5, "text": "Enter", "kind": "key", "keys": ["Enter"], "keyCount": 1})).expect("chip")
    }
    fn rect(position: KeystrokePosition, margin: f64) -> (f64, f64, f64, f64) {
        let overlay: KeystrokeOverlayStyle = serde_json::from_value(serde_json::json!({"enabled": true, "position": position, "size": 30.0, "opacity": 0.92, "margin": margin})).expect("style");
        let style = resolve_keystroke_style(Some(&overlay), 1920.0);
        let measure = |text: &str| text.chars().count() as f64 * style.size * 0.62;
        let options = KeystrokeLayoutOptions::new(1920.0, 1080.0, &measure);
        let chips = [chip("a", 0.0)];
        let laid = layout_keystroke_chips(&chips, &style, &options);
        (laid[0].x, laid[0].y, laid[0].width, laid[0].height)
    }
    #[test]
    fn keystroke_label_and_margin_cases() {
        let f = format_keystroke_text;
        for (os, ctrl, shift, alt, meta) in [
            (KeyLabelOs::MacOs, "⌃", "⇧", "⌥", "⌘"),
            (KeyLabelOs::Linux, "Ctrl", "Shift", "Alt", "Super"),
            (KeyLabelOs::Windows, "Ctrl", "Shift", "Alt", "Win"),
        ] {
            let combo = |a: &str, b: &str, key: &str| {
                if os == KeyLabelOs::MacOs {
                    format!("{a} {b} {key}")
                } else {
                    format!("{a}+{b}+{key}")
                }
            };
            assert_eq!(f("Ctrl+Shift+P", os), combo(ctrl, shift, "P"));
            assert_eq!(f("Meta+Alt+Tab", os), combo(meta, alt, "Tab"));
            let f4 = if os == KeyLabelOs::MacOs {
                format!("{alt} F4")
            } else {
                format!("{alt}+F4")
            };
            assert_eq!(f("Alt+F4", os), f4);
            assert_eq!(f("Meta", os), meta);
            assert_eq!(f("Alt", os), alt);
            assert_eq!(f("Control", os), ctrl);
            assert_eq!(f("Shift", os), shift);
        }
        let f = format_keystroke_text;
        assert_eq!(f("⌘⇧P", KeyLabelOs::MacOs), "⌘ ⇧ P");
        assert_eq!(f("⌘⇧P", KeyLabelOs::Linux), "Super+Shift+P");
        assert_eq!(f("⌘⇧P", KeyLabelOs::Windows), "Win+Shift+P");
        assert_eq!(resolve_keystroke_style(None, 1920.0).margin, 32.0);
        assert_eq!(resolve_keystroke_style(None, 960.0).margin, 16.0);
        let (x, y, _, h) = rect(KeystrokePosition::BottomLeft, 0.0);
        assert_eq!(x, 0.0);
        assert!((y + h - 1080.0).abs() < 1e-9);
        let (x, y, _, h) = rect(KeystrokePosition::BottomLeft, 200.0);
        assert_eq!(x, 200.0);
        assert!((y + h - 880.0).abs() < 1e-9);
        let (x, y, w, _) = rect(KeystrokePosition::TopRight, 50.0);
        assert!((x + w - 1870.0).abs() < 1e-9);
        assert_eq!(y, 50.0);
        let a = rect(KeystrokePosition::MiddleCenter, 0.0);
        let b = rect(KeystrokePosition::MiddleCenter, 200.0);
        assert_eq!((a.0, a.1), (b.0, b.1));
        let overlay: KeystrokeOverlayStyle = serde_json::from_value(serde_json::json!({"enabled": true, "position": "bottomLeft", "size": 30.0, "opacity": 0.92, "margin": 999.0})).expect("style");
        let style = resolve_keystroke_style(Some(&overlay), 1920.0);
        assert_eq!(style.margin, 200.0);
        assert!(matches!(
            KeyLabelOs::current(),
            KeyLabelOs::MacOs | KeyLabelOs::Linux | KeyLabelOs::Windows
        ));
    }
}
