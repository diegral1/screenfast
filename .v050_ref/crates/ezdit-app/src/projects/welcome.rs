//! The first-run welcome state: one obvious way to start, plus recent projects.
//!
//! Shown instead of the editor when the library is empty. It uses the same [`ProjectAction`]s
//! as the project menu, so bootstrapping never needs a second code path.

use rune::tok::TextStyle;
use rune::{El, col, el, icon, row, text};

use crate::icons;
use crate::theme::{motion, palette};
use crate::ui::{self, Size, Variant};

use super::format::format_project_updated;
use super::menu::{ProjectAction, ProjectHost};

/// Renders the welcome pane.
#[must_use]
pub fn view<S: ProjectHost>(host: &S) -> El {
    let p = palette();
    let menu = host.menu();
    let mut recent = col().w_full().gap(2.0).max_w(420.0);
    if !menu.recent.is_empty() {
        recent = recent.child(
            row()
                .w_full()
                .padding(4.0)
                .child(ui::section_label("RECENT PROJECTS"))
                .child(el().grow(1.0))
                .child(
                    text(format!("{}", menu.recent.len()))
                        .font(TextStyle::new(9.0, 480.0).mono())
                        .color(p.ghost),
                ),
        );
        for entry in &menu.recent {
            let id = entry.id.clone();
            recent = recent.child(
                row()
                    .key(format!("welcome/recent/{}", entry.id))
                    .role("button")
                    .label(format!("Open {}", entry.name))
                    .focusable(true)
                    .w_full()
                    .h(40.0)
                    .px(8.0)
                    .gap(8.0)
                    .radius(7.0)
                    .items_center()
                    .hover_fill(p.raised)
                    .motion(motion::CONTROL)
                    .on_press(move |s: &mut S| {
                        s.menu_mut().request(ProjectAction::Open(id.clone()));
                    })
                    .child(
                        el().size(26.0, 26.0)
                            .radius(6.0)
                            .items_center()
                            .justify_center()
                            .fill(p.raised)
                            .border(1.0, p.line)
                            .child(icon(&icons::Film, 13.0).color(p.muted)),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .child(
                                text(entry.name.clone())
                                    .font(TextStyle::new(12.0, 500.0))
                                    .color(p.ink)
                                    .truncate(),
                            )
                            .child(
                                text(relative_label(&entry.updated_at))
                                    .font(TextStyle::new(10.0, 420.0))
                                    .color(p.faint)
                                    .truncate(),
                            ),
                    )
                    .child(icon(&icons::ChevronRight, 13.0).color(p.ghost)),
            );
        }
    }

    col()
        .key("welcome")
        .w_full()
        .h_full()
        .items_center()
        .justify_center()
        .padding(24.0)
        .fill(p.canvas)
        .child(
            col()
                .w_full()
                .max_w(460.0)
                .gap(14.0)
                .items_center()
                .child(icon(&icons::LOGO, 44.0).color(p.ink))
                .child(
                    text("A fast, local-first editor for software demos.")
                        .font(TextStyle::new(13.0, 430.0))
                        .color(p.muted),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(ui::button_with_icon(
                            &icons::Plus,
                            "New project",
                            Variant::Primary,
                            Size::Lg,
                            |s: &mut S| s.menu_mut().request(ProjectAction::New),
                        ))
                        .child(ui::button_with_icon(
                            &icons::FolderOpen,
                            "Open project…",
                            Variant::Secondary,
                            Size::Lg,
                            |s: &mut S| s.menu_mut().request(ProjectAction::OpenFolder),
                        )),
                )
                .child(recent)
                .child(
                    text("Everything stays on this device.")
                        .font(TextStyle::new(10.5, 420.0))
                        .color(p.faint),
                ),
        )
}

fn relative_label(iso: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default();
    format_project_updated(iso, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::library::{DemoLibrary, ProjectProvider};
    use rune::edit::TextEdit;
    use rune::{Cx, Env, Runtime};

    struct Host {
        menu: super::super::menu::ProjectMenu,
    }

    impl ProjectHost for Host {
        fn menu(&self) -> &super::super::menu::ProjectMenu {
            &self.menu
        }

        fn menu_mut(&mut self) -> &mut super::super::menu::ProjectMenu {
            &mut self.menu
        }

        fn name_edit(&mut self) -> &mut TextEdit {
            &mut self.menu.draft
        }

        fn close_menu(&mut self) {
            self.menu.close();
        }
    }

    fn test_view(state: &Host, _cx: &mut Cx<Host>) -> El {
        super::view(state)
    }

    fn runtime(entries: Vec<super::super::library::ProjectSummary>) -> Runtime<Host> {
        let menu = super::super::menu::ProjectMenu {
            recent: entries,
            open: true,
            ..Default::default()
        };
        let mut rt = Runtime::new(
            Host { menu },
            test_view,
            (900.0, 600.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt
    }

    #[test]
    fn welcome_offers_new_and_open() {
        let rt = runtime(Vec::new());
        assert!(rt.find("welcome").is_some());
        assert!(
            rt.find("welcome/new").is_none(),
            "buttons are labelled by role"
        );
        let a11y = rt.accessibility_json();
        let text = format!("{a11y:?}");
        assert!(text.contains("New project"));
        assert!(text.contains("Open project"));
    }

    #[test]
    fn welcome_lists_recent_projects() {
        let entries = DemoLibrary::new().list().expect("list");
        let id = entries.first().expect("entry").id.clone();
        let rt = runtime(entries);
        assert!(rt.find(&format!("welcome/recent/{id}")).is_some());
    }
}
