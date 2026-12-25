use ezdit_capture::RecorderPhase;
use std::sync::{Arc, OnceLock};
use tracing::debug;
const COUNTDOWN_TICK_WAV: &[u8] = include_bytes!("../../../../assets/sounds/countdown_tick.wav");
const COUNTDOWN_GO_WAV: &[u8] = include_bytes!("../../../../assets/sounds/countdown_go.wav");
const SAMPLE_RATE: u32 = 48_000;
fn decode_wav(bytes: &[u8]) -> Arc<[f32]> {
    crate::engines::parse_bundled_wav(bytes).map_or_else(
        || {
            debug!("countdown sound skipped: bundled WAV is damaged");
            Arc::from(Vec::new())
        },
        |wav| Arc::from(wav.samples),
    )
}
fn tick_samples() -> Arc<[f32]> {
    static TICK: OnceLock<Arc<[f32]>> = OnceLock::new();
    Arc::clone(TICK.get_or_init(|| decode_wav(COUNTDOWN_TICK_WAV)))
}
fn go_samples() -> Arc<[f32]> {
    static GO: OnceLock<Arc<[f32]>> = OnceLock::new();
    Arc::clone(GO.get_or_init(|| decode_wav(COUNTDOWN_GO_WAV)))
}
fn play(samples: Arc<[f32]>, what: &str) {
    if samples.is_empty() {
        debug!("countdown {what} skipped: no samples");
        return;
    }
    ezdit_audio::spawn_one_shot(samples, SAMPLE_RATE);
}
pub(crate) fn play_tick() {
    play(tick_samples(), "tick");
}
pub(crate) fn play_go() {
    play(go_samples(), "go chime");
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CountdownCue {
    Tick,
    Go,
    None,
}
pub(crate) fn cue_for_transition(
    previous_phase: RecorderPhase,
    previous_countdown: u32,
    phase: RecorderPhase,
    countdown: u32,
) -> CountdownCue {
    if previous_phase == RecorderPhase::Countdown && phase == RecorderPhase::Recording {
        return CountdownCue::Go;
    }
    if phase == RecorderPhase::Countdown && countdown >= 1 {
        let entered = previous_phase != RecorderPhase::Countdown;
        let decremented =
            previous_phase == RecorderPhase::Countdown && countdown < previous_countdown;
        if entered || decremented {
            return CountdownCue::Tick;
        }
    }
    CountdownCue::None
}
