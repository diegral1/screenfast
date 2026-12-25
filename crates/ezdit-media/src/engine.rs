//! The FFmpeg-backed media engine: registry, decoder workers, cache and derived media.
use crate::audio as audio_decode;
use crate::cache::{CachedFrame, FrameCache};
use crate::decode::{DecodeWorker, DecodedFrame, MAX_SEQUENTIAL_GAP, SeekMode};
use crate::filmstrip_math;
use crate::frame_math::{clamp_time, frame_covers, preview_lead_secs, protected_window};
use crate::{
    AssetMetadata, AssetMetadata as Metadata, AudioBuffer, AudioDecodeOptions, Filmstrip,
    FilmstripOptions, FrameLease, MediaEngineOptions, MediaError, MediaKind, MediaProvider,
    Waveform, WaveformOptions, filmstrip, fingerprint, image_source, probe,
};
use ezdit_core::AssetId;
use parking_lot::{Condvar, Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};
static IMPORT_COUNTER: AtomicU64 = AtomicU64::new(1);
struct AssetEntry {
    path: PathBuf,
    metadata: AssetMetadata,
    fingerprint: String,
}
/// The FFmpeg-backed engine. Construction is cheap; decoders open per asset on demand.
pub struct MediaEngine {
    options: MediaEngineOptions,
    cache_dir: Option<PathBuf>,
    assets: RwLock<HashMap<AssetId, Arc<AssetEntry>>>,
    cache: Arc<Mutex<FrameCache>>,
    workers: Mutex<HashMap<AssetId, Arc<DecodeWorker>>>,
    warming: Arc<Mutex<HashSet<AssetId>>>,
    preview_pumps: Mutex<HashMap<AssetId, Arc<PreviewPump>>>,
}
struct PreviewPump {
    asset: AssetId,
    cache: Arc<Mutex<FrameCache>>,
    horizon: Mutex<Option<f64>>,
    last_playhead: Mutex<Option<f64>>,
    reset_cursor: AtomicBool,
    gap_seek_latch: Mutex<Option<(Instant, f64)>>,
    pending: Mutex<bool>,
    decode_error: Mutex<Option<String>>,
    wake: Condvar,
    stopped: AtomicBool,
    lead_secs: f64,
}
const HORIZON_RESET_BACK: f64 = 0.75;
const SEEK_BACK_RESET: f64 = 0.1;
const PREVIEW_GAP_SEEK_SECS: f64 = 0.25;
const GAP_SEEK_THROTTLE: Duration = Duration::from_millis(250);
fn gap_seek_allowed(last: Option<(Instant, f64)>, now: Instant, target: f64, lead: f64) -> bool {
    let Some((issued_at, seek_target)) = last else {
        return true;
    };
    if now.duration_since(issued_at) >= GAP_SEEK_THROTTLE {
        return true;
    }
    let (ws, we) = protected_window(seek_target, lead);
    target < ws || target > we
}
fn pump_should_reset(next_time: Option<f64>, last_desired: Option<f64>, desired: f64) -> bool {
    match (next_time, last_desired) {
        (None, _) => true,
        (Some(t), _) if desired > t + MAX_SEQUENTIAL_GAP => true,
        (_, Some(prev)) => desired < prev - SEEK_BACK_RESET,
        _ => false,
    }
}
fn raised_horizon(current: Option<f64>, playhead: f64, lead: f64) -> f64 {
    let requested = playhead + lead;
    match current {
        Some(existing) if requested < existing - HORIZON_RESET_BACK => requested,
        Some(existing) => existing.max(requested),
        None => requested,
    }
}
impl PreviewPump {
    fn spawn(
        asset: AssetId,
        worker: Arc<DecodeWorker>,
        cache: Arc<Mutex<FrameCache>>,
        fps: f64,
        look_ahead: usize,
    ) -> Arc<Self> {
        let frame_step = 1.0 / fps.max(1.0);
        // Lead capped in seconds: 48 frames at 10 fps is 4.7 s of cache-starving lookahead.
        let lead_secs = preview_lead_secs(fps, look_ahead);
        let pump = Arc::new(Self {
            asset: asset.clone(),
            cache: Arc::clone(&cache),
            horizon: Mutex::new(None),
            last_playhead: Mutex::new(None),
            reset_cursor: AtomicBool::new(false),
            gap_seek_latch: Mutex::new(None),
            pending: Mutex::new(false),
            decode_error: Mutex::new(None),
            wake: Condvar::new(),
            stopped: AtomicBool::new(false),
            lead_secs,
        });
        let (shared, thread_asset) = (Arc::clone(&pump), asset.clone());
        let spawned = thread::Builder::new()
            .name(format!("ezdit-preview-{}", asset.as_str()))
            .spawn(move || {
                let (mut next_time, mut last_desired) = (None::<f64>, None::<f64>);
                while let Some(mut horizon) = shared.wait_for_request() {
                    loop {
                        if shared.stopped.load(Ordering::Relaxed) {
                            return;
                        }
                        // The shared horizon is authoritative (a seek lowers it mid-decode).
                        let current = shared.current_horizon();
                        if current.is_finite() {
                            horizon = current;
                        }
                        let desired = (horizon - shared.lead_secs).max(0.0);
                        if shared.reset_cursor.swap(false, Ordering::Relaxed) || pump_should_reset(next_time, last_desired, desired) {
                            next_time = Some(desired);
                        }
                        last_desired = Some(desired);
                        let mut time = next_time.unwrap_or(desired);
                        if time >= horizon {
                            break;
                        }
                        if cache.lock().find(&thread_asset, time).is_some() {
                            time += frame_step;
                            next_time = Some(time);
                            continue;
                        }
                        let min_keep = (desired - frame_step * 2.0).max(0.0);
                        let decoded = match worker.preview_batch(time, horizon, min_keep, 8) {
                            Ok(frames) => frames,
                            Err(error) => {
                                tracing::debug!(asset = %thread_asset.as_str(), %error, "decode failed");
                                *shared.decode_error.lock() = Some(error.to_string());
                                break;
                            }
                        };
                        if decoded.is_empty() {
                            break;
                        }
                        let mut next = time;
                        if let Some(last) = decoded.last() {
                            next = last.timestamp + last.duration.max(frame_step);
                        }
                        {
                            let mut guard = cache.lock();
                            // Newest first: under cache pressure from another asset's
                            // pump, early batch frames (nearest the playhead) survive.
                            for frame in decoded.into_iter().rev() {
                                if !try_insert(&mut guard, &thread_asset, frame) {
                                    tracing::debug!(asset = %thread_asset.as_str(), "preview frame too large for the cache");
                                }
                            }
                            let _ = guard.find(&thread_asset, desired);
                        }
                        next_time = Some(if next > time { next } else { time + frame_step });
                    }
                }
            });
        if let Err(error) = spawned {
            pump.stopped.store(true, Ordering::Relaxed);
            tracing::debug!(%error, "could not start the preview pump");
        }
        pump
    }
    fn publish(&self, playhead: f64, horizon: f64, wake: bool) {
        *self.last_playhead.lock() = Some(playhead);
        *self.horizon.lock() = Some(horizon);
        self.register_protected(playhead);
        if wake {
            *self.decode_error.lock() = None;
            *self.pending.lock() = true;
            self.wake.notify_one();
        }
    }
    fn request(&self, playhead: f64) {
        if self.stopped.load(Ordering::Relaxed) {
            return;
        }
        // A backward step is a seek: lower the horizon even if `raised_horizon`
        // would keep the old (lead-inflated) value.
        let seeked_back = {
            let mut last = self.last_playhead.lock();
            let s = last.is_some_and(|p| playhead < p - SEEK_BACK_RESET);
            *last = Some(playhead);
            s
        };
        let (next, changed) = {
            let current = self.horizon.lock();
            let next = if seeked_back {
                playhead + self.lead_secs
            } else {
                raised_horizon(*current, playhead, self.lead_secs)
            };
            (
                next,
                seeked_back || current.is_none_or(|prev| (next - prev).abs() > 1e-6),
            )
        };
        self.publish(playhead, next, changed);
    }
    fn decode_error(&self) -> Option<String> {
        self.decode_error.lock().clone()
    }
    fn register_protected(&self, playhead: f64) {
        let (start, end) = protected_window(playhead, self.lead_secs);
        self.cache.lock().set_protected(&self.asset, start, end);
    }
    fn request_seek(&self, playhead: f64) -> bool {
        if self.stopped.load(Ordering::Relaxed) {
            return false;
        }
        let now = Instant::now();
        {
            let mut latch = self.gap_seek_latch.lock();
            if !gap_seek_allowed(*latch, now, playhead, self.lead_secs) {
                return false;
            }
            *latch = Some((now, playhead));
        }
        self.reset_cursor.store(true, Ordering::Relaxed);
        self.publish(playhead, playhead + self.lead_secs, true);
        true
    }
    fn current_horizon(&self) -> f64 {
        (*self.horizon.lock()).unwrap_or(f64::NEG_INFINITY)
    }
    fn last_playhead(&self) -> Option<f64> {
        *self.last_playhead.lock()
    }
    fn wait_for_request(&self) -> Option<f64> {
        let mut pending = self.pending.lock();
        while !*pending && !self.stopped.load(Ordering::Relaxed) {
            self.wake.wait(&mut pending);
        }
        if self.stopped.load(Ordering::Relaxed) {
            return None;
        }
        *pending = false;
        drop(pending);
        Some(self.current_horizon())
    }
    fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        self.cache.lock().clear_protected(&self.asset);
        self.wake.notify_all();
    }
}
fn try_insert(cache: &mut FrameCache, asset: &AssetId, decoded: DecodedFrame) -> bool {
    cache
        .insert(CachedFrame::from_decoded(asset.clone(), decoded))
        .is_some()
}
impl MediaEngine {
    /// Creates an engine with cache options.
    pub fn new(options: MediaEngineOptions) -> Self {
        // Bound glibc arena retention before any decoder worker spawns
        // (no-op off Linux/glibc, single-shot per process; see `trim`).
        crate::tune_allocator();
        Self {
            cache: Arc::new(Mutex::new(FrameCache::new(&options))),
            options,
            cache_dir: None,
            assets: RwLock::new(HashMap::new()),
            workers: Mutex::new(HashMap::new()),
            warming: Arc::new(Mutex::new(HashSet::new())),
            preview_pumps: Mutex::new(HashMap::new()),
        }
    }
    /// Sets where regenerable caches (filmstrips, peaks) are written.
    pub fn set_cache_dir(&mut self, path: Option<PathBuf>) {
        self.cache_dir = path;
    }
    /// Returns the engine's cache options.
    pub fn options(&self) -> &MediaEngineOptions {
        &self.options
    }
    /// Returns where regenerable caches are written, if set.
    pub fn cache_dir(&self) -> Option<&Path> {
        self.cache_dir.as_deref()
    }
    /// Probes a file, registers it and returns its id and metadata.
    pub fn import(&self, path: impl AsRef<Path>) -> Result<(AssetId, AssetMetadata), MediaError> {
        let path = path.as_ref();
        let metadata = probe::probe_file(path)?;
        let id = AssetId::from(self.next_asset_id(path));
        self.register(id.clone(), path, metadata.clone())?;
        Ok((id, metadata))
    }
    /// Registers an already-probed file under a caller-chosen id.
    pub fn register(
        &self,
        id: AssetId,
        path: impl Into<PathBuf>,
        metadata: AssetMetadata,
    ) -> Result<(), MediaError> {
        let path = path.into();
        let value = fingerprint::fingerprint_key(&path);
        self.assets.write().insert(
            id,
            Arc::new(AssetEntry {
                path,
                metadata,
                fingerprint: value,
            }),
        );
        Ok(())
    }
    /// Returns an asset's metadata.
    pub fn asset_metadata(&self, asset: &AssetId) -> Option<AssetMetadata> {
        self.entry(asset).ok().map(|e| e.metadata.clone())
    }
    /// Returns the asset's source path.
    pub fn asset_path(&self, asset: &AssetId) -> Option<PathBuf> {
        self.entry(asset).ok().map(|e| e.path.clone())
    }
    /// Ids of every registered asset, sorted for determinism (project switching
    pub fn registered_asset_ids(&self) -> Vec<AssetId> {
        let mut ids: Vec<AssetId> = self.assets.read().keys().cloned().collect();
        ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        ids
    }
    /// Forgets an asset and drops its decoders and cached frames.
    pub fn remove_asset(&self, asset: &AssetId) {
        self.assets.write().remove(asset);
        self.warming.lock().remove(asset);
        if let Some(pump) = self.preview_pumps.lock().remove(asset) {
            pump.stop();
        }
        if let Some(worker) = self.workers.lock().remove(asset) {
            drop(worker);
        }
        self.cache.lock().clear_asset(asset);
    }
    /// Drops an asset's decoder worker, releasing its FFmpeg buffers and thread.
    /// Cached frames survive and a later request reopens the decoder lazily.
    /// Use after thumbnail-only or one-off still decodes.
    pub fn release_worker(&self, asset: &AssetId) {
        let worker = self.workers.lock().remove(asset);
        drop(worker);
    }
    /// Drops every decoder worker that is not backing a live preview pump and
    /// returns how many were released.
    pub fn evict_idle_workers(&self) -> usize {
        let active: HashSet<AssetId> = self.preview_pumps.lock().keys().cloned().collect();
        let mut released = Vec::new();
        {
            let mut workers = self.workers.lock();
            let idle: Vec<AssetId> = workers
                .keys()
                .filter(|asset| !active.contains(*asset))
                .cloned()
                .collect();
            for asset in idle {
                if let Some(worker) = workers.remove(&asset) {
                    released.push(worker);
                }
            }
        }
        let count = released.len();
        drop(released);
        count
    }
    /// Returns `(cached frames, cached bytes)`.
    pub fn frame_stats(&self) -> (usize, usize) {
        let c = self.cache.lock();
        (c.len(), c.bytes())
    }
    /// Idle trim: release every cached frame except each pump's displayed one
    pub fn trim_idle_cache(&self) -> usize {
        let pumps: Vec<Arc<PreviewPump>> = self.preview_pumps.lock().values().cloned().collect();
        let keep: Vec<(AssetId, f64)> = pumps
            .iter()
            .filter_map(|p| p.last_playhead().map(|t| (p.asset.clone(), t)))
            .collect();
        let freed = self.cache.lock().trim_idle(&keep);
        crate::trim_allocator();
        freed
    }
    /// Exact frame with a lease the caller releases when done drawing or uploading.
    pub fn get_frame(&self, asset: &AssetId, source_time: f64) -> Result<FrameLease, MediaError> {
        self.frame_lease(asset, source_time)
    }
    /// Keyframe-first scrub seek. Ask again to pick up the warmed exact frame.
    pub fn scrub_frame(&self, asset: &AssetId, source_time: f64) -> Result<FrameLease, MediaError> {
        let entry = self.entry(asset)?;
        if entry.metadata.kind == MediaKind::Image {
            return self.image_lease(asset, &entry);
        }
        let target = self.video_target(&entry, source_time)?;
        if let Some(frame) = self.cache.lock().find(asset, target) {
            return Ok(self.lease_of(frame, target));
        }
        let worker = self.worker(asset, &entry)?;
        let lease = self.fetch(asset, &worker, target, SeekMode::Keyframe)?;
        if !lease.exact {
            self.warm_exact(asset.clone(), target, worker);
        }
        Ok(lease)
    }
    /// Frame for the preview, never blocking. Returns the cached covering frame
    pub fn preview_frame(
        &self,
        asset: &AssetId,
        source_time: f64,
    ) -> Result<Option<FrameLease>, MediaError> {
        let entry = self.entry(asset)?;
        if entry.metadata.kind == MediaKind::Image {
            return self.image_lease(asset, &entry).map(Some);
        }
        let target = self.video_target(&entry, source_time)?;
        let pump = self.preview_pump(asset, &entry)?;
        pump.request(target);
        let cached = self.cache.lock().find_or_at_or_before(asset, target);
        match cached.as_ref() {
            Some((f, exact))
                if !exact && target - (f.timestamp + f.duration) > PREVIEW_GAP_SEEK_SECS =>
            {
                pump.request_seek(target);
            }
            None if target > 0.0 => {
                pump.request_seek(target);
            }
            _ => {}
        }
        if cached.is_none()
            && let Some(message) = pump.decode_error()
        {
            return Err(MediaError::decode(target, message));
        }
        Ok(cached.map(|(f, _)| self.lease_of(f, target)))
    }
    fn video_target(&self, entry: &AssetEntry, time: f64) -> Result<f64, MediaError> {
        if !entry.metadata.has_video {
            return Err(MediaError::NoVideo {
                name: display_name(entry),
            });
        }
        Ok(clamp_time(time, entry.metadata.duration))
    }
    fn audio_entry(&self, asset: &AssetId) -> Result<Arc<AssetEntry>, MediaError> {
        let entry = self.entry(asset)?;
        if !entry.metadata.has_audio {
            return Err(MediaError::NoAudio {
                name: display_name(&entry),
            });
        }
        Ok(entry)
    }
    fn fetch(
        &self,
        asset: &AssetId,
        worker: &DecodeWorker,
        target: f64,
        mode: SeekMode,
    ) -> Result<FrameLease, MediaError> {
        if let Some(frame) = self.cache.lock().find(asset, target) {
            return Ok(self.lease_of(frame, target));
        }
        let cached = self.store(asset, worker.frame(target, mode)?)?;
        Ok(self.lease_of(cached, target))
    }
    fn preview_pump(
        &self,
        asset: &AssetId,
        entry: &AssetEntry,
    ) -> Result<Arc<PreviewPump>, MediaError> {
        let mut pumps = self.preview_pumps.lock();
        if let Some(pump) = pumps.get(asset) {
            return Ok(Arc::clone(pump));
        }
        let worker = self.worker(asset, entry)?;
        // Never decode further ahead than the cache can hold alongside the playhead.
        let look = self
            .options
            .look_ahead_frames
            .min(self.options.max_frame_entries.saturating_sub(1).max(1));
        let pump = PreviewPump::spawn(
            asset.clone(),
            worker,
            Arc::clone(&self.cache),
            entry.metadata.fps.unwrap_or(30.0),
            look,
        );
        pumps.insert(asset.clone(), Arc::clone(&pump));
        Ok(pump)
    }
    fn warm_exact(&self, asset: AssetId, target: f64, worker: Arc<DecodeWorker>) {
        if !self.warming.lock().insert(asset.clone()) {
            return;
        }
        let (cache, warming, scheduled) = (
            Arc::clone(&self.cache),
            Arc::clone(&self.warming),
            asset.clone(),
        );
        let spawned = thread::Builder::new().name("ezdit-warm-frame".to_owned()).spawn(move || {
            if let Ok(decoded) = worker.frame(target, SeekMode::Exact) && !try_insert(&mut cache.lock(), &asset, decoded) {
                tracing::debug!(asset = %asset.as_str(), "warmed frame too large for the cache");
            }
            warming.lock().remove(&asset);
        });
        if let Err(error) = spawned {
            self.warming.lock().remove(&scheduled);
            tracing::debug!(%error, "could not start the frame warming thread");
        }
    }
    fn image_lease(&self, asset: &AssetId, entry: &AssetEntry) -> Result<FrameLease, MediaError> {
        if let Some(frame) = self.cache.lock().find(asset, 0.0) {
            return Ok(self.lease_of(frame, 0.0));
        }
        let pixels = image_source::decode_rgba(&entry.path)?;
        let (w, h) = pixels.size();
        let frame = CachedFrame {
            asset_id: asset.clone(),
            timestamp: 0.0,
            duration: 0.0,
            width: w,
            height: h,
            still: true,
            pixels: Arc::new(pixels),
            color: crate::ColorInfo::default(),
        };
        let message = format!(
            "\"{}\" is too large to cache as a preview frame.",
            display_name(entry)
        );
        let cached = self.insert_frame(frame, message)?;
        Ok(self.lease_of(cached, 0.0))
    }
    fn insert_frame(
        &self,
        frame: CachedFrame,
        message: String,
    ) -> Result<Arc<CachedFrame>, MediaError> {
        let time = frame.timestamp;
        self.cache
            .lock()
            .insert(frame)
            .ok_or_else(|| MediaError::decode(time, message))
    }
    fn store(
        &self,
        asset: &AssetId,
        decoded: DecodedFrame,
    ) -> Result<Arc<CachedFrame>, MediaError> {
        self.insert_frame(
            CachedFrame::from_decoded(asset.clone(), decoded),
            "This frame is too large for the preview cache.".to_owned(),
        )
    }
    fn lease_of(&self, frame: Arc<CachedFrame>, requested: f64) -> FrameLease {
        let span = crate::frame_math::FrameSpan {
            timestamp: frame.timestamp,
            duration: frame.duration,
        };
        FrameLease {
            asset_id: frame.asset_id.clone(),
            timestamp: frame.timestamp,
            duration: frame.duration,
            exact: frame.still || frame_covers(span, requested),
            pixels: Arc::clone(&frame.pixels),
            color: frame.color,
        }
    }
    fn entry(&self, asset: &AssetId) -> Result<Arc<AssetEntry>, MediaError> {
        self.assets
            .read()
            .get(asset)
            .cloned()
            .ok_or(MediaError::NotFound)
    }
    fn worker(&self, asset: &AssetId, entry: &AssetEntry) -> Result<Arc<DecodeWorker>, MediaError> {
        let mut workers = self.workers.lock();
        if let Some(w) = workers.get(asset) {
            return Ok(Arc::clone(w));
        }
        let worker = Arc::new(DecodeWorker::spawn(
            entry.path.clone(),
            entry.metadata.duration,
            entry.metadata.fps.unwrap_or(30.0),
            entry.metadata.width,
            entry.metadata.height,
        )?);
        workers.insert(asset.clone(), Arc::clone(&worker));
        Ok(worker)
    }
    fn next_asset_id(&self, path: &Path) -> String {
        let counter = IMPORT_COUNTER.fetch_add(1, Ordering::Relaxed);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|v| v.as_millis())
            .unwrap_or(0);
        let name = path
            .file_stem()
            .map(|v| v.to_string_lossy().into_owned())
            .unwrap_or_else(|| "media".to_owned());
        let name: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        format!("asset-{name}-{stamp}-{counter}")
    }
}
fn display_name(entry: &AssetEntry) -> String {
    entry
        .path
        .file_name()
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_else(|| "This file".to_owned())
}
impl MediaProvider for MediaEngine {
    fn probe(&self, path: &Path) -> Result<Metadata, MediaError> {
        probe::probe_file(path)
    }
    fn frame_lease(&self, asset: &AssetId, source_time: f64) -> Result<FrameLease, MediaError> {
        let entry = self.entry(asset)?;
        if entry.metadata.kind == MediaKind::Image {
            return self.image_lease(asset, &entry);
        }
        let target = self.video_target(&entry, source_time)?;
        let worker = self.worker(asset, &entry)?;
        self.fetch(asset, &worker, target, SeekMode::Exact)
    }
    fn prefetch(&self, asset: &AssetId, from: f64, frames: usize) -> Result<(), MediaError> {
        let entry = self.entry(asset)?;
        if !entry.metadata.has_video || entry.metadata.kind == MediaKind::Image {
            return Ok(());
        }
        let worker = self.worker(asset, &entry)?;
        let decoded = worker.prefetch(from.max(0.0), frames)?;
        let mut cache = self.cache.lock();
        let mut skipped = 0_usize;
        for frame in decoded {
            if !try_insert(&mut cache, asset, frame) {
                skipped += 1;
            }
        }
        if skipped > 0 {
            tracing::debug!(asset = %asset.as_str(), skipped, "prefetched frames too large for the cache");
        }
        Ok(())
    }
    fn filmstrip(
        &self,
        asset: &AssetId,
        options: &FilmstripOptions,
    ) -> Result<Filmstrip, MediaError> {
        let entry = self.entry(asset)?;
        if entry.metadata.kind == MediaKind::Audio || !entry.metadata.has_video {
            return Err(MediaError::NoVideo {
                name: display_name(&entry),
            });
        }
        let width = options.width.max(16);
        let interval = if options.interval > 0.0 {
            options.interval
        } else {
            filmstrip_math::DEFAULT_FILMSTRIP_INTERVAL
        };
        filmstrip::build(
            &entry.path,
            &entry.metadata,
            width,
            options.height,
            interval,
            self.cache_dir.as_deref(),
            &entry.fingerprint,
        )
    }
    fn waveform(&self, asset: &AssetId, options: &WaveformOptions) -> Result<Waveform, MediaError> {
        let e = self.audio_entry(asset)?;
        audio_decode::waveform(&e.path, options, e.metadata.duration)
    }
    fn decode_audio(
        &self,
        asset: &AssetId,
        options: &AudioDecodeOptions,
    ) -> Result<AudioBuffer, MediaError> {
        let e = self.audio_entry(asset)?;
        audio_decode::decode_audio(&e.path, options, e.metadata.duration)
    }
}
impl Drop for MediaEngine {
    fn drop(&mut self) {
        for (_, pump) in self.preview_pumps.get_mut().drain() {
            pump.stop();
        }
    }
}
impl std::fmt::Debug for MediaEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaEngine")
            .field("options", &self.options)
            .field("cache_dir", &self.cache_dir)
            .field("assets", &self.assets.read().len())
            .finish()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::FramePixels;
    fn poll_until<T>(timeout: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(v) = f() {
                return Some(v);
            }
            assert!(
                Instant::now() < deadline,
                "poll timed out after {timeout:?}"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
    fn fixture_engine(
        bytes: usize,
        entries: usize,
        look_ahead: usize,
    ) -> (MediaEngine, AssetId, AssetMetadata) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/test-media/video.mp4");
        let options = MediaEngineOptions {
            max_frame_bytes: bytes,
            max_frame_entries: entries,
            look_ahead_frames: look_ahead,
        };
        let engine = MediaEngine::new(options);
        let (id, meta) = engine.import(&path).expect("fixture imports");
        (engine, id, meta)
    }
    fn preview_at(
        e: &MediaEngine,
        id: &AssetId,
        t: f64,
        pred: impl Fn(&crate::FrameLease) -> bool,
    ) -> Option<crate::FrameLease> {
        e.preview_frame(id, t).ok().flatten().filter(pred)
    }
    #[test]
    fn horizon_pump_preview_and_sequential_cases() {
        let first = raised_horizon(None, 1.0, 0.133);
        assert!((first - 1.133).abs() < 1e-9);
        let second = raised_horizon(Some(first), 1.02, 0.133);
        assert!(second > first && raised_horizon(Some(second), 0.0, 0.133) < second - 0.5);
        for (cursor, last, desired, expected) in [
            (Some(5.9), Some(5.0), 5.0, false),
            (Some(9.7), Some(5.0), 2.0, true),
            (Some(2.0), Some(2.0), 5.0, true),
            (Some(2.0), Some(2.0), 2.016, false),
            (None, None, 0.0, true),
        ] {
            assert_eq!(pump_should_reset(cursor, last, desired), expected);
        }
        let issued = Instant::now();
        for (ms, target, expected) in [
            (16, 5.0, false),
            (249, 5.9, false),
            (16, 9.0, true),
            (250, 5.0, true),
        ] {
            let at = issued + Duration::from_millis(ms);
            let allowed = gap_seek_allowed(Some((issued, 5.0)), at, target, 1.15);
            assert_eq!(allowed, expected);
        }
        assert!(gap_seek_allowed(None, issued, 5.0, 1.15));
        let (e, id, _) = fixture_engine(16 * 1024 * 1024, 6, 48);
        let mut t = 0.0_f64;
        while t <= 0.9 {
            let _ = e.preview_frame(&id, t);
            thread::sleep(Duration::from_millis(10));
            t += 0.05;
        }
        let d30 = Duration::from_secs(30);
        let paused = poll_until(d30, || preview_at(&e, &id, 0.9, |l| l.timestamp > 0.7))
            .expect("pause point");
        let landed = poll_until(d30, || {
            preview_at(&e, &id, 0.15, |l| l.exact && l.timestamp < 0.3)
        })
        .expect("seek-back frame");
        assert!(landed.timestamp < paused.timestamp - 0.5);
        let (e, id, meta) = fixture_engine(32 * 1024 * 1024, 32, 8);
        assert!(meta.duration > 0.9);
        let d10 = Duration::from_secs(10);
        let first = poll_until(d10, || {
            preview_at(&e, &id, 0.0, |l| l.exact && l.timestamp < 0.05)
        })
        .expect("first at t=0");
        assert_eq!(first.timestamp, 0.0);
        assert!(matches!(first.pixels.as_ref(), FramePixels::Nv12 { .. }));
        for step in 0..20 {
            let _ = e.preview_frame(&id, 0.1 + f64::from(step) * 0.02);
            thread::sleep(Duration::from_millis(2));
        }
        assert!(e.frame_stats().0 >= 2);
        let last = poll_until(d10, || {
            preview_at(&e, &id, meta.duration, |l| {
                l.timestamp > meta.duration - 0.25
            })
        })
        .expect("last at duration");
        assert!(last.timestamp < meta.duration);
        for t in [meta.duration, meta.duration + 5.0] {
            assert!(e.get_frame(&id, t).expect("clamps").timestamp > meta.duration - 0.25);
        }
        let path = std::env::temp_dir().join(format!("ezdit-garbage-{}.bin", std::process::id()));
        std::fs::write(&path, b"not media at all").expect("garbage fixture");
        let (e, _, meta) = fixture_engine(96 * 1024 * 1024, 120, 12);
        let id = AssetId::from("garbage-asset");
        e.register(id.clone(), &path, meta)
            .expect("register garbage");
        let surfaced = poll_until(d10, || match e.preview_frame(&id, 0.0) {
            Err(error) => Some(error.to_string()),
            Ok(Some(lease)) => panic!("garbage decoded {}", lease.timestamp),
            Ok(None) => None,
        })
        .expect("decode failure surfaced");
        let _ = std::fs::remove_file(&path);
        assert!(!surfaced.is_empty());
        let (e, id, meta) = fixture_engine(8 * 1024 * 1024, 2, 0);
        let mut last = 0.0_f64;
        for index in 0..60_u64 {
            let target = index as f64 / 60.0;
            if target >= meta.duration {
                break;
            }
            let lease = e
                .get_frame(&id, target)
                .unwrap_or_else(|err| panic!("frame at {target}: {err}"));
            assert!(lease.exact && lease.timestamp + 1e-9 >= last);
            last = lease.timestamp;
        }
        let entry = e.entry(&id).expect("entry");
        assert_eq!(e.worker(&id, &entry).expect("worker").seek_count(), 1);
    }
    #[test]
    fn decoder_workers_are_releasable_after_one_off_decodes() {
        let (engine, id, meta) = fixture_engine(8 * 1024 * 1024, 8, 0);
        assert!(meta.has_video);
        let _ = engine.get_frame(&id, 0.0).expect("first frame");
        assert!(engine.workers.lock().contains_key(&id));
        engine.release_worker(&id);
        assert!(!engine.workers.lock().contains_key(&id));
        let _ = engine.get_frame(&id, 0.1).expect("worker reopens lazily");
        assert!(engine.workers.lock().contains_key(&id));
        assert_eq!(engine.evict_idle_workers(), 1);
        assert!(!engine.workers.lock().contains_key(&id));
    }
}
