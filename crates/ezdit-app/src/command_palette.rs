use crate::ui::{self, ElExt, caption, hrow};
use crate::{icons, theme::palette};
use rune::{El, Key, col, el, icon};
use rune::{edit::TextEdit, tok::TextStyle};
pub(crate) struct Command<S: 'static> {
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    pub(crate) hint: &'static str,
    pub(crate) keys: String,
    pub(crate) glyph: &'static rune::Icon,
    pub(crate) run: fn(&mut S),
}
pub struct Palette {
    pub(crate) open: bool,
    pub(crate) query: TextEdit,
    pub(crate) selected: usize,
}
impl Palette {
    pub(crate) fn new() -> Self {
        Self {
            open: false,
            query: TextEdit::new(""),
            selected: 0,
        }
    }
    pub fn open(&mut self) {
        *self = Self::new();
        self.open = true;
    }
    pub fn close(&mut self) {
        *self = Self::new();
    }
    pub(crate) fn filtered<S: 'static>(&self, commands: &[Command<S>]) -> Vec<usize> {
        let query = self.query.text.trim().to_lowercase();
        let hit = |c: &Command<S>| {
            query.is_empty()
                || c.title.to_lowercase().contains(&query)
                || c.hint.to_lowercase().contains(&query)
        };
        commands
            .iter()
            .enumerate()
            .filter(|(_, c)| hit(c))
            .map(|(i, _)| i)
            .collect()
    }
    pub(crate) fn move_selection(&mut self, delta: i32, len: usize) {
        if len == 0 {
            self.selected = 0;
            return;
        }
        self.selected = (self.selected as i32 + delta).rem_euclid(len as i32) as usize;
    }
    pub(crate) fn clamp(&mut self, len: usize) {
        self.selected = if len == 0 {
            0
        } else {
            self.selected.min(len - 1)
        };
    }
}
pub(crate) fn view<S: 'static>(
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
        let empty = hrow(0.0)
            .h(64.0)
            .w_full()
            .centered()
            .child(caption("No commands match", p.faint));
        list = list.child(empty);
    } else {
        for (position, index) in filtered.iter().enumerate() {
            let command = &commands[*index];
            let run = command.run;
            list = list.child(ui::menu_row(
                format!("palette/row/{}", command.id),
                command.glyph,
                command.title,
                command.hint,
                command.keys.clone(),
                position == selected,
                move |s: &mut S| {
                    run(s);
                    close(s);
                },
            ));
        }
    }
    let hints = hrow(10.0)
        .children([hint("↑↓", "Navigate"), hint("↵", "Run")])
        .child(hint("esc", "Close"));
    let footer = hrow(0.0)
        .bar(30.0, 12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
        .child(hints)
        .child(caption(format!("{filtered_len} commands"), p.ghost));
    let card = col()
        .key("palette/card")
        .w(560.0)
        .surface(12.0, p.overlay, p.line_strong)
        .shadow(24.0, 60.0, p.scrim)
        .transition(rune::Transition::scale(0.975))
        .transition_motion(
            rune::Curve::tween(0.2, rune::Easing::EASE_OUT),
            rune::Curve::tween(0.12, rune::Easing::EASE_IN),
        )
        .children([field, list])
        .child(footer);
    Some(
        el().key("palette")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(p.scrim)
            .items_start()
            .justify_center()
            .pt(crate::theme::metrics::HEADER_H + 56.0)
            .on_press(close)
            .modal(true, close)
            .child(card),
    )
}
fn hint(key: &'static str, label: &'static str) -> El {
    hrow(4.0).children([ui::kbd(key), caption(label, palette().ghost)])
}
