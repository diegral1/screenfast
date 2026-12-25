use super::common::{self, keyed};
use crate::theme::palette;
use crate::ui::{self, ElExt, Size, Variant, body, caption, hrow, vcol};
use rune::El;
pub(crate) struct Item {
    pub(crate) label: &'static str,
    pub(crate) keys: &'static [&'static str],
}
pub(crate) struct Group {
    pub(crate) title: &'static str,
    pub(crate) items: &'static [Item],
}
const fn item(label: &'static str, keys: &'static [&'static str]) -> Item {
    Item { label, keys }
}
const fn group(title: &'static str, items: &'static [Item]) -> Group {
    Group { title, items }
}
pub(crate) const GROUPS: &[Group] = &[
    group(
        "Project",
        &[
            item("New project", &["Mod", "N"]),
            item("Open project", &["Mod", "O"]),
            item("Save", &["Mod", "S"]),
            item("Import media", &["Mod", "I"]),
            item("Export video", &["Mod", "E"]),
        ],
    ),
    group(
        "Playback",
        &[
            item("Play / pause", &["Space"]),
            item("Step one frame", &["←", "→"]),
            item("Jump to start", &["Home"]),
            item("Jump to end", &["End"]),
            item("Loop selection", &["L"]),
        ],
    ),
    group(
        "Editing",
        &[
            item("Undo", &["Mod", "Z"]),
            item("Redo", &["Mod", "Shift", "Z"]),
            item("Split at playhead", &["S"]),
            item("Delete selection", &["Delete"]),
            item("Ripple delete", &["Shift", "Delete"]),
        ],
    ),
    group(
        "Timeline",
        &[
            item("Zoom in / out", &["Mod", "+ / −"]),
            item("Zoom to fit", &["F"]),
            item("Add marker", &["M"]),
            item("Snap toggle", &["N"]),
            item("Nudge clip", &["Alt", "←", "→"]),
        ],
    ),
    group(
        "View",
        &[
            item("Command palette", &["Mod", "K"]),
            item("Keyboard shortcuts", &["?"]),
            item("Toggle inspector", &["Mod", "2"]),
            item("Toggle media bin", &["Mod", "1"]),
            item("Full-screen preview", &["Mod", "Enter"]),
        ],
    ),
    group(
        "Captions & audio",
        &[
            item("Generate captions", &["Mod", "Shift", "C"]),
            item("Record voiceover", &["Mod", "Shift", "V"]),
            item("Mute / unmute track", &["Shift", "M"]),
            item("Scrub a value", &["Shift", "Alt", "drag"]),
            item("Settings", &["Mod", ","]),
        ],
    ),
];
pub(crate) fn key_label(token: &str) -> String {
    let os = ezdit_scene::KeyLabelOs::current();
    match token {
        "Mod" => if os == ezdit_scene::KeyLabelOs::MacOs {
            "⌘"
        } else {
            "Ctrl"
        }
        .to_string(),
        "Meta" | "Cmd" | "Super" | "Win" => os.meta().to_string(),
        "Alt" | "Option" => os.alt().to_string(),
        "Shift" => os.shift().to_string(),
        "Ctrl" | "Control" => os.ctrl().to_string(),
        "Enter" => if os == ezdit_scene::KeyLabelOs::MacOs {
            "↩"
        } else {
            "Enter"
        }
        .to_string(),
        other => other.to_string(),
    }
}
pub(crate) fn view<S: 'static>(open: bool, close: fn(&mut S)) -> Option<El> {
    if !open {
        return None;
    }
    let p = palette();
    let half = GROUPS.len().div_ceil(2);
    let mut columns = hrow(24.0).w_full();
    for (column, groups) in GROUPS.chunks(half).enumerate() {
        let mut section = vcol(14.0).grow(1.0).min_w(0.0);
        for (offset, group) in groups.iter().enumerate() {
            section = section.child(group_view(column * half + offset, group));
        }
        columns = columns.child(section);
    }
    let body = vcol(14.0).w_full().child(columns).child(common::note(
        "Pro tip. Drag any numeric value in the inspector to scrub it. Hold Shift for coarse steps and Alt for fine ones.",
    ));
    let footer = common::footer_row(
        caption(
            "Shortcuts pause while you type in a field or a dialog is open.",
            p.faint,
        )
        .trunc_grow(),
        keyed(
            "cheatsheet/done",
            ui::button("Got it", Variant::Secondary, Size::Sm, close),
        ),
    );
    ui::dialog(open, "Keyboard shortcuts", 660.0, body, Some(footer), close)
}
fn group_view(index: usize, group: &Group) -> El {
    let p = palette();
    let mut section = vcol(1.0)
        .key(format!("cheatsheet/group/{index}"))
        .w_full()
        .child(hrow(0.0).bar(24.0, 4.0).child(common::section(group.title)));
    for (row_index, item) in group.items.iter().enumerate() {
        let keys = item
            .keys
            .iter()
            .fold(hrow(4.0), |keys, key| keys.child(ui::kbd(key_label(key))));
        section = section.child(
            hrow(10.0)
                .key(format!("cheatsheet/{index}/{row_index}"))
                .bar(28.0, 4.0)
                .radius(4.0)
                .hover_fill(p.raised)
                .child(body(item.label, p.muted).trunc_grow())
                .child(keys),
        );
    }
    section
}
