//! The document store: project, undo history, transactions and change notifications.
use crate::ClipId;
use crate::history::History;
use crate::schema::{Clip, Project};
use std::sync::Arc;
/// A pure edit command: mutate the project and return `true` when something changed.
pub type EditCommand = Box<dyn FnOnce(&mut Project) -> bool + Send>;
type Listener = Arc<dyn Fn()>;
/// The document store: project, undo history, transactions and change notifications.
pub struct Store {
    project: Arc<Project>,
    history: History,
    selected_clip: Option<ClipId>,
    listeners: Vec<(u64, Listener)>,
    next_listener: u64,
}
impl Store {
    /// Creates a store around an existing project with empty history.
    pub fn new(project: Project) -> Self {
        Self {
            project: Arc::new(project),
            history: History::new(),
            selected_clip: None,
            listeners: Vec::new(),
            next_listener: 1,
        }
    }
    /// Borrows the current project.
    pub fn project(&self) -> &Project {
        &self.project
    }
    /// Returns a cheap snapshot other threads may hold.
    pub fn project_arc(&self) -> Arc<Project> {
        Arc::clone(&self.project)
    }
    /// Returns the selected clip id, if any.
    pub fn selected_clip(&self) -> Option<&ClipId> {
        self.selected_clip.as_ref()
    }
    /// Replaces the selection and notifies listeners.
    pub fn select_clip(&mut self, clip: Option<ClipId>) {
        if self.selected_clip == clip {
            return;
        }
        self.selected_clip = clip;
        self.notify();
    }
    /// Runs one edit command as a single undo entry.
    pub fn execute(&mut self, label: impl Into<String>, command: EditCommand) -> bool {
        let label = label.into();
        let previous = Arc::clone(&self.project);
        if !command(Arc::make_mut(&mut self.project)) {
            // Restore the previous Arc so `ptr_eq` observers see no change.
            self.project = previous;
            return false;
        }
        if !self.history.in_transaction() {
            self.history.record(label, previous);
        }
        self.notify();
        true
    }
    /// Replaces the current project with an already-built snapshot as one undo entry.
    pub fn replace(&mut self, label: impl Into<String>, next: Arc<Project>) -> bool {
        if Arc::ptr_eq(&self.project, &next) || *next == *self.project {
            return false;
        }
        if !self.history.in_transaction() {
            self.history.record(label, Arc::clone(&self.project));
        }
        self.project = next;
        self.notify();
        true
    }
    /// Starts a transaction. Nested calls only increase the depth.
    pub fn begin_transaction(&mut self, label: impl Into<String>) {
        self.history.begin(label, Arc::clone(&self.project));
    }
    /// Commits the outermost transaction as one undo entry.
    pub fn commit_transaction(&mut self) {
        if self.history.commit(&self.project) {
            self.notify();
        }
    }
    /// Cancels the open transaction and restores its starting snapshot.
    pub fn cancel_transaction(&mut self) {
        if let Some(snapshot) = self.history.cancel() {
            self.project = snapshot;
            self.notify();
        }
    }
    /// Returns `true` while a transaction is open.
    pub fn in_transaction(&self) -> bool {
        self.history.in_transaction()
    }
    /// Undoes the last entry. Inside a transaction this cancels the gesture instead.
    pub fn undo(&mut self) -> bool {
        let mut project = Arc::clone(&self.project);
        if !self.history.undo(&mut project) {
            return false;
        }
        self.project = project;
        self.notify();
        true
    }
    /// Redoes the last undone entry.
    pub fn redo(&mut self) -> bool {
        let mut project = Arc::clone(&self.project);
        if !self.history.redo(&mut project) {
            return false;
        }
        self.project = project;
        self.notify();
        true
    }
    /// Returns `true` when there is something to undo.
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }
    /// Returns `true` when there is something to redo.
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }
    /// Returns the number of undo entries.
    pub fn history_len(&self) -> usize {
        self.history.len()
    }
    /// Replaces the document and clears history, selection and any transaction.
    pub fn load_project(&mut self, project: Project) {
        self.project = Arc::new(project);
        self.history.clear();
        self.selected_clip = None;
        self.notify();
    }
    /// Subscribes to document changes. Returns an id for [`Store::unsubscribe`].
    pub fn subscribe(&mut self, listener: impl Fn() + 'static) -> u64 {
        let id = self.next_listener;
        self.next_listener += 1;
        self.listeners.push((id, Arc::new(listener)));
        id
    }
    /// Removes a listener registered with [`Store::subscribe`].
    pub fn unsubscribe(&mut self, id: u64) {
        self.listeners.retain(|(listener_id, _)| *listener_id != id);
    }
    /// Iterates every clip on every track.
    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.project.clips()
    }
    fn notify(&self) {
        for (_, listener) in &self.listeners {
            listener();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectId;
    use crate::history::HISTORY_LIMIT;
    use std::sync::atomic::{AtomicUsize, Ordering};
    fn store() -> Store {
        Store::new(Project::blank(ProjectId::from("p"), "Untitled"))
    }
    fn rename(name: &'static str) -> EditCommand {
        Box::new(move |p: &mut Project| {
            if p.name == name {
                return false;
            }
            p.name = name.to_owned();
            true
        })
    }
    #[test]
    fn edits_transactions_caps_and_replace_cases() {
        let mut s = store();
        let snapshot = s.project_arc();
        assert!(!s.execute("Noop", rename("Untitled")));
        assert!(Arc::ptr_eq(&snapshot, &s.project_arc()));
        let touch: EditCommand = Box::new(|p: &mut Project| {
            p.name = "Untitled".to_owned();
            false
        });
        assert!(!s.execute("TouchNoop", touch));
        assert!(Arc::ptr_eq(&snapshot, &s.project_arc()) && s.history_len() == 0);
        assert!(s.execute("Rename", rename("A")) && s.execute("Rename", rename("B")));
        assert_eq!(s.history_len(), 2);
        assert!(s.undo());
        assert_eq!(s.project().name, "A");
        assert!(s.redo());
        assert_eq!(s.project().name, "B");
        assert_eq!(snapshot.name, "Untitled");
        assert!(!Arc::ptr_eq(&snapshot, &s.project_arc()));
        let mut s = store();
        s.begin_transaction("Drag");
        assert!(s.execute("Move", rename("A")) && s.execute("Move", rename("B")));
        assert_eq!(s.history_len(), 0);
        s.commit_transaction();
        assert_eq!(s.history_len(), 1);
        assert!(s.undo());
        assert_eq!(s.project().name, "Untitled");
        s.begin_transaction("Drag");
        s.execute("Move", rename("A"));
        s.cancel_transaction();
        assert_eq!(
            (s.project().name.as_str(), s.history_len()),
            ("Untitled", 0)
        );
        s.begin_transaction("Drag");
        s.execute("Move", rename("A"));
        assert!(s.undo());
        assert_eq!(s.project().name, "Untitled");
        assert!(!s.in_transaction() && !s.can_undo());
        let mut s = store();
        for index in 0..(HISTORY_LIMIT + 5) {
            let name = format!("Name {index}");
            let cmd: EditCommand = Box::new(move |p: &mut Project| {
                p.name = name.clone();
                true
            });
            s.execute("Rename", cmd);
        }
        assert_eq!(s.history_len(), HISTORY_LIMIT);
        let count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&count);
        let id = s.subscribe(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        s.execute("Rename", rename("A"));
        assert_eq!(count.load(Ordering::Relaxed), 1);
        s.unsubscribe(id);
        s.execute("Rename", rename("B"));
        assert_eq!(count.load(Ordering::Relaxed), 1);
        s.select_clip(Some(ClipId::from("c")));
        s.load_project(Project::blank(ProjectId::from("q"), "Fresh"));
        assert_eq!(s.project().name, "Fresh");
        assert_eq!(s.history_len(), 0);
        assert!(s.selected_clip().is_none() && !s.can_undo() && !s.can_redo());
        let mut s = store();
        let same = s.project_arc();
        assert!(!s.replace("SameArc", Arc::clone(&same)));
        let mut equal = (*same).clone();
        equal.name = "Untitled".to_owned();
        assert!(!s.replace("Equal", Arc::new(equal)) && s.history_len() == 0);
        let mut next = (*same).clone();
        next.name = "Replaced".to_owned();
        assert!(s.replace("Replace", Arc::new(next)));
        assert_eq!(
            (s.project().name.as_str(), s.history_len()),
            ("Replaced", 1)
        );
        assert!(s.undo());
        assert_eq!(s.project().name, "Untitled");
        assert!(s.redo());
        assert_eq!(s.project().name, "Replaced");
        s.begin_transaction("Drag");
        let mut next = (*s.project_arc()).clone();
        next.name = "Dragged".to_owned();
        assert!(s.replace("Move", Arc::new(next)) && s.history_len() == 1);
        s.commit_transaction();
        assert_eq!(s.history_len(), 2);
        assert!(s.undo());
        assert_eq!(s.project().name, "Replaced");
    }
}
