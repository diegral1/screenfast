//! Reveal a project bundle in the platform file manager.
//!
//! The UI never blocks: this only spawns the platform's file manager and logs a failure. The
//! command builder is separate so tests can assert the platform arguments without launching
//! anything.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The program and arguments that reveal `path` in a file manager.
#[must_use]
pub fn reveal_command(path: &Path) -> (&'static str, Vec<String>) {
    let path = path.to_path_buf();
    if cfg!(target_os = "macos") {
        ("open", vec!["-R".to_owned(), display(&path)])
    } else if cfg!(target_os = "windows") {
        ("explorer", vec![format!("/select,{}", display(&path))])
    } else {
        // XDG portals are not uniformly available; opening the folder is the reliable fallback.
        let folder = path
            .parent()
            .map_or_else(|| path.clone(), Path::to_path_buf);
        ("xdg-open", vec![display(&folder)])
    }
}

/// Spawns the file manager. Returns a user-readable error when it could not start.
pub fn reveal(path: &Path) -> Result<(), String> {
    let (program, args) = reveal_command(path);
    Command::new(program)
        .args(&args)
        .spawn()
        .map(|_| ())
        .map_err(|error| {
            let message = format!(
                "Could not open {} in the file manager: {error}",
                display(path)
            );
            tracing::warn!(%message, "reveal failed");
            message
        })
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The parent folder of a bundle, used by the welcome scene's "Open folder" action.
#[must_use]
pub fn folder_of(path: &Path) -> PathBuf {
    path.parent()
        .map_or_else(|| path.to_path_buf(), Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_commands_target_the_platform() {
        let path = Path::new("/tmp/Demo.ezdit");
        let (program, args) = reveal_command(path);
        if cfg!(target_os = "macos") {
            assert_eq!(program, "open");
            assert_eq!(args.first().map(String::as_str), Some("-R"));
        } else if cfg!(target_os = "windows") {
            assert_eq!(program, "explorer");
            assert!(args[0].starts_with("/select,"));
        } else {
            assert_eq!(program, "xdg-open");
            assert_eq!(args, vec!["/tmp".to_owned()]);
        }
    }
}
