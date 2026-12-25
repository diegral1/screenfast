//! Pure mask math and temporal smoothing for the webcam matte (port of `maskMath.ts`).
use crate::MatteSmoothingOptions;
pub(crate) const DEFAULT_MASK_SMOOTHING: MatteSmoothingOptions = MatteSmoothingOptions {
    smoothing: 0.35,
    feather: 2.0,
    threshold: 0.0,
    softness: 0.08,
};
/// A float person-confidence mask.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskFrame {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Row-major alpha values in `0..1`.
    pub alpha: Vec<f32>,
}
impl MaskFrame {
    /// Creates an empty mask.
    pub fn empty() -> Self {
        Self {
            width: 0,
            height: 0,
            alpha: Vec::new(),
        }
    }
    /// Creates a mask from raw parts, returning an empty mask when the length does not match.
    pub fn new(width: u32, height: u32, alpha: Vec<f32>) -> Self {
        if width == 0 || height == 0 || alpha.len() != width as usize * height as usize {
            return Self::empty();
        }
        Self {
            width,
            height,
            alpha,
        }
    }
}
pub(crate) fn clamp01(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}
fn clamp01f(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}
pub(crate) fn smoothstep(edge0: f64, edge1: f64, value: f64) -> f64 {
    if edge1 <= edge0 {
        return if value < edge0 { 0.0 } else { 1.0 };
    }
    let t = clamp01((value - edge0) / (edge1 - edge0));
    t * t * (3.0 - 2.0 * t)
}
fn blur_axis(
    src: &[f32],
    dst: &mut [f32],
    width: usize,
    height: usize,
    radius: usize,
    horizontal: bool,
) {
    let lines = if horizontal { height } else { width };
    let length = if horizontal { width } else { height };
    let stride = if horizontal { 1 } else { width };
    let window = (radius * 2 + 1) as f32;
    let last = length.saturating_sub(1) as isize;
    let radius = radius as isize;
    for line in 0..lines {
        let base = if horizontal { line * width } else { line };
        let at = |idx: isize| base + idx.clamp(0, last) as usize * stride;
        let mut sum = 0.0_f32;
        for offset in -radius..=radius {
            sum += src[at(offset)];
        }
        for index in 0..length {
            dst[base + index * stride] = sum / window;
            let index = index as isize;
            sum += src[at(index + radius + 1)] - src[at(index - radius)];
        }
    }
}
fn blur_radius(radius: f64) -> usize {
    radius.round().clamp(0.0, 12.0) as usize
}
pub(crate) fn feather_mask_into(
    src: &[f32],
    width: usize,
    height: usize,
    radius: f64,
    tmp: &mut [f32],
    out: &mut [f32],
) -> bool {
    let size = width.saturating_mul(height);
    if size == 0 {
        return true;
    }
    if src.len() != size || tmp.len() != size || out.len() != size {
        return false;
    }
    let radius = blur_radius(radius);
    if radius == 0 || width < 2 || height < 2 {
        out.copy_from_slice(src);
        return true;
    }
    blur_axis(src, tmp, width, height, radius, true);
    blur_axis(tmp, out, width, height, radius, false);
    blur_axis(out, tmp, width, height, radius, true);
    blur_axis(tmp, out, width, height, radius, false);
    true
}
pub(crate) fn threshold_mask_into(alpha: &[f32], threshold: f64, softness: f64, out: &mut [f32]) {
    let cut = clamp01(threshold);
    if cut == 0.0 {
        let length = alpha.len().min(out.len());
        out[..length].copy_from_slice(&alpha[..length]);
        return;
    }
    let half = softness.max(0.001) / 2.0;
    for (slot, value) in out.iter_mut().zip(alpha) {
        *slot = smoothstep(cut - half, cut + half, f64::from(*value)) as f32;
    }
}
pub(crate) fn mask_to_u8(alpha: &[f32]) -> Vec<u8> {
    alpha
        .iter()
        .map(|v| (clamp01(f64::from(*v)) * 255.0).round() as u8)
        .collect()
}
fn finite_or(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}
/// returned mask while the next frame is being processed.
#[derive(Clone, Debug)]
pub struct MaskSmoother {
    options: MatteSmoothingOptions,
    width: usize,
    height: usize,
    previous: Vec<f32>,
    work: Vec<f32>,
    tmp: Vec<f32>,
    feathered: Vec<f32>,
}
impl MaskSmoother {
    /// Creates a temporal and spatial mask smoother.
    pub fn new(options: MatteSmoothingOptions) -> Self {
        let defaults = DEFAULT_MASK_SMOOTHING;
        let resolved = MatteSmoothingOptions {
            smoothing: clamp01(finite_or(options.smoothing, defaults.smoothing)),
            feather: finite_or(options.feather, defaults.feather).max(0.0),
            threshold: clamp01(finite_or(options.threshold, defaults.threshold)),
            softness: finite_or(options.softness, defaults.softness).max(0.001),
        };
        Self {
            options: resolved,
            width: 0,
            height: 0,
            previous: Vec::new(),
            work: Vec::new(),
            tmp: Vec::new(),
            feathered: Vec::new(),
        }
    }
    pub(crate) fn reset(&mut self) {
        self.width = 0;
        self.height = 0;
        self.previous.clear();
        self.work.clear();
        self.tmp.clear();
        self.feathered.clear();
    }
    fn ensure(&mut self, width: usize, height: usize) {
        let size = width.saturating_mul(height);
        if self.width != width || self.height != height || self.work.len() != size {
            self.width = width;
            self.height = height;
            self.previous = vec![0.0; size];
            self.work = vec![0.0; size];
            self.tmp = vec![0.0; size];
            self.feathered = vec![0.0; size];
        }
    }
    /// Smooths one mask frame and returns a copy safe to keep.
    pub fn apply(&mut self, next: &MaskFrame) -> MaskFrame {
        let (width, height) = (next.width as usize, next.height as usize);
        let size = width.saturating_mul(height);
        if width == 0 || height == 0 || size == 0 || next.alpha.len() != size {
            return MaskFrame::empty();
        }
        self.ensure(width, height);
        let weight = self.options.smoothing as f32;
        for index in 0..size {
            let blended =
                self.previous[index] * (1.0 - weight) + clamp01f(next.alpha[index]) * weight;
            self.work[index] = blended;
            self.previous[index] = blended;
        }
        self.finish(width, height)
    }
    pub(crate) fn decoded_buffer(&mut self, width: u32, height: u32) -> &mut Vec<f32> {
        self.ensure(width as usize, height as usize);
        &mut self.work
    }
    pub(crate) fn finish_decoded(&mut self, width: u32, height: u32) -> MaskFrame {
        let weight = self.options.smoothing as f32;
        for index in 0..self.work.len() {
            let blended = self.previous[index] * (1.0 - weight) + self.work[index] * weight;
            self.previous[index] = blended;
            self.work[index] = blended;
        }
        self.finish(width as usize, height as usize)
    }
    fn finish(&mut self, width: usize, height: usize) -> MaskFrame {
        if self.options.threshold > 0.0 {
            threshold_mask_into(
                &self.work,
                self.options.threshold,
                self.options.softness,
                &mut self.tmp,
            );
            std::mem::swap(&mut self.work, &mut self.tmp);
        }
        if self.options.feather > 0.0
            && feather_mask_into(
                &self.work,
                width,
                height,
                self.options.feather,
                &mut self.tmp,
                &mut self.feathered,
            )
        {
            return MaskFrame::new(width as u32, height as u32, self.feathered.clone());
        }
        MaskFrame::new(width as u32, height as u32, self.work.clone())
    }
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    fn opts(s: f64, f: f64, t: f64, soft: f64) -> MatteSmoothingOptions {
        serde_json::from_value(
            serde_json::json!({"smoothing": s, "feather": f, "threshold": t, "softness": soft}),
        )
        .expect("opts")
    }
    #[test]
    fn mask_math_and_smoother_cases() {
        for (v, e) in [(-1.0, 0.0), (0.0, 0.0), (0.5, 0.5), (1.0, 1.0), (2.0, 1.0)] {
            assert!((smoothstep(0.0, 1.0, v) - e).abs() < 1e-6, "{v}");
        }
        assert_eq!(
            (smoothstep(0.5, 0.5, 0.4), smoothstep(0.5, 0.5, 0.5)),
            (0.0, 1.0)
        );
        let src = vec![0.0, 0.25, 0.75, 1.0];
        let mut kept = vec![0.0_f32; 4];
        threshold_mask_into(&src, 0.0, 0.1, &mut kept);
        assert_eq!(kept, src);
        let mut cut = vec![0.0_f32; 3];
        threshold_mask_into(&[0.2, 0.5, 0.8], 0.5, 0.2, &mut cut);
        assert!(cut[0].abs() < 1e-6 && (cut[1] - 0.5).abs() < 1e-6 && (cut[2] - 1.0).abs() < 1e-6);
        let (mut tmp48, mut flat) = (vec![0.0_f32; 48], vec![0.0_f32; 48]);
        feather_mask_into(&[0.7_f32; 48], 8, 6, 2.0, &mut tmp48, &mut flat);
        assert!(flat.iter().all(|v| (v - 0.7).abs() < 1e-5));
        let mut hot = vec![0.0_f32; 21 * 21];
        hot[10 * 21 + 10] = 1.0;
        let (mut tmp, mut spread) = (vec![0.0_f32; 21 * 21], vec![0.0_f32; 21 * 21]);
        feather_mask_into(&hot, 21, 21, 2.0, &mut tmp, &mut spread);
        assert!(spread[10 * 21 + 10] > 0.0 && spread[10 * 21 + 9] > 0.0 && spread[0] == 0.0);
        assert_eq!(
            mask_to_u8(&[-1.0, 0.0, 0.5, 1.0, 2.0]),
            vec![0, 0, 128, 255, 255]
        );
        let d = DEFAULT_MASK_SMOOTHING;
        assert_eq!(
            (d.smoothing, d.feather, d.threshold, d.softness),
            (0.35, 2.0, 0.0, 0.08)
        );

        let mut s = MaskSmoother::new(opts(0.5, 0.0, 0.0, 0.1));
        assert_eq!(s.apply(&MaskFrame::new(1, 1, vec![0.0])).alpha[0], 0.0);
        assert!((s.apply(&MaskFrame::new(1, 1, vec![1.0])).alpha[0] - 0.5).abs() < 1e-6);
        assert!((s.apply(&MaskFrame::new(1, 1, vec![1.0])).alpha[0] - 0.75).abs() < 1e-6);
        let mut keep = MaskSmoother::new(opts(1.0, 0.0, 0.0, 0.1));
        let first = keep.apply(&MaskFrame::new(2, 1, vec![1.0, 0.0]));
        let snapshot = first.alpha.clone();
        keep.apply(&MaskFrame::new(2, 1, vec![0.0, 1.0]));
        assert_eq!(first.alpha, snapshot);
        let mut styled = MaskSmoother::new(opts(1.0, 1.0, 0.5, 0.2));
        let result = styled.apply(&MaskFrame::new(3, 1, vec![0.1, 0.5, 0.9]));
        assert_eq!((result.width, result.alpha.len()), (3, 3));
        assert!(result.alpha[1] > 0.2);
    }
}
