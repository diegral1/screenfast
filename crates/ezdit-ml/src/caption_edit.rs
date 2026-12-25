//! Non-destructive caption edits: retime text, split at a word boundary, merge blocks.
use crate::caption_layout::layout_lines;
use ezdit_core::CaptionId;
use ezdit_model::{Caption, CaptionWord, Extra};
const EDIT_MAX_CHARS: usize = 42;
const EDIT_MAX_LINES: usize = 2;
const MERGE_MAX_LINES: usize = 4;
fn words_to_caption_text(words: &[CaptionWord], max_lines: usize) -> String {
    if words.is_empty() {
        String::new()
    } else {
        layout_lines(words, EDIT_MAX_CHARS, max_lines).join("\n")
    }
}
/// Replaces the caption's text and spreads its existing duration across the new
pub fn edit_caption_text(caption: &Caption, new_text: &str) -> Caption {
    let tokens: Vec<&str> = new_text.split_whitespace().collect();
    let text = tokens.join(" ");
    let duration = (caption.end - caption.start).max(0.0);
    if tokens.is_empty() {
        return Caption {
            text: String::new(),
            words: Vec::new(),
            ..caption.clone()
        };
    }
    let total_weight: usize = tokens
        .iter()
        .map(|token| token.chars().count().max(1))
        .sum();
    let (mut words, mut cursor) = (Vec::with_capacity(tokens.len()), caption.start);
    for (index, token) in tokens.iter().enumerate() {
        let is_last = index + 1 == tokens.len();
        let slice = if is_last {
            caption.end - cursor
        } else {
            duration * token.chars().count().max(1) as f64 / total_weight as f64
        };
        let end = if is_last {
            caption.end
        } else {
            caption.end.min(cursor + slice)
        };
        words.push(CaptionWord {
            text: (*token).to_owned(),
            start: cursor,
            end: cursor.max(end),
        });
        cursor = end;
    }
    Caption {
        text,
        words,
        ..caption.clone()
    }
}
/// Splits a caption at a timeline time. The cut snaps to the first word whose
pub fn split_caption(caption: &Caption, at: f64) -> Vec<Caption> {
    if !at.is_finite() || at <= caption.start || at >= caption.end {
        return vec![caption.clone()];
    }
    let fallback = if caption.text.is_empty() {
        caption
            .words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        caption.text.clone()
    };
    let source = if caption.words.len() >= 2 {
        caption.clone()
    } else {
        edit_caption_text(caption, &fallback)
    };
    if source.words.len() < 2 {
        return vec![caption.clone()];
    }
    let index = source
        .words
        .iter()
        .position(|word| (word.start + word.end) / 2.0 >= at)
        .unwrap_or(source.words.len() - 1);
    if index == 0 {
        return vec![caption.clone()];
    }
    let make = |id: &str, start: f64, end: f64, words: Vec<CaptionWord>| Caption {
        id: CaptionId::from(id.to_owned()),
        start,
        end,
        text: words_to_caption_text(&words, EDIT_MAX_LINES),
        words,
        ..Caption::default()
    };
    let (before, after) = (
        source.words[..index].to_vec(),
        source.words[index..].to_vec(),
    );
    let boundary = after.first().map_or(caption.end, |word| word.start);
    vec![
        make(
            &format!("{}-a", caption.id.as_str()),
            caption.start,
            boundary,
            before,
        ),
        make(
            &format!("{}-b", caption.id.as_str()),
            boundary,
            caption.end,
            after,
        ),
    ]
}
/// Merges two adjacent captions into one block, sorted and re-laid out.
pub fn merge_captions(first: &Caption, second: &Caption) -> Caption {
    let mut words: Vec<CaptionWord> = first
        .words
        .iter()
        .chain(second.words.iter())
        .cloned()
        .collect();
    words.sort_by(|left, right| left.start.total_cmp(&right.start));
    let fallback = [first.text.trim(), second.text.trim()]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    Caption {
        id: first.id.clone(),
        start: first.start.min(second.start),
        end: first.end.max(second.end),
        text: if words.is_empty() {
            fallback
        } else {
            words_to_caption_text(&words, MERGE_MAX_LINES)
        },
        words,
        style: None,
        extra: Extra::new(),
    }
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::test_support::{assert_json_eq, golden, golden_case};
    use serde_json::Value;
    fn caption(id: &str, start: f64, end: f64, words: Vec<CaptionWord>) -> Caption {
        let text = words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        serde_json::from_value(
            serde_json::json!({"id": id, "start": start, "end": end, "text": text, "words": words}),
        )
        .expect("caption")
    }
    fn spoken(start: f64, texts: &[&str]) -> Vec<CaptionWord> {
        texts
            .iter()
            .enumerate()
            .map(|(i, t)| CaptionWord {
                text: (*t).to_owned(),
                start: start + i as f64,
                end: start + i as f64 + 1.0,
            })
            .collect()
    }
    fn assert_caption_eq(actual: &Caption, expected: &Value) {
        assert_json_eq(&serde_json::to_value(actual).expect("serialize"), expected);
    }
    #[test]
    fn golden_cases() {
        let fixture = golden("ml-captionEdit.json");
        let case = golden_case(&fixture, "editCaptionText");
        let original: Caption =
            serde_json::from_value(case["input"]["caption"].clone()).expect("caption");
        let texts = case["input"]["texts"].as_array().expect("texts");
        for (i, key) in ["edited", "normalized", "empty", "many"].iter().enumerate() {
            assert_caption_eq(
                &edit_caption_text(&original, texts[i].as_str().expect("text")),
                &case["output"][*key],
            );
        }
        assert_caption_eq(
            &edit_caption_text(&caption("c2", 5.0, 5.0, Vec::new()), "hello world"),
            &case["output"]["zeroLength"],
        );
        let case = golden_case(&fixture, "splitCaption");
        let four = caption(
            "c1",
            0.0,
            4.0,
            spoken(0.0, &["one", "two", "three", "four"]),
        );
        let output = &case["output"];
        assert_json_eq(
            &serde_json::to_value(split_caption(&four, 2.0)).expect("serialize"),
            &output["middle"],
        );
        for (i, at) in [0.0_f64, 4.0, f64::NAN].iter().enumerate() {
            assert_json_eq(
                &serde_json::to_value(split_caption(&four, *at)).expect("serialize"),
                &output["outside"][i],
            );
        }
        let solo = caption("solo", 0.0, 1.0, spoken(0.0, &["hello"]));
        assert_json_eq(
            &serde_json::to_value(split_caption(&solo, 0.5)).expect("serialize"),
            &output["single"],
        );
        let first = caption("a", 0.0, 2.0, spoken(0.0, &["one", "two"]));
        let second = caption("b", 2.0, 4.0, spoken(2.0, &["three"]));
        assert_caption_eq(
            &merge_captions(&first, &second),
            &golden_case(&fixture, "mergeCaptions")["output"],
        );
    }
}
