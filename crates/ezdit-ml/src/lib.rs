//! Hex and Whisper captions, webcam matte, VAD and model management.
#![forbid(unsafe_code)]
pub mod caption_edit;
pub mod caption_layout;
pub mod hex;
pub mod mask_smoother;
pub mod matte;
pub mod matte_cache;
pub mod models;
pub mod transcript;
pub mod vad;
#[cfg(feature = "whisper")]
pub mod whisper;
pub use caption_edit::{edit_caption_text, merge_captions, split_caption};
pub use caption_layout::{CaptionLayoutOptions, layout_captions};
use ezdit_model::CaptionWord;
pub use hex::{
    HEX_DOWNLOAD_URL, HexClient, HexError, HexModel, HexStatus, HexTextPipeline,
    HexTextReplacement, HexTranscript, HexVocabularyEntry, apply_text_pipeline,
    hex_status_with_pipeline, start_hex,
};
pub use mask_smoother::{MaskFrame, MaskSmoother};
pub use matte::{OnnxMatteProcessor, mask_from_output};
pub use matte_cache::{
    DownsampledAlpha, MattePhase, MatteProgress, PrepareMatteOptions, PreparedMatte, ProjectMattes,
    downsample_alpha, prepare_matte_cache,
};
pub use models::{DownloadProgress, DownloadedModel, MATTE_MODEL_ID, ModelManager};
use serde::{Deserialize, Serialize};
use thiserror::Error;
pub use transcript::{
    RawTranscriptChunk, estimate_word_duration, merge_overlap_words, normalize_word_chunks,
    words_to_text,
};
pub use vad::detect_idle;
#[cfg(feature = "whisper")]
pub use whisper::Transcriber;
/// Whisper expects 16 kHz mono audio, the same rate the VAD and caption timings use.
pub const WHISPER_SAMPLE_RATE: u32 = 16_000;
pub(crate) fn round_ms(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}
pub(crate) fn normalize_language(lang: Option<&str>) -> Option<&str> {
    match lang {
        None | Some("") | Some("auto") => None,
        Some(code) => Some(code),
    }
}
/// A person-confidence mask. Low resolution by design.
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    /// Mask width in pixels.
    pub width: u32,
    /// Mask height in pixels.
    pub height: u32,
    /// Row-major alpha values in `0..1`.
    pub alpha: Vec<f32>,
    /// Timeline/source time the mask was produced for.
    pub timestamp: f64,
}
/// Temporal and edge smoothing for the matte.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatteSmoothingOptions {
    /// Temporal blend weight toward the newest mask (`0..1`).
    pub smoothing: f64,
    /// Box-blur feather radius in mask pixels.
    pub feather: f64,
    /// Soft cut-off applied before feathering (`0` is a no-op).
    pub threshold: f64,
    /// Width of the soft threshold transition.
    pub softness: f64,
}
impl Default for MatteSmoothingOptions {
    fn default() -> Self {
        Self {
            smoothing: 0.6,
            feather: 3.0,
            threshold: 0.0,
            softness: 0.1,
        }
    }
}
/// Matte processor options.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatteOptions {
    /// Temporal smoothing override.
    pub smoothing: Option<f64>,
    /// Feather radius override.
    pub feather: Option<f64>,
    /// Soft threshold override.
    pub threshold: Option<f64>,
    /// Softness override.
    pub softness: Option<f64>,
    /// Path to the ONNX matte model.
    pub model_path: Option<String>,
    /// Longest side of the inference input in pixels.
    pub max_input_width: Option<u32>,
    /// Preview sample-rate cap in frames per second.
    pub max_fps: Option<f64>,
    /// Process every sample instead of throttling (export).
    pub offline: bool,
}
impl Default for MatteOptions {
    fn default() -> Self {
        Self {
            smoothing: None,
            feather: None,
            threshold: None,
            softness: None,
            model_path: None,
            max_input_width: Some(512),
            max_fps: Some(30.0),
            offline: false,
        }
    }
}
/// A CPU frame accepted by the matte worker (RGBA8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatteInputFrame {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Tightly packed RGBA8.
    pub rgba: Vec<u8>,
}
/// The matte worker seam.
pub trait MatteProcessor: Send {
    /// Processes one frame and returns a smoothed, feathered mask.
    fn process(&mut self, frame: &MatteInputFrame, time: f64) -> Result<Mask, MlError>;
    /// Releases the worker, model and GPU resources.
    fn dispose(&mut self);
}
/// A finished transcript.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcript {
    /// Full transcript text.
    pub text: String,
    /// Word timings.
    pub words: Vec<CaptionWord>,
    /// Detected language code, when reported.
    pub language: Option<String>,
    /// Model that produced the transcript.
    pub model: String,
    /// Audio duration in seconds.
    pub duration: f64,
}
/// Voice-activity detection options.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VadOptions {
    /// Frame length in milliseconds.
    pub frame_ms: Option<f64>,
    /// Hop between frames in milliseconds.
    pub hop_ms: Option<f64>,
    /// Absolute RMS floor for speech.
    pub absolute_floor: Option<f64>,
    /// Multiplier over the noise floor for the enter threshold.
    pub threshold_factor: Option<f64>,
    /// Silence hangover in milliseconds.
    pub hangover_ms: Option<f64>,
    /// Minimum speech length in milliseconds.
    pub min_speech_ms: Option<f64>,
    /// Minimum gap merged between speech ranges in milliseconds.
    pub min_gap_ms: Option<f64>,
    /// Padding added around speech ranges in milliseconds.
    pub padding_ms: Option<f64>,
    /// Maximum zero-crossing rate for voiced frames.
    pub max_zcr: Option<f64>,
}
impl Default for VadOptions {
    fn default() -> Self {
        Self {
            frame_ms: Some(20.0),
            hop_ms: Some(10.0),
            absolute_floor: None,
            threshold_factor: None,
            hangover_ms: None,
            min_speech_ms: None,
            min_gap_ms: None,
            padding_ms: None,
            max_zcr: None,
        }
    }
}
/// A speech range in seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechRange {
    /// Start in seconds.
    pub start: f64,
    /// End in seconds.
    pub end: f64,
}
/// Model availability.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelStatus {
    /// Fully downloaded and verified.
    Ready,
    /// Partially downloaded.
    Partial,
    /// Not present.
    Missing,
}
/// ML errors.
#[derive(Debug, Error)]
pub enum MlError {
    /// The model file is missing or damaged.
    #[error("The {name} model is missing; download it again from Settings.")]
    ModelMissing {
        /// Model file name.
        name: String,
    },
    /// Inference failed.
    #[error("Transcription failed: {message}")]
    Inference {
        /// Underlying reason.
        message: String,
    },
    /// The webcam matte could not load or run.
    #[error("The webcam matte could not run: {message}")]
    Matte {
        /// Underlying reason.
        message: String,
    },
    /// The request was cancelled.
    #[error("The ML operation was cancelled.")]
    Cancelled,
    /// The model name is not in the registry.
    #[error("Unknown model \"{name}\". Pick a model from Settings.")]
    UnknownModel {
        /// Model file name.
        name: String,
    },
    /// A download endpoint failed.
    #[error("Could not download the {name} model: {message}")]
    Download {
        /// Model file name.
        name: String,
        /// Underlying reason.
        message: String,
    },
    /// A model could not be stored on disk.
    #[error("Could not save the {name} model: {message}")]
    Storage {
        /// Model file name.
        name: String,
        /// Underlying reason.
        message: String,
    },
    /// The downloaded bytes did not match the pinned checksum.
    #[error("The {name} model failed its checksum; download it again from Settings.")]
    Checksum {
        /// Model file name.
        name: String,
    },
}
#[cfg(test)]
pub(crate) mod test_support {
    use serde_json::Value;
    pub(crate) fn golden(file: &str) -> Value {
        let path = format!(
            "{}/../../fixtures/golden/{file}",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(path).expect("read fixture"))
            .expect("parse fixture")
    }
    pub(crate) fn golden_case<'a>(fixture: &'a Value, name: &str) -> &'a Value {
        fixture
            .as_array()
            .expect("fixture array")
            .iter()
            .find(|e| e["name"] == name)
            .expect("golden case")
    }
    pub(crate) fn assert_json_eq(actual: &Value, expected: &Value) {
        assert_eq!(normalize(actual), normalize(expected));
    }
    fn normalize(value: &Value) -> Value {
        match value {
            Value::Number(n) => n
                .as_f64()
                .map(|v| (v * 1e9).round() / 1e9)
                .and_then(serde_json::Number::from_f64)
                .map_or(Value::Null, Value::Number),
            Value::Array(items) => items.iter().map(normalize).collect::<Vec<_>>().into(),
            Value::Object(fields) => fields
                .iter()
                .map(|(k, v)| (k.clone(), normalize(v)))
                .collect::<serde_json::Map<_, _>>()
                .into(),
            other => other.clone(),
        }
    }
}
