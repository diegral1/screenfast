//! Caption style resolution and block layout (pure; measurement via caller callback).
use ezdit_model::{Caption, CaptionFont, CaptionPosition, CaptionWord};
use serde::Serialize;
use std::borrow::Cow;
pub(crate) const CAPTION_REFERENCE_WIDTH: f64 = 1920.0;
/// Default font size used when a caption has no style.
pub const DEFAULT_CAPTION_SIZE: f64 = 42.0;
pub(crate) const CAPTION_FONT_SANS: &str =
    "\"Geist\", ui-sans-serif, system-ui, -apple-system, \"Segoe UI\", sans-serif";
pub(crate) const CAPTION_FONT_SERIF: &str =
    "ui-serif, Georgia, Cambria, \"Times New Roman\", serif";
pub(crate) const CAPTION_FONT_MONO: &str =
    "\"Geist Mono\", ui-monospace, \"SF Mono\", SFMono-Regular, Menlo, monospace";
/// Generates a struct plus its `Default` impl; the caller gives every field a default value.
macro_rules! defaulted_struct {
    ($doc:literal #[derive($($d:meta),+)] $(#[$sa:meta])* $name:ident { $( $(#[$a:meta])* $f:ident: $t:ty = $v:expr ),+ $(,)? }) => {
        #[doc = $doc]
        #[derive($($d),+)]
        $(#[$sa])*
        pub struct $name { $( #[doc = stringify!($f)] $(#[$a])* pub $f: $t ),+ }
        impl Default for $name {
            fn default() -> Self { Self { $( $f: $v ),+ } }
        }
    };
}
defaulted_struct! { "Resolved caption typography for a concrete canvas." #[derive(Clone, Copy, Debug, PartialEq, Serialize)] #[serde(rename_all = "camelCase")] ResolvedCaptionStyle {
    font: CaptionFont = CaptionFont::Sans, size: f64 = DEFAULT_CAPTION_SIZE,
    position: CaptionPosition = CaptionPosition::Bottom, highlight_word: bool = true,
    font_family: &'static str = CAPTION_FONT_SANS, font_weight: u32 = 600,
    #[serde(skip_serializing_if = "Option::is_none")] text_color: Option<[f32; 4]> = None,
    #[serde(skip_serializing_if = "Option::is_none")] outline_color: Option<[f32; 4]> = None,
    #[serde(skip_serializing_if = "is_zero")] outline_width: f64 = 0.0,
    #[serde(skip_serializing_if = "Option::is_none")] background_color: Option<[f32; 4]> = None,
    #[serde(skip_serializing_if = "Option::is_none")] background_opacity: Option<f64> = None,
    #[serde(skip_serializing_if = "Option::is_none")] background_radius: Option<f64> = None,
    #[serde(skip_serializing_if = "Option::is_none")] highlight_color: Option<[f32; 4]> = None,
    margin: f64 = ezdit_model::DEFAULT_CAPTION_MARGIN
} }
fn is_zero(value: &f64) -> bool {
    *value == 0.0
}
fn parse_hex_color(value: &str) -> Option<[f32; 4]> {
    let hex = value.trim().strip_prefix('#')?;
    let expanded: String = match hex.len() {
        3 | 4 => hex.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => hex.to_owned(),
        _ => return None,
    };
    let channel = |index: usize| {
        u8::from_str_radix(expanded.get(index * 2..index * 2 + 2)?, 16)
            .ok()
            .map(|byte| f32::from(byte) / 255.0)
    };
    let alpha = if expanded.len() >= 8 {
        channel(3)?
    } else {
        1.0
    };
    Some([channel(0)?, channel(1)?, channel(2)?, alpha])
}
pub(crate) fn caption_font_stack(font: CaptionFont) -> &'static str {
    match font {
        CaptionFont::Sans => CAPTION_FONT_SANS,
        CaptionFont::Serif => CAPTION_FONT_SERIF,
        CaptionFont::Mono => CAPTION_FONT_MONO,
    }
}
fn caption_font_weight(font: CaptionFont) -> u32 {
    match font {
        CaptionFont::Sans | CaptionFont::Mono => 600,
        CaptionFont::Serif => 500,
    }
}
/// Resolves a caption's optional style into concrete layout values for the canvas width and caption scale.
pub fn resolve_caption_style(
    caption: &Caption,
    reference_width: f64,
    scale: f64,
) -> ResolvedCaptionStyle {
    let default_style = ezdit_model::CaptionStyle {
        size: DEFAULT_CAPTION_SIZE,
        ..ezdit_model::CaptionStyle::default()
    };
    let base = caption.style.as_ref().unwrap_or(&default_style);
    let width_scale = reference_width.max(0.01) / CAPTION_REFERENCE_WIDTH;
    let user_scale = crate::math::clamp(scale, 0.1, 4.0);
    let placement_scale = caption.placement().map_or(1.0, |placement| placement.scale);
    let px_scale = width_scale * user_scale * placement_scale;
    ResolvedCaptionStyle {
        font: base.font,
        size: (crate::math::clamp(base.size, 8.0, 400.0) * px_scale).max(6.0),
        position: base.position,
        highlight_word: base.highlight_word,
        font_family: caption_font_stack(base.font),
        font_weight: base
            .font_weight
            .filter(|weight| (100..=900).contains(weight))
            .unwrap_or_else(|| caption_font_weight(base.font)),
        text_color: base.text_color.as_deref().and_then(parse_hex_color),
        outline_color: base.outline_color.as_deref().and_then(parse_hex_color),
        outline_width: base
            .outline_width
            .filter(|width| width.is_finite())
            .map_or(0.0, |width| width.clamp(0.0, 64.0) * px_scale),
        background_color: base.background_color.as_deref().and_then(parse_hex_color),
        background_opacity: base
            .background_opacity
            .filter(|opacity| opacity.is_finite())
            .map(|opacity| opacity.clamp(0.0, 1.0)),
        background_radius: base
            .background_radius
            .filter(|radius| radius.is_finite())
            .map(|radius| radius.clamp(0.0, 4096.0) * px_scale),
        highlight_color: base.highlight_color.as_deref().and_then(parse_hex_color),
        margin: base.margin_value() * width_scale,
    }
}
/// CSS/Canvas font shorthand for a resolved caption style.
pub fn caption_font(style: &ResolvedCaptionStyle) -> String {
    format!(
        "{} {}px {}",
        style.font_weight, style.size, style.font_family
    )
}
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// A measured token inside a caption line.
pub struct CaptionToken {
    /// Display text of this token.
    pub text: String,
    /// Start timestamp in seconds.
    pub start: f64,
    /// End timestamp in seconds.
    pub end: f64,
    /// Word index in the parent caption.
    pub word_index: i32,
    /// Horizontal offset inside the line.
    pub x: f64,
    /// Measured token width in pixels.
    pub width: f64,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// One wrapped caption line.
pub struct CaptionLine {
    /// Tokens on this line.
    pub tokens: Vec<CaptionToken>,
    /// Total line width in pixels.
    pub width: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
/// A laid-out caption block, including the plate padding.
pub struct CaptionBlock {
    /// Source caption model.
    pub caption: Caption,
    /// Resolved typography style.
    pub style: ResolvedCaptionStyle,
    /// Wrapped caption lines.
    pub lines: Vec<CaptionLine>,
    /// Plate left coordinate.
    pub x: f64,
    /// Plate top coordinate.
    pub y: f64,
    /// Plate width in pixels.
    pub width: f64,
    /// Plate height in pixels.
    pub height: f64,
    /// Horizontal plate padding.
    pub padding_x: f64,
    /// Vertical plate padding.
    pub padding_y: f64,
    /// Line height in pixels.
    pub line_height: f64,
    /// Plate corner radius in pixels.
    pub radius: f64,
}
pub(crate) type CaptionMeasure<'a> = dyn Fn(&str, &ResolvedCaptionStyle) -> f64 + 'a;
#[allow(missing_docs)]
#[derive(Clone, Copy)]
/// Options for [`layout_caption_blocks`].
pub struct CaptionLayoutOptions<'a> {
    pub canvas_width: f64,
    pub canvas_height: f64,
    pub scale: f64,
    pub max_width_ratio: f64,
    pub safe_margin_x: f64,
    pub safe_margin_y: f64,
    pub max_lines: usize,
    pub measure_text: &'a CaptionMeasure<'a>,
}
impl<'a> CaptionLayoutOptions<'a> {
    /// Creates options with the reference defaults and a measurement callback.
    pub fn new(
        canvas_width: f64,
        canvas_height: f64,
        measure_text: &'a CaptionMeasure<'a>,
    ) -> Self {
        Self {
            canvas_width,
            canvas_height,
            scale: 1.0,
            max_width_ratio: 0.8,
            safe_margin_x: 0.06,
            safe_margin_y: 0.08,
            max_lines: 3,
            measure_text,
        }
    }
}
/// Captions visible at `time` (`start <= t < end`), in project order.
pub fn captions_at(captions: &[Caption], time: f64) -> Vec<&Caption> {
    captions
        .iter()
        .filter(|caption| time >= caption.start && time < caption.end)
        .collect()
}
/// First active caption, for callers that only need one.
pub fn caption_at(captions: &[Caption], time: f64) -> Option<&Caption> {
    captions
        .iter()
        .find(|caption| time >= caption.start && time < caption.end)
}
/// Index of the word being spoken at `time`, or `-1` between words (binary search over word starts, scanning back through overlaps so the earliest containing word wins).
pub fn active_word_index(caption: &Caption, time: f64) -> i32 {
    let words = &caption.words;
    let index = words.partition_point(|word| word.start <= time);
    if index == 0 {
        return -1;
    }
    let mut result = -1;
    let mut i = index - 1;
    loop {
        let word = &words[i];
        if word.start <= time && time < word.end {
            result = i as i32;
        }
        if i == 0 || words[i - 1].end <= time {
            break;
        }
        i -= 1;
    }
    result
}
/// Index of the word to paint in the karaoke highlight colour at `time` (`-1` when the toggle is off).
pub fn highlighted_word_index(caption: &Caption, time: f64, highlight_word: bool) -> i32 {
    if highlight_word {
        active_word_index(caption, time)
    } else {
        -1
    }
}
/// Entrance/exit alpha for one caption.
pub fn caption_fade_alpha(caption: &Caption, time: f64, fade: f64) -> f64 {
    if time < caption.start || time >= caption.end {
        return 0.0;
    }
    let duration = (caption.end - caption.start).max(0.0);
    if duration <= 0.0 {
        return 0.0;
    }
    let ramp = fade.clamp(0.0, duration * 0.5);
    if ramp <= 0.0001 {
        return 1.0;
    }
    let fade_in = crate::math::smoothstep(caption.start, caption.start + ramp, time);
    let fade_out = 1.0 - crate::math::smoothstep(caption.end - ramp, caption.end, time);
    crate::math::clamp(fade_in.min(fade_out), 0.0, 1.0)
}
/// Combined opacity for overlapping captions (the most transparent wins).
pub fn captions_opacity_at(captions: &[Caption], time: f64, fade: f64) -> f64 {
    captions.iter().fold(1.0, |opacity, caption| {
        opacity.min(caption_fade_alpha(caption, time, fade))
    })
}
fn fallback_text(caption: &Caption) -> Cow<'_, str> {
    if caption.text.trim().is_empty() {
        Cow::Owned(
            caption
                .words
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        )
    } else {
        Cow::Borrowed(&caption.text)
    }
}
struct RawToken {
    text: String,
    start: f64,
    end: f64,
    word_index: i32,
}
fn paragraph_tokens(caption: &Caption) -> Vec<Vec<RawToken>> {
    let text = fallback_text(caption);
    let mut word_cursor = 0usize;
    let mut paragraphs = Vec::new();
    for paragraph in text.split('\n') {
        let paragraph = paragraph.strip_suffix('\r').unwrap_or(paragraph);
        let mut tokens = Vec::new();
        for word in paragraph.split_whitespace() {
            let entry: Option<&CaptionWord> = caption.words.get(word_cursor);
            tokens.push(RawToken {
                text: word.to_owned(),
                start: entry.map_or(caption.start, |word| word.start),
                end: entry.map_or(caption.end, |word| word.end),
                word_index: if entry.is_some() {
                    word_cursor as i32
                } else {
                    -1
                },
            });
            if entry.is_some() {
                word_cursor += 1;
            }
        }
        if !tokens.is_empty() {
            paragraphs.push(tokens);
        }
    }
    paragraphs
}
fn append_token(line: &mut CaptionLine, token: RawToken, x: f64, width: f64) {
    line.tokens.push(CaptionToken {
        text: token.text,
        start: token.start,
        end: token.end,
        word_index: token.word_index,
        x,
        width,
    });
    line.width = x + width;
}
fn append_ellipsis(
    line: &mut CaptionLine,
    style: &ResolvedCaptionStyle,
    measure: &CaptionMeasure<'_>,
) {
    let width = measure("…", style);
    let space = if line.tokens.is_empty() {
        0.0
    } else {
        measure(" ", style)
    };
    let x = line.width + space;
    let end = line.tokens.last().map_or(0.0, |token| token.end);
    line.tokens.push(CaptionToken {
        text: "…".to_owned(),
        start: end,
        end,
        word_index: -1,
        x,
        width,
    });
    line.width = x + width;
}
/// Wraps one caption into at most `max_lines` measured lines, preserving word timings for karaoke.
pub fn layout_caption_lines(
    caption: &Caption,
    style: &ResolvedCaptionStyle,
    max_width: f64,
    measure_text: &CaptionMeasure<'_>,
    max_lines: usize,
) -> Vec<CaptionLine> {
    let limit = max_lines.max(1);
    let width_limit = max_width.max(1.0);
    let space_width = measure_text(" ", style);
    let mut lines: Vec<CaptionLine> = Vec::new();
    let mut line = CaptionLine::default();
    for paragraph in paragraph_tokens(caption) {
        for token in paragraph {
            let width = measure_text(&token.text, style);
            if !line.tokens.is_empty() && line.width + space_width + width > width_limit {
                lines.push(std::mem::take(&mut line));
            }
            let x = if line.tokens.is_empty() {
                0.0
            } else {
                line.width + space_width
            };
            append_token(&mut line, token, x, width);
        }
        if !line.tokens.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
    }
    if !line.tokens.is_empty() {
        lines.push(line);
    }
    if lines.len() > limit {
        lines.truncate(limit);
        if let Some(last) = lines.last_mut() {
            append_ellipsis(last, style, measure_text);
        }
    }
    lines
}
/// Lays out every active caption into non-overlapping blocks (anchor stacks in start order; dragged captions sit where dropped, clamped in safe margins).
pub fn layout_caption_blocks(
    captions: &[Caption],
    options: &CaptionLayoutOptions<'_>,
) -> Vec<CaptionBlock> {
    let canvas_width = options.canvas_width.max(1.0);
    let canvas_height = options.canvas_height.max(1.0);
    let safe_x = options.safe_margin_x.clamp(0.0, 0.45) * canvas_width;
    let safe_y = options.safe_margin_y.clamp(0.0, 0.45) * canvas_height;
    let max_width = (canvas_width * options.max_width_ratio.clamp(0.1, 1.0))
        .min(canvas_width - safe_x * 2.0)
        .max(1.0);
    let max_lines = options.max_lines.max(1);
    let measure = options.measure_text;
    let mut blocks: Vec<CaptionBlock> = Vec::new();
    for caption in captions {
        let style = resolve_caption_style(caption, canvas_width, options.scale);
        let padding_x = style.size * 0.55;
        let padding_y = style.size * 0.28;
        let line_height = style.size * 1.32;
        let lines = layout_caption_lines(
            caption,
            &style,
            max_width - padding_x * 2.0,
            measure,
            max_lines,
        );
        if lines.is_empty() {
            continue;
        }
        let width = max_width
            .min(lines.iter().fold(0.0f64, |acc, line| acc.max(line.width)) + style.size * 1.1);
        let height = lines.len() as f64 * line_height + padding_y * 2.0;
        blocks.push(CaptionBlock {
            caption: caption.clone(),
            style,
            lines,
            x: 0.0,
            y: 0.0,
            width,
            height,
            padding_x,
            padding_y,
            line_height,
            radius: style
                .background_radius
                .unwrap_or_else(|| (style.size * 0.55).min(height * 0.4)),
        });
    }
    for block in &mut blocks {
        if let Some(placement) = block.caption.placement() {
            let min_x = safe_x.min((canvas_width - block.width).max(0.0));
            let max_x = (canvas_width - safe_x - block.width).max(min_x);
            let min_y = safe_y.min((canvas_height - block.height).max(0.0));
            let max_y = (canvas_height - safe_y - block.height).max(min_y);
            block.x = (placement.x * canvas_width - block.width / 2.0).clamp(min_x, max_x);
            block.y = (placement.y * canvas_height - block.height / 2.0).clamp(min_y, max_y);
        }
    }
    let mut rows: [Vec<usize>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (index, block) in blocks.iter().enumerate() {
        if block.caption.placement().is_none() {
            let row = (block.style.position.align_y() * 2.0).round() as usize;
            rows[row.min(2)].push(index);
        }
    }
    for (row, indices) in rows.iter_mut().enumerate() {
        if indices.is_empty() {
            continue;
        }
        indices.sort_by(|a, b| {
            blocks[*a]
                .caption
                .start
                .total_cmp(&blocks[*b].caption.start)
                .then(blocks[*a].caption.end.total_cmp(&blocks[*b].caption.end))
        });
        let gap = (canvas_height * 0.012).max(0.0);
        let total: f64 = indices
            .iter()
            .map(|index| blocks[*index].height)
            .sum::<f64>()
            + gap * (indices.len().saturating_sub(1)) as f64;
        let edge_inset_y = match row {
            0 => blocks[indices[0]].style.margin,
            2 => indices
                .last()
                .map_or(0.0, |&index| blocks[index].style.margin),
            _ => 0.0,
        }
        .clamp(0.0, canvas_height);
        let mut y = match row {
            0 => edge_inset_y,
            1 => ((canvas_height - total) / 2.0).max(0.0),
            _ => (canvas_height - edge_inset_y - total).max(0.0),
        };
        for index in indices.iter() {
            let block = &mut blocks[*index];
            let inset_x = block.style.margin.clamp(0.0, canvas_width);
            block.x = crate::math::anchored_x(
                canvas_width,
                block.width,
                block.style.position.align_x(),
                inset_x,
            );
            block.y = y;
            y += block.height + gap;
        }
    }
    blocks
}
/// Font shorthand for a block, used by the Canvas2D rasteriser.
pub fn caption_block_font(block: &CaptionBlock) -> String {
    caption_font(&block.style)
}
#[cfg(test)]
mod tests {
    use super::*;
    use ezdit_model::{CaptionStyle, CaptionWord};
    fn word(text: &str, start: f64, end: f64) -> CaptionWord {
        serde_json::from_value(serde_json::json!({"text": text, "start": start, "end": end}))
            .expect("word")
    }
    fn caption(style: Option<CaptionStyle>) -> Caption {
        serde_json::from_value(serde_json::json!({"id": "cap-1", "start": 0.0, "end": 2.0, "text": "one two", "words": [word("one", 0.0, 1.0), word("two", 1.0, 2.0)], "style": style})).expect("caption")
    }
    fn with_margin(position: CaptionPosition, margin: Option<f64>) -> Caption {
        caption(Some(CaptionStyle {
            position,
            margin,
            ..CaptionStyle::default()
        }))
    }
    fn layout_one(caption: &Caption) -> CaptionBlock {
        let measure = |text: &str, style: &ResolvedCaptionStyle| {
            text.chars().count() as f64 * style.size * 0.5
        };
        let options = CaptionLayoutOptions::new(1920.0, 1080.0, &measure);
        layout_caption_blocks(std::slice::from_ref(caption), &options)
            .into_iter()
            .next()
            .expect("one block")
    }
    #[test]
    fn caption_style_and_margin_cases() {
        assert!(ResolvedCaptionStyle::default().highlight_word);
        assert!(resolve_caption_style(&caption(None), 1920.0, 1.0).highlight_word);
        for (highlight, time, expected) in [
            (true, 0.5, 0),
            (false, 0.5, -1),
            (false, 1.5, -1),
            (true, 1.5, 1),
        ] {
            let cap = caption(Some(CaptionStyle {
                highlight_word: highlight,
                ..CaptionStyle::default()
            }));
            let resolved = resolve_caption_style(&cap, 1920.0, 1.0);
            assert_eq!(resolved.highlight_word, highlight);
            assert_eq!(
                highlighted_word_index(&cap, time, resolved.highlight_word),
                expected
            );
        }
        let resolve = resolve_caption_style;
        let unstyled = caption(None);
        assert_eq!(resolve(&unstyled, 1920.0, 1.0).margin, 48.0);
        assert_eq!(resolve(&unstyled, 960.0, 1.0).margin, 24.0);
        for (margin, scale) in [(200.0, 2.0), (999.0, 1.0)] {
            let got = resolve(
                &with_margin(CaptionPosition::Bottom, Some(margin)),
                1920.0,
                scale,
            );
            assert_eq!(got.margin, 200.0);
        }
        let close = layout_one(&with_margin(CaptionPosition::Bottom, Some(0.0)));
        let far = layout_one(&with_margin(CaptionPosition::Bottom, Some(200.0)));
        assert!((close.y + close.height - 1080.0).abs() < 1e-9);
        assert!((far.y + far.height - 880.0).abs() < 1e-9);
        assert_eq!(close.x, far.x);
        let corner = layout_one(&with_margin(CaptionPosition::TopLeft, Some(150.0)));
        assert_eq!((corner.x, corner.y), (150.0, 150.0));
        let corner = layout_one(&with_margin(CaptionPosition::BottomRight, Some(60.0)));
        assert!((corner.x + corner.width - 1860.0).abs() < 1e-9);
        assert!((corner.y + corner.height - 1020.0).abs() < 1e-9);
        let mid = layout_one(&with_margin(CaptionPosition::MiddleLeft, Some(90.0)));
        assert_eq!(mid.x, 90.0);
        assert!((mid.y + mid.height / 2.0 - 540.0).abs() < 1e-9);
        let small = layout_one(&with_margin(CaptionPosition::Middle, Some(0.0)));
        let large = layout_one(&with_margin(CaptionPosition::Middle, Some(200.0)));
        assert_eq!((small.x, small.y), (large.x, large.y));
        assert!((small.x + small.width / 2.0 - 960.0).abs() < 1e-9);
        assert!((small.y + small.height / 2.0 - 540.0).abs() < 1e-9);
    }
}
