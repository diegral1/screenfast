//! Click ripple/squash effects at raw press positions; releases attach when present.
use crate::types::{ClickEffect, button_index, clamp01};
use ezdit_core::{MouseButton, TelemetryEvent, TelemetryTrack};
use serde::{Deserialize, Serialize};
value_struct! {
    ClickEffectOptions; "Options for click effects."; default;
    #[derive(Clone, Copy, Debug, Serialize, Deserialize)]
    #[serde(default, rename_all = "camelCase")];
    "Squash animation duration in seconds." squash_duration: f64 = 0.18;
    "Ring animation duration in seconds." ring_duration: f64 = 0.35;
    "Squash amplitude, `0..1`." squash: f64 = 1.0;
}
/// Builds click ripple/squash events from pointer telemetry.
pub fn build_click_effects(
    track: &TelemetryTrack,
    options: &ClickEffectOptions,
) -> Vec<ClickEffect> {
    let squash_duration = options.squash_duration.max(0.02);
    let ring_duration = options.ring_duration.max(squash_duration);
    let squash = clamp01(options.squash);
    let mut pending: [Option<(f64, f64, f64)>; 3] = [None; 3];
    let mut effects = Vec::new();
    let make = |t: f64, x: f64, y: f64, button: MouseButton, release_t: Option<f64>| ClickEffect {
        t,
        x,
        y,
        button,
        squash,
        squash_duration,
        ring_duration,
        release_t,
    };
    for event in &track.events {
        match event {
            TelemetryEvent::Down { t, x, y, button } => {
                pending[button_index(*button)] = Some((*t, *x, *y));
            }
            TelemetryEvent::Up { t, button, .. } => {
                let Some((press_t, press_x, press_y)) = pending[button_index(*button)].take()
                else {
                    continue;
                };
                effects.push(make(press_t, press_x, press_y, *button, Some(*t)));
            }
            _ => {}
        }
    }
    // A press without a release (cursor hid mid-drag) still gets its press effect.
    let buttons = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];
    for (index, slot) in pending.iter().enumerate() {
        if let Some((press_t, press_x, press_y)) = *slot {
            effects.push(make(press_t, press_x, press_y, buttons[index], None));
        }
    }
    effects.sort_by(|a, b| a.t.total_cmp(&b.t));
    effects
}
pub(crate) fn click_index_at_or_before(clicks: &[ClickEffect], t: f64) -> Option<usize> {
    crate::types::last_index_at_or_before(clicks.len(), t, |index| clicks[index].t)
}
