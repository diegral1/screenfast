//! The project menu: rename, new, duplicate, delete, recent projects and reveal.
//!
//! The menu is pure UI over [`ProjectMenu`]; every action becomes a [`ProjectAction`] the app's
//! IO worker runs through [`execute`]. Nothing here blocks on disk, so the popover never freezes
//! while a large bundle is duplicated or deleted.

use rune::edit::TextEdit;
use rune::tok::TextStyle;
use rune::{El, col, el, icon, row, text};

use ezdit_core::ProjectId;
use ezdit_model::Project;
use ezdit_storage::StorageError;

use crate::icons;
use crate::theme::{motion, palette};
use crate::ui::{self, Size, Variant};

use super::format::format_project_updated;
use super::library::{ProjectProvider, ProjectSummary};
use super::reveal;

/// One command the menu enqueues for the app's IO worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectAction {
    /// Create a blank project.
    New,
    /// Open an existing project by id.
    Open(ProjectId),
    /// Open a bundle folder chosen by the user.
    OpenFolder,
    /// Rename a project.
    Rename {
        /// Project id.
        id: ProjectId,
        /// New display name.
        name: String,
    },
    /// Copy a project under a new id.
    Duplicate(ProjectId),
    /// Delete a project bundle.
    Delete(ProjectId),
    /// Reveal a project bundle in the file manager.
    Reveal(ProjectId),
}

/// What running a [`ProjectAction`] produced.
#[derive(Clone, Debug)]
pub enum ProjectOutcome {
    /// A project was created or duplicated; open it.
    Opened(ProjectSummary),
    /// A project document was opened.
    Loaded(Box<Project>),
    /// A row was renamed in place.
    Renamed(ProjectSummary),
    /// A project was removed.
    Deleted(ProjectId),
    /// The bundle folder was handed to the file manager.
    Revealed(ProjectSummary),
    /// A folder picker should run next.
    PickFolder,
}

/// Runs one action against a provider.
pub fn execute<P: ProjectProvider>(
    provider: &mut P,
    action: &ProjectAction,
) -> Result<ProjectOutcome, StorageError> {
    match action {
        ProjectAction::New => provider
            .create("Untitled project")
            .map(ProjectOutcome::Opened),
        ProjectAction::Open(id) => provider
            .open(id)
            .map(|project| ProjectOutcome::Loaded(Box::new(project))),
        ProjectAction::OpenFolder => Ok(ProjectOutcome::PickFolder),
        ProjectAction::Rename { id, name } => {
            provider.rename(id, name).map(ProjectOutcome::Renamed)
        }
        ProjectAction::Duplicate(id) => provider.duplicate(id).map(ProjectOutcome::Opened),
        ProjectAction::Delete(id) => {
            provider.delete(id)?;
            Ok(ProjectOutcome::Deleted(id.clone()))
        }
        ProjectAction::Reveal(id) => {
            let summary = provider
                .list()?
                .into_iter()
                .find(|entry| &entry.id == id)
                .ok_or_else(|| StorageError::NotFound {
                    path: format!("project {id}"),
                })?;
            let path = provider.reveal(id)?;
            // A reveal failure is a notification, not a reason to lose the row.
            if let Err(error) = reveal::reveal(&path) {
                tracing::warn!(%error, "could not reveal project");
            }
            Ok(ProjectOutcome::Revealed(summary))
        }
    }
}

/// Project menu state.
#[derive(Debug)]
pub struct ProjectMenu {
    /// Whether the popover is mounted.
    pub open: bool,
    /// Recent projects, newest first.
    pub recent: Vec<ProjectSummary>,
    /// The open project.
    pub current: Option<ProjectId>,
    /// Name draft for the rename field.
    pub draft: TextEdit,
    /// The delete confirmation is showing.
    pub confirming_delete: bool,
    /// An action is running.
    pub busy: bool,
    /// Last failure, already user-readable.
    pub error: Option<String>,
    /// Action waiting for the app's IO worker.
    pub pending: Option<ProjectAction>,
}

impl Default for ProjectMenu {
    fn default() -> Self {
        Self {
            open: false,
            recent: Vec::new(),
            current: None,
            draft: TextEdit::new(""),
            confirming_delete: false,
            busy: false,
            error: None,
            pending: None,
        }
    }
}

impl ProjectMenu {
    /// Opens the menu over a project list.
    pub fn open_with(&mut self, recent: Vec<ProjectSummary>, current: Option<ProjectId>) {
        self.open = true;
        self.confirming_delete = false;
        self.error = None;
        self.set_recent(recent, current);
    }

    /// Replaces the list and keeps the draft in sync with the current name.
    pub fn set_recent(&mut self, recent: Vec<ProjectSummary>, current: Option<ProjectId>) {
        self.current = current;
        let name = self
            .current_name()
            .map(ToOwned::to_owned)
            .unwrap_or_default();
        self.draft = TextEdit::new(&name);
        self.recent = recent;
    }

    /// Closes the menu.
    pub fn close(&mut self) {
        self.open = false;
        self.confirming_delete = false;
    }

    /// The current project's summary, when it is in the list.
    #[must_use]
    pub fn current_summary(&self) -> Option<&ProjectSummary> {
        let id = self.current.as_ref()?;
        self.recent.iter().find(|entry| &entry.id == id)
    }

    /// The current project's name.
    #[must_use]
    pub fn current_name(&self) -> Option<&str> {
        self.current_summary().map(|entry| entry.name.as_str())
    }

    /// Whether the list is empty, so the editor shows its welcome state.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.recent.is_empty()
    }

    /// Enqueues an action, closing the popover for destructive or switching actions.
    pub fn request(&mut self, action: ProjectAction) {
        self.pending = Some(action);
        self.open = false;
        self.confirming_delete = false;
    }

    /// Takes the queued action.
    pub fn take(&mut self) -> Option<ProjectAction> {
        self.pending.take()
    }

    /// Queues a rename when the draft differs from the current name.
    pub fn commit_rename(&mut self) {
        let Some(id) = self.current.clone() else {
            return;
        };
        let name = self.draft.text.trim().to_owned();
        if name.is_empty() {
            self.error = Some("A project needs a name.".to_owned());
            return;
        }
        if self.current_name() == Some(name.as_str()) {
            return;
        }
        self.request(ProjectAction::Rename { id, name });
    }

    /// First press asks for confirmation; the second enqueues the delete.
    pub fn request_delete(&mut self) {
        if !self.confirming_delete {
            self.confirming_delete = true;
            return;
        }
        if let Some(id) = self.current.clone() {
            self.request(ProjectAction::Delete(id));
        }
    }

    /// Applies a completed rename to the local list.
    pub fn renamed(&mut self, summary: ProjectSummary) {
        if let Some(entry) = self.recent.iter_mut().find(|entry| entry.id == summary.id) {
            entry.name = summary.name;
            entry.updated_at = summary.updated_at;
        }
        self.busy = false;
    }

    /// Applies a completed delete to the local list.
    pub fn deleted(&mut self, id: &ProjectId) {
        self.recent.retain(|entry| &entry.id != id);
        if self.current.as_ref() == Some(id) {
            self.current = self.recent.first().map(|entry| entry.id.clone());
        }
        self.busy = false;
    }
}

/// State the project menu renders from.
pub trait ProjectHost: 'static {
    /// Borrows the menu.
    fn menu(&self) -> &ProjectMenu;

    /// Mutably borrows the menu.
    fn menu_mut(&mut self) -> &mut ProjectMenu;

    /// Borrows the rename field's text buffer.
    fn name_edit(&mut self) -> &mut TextEdit;

    /// Closes the menu.
    fn close_menu(&mut self);
}

/// Renders the project popover. `None` when closed.
#[must_use]
pub fn view<S: ProjectHost>(host: &S) -> Option<El> {
    let menu = host.menu();
    if !menu.open {
        return None;
    }
    let p = palette();
    let name = menu.current_name().unwrap_or("Project").to_owned();
    let menu_el = col()
        .w(320.0)
        .max_h(520.0)
        .child(
            row()
                .h(48.0)
                .px(12.0)
                .gap(9.0)
                .items_center()
                .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
                .child(
                    el().size(30.0, 30.0)
                        .radius(7.0)
                        .items_center()
                        .justify_center()
                        .fill(p.field)
                        .border(1.0, p.line_strong)
                        .child(icon(&icons::Film, 15.0).color(p.muted)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(ui::section_label("PROJECT"))
                        .child(
                            text(name)
                                .font(TextStyle::new(12.0, 520.0))
                                .color(p.ink)
                                .truncate(),
                        ),
                )
                .child(ui::icon_button(
                    &icons::FolderOpen,
                    "Show in file manager",
                    Size::Sm,
                    |s: &mut S| {
                        if let Some(id) = s.menu().current.clone() {
                            s.menu_mut().request(ProjectAction::Reveal(id));
                        }
                    },
                )),
        )
        .child(rename_row(host))
        .child(action_row::<S>())
        .child(recent_list::<S>(menu))
        .child(footer::<S>(menu));
    ui::popover("project-menu", true, S::close_menu, menu_el)
}

fn rename_row<S: ProjectHost>(host: &S) -> El {
    let p = palette();
    let menu = host.menu();
    let changed = !menu.draft.text.trim().is_empty()
        && menu.draft.text.trim() != menu.current_name().unwrap_or_default();
    col()
        .w_full()
        .gap(4.0)
        .padding(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(ui::section_label("PROJECT NAME"))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(
                    rune::text_input(&menu.draft, TextStyle::new(11.5, 440.0))
                        .key("project-menu/name")
                        .grow(1.0)
                        .h(28.0)
                        .single_line()
                        .placeholder("Project name", p.ghost)
                        .on_edit(S::name_edit)
                        .on_submit(|s: &mut S, _| s.menu_mut().commit_rename()),
                )
                .child(
                    ui::button("Rename", Variant::Secondary, Size::Sm, |s: &mut S| {
                        s.menu_mut().commit_rename()
                    })
                    .key("project-menu/rename"),
                )
                .disabled(!changed),
        )
}

fn action_row<S: ProjectHost>() -> El {
    row()
        .w_full()
        .gap(6.0)
        .padding(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], palette().line)
        .child(
            ui::button_with_icon(
                &icons::Plus,
                "New project",
                Variant::Secondary,
                Size::Sm,
                |s: &mut S| {
                    s.menu_mut().request(ProjectAction::New);
                },
            )
            .key("project-menu/new")
            .grow(1.0),
        )
        .child(
            ui::button_with_icon(
                &icons::Layers,
                "Duplicate",
                Variant::Ghost,
                Size::Sm,
                |s: &mut S| {
                    if let Some(id) = s.menu().current.clone() {
                        s.menu_mut().request(ProjectAction::Duplicate(id));
                    }
                },
            )
            .key("project-menu/duplicate")
            .grow(1.0),
        )
}

fn recent_list<S: ProjectHost>(menu: &ProjectMenu) -> El {
    let p = palette();
    let mut list = col()
        .w_full()
        .gap(2.0)
        .padding(8.0)
        .max_h(240.0)
        .scroll(rune::ScrollSpec::default());
    list = list.child(
        row()
            .w_full()
            .px(4.0)
            .child(ui::section_label("RECENT PROJECTS"))
            .child(el().grow(1.0))
            .child(
                text(format!("{}", menu.recent.len()))
                    .font(TextStyle::new(9.0, 480.0).mono())
                    .color(p.ghost),
            ),
    );
    if menu.recent.is_empty() {
        list = list.child(
            text("No saved projects yet. Create one to start editing.")
                .font(TextStyle::new(10.5, 420.0))
                .color(p.faint),
        );
        return list;
    }
    for entry in &menu.recent {
        let current = menu.current.as_ref() == Some(&entry.id);
        let id = entry.id.clone();
        let reveal_id = entry.id.clone();
        list = list.child(
            row()
                .key(format!("project-menu/open/{}", entry.id))
                .role("option")
                .label(format!("Open {}", entry.name))
                .checked(current)
                .focusable(true)
                .w_full()
                .h(38.0)
                .px(6.0)
                .gap(7.0)
                .radius(6.0)
                .items_center()
                .fill(if current {
                    p.raised
                } else {
                    rune::Color::default()
                })
                .hover_fill(p.hover)
                .motion(motion::CONTROL)
                .on_press(move |s: &mut S| {
                    s.menu_mut().request(ProjectAction::Open(id.clone()));
                })
                .child(
                    el().size(22.0, 22.0)
                        .radius(5.0)
                        .items_center()
                        .justify_center()
                        .fill(if current { p.steel_soft } else { p.sunken })
                        .border(1.0, if current { p.steel_dim } else { p.line })
                        .child(icon(&icons::Film, 11.0).color(if current {
                            p.steel
                        } else {
                            p.faint
                        })),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(
                            text(entry.name.clone())
                                .font(TextStyle::new(11.5, 500.0))
                                .color(p.ink)
                                .truncate(),
                        )
                        .child(
                            text(if current {
                                "Open now".to_owned()
                            } else {
                                format_project_updated(&entry.updated_at, now_ms())
                            })
                            .font(TextStyle::new(9.5, 420.0))
                            .color(p.faint)
                            .truncate(),
                        ),
                )
                .child(if current {
                    icon(&icons::Check, 12.0).color(p.steel)
                } else {
                    el().w(12.0)
                })
                .child(ui::icon_button(
                    &icons::FolderOpen,
                    format!("Show {} in file manager", entry.name),
                    Size::Sm,
                    move |s: &mut S| {
                        s.menu_mut()
                            .request(ProjectAction::Reveal(reveal_id.clone()));
                    },
                )),
        );
    }
    list
}

fn footer<S: ProjectHost>(menu: &ProjectMenu) -> El {
    let p = palette();
    if menu.confirming_delete {
        return row()
            .w_full()
            .h(42.0)
            .px(10.0)
            .gap(6.0)
            .items_center()
            .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
            .child(
                text("Delete this project? This cannot be undone.")
                    .font(TextStyle::new(10.0, 420.0))
                    .color(p.faint)
                    .grow(1.0),
            )
            .child(
                ui::button("Keep", Variant::Ghost, Size::Sm, |s: &mut S| {
                    s.menu_mut().confirming_delete = false;
                })
                .key("project-menu/keep"),
            )
            .child(
                ui::button("Delete", Variant::Danger, Size::Sm, |s: &mut S| {
                    s.menu_mut().request_delete();
                })
                .key("project-menu/delete"),
            );
    }
    row()
        .w_full()
        .h(42.0)
        .px(10.0)
        .gap(6.0)
        .items_center()
        .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
        .child(
            text("Saved on this device only")
                .font(TextStyle::new(9.5, 420.0))
                .color(p.faint)
                .grow(1.0),
        )
        .child(
            ui::button_with_icon(
                &icons::Trash,
                "Delete",
                Variant::Ghost,
                Size::Sm,
                |s: &mut S| s.menu_mut().request_delete(),
            )
            .key("project-menu/delete"),
        )
        .child(
            ui::button("Close", Variant::Ghost, Size::Sm, S::close_menu).key("project-menu/close"),
        )
}

fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::library::DemoLibrary;

    #[test]
    fn actions_execute_against_the_demo_provider() {
        let mut provider = DemoLibrary::new();
        let created = match execute(&mut provider, &ProjectAction::New).expect("new") {
            ProjectOutcome::Opened(summary) => summary,
            other => panic!("unexpected {other:?}"),
        };
        match execute(
            &mut provider,
            &ProjectAction::Rename {
                id: created.id.clone(),
                name: "Renamed".to_owned(),
            },
        )
        .expect("rename")
        {
            ProjectOutcome::Renamed(summary) => assert_eq!(summary.name, "Renamed"),
            other => panic!("unexpected {other:?}"),
        }
        match execute(&mut provider, &ProjectAction::Duplicate(created.id.clone())).expect("dup") {
            ProjectOutcome::Opened(summary) => assert!(summary.name.ends_with("copy")),
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(
            execute(&mut provider, &ProjectAction::Delete(created.id.clone())).expect("delete"),
            ProjectOutcome::Deleted(_)
        ));
        assert!(
            provider
                .list()
                .expect("list")
                .iter()
                .all(|entry| entry.id != created.id)
        );
    }

    #[test]
    fn menu_commit_rename_ignores_an_unchanged_draft() {
        let mut menu = ProjectMenu::default();
        menu.set_recent(
            DemoLibrary::new().list().expect("list"),
            Some(ProjectId::from("demo-ship-faster")),
        );
        menu.commit_rename();
        assert!(menu.pending.is_none(), "unchanged name is a no-op");
        menu.draft = TextEdit::new("New name");
        menu.commit_rename();
        assert!(matches!(menu.pending, Some(ProjectAction::Rename { .. })));
    }

    #[test]
    fn delete_needs_two_presses() {
        let mut menu = ProjectMenu::default();
        menu.set_recent(
            DemoLibrary::new().list().expect("list"),
            Some(ProjectId::from("demo-ship-faster")),
        );
        menu.request_delete();
        assert!(menu.confirming_delete);
        assert!(menu.pending.is_none());
        menu.request_delete();
        assert!(matches!(menu.pending, Some(ProjectAction::Delete(_))));
    }
}
