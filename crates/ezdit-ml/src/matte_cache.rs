//! Time-indexed 8-bit alpha cache for prepared webcam mattes. Preparation picks a sample
use crate::mask_smoother::{clamp01, mask_to_u8};
use crate::{Mask, MatteInputFrame, MatteProcessor, MlError};
use ezdit_core::ClipId;
use ezdit_scene::{MatteFrame, MatteSource};
use std::collections::HashMap;
use std::sync::Arc;
pub(crate) const DEFAULT_MATTE_FPS: f64 = 24.0;
pub(crate) const DEFAULT_MATTE_MAX_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const DEFAULT_MATTE_MASK_WIDTH: u32 = 256;
pub(crate) const MIN_MATTE_MASK_WIDTH: u32 = 64;
pub(crate) const MAX_MATTE_MASK_WIDTH: u32 = 512;
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MattePlan {
    pub(crate) fps: f64,
    pub(crate) count: usize,
    pub(crate) max_frames: usize,
}
impl MattePlan {}
pub(crate) fn plan_matte_samples(
    duration: f64,
    desired_fps: f64,
    bytes_per_frame: usize,
    max_bytes: usize,
) -> MattePlan {
    let seconds = if duration.is_finite() {
        duration.max(0.0)
    } else {
        0.0
    };
    let bytes = bytes_per_frame.max(1);
    let max_frames = (max_bytes.max(bytes) / bytes).max(1);
    if seconds <= 0.0 {
        return MattePlan {
            fps: 0.0,
            count: 0,
            max_frames,
        };
    }
    let count = ((seconds * desired_fps.clamp(0.5, 60.0)).floor() as usize).clamp(1, max_frames);
    MattePlan {
        fps: count as f64 / seconds,
        count,
        max_frames,
    }
}
pub(crate) fn matte_sample_index(
    source_time: f64,
    first_source_time: f64,
    fps: f64,
    count: usize,
) -> Option<usize> {
    if !fps.is_finite() || fps <= 0.0 || count == 0 {
        return None;
    }
    let index = ((source_time - first_source_time) * fps).round();
    if !index.is_finite() {
        return Some(0);
    }
    Some((index as isize).clamp(0, count as isize - 1) as usize)
}
/// Downsampled 8-bit alpha mask.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownsampledAlpha {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Row-major alpha bytes.
    pub alpha: Vec<u8>,
}
fn downsampled_dims(width: u32, height: u32, max_width: u32) -> (u32, u32) {
    let (source_width, source_height) = (width.max(1), height.max(1));
    let target_width = max_width.max(1).min(source_width);
    if target_width >= source_width {
        return (source_width, source_height);
    }
    let target_height = ((source_height as usize * target_width as usize
        + source_width as usize / 2)
        / source_width as usize)
        .max(1);
    (target_width, target_height as u32)
}
/// Downsamples float alpha to `max_width` and quantizes to `u8`.
pub fn downsample_alpha(
    alpha: &[f32],
    width: u32,
    height: u32,
    max_width: u32,
) -> DownsampledAlpha {
    let (source_width, source_height) = (width.max(1) as usize, height.max(1) as usize);
    if alpha.len() != source_width * source_height {
        return DownsampledAlpha {
            width: 0,
            height: 0,
            alpha: Vec::new(),
        };
    }
    let (target_width, target_height) = downsampled_dims(width, height, max_width);
    let (target_width, target_height) = (target_width as usize, target_height as usize);
    if target_width >= source_width {
        return DownsampledAlpha {
            width: source_width as u32,
            height: source_height as u32,
            alpha: mask_to_u8(alpha),
        };
    }
    let mut data = vec![0_u8; target_width * target_height];
    for ty in 0..target_height {
        let y0 = ty * source_height / target_height;
        let y1 = ((ty + 1) * source_height / target_height)
            .max(y0 + 1)
            .min(source_height);
        for tx in 0..target_width {
            let x0 = tx * source_width / target_width;
            let x1 = ((tx + 1) * source_width / target_width)
                .max(x0 + 1)
                .min(source_width);
            let mut sum = 0.0_f64;
            let mut count = 0_u32;
            for y in y0..y1 {
                for value in &alpha[y * source_width + x0..y * source_width + x1] {
                    sum += clamp01(f64::from(*value));
                    count += 1;
                }
            }
            let value = sum / f64::from(count);
            data[ty * target_width + tx] = (clamp01(value) * 255.0).round() as u8;
        }
    }
    DownsampledAlpha {
        width: target_width as u32,
        height: target_height as u32,
        alpha: data,
    }
}
/// Preparation phase reported to the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MattePhase {
    /// Frames are being segmented.
    Preparing,
    /// The cache is complete.
    Ready,
}
/// Progress for a webcam matte preparation job.
#[derive(Clone, Debug, PartialEq)]
pub struct MatteProgress {
    /// Clip being prepared.
    pub clip_id: ClipId,
    /// Current phase.
    pub phase: MattePhase,
    /// Frames finished so far.
    pub completed: usize,
    /// Frames planned for this clip.
    pub total: usize,
    /// Progress in `0..=1`.
    pub progress: f64,
    /// Optional human-readable detail.
    pub message: Option<String>,
}
/// Sampling and memory limits for [`prepare_matte_cache`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrepareMatteOptions {
    /// Desired samples per source second before the byte budget clamps it.
    pub fps: f64,
    /// Longest side of the stored alpha mask.
    pub max_mask_width: u32,
    /// Hard cap for this clip's alpha cache.
    pub max_bytes: usize,
}
impl Default for PrepareMatteOptions {
    fn default() -> Self {
        Self {
            fps: DEFAULT_MATTE_FPS,
            max_mask_width: DEFAULT_MATTE_MASK_WIDTH,
            max_bytes: DEFAULT_MATTE_MAX_BYTES,
        }
    }
}
impl PrepareMatteOptions {
    pub(crate) fn resolved_mask_width(&self) -> u32 {
        self.max_mask_width
            .clamp(MIN_MATTE_MASK_WIDTH, MAX_MATTE_MASK_WIDTH)
    }
}
fn matte_progress(
    clip_id: &ClipId,
    phase: MattePhase,
    completed: usize,
    total: usize,
) -> MatteProgress {
    let progress = if phase == MattePhase::Ready {
        1.0
    } else {
        completed as f64 / total.max(1) as f64
    };
    MatteProgress {
        clip_id: clip_id.clone(),
        phase,
        completed,
        total,
        progress,
        message: None,
    }
}
/// Decodes and segments a webcam clip into a time-indexed matte cache.
pub fn prepare_matte_cache<F, P>(
    clip_id: ClipId,
    source_in: f64,
    duration: f64,
    options: &PrepareMatteOptions,
    mut decode: F,
    processor: &mut dyn MatteProcessor,
    mut on_progress: P,
) -> Result<PreparedMatte, MlError>
where
    F: FnMut(f64) -> Result<MatteInputFrame, MlError>,
    P: FnMut(&MatteProgress),
{
    let seconds = if duration.is_finite() {
        duration.max(0.0)
    } else {
        0.0
    };
    let mask_width = options.resolved_mask_width();
    let desired_fps = if options.fps.is_finite() {
        options.fps
    } else {
        DEFAULT_MATTE_FPS
    };
    let mut first_frame = None;
    let bytes_per_frame = if seconds > 0.0 {
        let frame = decode(source_in)?;
        let (dw, dh) = downsampled_dims(frame.width, frame.height, mask_width);
        first_frame = Some(frame);
        dw as usize * dh as usize
    } else {
        mask_width as usize * mask_width as usize
    };
    let plan = plan_matte_samples(seconds, desired_fps, bytes_per_frame, options.max_bytes);
    let mut frames = Vec::with_capacity(plan.count);
    for index in 0..plan.count {
        let source_time = source_in + index as f64 / plan.fps;
        let input = match first_frame.take() {
            Some(frame) => frame,
            None => decode(source_time)?,
        };
        let mask = processor.process(&input, source_time)?;
        frames.push(mask_to_frame(&mask, mask_width));
        on_progress(&matte_progress(
            &clip_id,
            MattePhase::Preparing,
            index + 1,
            plan.count,
        ));
    }
    let cache = PreparedMatte::new(
        clip_id.clone(),
        plan.fps,
        source_in,
        frames,
        options.max_bytes,
    )
    .ok_or_else(|| MlError::Matte {
        message: "The webcam matte cache exceeded its memory budget; lower the mask resolution."
            .to_owned(),
    })?;
    on_progress(&matte_progress(
        &clip_id,
        MattePhase::Ready,
        cache.len(),
        plan.count,
    ));
    Ok(cache)
}
/// One clip's prepared, time-indexed matte.
#[derive(Clone, Debug)]
pub struct PreparedMatte {
    clip_id: ClipId,
    frames: Vec<MatteFrame>,
    fps: f64,
    first_source_time: f64,
    bytes: usize,
}
impl PreparedMatte {
    pub(crate) fn new(
        clip_id: ClipId,
        fps: f64,
        first_source_time: f64,
        frames: Vec<MatteFrame>,
        max_bytes: usize,
    ) -> Option<Self> {
        let bytes = frames.iter().map(|frame| frame.alpha.len()).sum::<usize>();
        (bytes <= max_bytes).then_some(Self {
            clip_id,
            frames,
            fps,
            first_source_time,
            bytes,
        })
    }
    /// The clip this cache belongs to.
    pub fn clip_id(&self) -> &ClipId {
        &self.clip_id
    }
    /// Stored mask width (zero when empty).
    pub fn width(&self) -> u32 {
        self.frames.first().map_or(0, |frame| frame.width)
    }
    /// Number of cached frames.
    pub fn len(&self) -> usize {
        self.frames.len()
    }
    /// `true` when nothing is cached.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
    /// Bytes of alpha held by this cache.
    pub fn byte_len(&self) -> usize {
        self.bytes
    }
    /// Nearest frame for a source time, or `None` when the cache is empty.
    pub fn frame_at(&self, source_time: f64) -> Option<&MatteFrame> {
        let index = matte_sample_index(
            source_time,
            self.first_source_time,
            self.fps,
            self.frames.len(),
        )?;
        self.frames.get(index)
    }
}
impl MatteSource for PreparedMatte {
    fn matte(&self, clip_id: &ClipId, source_time: f64) -> Option<&MatteFrame> {
        (clip_id == &self.clip_id)
            .then(|| self.frame_at(source_time))
            .flatten()
    }
}
/// Shared map of prepared mattes, usable as the compositor's [`MatteSource`].
#[derive(Clone, Debug, Default)]
pub struct ProjectMattes {
    caches: Arc<HashMap<ClipId, Arc<PreparedMatte>>>,
}
impl ProjectMattes {
    /// Builds a source from per-clip caches, dropping any that would exceed `max_bytes` in total.
    pub fn new(caches: Vec<PreparedMatte>, max_bytes: usize) -> Self {
        let mut map = HashMap::new();
        let mut total = 0_usize;
        for cache in caches {
            if total.saturating_add(cache.byte_len()) > max_bytes {
                tracing::warn!(
                    clip = %cache.clip_id(),
                    bytes = cache.byte_len(),
                    max_bytes,
                    "webcam matte cache skipped because it would exceed the project budget"
                );
                continue;
            }
            total += cache.byte_len();
            map.insert(cache.clip_id.clone(), Arc::new(cache));
        }
        Self {
            caches: Arc::new(map),
        }
    }
    /// Builds a source sharing already-prepared caches (no alpha copies).
    pub fn from_shared(caches: Arc<HashMap<ClipId, Arc<PreparedMatte>>>) -> Self {
        Self { caches }
    }
    /// Returns the cache for a clip.
    pub fn get(&self, clip_id: &ClipId) -> Option<&PreparedMatte> {
        self.caches.get(clip_id).map(|cache| cache.as_ref())
    }
    /// Number of prepared clips.
    pub fn len(&self) -> usize {
        self.caches.len()
    }
    /// `true` when no clip has a prepared matte.
    pub fn is_empty(&self) -> bool {
        self.caches.is_empty()
    }
    /// Total alpha bytes across all caches.
    pub fn byte_len(&self) -> usize {
        self.caches
            .values()
            .map(|cache| cache.byte_len())
            .sum::<usize>()
    }
    /// Drops every cache. Existing clones keep their own immutable snapshot.
    pub fn dispose(&mut self) {
        self.caches = Arc::new(HashMap::new());
    }
}
impl MatteSource for ProjectMattes {
    fn matte(&self, clip_id: &ClipId, source_time: f64) -> Option<&MatteFrame> {
        self.caches.get(clip_id)?.frame_at(source_time)
    }
}
pub(crate) fn mask_to_frame(mask: &Mask, max_width: u32) -> MatteFrame {
    let down = downsample_alpha(&mask.alpha, mask.width, mask.height, max_width);
    MatteFrame {
        width: down.width,
        height: down.height,
        alpha: down.alpha,
    }
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    fn frame(width: u32, height: u32, value: u8) -> MatteFrame {
        MatteFrame {
            width,
            height,
            alpha: vec![value; width as usize * height as usize],
        }
    }
    struct StubProcessor;
    impl MatteProcessor for StubProcessor {
        fn process(&mut self, frame: &MatteInputFrame, time: f64) -> Result<Mask, MlError> {
            Ok(Mask {
                width: frame.width,
                height: frame.height,
                alpha: vec![1.0; frame.width as usize * frame.height as usize],
                timestamp: time,
            })
        }
        fn dispose(&mut self) {}
    }
    #[test]
    fn plan_downsample_and_prepared_cases() {
        let bytes = 256 * 256;
        let plan = plan_matte_samples(600.0, 24.0, bytes, DEFAULT_MATTE_MAX_BYTES);
        assert_eq!((plan.max_frames, plan.count), (1024, 1024));
        assert!(
            (plan.fps - 1024.0 / 600.0).abs() < 1e-9
                && plan.count * bytes <= DEFAULT_MATTE_MAX_BYTES
        );
        assert_eq!(
            plan_matte_samples(2.0, 24.0, bytes, DEFAULT_MATTE_MAX_BYTES).count,
            48
        );
        assert_eq!(plan_matte_samples(f64::NAN, 24.0, 1024, 4096).count, 0);
        for duration in [0.1_f64, 9.5, 3600.0] {
            assert!(
                plan_matte_samples(duration, 30.0, 128 * 72, 64 * 1024).count * (128 * 72)
                    <= 64 * 1024
            );
        }
        for (time, expected) in [(0.0, Some(0)), (100.0, Some(9)), (0.5, Some(9))] {
            assert_eq!(matte_sample_index(time, 0.0, 24.0, 10), expected);
        }
        assert_eq!(matte_sample_index(0.0, 0.0, 0.0, 10), None);
        let down = downsample_alpha(&[1.0_f32; 16], 4, 4, 2);
        assert_eq!(
            (down.width, down.height, down.alpha.as_slice()),
            (2, 2, &[255; 4][..])
        );
        let down = downsample_alpha(&[0.0, 1.0, 0.5, 0.25], 2, 2, 256);
        assert_eq!(down.alpha.as_slice(), &[0, 255, 128, 64][..]);
        assert!(downsample_alpha(&[0.0, 1.0], 2, 2, 1).alpha.is_empty());
        assert_eq!(downsampled_dims(1920, 1080, 256), (256, 144));
        let mask = Mask {
            width: 4,
            height: 2,
            alpha: vec![1.0; 8],
            timestamp: 0.0,
        };
        let converted = mask_to_frame(&mask, 2);
        assert_eq!((converted.width, converted.height), (2, 1));
        let clip_id = ClipId::from("clip-webcam");
        let cache = PreparedMatte::new(
            clip_id.clone(),
            10.0,
            2.0,
            vec![frame(2, 2, 10), frame(2, 2, 20)],
            1024,
        )
        .unwrap();
        assert_eq!(cache.frame_at(2.06).unwrap().alpha, vec![20; 4]);
        assert!(
            cache.matte(&clip_id, 2.0).is_some()
                && cache.matte(&ClipId::from("other"), 2.0).is_none()
        );
        assert!(
            PreparedMatte::new(ClipId::from("clip"), 24.0, 0.0, vec![frame(8, 8, 1)], 32).is_none()
        );
        let mut source = ProjectMattes::new(vec![cache], 1024);
        assert!(source.len() == 1 && source.get(&clip_id).is_some());
        source.dispose();
        assert!(source.is_empty());
        let stub = || MatteInputFrame {
            width: 64,
            height: 64,
            rgba: vec![255; 64 * 64 * 4],
        };
        let options = PrepareMatteOptions {
            fps: 2.0,
            max_mask_width: 64,
            max_bytes: DEFAULT_MATTE_MAX_BYTES,
        };
        let (mut decoded, mut progress) = (Vec::new(), Vec::new());
        let cache = prepare_matte_cache(
            ClipId::from("clip"),
            1.0,
            2.0,
            &options,
            |t| {
                decoded.push(t);
                Ok(stub())
            },
            &mut StubProcessor,
            |u| progress.push(u.clone()),
        )
        .unwrap();
        assert_eq!(decoded, vec![1.0, 1.5, 2.0, 2.5]);
        assert_eq!((cache.len(), cache.width(), progress.len()), (4, 64, 5));
        assert_eq!(
            (
                progress.last().unwrap().phase,
                progress.last().unwrap().progress
            ),
            (MattePhase::Ready, 1.0)
        );
        let bpf = 64 * 64;
        let options = PrepareMatteOptions {
            fps: 24.0,
            max_mask_width: 64,
            max_bytes: bpf * 2,
        };
        let cache = prepare_matte_cache(
            ClipId::from("clip"),
            0.0,
            10.0,
            &options,
            |_| Ok(stub()),
            &mut StubProcessor,
            |_| {},
        )
        .unwrap();
        assert!(cache.len() <= 2);
    }
}
