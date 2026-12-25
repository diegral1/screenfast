//! The on-disk project library.
use super::format::{sanitize_stem, slugify};
use ezdit_core::ProjectId;
use ezdit_model::Project;
use ezdit_storage::{
    Bundle, LibraryEntry, LibraryStore, ProjectBundle, StorageError, delete_bundle, now_iso8601,
};
use std::fs;
use std::path::{Path, PathBuf};
fn not_found(id: &ProjectId) -> StorageError {
    StorageError::NotFound {
        path: format!("project {id}"),
    }
}
fn create_name(name: &str) -> &str {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        "Untitled project"
    } else {
        trimmed
    }
}
fn require_name(name: &str) -> Result<String, StorageError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(StorageError::InvalidProject {
            message: "A project needs a name.".to_owned(),
        });
    }
    Ok(trimmed.to_owned())
}
#[derive(Clone, Debug, PartialEq, Eq)]
/// One row in the project list.
pub struct ProjectSummary {
    /// Stable project id.
    pub id: ProjectId,
    /// Display name.
    pub name: String,
    pub(crate) path: PathBuf,
    pub(crate) updated_at: String,
}
impl From<LibraryEntry> for ProjectSummary {
    fn from(entry: LibraryEntry) -> Self {
        Self {
            id: entry.id,
            name: entry.name,
            path: entry.path,
            updated_at: entry.updated_at,
        }
    }
}
impl From<&LibraryEntry> for ProjectSummary {
    fn from(entry: &LibraryEntry) -> Self {
        Self {
            id: entry.id.clone(),
            name: entry.name.clone(),
            path: entry.path.clone(),
            updated_at: entry.updated_at.clone(),
        }
    }
}
/// The project operations the menu needs.
pub trait ProjectProvider {
    /// Recent projects, newest first.
    fn list(&self) -> Result<Vec<ProjectSummary>, StorageError>;
    /// The most recently opened project id.
    fn last_opened(&self) -> Option<ProjectId>;
    /// Reads a project document.
    fn open(&self, id: &ProjectId) -> Result<Project, StorageError>;
    /// Creates a blank project.
    fn create(&mut self, name: &str) -> Result<ProjectSummary, StorageError>;
    /// Renames a project in place.
    fn rename(&mut self, id: &ProjectId, name: &str) -> Result<ProjectSummary, StorageError>;
    /// Copies a project bundle under a new id and name.
    fn duplicate(&mut self, id: &ProjectId) -> Result<ProjectSummary, StorageError>;
    /// Deletes a project bundle and its library row.
    fn delete(&mut self, id: &ProjectId) -> Result<(), StorageError>;
    /// Returns the bundle folder for the file manager.
    fn reveal(&self, id: &ProjectId) -> Result<PathBuf, StorageError>;
}
#[derive(Debug)]
pub(crate) struct DiskLibrary {
    store: LibraryStore,
    root: PathBuf,
}
impl DiskLibrary {
    pub(crate) fn open(app_data: &Path, root: impl Into<PathBuf>) -> Result<Self, StorageError> {
        Ok(Self {
            store: LibraryStore::open(app_data)?,
            root: root.into(),
        })
    }
    fn entry(&self, id: &ProjectId) -> Result<ProjectSummary, StorageError> {
        self.store
            .newest_first()
            .into_iter()
            .find(|entry| &entry.id == id)
            .map(ProjectSummary::from)
            .ok_or_else(|| not_found(id))
    }
    fn unique_path(&self, name: &str) -> PathBuf {
        let stem = sanitize_stem(name, "Untitled");
        let mut candidate = self.root.join(format!("{stem}.ezdit"));
        let mut index = 2_u32;
        while candidate.exists() {
            candidate = self.root.join(format!("{stem} {index}.ezdit"));
            index += 1;
        }
        candidate
    }
    fn next_id(&self, seed: &str) -> ProjectId {
        let base = slugify(seed);
        let mut index = 1_u32;
        loop {
            let id = if index == 1 {
                base.clone()
            } else {
                format!("{base}-{index}")
            };
            let taken = self
                .store
                .index()
                .entries
                .iter()
                .any(|e| e.id.as_str() == id);
            if !taken {
                return ProjectId::from(id);
            }
            index += 1;
        }
    }
    pub(crate) fn ensure_project(
        &mut self,
        project: &Project,
    ) -> Result<ProjectSummary, StorageError> {
        if let Ok(existing) = self.entry(&project.id) {
            let bundle = Bundle::open(&existing.path)?;
            bundle.save(project)?;
            let summary = self.record(project, &existing.path);
            self.store.save()?;
            return Ok(summary);
        }
        let path = self.unique_path(&project.name);
        match Bundle::create(&path, project) {
            Ok(_) => {}
            Err(StorageError::AlreadyExists { .. }) => Bundle::open(&path)?.save(project)?,
            Err(error) => return Err(error),
        }
        let summary = self.record(project, &path);
        self.store.mark_opened(&project.id);
        self.store.save()?;
        Ok(summary)
    }
    fn record(&mut self, project: &Project, path: &Path) -> ProjectSummary {
        self.store.record_saved(project, path, None);
        ProjectSummary {
            id: project.id.clone(),
            name: project.name.clone(),
            path: path.to_path_buf(),
            updated_at: project.updated_at.clone(),
        }
    }
}
impl ProjectProvider for DiskLibrary {
    fn list(&self) -> Result<Vec<ProjectSummary>, StorageError> {
        Ok(self
            .store
            .newest_first()
            .into_iter()
            .map(ProjectSummary::from)
            .collect())
    }
    fn last_opened(&self) -> Option<ProjectId> {
        self.store.last_opened().cloned()
    }
    fn open(&self, id: &ProjectId) -> Result<Project, StorageError> {
        let entry = self.entry(id)?;
        Bundle::open(entry.path)?.load()
    }
    fn create(&mut self, name: &str) -> Result<ProjectSummary, StorageError> {
        let name = create_name(name);
        let path = self.unique_path(name);
        let id = self.next_id(&format!("project-{}", now_iso8601()));
        let mut project = Project::blank(id, name);
        project.created_at = now_iso8601();
        project.updated_at = project.created_at.clone();
        Bundle::create(&path, &project)?;
        let summary = self.record(&project, &path);
        self.store.mark_opened(&project.id);
        self.store.save()?;
        Ok(summary)
    }
    fn rename(&mut self, id: &ProjectId, name: &str) -> Result<ProjectSummary, StorageError> {
        let name = require_name(name)?;
        let entry = self.entry(id)?;
        let bundle = Bundle::open(&entry.path)?;
        let mut project = bundle.load()?;
        project.name = name.to_owned();
        project.updated_at = now_iso8601();
        bundle.save(&project)?;
        let summary = self.record(&project, &entry.path);
        self.store.save()?;
        Ok(summary)
    }
    fn duplicate(&mut self, id: &ProjectId) -> Result<ProjectSummary, StorageError> {
        let entry = self.entry(id)?;
        let bundle = Bundle::open(&entry.path)?;
        let source = bundle.load()?;
        let name = format!("{} copy", source.name);
        let path = self.unique_path(&name);
        let mut copy = source;
        copy.id = self.next_id(&format!("project-{}", now_iso8601()));
        copy.name = name;
        copy.created_at = now_iso8601();
        copy.updated_at = copy.created_at.clone();
        Bundle::create(&path, &copy)?;
        let new_bundle = Bundle::open(&path)?;
        copy_dir(&bundle.paths().media_dir(), &new_bundle.paths().media_dir())?;
        copy_dir(
            &bundle.paths().telemetry_dir(),
            &new_bundle.paths().telemetry_dir(),
        )?;
        let summary = self.record(&copy, &path);
        self.store.save()?;
        Ok(summary)
    }
    fn delete(&mut self, id: &ProjectId) -> Result<(), StorageError> {
        let entry = self.entry(id)?;
        if entry.path.exists() {
            delete_bundle(&entry.path)?;
        }
        self.store.remove(id);
        self.store.save()?;
        Ok(())
    }
    fn reveal(&self, id: &ProjectId) -> Result<PathBuf, StorageError> {
        let entry = self.entry(id)?;
        if entry.path.exists() {
            Ok(entry.path)
        } else {
            Err(StorageError::NotFound {
                path: entry.path.display().to_string(),
            })
        }
    }
}
fn copy_dir(from: &Path, to: &Path) -> Result<(), StorageError> {
    if !from.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(to).map_err(|error| StorageError::io(to, &error))?;
    for entry in fs::read_dir(from).map_err(|error| StorageError::io(from, &error))? {
        let entry = entry.map_err(|error| StorageError::io(from, &error))?;
        let source = entry.path();
        if !source.is_file() {
            continue;
        }
        let destination = to.join(entry.file_name());
        fs::copy(&source, &destination).map_err(|error| StorageError::io(&destination, &error))?;
    }
    Ok(())
}
#[derive(Clone, Debug)]
/// An in-memory project list for headless tests and the welcome scene.
pub struct DemoLibrary {
    entries: Vec<ProjectSummary>,
    next: u64,
}
impl Default for DemoLibrary {
    fn default() -> Self {
        Self::new()
    }
}
impl DemoLibrary {
    /// One sample project, as a fresh install would have after saving the demo.
    pub fn new() -> Self {
        Self {
            entries: vec![ProjectSummary {
                id: ProjectId::from("demo-ship-faster"),
                name: "Demo — Ship faster".to_owned(),
                path: PathBuf::from("/demo/Demo — Ship faster.ezdit"),
                updated_at: "2026-12-04T09:00:00Z".to_owned(),
            }],
            next: 1,
        }
    }
    /// The current rows.
    pub fn entries(&self) -> &[ProjectSummary] {
        &self.entries
    }
    fn id(&mut self, name: &str) -> ProjectId {
        self.next += 1;
        let slug = slugify(name);
        ProjectId::from(format!("demo-{slug}-{}", self.next))
    }
}
impl ProjectProvider for DemoLibrary {
    fn list(&self) -> Result<Vec<ProjectSummary>, StorageError> {
        Ok(self.entries.clone())
    }
    fn last_opened(&self) -> Option<ProjectId> {
        self.entries.first().map(|entry| entry.id.clone())
    }
    fn open(&self, id: &ProjectId) -> Result<Project, StorageError> {
        let entry = self
            .entries
            .iter()
            .find(|entry| &entry.id == id)
            .ok_or_else(|| not_found(id))?;
        Ok(Project::blank(entry.id.clone(), entry.name.clone()))
    }
    fn create(&mut self, name: &str) -> Result<ProjectSummary, StorageError> {
        let name = create_name(name);
        let id = self.id(name);
        let summary = ProjectSummary {
            id,
            name: name.to_owned(),
            path: PathBuf::from(format!("/demo/{name}.ezdit")),
            updated_at: now_iso8601(),
        };
        self.entries.insert(0, summary.clone());
        Ok(summary)
    }
    fn rename(&mut self, id: &ProjectId, name: &str) -> Result<ProjectSummary, StorageError> {
        let name = require_name(name)?;
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| &entry.id == id)
            .ok_or_else(|| not_found(id))?;
        entry.name = name.to_owned();
        entry.updated_at = now_iso8601();
        Ok(entry.clone())
    }
    fn duplicate(&mut self, id: &ProjectId) -> Result<ProjectSummary, StorageError> {
        let source = self
            .entries
            .iter()
            .find(|entry| &entry.id == id)
            .cloned()
            .ok_or_else(|| not_found(id))?;
        let name = format!("{} copy", source.name);
        let id = self.id(&name);
        let summary = ProjectSummary {
            id,
            name,
            path: PathBuf::from(format!("{}.copy.ezdit", source.path.display())),
            updated_at: now_iso8601(),
        };
        self.entries.insert(0, summary.clone());
        Ok(summary)
    }
    fn delete(&mut self, id: &ProjectId) -> Result<(), StorageError> {
        self.entries.retain(|entry| &entry.id != id);
        Ok(())
    }
    fn reveal(&self, id: &ProjectId) -> Result<PathBuf, StorageError> {
        self.entries
            .iter()
            .find(|entry| &entry.id == id)
            .map(|entry| entry.path.clone())
            .ok_or_else(|| not_found(id))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_library_round_trips_every_menu_action() {
        let mut library = DemoLibrary::new();
        assert_eq!(library.list().expect("list").len(), 1);
        let created = library.create("Weekly demo").expect("create");
        assert_eq!(created.name, "Weekly demo");
        assert_eq!(library.list().expect("list")[0].id, created.id);
        let renamed = library.rename(&created.id, "Renamed demo").expect("rename");
        assert_eq!(renamed.name, "Renamed demo");
        let copy = library.duplicate(&created.id).expect("duplicate");
        assert_eq!(copy.name, "Renamed demo copy");
        library.delete(&created.id).expect("delete");
        assert!(
            library
                .list()
                .expect("list")
                .iter()
                .all(|e| e.id != created.id)
        );
        assert!(library.open(&copy.id).is_ok());
        assert!(library.reveal(&copy.id).is_ok());
    }
}
