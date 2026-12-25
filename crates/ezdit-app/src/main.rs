//! `ScreenFast` desktop application entry point: a Rune shell over the ezdit engine.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]
#![forbid(unsafe_code)]
fn main() {
    // Before any thread spawns: cap glibc arenas at 2 and mmap-back large
    // frame buffers so freed frames return to the OS (Linux/glibc only).
    ezdit_media::tune_allocator();
    let argv: Vec<String> = std::env::args().collect();
    if ezdit_app::cli::should_run_cli(&argv) {
        std::process::exit(ezdit_app::cli::main_entry(&argv));
    }
    init_logging();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "ScreenFast starting");
    ezdit_app::app::run();
}
fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    #[cfg(target_os = "windows")]
    {
        let writer = LogMakeWriter::new();
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(writer)
            .init();
    }
    #[cfg(not(target_os = "windows"))]
    {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
}
#[cfg(target_os = "windows")]
fn open_log_file() -> Option<std::fs::File> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")?;
    let dir = std::path::PathBuf::from(local_app_data).join("ScreenFast");
    if std::fs::create_dir_all(&dir).is_err() {
        return None;
    }
    let path = dir.join("screenfast.log");
    match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        Ok(file) => Some(file),
        Err(error) => {
            eprintln!("ScreenFast: could not open log file {path:?}: {error}");
            None
        }
    }
}
#[cfg(target_os = "windows")]
struct LogMakeWriter {
    file: Option<std::fs::File>,
}
#[cfg(target_os = "windows")]
impl LogMakeWriter {
    fn new() -> Self {
        Self {
            file: open_log_file(),
        }
    }
}
#[cfg(target_os = "windows")]
struct LogWriter {
    file: Option<std::fs::File>,
    stderr: std::io::Stderr,
}
#[cfg(target_os = "windows")]
impl std::io::Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(file) = self.file.as_mut() {
            let _ = file.write_all(buf);
        }
        let _ = self.stderr.write_all(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if let Some(file) = self.file.as_mut() {
            let _ = file.flush();
        }
        let _ = self.stderr.flush();
        Ok(())
    }
}
#[cfg(target_os = "windows")]
impl<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> for LogMakeWriter {
    type Writer = LogWriter;
    fn make_writer(&'a self) -> Self::Writer {
        LogWriter {
            file: self.file.as_ref().and_then(|file| file.try_clone().ok()),
            stderr: std::io::stderr(),
        }
    }
}
