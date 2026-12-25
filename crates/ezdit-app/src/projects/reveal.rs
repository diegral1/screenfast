use std::path::{Path, PathBuf};
use std::process::Command;
pub(crate) fn reveal_command(path: &Path) -> (&'static str, Vec<String>) {
    let path = path.to_path_buf();
    if cfg!(target_os = "macos") {
        ("open", vec!["-R".to_owned(), display(&path)])
    } else if cfg!(target_os = "windows") {
        ("explorer", vec![format!("/select,{}", display(&path))])
    } else {
        ("xdg-open", vec![display(&folder_of(&path))])
    }
}
pub(crate) fn reveal(path: &Path) -> Result<(), String> {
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
pub(crate) fn folder_of(path: &Path) -> PathBuf {
    path.parent()
        .map_or_else(|| path.to_path_buf(), Path::to_path_buf)
}
