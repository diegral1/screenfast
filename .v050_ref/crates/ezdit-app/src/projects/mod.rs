//! Project menu, welcome state and the on-disk project library.
//!
//! [`menu`] owns the popover and its pending [`menu::ProjectAction`]s; [`library`] runs those
//! actions against bundles; [`format`] labels the recent list; [`reveal`] opens the platform file
//! manager. The split keeps every disk call off the UI thread and testable with a demo provider.

#![allow(dead_code, unused_imports)] // Consumed by the shell integration card.

pub mod format;
pub mod library;
pub mod menu;
pub mod reveal;
pub mod welcome;

pub use format::{format_project_updated, order_projects_for_boot, parse_iso8601};
pub use library::{DemoLibrary, DiskLibrary, ProjectProvider, ProjectSummary};
pub use menu::{ProjectAction, ProjectHost, ProjectMenu, ProjectOutcome, execute};
pub use reveal::{reveal, reveal_command};
pub use welcome::view as welcome_view;

#[cfg(test)]
mod tests {
    use super::*;
    use rune::edit::TextEdit;
    use rune::{Cx, El, Env, Runtime};

    struct Host {
        menu: ProjectMenu,
    }

    impl ProjectHost for Host {
        fn menu(&self) -> &ProjectMenu {
            &self.menu
        }

        fn menu_mut(&mut self) -> &mut ProjectMenu {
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
        let mut root = rune::col()
            .key("root")
            .w_full()
            .h_full()
            .child(rune::el().key("project-menu").size(80.0, 30.0));
        root = root.children(menu::view(state));
        root
    }

    fn runtime() -> Runtime<Host> {
        let mut provider = DemoLibrary::new();
        let _ = provider.create("Second project").expect("create");
        let recent = provider.list().expect("list");
        let current = recent.first().map(|entry| entry.id.clone());
        let mut menu = ProjectMenu::default();
        menu.open_with(recent, current);
        let mut rt = Runtime::new(
            Host { menu },
            test_view,
            (900.0, 700.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt
    }

    fn tap(rt: &mut Runtime<Host>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is laid out"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }

    #[test]
    fn menu_renders_recent_projects_and_actions() {
        let rt = runtime();
        let id = rt.state.menu.recent.first().expect("row").id.clone();
        assert!(rt.find(&format!("project-menu/open/{id}")).is_some());
        assert!(
            rt.find(&format!("project-menu/reveal/{id}")).is_none(),
            "reveal uses an icon key"
        );
        for key in [
            "project-menu/name",
            "project-menu/new",
            "project-menu/duplicate",
            "project-menu/delete",
            "project-menu/close",
        ] {
            assert!(rt.find(key).is_some(), "{key} is laid out");
        }
    }

    #[test]
    fn tapping_new_queues_the_action_and_closes() {
        let mut rt = runtime();
        tap(&mut rt, "project-menu/new");
        rt.frame(0.05);
        assert_eq!(rt.state.menu.pending, Some(ProjectAction::New));
        assert!(!rt.state.menu.open, "menu closes after an action");
        assert!(rt.find("project-menu/new").is_none());
    }

    #[test]
    fn tapping_a_recent_project_queues_open() {
        let mut rt = runtime();
        let id = rt.state.menu.recent[0].id.clone();
        tap(&mut rt, &format!("project-menu/open/{id}"));
        rt.frame(0.05);
        assert_eq!(rt.state.menu.pending, Some(ProjectAction::Open(id)));
    }

    #[test]
    fn delete_uses_the_confirmation_footer() {
        let mut rt = runtime();
        tap(&mut rt, "project-menu/delete");
        rt.frame(0.05);
        assert!(rt.state.menu.confirming_delete);
        assert!(rt.find("project-menu/delete").is_some());
        tap(&mut rt, "project-menu/delete");
        rt.frame(0.1);
        assert!(matches!(
            rt.state.menu.pending,
            Some(ProjectAction::Delete(_))
        ));
    }

    #[test]
    fn welcome_scene_is_rendered_when_the_library_is_empty() {
        let menu = ProjectMenu {
            recent: Vec::new(),
            pending: None,
            ..Default::default()
        };
        let mut rt = Runtime::new(
            Host { menu },
            |state: &Host, _cx: &mut Cx<Host>| welcome::view(state),
            (900.0, 600.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(rt.find("welcome").is_some());
    }
}
