//! Caption generation and commit helpers.
use ezdit_audio::plan::{AudioRange, DecodedAudio, MixdownSettings, render_mixdown_chunks};
use ezdit_audio::{AudioError, AudioSource, plan_mixdown};
use ezdit_ml::{CaptionLayoutOptions, HexClient, HexError, MlError, Transcript, layout_captions};
use ezdit_model::{Caption, CaptionWord, Store, ops};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use thiserror::Error;
pub(crate) const CAPTION_SAMPLE_RATE: u32 = 16_000;
pub(crate) const CAPTIONS_UNDO_LABEL: &str = "Generate captions";
#[derive(Debug, Error)]
pub(crate) enum CaptionsError {
    #[error("There is no audio on the timeline to transcribe.")]
    NoAudio,
    #[error("No speech was detected, so no captions were added.")]
    NoSpeech,
    #[error("Caption generation was cancelled.")]
    Cancelled,
    #[error("{0}")]
    Audio(#[from] AudioError),
    #[error("{0}")]
    Ml(#[from] MlError),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptionPhase {
    Mixing,
    Transcribing,
    LayingOut,
    Done,
}
impl CaptionPhase {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Mixing => "Mixing timeline audio",
            Self::Transcribing => "Transcribing speech",
            Self::LayingOut => "Laying out captions",
            Self::Done => "Captions ready",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CaptionProgress {
    pub(crate) phase: CaptionPhase,
    pub(crate) progress: f64,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CaptionOptions {
    pub(crate) language: Option<String>,
    pub(crate) layout: CaptionLayoutOptions,
}
pub(crate) trait CaptionTranscriber {
    fn transcribe(
        &self,
        samples: &[f32],
        language: Option<&str>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Transcript, MlError>;
}
impl CaptionTranscriber for HexClient {
    fn transcribe(
        &self,
        samples: &[f32],
        language: Option<&str>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Transcript, MlError> {
        let duration = samples.len() as f64 / f64::from(CAPTION_SAMPLE_RATE);
        match self.transcribe_samples(samples, CAPTION_SAMPLE_RATE, language, Some(cancel)) {
            Ok(transcript) => Ok(transcript.into_transcript(duration)),
            Err(HexError::Cancelled) => Err(MlError::Cancelled),
            Err(error) => Err(MlError::Inference {
                message: error.to_string(),
            }),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GeneratedCaptions {
    pub(crate) captions: Vec<Caption>,
    pub(crate) transcript: Transcript,
    pub(crate) offset: f64,
    pub(crate) duration: f64,
    pub(crate) sample_rate: u32,
}
impl GeneratedCaptions {
    pub(crate) fn words(&self) -> usize {
        self.captions.iter().map(|c| c.words.len()).sum()
    }
}
pub(crate) fn audible_span(project: &ezdit_model::Project) -> Option<(f64, f64)> {
    let window = plan_mixdown(project);
    let start = window
        .segments
        .iter()
        .map(|segment| segment.timeline_start)
        .fold(f64::INFINITY, f64::min);
    if !start.is_finite() {
        return None;
    }
    let end = project.duration().max(start);
    (end > start).then_some((start, end))
}
fn check_cancel(cancel: &Arc<AtomicBool>) -> Result<(), CaptionsError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(CaptionsError::Cancelled);
    }
    Ok(())
}
pub(crate) fn generate(
    project: &ezdit_model::Project,
    audio: &dyn AudioSource,
    transcriber: &dyn CaptionTranscriber,
    options: &CaptionOptions,
    cancel: &Arc<AtomicBool>,
    mut on_progress: impl FnMut(CaptionProgress),
) -> Result<GeneratedCaptions, CaptionsError> {
    let Some((start, end)) = audible_span(project) else {
        return Err(CaptionsError::NoAudio);
    };
    check_cancel(cancel)?;
    let mut report =
        |phase: CaptionPhase, progress: f64| on_progress(CaptionProgress { phase, progress });
    report(CaptionPhase::Mixing, 0.0);
    let mut samples: Vec<f32> = Vec::new();
    {
        let mut loader = |asset: &ezdit_core::AssetId, from: f64, to: f64| {
            let buffer = audio
                .decode(asset, from, to)
                .map_err(|error| error.to_string())?;
            let channels = usize::from(buffer.channels.max(1));
            let frames = buffer.samples.len() / channels;
            let mut planar = vec![Vec::with_capacity(frames); channels];
            for row in buffer.samples.chunks_exact(channels) {
                for (channel, &value) in row.iter().enumerate() {
                    planar[channel].push(value);
                }
            }
            Ok::<_, String>(Some(DecodedAudio {
                sample_rate: f64::from(buffer.sample_rate),
                channels: planar,
            }))
        };
        let cancel_probe = Arc::clone(cancel);
        let settings = MixdownSettings {
            range: Some(AudioRange { start, end }),
            sample_rate: Some(f64::from(CAPTION_SAMPLE_RATE)),
            channels: Some(1),
            master_volume: Some(1.0),
            cancelled: Some(Box::new(move || cancel_probe.load(Ordering::Relaxed))),
            ..MixdownSettings::default()
        };
        let mut emit = |chunk: ezdit_audio::plan::AudioChunk| {
            if let Some(row) = chunk.channels.into_iter().next() {
                samples.extend_from_slice(&row);
            }
        };
        render_mixdown_chunks(project, &settings, &mut loader, &mut emit)
            .map_err(|_| CaptionsError::Cancelled)?;
    }
    if samples.is_empty() {
        return Err(CaptionsError::NoAudio);
    }
    check_cancel(cancel)?;
    report(CaptionPhase::Transcribing, 0.2);
    let language = options
        .language
        .as_deref()
        .filter(|language| !language.is_empty() && *language != "auto");
    let transcript = match transcriber.transcribe(&samples, language, cancel) {
        Ok(transcript) => transcript,
        Err(MlError::Cancelled) => return Err(CaptionsError::Cancelled),
        Err(error) => return Err(CaptionsError::Ml(error)),
    };
    check_cancel(cancel)?;
    report(CaptionPhase::LayingOut, 0.9);
    let words: Vec<CaptionWord> = transcript
        .words
        .iter()
        .map(|w| CaptionWord {
            text: w.text.clone(),
            start: w.start + start,
            end: w.end + start,
        })
        .collect();
    let mut captions = layout_captions(&words, &options.layout);
    if captions.is_empty() {
        return Err(CaptionsError::NoSpeech);
    }
    if let Some(default_style) = project.caption_style() {
        for caption in &mut captions {
            caption.style = Some(default_style.clone());
        }
    }
    report(CaptionPhase::Done, 1.0);
    Ok(GeneratedCaptions {
        captions,
        transcript,
        offset: start,
        duration: end - start,
        sample_rate: CAPTION_SAMPLE_RATE,
    })
}
/// Commits `captions` as the project's whole caption track in one undo entry.
pub fn apply_to_store(store: &mut Store, captions: Vec<Caption>) -> bool {
    let next = ops::set_project_captions(&store.project_arc(), captions);
    store.replace(CAPTIONS_UNDO_LABEL, next)
}
