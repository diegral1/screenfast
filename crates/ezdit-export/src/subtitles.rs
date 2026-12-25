//! Pure SRT / WebVTT sidecar generation from project captions.
use ezdit_model::Caption;
value_struct! {
    SubtitleCue; "One timed subtitle cue in output-timeline seconds.";
    #[derive(Clone, Debug, PartialEq)];
    "Cue start in output seconds." start: f64;
    "Cue end in output seconds." end: f64;
    "Cue text (trimmed; internal newlines preserved)." text: String;
}
/// Projects captions into `[range_start, range_end]`, clamped, relative, sorted.
pub fn project_captions(
    captions: &[Caption],
    range_start: f64,
    range_end: f64,
) -> Vec<SubtitleCue> {
    let start = if range_start.is_finite() {
        range_start.max(0.0)
    } else {
        0.0
    };
    let end = if range_end.is_finite() {
        range_end.max(start)
    } else {
        start
    };
    let duration = end - start;
    let mut cues = Vec::new();
    for caption in captions {
        if !caption.start.is_finite() || !caption.end.is_finite() {
            continue;
        }
        let text = caption.text.trim();
        let (cue_start, cue_end) = (
            (caption.start - start).clamp(0.0, duration),
            (caption.end - start).clamp(0.0, duration),
        );
        if text.is_empty() || cue_end <= cue_start {
            continue;
        }
        cues.push(SubtitleCue {
            start: cue_start,
            end: cue_end,
            text: text.to_owned(),
        });
    }
    cues.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.end.total_cmp(&b.end))
    });
    cues
}
fn timestamp_parts(seconds: f64) -> (u64, u64, u64, u64) {
    let total_ms = if seconds.is_finite() && seconds > 0.0 {
        (seconds * 1000.0).round() as u64
    } else {
        0
    };
    let total_seconds = total_ms / 1000;
    (
        total_seconds / 3600,
        (total_seconds / 60) % 60,
        total_seconds % 60,
        total_ms % 1000,
    )
}
fn format_timestamp(seconds: f64, separator: char) -> String {
    let (h, m, s, ms) = timestamp_parts(seconds);
    format!("{h:02}:{m:02}:{s:02}{separator}{ms:03}")
}
fn render_cues(cues: &[SubtitleCue], numbered: bool, separator: char) -> String {
    let mut out = String::from(if numbered { "" } else { "WEBVTT\n\n" });
    for (index, cue) in cues.iter().enumerate() {
        if numbered {
            out.push_str(&format!("{}\n", index + 1));
        }
        out.push_str(&format!(
            "{} --> {}\n{}\n\n",
            format_timestamp(cue.start, separator),
            format_timestamp(cue.end, separator),
            cue.text
        ));
    }
    out
}
/// Renders cues in SubRip (`.srt`) format. Empty input yields an empty string.
pub fn to_srt(cues: &[SubtitleCue]) -> String {
    render_cues(cues, true, ',')
}
/// Renders cues in WebVTT (`.vtt`) format. Empty input yields just the header.
pub fn to_vtt(cues: &[SubtitleCue]) -> String {
    render_cues(cues, false, '.')
}
#[cfg(test)]
mod tests {
    use super::*;
    use ezdit_core::CaptionId;
    fn caption(start: f64, end: f64, text: &str) -> Caption {
        Caption {
            id: CaptionId::from(format!("c-{start}-{end}-{text}")),
            start,
            end,
            text: text.to_owned(),
            ..Caption::default()
        }
    }
    #[test]
    fn timestamps_format_and_round() {
        for (seconds, srt, vtt) in [
            (0.0, "00:00:00,000", "00:00:00.000"),
            (1.5, "00:00:01,500", ""),
            (3661.234, "01:01:01,234", ""),
            (61.9996, "00:01:02,000", ""),
            (-3.0, "00:00:00,000", ""),
            (2.05, "", "00:00:02.050"),
        ] {
            if !srt.is_empty() {
                assert_eq!(format_timestamp(seconds, ','), srt);
            }
            if !vtt.is_empty() {
                assert_eq!(format_timestamp(seconds, '.'), vtt);
            }
        }

        let pair = [
            caption(2.0, 3.5, "Second cue"),
            caption(0.5, 1.5, "First cue"),
        ];
        let cues = project_captions(&pair, 0.0, 10.0);
        assert_eq!(
            to_srt(&cues),
            "1\n00:00:00,500 --> 00:00:01,500\nFirst cue\n\n2\n00:00:02,000 --> 00:00:03,500\nSecond cue\n\n"
        );
        let cues = project_captions(&[caption(0.25, 1.0, "Hello")], 0.0, 5.0);
        assert_eq!(
            to_vtt(&cues),
            "WEBVTT\n\n00:00:00.250 --> 00:00:01.000\nHello\n\n"
        );

        let captions = vec![
            caption(0.0, 12.0, "Spans the trimmed range"),
            caption(20.0, 21.0, "Outside"),
            caption(10.0, 11.0, "Inside"),
        ];
        let cues = project_captions(&captions, 10.0, 13.0);
        assert_eq!(cues.len(), 2);
        assert_eq!((cues[0].start, cues[0].end), (0.0, 1.0));
        assert_eq!(cues[0].text, "Inside");
        assert_eq!((cues[1].start, cues[1].end), (0.0, 2.0));
        assert_eq!(cues[1].text, "Spans the trimmed range");

        let captions = vec![
            caption(0.0, 1.0, "   "),
            caption(2.0, 2.0, "Zero length"),
            caption(3.0, 2.0, "Backwards"),
            caption(f64::NAN, 4.0, "NaN"),
        ];
        let cues = project_captions(&captions, 0.0, 10.0);
        assert!(cues.is_empty());
        assert_eq!(to_srt(&cues), "");
        assert_eq!(to_vtt(&cues), "WEBVTT\n\n");
    }
}
