//! Keystroke chips from key events; the smart filter keeps only combos, command keys and isolated presses.
use crate::types::{
    clamp, find_clip, is_modifier_key, source_to_timeline, strip_by_prefixes, window_of,
};
use ezdit_core::{KeyLabelOs, KeyModifiers, KeystrokeId, TelemetryEvent, TelemetryTrack};
use ezdit_model::{Clip, KeystrokeChip, KeystrokeKind, Project};
use std::borrow::Cow;
fn format_id_prefix(prefix: &str, clip_id: &str) -> String {
    format!("{prefix}-{clip_id}-")
}
/// Shortest keystroke block the schema accepts, seconds.
pub const MIN_KEYSTROKE_DURATION: f64 = 0.15;
pub(crate) const SMART_ISOLATED_QUIET_SECS: f64 = 0.45;
pub(crate) const SMART_BURST_WINDOW_SECS: f64 = 1.5;
pub(crate) const SMART_BURST_MIN_KEYS: usize = 3;
value_struct! {
    KeystrokeOptions; "Tuning for [`build_keystroke_chips`]."; default;
    #[derive(Clone, Debug, PartialEq)];
    "Consecutive printable keys closer than this merge into one chip, seconds." merge_gap: f64 = 0.8;
    "Keep a typing chip visible this long after its last key, seconds." typing_hold: f64 = 0.3;
    "Shortcut display time, seconds." shortcut_hold: f64 = 1.4;
    "Named-key display time, seconds." key_hold: f64 = 0.9;
    "Drop plain typing chips entirely (privacy / cleaner demo)." hide_typing: bool = false;
    "Hard cap on returned chips. Shortcuts win, then named keys, then typing." max_chips: usize = 12;
    "Longest merged typing text before a new chip starts." max_typing_length: usize = 32;
    "Label modifier keys as glyphs instead of words." modifier_glyphs: bool = false;
    "OS whose modifier names are shown." label_os: KeyLabelOs = KeyLabelOs::current();
    "Smart hotkey filter: never render regular typing prose. Modifier combos and special command keys always pass; bare single-character keys pass only as isolated shortcut presses (see [`build_keystroke_chips`])." smart_filter: bool = true;
}
value_struct! {
    KeystrokeGenerateOptions; "Options for [`plan_keystroke_blocks`]."; default;
    #[derive(Clone, Copy, Debug, PartialEq)];
    "Show modifier glyphs (`⌘ K`) instead of words (`Cmd+K`)." glyphs: bool = true;
    "OS whose modifier names are shown." label_os: KeyLabelOs = KeyLabelOs::current();
    "Drop plain typing chips and keep shortcuts/named keys only." hide_typing: bool = false;
    "Cap on generated blocks." max_chips: usize = 400;
    "Replace blocks previously generated for this clip." replace_existing: bool = true;
    "Smart hotkey filter (see [`KeystrokeOptions::smart_filter`])." smart_filter: bool = true;
}
value_struct! {
    KeystrokeGenerateResult; "Result of applying or clearing generated keystroke blocks.";
    #[derive(Clone, Debug)];
    "The updated project." project: Project; "Number of blocks added." added: usize;
    "Number of blocks removed." removed: usize;
}
struct TypingDraft<'a> {
    start: f64,
    last: f64,
    chars: Vec<&'a str>,
    modifiers: KeyModifiers,
}
fn is_printable(key: &str) -> bool {
    key.encode_utf16().count() == 1 && key != "\u{0}"
}
fn is_command_key(key: &str, code: &str) -> bool {
    fn is_function_key(value: &str) -> bool {
        value
            .strip_prefix('F')
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
            && value[1..]
                .parse::<u32>()
                .is_ok_and(|number| (1..=12).contains(&number))
    }
    is_function_key(key)
        || is_function_key(code)
        || matches!(key, "Escape" | "Esc" | "PrintScreen" | "Delete" | "Insert")
        || matches!(code, "PrintScreen" | "Delete" | "Insert")
}
fn is_bare_alphanumeric(key: &str, modifiers: &KeyModifiers) -> bool {
    !modifiers.ctrl
        && !modifiers.meta
        && !modifiers.alt
        && key.chars().count() == 1
        && key.chars().next().is_some_and(|c| c.is_alphanumeric())
}
fn key_presses(track: &TelemetryTrack) -> Vec<&TelemetryEvent> {
    let mut presses = Vec::with_capacity(track.events.len().min(1 << 15));
    let mut last_key = "";
    let mut last_time = f64::NEG_INFINITY;
    for event in &track.events {
        let TelemetryEvent::Key { t, key, down, .. } = event else {
            continue;
        };
        if !*down || !t.is_finite() {
            continue;
        }
        if key == last_key && *t - last_time < 0.05 {
            continue;
        }
        last_key = key;
        last_time = *t;
        if !is_modifier_key(key) {
            presses.push(event);
        }
    }
    presses
}
fn bare_alphanumeric_times(presses: &[&TelemetryEvent]) -> Vec<f64> {
    let mut times: Vec<f64> = Vec::with_capacity(presses.len());
    times.extend(presses.iter().filter_map(|event| {
        let TelemetryEvent::Key {
            t, key, modifiers, ..
        } = event
        else {
            return None;
        };
        is_bare_alphanumeric(key, modifiers).then_some(*t)
    }));
    times.sort_unstable_by(f64::total_cmp);
    times
}
fn burst_prefix_max(alphanumeric_times: &[f64]) -> Vec<(f64, f64)> {
    let mut bursts = Vec::with_capacity(
        alphanumeric_times
            .len()
            .saturating_sub(SMART_BURST_MIN_KEYS - 1),
    );
    let mut widest = f64::NEG_INFINITY;
    for window in alphanumeric_times.windows(SMART_BURST_MIN_KEYS) {
        if window[SMART_BURST_MIN_KEYS - 1] - window[0] <= SMART_BURST_WINDOW_SECS {
            widest = widest.max(window[SMART_BURST_MIN_KEYS - 1]);
            bursts.push((window[0], widest));
        }
    }
    bursts
}
fn is_isolated_bare_press(t: f64, alphanumeric_times: &[f64], bursts: &[(f64, f64)]) -> bool {
    let before = alphanumeric_times.partition_point(|&time| time < t);
    let after = alphanumeric_times.partition_point(|&time| time <= t);
    let prev_far = before == 0
        || alphanumeric_times
            .get(before - 1)
            .is_some_and(|&p| t - p >= SMART_ISOLATED_QUIET_SECS);
    let next_far = alphanumeric_times
        .get(after)
        .is_none_or(|&n| n - t >= SMART_ISOLATED_QUIET_SECS);
    // `bursts` carries prefix-max ends: the widest reach of bursts starting at or before `t`.
    let started = bursts.partition_point(|&(start, _)| start <= t);
    prev_far && next_far && (started == 0 || bursts[started - 1].1 < t)
}
fn named_key(key: &str) -> Option<&str> {
    Some(match key {
        "Enter" | "Backspace" | "Delete" | "Tab" | "Home" | "End" | "PageUp" | "PageDown"
        | "Insert" | "Pause" => key,
        "Escape" => "Esc",
        "ArrowUp" => "↑",
        "ArrowDown" => "↓",
        "ArrowLeft" => "←",
        "ArrowRight" => "→",
        "ContextMenu" => "Menu",
        "PrintScreen" => "Print",
        "ScrollLock" => "Scroll",
        "CapsLock" => "Caps",
        "NumLock" => "Num",
        _ => return None,
    })
}
fn upper_cow(s: &str) -> Cow<'_, str> {
    if s.bytes().all(|b| b.is_ascii() && !b.is_ascii_lowercase()) {
        return Cow::Borrowed(s);
    }
    if let [b] = s.as_bytes() {
        return Cow::Owned(String::from(char::from(b - 32)));
    }
    Cow::Owned(s.to_uppercase())
}
fn key_label<'a>(key: &'a str, code: &'a str, upper: bool) -> Cow<'a, str> {
    if key == " " {
        return Cow::Borrowed("Space");
    }
    if let Some(named) = named_key(key) {
        return Cow::Borrowed(named);
    }
    if key.encode_utf16().count() == 1 {
        return if upper {
            upper_cow(key)
        } else {
            Cow::Borrowed(key)
        };
    }
    // Fallback for media keys / IME descriptions: prefer the physical code.
    let one = |s: &str, digit: bool| {
        s.len() == 1
            && if digit {
                s.as_bytes()[0].is_ascii_digit()
            } else {
                s.as_bytes()[0].is_ascii_uppercase()
            }
    };
    let from_code = code
        .strip_prefix("Key")
        .filter(|rest| one(rest, false))
        .or_else(|| code.strip_prefix("Digit").filter(|rest| one(rest, true)));
    if let Some(rest) = from_code {
        return if upper {
            upper_cow(rest)
        } else {
            Cow::Borrowed(rest)
        };
    }
    Cow::Owned(key.chars().take(8).collect())
}
fn modifier_sep(glyphs: bool, os: KeyLabelOs) -> &'static str {
    if glyphs && os == KeyLabelOs::MacOs {
        ""
    } else {
        "+"
    }
}
fn push_modifier_labels(
    out: &mut String,
    modifiers: &KeyModifiers,
    glyphs: bool,
    os: KeyLabelOs,
) -> usize {
    let meta_word = match os {
        KeyLabelOs::MacOs => "Cmd",
        KeyLabelOs::Linux => "Super",
        KeyLabelOs::Windows => "Win",
    };
    let sep = modifier_sep(glyphs, os);
    let mut count = 0_usize;
    for (on, glyph, word) in [
        (modifiers.ctrl, os.ctrl(), "Ctrl"),
        (modifiers.shift, os.shift(), "Shift"),
        (modifiers.alt, os.alt(), "Alt"),
        (modifiers.meta, os.meta(), meta_word),
    ] {
        if on {
            if count > 0 {
                out.push_str(sep);
            }
            count += 1;
            out.push_str(if glyphs { glyph } else { word });
        }
    }
    count
}
fn shortcut_text(event: &TelemetryEvent, glyphs: bool, os: KeyLabelOs) -> String {
    let TelemetryEvent::Key {
        key,
        code,
        modifiers,
        ..
    } = event
    else {
        return String::new();
    };
    let label = key_label(key, code, true);
    let mut out = String::with_capacity(label.len() + 16);
    let count = push_modifier_labels(&mut out, modifiers, glyphs, os);
    if count > 0 {
        out.push_str(modifier_sep(glyphs, os));
    }
    out.push_str(&label);
    out
}
fn collapse_draft(chars: &[&str]) -> String {
    let mut out = String::with_capacity(chars.iter().map(|s| s.len()).sum());
    let mut in_word = false;
    let mut pending_space = false;
    for piece in chars {
        for ch in piece.chars() {
            if ch.is_whitespace() {
                if in_word {
                    pending_space = true;
                    in_word = false;
                }
            } else {
                if pending_space {
                    out.push(' ');
                    pending_space = false;
                }
                out.push(ch);
                in_word = true;
            }
        }
    }
    out
}
fn chip_rank(kind: KeystrokeKind) -> u8 {
    match kind {
        KeystrokeKind::Shortcut => 3,
        KeystrokeKind::Key => 2,
        KeystrokeKind::Typing => 1,
    }
}
fn selection_cmp(a: &(usize, KeystrokeChip), b: &(usize, KeystrokeChip)) -> std::cmp::Ordering {
    chip_rank(b.1.kind)
        .cmp(&chip_rank(a.1.kind))
        .then_with(|| a.1.start.total_cmp(&b.1.start))
        .then_with(|| a.0.cmp(&b.0))
}
fn key_id(seq: usize) -> String {
    let mut out = String::with_capacity(12);
    out.push_str("key-");
    if seq == 0 {
        out.push('0');
        return out;
    }
    let mut buf = [0_u8; 20];
    let mut n = seq;
    let mut i = 20;
    while n > 0 {
        i -= 1;
        buf[i] = b'0' + u8::try_from(n % 10).unwrap_or(0);
        n /= 10;
    }
    out.push_str(std::str::from_utf8(&buf[i..]).unwrap_or_default());
    out
}
fn make_chip(
    seq: usize,
    span: (f64, f64),
    text: String,
    kind: KeystrokeKind,
    keys: Vec<String>,
    modifiers: KeyModifiers,
    key_count: u32,
) -> KeystrokeChip {
    KeystrokeChip {
        id: KeystrokeId::from(key_id(seq)),
        start: span.0,
        end: span.1,
        text,
        kind,
        keys,
        modifiers,
        key_count,
        extra: Default::default(),
    }
}
struct ChipSink {
    buf: Vec<(usize, KeystrokeChip)>,
    max: usize,
    seq: usize,
    worst: Option<usize>,
}
impl ChipSink {
    fn new(max: usize, capacity: usize) -> Self {
        Self {
            buf: Vec::with_capacity(capacity.min(max).min(1024)),
            max,
            seq: 0,
            worst: None,
        }
    }
    fn recompute_worst(&mut self) {
        self.worst = (0..self.buf.len()).max_by(|&a, &b| selection_cmp(&self.buf[a], &self.buf[b]));
    }
    fn worst_idx(&mut self) -> Option<usize> {
        if self.worst.is_none() && !self.buf.is_empty() {
            self.recompute_worst();
        }
        self.worst
    }
    fn claim(&mut self, kind: KeystrokeKind, start: f64) -> Option<usize> {
        let seq = self.seq;
        self.seq += 1;
        if self.buf.len() < self.max {
            return Some(seq);
        }
        let Some(wi) = self.worst_idx() else {
            return Some(seq);
        };
        let worst = &self.buf[wi];
        let (wr, ws, wseq) = (chip_rank(worst.1.kind), worst.1.start, worst.0);
        let rank = chip_rank(kind);
        let better = rank > wr
            || (rank == wr
                && (start.total_cmp(&ws) == std::cmp::Ordering::Less
                    || (start.total_cmp(&ws) == std::cmp::Ordering::Equal && seq < wseq)));
        better.then_some(seq)
    }
    fn store(&mut self, seq: usize, chip: KeystrokeChip) {
        if self.buf.len() < self.max {
            let idx = self.buf.len();
            self.buf.push((seq, chip));
            match self.worst {
                None => self.worst = Some(idx),
                Some(w)
                    if selection_cmp(&self.buf[idx], &self.buf[w])
                        == std::cmp::Ordering::Greater =>
                {
                    self.worst = Some(idx);
                }
                _ => {}
            }
        } else if let Some(w) = self.worst_idx() {
            self.buf[w] = (seq, chip);
            self.recompute_worst();
        } else {
            self.buf.push((seq, chip));
            self.recompute_worst();
        }
    }
    fn push(
        &mut self,
        kind: KeystrokeKind,
        span: (f64, f64),
        text: String,
        keys: Vec<String>,
        modifiers: KeyModifiers,
        key_count: u32,
    ) {
        if let Some(seq) = self.claim(kind, span.0) {
            self.store(
                seq,
                make_chip(seq, span, text, kind, keys, modifiers, key_count),
            );
        }
    }
    fn finish(mut self) -> Vec<KeystrokeChip> {
        if self.seq > self.max {
            self.buf.sort_by(selection_cmp);
        }
        self.buf.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
        self.buf.into_iter().map(|(_, chip)| chip).collect()
    }
}
fn flush_typing(draft: Option<TypingDraft<'_>>, sink: &mut ChipSink, options: &KeystrokeOptions) {
    let Some(draft) = draft else { return };
    if options.hide_typing
        || !draft
            .chars
            .iter()
            .any(|s| s.chars().any(|c| !c.is_whitespace()))
    {
        return;
    }
    let text = collapse_draft(&draft.chars);
    let typing_hold = options.typing_hold.max(0.05);
    let end = (draft.start + 0.4).max(draft.last + typing_hold);
    let key_count = u32::try_from(draft.chars.len()).unwrap_or(u32::MAX);
    let display = if text.chars().count() > options.max_typing_length {
        let mut truncated: String = text.chars().take(options.max_typing_length - 1).collect();
        truncated.push('…');
        truncated
    } else {
        text
    };
    let keys: Vec<String> = draft.chars.iter().map(|s| (*s).to_owned()).collect();
    sink.push(
        KeystrokeKind::Typing,
        (draft.start, end),
        display,
        keys,
        draft.modifiers,
        key_count,
    );
}
/// Builds overlay chips from key-down events. Times are source seconds; `end` already includes
pub fn build_keystroke_chips(
    track: &TelemetryTrack,
    options: &KeystrokeOptions,
) -> Vec<KeystrokeChip> {
    let merge_gap = options.merge_gap.max(0.05);
    let shortcut_hold = options.shortcut_hold.max(0.2);
    let key_hold = options.key_hold.max(0.2);
    let max_chips = options.max_chips.max(1);
    let max_typing_length = options.max_typing_length.max(4);
    let presses = key_presses(track);
    let alphanumeric_times: Vec<f64> = if options.smart_filter {
        bare_alphanumeric_times(&presses)
    } else {
        Vec::new()
    };
    let bursts = if options.smart_filter {
        burst_prefix_max(&alphanumeric_times)
    } else {
        Vec::new()
    };
    let mut sink = ChipSink::new(max_chips, presses.len());
    let mut typing: Option<TypingDraft<'_>> = None;
    for event in &presses {
        let TelemetryEvent::Key {
            t,
            key,
            code,
            modifiers,
            ..
        } = *event
        else {
            continue;
        };
        // Modifier combos always pass the smart filter when they carry a real
        // command/control chord: Ctrl/Cmd/Alt with anything, or Shift with a
        // non-printable key (Shift+Tab, Shift+F5, …). Shift+letter is just
        // capitalised typing and stays on the prose path.
        let shortcut = modifiers.ctrl
            || modifiers.meta
            || modifiers.alt
            || (options.smart_filter && modifiers.shift && !is_printable(key));
        if shortcut {
            flush_typing(typing.take(), &mut sink, options);
            let text = shortcut_text(event, options.modifier_glyphs, options.label_os);
            let keys = vec![key_label(key, code, true).into_owned()];
            sink.push(
                KeystrokeKind::Shortcut,
                (*t, *t + shortcut_hold),
                text,
                keys,
                *modifiers,
                1,
            );
            continue;
        }
        if is_printable(key) {
            if options.smart_filter {
                // Bare single-character keys (letters, Space, punctuation):
                // keep only isolated shortcut presses, drop flowing prose.
                if is_isolated_bare_press(*t, &alphanumeric_times, &bursts) {
                    let label = key_label(key, code, true);
                    let text = label.clone().into_owned();
                    sink.push(
                        KeystrokeKind::Key,
                        (*t, *t + key_hold),
                        text,
                        vec![label.into_owned()],
                        *modifiers,
                        1,
                    );
                }
                continue;
            }
            let merge = typing.as_mut().filter(|draft| {
                *t - draft.last <= merge_gap && draft.chars.len() < max_typing_length
            });
            if let Some(draft) = merge {
                draft.chars.push(key);
                draft.last = *t;
            } else {
                flush_typing(typing.take(), &mut sink, options);
                typing = Some(TypingDraft {
                    start: *t,
                    last: *t,
                    chars: vec![key],
                    modifiers: *modifiers,
                });
            }
            continue;
        }
        flush_typing(typing.take(), &mut sink, options);
        // Named keys and special command keys (Esc, F1–F12, PrintScreen,
        // Delete, Insert) always earn a chip. In smart mode exotic non-named
        // keys (media/IME descriptions) are dropped instead of guessed at.
        let keep_named =
            !options.smart_filter || is_command_key(key, code) || named_key(key).is_some();
        if keep_named {
            let label = key_label(key, code, true);
            let text = label.clone().into_owned();
            sink.push(
                KeystrokeKind::Key,
                (*t, *t + key_hold),
                text,
                vec![label.into_owned()],
                *modifiers,
                1,
            );
        }
    }
    flush_typing(typing.take(), &mut sink, options);
    sink.finish()
}
/// Human-readable modifier summary for the current OS, shared by the inspector.
pub fn describe_modifiers(modifiers: &KeyModifiers, glyphs: bool) -> String {
    describe_modifiers_for(modifiers, glyphs, KeyLabelOs::current())
}
/// Human-readable modifier summary for one OS.
pub fn describe_modifiers_for(modifiers: &KeyModifiers, glyphs: bool, os: KeyLabelOs) -> String {
    let mut out = String::with_capacity(16);
    if push_modifier_labels(&mut out, modifiers, glyphs, os) == 0 {
        "None".to_owned()
    } else {
        out
    }
}
/// Clamps a chip after a manual timeline edit, keeping it valid and non-negative.
pub fn normalize_chip(chip: &KeystrokeChip, duration: f64) -> KeystrokeChip {
    let mut next = chip.clone();
    next.start = clamp(chip.start, 0.0, duration.max(0.0));
    next.end = clamp(
        chip.end.max(next.start + 0.1),
        next.start,
        (next.start + 0.1).max(duration),
    );
    next
}
/// Plans timeline-space keystroke chips for `clip` from `telemetry`.
pub fn plan_keystroke_blocks(
    clip: &Clip,
    telemetry: &TelemetryTrack,
    options: &KeystrokeGenerateOptions,
) -> Vec<KeystrokeChip> {
    let window = window_of(clip);
    let chips = build_keystroke_chips(
        telemetry,
        &KeystrokeOptions {
            modifier_glyphs: options.glyphs,
            label_os: options.label_os,
            hide_typing: options.hide_typing,
            smart_filter: options.smart_filter,
            max_chips: options.max_chips.max(1),
            ..KeystrokeOptions::default()
        },
    );
    let prefix = format_id_prefix("key", clip.id.as_str());
    chips
        .into_iter()
        .enumerate()
        .filter_map(|(index, mut chip)| {
            let mapped_start = source_to_timeline(&window, chip.start);
            let mapped_end = source_to_timeline(&window, chip.end);
            if mapped_end <= window.start || mapped_start >= window.end {
                return None;
            }
            chip.id = KeystrokeId::from(format!("{prefix}{index}"));
            chip.start = window.start.max(mapped_start);
            chip.end = (chip.start + MIN_KEYSTROKE_DURATION).max(window.end.min(mapped_end));
            (chip.end > chip.start).then_some(chip)
        })
        .collect()
}
fn gen_result(project: Project, added: usize, removed: usize) -> KeystrokeGenerateResult {
    KeystrokeGenerateResult {
        project,
        added,
        removed,
    }
}
/// Adds or replaces the overlay blocks generated from a clip's telemetry.
pub fn apply_keystrokes_from_telemetry(
    project: &Project,
    clip_id: &str,
    telemetry: &TelemetryTrack,
    options: &KeystrokeGenerateOptions,
) -> KeystrokeGenerateResult {
    let Some(clip) = find_clip(project, clip_id) else {
        return gen_result(project.clone(), 0, 0);
    };
    let generated = plan_keystroke_blocks(clip, telemetry, options);
    let prefix = format_id_prefix("key", clip_id);
    let mut kept = project.keystrokes.clone().unwrap_or_default();
    let removed = if options.replace_existing {
        strip_by_prefixes(&mut kept, &[prefix.as_str()], |block| block.id.as_str())
    } else {
        0
    };
    if generated.is_empty() && removed == 0 {
        return gen_result(project.clone(), 0, 0);
    }
    let added = generated.len();
    kept.extend(generated);
    kept.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut next = project.clone();
    next.keystrokes = Some(kept);
    gen_result(next, added, removed)
}
/// Removes only the blocks generated for one clip; manual blocks stay.
pub fn clear_keystrokes_for_clip(project: &Project, clip_id: &str) -> KeystrokeGenerateResult {
    let prefix = format_id_prefix("key", clip_id);
    let mut kept = project.keystrokes.clone().unwrap_or_default();
    let removed = strip_by_prefixes(&mut kept, &[prefix.as_str()], |block| block.id.as_str());
    if removed == 0 {
        return gen_result(project.clone(), 0, 0);
    }
    let mut next = project.clone();
    next.keystrokes = Some(kept);
    gen_result(next, 0, removed)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::test_support::{
        achk, assert_case, case, cases, clip_with_window, key_event, key_event_m, mods,
        screen_track, telemetry, typed_events, value_of,
    };
    use ezdit_core::ProjectId;
    use ezdit_model::Project;
    fn chips_of(events: Vec<TelemetryEvent>, options: &KeystrokeOptions) -> Vec<KeystrokeChip> {
        build_keystroke_chips(&telemetry(events), options)
    }
    #[test]
    fn chips_helpers_and_generation_cases() {
        let fixture = cases("autoedit-keystrokes");
        let expected = &case(&fixture, "chips")["output"];
        let km = |t: f64, k: &str, c: &str, m: KeyModifiers| key_event_m(t, k, c, m, true);
        let legacy = KeystrokeOptions {
            smart_filter: false,
            ..KeystrokeOptions::default()
        };
        let macos_glyphs = KeystrokeOptions {
            modifier_glyphs: true,
            label_os: KeyLabelOs::MacOs,
            ..KeystrokeOptions::default()
        };
        let hidden = KeystrokeOptions {
            hide_typing: true,
            ..legacy.clone()
        };
        let chord = mods(true, true, false, false);
        let default_opts = KeystrokeOptions::default();
        let mods_only = vec![
            km(
                1.0,
                "Control",
                "ControlLeft",
                mods(true, false, false, false),
            ),
            km(1.2, "Shift", "ShiftLeft", mods(false, true, false, false)),
        ];
        let runs: Vec<(&str, Vec<TelemetryEvent>, &KeystrokeOptions)> = vec![
            ("shortcut", vec![km(1.0, "P", "KeyP", chord)], &default_opts),
            ("glyphs", vec![km(1.0, "P", "KeyP", chord)], &macos_glyphs),
            ("typing", typed_events("hi you", 2.0, 0.15), &legacy),
            ("hiddenTyping", vec![key_event(2.0, "a", "KeyA")], &hidden),
            (
                "named",
                vec![key_event(3.0, "Enter", "Enter")],
                &default_opts,
            ),
            ("modifiersOnly", mods_only, &default_opts),
            (
                "repeat",
                vec![key_event(1.0, "a", "KeyA"), key_event(1.01, "a", "KeyA")],
                &legacy,
            ),
        ];
        for (label, events, opts) in runs {
            achk! { value_of(&chips_of(events, opts)), &expected[label], label };
        }
        let fixture = cases("autoedit-keystrokes");
        let expected = &case(&fixture, "helpers")["output"];
        let modifiers = mods(true, true, false, false);
        let describe = expected["describe"].as_str().unwrap_or_default();
        assert_eq!(describe_modifiers(&modifiers, false), describe);
        let glyphs = expected["glyphs"].as_str().unwrap_or_default();
        assert_eq!(
            describe_modifiers_for(&modifiers, true, KeyLabelOs::MacOs),
            glyphs
        );
        let legacy = KeystrokeOptions {
            smart_filter: false,
            ..KeystrokeOptions::default()
        };
        let mut chip = chips_of(typed_events("hi", 0.0, 0.1), &legacy)[0].clone();
        chip.id = KeystrokeId::from("chip");
        chip.start = -1.0;
        chip.end = 1.1;
        achk! { value_of(&normalize_chip(&chip, 2.0)), &expected["normalize"], "normalize" };
        let fixture = cases("editor-keys-generate");
        let clip = clip_with_window(5.0, 2.0, 10.0);
        let mut events = typed_events("abc", 2.5, 0.1);
        events.push(key_event_m(
            4.0,
            "P",
            "KeyP",
            mods(true, true, false, false),
            true,
        ));
        events.push(key_event(6.0, "Enter", "Enter"));
        events.extend(typed_events("xy", 7.0, 0.1));
        let keys = telemetry(events);
        // Fixture was captured with macOS glyphs and legacy typing-merge (smart filter off).
        let options = KeystrokeGenerateOptions {
            label_os: KeyLabelOs::MacOs,
            smart_filter: false,
            ..KeystrokeGenerateOptions::default()
        };
        let blocks = plan_keystroke_blocks(&clip, &keys, &options);
        achk! { value_of(&blocks), &case(&fixture, "planKeystrokeBlocks")["output"], "blocks" };
        let mut project = Project::blank(ProjectId::from("project"), "Project");
        project.tracks.push(screen_track(clip));
        let applied = apply_keystrokes_from_telemetry(&project, "clip-screen", &keys, &options);
        assert_eq!((applied.added, applied.removed), (4, 0));
        let kept = applied.project.keystrokes.clone().unwrap_or_default();
        let apply_case = case(&fixture, "applyKeystrokesFromTelemetry");
        achk! { value_of(&kept), &apply_case["output"]["keystrokes"], "keystrokes" };
        let cleared = clear_keystrokes_for_clip(&applied.project, "clip-screen");
        assert_eq!(cleared.removed, 4);
        assert!(cleared.project.keystrokes.unwrap_or_default().is_empty());
    }
}
