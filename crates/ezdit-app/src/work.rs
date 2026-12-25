use crate::dialogs::export::{Capabilities as DialogCapabilities, Codec, Summary as ExportSummary};
use crate::engines::{EngineAudioSource, EngineExportMedia};
use crate::flows::captions::{CaptionOptions, GeneratedCaptions};
use crate::media::library::BinAsset;
use crate::media::picker::{pick_background_file, pick_media_files};
use crate::projects::ProjectSummary;
use crate::projects::library::{DiskLibrary, ProjectProvider};
use crate::projects::menu::{ProjectAction, ProjectOutcome, execute};
use ezdit_audio::PlaybackEngine;
use ezdit_core::{AssetId, ProjectId};
use ezdit_export::{
    CancelToken, CapabilityOptions, ExportCallbacks, ExportFormat, ExportOptions, ExportProgress,
    ExportSettings, ExportTarget, probe_capabilities,
};
use ezdit_media::MediaEngine;
use ezdit_ml::hex::{HexClient, HexError, HexStatus};
use ezdit_model::{AssetMetadata, Project, ProjectAsset};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::{process::Command, sync::Arc, sync::atomic::AtomicBool};
#[derive(Clone, Debug)]
pub(crate) struct ImportedMedia {
    pub(crate) bin: BinAsset,
    pub(crate) project_asset: ProjectAsset,
}
#[derive(Clone, Debug)]
pub(crate) struct VoiceoverTake {
    pub(crate) path: PathBuf,
    pub(crate) duration: f64,
    pub(crate) bytes: u64,
    pub(crate) sample_rate: u32,
    pub(crate) channels: u16,
}
pub(crate) enum WorkerEvent {
    Imported {
        imported: Vec<ImportedMedia>,
        skipped: usize,
        error: Option<String>,
    },
    AssetsRegistered(usize),
    YoutubeProgress {
        generation: u64,
        ratio: Option<f64>,
        message: String,
        stage: crate::dialogs::youtube::Stage,
        speed_bps: Option<f64>,
        eta_seconds: Option<f64>,
        downloaded_bytes: Option<u64>,
        total_bytes: Option<u64>,
    },
    YoutubeDone {
        generation: u64,
    },
    YoutubeFailed {
        generation: u64,
        message: String,
    },
    ProjectList(Vec<ProjectSummary>),
    ProjectLoaded {
        project: Box<Project>,
        summary: Option<ProjectSummary>,
    },
    ProjectRenamed(ProjectSummary),
    ProjectDeleted(ProjectId),
    ProjectError(String),
    ExportCapabilitiesReady {
        generation: u64,
        capabilities: DialogCapabilities,
    },
    ExportProgress {
        generation: u64,
        ratio: f64,
        eta: Option<f64>,
        done: u64,
        total: u64,
        fps: f64,
        phase: Option<ezdit_export::ExportPhase>,
    },
    ExportDone {
        generation: u64,
        summary: ExportSummary,
    },
    ExportFailed {
        generation: u64,
        message: String,
    },
    ExportDirChosen(Option<PathBuf>),
    CaptionsHexStatus(Result<HexStatus, HexError>),
    CaptionsProgress {
        generation: u64,
        ratio: f64,
        message: String,
    },
    CaptionsDone {
        generation: u64,
        generated: Box<GeneratedCaptions>,
    },
    CaptionsFailed {
        generation: u64,
        message: String,
    },
    VoiceoverStarted,
    VoiceoverStopped(Box<VoiceoverTake>),
    VoiceoverFailed(String),
    SaveFlushed(Result<(), String>),
    AudioEngineReady {
        engine: Option<Box<PlaybackEngine>>,
        error: Option<String>,
    },
    MatteModelProgress {
        generation: u64,
        ratio: f64,
    },
    MatteModelDone {
        generation: u64,
        bytes: u64,
    },
    MatteModelFailed {
        generation: u64,
        message: String,
    },
}
fn spawn_thread(
    name: &'static str,
    body: impl FnOnce() + Send + 'static,
) -> Option<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(body)
        .map_err(|error| tracing::error!(%error, "could not start worker thread {name}"))
        .ok()
}
macro_rules! send {
    {$tx:expr, $ev:expr} => {{ let _ = $tx.send($ev); }};
}
fn spawn_and_send(
    name: &'static str,
    events: Sender<WorkerEvent>,
    make: impl FnOnce() -> WorkerEvent + Send + 'static,
) {
    spawn_thread(name, move || {
        let _ = events.send(make());
    });
}
pub(crate) fn spawn_import_picker(events: Sender<WorkerEvent>, engine: Arc<MediaEngine>) {
    spawn_thread("ezdit-import", move || {
        probe_paths(pick_media_files(), &engine, &events)
    });
}
pub(crate) fn spawn_background_picker(
    events: Sender<WorkerEvent>,
    engine: Arc<MediaEngine>,
    kind: ezdit_model::BackgroundType,
) {
    spawn_thread("ezdit-background-picker", move || {
        let paths = pick_background_file(kind)
            .map(|p| vec![p])
            .unwrap_or_default();
        probe_paths(paths, &engine, &events);
    });
}
pub(crate) fn spawn_import_paths(
    paths: Vec<PathBuf>,
    events: Sender<WorkerEvent>,
    engine: Arc<MediaEngine>,
) {
    spawn_thread("ezdit-import", move || probe_paths(paths, &engine, &events));
}
fn probe_paths(paths: Vec<PathBuf>, engine: &MediaEngine, events: &Sender<WorkerEvent>) {
    let mut imported = Vec::new();
    let mut skipped = 0_usize;
    let mut error: Option<String> = None;
    for path in paths {
        if crate::media::library::media_kind_for_path(&path).is_none() {
            skipped += 1;
            continue;
        }
        match engine.import(&path) {
            Ok((asset_id, metadata)) => imported.push(imported_media(asset_id, &path, &metadata)),
            Err(probe_error) => {
                error.get_or_insert_with(|| {
                    format!("Could not import {}: {probe_error}", path.display())
                });
            }
        }
    }
    send! {events, WorkerEvent::Imported { imported, skipped, error, }}
}
fn imported_media(asset_id: AssetId, path: &Path, metadata: &AssetMetadata) -> ImportedMedia {
    let fingerprint = ezdit_storage::fingerprint_file(path).unwrap_or_default();
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "media".to_owned());
    ImportedMedia {
        bin: BinAsset {
            id: asset_id.clone(),
            name: crate::media::library::display_name(&file_name),
            kind: metadata.kind,
            duration: metadata.duration,
            width: metadata.width,
            height: metadata.height,
            has_audio: metadata.has_audio,
            file_size: metadata.file_size,
            path: Some(path.to_path_buf()),
            missing: false,
            source: crate::media::library::AssetSource::Import,
        },
        project_asset: ProjectAsset {
            id: asset_id,
            name: file_name,
            rel_path: None,
            abs_path: Some(path.to_string_lossy().into_owned()),
            fingerprint,
            metadata: metadata.clone(),
            extra: Default::default(),
        },
    }
}
pub(crate) fn spawn_register_assets(
    events: Sender<WorkerEvent>,
    engine: Arc<MediaEngine>,
    assets: Vec<(AssetId, PathBuf, AssetMetadata)>,
) {
    spawn_thread("ezdit-register-media", move || {
        let count = assets
            .iter()
            .filter(|(id, path, meta)| {
                path.is_file() && engine.register(id.clone(), path, meta.clone()).is_ok()
            })
            .count();
        let _ = events.send(WorkerEvent::AssetsRegistered(count));
    });
}
pub(crate) enum YoutubeDownload {
    Done(PathBuf),
    Failed(String),
    Cancelled,
}
fn yt_dlp_missing_message() -> String {
    "yt-dlp is not installed. Install yt-dlp (for example `sudo apt install yt-dlp` \
     or `pip install yt-dlp`) and try again."
        .to_owned()
}
pub(crate) fn create_youtube_temp_dir() -> Result<PathBuf, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let base = std::env::temp_dir();
    for attempt in 0..16_u64 {
        let dir = base.join(format!(
            "ezdit-youtube-{}-{stamp}-{counter}-{attempt}",
            std::process::id()
        ));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "Could not create a temporary download folder in {}: {error}",
                    base.display()
                ));
            }
        }
    }
    Err("Could not create a temporary download folder. Try again.".to_owned())
}
pub(crate) fn move_or_copy_file(source: &Path, destination: &Path) -> Result<(), String> {
    if std::fs::rename(source, destination).is_ok() {
        return Ok(());
    }
    std::fs::copy(source, destination).map_err(|e| {
        format!(
            "Could not save the download to {}: {e}",
            destination.display()
        )
    })?;
    if let Err(error) = std::fs::remove_file(source) {
        tracing::warn!(%error, "could not remove the temporary download file");
    }
    Ok(())
}
fn unique_destination(dir: &Path, file_name: &str) -> PathBuf {
    let destination = dir.join(file_name);
    if !destination.exists() {
        return destination;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let stem = Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "download".to_owned());
    let extension = Path::new(file_name)
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = if extension.is_empty() {
        format!("{stem}-{stamp}")
    } else {
        format!("{stem}-{stamp}.{extension}")
    };
    dir.join(name)
}
pub(crate) fn find_downloaded_file(dir: &Path, printed: &str) -> Option<PathBuf> {
    let printed = printed.trim();
    if !printed.is_empty() && Path::new(printed).is_file() {
        return Some(PathBuf::from(printed));
    }
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| {
            p.is_file()
                && crate::media::library::media_kind_for_path(p).is_some()
                && !p
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("part"))
        })
        .collect();
    candidates.sort();
    candidates.into_iter().next()
}
fn last_meaningful_line(lines: &[String]) -> String {
    lines
        .iter()
        .rev()
        .find_map(|line| {
            let t = line.trim();
            let meaningful =
                !t.is_empty() && crate::dialogs::youtube::parse_download_percent(t).is_none();
            meaningful.then(|| t.chars().take(240).collect::<String>())
        })
        .unwrap_or_else(|| "yt-dlp reported no details.".to_owned())
}
pub(crate) struct YoutubeRun {
    pub(crate) outcome: YoutubeDownload,
    pub(crate) watcher: Option<std::thread::JoinHandle<()>>,
    pub(crate) cancelled: Arc<AtomicBool>,
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn download_youtube(
    events: Option<&Sender<WorkerEvent>>,
    generation: u64,
    url: &str,
    mode: crate::dialogs::youtube::Mode,
    temp_dir: &Path,
    media_dir: &Path,
    cancel_rx: Receiver<()>,
) -> YoutubeRun {
    use std::io::{BufRead, BufReader};
    use std::{process::Stdio, sync::Mutex};
    let cancelled = Arc::new(AtomicBool::new(false));
    let failed = |message: String| YoutubeRun {
        outcome: YoutubeDownload::Failed(message),
        watcher: None,
        cancelled: Arc::clone(&cancelled),
    };
    let args = crate::dialogs::youtube::build_yt_dlp_args(url, temp_dir, mode);
    let child = match Command::new(crate::dialogs::youtube::yt_dlp_program())
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return failed(yt_dlp_missing_message());
        }
        Err(error) => {
            return failed(format!(
                "Could not start yt-dlp: {error}. Check that it is installed and try again."
            ));
        }
    };
    let holder = Arc::new(Mutex::new(child));
    let watcher_cancelled = Arc::clone(&cancelled);
    let watcher_holder = Arc::clone(&holder);
    let watcher = std::thread::Builder::new()
        .name("ezdit-yt-cancel".to_owned())
        .spawn(move || {
            let _ = cancel_rx.recv();
            watcher_cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Ok(mut child) = watcher_holder.lock() {
                let _ = child.kill();
            }
        })
        .ok();
    let mut stdout = None;
    let mut stderr = None;
    if let Ok(mut child) = holder.lock() {
        stdout = child.stdout.take();
        stderr = child.stderr.take();
    }
    let (line_tx, line_rx) = channel::<String>();
    let streams: [(&str, Option<Box<dyn std::io::Read + Send>>); 2] = [
        ("stdout", stdout.map(|s| Box::new(s) as _)),
        ("stderr", stderr.map(|s| Box::new(s) as _)),
    ];
    for (stream_name, taken) in streams {
        let Some(stream) = taken else {
            if let Ok(mut child) = holder.lock() {
                let _ = child.kill();
                let _ = child.wait();
            }
            return YoutubeRun {
                outcome: YoutubeDownload::Failed(
                    "yt-dlp could not be started with piped output. Please retry.".to_owned(),
                ),
                watcher,
                cancelled,
            };
        };
        let sender = line_tx.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("ezdit-yt-dlp-{stream_name}"))
            .spawn(move || {
                let reader = BufReader::new(stream);
                for line in reader.lines() {
                    let Ok(line) = line else { break };
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            });
        if let Err(error) = spawned {
            tracing::error!(%error, "could not start yt-dlp output reader");
        }
    }
    drop(line_tx);
    let mut tail: Vec<String> = Vec::new();
    let mut printed_path: Option<String> = None;
    let mut tracker = crate::dialogs::youtube::YoutubeProgressTracker::new(mode);
    let mut last_sent: Option<crate::dialogs::youtube::ProgressUpdate> = None;
    let mut last_sent_at = std::time::Instant::now();
    while let Ok(line) = line_rx.recv() {
        let trimmed = line.trim().to_owned();
        let is_template = trimmed.starts_with("EZYT|") || trimmed.starts_with("download:EZYT|");
        if !trimmed.is_empty() && !is_template {
            if !trimmed.starts_with('[') && trimmed.contains('/') {
                printed_path = Some(trimmed.clone());
            }
            tail.push(trimmed.clone());
            if tail.len() > 24 {
                tail.remove(0);
            }
        }
        let update = tracker.observe(&line);
        let due = match &last_sent {
            None => true,
            Some(previous) => crate::dialogs::youtube::should_emit_progress(
                previous,
                &update,
                last_sent_at.elapsed().as_secs_f64(),
            ),
        };
        if due {
            last_sent_at = std::time::Instant::now();
            last_sent = Some(update.clone());
            if let Some(events) = events {
                send! {events, WorkerEvent::YoutubeProgress { generation, ratio: update.ratio,
                message: update.message, stage: update.stage, speed_bps: update.speed_bps,
                eta_seconds: update.eta_seconds, downloaded_bytes: update.downloaded_bytes,
                total_bytes: update.total_bytes }}
            }
        }
    }
    let status = match holder.lock() {
        Ok(mut child) => child.wait().ok(),
        Err(_) => None,
    };
    let outcome = if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
        YoutubeDownload::Cancelled
    } else if status.is_none() {
        YoutubeDownload::Failed("yt-dlp did not finish cleanly. Please try again.".to_owned())
    } else if !status.is_some_and(|status| status.success()) {
        YoutubeDownload::Failed(format!(
            "yt-dlp could not download that video: {}",
            last_meaningful_line(&tail)
        ))
    } else {
        match find_downloaded_file(temp_dir, printed_path.as_deref().unwrap_or(" ")) {
            None => YoutubeDownload::Failed(
                "yt-dlp finished but produced no media file. Check the link and try again."
                    .to_owned(),
            ),
            Some(downloaded) => {
                if let Err(error) = std::fs::create_dir_all(media_dir) {
                    YoutubeDownload::Failed(format!(
                        "Could not create the project media folder {}: {error}",
                        media_dir.display()
                    ))
                } else {
                    let file_name = downloaded
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "youtube-download".to_owned());
                    let destination = unique_destination(media_dir, &file_name);
                    match move_or_copy_file(&downloaded, &destination) {
                        Ok(()) => YoutubeDownload::Done(destination),
                        Err(message) => YoutubeDownload::Failed(message),
                    }
                }
            }
        }
    };
    YoutubeRun {
        outcome,
        watcher,
        cancelled,
    }
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_youtube_download(
    events: Sender<WorkerEvent>,
    generation: u64,
    url: String,
    mode: crate::dialogs::youtube::Mode,
    media_dir: PathBuf,
    engine: Arc<MediaEngine>,
    cancel_rx: Receiver<()>,
) {
    spawn_thread("ezdit-youtube", move || {
        let temp_dir = match create_youtube_temp_dir() {
            Ok(dir) => dir,
            Err(message) => {
                send! {events, WorkerEvent::YoutubeFailed { generation, message, }}
                return;
            }
        };
        let run = download_youtube(
            Some(&events),
            generation,
            &url,
            mode,
            &temp_dir,
            &media_dir,
            cancel_rx,
        );
        if let Err(error) = std::fs::remove_dir_all(&temp_dir) {
            tracing::warn!(%error, "could not remove the YouTube scratch folder");
        }
        let YoutubeRun {
            outcome,
            watcher,
            cancelled,
        } = run;
        match outcome {
            YoutubeDownload::Cancelled => {}
            YoutubeDownload::Failed(message) => {
                send! {events, WorkerEvent::YoutubeFailed { generation, message, }}
            }
            YoutubeDownload::Done(path) => {
                if !cancelled.load(std::sync::atomic::Ordering::Relaxed) {
                    match engine.import(&path) {
                        Ok((asset_id, metadata)) => {
                            let imported = imported_media(asset_id, &path, &metadata);
                            send! {events,  WorkerEvent::YoutubeProgress { generation, ratio:
                            Some(0.97), message: crate::dialogs::youtube::Stage::Importing
                            .label() .to_owned(), stage:
                            crate::dialogs::youtube::Stage::Importing, speed_bps: None,
                            eta_seconds: None, downloaded_bytes: None, total_bytes: None, }}
                            let _ = events.send(WorkerEvent::YoutubeDone { generation });
                            send! {events,  WorkerEvent::Imported { imported: vec![imported],
                            skipped: 0, error: None, }}
                        }
                        Err(error) => {
                            send! {events,  WorkerEvent::YoutubeFailed { generation, message:
                            format!( "Downloaded {} but could not import it: {error}",
                            path.display() ), }}
                        }
                    }
                }
            }
        }
        if let Some(watcher) = watcher {
            let _ = watcher.join();
        }
    });
}
pub(crate) enum ProjectCommand {
    Action(ProjectAction),
    List,
    Ensure(Box<Project>),
}
pub(crate) fn spawn_project_worker(
    app_data: PathBuf,
    root: PathBuf,
    events: Sender<WorkerEvent>,
) -> Sender<ProjectCommand> {
    let (commands, receiver) = channel::<ProjectCommand>();
    spawn_thread("ezdit-projects", move || {
        run_project_worker(receiver, &app_data, &root, &events);
    });
    commands
}
fn open_project_folder() -> Result<Option<(PathBuf, Project)>, String> {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Open project folder")
        .pick_folder()
    else {
        return Ok(None);
    };
    let bundle = ezdit_storage::Bundle::open(&path).map_err(|error| error.to_string())?;
    let project = ezdit_storage::ProjectBundle::load(&bundle).map_err(|error| error.to_string())?;
    Ok(Some((path, project)))
}
fn run_project_worker(
    commands: Receiver<ProjectCommand>,
    app_data: &Path,
    root: &Path,
    events: &Sender<WorkerEvent>,
) {
    let mut library = match DiskLibrary::open(app_data, root) {
        Ok(library) => library,
        Err(error) => {
            let _ = events.send(WorkerEvent::ProjectError(error.to_string()));
            return;
        }
    };
    let send_list = |library: &DiskLibrary, events: &Sender<WorkerEvent>| match library.list() {
        Ok(list) => {
            let _ = events.send(WorkerEvent::ProjectList(list));
        }
        Err(error) => {
            let _ = events.send(WorkerEvent::ProjectError(error.to_string()));
        }
    };
    send_list(&library, events);
    for command in commands {
        match command {
            ProjectCommand::List => send_list(&library, events),
            ProjectCommand::Ensure(project) => match library.ensure_project(&project) {
                Ok(_) => send_list(&library, events),
                Err(error) => {
                    let _ = events.send(WorkerEvent::ProjectError(error.to_string()));
                }
            },
            ProjectCommand::Action(ProjectAction::OpenFolder) => match open_project_folder() {
                Ok(Some((path, project))) => {
                    let summary = crate::projects::ProjectSummary {
                        id: project.id.clone(),
                        name: project.name.clone(),
                        path,
                        updated_at: project.updated_at.clone(),
                    };
                    send!(
                        events,
                        WorkerEvent::ProjectLoaded {
                            project: Box::new(project),
                            summary: Some(summary)
                        }
                    );
                }
                Ok(None) => {}
                Err(message) => send!(events, WorkerEvent::ProjectError(message)),
            },
            ProjectCommand::Action(action) => match execute(&mut library, &action) {
                Ok(ProjectOutcome::Opened(summary)) => {
                    match library.open(&summary.id) {
                        Ok(project) => {
                            send! {events,  WorkerEvent::ProjectLoaded { project:
                            Box::new(project), summary: Some(summary), }}
                        }
                        Err(error) => {
                            let _ = events.send(WorkerEvent::ProjectError(error.to_string()));
                        }
                    }
                    send_list(&library, events);
                }
                Ok(ProjectOutcome::Loaded(project)) => {
                    let summary = library
                        .list()
                        .ok()
                        .and_then(|l| l.into_iter().find(|e| e.id == project.id));
                    let _ = events.send(WorkerEvent::ProjectLoaded { project, summary });
                }
                Ok(ProjectOutcome::Renamed(summary)) => {
                    let _ = events.send(WorkerEvent::ProjectRenamed(summary));
                    send_list(&library, events);
                }
                Ok(ProjectOutcome::Deleted(id)) => {
                    let _ = events.send(WorkerEvent::ProjectDeleted(id));
                    send_list(&library, events);
                }
                Ok(ProjectOutcome::Revealed(_)) => {}
                Ok(ProjectOutcome::PickFolder) => {}
                Err(error) => {
                    let _ = events.send(WorkerEvent::ProjectError(error.to_string()));
                }
            },
        }
    }
}
pub(crate) fn spawn_export_probe(
    events: Sender<WorkerEvent>,
    generation: u64,
    options: CapabilityOptions,
) -> Option<std::thread::JoinHandle<()>> {
    spawn_thread("ezdit-export-probe", move || {
        let mut options = options;
        options.full_probe = Some(true);
        let probed = probe_capabilities(&options);
        let mut capabilities = DialogCapabilities {
            h264: false,
            hevc: false,
            av1: false,
            gif: false,
            encoder_badge: "Software",
        };
        for candidate in &probed.candidates {
            if !candidate.video_supported {
                continue;
            }
            match candidate.video_codec.as_str() {
                "h264" => capabilities.h264 = true,
                "hevc" => capabilities.hevc = true,
                "av1" => capabilities.av1 = true,
                "gif" => capabilities.gif = true,
                _ => {}
            }
        }
        if let Some(chosen) = &probed.chosen {
            capabilities.encoder_badge =
                hardware_badge(&chosen.encoder, &chosen.hardware_acceleration);
        }
        send! {events, WorkerEvent::ExportCapabilitiesReady { generation, capabilities, }}
    })
}
pub(crate) fn spawn_matte_model_download(
    events: Sender<WorkerEvent>,
    generation: u64,
    models_dir: PathBuf,
    cancel: Arc<AtomicBool>,
) -> Option<std::thread::JoinHandle<()>> {
    spawn_thread("ezdit-matte-download", move || {
        let manager = ezdit_ml::ModelManager::new(models_dir);
        let progress_events = events.clone();
        let result = manager.download(ezdit_ml::MATTE_MODEL_ID, &cancel, |progress| {
            send! {progress_events,  WorkerEvent::MatteModelProgress { generation, ratio:
            progress.progress, }}
        });
        match result {
            Ok(done) => {
                send! {events, WorkerEvent::MatteModelDone { generation, bytes: done.bytes, }}
            }
            Err(ezdit_ml::MlError::Cancelled) => {
                send! {events,  WorkerEvent::MatteModelFailed { generation, message:
                "Webcam model download cancelled.".to_owned(), }}
            }
            Err(error) => {
                tracing::warn!(%error, "webcam matte model download failed");
                send! {events,  WorkerEvent::MatteModelFailed { generation, message:
                error.to_string(), }}
            }
        }
    })
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_export(
    events: Sender<WorkerEvent>,
    generation: u64,
    engine: Arc<MediaEngine>,
    project: Arc<Project>,
    settings: ExportSettings,
    cancel: CancelToken,
    models_dir: PathBuf,
) -> Option<std::thread::JoinHandle<()>> {
    spawn_thread("ezdit-export", move || {
        let mut settings = settings;
        let by_name = settings
            .filename
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().ends_with(".gif"));
        let by_target = matches!(settings.target.as_ref(), Some(ExportTarget::File { path }) if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif")));
        if by_name || by_target {
            settings.format = Some(ExportFormat::Gif);
        }
        if let Some(ExportTarget::File { path }) = settings.target.as_ref()
            && let Some(parent) = path.parent()
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            send! {events,  WorkerEvent::ExportFailed { generation, message: format!(
            "Could not create the export folder {}: {error}", parent.display() ), }}
            return;
        }
        let matte_cancel = Arc::new(AtomicBool::new(false));
        let matte_source = {
            let progress_cancel = Arc::clone(&matte_cancel);
            let export_cancel = cancel.clone();
            match crate::engines::export_matte_source(
                &engine,
                &project,
                &models_dir,
                &matte_cancel,
                move |_progress| {
                    if export_cancel.is_cancelled() {
                        progress_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                },
            ) {
                Ok(source) => source,
                Err(error) => {
                    tracing::warn!(%error, "export matte preparation failed");
                    send! {events,  WorkerEvent::ExportFailed { generation, message:
                    format!("Background blur: {error}"), }}
                    return;
                }
            }
        };
        let cursor_path = crate::preview::gpu::export_cursor_path(&project, &engine);
        let media = EngineExportMedia::new(engine);
        let progress_events = events.clone();
        let on_progress = move |progress: &ExportProgress| {
            send! {progress_events,  WorkerEvent::ExportProgress { generation, ratio:
            progress.percent, eta: progress.eta_seconds, done: progress.frame, total:
            progress.frames, fps: progress.fps, phase: progress.phase, }}
        };
        let callbacks = ExportCallbacks {
            on_progress: Some(&on_progress),
            on_phase: None,
            on_warning: None,
        };
        let options = ExportOptions {
            settings,
            media: &media,
            matte_source: if matte_source.is_empty() {
                None
            } else {
                Some(&matte_source)
            },
            cursor: None,
            cursor_path,
            cancel: Some(&cancel),
            scratch_dir: None,
        };
        match ezdit_export::export_project(&project, &options, &callbacks) {
            Ok(result) => {
                tracing::info!(
                    probe_ms = result.timings.probe_ms,
                    gpu_init_ms = result.timings.gpu_init_ms,
                    "export finished"
                );
                send! {events,  WorkerEvent::ExportDone { generation, summary: ExportSummary {
                filename: result.filename, bytes: result.bytes, frames: result.frames, codec:
                codec_from_name(&result.codec), millis: result.milliseconds, warnings:
                result.warnings, }, }}
            }
            Err(error) => {
                send! {events,  WorkerEvent::ExportFailed { generation, message:
                error.to_string(), }}
            }
        }
    })
}
fn codec_from_name(name: &str) -> Codec {
    let lower = name.to_ascii_lowercase();
    for (needle, codec) in [
        ("gif", Codec::Gif),
        ("hevc", Codec::Hevc),
        ("265", Codec::Hevc),
        ("av1", Codec::Av1),
    ] {
        if lower.contains(needle) {
            return codec;
        }
    }
    Codec::H264
}
fn hardware_badge(encoder: &str, hardware_acceleration: &str) -> &'static str {
    if hardware_acceleration != "prefer-hardware" {
        return "Software";
    }
    let lower = encoder.to_ascii_lowercase();
    for (needle, badge) in [
        ("nvenc", "Hardware · NVENC"),
        ("qsv", "Hardware · Quick Sync"),
        ("vaapi", "Hardware · VAAPI"),
        ("amf", "Hardware · AMD AMF"),
        ("videotoolbox", "Hardware · VideoToolbox"),
        ("vulkan", "Hardware · Vulkan"),
    ] {
        if lower.contains(needle) {
            return badge;
        }
    }
    "Hardware"
}
pub(crate) fn spawn_export_dir_picker(events: Sender<WorkerEvent>) {
    spawn_and_send("ezdit-export-picker", events, || {
        let chosen = rfd::FileDialog::new()
            .set_title("Choose export folder")
            .pick_folder();
        WorkerEvent::ExportDirChosen(chosen)
    });
}
pub(crate) fn spawn_reveal(path: PathBuf) {
    spawn_thread("ezdit-reveal", move || {
        if let Err(error) = crate::projects::reveal::reveal(&path) {
            tracing::warn!(%error, "could not reveal export");
        }
    });
}
pub(crate) fn spawn_captions_hex_status(events: Sender<WorkerEvent>) {
    spawn_and_send("ezdit-captions-hex-status", events, || {
        WorkerEvent::CaptionsHexStatus(ezdit_ml::hex_status_with_pipeline())
    });
}
pub(crate) fn spawn_captions_hex_start(events: Sender<WorkerEvent>) {
    spawn_and_send("ezdit-captions-hex-start", events, || {
        let result = ezdit_ml::start_hex().and_then(|()| ezdit_ml::hex_status_with_pipeline());
        WorkerEvent::CaptionsHexStatus(result)
    });
}
pub(crate) fn open_url_command(url: &str) -> (&'static str, Vec<String>) {
    if cfg!(target_os = "macos") {
        ("open", vec![url.to_owned()])
    } else if cfg!(windows) {
        (
            "rundll32",
            vec!["url.dll,FileProtocolHandler".to_owned(), url.to_owned()],
        )
    } else {
        ("xdg-open", vec![url.to_owned()])
    }
}
pub(crate) fn spawn_open_url(url: &'static str) {
    spawn_thread("ezdit-open-url", move || {
        let (program, args) = open_url_command(url);
        if let Err(error) = Command::new(program).args(&args).spawn() {
            tracing::warn!(%error, url, "could not open url");
        }
    });
}
pub(crate) fn spawn_captions_generate(
    events: Sender<WorkerEvent>,
    generation: u64,
    engine: Arc<MediaEngine>,
    project: Arc<Project>,
    language: Option<String>,
    cancel: Arc<AtomicBool>,
) {
    spawn_thread("ezdit-captions-generate", move || {
        let client = match HexClient::detect() {
            Ok(client) => client,
            Err(error) => {
                send! {events,  WorkerEvent::CaptionsFailed { generation, message:
                error.to_string(), }}
                return;
            }
        };
        let audio = EngineAudioSource::new(engine);
        let options = CaptionOptions {
            language,
            layout: Default::default(),
        };
        let progress_events = events.clone();
        let result = crate::flows::captions::generate(
            &project,
            &audio,
            &client,
            &options,
            &cancel,
            move |progress| {
                send! {progress_events,  WorkerEvent::CaptionsProgress { generation, ratio:
                progress.progress, message: progress.phase.message().to_owned(), }}
            },
        );
        match result {
            Ok(generated) => {
                send! {events,  WorkerEvent::CaptionsDone { generation, generated:
                Box::new(generated), }}
            }
            Err(error) => {
                send! {events,  WorkerEvent::CaptionsFailed { generation, message:
                error.to_string(), }}
            }
        }
    });
}
pub(crate) fn spawn_voiceover(
    events: Sender<WorkerEvent>,
    stop: Receiver<()>,
    media_dir: PathBuf,
    take_name: String,
) {
    spawn_thread("ezdit-voiceover", move || {
        use ezdit_capture::AudioCapture;
        #[derive(Default)]
        struct Collector {
            samples: Vec<f32>,
            sample_rate: u32,
            channels: u16,
        }
        let collected = Arc::new(std::sync::Mutex::new(Collector::default()));
        let sink_collected = Arc::clone(&collected);
        let sink: ezdit_capture::AudioSink = Box::new(move |chunk| {
            if let Ok(mut guard) = sink_collected.lock() {
                if guard.sample_rate == 0 {
                    guard.sample_rate = chunk.sample_rate;
                    guard.channels = chunk.channels;
                }
                guard.samples.extend_from_slice(&chunk.samples);
            }
        });
        let mut capture = ezdit_capture::CpalMicCapture::new(None);
        if let Err(error) = capture.start(sink) {
            send! {events,  WorkerEvent::VoiceoverFailed(format!(
            "The microphone could not start: {error}" ))}
            return;
        }
        let _ = events.send(WorkerEvent::VoiceoverStarted);
        let _ = stop.recv();
        let _ = capture.stop();
        let (samples, sample_rate, channels) = match collected.lock() {
            Ok(mut g) => (std::mem::take(&mut g.samples), g.sample_rate, g.channels),
            Err(_) => (Vec::new(), 0, 0),
        };
        if samples.is_empty() || sample_rate == 0 || channels == 0 {
            send! {events,  WorkerEvent::VoiceoverFailed(
            "No audio was captured. Check the microphone and try again.".to_owned(), )}
            return;
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let stem_owned = crate::projects::format::sanitize_stem(&take_name, "take");
        let stem = stem_owned.trim();
        let stem = if stem.is_empty() { "take" } else { stem };
        let file_name = format!("voiceover-{stem}-{stamp}.wav");
        let writer =
            ezdit_capture::WavAssetWriter::create(&media_dir, &file_name, sample_rate, channels);
        let written = writer.and_then(|mut writer| {
            writer.write(&samples)?;
            writer.finish()
        });
        match written {
            Ok(written) => {
                let frames = u64::try_from(samples.len()).unwrap_or(0) / u64::from(channels.max(1));
                send! {events,  WorkerEvent::VoiceoverStopped(Box::new(VoiceoverTake { path:
                media_dir.join(&written.file_name), duration: frames as f64 /
                f64::from(sample_rate), bytes: written.bytes, sample_rate, channels, }))}
            }
            Err(error) => {
                send! {events,  WorkerEvent::VoiceoverFailed(format!(
                "The voiceover could not be saved: {error}" ))}
            }
        }
    });
}
pub(crate) fn spawn_audio_engine(events: Sender<WorkerEvent>, engine: Arc<MediaEngine>) {
    spawn_thread("ezdit-audio-start", move || {
        let source: Arc<dyn ezdit_audio::AudioSource> = Arc::new(EngineAudioSource::new(engine));
        match PlaybackEngine::new(source, ezdit_audio::PlaybackOptions::default()) {
            Ok(engine) => {
                send! {events,  WorkerEvent::AudioEngineReady { engine: Some(Box::new(engine)),
                error: None, }}
            }
            Err(error) => {
                send! {events,  WorkerEvent::AudioEngineReady { engine: None, error:
                Some(error.to_string()), }}
            }
        }
    });
}
