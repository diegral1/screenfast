//! `cargo xtask package` / `bundle-ffmpeg`: selects `packaging/<os>.toml` and stages LGPL FFmpeg libraries.
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};
const FFMPEG_LIBRARIES: &str = "avcodec avdevice avfilter avformat avutil swresample swscale";
pub(crate) fn run(args: &[String]) -> Result<()> {
    let config = package_config(env::consts::OS)?;
    if !config.is_file() {
        bail!(
            "packaging config `{}` is missing; run this task from the ScreenFast repository",
            config.display()
        );
    }
    let status = Command::new("cargo")
        .arg("packager")
        .arg("--config")
        .arg(&config)
        .arg("--release")
        .args(args)
        .status()
        .context(
            "could not run `cargo packager`; install with `cargo install cargo-packager --locked`",
        )?;
    if !status.success() {
        bail!("cargo-packager failed with {status}");
    }
    Ok(())
}
pub(crate) fn bundle_ffmpeg_from_args(args: &[String]) -> Result<()> {
    let stage = bundle_ffmpeg(&ffmpeg_source(args)?)?;
    println!("staged FFmpeg libraries in {}", stage.display());
    Ok(())
}
fn package_config(os: &str) -> Result<PathBuf> {
    let name = match os {
        "linux" => "linux.toml",
        "macos" => "macos.toml",
        "windows" => "windows.toml",
        other => bail!("no packaging config for `{other}`"),
    };
    Ok(repo_root()?.join("packaging").join(name))
}
fn ffmpeg_source(args: &[String]) -> Result<PathBuf> {
    let mut source = env::var_os("FFMPEG_LIB_DIR").map(PathBuf::from);
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if let Some(path) = arg.strip_prefix("--from=") {
            source = Some(PathBuf::from(path));
        } else if arg == "--from" {
            let path = iter
                .next()
                .context("`--from` needs a directory, e.g. `--from target/ffmpeg/lib`")?;
            source = Some(PathBuf::from(path));
        } else {
            bail!("unknown bundle-ffmpeg argument `{arg}`; use `--from <dir>`");
        }
    }
    source.context("pass the FFmpeg library directory with `--from <dir>` or set `FFMPEG_LIB_DIR`")
}
pub(crate) fn bundle_ffmpeg(source: &Path) -> Result<PathBuf> {
    if !source.is_dir() {
        bail!(
            "FFmpeg library directory `{}` does not exist",
            source.display()
        );
    }
    let stage = repo_root()?.join("packaging/ffmpeg/stage");
    if stage.exists() {
        fs::remove_dir_all(&stage)
            .with_context(|| format!("could not clear `{}`", stage.display()))?;
    }
    fs::create_dir_all(&stage)
        .with_context(|| format!("could not create `{}`", stage.display()))?;
    let mut names: Vec<_> = fs::read_dir(source)
        .with_context(|| format!("could not read `{}`", source.display()))?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<std::io::Result<Vec<_>>>()
        .with_context(|| format!("could not list `{}`", source.display()))?;
    names.sort();
    let mut copied = 0_usize;
    for name in names
        .iter()
        .filter_map(|n| n.to_str())
        .filter(|n| is_ffmpeg_library(n))
    {
        let from = source.join(name);
        copy_library(&from, &stage.join(name))
            .with_context(|| format!("could not stage `{}`", from.display()))?;
        copied += 1;
    }
    if copied == 0 {
        bail!(
            "no FFmpeg shared libraries found in `{}`; expected libavcodec/libavutil (or avcodec-*.dll on Windows)",
            source.display()
        );
    }
    let mut staged_executable = false;
    for name in ["ffmpeg.exe", "ffmpeg"] {
        let dirs = [Some(source.to_path_buf()), sibling_bin(source)];
        let Some(from) = dirs
            .into_iter()
            .flatten()
            .map(|d| d.join(name))
            .find(|c| c.is_file())
        else {
            continue;
        };
        copy_library(&from, &stage.join(name))
            .with_context(|| format!("could not stage `{}`", from.display()))?;
        staged_executable = true;
    }
    if staged_executable {
        println!("staged the FFmpeg executable in {}", stage.display());
    }
    let readme = stage.join("README.txt");
    fs::write(&readme, "Shared FFmpeg libraries staged by `cargo xtask bundle-ffmpeg`.\nThey are dynamically linked LGPL builds (no GPL components).\nLicences and the source offer are in ../THIRD_PARTY_LICENSES.md.\n")
        .with_context(|| format!("could not write `{}`", readme.display()))?;
    Ok(stage)
}
fn sibling_bin(source: &Path) -> Option<PathBuf> {
    source
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join("bin"))
}
fn root_ok(stem: &str, sep: char) -> bool {
    let base = stem.strip_prefix("lib").unwrap_or(stem);
    match base.split_once(sep) {
        Some((root, rest)) => {
            FFMPEG_LIBRARIES.split_whitespace().any(|l| l == root) && valid_version(rest)
        }
        None => FFMPEG_LIBRARIES.split_whitespace().any(|l| l == base),
    }
}
fn is_ffmpeg_library(name: &str) -> bool {
    if let Some(stem) = name.strip_suffix(".dll") {
        root_ok(stem, '-')
    } else if let Some(stem) = name.strip_suffix(".dylib") {
        root_ok(stem, '.')
    } else if let Some((stem, version)) = name.split_once(".so") {
        let version = version.strip_prefix('.').unwrap_or(version);
        let base = stem.strip_prefix("lib").unwrap_or(stem);
        let root = base.split('.').next().unwrap_or(base);
        FFMPEG_LIBRARIES.split_whitespace().any(|l| l == root)
            && (version.is_empty() || valid_version(version))
    } else {
        false
    }
}
fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}
fn copy_library(from: &Path, to: &Path) -> std::io::Result<()> {
    if fs::symlink_metadata(from)?.file_type().is_symlink() {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(fs::read_link(from)?, to);
    }
    fs::copy(from, to)?;
    Ok(())
}
fn repo_root() -> Result<PathBuf> {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .context("xtask lives inside the repository, so it needs a parent directory")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_binaries_and_from_forms_cases() {
        for os in ["linux", "macos", "windows"] {
            assert!(
                package_config(os)
                    .expect("os")
                    .ends_with(format!("{os}.toml")),
                "{os}"
            );
        }
        assert!(package_config("freebsd").is_err());
        for (dir, want) in [
            ("/tmp/ffmpeg/lib", Some("/tmp/ffmpeg/bin")),
            ("/tmp/ffmpeg/bin", Some("/tmp/ffmpeg/bin")),
        ] {
            assert_eq!(sibling_bin(Path::new(dir)), want.map(PathBuf::from));
        }
        assert_eq!(sibling_bin(Path::new("lib")), None);
        for name in [
            "libavcodec.so.61",
            "libavcodec.so",
            "libavutil.so.59.1.0",
            "libavcodec.61.dylib",
            "avcodec-61.dll",
            "avutil-59.dll",
        ] {
            assert!(is_ffmpeg_library(name), "{name} should be staged");
        }
        for name in [
            "libavcodec.a",
            "libavcodec.so.txt",
            "ffmpeg",
            "libx264.so.164",
            "avcodec.lib",
            "README.txt",
        ] {
            assert!(!is_ffmpeg_library(name), "{name} should be ignored");
        }
        let src = |args: &[&str]| {
            ffmpeg_source(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>()).expect("source")
        };
        assert_eq!(src(&["--from", "/tmp/lib"]), PathBuf::from("/tmp/lib"));
        assert_eq!(src(&["--from=/tmp/lib"]), PathBuf::from("/tmp/lib"));
        assert!(ffmpeg_source(&["--src=/tmp/lib".to_owned()]).is_err());
    }
}
