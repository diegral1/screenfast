//! Keys overlay lane: layout and pure block edits.
use crate::timecode::format_duration;
use crate::util::{apply_edit, round_time};
use ezdit_core::KeystrokeId;
use ezdit_model::{KeystrokeChip, KeystrokeKind, Project};
/// Minimum block width the lane draws, in seconds.
pub const MIN_KEYSTROKE_DURATION: f64 = 0.15;
/// Creates a manual keystroke chip.
pub fn create_keystroke_block(
    id: KeystrokeId,
    start: f64,
    text: &str,
    kind: KeystrokeKind,
) -> KeystrokeChip {
    let start = if start.is_finite() {
        start.max(0.0)
    } else {
        0.0
    };
    let label = text.trim();
    let label = if label.is_empty() { "Enter" } else { label };
    KeystrokeChip {
        id,
        start,
        end: start + 1.0,
        text: label.to_owned(),
        kind,
        keys: vec![label.to_owned()],
        key_count: 1,
        ..KeystrokeChip::default()
    }
}
fn edit(project: &Project, f: impl FnOnce(&mut Vec<KeystrokeChip>) -> bool) -> Project {
    apply_edit(project, |p| {
        let blocks = p.keystrokes.get_or_insert_with(Vec::new);
        let changed = f(blocks);
        blocks.sort_by(|a, b| {
            a.start
                .partial_cmp(&b.start)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        changed
    })
}
fn find<'a>(blocks: &'a mut [KeystrokeChip], id: &KeystrokeId) -> Option<&'a mut KeystrokeChip> {
    blocks.iter_mut().find(|b| &b.id == id)
}
/// Adds a chip.
pub fn add_keystroke_block(project: &Project, block: KeystrokeChip) -> Project {
    edit(project, |b| {
        b.push(block);
        true
    })
}
/// Removes a chip.
pub fn remove_keystroke_block(project: &Project, id: &KeystrokeId) -> Project {
    edit(project, |b| {
        let n = b.len();
        b.retain(|x| &x.id != id);
        b.len() != n
    })
}
/// Moves a chip, keeping its duration.
pub fn move_keystroke_block(project: &Project, id: &KeystrokeId, start: f64) -> Project {
    edit(project, |b| {
        let Some(block) = find(b, id) else {
            return false;
        };
        let next = if start.is_finite() {
            start.max(0.0)
        } else {
            block.start
        };
        if (next - block.start).abs() < 1e-6 {
            return false;
        }
        (block.start, block.end) = (next, next + (block.end - block.start));
        true
    })
}
/// Trims one edge of a chip.
pub fn trim_keystroke_block(project: &Project, id: &KeystrokeId, edge: &str, time: f64) -> Project {
    edit(project, |b| {
        let Some(block) = find(b, id) else {
            return false;
        };
        if edge == "start" {
            let start = (if time.is_finite() { time } else { block.start })
                .max(0.0)
                .min(block.end - MIN_KEYSTROKE_DURATION);
            if (start - block.start).abs() < 1e-6 {
                return false;
            }
            block.start = start;
        } else {
            let end = (block.start + MIN_KEYSTROKE_DURATION).max(if time.is_finite() {
                time
            } else {
                block.end
            });
            if (end - block.end).abs() < 1e-6 {
                return false;
            }
            block.end = end;
        }
        true
    })
}
/// Formats a chip duration for its badge.
pub fn keystroke_badge(block: &KeystrokeChip) -> String {
    format_duration(round_time((block.end - block.start).max(0.0)))
}
