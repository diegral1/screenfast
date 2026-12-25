#![forbid(unsafe_code)]
//! Repository automation: `generate-sfx`, `package`, `bundle-ffmpeg`, `verify` (alias `check`), `install-hooks`.
mod package;
mod sfx;
mod verify;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
const USAGE: &str = "\
usage: cargo xtask <task>

tasks:
  generate-sfx    validate recorded click/typing sounds; synthesize countdown/camera/zoom sounds
  package         build the platform installer
  bundle-ffmpeg   stage the LGPL FFmpeg dynamic libraries
  verify          run fmt, clippy, tests and `cargo deny check` (alias: check)
  install-hooks   make git run .githooks/pre-push before every push

verify:
  cargo xtask verify [--quick] [--skip-deny]
    --quick       test only the fast pure/automation crates
    --skip-deny   skip `cargo deny check`
";
const TASKS: &[(&str, Task)] = &[
    ("generate-sfx", Task::GenerateSfx),
    ("package", Task::Package),
    ("bundle-ffmpeg", Task::BundleFfmpeg),
    ("verify", Task::Verify),
    ("check", Task::Verify),
    ("install-hooks", Task::InstallHooks),
    ("-h", Task::Help),
    ("--help", Task::Help),
    ("help", Task::Help),
];
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Task {
    GenerateSfx,
    Package,
    BundleFfmpeg,
    Verify,
    InstallHooks,
    Help,
}
fn parse_task(task: Option<&str>) -> Result<Task> {
    match task {
        None => Ok(Task::Help),
        Some(name) => TASKS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, task)| *task)
            .ok_or_else(|| anyhow::anyhow!("unknown xtask task `{name}`")),
    }
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error:#}");
            ExitCode::FAILURE
        }
    }
}
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}
fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (task, rest) = (args.next(), args.collect::<Vec<String>>());
    let root = workspace_root();
    let task = match parse_task(task.as_deref()) {
        Ok(task) => task,
        Err(error) => {
            eprint!("{USAGE}");
            return Err(error);
        }
    };
    match task {
        Task::GenerateSfx => {
            let dir = root.join("assets/sounds");
            sfx::generate(&dir)
                .with_context(|| format!("could not generate sounds in {}", dir.display()))
        }
        Task::Package => package::run(&rest),
        Task::BundleFfmpeg => package::bundle_ffmpeg_from_args(&rest),
        Task::Verify => verify::run(&root, &verify::Options::parse(&rest)?),
        Task::InstallHooks => verify::install_hooks(&root),
        Task::Help => {
            print!("{USAGE}");
            Ok(())
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{TASKS, Task, USAGE, parse_task};
    #[test]
    fn usage_and_parsing_cover_every_task() {
        for task in [
            "generate-sfx",
            "package",
            "bundle-ffmpeg",
            "verify",
            "install-hooks",
            "check",
            "--skip-deny",
        ] {
            assert!(USAGE.contains(task), "usage is missing `{task}`");
        }
        for (name, task) in TASKS {
            assert_eq!(parse_task(Some(name)).ok(), Some(*task), "parsing `{name}`");
        }
        assert_eq!(
            (
                parse_task(None).ok(),
                parse_task(Some("unknown-task")).is_err()
            ),
            (Some(Task::Help), true)
        );
    }
}
