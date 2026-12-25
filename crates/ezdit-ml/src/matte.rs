//! ONNX portrait matting (MODNet): dynamic input, aspect preserved, `-1..1`
use crate::mask_smoother::{DEFAULT_MASK_SMOOTHING, MaskFrame, MaskSmoother, clamp01};
use crate::{Mask, MatteInputFrame, MatteOptions, MatteProcessor, MatteSmoothingOptions, MlError};
use ort::environment::Environment;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::TensorRef;
use std::path::PathBuf;
use std::sync::OnceLock;
fn matte_err(message: String) -> MlError {
    MlError::Matte { message }
}
/// Preferred inference device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MatteDelegate {
    #[default]
    /// Try the platform GPU provider, then fall back to CPU.
    Auto,
    /// Force the platform GPU provider.
    Gpu,
    /// Force CPU inference.
    Cpu,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MatteNormalization {
    ZeroOne,
    #[default]
    MinusOneToOne,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MatteConfig {
    pub(crate) model_path: PathBuf,
    pub(crate) input_size: u32,
    pub(crate) smoothing: MatteSmoothingOptions,
    pub(crate) max_fps: f64,
    pub(crate) offline: bool,
    pub(crate) delegate: MatteDelegate,
    pub(crate) normalization: MatteNormalization,
}
impl Default for MatteConfig {
    fn default() -> Self {
        Self {
            model_path: PathBuf::new(),
            delegate: MatteDelegate::Auto,
            normalization: MatteNormalization::MinusOneToOne,
            smoothing: DEFAULT_MASK_SMOOTHING,
            input_size: 512,
            max_fps: 30.0,
            offline: false,
        }
    }
}
impl MatteConfig {
    pub(crate) fn from_options(options: &MatteOptions) -> Result<Self, MlError> {
        let path = options
            .model_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        let Some(path) = path else {
            return Err(MlError::ModelMissing {
                name: "webcam matte".to_owned(),
            });
        };
        let d = DEFAULT_MASK_SMOOTHING;
        Ok(Self {
            model_path: PathBuf::from(path),
            input_size: options.max_input_width.unwrap_or(512).clamp(64, 1024),
            smoothing: MatteSmoothingOptions {
                smoothing: options.smoothing.unwrap_or(d.smoothing),
                feather: options.feather.unwrap_or(d.feather),
                threshold: options.threshold.unwrap_or(d.threshold),
                softness: options.softness.unwrap_or(d.softness),
            },
            max_fps: options.max_fps.unwrap_or(30.0).clamp(1.0, 60.0),
            offline: options.offline,
            ..Self::default()
        })
    }
}
fn environment() -> Result<&'static Environment, MlError> {
    static ENVIRONMENT: OnceLock<Environment> = OnceLock::new();
    if let Some(env) = ENVIRONMENT.get() {
        return Ok(env);
    }
    match ort::init().build() {
        Ok(env) => Ok(ENVIRONMENT.get_or_init(|| env)),
        Err(error) => Err(matte_err(format!(
            "Could not start the matte runtime: {error}"
        ))),
    }
}
fn gpu_providers() -> Vec<ort::ep::ExecutionProviderDispatch> {
    [
        #[cfg(target_os = "windows")]
        ort::ep::DirectML::default().build(),
        #[cfg(target_os = "macos")]
        ort::ep::CoreML::default().build(),
        #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
        ort::ep::CUDA::default().build(),
    ]
    .into_iter()
    .collect()
}
fn build_session(
    env: &Environment,
    config: &MatteConfig,
    gpu: bool,
) -> Result<Session, ort::Error> {
    let mut builder =
        Session::builder(env)?.with_optimization_level(GraphOptimizationLevel::Level3)?;
    if gpu {
        let providers = gpu_providers();
        if !providers.is_empty() {
            builder = builder.with_execution_providers(providers)?;
        }
    }
    builder.commit_from_file(&config.model_path)
}
fn load_session(config: &MatteConfig) -> Result<Session, MlError> {
    let env = environment()?;
    if matches!(config.delegate, MatteDelegate::Auto | MatteDelegate::Gpu) {
        match build_session(env, config, true) {
            Ok(session) => return Ok(session),
            Err(error) if config.delegate == MatteDelegate::Gpu => {
                return Err(matte_err(format!(
                    "The GPU webcam matte could not start ({error}); set the matte delegate to CPU."
                )));
            }
            Err(error) => {
                tracing::warn!(model = %config.model_path.display(), %error, "webcam matte GPU provider unavailable; using CPU");
            }
        }
    }
    build_session(env, config, false).map_err(|error| {
        matte_err(format!(
            "Could not load the webcam matte model at {}: {error}",
            config.model_path.display()
        ))
    })
}
pub(crate) fn aspect_preserving_input_size(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    if width == 0 || height == 0 || max_side == 0 {
        return (32, 32);
    }
    let cap = ((max_side as f32 / 32.0).floor() * 32.0).max(32.0);
    let rounded = |value: f32| ((value / 32.0).round() * 32.0).clamp(32.0, cap) as u32;
    let scale = max_side as f32 / width.max(height) as f32;
    (
        rounded(width as f32 * scale),
        rounded(height as f32 * scale),
    )
}
fn validate_frame(frame: &MatteInputFrame) -> Result<(), MlError> {
    if frame.width == 0 || frame.height == 0 {
        return Err(matte_err(
            "The webcam frame is empty; check the camera source.".to_owned(),
        ));
    }
    let expected = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|px| px.checked_mul(4));
    if expected.is_none_or(|expected| frame.rgba.len() < expected) {
        return Err(matte_err(
            "The webcam frame is truncated; check the camera source.".to_owned(),
        ));
    }
    Ok(())
}
struct ResampleMap {
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    x0: Vec<u32>,
    x1: Vec<u32>,
    fx: Vec<f32>,
    y0: Vec<u32>,
    y1: Vec<u32>,
    fy: Vec<f32>,
}
impl ResampleMap {
    fn new(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Self {
        fn axis(src: u32, dst: u32) -> (Vec<u32>, Vec<u32>, Vec<f32>) {
            let scale = src as f32 / dst as f32;
            let max = src.saturating_sub(1) as f32;
            let init = (
                Vec::with_capacity(dst as usize),
                Vec::with_capacity(dst as usize),
                Vec::with_capacity(dst as usize),
            );
            (0..dst).fold(init, |(mut lo, mut hi, mut frac), i| {
                let s = ((i as f32 + 0.5) * scale - 0.5).clamp(0.0, max);
                let low = s.floor() as u32;
                lo.push(low);
                hi.push((low + 1).min(src - 1));
                frac.push(s - low as f32);
                (lo, hi, frac)
            })
        }
        let (x0, x1, fx) = axis(src_w, dst_w);
        let (y0, y1, fy) = axis(src_h, dst_h);
        Self {
            src_w,
            src_h,
            dst_w,
            dst_h,
            x0,
            x1,
            fx,
            y0,
            y1,
            fy,
        }
    }
    fn matches(&self, src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> bool {
        self.src_w == src_w && self.src_h == src_h && self.dst_w == dst_w && self.dst_h == dst_h
    }
    fn apply(&self, frame: &MatteInputFrame, norm: MatteNormalization, out: &mut [f32]) {
        let (gain, bias) = match norm {
            MatteNormalization::ZeroOne => (1.0 / 255.0, 0.0),
            MatteNormalization::MinusOneToOne => (2.0 / 255.0, -1.0),
        };
        let stride = self.src_w as usize * 4;
        let plane = self.dst_w as usize * self.dst_h as usize;
        for y in 0..self.dst_h as usize {
            let row0 = &frame.rgba[self.y0[y] as usize * stride..];
            let row1 = &frame.rgba[self.y1[y] as usize * stride..];
            let fy = self.fy[y];
            for x in 0..self.dst_w as usize {
                let (fx, x0, x1) = (self.fx[x], self.x0[x] as usize * 4, self.x1[x] as usize * 4);
                let pixel = y * self.dst_w as usize + x;
                for c in 0..3 {
                    let p00 = row0[x0 + c] as f32;
                    let top = p00 + (row0[x1 + c] as f32 - p00) * fx;
                    let p01 = row1[x0 + c] as f32;
                    let bottom = p01 + (row1[x1 + c] as f32 - p01) * fx;
                    out[c * plane + pixel] = (top + (bottom - top) * fy) * gain + bias;
                }
            }
        }
    }
}
fn output_layout(shape: &[i64], data_len: usize) -> Option<(usize, usize, usize, bool)> {
    let dim = |value: &i64| usize::try_from(*value).unwrap_or(0);
    let (channels, width, height, nhwc) = match shape {
        [_, h, w, c] if dim(c) <= 8 && dim(h) > 8 => (dim(c), dim(w), dim(h), true),
        [_, c, h, w] => (dim(c), dim(w), dim(h), false),
        [c, h, w] => (dim(c), dim(w), dim(h), false),
        [h, w] => (1, dim(w), dim(h), false),
        _ => return None,
    };
    let plane = width.checked_mul(height)?;
    let expected = plane.checked_mul(channels)?;
    (channels != 0 && width != 0 && height != 0 && data_len >= expected)
        .then_some((channels, width, height, nhwc))
}
fn fill_alpha(data: &[f32], layout: (usize, usize, usize, bool), out: &mut Vec<f32>) {
    let (channels, width, height, nhwc) = layout;
    let plane = width * height;
    out.resize(plane, 0.0);
    if channels == 1 {
        for (slot, value) in out.iter_mut().zip(&data[..plane]) {
            *slot = clamp01(f64::from(*value)) as f32;
        }
        return;
    }
    for (i, slot) in out.iter_mut().enumerate() {
        let bg = if nhwc { data[i * channels] } else { data[i] };
        *slot = clamp01(1.0 - f64::from(bg)) as f32;
    }
}
/// Converts a model output tensor into person alpha.
pub fn mask_from_output(shape: &[i64], data: &[f32]) -> MaskFrame {
    let Some(layout) = output_layout(shape, data.len()) else {
        return MaskFrame::empty();
    };
    let mut alpha = Vec::new();
    fill_alpha(data, layout, &mut alpha);
    MaskFrame::new(layout.1 as u32, layout.2 as u32, alpha)
}
pub(crate) fn session_fixed_input_dims(shape: &[i64]) -> Option<(u32, u32)> {
    match shape {
        [_, 3, h, w] if *h > 0 && *w > 0 => {
            Some((u32::try_from(*w).ok()?, u32::try_from(*h).ok()?))
        }
        _ => None,
    }
}
pub(crate) fn session_is_dynamic(shape: &[i64]) -> bool {
    matches!(shape, [_, 3, h, w] if *h <= 0 || *w <= 0)
}
/// Lazily loaded ONNX matte processor implementing [`MatteProcessor`].
pub struct OnnxMatteProcessor {
    session: Option<Session>,
    config: MatteConfig,
    smoother: MaskSmoother,
    last_mask: Option<Mask>,
    last_processed_ms: f64,
    fixed_input: Option<(u32, u32)>,
    dynamic_input: bool,
    map: Option<ResampleMap>,
    input_buf: Vec<f32>,
}
impl OnnxMatteProcessor {
    pub(crate) fn new(mut config: MatteConfig) -> Result<Self, MlError> {
        let session = load_session(&config)?;
        let shape = session
            .inputs()
            .first()
            .and_then(|input| input.dtype().tensor_shape());
        let fixed_input = shape.and_then(|shape| session_fixed_input_dims(shape));
        let dynamic_input = shape.is_some_and(|shape| session_is_dynamic(shape));
        if let Some((native_w, native_h)) = fixed_input {
            if native_w == native_h && native_w != config.input_size {
                tracing::info!(model = %config.model_path.display(), requested = config.input_size, native = native_w, "webcam matte model has a fixed input size; adopting it");
                config.input_size = native_w;
            }
            if !dynamic_input && config.normalization == MatteNormalization::MinusOneToOne {
                config.normalization = MatteNormalization::ZeroOne;
            }
        }
        if dynamic_input {
            tracing::info!(model = %config.model_path.display(), max_side = config.input_size, "webcam matte model has dynamic input dims; preserving aspect ratio");
        }
        Ok(Self {
            session: Some(session),
            smoother: MaskSmoother::new(config.smoothing),
            config,
            last_mask: None,
            last_processed_ms: f64::NEG_INFINITY,
            fixed_input,
            dynamic_input,
            map: None,
            input_buf: Vec::new(),
        })
    }
    /// Creates a processor from user-facing options.
    pub fn from_options(options: &MatteOptions) -> Result<Self, MlError> {
        Self::new(MatteConfig::from_options(options)?)
    }
    /// Drops temporal state, e.g. after a seek or a camera change.
    pub fn reset(&mut self) {
        self.smoother.reset();
        self.last_mask = None;
        self.last_processed_ms = f64::NEG_INFINITY;
    }
    fn min_interval_ms(&self) -> f64 {
        if self.config.offline {
            0.0
        } else {
            1000.0 / self.config.max_fps.max(1.0)
        }
    }
    fn infer_decoded(&mut self, frame: &MatteInputFrame) -> Result<Option<(u32, u32)>, MlError> {
        let (iw, ih) = if let Some(dims) = self.fixed_input {
            dims
        } else if self.dynamic_input {
            aspect_preserving_input_size(frame.width, frame.height, self.config.input_size.max(1))
        } else {
            (self.config.input_size.max(1), self.config.input_size.max(1))
        };
        validate_frame(frame)?;
        let stale = !self
            .map
            .as_ref()
            .is_some_and(|map| map.matches(frame.width, frame.height, iw, ih));
        if stale {
            self.map = Some(ResampleMap::new(frame.width, frame.height, iw, ih));
        }
        self.input_buf.resize(iw as usize * ih as usize * 3, 0.0);
        let norm = self.config.normalization;
        if let Some(map) = &self.map {
            map.apply(frame, norm, &mut self.input_buf);
        }
        let tensor = TensorRef::from_array_view((
            [1_usize, 3, ih as usize, iw as usize],
            &self.input_buf[..],
        ))
        .map_err(|e| matte_err(format!("Could not prepare the matte input: {e}")))?;
        let session = self.session.as_mut().ok_or_else(|| {
            matte_err("The webcam matte was disposed; create a new processor.".to_owned())
        })?;
        let outputs = session
            .run(ort::inputs![tensor])
            .map_err(|e| matte_err(format!("Webcam matte inference failed: {e}")))?;
        let Some((_, output)) = outputs.iter().next() else {
            return Err(matte_err(
                "The webcam matte model returned no mask.".to_owned(),
            ));
        };
        let (shape, data) = output.try_extract_tensor::<f32>().map_err(|e| {
            matte_err(format!(
                "The webcam matte model returned an unreadable mask: {e}"
            ))
        })?;
        let Some(layout) = output_layout(shape, data.len()) else {
            return Ok(None);
        };
        let (w, h) = (layout.1 as u32, layout.2 as u32);
        fill_alpha(data, layout, self.smoother.decoded_buffer(w, h));
        Ok(Some((w, h)))
    }
}
impl MatteProcessor for OnnxMatteProcessor {
    fn process(&mut self, frame: &MatteInputFrame, time: f64) -> Result<Mask, MlError> {
        let timestamp = if time.is_finite() { time } else { 0.0 };
        let time_ms = (timestamp * 1000.0).round();
        if !self.config.offline
            && let Some(last) = &self.last_mask
            && time_ms >= self.last_processed_ms
            && time_ms - self.last_processed_ms < self.min_interval_ms()
        {
            return Ok(last.clone());
        }
        self.last_processed_ms = time_ms;
        let mask = match self.infer_decoded(frame)? {
            Some((w, h)) => {
                let s = self.smoother.finish_decoded(w, h);
                Mask {
                    width: s.width,
                    height: s.height,
                    alpha: s.alpha,
                    timestamp,
                }
            }
            None => Mask {
                width: 0,
                height: 0,
                alpha: Vec::new(),
                timestamp,
            },
        };
        self.last_mask = Some(mask.clone());
        Ok(mask)
    }
    fn dispose(&mut self) {
        self.session = None;
        self.last_mask = None;
        self.smoother.reset();
    }
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    fn frame(width: u32, height: u32, rgba: Vec<u8>) -> MatteInputFrame {
        MatteInputFrame {
            width,
            height,
            rgba,
        }
    }
    fn prep(
        frame: &MatteInputFrame,
        w: u32,
        h: u32,
        norm: MatteNormalization,
    ) -> Result<Vec<f32>, MlError> {
        validate_frame(frame)?;
        let mut input = vec![0.0_f32; w.max(1) as usize * h.max(1) as usize * 3];
        ResampleMap::new(frame.width, frame.height, w.max(1), h.max(1))
            .apply(frame, norm, &mut input);
        Ok(input)
    }
    #[test]
    fn matte_config_output_and_prep_cases() {
        let options: MatteOptions = serde_json::from_value(
            serde_json::json!({"modelPath": "matte.onnx", "maxInputWidth": 4096, "maxFps": 120.0, "offline": false}),
        )
        .expect("options");
        let config = MatteConfig::from_options(&options).unwrap();
        assert_eq!((config.input_size, config.max_fps), (1024, 60.0));
        assert_eq!(config.smoothing, DEFAULT_MASK_SMOOTHING);
        assert_eq!(config.normalization, MatteNormalization::MinusOneToOne);
        assert_eq!(
            MatteConfig::default().normalization,
            MatteNormalization::MinusOneToOne
        );
        assert!(matches!(
            MatteConfig::from_options(&MatteOptions::default()),
            Err(MlError::ModelMissing { .. })
        ));

        for (input, expected) in [
            ((1920, 1080, 512), (512, 288)),
            ((1080, 1920, 512), (288, 512)),
            ((640, 480, 512), (512, 384)),
            ((512, 512, 512), (512, 512)),
            ((1234, 777, 512), (512, 320)),
            ((0, 1080, 512), (32, 32)),
        ] {
            assert_eq!(
                aspect_preserving_input_size(input.0, input.1, input.2),
                expected
            );
        }

        assert_eq!(
            session_fixed_input_dims(&[1, 3, 256, 256]),
            Some((256, 256))
        );
        assert_eq!(
            session_fixed_input_dims(&[1, 3, 288, 512]),
            Some((512, 288))
        );
        assert_eq!(session_fixed_input_dims(&[-1, 3, -1, -1]), None);
        assert!(session_is_dynamic(&[-1, 3, -1, -1]) && session_is_dynamic(&[1, 3, -1, 512]));
        assert!(!session_is_dynamic(&[1, 3, 512, 512]) && !session_is_dynamic(&[1, 256, 256, 3]));
        let data = [0.9, 0.2, 0.7, 0.0, 0.1, 0.8, 0.3, 1.0];
        let mask = mask_from_output(&[1, 2, 2, 2], &data);
        assert_eq!((mask.width, mask.height), (2, 2));
        assert!((mask.alpha[0] - 0.1).abs() < 1e-6 && (mask.alpha[1] - 0.8).abs() < 1e-6);
        assert_eq!(
            mask_from_output(&[1, 2, 2], &[-1.0, 0.25, 0.5, 1.5]).alpha,
            vec![0.0, 0.25, 0.5, 1.0]
        );
        assert!(mask_from_output(&[], &[]).alpha.is_empty());
        assert!(mask_from_output(&[1, 2, 2, 2], &[0.0]).alpha.is_empty());

        let (h, w, c) = (10_i64, 10_i64, 3_i64);
        let plane = (h * w) as usize;
        let (mut nchw, mut nhwc) = (vec![0.0_f32; plane * 3], vec![0.0_f32; plane * 3]);
        for class in 0..3_usize {
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let v = (class * 7 + y * 3 + x) as f32 / 100.0;
                    nchw[class * plane + y * 10 + x] = v;
                    nhwc[(y * 10 + x) * 3 + class] = v;
                }
            }
        }
        let a = mask_from_output(&[1, c, h, w], &nchw);
        let b = mask_from_output(&[1, h, w, c], &nhwc);
        assert_eq!(
            (a.width, a.height, a.alpha.as_slice()),
            (b.width, b.height, b.alpha.as_slice())
        );
        let input = prep(
            &frame(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]),
            2,
            2,
            MatteNormalization::ZeroOne,
        )
        .unwrap();
        assert_eq!(input.len(), 12);
        assert!((input[0] - 1.0).abs() < 1e-6 && input[1].abs() < 1e-6);
        assert!(prep(&frame(2, 2, vec![0; 4]), 2, 2, MatteNormalization::ZeroOne).is_err());
    }
}
