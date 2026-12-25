//! Output destinations: temp files, atomic replacement and cleanup.
use crate::{ExportContainer, ExportError, ExportTarget};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
value_struct! {
    OutputPlan; "A resolved destination.";
    #[derive(Clone, Debug)];
    "Final destination path." path: PathBuf;
    "True when the caller owns the file and may delete it via `ExportResult::cleanup`." temporary: bool;
}
pub(crate) fn container_extension(container: ExportContainer) -> &'static str {
    match container {
        ExportContainer::Mp4 => "mp4",
        ExportContainer::Webm => "webm",
        ExportContainer::Gif => "gif",
    }
}
pub(crate) fn sanitize_stem(filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or("export.mp4");
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    cleaned.trim().trim_start_matches('.').to_owned()
}
pub(crate) fn sanitize_filename(filename: &str) -> String {
    let trimmed = sanitize_stem(filename);
    if trimmed.is_empty() {
        "export.mp4".to_owned()
    } else {
        trimmed
    }
}
fn scratch_root(scratch_dir: Option<&Path>) -> PathBuf {
    scratch_dir.map_or_else(
        || std::env::temp_dir().join("ezdit-exports"),
        Path::to_path_buf,
    )
}
pub(crate) fn resolve_output(
    target: Option<&ExportTarget>,
    filename: &str,
    scratch_dir: Option<&Path>,
) -> Result<OutputPlan, ExportError> {
    let filename = sanitize_filename(filename);
    match target.unwrap_or(&ExportTarget::Auto) {
        ExportTarget::File { path } => {
            let path = if path.is_dir() {
                path.join(filename)
            } else {
                path.clone()
            };
            ensure_parent(&path)?;
            Ok(OutputPlan {
                path,
                temporary: false,
            })
        }
        ExportTarget::Bundle {
            filename: requested,
            keep_file,
        } => {
            let path = scratch_root(scratch_dir)
                .join(sanitize_filename(requested.as_deref().unwrap_or(&filename)));
            ensure_parent(&path)?;
            Ok(OutputPlan {
                path,
                temporary: !keep_file,
            })
        }
        ExportTarget::Memory | ExportTarget::Auto => Ok(OutputPlan {
            path: temporary_output(scratch_dir, &filename),
            temporary: true,
        }),
    }
}
fn ensure_parent(path: &Path) -> Result<(), ExportError> {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => {
            std::fs::create_dir_all(parent).map_err(|e| ExportError::Write {
                path: parent.display().to_string(),
                message: e.to_string(),
            })
        }
        _ => Ok(()),
    }
}
fn temporary_output(scratch_dir: Option<&Path>, filename: &str) -> PathBuf {
    let root = scratch_root(scratch_dir);
    root.join(unique_name(&root, filename))
}
pub(crate) fn temporary_path(directory: &Path, prefix: &str, extension: &str) -> PathBuf {
    directory.join(unique_name(directory, &format!("{prefix}.{extension}")))
}
fn unique_name(directory: &Path, filename: &str) -> String {
    let _ = std::fs::create_dir_all(directory);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let (stem, extension) = filename.rsplit_once('.').unwrap_or((filename, "mp4"));
    format!("{stem}-{}-{nanos}.{extension}", std::process::id())
}
pub(crate) fn part_path(final_path: &Path) -> PathBuf {
    let directory = final_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let name = final_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("export.mp4");
    temporary_path(&directory, &format!("{name}.part"), "tmp")
}
pub(crate) fn atomic_replace(part_path: &Path, final_path: &Path) -> Result<(), ExportError> {
    let write_err = |e: std::io::Error| ExportError::Write {
        path: final_path.display().to_string(),
        message: e.to_string(),
    };
    match std::fs::rename(part_path, final_path) {
        Ok(()) => Ok(()),
        // Windows refuses to rename over an existing file.
        Err(_) if final_path.exists() => {
            std::fs::remove_file(final_path).map_err(write_err)?;
            std::fs::rename(part_path, final_path).map_err(write_err)
        }
        Err(error) => Err(write_err(error)),
    }
}
pub(crate) fn remove_quiet(path: &Path) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %path.display(), "could not remove export scratch file");
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sink_paths_behave() {
        assert_eq!(sanitize_filename("../../evil.mp4"), "evil.mp4");
        assert_eq!(sanitize_filename("a\u{0}b.mp4"), "a b.mp4");
        assert_eq!(sanitize_filename("..."), "export.mp4");
        let path = std::env::temp_dir().join("ezdit-sink-test.mp4");
        let file = ExportTarget::File { path: path.clone() };
        let plan = resolve_output(Some(&file), "x.mp4", None).expect("resolve");
        assert_eq!(plan.path, path);
        assert!(!plan.temporary);
        let directory = std::env::temp_dir().join("ezdit-sink-tests");
        let auto = ExportTarget::Auto;
        let first = resolve_output(Some(&auto), "clip.mp4", Some(&directory)).expect("first");
        let second = resolve_output(Some(&auto), "clip.mp4", Some(&directory)).expect("second");
        assert!(first.temporary);
        assert_ne!(first.path, second.path);
        remove_quiet(&first.path);
        let directory = std::env::temp_dir().join("ezdit-sink-parts");
        std::fs::create_dir_all(&directory).expect("create");
        let final_path = directory.join("out.mp4");
        let part = part_path(&final_path);
        assert_eq!(part.parent(), final_path.parent());
        assert_ne!(part, final_path);
        remove_quiet(&part);
    }
}
