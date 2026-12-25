#![forbid(unsafe_code)]
//! The ezdit desktop application: a Rune shell over the ezdit engine.
pub mod app;
pub mod cli;
pub(crate) mod command_palette;
pub(crate) mod dialogs;
pub(crate) mod engines;
pub mod flows;
pub(crate) mod fonts;
pub(crate) mod icons;
pub(crate) mod inspector;
pub mod media;
pub mod preview;
pub mod projects;
pub mod recorder;
pub(crate) mod shell;
pub(crate) mod shortcuts;
#[cfg(test)]
pub(crate) mod testkit;
pub(crate) mod theme;
pub(crate) mod timeline;
pub(crate) mod toasts;
pub(crate) mod ui;
pub(crate) mod work;
