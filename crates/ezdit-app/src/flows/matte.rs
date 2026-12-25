//! Webcam matte reconciliation and offline export preparation.
use ezdit_core::{AssetId, ClipId};
use ezdit_ml::{
    MATTE_MODEL_ID, MatteInputFrame, MatteOptions, MatteProcessor, MatteProgress,
    MatteSmoothingOptions, MlError, ModelManager, OnnxMatteProcessor, PrepareMatteOptions,
    PreparedMatte, ProjectMattes, prepare_matte_cache,
};
use ezdit_model::{Clip, ClipKind, Project};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use thiserror::Error;
const WORKER_NAME: &str = "ezdit-matte";
const PREWARM_WORKER_NAME: &str = "ezdit-matte-prewarm";
#[derive(Debug, Error)]
pub(crate) enum MatteError {
    #[error("\"{name}\" needs a webcam recording before its background can be blurred.")]
    MissingMedia { name: String },
    #[error("Install the webcam matte model in Settings, then enable Background blur again.")]
    ModelMissing,
    #[error("Background blur was cancelled.")]
    Cancelled,
    #[error("{0}")]
    Ml(#[from] MlError),
    #[error("Could not start background blur: {message}")]
    Worker { message: String },
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MatteSettings {
    pub(crate) model_path: Option<PathBuf>,
    pub(crate) fps: f64,
    pub(crate) mask_width: u32,
    pub(crate) max_clip_bytes: usize,
    pub(crate) max_project_bytes: usize,
    pub(crate) smoothing: MatteSmoothingOptions,
}
impl Default for MatteSettings {
    fn default() -> Self {
        Self {
            model_path: None,
            fps: 24.0,
            mask_width: 256,
            max_clip_bytes: 24 * 1024 * 1024,
            max_project_bytes: 48 * 1024 * 1024,
            smoothing: MatteSmoothingOptions::default(),
        }
    }
}
pub(crate) fn resolve_matte_settings(models_dir: &Path) -> MatteSettings {
    let env_path = std::env::var_os("EZDIT_MATTE_MODEL")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty());
    resolve_matte_settings_from(models_dir, env_path)
}
fn resolve_matte_settings_from(models_dir: &Path, env_path: Option<PathBuf>) -> MatteSettings {
    let model_path = env_path.or_else(|| {
        ModelManager::new(models_dir)
            .model_path(MATTE_MODEL_ID)
            .ok()
    });
    if let Some(path) = &model_path {
        tracing::debug!(model = %path.display(), "webcam matte model resolved");
    }
    MatteSettings {
        model_path,
        ..MatteSettings::default()
    }
}
impl MatteSettings {
    fn options(&self, offline: bool) -> MatteOptions {
        MatteOptions {
            smoothing: Some(self.smoothing.smoothing),
            feather: Some(self.smoothing.feather),
            threshold: Some(self.smoothing.threshold),
            softness: Some(self.smoothing.softness),
            model_path: self
                .model_path
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned()),
            max_input_width: Some(512),
            max_fps: Some(self.fps),
            offline,
        }
    }
    fn prepare_options(&self) -> PrepareMatteOptions {
        PrepareMatteOptions {
            fps: self.fps,
            max_mask_width: self.mask_width,
            max_bytes: self.max_clip_bytes,
        }
    }
}
pub(crate) trait MatteFrameSource: Send + Sync {
    fn frame(&self, asset: &AssetId, source_time: f64) -> Result<MatteInputFrame, MatteError>;
}
pub(crate) trait MatteProcessorFactory: Send + Sync {
    fn processor(&self, offline: bool) -> Result<Box<dyn MatteProcessor>, MlError>;
}
struct OnnxFactory {
    settings: MatteSettings,
}
impl MatteProcessorFactory for OnnxFactory {
    fn processor(&self, offline: bool) -> Result<Box<dyn MatteProcessor>, MlError> {
        if self.settings.model_path.is_none() {
            return Err(MlError::ModelMissing {
                name: "webcam matte".to_owned(),
            });
        }
        let options = self.settings.options(offline);
        OnnxMatteProcessor::from_options(&options).map(|processor| Box::new(processor) as Box<_>)
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MattePlan {
    pub(crate) ready: Vec<ClipId>,
    pub(crate) pending: Vec<ClipId>,
    pub(crate) dropped: Vec<ClipId>,
}
#[derive(Clone, Debug)]
pub(crate) enum MatteEvent {
    Progress(MatteProgress),
    Ready(std::sync::Arc<PreparedMatte>),
    Failed { clip_id: ClipId, message: String },
}
#[derive(Clone, Debug, PartialEq)]
struct ClipSignature {
    media: Option<AssetId>,
    source_in: f64,
    duration: f64,
}
#[derive(Clone, Debug)]
struct MatteJob {
    clip_id: ClipId,
    media: Option<AssetId>,
    name: String,
    signature: ClipSignature,
}
struct Worker {
    generation: u64,
    rx: mpsc::Receiver<(u64, MatteEvent)>,
    cancel: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}
impl Worker {
    fn stop(mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        drop(self.handle.take());
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MatteClipStatus {
    Ready,
    Preparing(Option<f64>),
    MissingModel,
    Failed(String),
    Idle,
}
pub(crate) struct MatteController {
    settings: MatteSettings,
    factory: Arc<dyn MatteProcessorFactory>,
    caches: HashMap<ClipId, Arc<PreparedMatte>>,
    signatures: HashMap<ClipId, ClipSignature>,
    worker: Option<Worker>,
    generation: u64,
    last_error: Option<String>,
    last_progress: Option<MatteProgress>,
    pending: HashSet<ClipId>,
    failed: HashMap<ClipId, String>,
}
impl MatteController {
    pub(crate) fn new(settings: MatteSettings) -> Self {
        let factory = Arc::new(OnnxFactory {
            settings: settings.clone(),
        });
        Self::with_factory(settings, factory)
    }
    pub(crate) fn with_factory(
        settings: MatteSettings,
        factory: Arc<dyn MatteProcessorFactory>,
    ) -> Self {
        Self {
            settings,
            factory,
            caches: HashMap::new(),
            signatures: HashMap::new(),
            worker: None,
            generation: 0,
            last_error: None,
            last_progress: None,
            pending: HashSet::new(),
            failed: HashMap::new(),
        }
    }
    pub(crate) fn source(&self) -> ProjectMattes {
        ProjectMattes::from_shared(Arc::new(self.caches.clone()))
    }
    pub(crate) fn model_path(&self) -> Option<&Path> {
        self.settings.model_path.as_deref()
    }
    pub(crate) fn clip_status(&self, clip_id: &ClipId) -> MatteClipStatus {
        if self.caches.contains_key(clip_id) {
            return MatteClipStatus::Ready;
        }
        if self.pending.contains(clip_id) {
            let progress = self
                .last_progress
                .as_ref()
                .filter(|p| &p.clip_id == clip_id)
                .map(|p| p.progress);
            return MatteClipStatus::Preparing(progress);
        }
        if let Some(message) = self.failed.get(clip_id) {
            return MatteClipStatus::Failed(message.clone());
        }
        if self.settings.model_path.is_none() {
            return MatteClipStatus::MissingModel;
        }
        MatteClipStatus::Idle
    }
    pub(crate) fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }
    pub(crate) fn plan(&mut self, project: &Project) -> MattePlan {
        let jobs = self.jobs(project);
        let prewarm_jobs = self.prewarm_jobs(project);
        let mut plan = MattePlan::default();
        let stale: Vec<ClipId> = self
            .signatures
            .iter()
            .filter(|(clip_id, signature)| {
                let current = jobs
                    .iter()
                    .chain(prewarm_jobs.iter())
                    .find(|job| &job.clip_id == *clip_id);
                current.is_none_or(|job| &job.signature != *signature)
            })
            .map(|(clip_id, _)| clip_id.clone())
            .collect();
        for clip_id in stale {
            self.signatures.remove(&clip_id);
            if self.caches.remove(&clip_id).is_some() {
                plan.dropped.push(clip_id);
            }
        }
        for job in jobs {
            self.note_signature(&job);
            if self.caches.contains_key(&job.clip_id) {
                plan.ready.push(job.clip_id);
            } else {
                plan.pending.push(job.clip_id);
            }
        }
        plan
    }
    pub(crate) fn reconcile(
        &mut self,
        project: &Project,
        frames: Arc<dyn MatteFrameSource>,
    ) -> MattePlan {
        self.last_error = None;
        self.last_progress = None;
        let plan = self.plan(project);
        if let Some(worker) = self.worker.take() {
            worker.stop();
        }
        self.pending.clear();
        if plan.pending.is_empty() {
            return plan;
        }
        if self.settings.model_path.is_none() {
            tracing::warn!(
                clips = plan.pending.len(),
                "background blur requested but no webcam matte model is installed"
            );
            self.last_error = Some(MatteError::ModelMissing.to_string());
            return plan;
        }
        self.failed.retain(|id, _| !plan.pending.contains(id));
        let jobs: Vec<MatteJob> = self
            .jobs(project)
            .into_iter()
            .filter(|job| plan.pending.contains(&job.clip_id))
            .collect();
        self.start_worker(jobs, frames, WORKER_NAME);
        plan
    }
    pub(crate) fn prewarm(
        &mut self,
        project: &Project,
        frames: Arc<dyn MatteFrameSource>,
    ) -> MattePlan {
        if self.settings.model_path.is_none() || self.worker.is_some() {
            return MattePlan::default();
        }
        // Opt-in only: never decode/prepare mattes for webcam clips whose
        // background blur is off; that work only burns RAM (and CPU) with
        // no visible effect.
        let enabled = self.jobs(project);
        if enabled.is_empty() {
            return MattePlan::default();
        }
        let mut plan = MattePlan::default();
        let mut jobs = Vec::new();
        for job in self.prewarm_jobs(project) {
            self.note_signature(&job);
            if self.caches.contains_key(&job.clip_id) {
                if enabled.iter().any(|ready| ready.clip_id == job.clip_id) {
                    plan.ready.push(job.clip_id);
                }
            } else {
                plan.pending.push(job.clip_id.clone());
                jobs.push(job);
            }
        }
        if !jobs.is_empty() {
            self.start_worker(jobs, frames, PREWARM_WORKER_NAME);
        }
        plan
    }
    fn start_worker(
        &mut self,
        jobs: Vec<MatteJob>,
        frames: Arc<dyn MatteFrameSource>,
        thread_name: &'static str,
    ) {
        self.pending = jobs.iter().map(|job| job.clip_id.clone()).collect();
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let factory = Arc::clone(&self.factory);
        let settings = self.settings.clone();
        let handle = std::thread::Builder::new()
            .name(thread_name.to_owned())
            .spawn(move || {
                let send = |event: MatteEvent| tx.send((generation, event)).is_ok();
                for job in jobs {
                    if worker_cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let clip_id = job.clip_id.clone();
                    let event = prepare_job(
                        &job,
                        &*frames,
                        &*factory,
                        &settings,
                        false,
                        &worker_cancel,
                        |p| {
                            let _ = tx.send((generation, MatteEvent::Progress(p)));
                        },
                    );
                    match event {
                        Ok(matte) => {
                            if !send(MatteEvent::Ready(Arc::new(matte))) {
                                break;
                            }
                        }
                        Err(MatteError::Cancelled) => break,
                        Err(error) => {
                            let failed = MatteEvent::Failed {
                                clip_id,
                                message: error.to_string(),
                            };
                            let _ = send(failed);
                        }
                    }
                }
            })
            .map_err(|e| MatteError::Worker {
                message: e.to_string(),
            });
        match handle {
            Ok(handle) => {
                self.worker = Some(Worker {
                    generation,
                    rx,
                    cancel,
                    handle: Some(handle),
                });
            }
            Err(error) => {
                tracing::warn!(%error, "background blur worker could not start");
                self.pending.clear();
                self.last_error = Some(error.to_string());
            }
        }
    }
    pub(crate) fn poll(&mut self) -> Vec<MatteEvent> {
        let mut events = Vec::new();
        let Some(worker) = self.worker.take() else {
            return events;
        };
        let mut finished = false;
        loop {
            match worker.rx.try_recv() {
                Ok((generation, event)) => {
                    if generation != worker.generation {
                        continue;
                    }
                    match &event {
                        MatteEvent::Progress(progress) => {
                            self.last_progress = Some(progress.clone())
                        }
                        MatteEvent::Ready(matte) => {
                            self.pending.remove(matte.clip_id());
                            self.failed.remove(matte.clip_id());
                            self.insert(Arc::clone(matte));
                        }
                        MatteEvent::Failed { clip_id, message } => {
                            tracing::warn!(clip = %clip_id, %message, "webcam matte preparation failed");
                            self.pending.remove(clip_id);
                            self.failed.insert(clip_id.clone(), message.clone());
                            self.last_error = Some(message.clone());
                        }
                    }
                    events.push(event);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if !finished {
            self.worker = Some(worker);
        } else {
            self.pending.clear();
        }
        events
    }
    pub(crate) fn prepare_export(
        &self,
        project: &Project,
        frames: &dyn MatteFrameSource,
        cancel: &Arc<AtomicBool>,
        mut on_progress: impl FnMut(MatteProgress),
    ) -> Result<ProjectMattes, MatteError> {
        let jobs = self.jobs(project);
        if jobs.is_empty() {
            return Ok(ProjectMattes::default());
        }
        if self.settings.model_path.is_none() {
            tracing::warn!(
                clips = jobs.len(),
                "export requested background blur but no webcam matte model is installed"
            );
            return Err(MatteError::ModelMissing);
        }
        let mut caches = Vec::with_capacity(jobs.len());
        for job in jobs {
            if cancel.load(Ordering::Relaxed) {
                return Err(MatteError::Cancelled);
            }
            let matte = prepare_job(
                &job,
                frames,
                &*self.factory,
                &self.settings,
                true,
                cancel,
                &mut on_progress,
            )?;
            caches.push(matte);
        }
        Ok(ProjectMattes::new(caches, self.settings.max_project_bytes))
    }
    fn note_signature(&mut self, job: &MatteJob) {
        self.signatures
            .insert(job.clip_id.clone(), job.signature.clone());
    }
    fn jobs(&self, project: &Project) -> Vec<MatteJob> {
        self.jobs_for(project, true)
    }
    fn prewarm_jobs(&self, project: &Project) -> Vec<MatteJob> {
        // Prewarm is an opt-in speedup for clips that already need a matte;
        // it must not pull in blur-disabled webcam clips.
        self.jobs_for(project, true)
    }
    fn jobs_for(&self, project: &Project, enabled_only: bool) -> Vec<MatteJob> {
        let wanted = |clip: &Clip| {
            if enabled_only {
                needs_matte(clip)
            } else {
                clip.kind == ClipKind::Webcam && clip.media_id.is_some() && needs_matte(clip)
            }
        };
        project
            .clips()
            .filter(|c| wanted(c))
            .map(Self::job_for)
            .collect()
    }
    fn job_for(clip: &Clip) -> MatteJob {
        MatteJob {
            clip_id: clip.id.clone(),
            media: clip.media_id.clone(),
            name: clip.name.clone(),
            signature: ClipSignature {
                media: clip.media_id.clone(),
                source_in: clip.source_in,
                duration: clip.duration,
            },
        }
    }
    fn insert(&mut self, matte: Arc<PreparedMatte>) {
        let clip_id = matte.clip_id().clone();
        let bytes = matte.byte_len();
        self.caches.insert(clip_id.clone(), matte);
        let max = self.settings.max_project_bytes;
        while self.caches.values().map(|c| c.byte_len()).sum::<usize>() > max {
            let victim = self.caches.keys().find(|c| **c != clip_id).cloned();
            match victim {
                Some(v) => {
                    self.caches.remove(&v);
                }
                None => break,
            }
        }
        if self
            .caches
            .get(&clip_id)
            .is_some_and(|c| c.byte_len() == bytes)
        {
            self.last_error = None;
        }
    }
}
/// `true` when a clip is a webcam layer with background blur enabled.
pub fn needs_matte(clip: &Clip) -> bool {
    clip.kind == ClipKind::Webcam && clip.effects.background_blur_enabled()
}
fn prepare_job<P>(
    job: &MatteJob,
    frames: &dyn MatteFrameSource,
    factory: &dyn MatteProcessorFactory,
    settings: &MatteSettings,
    offline: bool,
    cancel: &Arc<AtomicBool>,
    mut on_progress: P,
) -> Result<PreparedMatte, MatteError>
where
    P: FnMut(MatteProgress),
{
    let Some(media) = &job.media else {
        return Err(MatteError::MissingMedia {
            name: job.name.clone(),
        });
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(MatteError::Cancelled);
    }
    let mut processor = factory.processor(offline)?;
    let options = settings.prepare_options();
    let result = prepare_matte_cache(
        job.clip_id.clone(),
        job.signature.source_in,
        job.signature.duration,
        &options,
        |source_time| {
            if cancel.load(Ordering::Relaxed) {
                return Err(MlError::Cancelled);
            }
            frames
                .frame(media, source_time)
                .map_err(|error| MlError::Matte {
                    message: error.to_string(),
                })
        },
        &mut *processor,
        |progress| on_progress(progress.clone()),
    );
    processor.dispose();
    match result {
        Ok(matte) => Ok(matte),
        Err(MlError::Cancelled) => Err(MatteError::Cancelled),
        Err(error) => Err(MatteError::Ml(error)),
    }
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use ezdit_ml::{Mask, MatteProcessor};
    use ezdit_model::{AssetId, Extra, Track, TrackId, TrackKind};
    use std::sync::atomic::AtomicUsize;
    struct FakeFrames(AtomicUsize);
    impl MatteFrameSource for FakeFrames {
        fn frame(&self, _asset: &AssetId, _t: f64) -> Result<MatteInputFrame, MatteError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(MatteInputFrame {
                width: 8,
                height: 8,
                rgba: vec![128; 256],
            })
        }
    }
    struct FakeProcessor;
    impl MatteProcessor for FakeProcessor {
        fn process(&mut self, frame: &MatteInputFrame, time: f64) -> Result<Mask, MlError> {
            Ok(Mask {
                width: frame.width,
                height: frame.height,
                alpha: vec![0.8; (frame.width * frame.height) as usize],
                timestamp: time,
            })
        }
        fn dispose(&mut self) {}
    }
    struct FakeFactory(Arc<AtomicBool>);
    impl MatteProcessorFactory for FakeFactory {
        fn processor(&self, offline: bool) -> Result<Box<dyn MatteProcessor>, MlError> {
            self.0.store(offline, Ordering::Relaxed);
            Ok(Box::new(FakeProcessor))
        }
    }
    const CLIP: &str = "clip-webcam";
    fn settings(model: Option<PathBuf>) -> MatteSettings {
        MatteSettings {
            model_path: model,
            fps: 4.0,
            mask_width: 64,
            max_clip_bytes: 1024 * 1024,
            max_project_bytes: 4 * 1024 * 1024,
            ..MatteSettings::default()
        }
    }
    fn fake_controller() -> (MatteController, Arc<AtomicBool>, Arc<FakeFrames>) {
        let offline = Arc::new(AtomicBool::new(false));
        let factory = Arc::new(FakeFactory(Arc::clone(&offline)));
        let model = Some(PathBuf::from("/models/selfie.onnx"));
        (
            MatteController::with_factory(settings(model), factory),
            offline,
            Arc::new(FakeFrames(AtomicUsize::new(0))),
        )
    }
    fn project(matte: bool, duration: f64) -> Project {
        let mut project = Project::blank(ezdit_model::ProjectId::from("p"), "Project");
        let mut clip = crate::testkit::screen_clip(CLIP, 0.0, duration);
        clip.name = "Webcam".to_owned();
        clip.kind = ClipKind::Webcam;
        clip.media_id = Some(AssetId::from("asset-webcam"));
        clip.effects.matte = Some(matte);
        project.tracks.push(Track {
            id: TrackId::from("track-webcam"),
            kind: TrackKind::Video,
            name: "Webcam".to_owned(),
            muted: false,
            locked: false,
            clips: vec![clip],
            extra: Extra::new(),
        });
        project
    }
    #[test]
    fn export_uses_a_fresh_offline_processor_and_skips_disabled_clips() {
        let (controller, offline, frames) = fake_controller();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut progress = Vec::new();
        let source = controller
            .prepare_export(&project(true, 2.0), &*frames, &cancel, |u| progress.push(u))
            .unwrap();
        assert!(offline.load(Ordering::Relaxed) && source.len() == 1 && !progress.is_empty());
        assert!(progress.last().is_some_and(|last| last.progress >= 1.0));
        assert!(
            controller
                .prepare_export(&project(false, 2.0), &*frames, &cancel, |_| {})
                .unwrap()
                .is_empty()
        );
        let cancelled = Arc::new(AtomicBool::new(true));
        let error = controller
            .prepare_export(&project(true, 2.0), &*frames, &cancelled, |_| {})
            .unwrap_err();
        assert!(matches!(error, MatteError::Cancelled));
        let bare = MatteController::new(MatteSettings::default());
        let quiet = Arc::new(FakeFrames(AtomicUsize::new(0)));
        assert!(
            bare.prepare_export(&project(false, 2.0), &*quiet, &cancel, |_| {})
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            bare.prepare_export(&project(true, 1.0), &*quiet, &cancel, |_| {}),
            Err(MatteError::ModelMissing)
        ));
    }
    #[test]
    fn prewarm_skips_blur_disabled_webcam_clips() {
        let (mut controller, _offline, frames) = fake_controller();
        let frames_dyn: Arc<dyn MatteFrameSource> = frames.clone();
        // Blur off: prewarm must be a no-op and never touch the frame source.
        let plan = controller.prewarm(&project(false, 2.0), frames_dyn.clone());
        assert!(plan.pending.is_empty() && plan.ready.is_empty());
        assert_eq!(frames.0.load(Ordering::Relaxed), 0);
        assert_eq!(
            controller.clip_status(&ClipId::from(CLIP)),
            MatteClipStatus::Idle
        );
        // Reducible budgets: defaults stay well under the old 192/64 MiB caps.
        let defaults = MatteSettings::default();
        assert_eq!(defaults.max_project_bytes, 48 * 1024 * 1024);
        assert_eq!(defaults.max_clip_bytes, 24 * 1024 * 1024);
    }
}
