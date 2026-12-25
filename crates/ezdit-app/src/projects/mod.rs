//! Project menu, welcome state and the on-disk project library.
pub(crate) mod format;
pub mod library;
pub mod menu;
pub(crate) mod reveal;
pub(crate) use library::ProjectSummary;
pub(crate) use menu::{ProjectAction, ProjectHost, ProjectMenu};
