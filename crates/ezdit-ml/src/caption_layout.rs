//! Caption grouping, line wrapping and timeline layout. Groups words by character
use ezdit_core::CaptionId;
use ezdit_model::{Caption, CaptionWord};
use serde::{Deserialize, Serialize};
pub(crate) const DEFAULT_MAX_CHARS: usize = 42;
pub(crate) const DEFAULT_MAX_LINES: usize = 2;
pub(crate) const DEFAULT_MAX_DURATION: f64 = 6.0;
pub(crate) const DEFAULT_MIN_DURATION: f64 = 0.8;
pub(crate) const DEFAULT_MAX_GAP: f64 = 0.65;
pub(crate) const DEFAULT_ID_PREFIX: &str = "caption";
/// Partial overrides for [`CaptionLayoutOptions`]; `None` uses the default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CaptionLayoutOptions {
    /// Maximum characters per line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_chars: Option<usize>,
    /// Maximum lines per caption.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_lines: Option<usize>,
    /// Maximum caption duration in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_duration: Option<f64>,
    /// Minimum caption duration in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_duration: Option<f64>,
    /// Pause that starts a new caption, in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_gap: Option<f64>,
    /// Prefix for generated caption ids.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id_prefix: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CaptionLayout {
    pub(crate) max_chars: usize,
    pub(crate) max_lines: usize,
    pub(crate) max_duration: f64,
    pub(crate) min_duration: f64,
    pub(crate) max_gap: f64,
    pub(crate) id_prefix: String,
}
impl Default for CaptionLayout {
    fn default() -> Self {
        Self {
            max_chars: DEFAULT_MAX_CHARS,
            max_lines: DEFAULT_MAX_LINES,
            max_duration: DEFAULT_MAX_DURATION,
            min_duration: DEFAULT_MIN_DURATION,
            max_gap: DEFAULT_MAX_GAP,
            id_prefix: DEFAULT_ID_PREFIX.to_owned(),
        }
    }
}
impl CaptionLayoutOptions {
    pub(crate) fn resolve(&self) -> CaptionLayout {
        let defaults = CaptionLayout::default();
        CaptionLayout {
            max_chars: self.max_chars.unwrap_or(defaults.max_chars),
            max_lines: self.max_lines.unwrap_or(defaults.max_lines),
            max_duration: self.max_duration.unwrap_or(defaults.max_duration),
            min_duration: self.min_duration.unwrap_or(defaults.min_duration),
            max_gap: self.max_gap.unwrap_or(defaults.max_gap),
            id_prefix: self.id_prefix.clone().unwrap_or(defaults.id_prefix),
        }
    }
}
fn is_usable_word(word: &CaptionWord) -> bool {
    word.start.is_finite()
        && word.end.is_finite()
        && word.end > word.start
        && !word.text.trim().is_empty()
}
fn ends_sentence(text: &str) -> bool {
    let mut chars = text.trim().chars().rev();
    let Some(mut last) = chars.next() else {
        return false;
    };
    if matches!(last, '"' | '\'' | '”' | '’' | ')' | ']') {
        let Some(previous) = chars.next() else {
            return false;
        };
        last = previous;
    }
    matches!(last, '.' | '!' | '?' | '…')
}
pub(crate) fn layout_lines(
    words: &[CaptionWord],
    max_chars: usize,
    max_lines: usize,
) -> Vec<String> {
    let max_lines = max_lines.max(1);
    let (mut lines, mut current, mut current_chars) = (Vec::new(), String::new(), 0_usize);
    for word in words {
        let text = word.text.trim();
        if text.is_empty() {
            continue;
        }
        let text_chars = text.chars().count();
        if current.is_empty() {
            current = text.to_owned();
            current_chars = text_chars;
        } else if current_chars + 1 + text_chars <= max_chars {
            current.push(' ');
            current.push_str(text);
            current_chars += 1 + text_chars;
        } else if lines.len() + 1 < max_lines {
            lines.push(std::mem::take(&mut current));
            current = text.to_owned();
            current_chars = text_chars;
        } else {
            // Last allowed line: keep the remaining words rather than dropping them.
            current.push(' ');
            current.push_str(text);
            current_chars += 1 + text_chars;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}
pub(crate) fn group_caption_words(
    words: &[CaptionWord],
    options: &CaptionLayoutOptions,
) -> Vec<Vec<CaptionWord>> {
    let layout = options.resolve();
    let char_budget = layout.max_chars * layout.max_lines;
    let mut sorted: Vec<CaptionWord> = words
        .iter()
        .filter(|word| is_usable_word(word))
        .cloned()
        .collect();
    sorted.sort_by(|left, right| left.start.total_cmp(&right.start));
    let (mut groups, mut group, mut group_chars) = (Vec::new(), Vec::new(), 0_usize);
    for word in sorted {
        let trimmed_chars = word.text.trim().chars().count();
        let Some(previous) = group.last() else {
            group.push(word);
            group_chars = trimmed_chars;
            continue;
        };
        // Joined character count tracked incrementally instead of rebuilding the group text.
        let joined_chars = group_chars + 1 + trimmed_chars;
        let duration = word.end - group.first().map_or(word.start, |first| first.start);
        let breaks = word.start - previous.end > layout.max_gap
            || ends_sentence(&previous.text)
            || joined_chars > char_budget
            || duration > layout.max_duration;
        if breaks {
            groups.push(std::mem::take(&mut group));
            group_chars = trimmed_chars;
        } else {
            group_chars = joined_chars;
        }
        group.push(word);
    }
    if !group.is_empty() {
        groups.push(group);
    }
    groups
}
/// Turns Whisper words into editable schema captions. Every word keeps its own
pub fn layout_captions(words: &[CaptionWord], options: &CaptionLayoutOptions) -> Vec<Caption> {
    let layout = options.resolve();
    let mut captions: Vec<Caption> = group_caption_words(words, options)
        .into_iter()
        .enumerate()
        .map(|(index, group)| {
            let start = group.first().map_or(0.0, |first| first.start);
            let end = group.last().map_or(start, |last| last.end);
            Caption {
                id: CaptionId::from(format!("{}-{index}", layout.id_prefix)),
                start,
                end,
                text: layout_lines(&group, layout.max_chars, layout.max_lines).join("\n"),
                words: group,
                ..Caption::default()
            }
        })
        .collect();
    // Extend very short captions into the following pause without overlapping.
    for index in 0..captions.len() {
        let (caption_start, caption_end) = (captions[index].start, captions[index].end);
        let target = caption_start + layout.min_duration;
        let limit = captions
            .get(index + 1)
            .map_or(target, |next| (next.start - 0.02).max(caption_start));
        if caption_end < target {
            let candidate = target.min(limit);
            if candidate > caption_start {
                captions[index].end = candidate;
            }
        }
    }
    captions
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::test_support::{assert_json_eq, golden, golden_case};
    use serde_json::Value;
    fn word(text: &str, start: f64, end: f64) -> CaptionWord {
        serde_json::from_value(serde_json::json!({"text": text, "start": start, "end": end}))
            .expect("word")
    }
    fn seq(texts: &[&str]) -> Vec<CaptionWord> {
        texts
            .iter()
            .enumerate()
            .map(|(i, t)| word(t, i as f64 * 0.2, i as f64 * 0.2 + 0.2))
            .collect()
    }
    fn grouped(words: &[CaptionWord], options: &CaptionLayoutOptions, expected: &Value) {
        assert_json_eq(
            &serde_json::to_value(group_caption_words(words, options)).expect("serialize"),
            expected,
        );
    }
    #[test]
    fn golden_cases() {
        let fixture = golden("ml-captionLayout.json");
        let output = &golden_case(&fixture, "layoutLines")["output"];
        let wrapped: Vec<String> = output["wrapped"]
            .as_array()
            .expect("wrapped")
            .iter()
            .map(|v| v.as_str().expect("line").to_owned())
            .collect();
        assert_eq!(layout_lines(&seq(&["one", "two", "three"]), 7, 3), wrapped);
        assert_eq!(
            layout_lines(&seq(&["one", "two", "three", "four", "five"]), 7, 1),
            vec!["one two three four five"]
        );
        assert_eq!(
            layout_lines(&seq(&["supercalifragilistic"]), 5, 2),
            vec!["supercalifragilistic"]
        );
        assert_eq!(output["long"][0].as_str(), Some("supercalifragilistic"));
        let output = &golden_case(&fixture, "groupCaptionWords")["output"];
        let defaults = CaptionLayoutOptions::default();
        grouped(
            &[word("one", 0.0, 0.4), word("two", 1.6, 2.0)],
            &defaults,
            &output["pause"],
        );
        let sentence = vec![
            word("Hello", 0.0, 0.3),
            word("world.", 0.3, 0.8),
            word("Next", 0.9, 1.2),
            word("line", 1.2, 1.5),
        ];
        grouped(&sentence, &defaults, &output["punctuation"]);
        let chars = CaptionLayoutOptions {
            max_chars: Some(5),
            max_lines: Some(1),
            ..Default::default()
        };
        grouped(
            &seq(&["one", "two", "three", "four"]),
            &chars,
            &output["chars"],
        );
        let duration = CaptionLayoutOptions {
            max_duration: Some(2.5),
            ..Default::default()
        };
        grouped(
            &[
                word("slow", 0.0, 2.0),
                word("talker", 2.0, 4.0),
                word("here", 4.0, 5.0),
            ],
            &duration,
            &output["duration"],
        );
        grouped(
            &[
                word("second", 1.0, 1.5),
                word("   ", 1.6, 1.7),
                word("first", 0.0, 0.5),
                word("bad", 2.0, 1.0),
            ],
            &defaults,
            &output["sorted"],
        );
        let case = golden_case(&fixture, "layoutCaptions");
        let words: Vec<CaptionWord> =
            serde_json::from_value(case["input"]["words"].clone()).expect("words");
        let captions = layout_captions(&words, &CaptionLayoutOptions::default());
        assert_json_eq(
            &serde_json::to_value(&captions).expect("serialize"),
            &case["output"]["captions"],
        );
        let repeat: Vec<CaptionWord> =
            serde_json::from_value(case["input"]["repeat"].clone()).expect("repeat");
        let options = CaptionLayoutOptions {
            max_chars: Some(7),
            max_lines: Some(1),
            id_prefix: Some("cap".to_owned()),
            ..Default::default()
        };
        assert_json_eq(
            &serde_json::to_value(layout_captions(&repeat, &options)).expect("serialize"),
            &case["output"]["sentence"],
        );
        assert!(layout_captions(&[], &CaptionLayoutOptions::default()).is_empty());
    }
}
