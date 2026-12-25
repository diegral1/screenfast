//! The command palette (`Cmd/Ctrl+K`).
//!
//! A search field over every shell action, with keyboard selection and Enter to run. Commands are
//! data ([`Command`]) so panels can contribute entries without the palette knowing about them.

use rune::edit::TextEdit;
use rune::tok::TextStyle;
use rune::{El, Key, col, el, icon, row, text};

use crate::icons;
use crate::theme::palette;
use crate::ui;

/// One palette entry.
pub struct Command<S: 'static> {
    /// Stable id.
    pub id: &'static str,
    /// Shown name.
    pub title: &'static str,
    /// Short context, e.g. "Timeline".
    pub hint: &'static str,
    /// Display keybinding.
    pub keys: String,
    /// Leading glyph.
    pub glyph: &'static rune::Icon,
    /// What running it does.
    pub run: fn(&mut S),
}

/// Palette state.
pub struct Palette {
    /// Whether the overlay is mounted.
    pub open: bool,
    /// Search text.
    pub query: TextEdit,
    /// Index into the filtered list.
    pub selected: usize,
}

impl Default for Palette {
    fn default() -> Self {
        Self::new()
    }
}

impl Palette {
    /// A closed, empty palette.
    #[must_use]
    pub fn new() -> Self {
        Self {
            open: false,
            query: TextEdit::new(""),
            selected: 0,
        }
    }

    /// Opens the palette with a clean query.
    pub fn open(&mut self) {
        self.open = true;
        self.query = TextEdit::new("");
        self.selected = 0;
    }

    /// Closes the palette.
    pub fn close(&mut self) {
        self.open = false;
        self.query = TextEdit::new("");
        self.selected = 0;
    }

    /// Indices of commands matching the current query, in order.
    pub fn filtered<S: 'static>(&self, commands: &[Command<S>]) -> Vec<usize> {
        let query = self.query.text.trim().to_lowercase();
        commands
            .iter()
            .enumerate()
            .filter(|(_, command)| {
                query.is_empty()
                    || command.title.to_lowercase().contains(&query)
                    || command.hint.to_lowercase().contains(&query)
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// Moves the selection within `len` entries, wrapping.
    pub fn move_selection(&mut self, delta: i32, len: usize) {
        if len == 0 {
            self.selected = 0;
            return;
        }
        let len = len as i32;
        let next = (self.selected as i32 + delta).rem_euclid(len);
        self.selected = next as usize;
    }

    /// Clamps the selection after the query narrows the list.
    pub fn clamp(&mut self, len: usize) {
        if len == 0 {
            self.selected = 0;
        } else if self.selected >= len {
            self.selected = len - 1;
        }
    }
}

/// Renders the palette overlay. `None` when closed.
pub fn view<S: 'static>(
    state: &Palette,
    commands: &[Command<S>],
    edit: fn(&mut S) -> &mut TextEdit,
    close: fn(&mut S),
    activate: fn(&mut S, usize),
    move_selection: fn(&mut S, i32),
) -> Option<El> {
    if !state.open {
        return None;
    }
    let p = palette();
    let filtered = state.filtered(commands);
    let filtered_len = filtered.len();
    let selected = state.selected.min(filtered_len.saturating_sub(1));
    let submit_list = filtered.clone();

    let field = el()
        .key("palette/field")
        .w_full()
        .h(46.0)
        .px(14.0)
        .gap(10.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(icon(&icons::Search, 16.0).color(p.faint))
        .child(
            rune::text_input(&state.query, TextStyle::new(14.0, 430.0))
                .key("palette/input")
                .grow(1.0)
                .single_line()
                .placeholder("Search commands", p.ghost)
                .on_edit(edit)
                .autofocus()
                .on_key(move |s, event, _| match event.key {
                    Key::Up => {
                        move_selection(s, -1);
                        true
                    }
                    Key::Down => {
                        move_selection(s, 1);
                        true
                    }
                    Key::Escape => {
                        close(s);
                        true
                    }
                    _ => false,
                })
                .on_submit(move |s, _| {
                    if !submit_list.is_empty() {
                        activate(s, selected);
                    }
                    close(s);
                }),
        );

    let mut list = col()
        .w_full()
        .padding(6.0)
        .gap(1.0)
        .max_h(340.0)
        .scroll(rune::ScrollSpec::default());
    if filtered.is_empty() {
        list = list.child(
            row()
                .h(64.0)
                .w_full()
                .items_center()
                .justify_center()
                .child(
                    text("No commands match")
                        .font(TextStyle::new(12.0, 440.0))
                        .color(p.faint),
                ),
        );
    } else {
        for (position, index) in filtered.iter().enumerate() {
            let command = &commands[*index];
            let active = position == selected;
            let run = command.run;
            list = list.child(ui::menu_row(
                format!("palette/row/{}", command.id),
                command.glyph,
                command.title,
                command.hint,
                command.keys.clone(),
                active,
                move |s: &mut S| {
                    run(s);
                    close(s);
                },
            ));
        }
    }

    let footer = row()
        .w_full()
        .h(30.0)
        .px(12.0)
        .items_center()
        .justify_between()
        .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
        .child(
            row()
                .gap(10.0)
                .items_center()
                .child(hint("↑↓", "Navigate"))
                .child(hint("↵", "Run"))
                .child(hint("esc", "Close")),
        )
        .child(
            text(format!("{filtered_len} commands"))
                .font(TextStyle::new(10.0, 460.0))
                .color(p.ghost),
        );

    Some(
        el().key("palette")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(p.scrim)
            .items_start()
            .justify_center()
            .pt(crate::theme::metrics::HEADER_H + 56.0)
            .on_press(close)
            .modal(true, close)
            .child(
                col()
                    .key("palette/card")
                    .w(560.0)
                    .radius(12.0)
                    .fill(p.overlay)
                    .border(1.0, p.line_strong)
                    .shadow(24.0, 60.0, p.scrim)
                    .transition(rune::Transition::scale(0.975))
                    .transition_motion(
                        rune::Curve::tween(0.2, rune::Easing::EASE_OUT),
                        rune::Curve::tween(0.12, rune::Easing::EASE_IN),
                    )
                    .child(field)
                    .child(list)
                    .child(footer),
            ),
    )
}

fn hint(key: &'static str, label: &'static str) -> El {
    let p = palette();
    row()
        .gap(4.0)
        .items_center()
        .child(ui::kbd(key))
        .child(text(label).font(TextStyle::new(10.0, 440.0)).color(p.ghost))
}
