use ezdit_media::{
    AudioBuffer, AudioDecodeOptions, FramePixels, MediaEngine, MediaEngineOptions, MediaProvider,
};
use ezdit_model::{AssetId, MediaKind};
use rune::NativeSurface;
use rune::native_surface::{ByteFrame, ColorInfo, Format};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};
use std::{path::PathBuf, sync::Arc};
pub(crate) const PREVIEW_SECONDS: f64 = 3.0;
pub(crate) const PREVIEW_FPS: f64 = 12.0;
pub(crate) const STILL_TIME: f64 = 1.0;
const THUMB_MAX_WIDTH: u32 = 240;
const THUMB_MAX_HEIGHT: u32 = 136;
const MAX_RESULTS_PER_TICK: usize = 32;
const MAX_PENDING_STILLS: usize = 8;
const MAX_SLOTS: usize = 32;
const AUDIO_GAIN: f32 = 0.5;
const THUMB_FRAME_BYTES: usize = 24 * 1024 * 1024;
const THUMB_FRAME_ENTRIES: usize = 12;
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PreviewTarget {
    pub(crate) id: AssetId,
    pub(crate) kind: MediaKind,
    pub(crate) path: Option<PathBuf>,
}
#[derive(Clone)]
struct ThumbFrame {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}
#[derive(Default)]
struct Slot {
    surface: NativeSurface,
    still: Option<Arc<ThumbFrame>>,
    requested: bool,
    ready: bool,
    failed: bool,
    in_flight: bool,
}
struct Anim {
    id: AssetId,
    path: PathBuf,
    token: u64,
    index: u64,
    next_at: f64,
}
enum Job {
    Still {
        id: AssetId,
        path: PathBuf,
        time: f64,
    },
    Frame {
        id: AssetId,
        path: PathBuf,
        time: f64,
        token: u64,
    },
}
struct FrameResult {
    id: AssetId,
    token: Option<u64>,
    frame: Option<Arc<ThumbFrame>>,
}
pub(crate) struct ThumbnailCache {
    slots: HashMap<AssetId, Slot>,
    jobs: Option<Sender<Job>>,
    results: Option<Receiver<FrameResult>>,
    engine: Option<Arc<MediaEngine>>,
    anim: Option<Anim>,
    anim_token: u64,
    audio_token: Arc<AtomicU64>,
    audio_for: Option<AssetId>,
    target: Option<AssetId>,
    clock: f64,
    next_frame_id: u64,
    sync_fp: Option<u64>,
    slot_order: Vec<AssetId>,
}
impl Default for ThumbnailCache {
    fn default() -> Self {
        Self {
            slots: HashMap::new(),
            jobs: None,
            results: None,
            engine: None,
            anim: None,
            anim_token: 0,
            audio_token: Arc::new(AtomicU64::new(0)),
            audio_for: None,
            target: None,
            clock: 0.0,
            next_frame_id: 1,
            sync_fp: None,
            slot_order: Vec::new(),
        }
    }
}
impl std::fmt::Debug for ThumbnailCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ThumbnailCache")
            .field("slots", &self.slots.len())
            .field("animating", &self.anim.is_some())
            .finish()
    }
}
impl ThumbnailCache {
    pub(crate) fn surface(&self, id: &AssetId) -> Option<&NativeSurface> {
        self.slots
            .get(id)
            .filter(|slot| slot.ready)
            .map(|slot| &slot.surface)
    }
    pub(crate) fn sync(
        &mut self,
        assets: &[super::library::BinAsset],
        filter: super::library::Filter,
    ) {
        let fingerprint = sync_fingerprint(assets, filter);
        let pending_count = |slots: &HashMap<AssetId, Slot>| {
            slots
                .values()
                .filter(|s| s.requested && !s.ready && !s.failed)
                .count()
        };
        if self.sync_fp == Some(fingerprint)
            && (pending_count(&self.slots) >= MAX_PENDING_STILLS
                || self.all_requested(assets, filter))
        {
            return;
        }
        self.sync_fp = Some(fingerprint);
        let live: HashSet<AssetId> = assets
            .iter()
            .filter(|asset| filter.matches(asset) && asset.kind != MediaKind::Audio)
            .map(|asset| asset.id.clone())
            .collect();
        self.slots.retain(|id, _| live.contains(id));
        self.slot_order.retain(|id| live.contains(id));
        let mut pending = pending_count(&self.slots);
        for asset in assets.iter().filter(|asset| filter.matches(asset)) {
            if asset.kind == MediaKind::Audio || asset.missing {
                continue;
            }
            let Some(path) = asset.path.clone().filter(|path| path.is_absolute()) else {
                continue;
            };
            // Check the pending cap *before* inserting a slot: a slot created
            // here but skipped via `continue` would never enter `slot_order`
            // and so could never be evicted by `evict_overflow` (LRU leak).
            if pending >= MAX_PENDING_STILLS {
                continue;
            }
            if self
                .slots
                .get(&asset.id)
                .is_some_and(|slot| slot.requested || slot.failed)
            {
                continue;
            }
            let is_new = !self.slots.contains_key(&asset.id);
            let id = asset.id.clone();
            if is_new {
                self.slot_order.push(id.clone());
            }
            let slot = self.slots.entry(asset.id.clone()).or_default();
            slot.requested = true;
            pending += 1;
            let time = if asset.kind == MediaKind::Video {
                STILL_TIME
            } else {
                0.0
            };
            if !self.queue(Job::Still {
                id: id.clone(),
                path,
                time,
            }) && let Some(slot) = self.slots.get_mut(&id)
            {
                slot.failed = true;
            }
        }
        self.evict_overflow();
    }
    fn all_requested(
        &self,
        assets: &[super::library::BinAsset],
        filter: super::library::Filter,
    ) -> bool {
        assets
            .iter()
            .filter(|asset| filter.matches(asset))
            .all(|asset| {
                asset.kind == MediaKind::Audio
                    || asset.missing
                    || !asset.path.as_ref().is_some_and(|path| path.is_absolute())
                    || self.slots.get(&asset.id).is_some_and(|slot| slot.requested)
            })
    }
    fn evict_overflow(&mut self) {
        while self.slots.len() > MAX_SLOTS {
            let Some(victim) = self.slot_order.first().cloned() else {
                break;
            };
            self.slot_order.remove(0);
            if self.target.as_ref() == Some(&victim) {
                self.slot_order.push(victim);
                break;
            }
            // A victim already gone from `slots` (stale order entry) just
            // drops out of the order; keep evicting real slots behind it.
            self.slots.remove(&victim);
        }
    }
    pub(crate) fn tick(&mut self, clock: f64, target: Option<PreviewTarget>) -> bool {
        self.clock = clock;
        let mut changed = self.drain();
        changed |= self.switch_target(target);
        changed |= self.advance(clock);
        changed
    }
    pub(crate) fn stop(&mut self) -> bool {
        let changed = self.switch_target(None);
        // Hover preview ended: thumbnail/anim decoders are idle now.
        if self.anim.is_none()
            && !self
                .slots
                .values()
                .any(|slot| slot.requested && !slot.ready && !slot.failed)
            && let Some(engine) = &self.engine
        {
            engine.evict_idle_workers();
        }
        changed
    }
    fn drain(&mut self) -> bool {
        let mut changed = false;
        let mut completed_still = false;
        for _ in 0..MAX_RESULTS_PER_TICK {
            let Some(results) = &self.results else {
                break;
            };
            let Ok(result) = results.try_recv() else {
                break;
            };
            let animating = self.anim.as_ref().is_some_and(|anim| anim.id == result.id);
            let anim_current = match result.token {
                None => false,
                Some(token) => self
                    .anim
                    .as_ref()
                    .is_some_and(|anim| anim.token == token && anim.id == result.id),
            };
            let Some(slot) = self.slots.get_mut(&result.id) else {
                continue;
            };
            let Some(frame) = result.frame else {
                if result.token.is_none() {
                    slot.failed = true;
                    completed_still = true;
                } else if anim_current {
                    slot.in_flight = false;
                    slot.failed = true;
                }
                continue;
            };
            match result.token {
                None => {
                    completed_still = true;
                    slot.still = Some(Arc::clone(&frame));
                    slot.ready = true;
                    if !animating {
                        let frame_id = self.next_frame_id;
                        self.next_frame_id = self.next_frame_id.wrapping_add(1);
                        changed |= push_owned(frame_id, slot, Arc::clone(&frame));
                    }
                }
                Some(_) => {
                    if !anim_current {
                        continue;
                    }
                    slot.in_flight = false;
                    let frame_id = self.next_frame_id;
                    self.next_frame_id = self.next_frame_id.wrapping_add(1);
                    // Owned frame: `push_owned` reuses its pixel buffer when
                    // this Arc is the only reference, avoiding a clone.
                    changed |= push_owned(frame_id, slot, frame);
                }
            }
        }
        // Thumbnail-only FFmpeg decoders are otherwise retained per asset for
        // the life of the engine. Once the still queue has drained (and no
        // hover animation is using a worker), release every idle worker;
        // timeline preview pumps are excluded by the engine and any later
        // frame request reopens a decoder lazily.
        if completed_still
            && self.anim.is_none()
            && !self
                .slots
                .values()
                .any(|slot| slot.requested && !slot.ready && !slot.failed)
            && let Some(engine) = &self.engine
        {
            engine.evict_idle_workers();
        }
        changed
    }
    fn switch_target(&mut self, target: Option<PreviewTarget>) -> bool {
        let desired = target.filter(|target| {
            target.path.as_ref().is_some_and(|path| path.is_absolute())
                && matches!(target.kind, MediaKind::Video | MediaKind::Audio)
        });
        if self.target.as_ref() == desired.as_ref().map(|target| &target.id) {
            return false;
        }
        let mut changed = self.stop_current();
        self.target = None;
        let Some(target) = desired else {
            return changed;
        };
        self.target = Some(target.id.clone());
        match target.kind {
            MediaKind::Video => {
                let Some(path) = target.path else {
                    return changed;
                };
                self.anim_token = self.anim_token.wrapping_add(1);
                self.anim = Some(Anim {
                    id: target.id,
                    path,
                    token: self.anim_token,
                    index: 0,
                    next_at: self.clock,
                });
                changed = true;
            }
            MediaKind::Audio => {
                if let Some(path) = target.path {
                    self.start_audio(&target.id, path);
                }
            }
            MediaKind::Image => {}
        }
        changed
    }
    fn stop_current(&mut self) -> bool {
        let mut changed = false;
        if self.anim.take().is_some() {
            self.anim_token = self.anim_token.wrapping_add(1);
            if let Some(id) = self.target.clone()
                && let Some(still) = self.slots.get(&id).and_then(|slot| slot.still.clone())
                && let Some(slot) = self.slots.get_mut(&id)
            {
                let frame_id = self.next_frame_id;
                self.next_frame_id = self.next_frame_id.wrapping_add(1);
                push_owned(frame_id, slot, still);
            }
            changed = true;
        }
        if self.audio_for.take().is_some() {
            self.audio_token.fetch_add(1, Ordering::SeqCst);
        }
        changed
    }
    fn advance(&mut self, clock: f64) -> bool {
        let (id, path, token, time) = {
            let Some(anim) = self.anim.as_mut() else {
                return false;
            };
            if clock < anim.next_at {
                return false;
            }
            let Some(slot) = self.slots.get_mut(&anim.id) else {
                return false;
            };
            if slot.in_flight || slot.failed {
                return false;
            }
            slot.in_flight = true;
            let time = (anim.index as f64 / PREVIEW_FPS) % PREVIEW_SECONDS;
            anim.index = anim.index.wrapping_add(1);
            anim.next_at = clock + 1.0 / PREVIEW_FPS;
            (anim.id.clone(), anim.path.clone(), anim.token, time)
        };
        if !self.queue(Job::Frame {
            id,
            path,
            time,
            token,
        }) && let Some(anim) = self.anim.as_ref()
            && let Some(slot) = self.slots.get_mut(&anim.id)
        {
            slot.in_flight = false;
        }
        true
    }
    fn start_audio(&mut self, id: &AssetId, path: PathBuf) {
        let token = self.audio_token.fetch_add(1, Ordering::SeqCst) + 1;
        let current = Arc::clone(&self.audio_token);
        let engine = self.engine();
        let id = id.clone();
        self.audio_for = Some(id.clone());
        let spawned = thread::Builder::new()
            .name("ezdit-media-preview-audio".to_owned())
            .spawn(move || play_snippet(&engine, &id, &path, token, current));
        if let Err(error) = spawned {
            tracing::debug!(error = %error, "could not start the audio preview thread");
        }
    }
    pub(crate) fn set_engine(&mut self, engine: Arc<MediaEngine>) {
        self.engine = Some(engine);
    }
    fn engine(&mut self) -> Arc<MediaEngine> {
        self.engine
            .get_or_insert_with(|| {
                Arc::new(MediaEngine::new(MediaEngineOptions {
                    max_frame_bytes: THUMB_FRAME_BYTES,
                    max_frame_entries: THUMB_FRAME_ENTRIES,
                    look_ahead_frames: 0,
                }))
            })
            .clone()
    }
    fn queue(&mut self, job: Job) -> bool {
        if self.jobs.is_none() {
            self.start_worker();
        }
        let Some(jobs) = &self.jobs else {
            return false;
        };
        if jobs.send(job).is_ok() {
            return true;
        }
        self.jobs = None;
        self.results = None;
        false
    }
    fn start_worker(&mut self) {
        let (job_tx, job_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();
        let engine = self.engine();
        let spawned = thread::Builder::new()
            .name("ezdit-media-thumbnails".to_owned())
            .spawn(move || work(job_rx, result_tx, engine));
        match spawned {
            Ok(_) => {
                self.jobs = Some(job_tx);
                self.results = Some(result_rx);
            }
            Err(error) => tracing::debug!(error = %error, "could not start the thumbnail worker"),
        }
    }
}
fn sync_fingerprint(assets: &[super::library::BinAsset], filter: super::library::Filter) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = 0u64;
    let mut mix = |value: u64| {
        hash ^= value.wrapping_add(0x9e37_79b9_7f4a_7c15);
        hash = hash.rotate_left(27).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    };
    mix(filter.key().len() as u64);
    for asset in assets.iter().filter(|asset| filter.matches(asset)) {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        asset.id.hash(&mut hasher);
        std::mem::discriminant(&asset.kind).hash(&mut hasher);
        asset.missing.hash(&mut hasher);
        asset.path.hash(&mut hasher);
        mix(hasher.finish());
    }
    hash
}
/// Pushes an owned frame, reusing its pixel buffer without cloning when the
/// `Arc` is uniquely held (the hover-animation path). When the frame is also
/// retained as a slot still the buffer must be copied for the surface, which
/// is unavoidable because `ByteFrame` owns its planes.
fn push_owned(frame_id: u64, slot: &mut Slot, frame: Arc<ThumbFrame>) -> bool {
    let (width, height) = (frame.width, frame.height);
    let bgra = match Arc::try_unwrap(frame) {
        Ok(inner) => inner.bgra,
        Err(shared) => shared.bgra.clone(),
    };
    let bytes = ByteFrame {
        width,
        height,
        format: Format::Bgra,
        color: ColorInfo::default(),
        planes: [bgra, Vec::new()],
    };
    if let Err(error) = slot.surface.push_bytes(bytes, frame_id) {
        tracing::debug!(error = %error, "a media thumbnail frame was rejected");
        return false;
    }
    true
}
fn work(jobs: Receiver<Job>, results: Sender<FrameResult>, engine: Arc<MediaEngine>) {
    let mut registered: HashSet<AssetId> = HashSet::new();
    while let Ok(job) = jobs.recv() {
        let (id, path, time, token) = match job {
            Job::Still { id, path, time } => (id, path, time, None),
            Job::Frame {
                id,
                path,
                time,
                token,
            } => (id, path, time, Some(token)),
        };
        let frame = decode(&engine, &mut registered, &id, &path, time).map(Arc::new);
        let _ = results.send(FrameResult { id, token, frame });
    }
}
fn decode(
    engine: &MediaEngine,
    registered: &mut HashSet<AssetId>,
    id: &AssetId,
    path: &PathBuf,
    time: f64,
) -> Option<ThumbFrame> {
    if !registered.contains(id) {
        let probe = engine.probe(path).inspect_err(|error| {
            tracing::debug!(asset = %id.as_str(), error = %error, "a media thumbnail could not be probed");
        });
        let Ok(metadata) = probe else { return None };
        if let Err(error) = engine.register(id.clone(), path, metadata) {
            tracing::debug!(asset = %id.as_str(), error = %error, "a media thumbnail could not be registered");
            return None;
        }
        registered.insert(id.clone());
    }
    let frame = engine.get_frame(id, time).inspect_err(|error| {
        tracing::debug!(asset = %id.as_str(), error = %error, "a media thumbnail frame could not be decoded");
    });
    let Ok(lease) = frame else { return None };
    let pixels = lease.pixels.to_rgba8(&lease.color);
    let FramePixels::Rgba8 {
        width,
        height,
        pixels,
    } = pixels
    else {
        return None;
    };
    let (width, height, bgra) = shrink(&pixels, width, height);
    Some(ThumbFrame {
        width,
        height,
        bgra,
    })
}
fn shrink(rgba: &[u8], width: u32, height: u32) -> (u32, u32, Vec<u8>) {
    if width == 0 || height == 0 || rgba.len() < (width as usize * height as usize * 4) {
        return (0, 0, Vec::new());
    }
    let scale = (f64::from(THUMB_MAX_WIDTH) / f64::from(width))
        .min(f64::from(THUMB_MAX_HEIGHT) / f64::from(height))
        .min(1.0);
    let out_width = ((f64::from(width) * scale).round() as u32).max(1);
    let out_height = ((f64::from(height) * scale).round() as u32).max(1);
    let mut out = Vec::with_capacity(out_width as usize * out_height as usize * 4);
    for row in 0..out_height {
        let source_row = (u64::from(row) * u64::from(height) / u64::from(out_height)) as u32;
        for column in 0..out_width {
            let source_column =
                (u64::from(column) * u64::from(width) / u64::from(out_width)) as u32;
            let at = ((source_row * width + source_column) * 4) as usize;
            let source = &rgba[at..at + 4];
            out.extend_from_slice(&[source[2], source[1], source[0], source[3]]);
        }
    }
    (out_width, out_height, out)
}
fn play_snippet(
    engine: &MediaEngine,
    id: &AssetId,
    path: &PathBuf,
    token: u64,
    current: Arc<AtomicU64>,
) {
    if current.load(Ordering::SeqCst) != token {
        return;
    }
    let probe = engine.probe(path).inspect_err(|error| {
        tracing::debug!(asset = %id.as_str(), error = %error, "an audio preview could not be probed");
    });
    let Ok(metadata) = probe else { return };
    if engine.register(id.clone(), path, metadata).is_err() {
        return;
    }
    let decode = engine.decode_audio(
        id,
        &AudioDecodeOptions {
            start: Some(0.0),
            end: Some(PREVIEW_SECONDS),
        },
    );
    let decoded = decode.inspect_err(|error| {
        tracing::debug!(asset = %id.as_str(), error = %error, "an audio preview could not be decoded");
    });
    let Ok(buffer) = decoded else { return };
    if current.load(Ordering::SeqCst) != token || buffer.samples.is_empty() {
        return;
    }
    let Ok((device, supported)) = ezdit_audio::device::default_output() else {
        tracing::debug!("no audio output device; skipping the media hover preview");
        return;
    };
    let device_format = supported.sample_rate();
    let device_channels = supported.channels();
    let samples = resample(&buffer, device_format, device_channels);
    if samples.is_empty() {
        return;
    }
    let samples = Arc::new(samples);
    let mut position = 0_usize;
    let stop = Arc::clone(&current);
    let stream_token = token;
    let stream = ezdit_audio::device::open_stream(&device, supported, move |out: &mut [f32]| {
        if stop.load(Ordering::Relaxed) != stream_token {
            out.fill(0.0);
            return;
        }
        for sample in out.iter_mut() {
            *sample = samples.get(position).copied().unwrap_or(0.0);
            position += 1;
        }
    });
    let Ok(stream) = stream else {
        tracing::debug!("could not open the audio output stream for a media preview");
        return;
    };
    let deadline = Instant::now() + Duration::from_secs_f64(PREVIEW_SECONDS + 0.25);
    while Instant::now() < deadline && current.load(Ordering::SeqCst) == token {
        thread::sleep(Duration::from_millis(10));
    }
    drop(stream);
}
fn resample(buffer: &AudioBuffer, rate: u32, channels: u16) -> Vec<f32> {
    let in_channels = usize::from(buffer.channels.max(1));
    let out_channels = usize::from(channels.max(1));
    if buffer.sample_rate == 0 || buffer.samples.is_empty() {
        return Vec::new();
    }
    let in_frames = buffer.samples.len() / in_channels;
    let ratio = f64::from(buffer.sample_rate) / f64::from(rate.max(1));
    let out_frames = ((in_frames as f64) / ratio).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_frames * out_channels);
    for frame in 0..out_frames {
        let source = ((frame as f64) * ratio) as usize;
        let source = source.min(in_frames.saturating_sub(1));
        for channel in 0..out_channels {
            let at = if channel < in_channels {
                source * in_channels + channel
            } else {
                source * in_channels
            };
            let sample = buffer.samples.get(at).copied().unwrap_or(0.0);
            out.push((sample * AUDIO_GAIN).clamp(-1.0, 1.0));
        }
    }
    out
}
