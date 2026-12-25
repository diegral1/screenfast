//! Whisper chunk cleanup and word helpers: turn the raw ASR stream (annotation
use ezdit_model::CaptionWord;
use serde::{Deserialize, Serialize};
/// One raw chunk from the ASR runtime.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawTranscriptChunk {
    /// Untrimmed chunk text.
    pub text: String,
    /// Optional `[start, end]` in seconds.
    #[serde(default)]
    pub timestamp: Option<[Option<f64>; 2]>,
}
pub(crate) fn is_speech_word(text: &str) -> bool {
    let trimmed = text.trim();
    !(trimmed.is_empty()
        || (trimmed.len() >= 4 && trimmed.starts_with("<|") && trimmed.ends_with("|>"))
        || is_sound_tag(trimmed))
}
fn is_sound_tag(text: &str) -> bool {
    let bytes = text.as_bytes();
    let (Some(&first), Some(&last)) = (bytes.first(), bytes.last()) else {
        return false;
    };
    let closer = matches!((first, last), (b'[', b']') | (b'(', b')'));
    if !closer || bytes.len() < 3 {
        return false;
    }
    let inner = &text[1..text.len() - 1];
    ["blank_audio", "music", "applause", "laughter", "inaudible"]
        .iter()
        .any(|tag| inner.eq_ignore_ascii_case(tag))
}
/// Estimates a plausible word duration when the runtime reports no timings.
pub fn estimate_word_duration(text: &str) -> f64 {
    let letters = text.chars().filter(|ch| !ch.is_whitespace()).count();
    (0.08 * letters as f64 + 0.08).clamp(0.18, 1.2)
}
/// Converts raw chunks into schema words, applying an offset and filling missing
pub fn normalize_word_chunks(
    chunks: &[RawTranscriptChunk],
    offset_seconds: f64,
) -> Vec<CaptionWord> {
    let mut words = Vec::with_capacity(chunks.len());
    let mut cursor = offset_seconds;
    for chunk in chunks {
        let text = chunk.text.trim();
        if !is_speech_word(text) {
            continue;
        }
        let raw_start = chunk.timestamp.and_then(|timestamp| timestamp[0]);
        let raw_end = chunk.timestamp.and_then(|timestamp| timestamp[1]);
        let start = cursor.max(offset_seconds + raw_start.unwrap_or(cursor - offset_seconds));
        let end = (start + 0.02).max(offset_seconds + raw_end.unwrap_or(start - offset_seconds));
        words.push(CaptionWord {
            text: text.to_owned(),
            start,
            end,
        });
        cursor = end;
    }
    words
}
fn normalize_text(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|ch| ch.is_alphanumeric() || *ch == '\'')
        .collect()
}
/// Drops the duplicate head of a chunk that overlaps the tail of the previous one.
pub fn merge_overlap_words(
    existing: &[CaptionWord],
    incoming: &[CaptionWord],
    overlap_start: f64,
    overlap_end: f64,
) -> Vec<CaptionWord> {
    if existing.is_empty() {
        return incoming.to_vec();
    }
    // Normalise the recent head once instead of per incoming word.
    let recent: Vec<(String, f64)> = existing
        .iter()
        .filter(|word| word.start >= overlap_start - 0.25)
        .map(|word| (normalize_text(&word.text), word.start))
        .collect();
    let mut result = Vec::with_capacity(incoming.len());
    for word in incoming {
        let duplicate = word.start <= overlap_end && {
            let key = normalize_text(&word.text);
            recent
                .iter()
                .any(|(candidate, start)| *candidate == key && (start - word.start).abs() < 0.4)
        };
        if !duplicate {
            result.push(word.clone());
        }
    }
    result
}
/// Joins words back into one display string.
pub fn words_to_text(words: &[CaptionWord]) -> String {
    words
        .iter()
        .map(|w| w.text.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::test_support::{assert_json_eq, golden, golden_case};
    use serde_json::Value;
    fn w(text: &str, start: f64, end: f64) -> CaptionWord {
        CaptionWord {
            text: text.to_owned(),
            start,
            end,
        }
    }
    fn chunk(text: &str, timestamp: Option<[Option<f64>; 2]>) -> RawTranscriptChunk {
        RawTranscriptChunk {
            text: text.to_owned(),
            timestamp,
        }
    }
    fn check_words(words: Vec<CaptionWord>, expected: &Value) {
        assert_json_eq(&serde_json::to_value(words).expect("serialize"), expected);
    }
    #[test]
    fn golden_cases() {
        let fixture = golden("ml-transcript.json");
        let case = golden_case(&fixture, "isSpeechWord");
        for (input, expected) in case["input"]
            .as_array()
            .expect("inputs")
            .iter()
            .zip(case["output"].as_array().expect("outputs"))
        {
            assert_eq!(
                is_speech_word(input.as_str().expect("text")),
                expected.as_bool().expect("bool"),
                "{input:?}"
            );
        }
        let input = &golden_case(&fixture, "normalizeWordChunks")["input"];
        let output = &golden_case(&fixture, "normalizeWordChunks")["output"];
        let chunks: Vec<RawTranscriptChunk> =
            serde_json::from_value(input["chunks"].clone()).expect("chunks");
        let actual = serde_json::to_value(normalize_word_chunks(
            &chunks,
            input["offset"].as_f64().expect("offset"),
        ))
        .expect("serialize");
        assert_json_eq(&actual, &output["offset"]);
        let partial = normalize_word_chunks(
            &[
                chunk("one", Some([Some(0.0), None])),
                chunk("two", None),
                chunk("three", Some([None, Some(0.9)])),
            ],
            0.0,
        );
        check_words(partial, &output["partial"]);
        let filtered = normalize_word_chunks(
            &[
                chunk("   ", None),
                chunk("<|nospeech|>", Some([Some(0.0), Some(1.0)])),
                chunk("word", Some([Some(1.0), Some(1.2)])),
            ],
            0.0,
        );
        check_words(filtered, &output["filtered"]);
        let output = &golden_case(&fixture, "mergeOverlapWords")["output"];
        let existing = vec![w("hello", 28.0, 28.4), w("world", 28.4, 29.0)];
        let incoming = vec![w("Hello", 28.1, 28.5), w("again", 29.1, 29.6)];
        check_words(
            merge_overlap_words(&existing, &incoming, 28.0, 30.0),
            &output["merged"],
        );
        let hello = [w("hello", 28.0, 28.4)];
        let yellow = [w("yellow", 28.1, 28.5)];
        check_words(
            merge_overlap_words(&hello, &yellow, 28.0, 30.0),
            &output["different"],
        );
        check_words(
            merge_overlap_words(&[], &[w("hello", 0.0, 0.4)], 0.0, 2.0),
            &output["none"],
        );
        let output = &golden_case(&fixture, "text")["output"];
        assert_eq!(
            words_to_text(&[w(" Hello ", 0.0, 0.3), w("world", 0.3, 0.6)]),
            output["wordsToText"].as_str().expect("text")
        );
        let durations = output["durations"].as_array().expect("durations");
        for (text, expected) in [
            ("a", durations[0].as_f64().expect("d")),
            (&"a".repeat(100), durations[1].as_f64().expect("d")),
            ("hello world", durations[2].as_f64().expect("d")),
        ] {
            let actual = estimate_word_duration(text);
            assert!(
                (actual - expected).abs() <= 1e-9,
                "expected {expected}, got {actual}"
            );
        }
    }
}
