//! The project menu state machine.
use super::format::{format_project_updated, now_ms};
use super::library::{ProjectProvider, ProjectSummary};
use super::reveal;
use crate::icons;
use crate::theme::{motion, palette};
use crate::ui::{self, ElExt, Size, Variant, caption, hrow, lbl, mono, spacer, vcol};
use ezdit_core::ProjectId;
use ezdit_model::Project;
use ezdit_storage::StorageError;
use rune::{Color, El, col, el, icon, text};
use rune::{edit::TextEdit, tok::TextStyle};
#[derive(Clone, Debug, PartialEq, Eq)]
/// One command the menu enqueues for the app's IO worker.
pub enum ProjectAction {
    /// Create a blank project.
    New,
    /// Open an existing project by id.
    Open(ProjectId),
    /// Open a bundle folder chosen by the user.
    OpenFolder,
    /// Rename a project.
    Rename {
        /// Id of the project to rename.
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
#[derive(Clone, Debug)]
/// What running a [`ProjectAction`] produced.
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
            .map(|p| ProjectOutcome::Loaded(Box::new(p))),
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
            if let Err(error) = reveal::reveal(&path) {
                tracing::warn!(%error, "could not reveal project");
            }
            Ok(ProjectOutcome::Revealed(summary))
        }
    }
}
#[derive(Debug, Default)]
pub(crate) struct ProjectMenu {
    pub(crate) open: bool,
    pub(crate) recent: Vec<ProjectSummary>,
    pub(crate) current: Option<ProjectId>,
    pub(crate) draft: TextEdit,
    pub(crate) confirming_delete: bool,
    pub(crate) busy: bool,
    pub(crate) error: Option<String>,
    pub(crate) pending: Option<ProjectAction>,
}
impl ProjectMenu {
    pub(crate) fn open_with(&mut self, recent: Vec<ProjectSummary>, current: Option<ProjectId>) {
        self.open = true;
        self.confirming_delete = false;
        self.error = None;
        self.set_recent(recent, current);
    }
    pub(crate) fn set_recent(&mut self, recent: Vec<ProjectSummary>, current: Option<ProjectId>) {
        self.current = current;
        let name = self.current_name().unwrap_or_default().to_owned();
        self.draft = TextEdit::new(&name);
        self.recent = recent;
    }
    pub(crate) fn request_current(&mut self, make: fn(ProjectId) -> ProjectAction) {
        if let Some(id) = self.current.clone() {
            self.request(make(id));
        }
    }
    pub(crate) fn close(&mut self) {
        self.open = false;
        self.confirming_delete = false;
    }
    pub(crate) fn current_summary(&self) -> Option<&ProjectSummary> {
        let id = self.current.as_ref()?;
        self.recent.iter().find(|entry| &entry.id == id)
    }
    pub(crate) fn current_name(&self) -> Option<&str> {
        self.current_summary().map(|entry| entry.name.as_str())
    }
    pub(crate) fn request(&mut self, action: ProjectAction) {
        self.pending = Some(action);
        self.open = false;
        self.confirming_delete = false;
    }
    pub(crate) fn take(&mut self) -> Option<ProjectAction> {
        self.pending.take()
    }
    pub(crate) fn commit_rename(&mut self) {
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
    pub(crate) fn request_delete(&mut self) {
        if !self.confirming_delete {
            self.confirming_delete = true;
            return;
        }
        if let Some(id) = self.current.clone() {
            self.request(ProjectAction::Delete(id));
        }
    }
    pub(crate) fn renamed(&mut self, summary: ProjectSummary) {
        if let Some(entry) = self.recent.iter_mut().find(|entry| entry.id == summary.id) {
            entry.name = summary.name;
            entry.updated_at = summary.updated_at;
        }
        self.busy = false;
    }
    pub(crate) fn deleted(&mut self, id: &ProjectId) {
        self.recent.retain(|entry| &entry.id != id);
        if self.current.as_ref() == Some(id) {
            self.current = self.recent.first().map(|entry| entry.id.clone());
        }
        self.busy = false;
    }
}
pub(crate) trait ProjectHost: 'static {
    fn menu(&self) -> &ProjectMenu;
    fn menu_mut(&mut self) -> &mut ProjectMenu;
    fn name_edit(&mut self) -> &mut TextEdit;
    fn close_menu(&mut self);
}
pub(crate) fn view<S: ProjectHost>(host: &S) -> Option<El> {
    let menu = host.menu();
    if !menu.open {
        return None;
    }
    let p = palette();
    let name = menu.current_name().unwrap_or("Project").to_owned();
    let tile = el()
        .size(30.0, 30.0)
        .centered()
        .surface(7.0, p.field, p.line_strong)
        .child(icon(&icons::Film, 15.0).color(p.muted));
    let names = col()
        .grow(1.0)
        .min_w(0.0)
        .child(ui::section_label("PROJECT"))
        .child(lbl(name, p.ink).truncate());
    let header = hrow(9.0)
        .h(48.0)
        .px(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .children([tile, names])
        .child(ui::icon_button(
            &icons::FolderOpen,
            "Show in file manager",
            Size::Sm,
            |s: &mut S| s.menu_mut().request_current(ProjectAction::Reveal),
        ));
    let menu_el = col()
        .w(320.0)
        .max_h(520.0)
        .children([
            header,
            rename_row(host),
            action_row::<S>(),
            recent_list::<S>(menu),
        ])
        .child(footer::<S>(menu));
    ui::popover("project-menu", true, S::close_menu, menu_el)
}
fn rename_row<S: ProjectHost>(host: &S) -> El {
    let p = palette();
    let menu = host.menu();
    let changed = !menu.draft.text.trim().is_empty()
        && menu.draft.text.trim() != menu.current_name().unwrap_or_default();
    let field = rune::text_input(&menu.draft, TextStyle::new(11.5, 440.0))
        .key("project-menu/name")
        .grow(1.0)
        .h(28.0)
        .single_line()
        .placeholder("Project name", p.ghost)
        .on_edit(S::name_edit)
        .on_submit(|s: &mut S, _| s.menu_mut().commit_rename());
    let rename_btn = ui::button("Rename", Variant::Secondary, Size::Sm, |s: &mut S| {
        s.menu_mut().commit_rename()
    })
    .key("project-menu/rename");
    vcol(4.0)
        .w_full()
        .padding(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(ui::section_label("PROJECT NAME"))
        .child(
            hrow(6.0)
                .w_full()
                .children([field, rename_btn])
                .disabled(!changed),
        )
}
fn action_row<S: ProjectHost>() -> El {
    let new_btn = ui::button_with_icon(
        &icons::Plus,
        "New project",
        Variant::Secondary,
        Size::Sm,
        |s: &mut S| s.menu_mut().request(ProjectAction::New),
    )
    .key("project-menu/new")
    .grow(1.0);
    let dup_btn = ui::button_with_icon(
        &icons::Layers,
        "Duplicate",
        Variant::Ghost,
        Size::Sm,
        |s: &mut S| s.menu_mut().request_current(ProjectAction::Duplicate),
    )
    .key("project-menu/duplicate")
    .grow(1.0);
    hrow(6.0)
        .w_full()
        .padding(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], palette().line)
        .children([new_btn, dup_btn])
}
pub(crate) fn entry_icon(
    fill: rune::Color,
    line: rune::Color,
    glyph_color: rune::Color,
    size: f32,
    glyph: f32,
) -> El {
    el().size(size, size)
        .centered()
        .surface(5.0, fill, line)
        .child(icon(&icons::Film, glyph).color(glyph_color))
}
pub(crate) fn entry_text(
    entry: &super::library::ProjectSummary,
    subtitle: String,
    ns: f32,
    ss: f32,
) -> El {
    let p = palette();
    let n = text(entry.name.clone())
        .font(TextStyle::new(ns, 500.0))
        .color(p.ink)
        .truncate();
    let s = text(subtitle)
        .font(TextStyle::new(ss, 420.0))
        .color(p.faint)
        .truncate();
    col().grow(1.0).min_w(0.0).child(n).child(s)
}
fn recent_list<S: ProjectHost>(menu: &ProjectMenu) -> El {
    let p = palette();
    let mut list = col()
        .w_full()
        .gap(2.0)
        .padding(8.0)
        .max_h(240.0)
        .scroll(rune::ScrollSpec::default());
    let count = mono(format!("{}", menu.recent.len()), p.ghost);
    let header = hrow(0.0)
        .w_full()
        .px(4.0)
        .children([ui::section_label("RECENT PROJECTS"), spacer()])
        .child(count);
    list = list.child(header);
    if menu.recent.is_empty() {
        return list.child(caption(
            "No saved projects yet. Create one to start editing.",
            p.faint,
        ));
    }
    for entry in &menu.recent {
        let current = menu.current.as_ref() == Some(&entry.id);
        let id = entry.id.clone();
        let reveal_id = entry.id.clone();
        let (fill, line, glyph) = if current {
            (p.steel_soft, p.steel_dim, p.steel)
        } else {
            (p.sunken, p.line, p.faint)
        };
        let subtitle = if current {
            "Open now".to_owned()
        } else {
            format_project_updated(&entry.updated_at, now_ms())
        };
        let check = if current {
            icon(&icons::Check, 12.0).color(p.steel)
        } else {
            el().w(12.0)
        };
        let reveal = ui::icon_button(
            &icons::FolderOpen,
            format!("Show {} in file manager", entry.name),
            Size::Sm,
            move |s: &mut S| {
                s.menu_mut()
                    .request(ProjectAction::Reveal(reveal_id.clone()))
            },
        );
        let row_el = hrow(7.0)
            .irow(
                format!("project-menu/open/{}", entry.id),
                "option",
                format!("Open {}", entry.name),
                38.0,
            )
            .checked(current)
            .w_full()
            .px(6.0)
            .radius(6.0)
            .fill([Color::default(), p.raised][current as usize])
            .hover_fill(p.hover)
            .motion(motion::CONTROL)
            .on_press(move |s: &mut S| s.menu_mut().request(ProjectAction::Open(id.clone())))
            .child(entry_icon(fill, line, glyph, 22.0, 11.0))
            .children([entry_text(entry, subtitle, 11.5, 9.5), check])
            .child(reveal);
        list = list.child(row_el);
    }
    list
}
fn footer<S: ProjectHost>(menu: &ProjectMenu) -> El {
    if menu.confirming_delete {
        let keep = ui::button("Keep", Variant::Ghost, Size::Sm, |s: &mut S| {
            s.menu_mut().confirming_delete = false
        })
        .key("project-menu/keep");
        let del = ui::button("Delete", Variant::Danger, Size::Sm, |s: &mut S| {
            s.menu_mut().request_delete()
        })
        .key("project-menu/delete");
        return footer_row(
            "Delete this project? This cannot be undone.",
            vec![keep, del],
        );
    }
    let del = ui::button_with_icon(
        &icons::Trash,
        "Delete",
        Variant::Ghost,
        Size::Sm,
        |s: &mut S| s.menu_mut().request_delete(),
    )
    .key("project-menu/delete");
    let close =
        ui::button("Close", Variant::Ghost, Size::Sm, S::close_menu).key("project-menu/close");
    footer_row("Saved on this device only", vec![del, close])
}
fn footer_row(message: &str, buttons: Vec<El>) -> El {
    let p = palette();
    hrow(6.0)
        .w_full()
        .h(42.0)
        .px(10.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
        .child(caption(message, p.faint).grow(1.0))
        .children(buttons)
}
