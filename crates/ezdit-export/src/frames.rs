//! Decoded-frame priming and the render ← media adapter for export.
use crate::ExportMedia;
use ezdit_core::AssetId;
use ezdit_media::{FrameLease, FramePixels};
use ezdit_render::{FrameRef, FrameSource};
use ezdit_scene::Scene;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
value_struct! {
    FrameRequest; "One decode a frame needs.";
    #[derive(Clone, Debug, PartialEq)];
    "Asset to decode." asset_id: AssetId; "Source time in seconds." source_time: f64;
}
type RequestKey = (AssetId, i64);
fn request_micros(source_time: f64) -> i64 {
    let time = if source_time.abs() < 1e-9 {
        0.0
    } else {
        source_time
    };
    (time * 1_000_000.0).round() as i64
}
fn key_of(asset_id: &AssetId, source_time: f64) -> RequestKey {
    (asset_id.clone(), request_micros(source_time))
}
fn push_request(
    requests: &mut Vec<FrameRequest>,
    seen_micros: &mut Vec<i64>,
    asset_id: &AssetId,
    source_time: f64,
) {
    let micros = request_micros(source_time);
    if requests
        .iter()
        .zip(seen_micros.iter())
        .any(|(request, at)| request.asset_id == *asset_id && *at == micros)
    {
        return;
    }
    seen_micros.push(micros);
    requests.push(FrameRequest {
        asset_id: asset_id.clone(),
        source_time,
    });
}
fn scene_frames(scene: &Scene) -> impl Iterator<Item = (&AssetId, f64)> + '_ {
    scene
        .background
        .asset_id
        .as_ref()
        .map(|asset| (asset, scene.background.source_time))
        .into_iter()
        .chain(
            scene
                .active_layers()
                .iter()
                .map(|layer| (&layer.asset_id, layer.source_time)),
        )
}
pub(crate) fn collect_scene_requests_into(
    scene: &Scene,
    requests: &mut Vec<FrameRequest>,
    seen_micros: &mut Vec<i64>,
) {
    requests.clear();
    seen_micros.clear();
    for (asset_id, source_time) in scene_frames(scene) {
        push_request(requests, seen_micros, asset_id, source_time);
    }
}
value_struct! {
    PrimeReport; "What one priming pass requested and what it could not decode.";
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)];
    "Requests sent to the media seam." requests: usize; "Requests that could not decode." missing: usize;
    "Requests served by a retained covering lease." reused: usize;
    "Requests slower than a cache hit (a real decode/seek)." slow_decodes: usize;
}
const SLOW_DECODE_MS: u64 = 2;
fn lease_covers(lease: &FrameLease, time: f64, strict_end: bool) -> bool {
    if lease.duration > 1e-9 {
        let end_eps = if strict_end { 0.0 } else { 1e-4 };
        time >= lease.timestamp - 1e-4 && time < lease.timestamp + lease.duration + end_eps
    } else {
        (time - lease.timestamp).abs() <= 1e-4
    }
}
pub(crate) struct ExportFrameSource<'a> {
    media: &'a dyn ExportMedia,
    leases: Vec<(RequestKey, FrameLease)>,
    keys: Vec<RequestKey>,
    last_missing: Vec<String>,
}
impl<'a> ExportFrameSource<'a> {
    pub(crate) fn new(media: &'a dyn ExportMedia) -> Self {
        Self {
            media,
            leases: Vec::new(),
            keys: Vec::new(),
            last_missing: Vec::new(),
        }
    }
    pub(crate) fn prime(&mut self, scene: &Scene) -> PrimeReport {
        self.keys.clear();
        self.last_missing.clear();
        let mut report = PrimeReport::default();
        for (asset_id, source_time) in scene_frames(scene) {
            self.prime_request(asset_id, source_time, &mut report);
        }
        let keys = std::mem::take(&mut self.keys);
        self.leases.retain(|(key, _)| keys.contains(key));
        self.keys = keys;
        report
    }
    fn prime_request(&mut self, asset_id: &AssetId, source_time: f64, report: &mut PrimeReport) {
        let key = key_of(asset_id, source_time);
        if self.keys.contains(&key) {
            return;
        }
        if let Some(lease) = self
            .leases
            .iter()
            .find(|(_, lease)| {
                lease.asset_id == *asset_id && lease_covers(lease, source_time, true)
            })
            .map(|(_, lease)| lease.clone())
        {
            self.keys.push(key.clone());
            self.leases.push((key, lease));
            report.reused += 1;
            return;
        }
        self.keys.push(key.clone());
        report.requests += 1;
        let started = std::time::Instant::now();
        match self.media.frame_lease(asset_id, source_time) {
            Ok(lease) => {
                if started.elapsed().as_millis() > u128::from(SLOW_DECODE_MS) {
                    report.slow_decodes += 1;
                }
                self.leases.push((key, lease));
            }
            Err(error) => {
                report.missing += 1;
                let message = format!(
                    "Could not decode frames from \"{}\": {error}",
                    asset_id.as_str()
                );
                (!self.last_missing.contains(&message)).then(|| self.last_missing.push(message));
            }
        }
    }
    pub(crate) fn warnings(&self) -> &[String] {
        &self.last_missing
    }
    pub(crate) fn clear(&mut self) {
        self.leases.clear();
    }
    pub(crate) fn frame_span(&self, asset: &AssetId, source_time: f64) -> Option<(f64, f64)> {
        self.lease(asset, source_time)
            .map(|lease| (lease.timestamp, lease.duration))
    }
    fn lease(&self, asset: &AssetId, source_time: f64) -> Option<&FrameLease> {
        let key = key_of(asset, source_time);
        if let Some((_, lease)) = self.leases.iter().find(|(candidate, _)| *candidate == key) {
            return Some(lease);
        }
        self.leases
            .iter()
            .filter(|(_, lease)| {
                lease.asset_id == *asset && lease_covers(lease, source_time, false)
            })
            .max_by(|left, right| left.1.timestamp.total_cmp(&right.1.timestamp))
            .map(|(_, lease)| lease)
    }
}
impl FrameSource for ExportFrameSource<'_> {
    fn frame<'a>(&'a self, asset: &AssetId, source_time: f64) -> Option<FrameRef<'a>> {
        let lease = self.lease(asset, source_time)?;
        let (width, height) = lease.size();
        match lease.pixels.as_ref() {
            FramePixels::Rgba8 { pixels, .. } => Some(FrameRef::rgba(pixels, width, height)),
            FramePixels::Nv12 { y, uv, .. } => Some(FrameRef::nv12(y, uv, width, height)),
        }
    }
    fn frame_key(&self, asset: &AssetId, source_time: f64) -> Option<u64> {
        let identity_time = self
            .lease(asset, source_time)
            .map_or(source_time, |lease| lease.timestamp);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key_of(asset, identity_time).hash(&mut hasher);
        Some(hasher.finish())
    }
}
value_struct! {
    PrefetchJob; "One sequential decode-ahead batch handed to the worker thread.";
    #[derive(Clone, Debug, PartialEq)];
    "Asset to decode." asset_id: AssetId; "Source time of the first frame to decode." from: f64;
    "Number of sequential source frames to decode." count: usize;
}
pub(crate) const DECODE_AHEAD_QUEUE: usize = 8;
#[derive(Clone, Copy, Debug)]
struct AssetCursor {
    cursor: f64,
    prev_ts: f64,
    last_request: f64,
}
impl AssetCursor {
    fn at(lease_ts: f64, duration: f64, requested: f64) -> Self {
        Self {
            cursor: lease_ts + duration,
            prev_ts: lease_ts,
            last_request: requested,
        }
    }
}
#[derive(Debug)]
pub(crate) struct PrefetchScheduler {
    lookahead: usize,
    assets: HashMap<AssetId, AssetCursor>,
}
impl PrefetchScheduler {
    pub(crate) fn new(lookahead: usize) -> Self {
        Self {
            lookahead: lookahead.clamp(1, 8),
            assets: HashMap::new(),
        }
    }
    pub(crate) fn reset(&mut self, a: &AssetId, ts: f64, dur: f64, req: f64, fb: f64) {
        let duration = effective_duration(dur, None, fb);
        self.assets
            .insert(a.clone(), AssetCursor::at(ts, duration, req));
    }
    pub(crate) fn observe(
        &mut self,
        a: &AssetId,
        ts: f64,
        dur: f64,
        req: f64,
        fb: f64,
    ) -> Option<PrefetchJob> {
        let prior = self.assets.get(a).copied();
        let step_hint = prior.and_then(|state| {
            let delta = req - state.last_request;
            (delta > 1e-4 && delta < 1.0).then_some(delta)
        });
        let duration = effective_duration(dur, step_hint, fb);
        if duration.partial_cmp(&1e-9) != Some(std::cmp::Ordering::Greater) {
            return None;
        }
        let mut state = prior.unwrap_or_else(|| AssetCursor::at(ts, duration, req));
        if ts < state.prev_ts - 1e-3 || ts > state.cursor + 2.0 {
            state.cursor = ts + duration;
        }
        state.prev_ts = ts;
        state.last_request = req;
        let horizon = ts + duration * self.lookahead as f64;
        let mut count = 0_usize;
        while state.cursor + (count as f64) * duration < horizon - 1e-9 {
            count += 1;
        }
        let job = (count > 0).then(|| PrefetchJob {
            asset_id: a.clone(),
            from: state.cursor,
            count,
        });
        if count > 0 {
            state.cursor += (count as f64) * duration;
        }
        self.assets.insert(a.clone(), state);
        job
    }
    pub(crate) fn rewind(&mut self, job: &PrefetchJob) {
        if let Some(state) = self.assets.get_mut(&job.asset_id)
            && state.cursor > job.from
        {
            state.cursor = job.from;
        }
    }
}
fn effective_duration(lease_duration: f64, step_hint: Option<f64>, fallback_step: f64) -> f64 {
    if lease_duration > 1e-9 && lease_duration.is_finite() {
        lease_duration
    } else if let Some(step) = step_hint {
        step
    } else if fallback_step > 1e-9 && fallback_step.is_finite() {
        fallback_step
    } else {
        0.0
    }
}
pub(crate) struct DecodeAheadWorker {
    tx: SyncSender<PrefetchJob>,
    submitted: Arc<AtomicU64>,
    completed: Arc<AtomicU64>,
}
impl DecodeAheadWorker {
    pub(crate) fn channel() -> (Self, Receiver<PrefetchJob>) {
        let (tx, jobs) = sync_channel::<PrefetchJob>(DECODE_AHEAD_QUEUE);
        let submitted = Arc::new(AtomicU64::new(0));
        let completed = Arc::new(AtomicU64::new(0));
        (
            Self {
                tx,
                submitted,
                completed,
            },
            jobs,
        )
    }
    pub(crate) fn completion_counter(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.completed)
    }
    pub(crate) fn run_worker(
        jobs: Receiver<PrefetchJob>,
        media: &dyn ExportMedia,
        completed: &AtomicU64,
    ) {
        for job in jobs {
            let _ = media.prefetch(&job.asset_id, job.from, job.count);
            completed.fetch_add(1, Ordering::SeqCst);
        }
    }
    pub(crate) fn submit(&self, job: &PrefetchJob) -> bool {
        let sent = self.tx.try_send(job.clone());
        if sent.is_ok() {
            self.submitted.fetch_add(1, Ordering::SeqCst);
        }
        sent.is_ok()
    }
    pub(crate) fn wait_idle(&self) {
        while self.completed.load(Ordering::SeqCst) < self.submitted.load(Ordering::SeqCst) {
            std::thread::park_timeout(std::time::Duration::from_millis(1));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use ezdit_scene::{Camera, SceneLayer};
    fn layer(asset: &AssetId, source_time: f64) -> SceneLayer {
        SceneLayer {
            asset_id: asset.clone(),
            source_time,
            ..SceneLayer::default()
        }
    }
    #[test]
    fn scene_requests_dedupe() {
        let asset = AssetId::from("same");
        let mut scene = Scene::default();
        scene.background.asset_id = Some(asset.clone());
        scene.background.source_time = 2.0;
        scene.layers = vec![layer(&asset, 2.0), layer(&asset, 2.0)];
        scene.layer_count = 2;
        let (mut requests, mut seen) = (Vec::new(), Vec::new());
        collect_scene_requests_into(&scene, &mut requests, &mut seen);
        assert_eq!(requests.len(), 1);
        scene.layer_count = 0;
        collect_scene_requests_into(&scene, &mut requests, &mut seen);
        assert_eq!(requests.len(), 1);
    }
    type MR<T> = Result<T, ezdit_media::MediaError>;
    struct CountingMedia {
        calls: std::sync::atomic::AtomicUsize,
    }
    impl ExportMedia for CountingMedia {
        fn frame_lease(&self, a: &AssetId, t: f64) -> MR<FrameLease> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let step = 1.0 / 30.0;
            let timestamp = (t / step).floor() * step;
            Ok(FrameLease {
                asset_id: a.clone(),
                timestamp,
                duration: step,
                exact: true,
                pixels: Arc::new(FramePixels::Rgba8 {
                    width: 2,
                    height: 2,
                    pixels: vec![7; 16],
                }),
                color: ezdit_media::ColorInfo::default(),
            })
        }
        fn decode_audio(
            &self,
            _: &AssetId,
            _: &ezdit_media::AudioDecodeOptions,
        ) -> MR<ezdit_media::AudioBuffer> {
            Err(ezdit_media::MediaError::NoAudio {
                name: "counting".to_owned(),
            })
        }
        fn prefetch(&self, _: &AssetId, _: f64, _: usize) -> MR<()> {
            Ok(())
        }
    }
    fn scene_at(asset: &AssetId, source_time: f64) -> Scene {
        Scene {
            width: 100,
            height: 100,
            time: source_time,
            layers: vec![layer(asset, source_time)],
            layer_count: 1,
            camera: Camera::identity(),
            ..Default::default()
        }
    }
    #[test]
    fn scheduler_and_priming_cases() {
        let asset = AssetId::from("screen");
        let step = 1.0 / 60.0;
        let mut scheduler = PrefetchScheduler::new(4);
        let first = scheduler
            .observe(&asset, 0.0, step, 0.0, step)
            .expect("initial batch");
        assert_eq!((first.from, first.count), (step, 3));
        let mut expected_from = first.from + (first.count as f64) * step;
        for index in 1..30_u64 {
            let ts = index as f64 * step;
            let job = scheduler
                .observe(&asset, ts, step, ts, step)
                .expect("steady-state job");
            assert_eq!(job.count, 1, "frame {index}");
            assert!((job.from - expected_from).abs() < 1e-9, "frame {index}");
            expected_from += step;
        }
        let mut scheduler = PrefetchScheduler::new(2);
        let dropped = scheduler
            .observe(&asset, 0.0, step, 0.0, step)
            .expect("initial batch");
        scheduler.rewind(&dropped);
        assert_eq!(
            scheduler
                .observe(&asset, 0.0, step, 0.0, step)
                .expect("re-emitted"),
            dropped
        );
        let (worker, _jobs) = DecodeAheadWorker::channel();
        let job = PrefetchJob {
            asset_id: asset.clone(),
            from: 0.0,
            count: 1,
        };
        for _ in 0..DECODE_AHEAD_QUEUE {
            assert!(worker.submit(&job));
        }
        assert!(!worker.submit(&job), "a full queue drops without blocking");
        let media = CountingMedia {
            calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let mut source = ExportFrameSource::new(&media);
        let mut keys = Vec::new();
        for index in 0..6_u64 {
            let time = index as f64 / 60.0;
            assert_eq!(source.prime(&scene_at(&asset, time)).missing, 0);
            keys.push(source.frame_key(&asset, time).expect("primed key"));
            assert!(
                source.frame(&asset, time).is_some(),
                "frame available at {time}"
            );
        }
        assert_eq!(media.calls.load(Ordering::SeqCst), 3);
        assert!(keys[0] == keys[1] && keys[2] == keys[3] && keys[0] != keys[2]);
    }
}
