use ezdit_core::KeyModifiers;
use ezdit_model::{
    BlurBlock, BlurFollowMode, CameraFocusSegment, Caption, CaptionStyle, CaptionWord, Extra,
    GradientPreset, KeystrokeChip, KeystrokeKind, KeystrokeOverlayStyle, Project, ZoomEase,
    ZoomFocus, ZoomSegment, ZoomSpotlight,
};
pub(crate) const DEFAULT_LAYER_RADIUS: f64 = 18.0;
pub(crate) const MIN_CAPTION_DURATION: f64 = 0.1;
pub(crate) const MAX_CAPTION_DURATION: f64 = 120.0;
pub(crate) const ZOOM_MIN: f64 = 1.0;
pub(crate) const ZOOM_MAX: f64 = 5.0;
pub(crate) const ZOOM_DEFAULT_SCALE: f64 = 1.25;
pub(crate) const ZOOM_DEFAULT_LEAD_IN: f64 = 1.2;
pub(crate) const ZOOM_DEFAULT_TAIL: f64 = 1.4;
pub(crate) const ZOOM_DEFAULT_DURATION: f64 = 4.0;
pub(crate) const DEFAULT_CAPTION_DURATION: f64 = 2.0;
pub(crate) const DEFAULT_CAMERA_FOCUS_DURATION: f64 = ezdit_model::DEFAULT_CAMERA_FOCUS_DURATION;
pub(crate) const DEFAULT_CAPTION_SIZE: f64 = 42.0;
const EPSILON: f64 = 1e-6;
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}
fn finite(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}
fn start100(value: f64) -> f64 {
    ((finite(value, 0.0) * 100.0).round() / 100.0).max(0.0)
}
fn new_id<I>() -> I
where
    I: for<'a> From<&'a str>,
{
    let fresh = ezdit_model::fresh_id();
    I::from(fresh.as_str())
}
pub(crate) fn default_spotlight() -> ZoomSpotlight {
    ZoomSpotlight {
        enabled: false,
        dim: 0.5,
        radius: 0.32,
        feather: 0.3,
    }
}
pub(crate) fn default_keystroke_style() -> KeystrokeOverlayStyle {
    KeystrokeOverlayStyle::default()
}
pub(crate) fn resolve_caption_style(caption: &Caption) -> CaptionStyle {
    caption.style.clone().unwrap_or(CaptionStyle {
        size: DEFAULT_CAPTION_SIZE,
        ..CaptionStyle::default()
    })
}
pub(crate) fn global_caption_style(project: &Project) -> CaptionStyle {
    if let Some(style) = project.caption_style() {
        return style;
    }
    let first = project
        .captions
        .iter()
        .min_by(|a, b| a.start.total_cmp(&b.start));
    if let Some(caption) = first {
        return resolve_caption_style(caption);
    }
    CaptionStyle {
        size: DEFAULT_CAPTION_SIZE,
        ..CaptionStyle::default()
    }
}
fn spread_words(words: &[CaptionWord], start: f64, end: f64) -> Vec<CaptionWord> {
    let span = end - start;
    let slice = span / words.len() as f64;
    words
        .iter()
        .enumerate()
        .map(|(index, word)| CaptionWord {
            text: word.text.clone(),
            start: start + slice * index as f64,
            end: start + slice * (index + 1) as f64,
        })
        .collect()
}
fn scale_words(words: &[CaptionWord], from: (f64, f64), to: (f64, f64)) -> Vec<CaptionWord> {
    if words.is_empty() {
        return Vec::new();
    }
    let from_span = from.1 - from.0;
    let to_span = to.1 - to.0;
    if from_span <= EPSILON {
        return spread_words(words, to.0, to.1);
    }
    let ratio = to_span / from_span;
    let mut cursor = to.0;
    words
        .iter()
        .map(|word| {
            let start = clamp(to.0 + (word.start - from.0) * ratio, cursor, to.1);
            let end = clamp(to.0 + (word.end - from.0) * ratio, start, to.1);
            cursor = end;
            CaptionWord {
                text: word.text.clone(),
                start,
                end,
            }
        })
        .collect()
}
pub(crate) fn create_caption(start: f64) -> Caption {
    let start = start100(start);
    Caption {
        id: new_id(),
        start,
        end: start + DEFAULT_CAPTION_DURATION,
        text: "New caption".to_owned(),
        words: Vec::new(),
        style: None,
        extra: Extra::new(),
    }
}
pub(crate) fn retext_caption(caption: &Caption, text: &str) -> Caption {
    if caption.text == text {
        return caption.clone();
    }
    let mut next = caption.clone();
    next.text = text.to_owned();
    if !caption.words.is_empty() {
        let tokens: Vec<&str> = text.split_whitespace().collect();
        if tokens.is_empty() {
            next.words = Vec::new();
        } else {
            let span = (caption.end - caption.start).max(MIN_CAPTION_DURATION);
            let slice = span / tokens.len() as f64;
            next.words = tokens
                .into_iter()
                .enumerate()
                .map(|(index, word)| CaptionWord {
                    text: word.to_owned(),
                    start: caption.start + slice * index as f64,
                    end: caption.start + slice * (index + 1) as f64,
                })
                .collect();
        }
    }
    next
}
pub(crate) fn retime_caption(caption: &Caption, start: f64, end: f64) -> Caption {
    let next_start = finite(start, caption.start).max(0.0);
    let requested = finite(end, caption.end);
    let next_end = clamp(
        (next_start + MIN_CAPTION_DURATION).max(requested),
        next_start + MIN_CAPTION_DURATION,
        next_start + MAX_CAPTION_DURATION,
    );
    if (next_start - caption.start).abs() < EPSILON && (next_end - caption.end).abs() < EPSILON {
        return caption.clone();
    }
    let mut next = caption.clone();
    next.start = next_start;
    next.end = next_end;
    next.words = scale_words(
        &caption.words,
        (caption.start, caption.end),
        (next_start, next_end),
    );
    next
}
pub(crate) fn create_camera_focus_segment(start: f64) -> CameraFocusSegment {
    let start = start100(start);
    let end = ((start + DEFAULT_CAMERA_FOCUS_DURATION) * 100.0).round() / 100.0;
    CameraFocusSegment {
        id: new_id(),
        start,
        end,
        transition_in: ezdit_model::DEFAULT_CAMERA_FOCUS_TRANSITION,
        transition_out: ezdit_model::DEFAULT_CAMERA_FOCUS_TRANSITION,
        extra: Extra::new(),
    }
}
pub(crate) fn create_zoom_segment(time: f64, duration: f64, scale: f64) -> ZoomSegment {
    let start = start100(time);
    let end = ((start + duration.max(0.4)) * 100.0).round() / 100.0;
    ZoomSegment {
        id: new_id(),
        start,
        end,
        scale: clamp(finite(scale, ZOOM_DEFAULT_SCALE), ZOOM_MIN, ZOOM_MAX),
        focus: ZoomFocus::default(),
        spotlight: Some(default_spotlight()),
        ease: Some(ZoomEase::Spring),
        effect: None,
        ramp_in: Some(ZOOM_DEFAULT_LEAD_IN),
        ramp_out: Some(ZOOM_DEFAULT_TAIL),
        clicks: None,
        focus_width: None,
        focus_height: None,
        extra: Extra::new(),
    }
}
pub(crate) fn create_blur_block(start: f64) -> BlurBlock {
    let start = finite(start, 0.0).max(0.0);
    BlurBlock {
        id: new_id(),
        start,
        duration: 3.0,
        x: 0.5,
        y: 0.5,
        width: 0.28,
        height: 0.22,
        rotation: 0.0,
        strength: 0.85,
        feather: 0.12,
        radius: Some(0.22),
        follow: BlurFollowMode::Fixed,
        fade: None,
        extra: Extra::new(),
    }
}
pub(crate) fn create_keystroke(start: f64) -> KeystrokeChip {
    let start = finite(start, 0.0).max(0.0);
    KeystrokeChip {
        id: new_id(),
        start,
        end: start + 1.2,
        text: "Enter".to_owned(),
        kind: KeystrokeKind::Key,
        keys: vec!["Enter".to_owned()],
        modifiers: KeyModifiers::default(),
        key_count: 1,
        extra: Extra::new(),
    }
}
pub(crate) fn retext_keystroke(chip: &KeystrokeChip, text: &str) -> KeystrokeChip {
    if chip.text == text {
        return chip.clone();
    }
    let mut next = chip.clone();
    next.text = text.to_owned();
    let mut keys: Vec<String> = text
        .split('+')
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect();
    if keys.is_empty() && !text.is_empty() {
        keys.push(text.to_owned());
    }
    next.key_count = keys.len().max(1) as u32;
    next.keys = keys;
    next
}
pub(crate) struct BackgroundPreset {
    pub(crate) name: &'static str,
    pub(crate) from: &'static str,
    pub(crate) to: &'static str,
    pub(crate) angle: f64,
    pub(crate) motion: Option<GradientPreset>,
}
use ezdit_model::GradientPreset::{Aurora, Mesh, Plasma, Silk, Sunset, Waves};
const fn bg(
    name: &'static str,
    from: &'static str,
    to: &'static str,
    angle: f64,
    motion: Option<GradientPreset>,
) -> BackgroundPreset {
    BackgroundPreset {
        name,
        from,
        to,
        angle,
        motion,
    }
}
pub(crate) const BACKGROUND_PRESETS: &[BackgroundPreset] = &[
    bg("Sage", "#0e2a24", "#070b12", 135.0, None),
    bg("Aurora Veil", "#083344", "#7c3aed", 120.0, Some(Aurora)),
    bg("Sunset Coral", "#831843", "#f97316", 135.0, Some(Sunset)),
    bg("Electric Cobalt", "#172554", "#06b6d4", 145.0, Some(Waves)),
    bg("Obsidian Ember", "#292524", "#b45309", 150.0, Some(Plasma)),
    bg("Emerald Mesh", "#022c22", "#10b981", 135.0, Some(Mesh)),
    bg("Orchid Silk", "#3b0764", "#db2777", 120.0, Some(Silk)),
    bg("Midnight", "#0b1e3a", "#1e3a8a", 160.0, None),
    bg("Graphite", "#111827", "#374151", 135.0, None),
];
