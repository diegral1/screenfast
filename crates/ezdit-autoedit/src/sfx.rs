//! Click/typing SFX cues planned from telemetry; beds are `sfx-click` and `sfx-typing`.
use crate::types::{clamp, find_clip, is_modifier_key, strip_by_prefixes, window_of};
use ezdit_core::{MouseButton, TelemetryEvent, TelemetryTrack};
use ezdit_model::{AssetId, Clip, ClipKind, Track, TrackKind};
/// Deterministic media id for the bundled click.
pub const SFX_CLICK_ASSET_ID: &str = "sfx-click";
/// Deterministic media id for the bundled typing bed.
pub const SFX_TYPING_ASSET_ID: &str = "sfx-typing";
/// Playable length of the bundled click, seconds (snap decays in the first ~20 ms).
pub const SFX_CLICK_SECONDS: f64 = 0.07;
/// Playable length of the bundled typing bed, seconds.
pub const SFX_TYPING_BED_SECONDS: f64 = 2.6;
pub(crate) const SFX_DEFAULT_GAIN: f64 = 0.25;
pub(crate) const SFX_TRACK_ID: &str = "track-sfx";
pub(crate) const SFX_KEYS_TRACK_ID: &str = "track-sfx-keys";
pub(crate) const SFX_TRACK_NAME: &str = "SFX";
pub(crate) const SFX_KEYS_TRACK_NAME: &str = "SFX · keys";
const MIN_SFX_CLIP: f64 = 0.05;
value_struct! {
    ClickSfxHit; "One click sound cue.";
    #[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Source seconds (recording time)." t: f64; "Button involved." button: MouseButton;
    "`0..1` gain; right/middle clicks are slightly quieter." gain: f64;
}
value_struct! {
    TypingSfxBurst; "One grouped typing bed.";
    #[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Source seconds." start: f64;
    "Source seconds; includes a short tail so the last key has room." end: f64;
    "Keys in the burst." key_count: u32; "Offset into the typing bed, seconds." source_in: f64;
    "`0..1` gain." gain: f64;
}
value_struct! {
    SfxPlan; "All planned SFX cues for a recording.";
    #[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")];
    "Click cues." clicks: Vec<ClickSfxHit>; "Typing beds." bursts: Vec<TypingSfxBurst>;
}
value_struct! {
    SfxPlanOptions; "Tuning for [`plan_sfx`]."; default;
    #[derive(Clone, Debug, PartialEq)];
    "Minimum gap between two clicks, seconds." click_min_gap: f64 = 0.09;
    "Keys closer than this merge into one burst, seconds." typing_merge_gap: f64 = 1.2;
    "Bursts with fewer keys are dropped." typing_min_keys: u32 = 2;
    "Longest burst before it splits, seconds." typing_max_duration: f64 = 8.0;
    "Shortest burst length, seconds." typing_min_duration: f64 = 0.3;
    "Tail added after the last key, seconds." typing_tail: f64 = 0.18;
    "Hard cap on clicks." max_clicks: usize = 400; "Hard cap on bursts." max_bursts: usize = 160;
    "Master click gain, `0..1`." click_gain: f64 = SFX_DEFAULT_GAIN;
    "Master typing gain, `0..1`." typing_gain: f64 = SFX_DEFAULT_GAIN;
    "Whether typing bursts are planned at all. Clicks are unaffected.  Off by default: a typing bed under every keystroke burst is a taste choice, not a default recording should impose. Callers that want it (an explicit user opt-in) set this to `true`." include_typing: bool = false;
}
value_struct! {
    SfxGenerateResult; "Result of generating SFX clips for one project.";
    #[derive(Clone, Debug)];
    "The updated project." project: ezdit_model::Project;
    "Number of click clips added." clicks: usize; "Number of typing beds added." bursts: usize;
    "Number of previously generated clips removed." removed: usize;
    "`false` when a generated SFX track is locked." ok: bool;
}
pub(crate) fn is_typing_sound_key(key: &str) -> bool {
    !key.is_empty() && key != "Dead" && key != "Unidentified" && !is_modifier_key(key)
}
fn button_gain(button: MouseButton) -> f64 {
    match button {
        MouseButton::Left => 1.0,
        MouseButton::Right => 0.8,
        MouseButton::Middle => 0.85,
    }
}
fn offset_hash(time: f64) -> f64 {
    let scaled = (time * 1000.0).floor() as i64 as u32;
    let mut value = scaled ^ 0x9e37_79b9;
    value = (value ^ (value >> 16)).wrapping_mul(0x21f0_aaad);
    value = (value ^ (value >> 15)).wrapping_mul(0x735a_2d97);
    f64::from(value ^ (value >> 15)) / 4_294_967_296.0
}
/// Plans click and typing SFX from telemetry.
pub fn plan_sfx(track: &TelemetryTrack, options: &SfxPlanOptions) -> SfxPlan {
    let click_min_gap = options.click_min_gap.max(0.01);
    let typing_merge_gap = options.typing_merge_gap.max(0.05);
    let typing_min_keys = options.typing_min_keys.max(1);
    let typing_max_duration = options.typing_max_duration.max(0.2);
    let typing_min_duration = options.typing_min_duration.max(0.05);
    let typing_tail = options.typing_tail.max(0.0);
    let max_clicks = options.max_clicks;
    let max_bursts = options.max_bursts;
    let click_gain = clamp(options.click_gain, 0.0, 1.0);
    let typing_gain = clamp(options.typing_gain, 0.0, 1.0);
    let mut clicks: Vec<ClickSfxHit> = Vec::new();
    let mut bursts: Vec<TypingSfxBurst> = Vec::new();
    let mut last_click_time = f64::NEG_INFINITY;
    let mut draft_start = 0.0_f64;
    let mut draft_last = 0.0_f64;
    let mut draft_keys = 0_u32;
    let mut flush = |draft_start: f64, draft_last: f64, draft_keys: u32| {
        if draft_keys < typing_min_keys {
            return;
        }
        let raw_end = draft_last + typing_tail;
        let start = draft_start.max(0.0);
        let end = (start + typing_min_duration).max(raw_end);
        let duration = end - start;
        let room = (SFX_TYPING_BED_SECONDS - duration.min(SFX_TYPING_BED_SECONDS)).max(0.0);
        let source_in = if duration >= SFX_TYPING_BED_SECONDS {
            0.0
        } else {
            offset_hash(start) * room
        };
        bursts.push(TypingSfxBurst {
            start,
            end,
            key_count: draft_keys,
            source_in,
            gain: typing_gain,
        });
    };
    for event in &track.events {
        let time = event.time();
        if !time.is_finite() || time < 0.0 {
            continue;
        }
        if let TelemetryEvent::Down { t, button, .. } = event {
            if *t - last_click_time < click_min_gap {
                continue;
            }
            last_click_time = *t;
            if clicks.len() >= max_clicks {
                continue;
            }
            clicks.push(ClickSfxHit {
                t: *t,
                button: *button,
                gain: click_gain * button_gain(*button),
            });
            continue;
        }
        let TelemetryEvent::Key {
            t,
            key,
            modifiers,
            down,
            ..
        } = event
        else {
            continue;
        };
        // Shortcuts are navigation, not typing; typing beds are opt-in (off by default).
        if !*down
            || !is_typing_sound_key(key)
            || modifiers.ctrl
            || modifiers.meta
            || modifiers.alt
            || !options.include_typing
        {
            continue;
        }
        if draft_keys > 0
            && (*t - draft_last > typing_merge_gap || *t - draft_start > typing_max_duration)
        {
            flush(draft_start, draft_last, draft_keys);
            draft_keys = 0;
        }
        if draft_keys == 0 {
            draft_start = *t;
        }
        draft_keys += 1;
        draft_last = *t;
    }
    flush(draft_start, draft_last, draft_keys);
    clicks.sort_by(|a, b| a.t.total_cmp(&b.t));
    if bursts.len() > max_bursts {
        bursts.sort_by(|a, b| a.start.total_cmp(&b.start));
        bursts.truncate(max_bursts);
    }
    SfxPlan { clicks, bursts }
}
pub(crate) fn source_time_to_timeline(source_time: f64, start: f64, source_in: f64) -> f64 {
    start - source_in + source_time
}
/// Whether a source interval intersects the visible window of a placed clip.
pub fn source_interval_visible(
    start: f64,
    duration: f64,
    clip_start: f64,
    clip_duration: f64,
    source_in: f64,
) -> bool {
    let timeline_start = source_time_to_timeline(start, clip_start, source_in);
    timeline_start + duration > clip_start && timeline_start < clip_start + clip_duration
}
fn find_sfx_track<'a>(
    project: &'a ezdit_model::Project,
    id: &str,
    name: &str,
) -> Option<&'a Track> {
    let by_id = project
        .tracks
        .iter()
        .find(|t| t.id.as_str() == id && t.kind == TrackKind::Audio);
    let by_name = project
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Audio && t.name == name);
    by_id.or(by_name)
}
fn ensure_sfx_track(project: &mut ezdit_model::Project, id: &str, name: &str) {
    if find_sfx_track(project, id, name).is_some() {
        return;
    }
    if project.tracks.iter().any(|track| track.id.as_str() == id) {
        return;
    }
    let track = Track {
        id: ezdit_core::TrackId::from(id),
        kind: TrackKind::Audio,
        name: name.to_owned(),
        muted: false,
        locked: false,
        clips: Vec::new(),
        extra: Default::default(),
    };
    let insert_at = project
        .tracks
        .iter()
        .rposition(|track| track.kind == TrackKind::Audio)
        .map_or(project.tracks.len(), |index| index + 1);
    project.tracks.insert(insert_at, track);
}
fn sfx_clip(
    id: String,
    name: String,
    start: f64,
    duration: f64,
    media_id: &str,
    source_in: f64,
    volume: f64,
) -> Clip {
    // Clicks keep their tactile attack nearly intact: a 5 ms ramp would
    // soften the sub-millisecond snap that makes it a click. Typing beds
    // start mid-bed, so they keep the gentler crossfade-style ramps.
    let (fade_in, fade_out) = if media_id == SFX_CLICK_ASSET_ID {
        (0.001, 0.003)
    } else {
        (0.005, 0.005)
    };
    Clip {
        id: ezdit_core::ClipId::from(id),
        name,
        kind: ClipKind::Audio,
        start,
        duration,
        source_in,
        media_id: Some(AssetId::from(media_id)),
        volume,
        fade_in,
        fade_out,
        ..Clip::default()
    }
}
fn strip_generated_sfx(project: &mut ezdit_model::Project, clip_id: &str) -> usize {
    let (clicks, keys) = (
        format!("sfx-click-{clip_id}-"),
        format!("sfx-keys-{clip_id}-"),
    );
    let prefixes = [clicks.as_str(), keys.as_str()];
    project
        .tracks
        .iter_mut()
        .map(|track| strip_by_prefixes(&mut track.clips, &prefixes, |clip| clip.id.as_str()))
        .sum()
}
fn sfx_result(
    project: ezdit_model::Project,
    clicks: usize,
    bursts: usize,
    removed: usize,
    ok: bool,
) -> SfxGenerateResult {
    SfxGenerateResult {
        project,
        clicks,
        bursts,
        removed,
        ok,
    }
}
/// Creates SFX clips on audio tracks: clicks on "SFX", typing bursts on "SFX · keys".
pub fn apply_sfx_from_telemetry(
    project: &ezdit_model::Project,
    clip_id: &str,
    telemetry: &TelemetryTrack,
    options: &SfxPlanOptions,
    replace_existing: bool,
) -> SfxGenerateResult {
    let Some(clip) = find_clip(project, clip_id) else {
        return sfx_result(project.clone(), 0, 0, 0, false);
    };
    let window = window_of(clip);
    let plan = plan_sfx(telemetry, options);
    let mut next = project.clone();
    let removed = if replace_existing {
        strip_generated_sfx(&mut next, clip_id)
    } else {
        0
    };
    let click_hits: Vec<(f64, f64)> = plan
        .clicks
        .iter()
        .map(|hit| {
            (
                source_time_to_timeline(hit.t, window.start, window.source_in),
                hit.gain,
            )
        })
        .filter(|(at, _)| *at >= window.start && *at + SFX_CLICK_SECONDS <= window.end + 1e-6)
        .collect();
    let typing: Vec<TypingSfxBurst> = plan
        .bursts
        .iter()
        .filter_map(|burst| {
            let start = source_time_to_timeline(burst.start, window.start, window.source_in);
            let end = source_time_to_timeline(burst.end, window.start, window.source_in);
            let clipped_start = window.start.max(start);
            let clipped_end = window.end.min(end);
            (clipped_end - clipped_start >= MIN_SFX_CLIP && burst.key_count >= 2).then_some(
                TypingSfxBurst {
                    start: clipped_start,
                    end: clipped_end,
                    ..*burst
                },
            )
        })
        .collect();
    let has_clicks = !click_hits.is_empty();
    let has_typing = !typing.is_empty();
    if !has_clicks && !has_typing {
        return sfx_result(next, 0, 0, removed, true);
    }
    for (has, id, name) in [
        (has_clicks, SFX_TRACK_ID, SFX_TRACK_NAME),
        (has_typing, SFX_KEYS_TRACK_ID, SFX_KEYS_TRACK_NAME),
    ] {
        if has {
            ensure_sfx_track(&mut next, id, name);
        }
    }
    let click_track = find_sfx_track(&next, SFX_TRACK_ID, SFX_TRACK_NAME);
    let keys_track = find_sfx_track(&next, SFX_KEYS_TRACK_ID, SFX_KEYS_TRACK_NAME);
    if (has_clicks && click_track.is_none_or(|track| track.locked))
        || (has_typing && keys_track.is_none_or(|track| track.locked))
    {
        return sfx_result(next, 0, 0, removed, false);
    }
    let click_track_id = click_track.map(|track| track.id.clone());
    let keys_track_id = keys_track.map(|track| track.id.clone());
    let click_clips: Vec<Clip> = click_hits
        .iter()
        .enumerate()
        .map(|(index, (at, gain))| {
            sfx_clip(
                format!("sfx-click-{clip_id}-{index}"),
                "Click".to_owned(),
                *at,
                SFX_CLICK_SECONDS.min(window.end - *at),
                SFX_CLICK_ASSET_ID,
                0.0,
                *gain,
            )
        })
        .collect();
    let mut typing_clips: Vec<Clip> = Vec::new();
    let max_chunk = (SFX_TYPING_BED_SECONDS - 0.15).max(MIN_SFX_CLIP);
    for (burst_index, burst) in typing.iter().enumerate() {
        let mut cursor = burst.start;
        let mut chunk = 0_u32;
        while cursor < burst.end - 1e-6 {
            let duration = (burst.end - cursor).min(max_chunk);
            let room = (SFX_TYPING_BED_SECONDS - duration).max(0.0);
            let source_in = if room <= 0.0 {
                0.0
            } else {
                (burst.source_in + f64::from(chunk) * 0.83) % room
            };
            typing_clips.push(sfx_clip(
                format!("sfx-keys-{clip_id}-{burst_index}-{chunk}"),
                format!("Typing · {} keys", burst.key_count),
                cursor,
                duration,
                SFX_TYPING_ASSET_ID,
                source_in,
                burst.gain,
            ));
            cursor += duration;
            chunk += 1;
        }
    }
    for track in &mut next.tracks {
        for (id, clips) in [
            (&click_track_id, &click_clips),
            (&keys_track_id, &typing_clips),
        ] {
            if Some(&track.id) == id.as_ref() && !clips.is_empty() {
                track.clips.extend(clips.iter().cloned());
                track.clips.sort_by(|a, b| a.start.total_cmp(&b.start));
            }
        }
    }
    sfx_result(next, click_clips.len(), typing.len(), removed, true)
}
/// Removes every generated SFX clip for a clip (manual clips untouched).
pub fn clear_sfx_for_clip(project: &ezdit_model::Project, clip_id: &str) -> SfxGenerateResult {
    let mut next = project.clone();
    let removed = strip_generated_sfx(&mut next, clip_id);
    sfx_result(next, 0, 0, removed, true)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::test_support::{
        achk, assert_case, case, cases, clip_with_window, make_track, move_event, press, telemetry,
        typed_events, value_of,
    };
    use ezdit_core::ProjectId;
    use ezdit_model::{Project, TrackKind};
    use serde_json::Value;
    fn down(t: f64, button: MouseButton) -> TelemetryEvent {
        press(t, 0.5, 0.5, button, true)
    }
    fn up(t: f64, button: MouseButton) -> TelemetryEvent {
        press(t, 0.5, 0.5, button, false)
    }
    fn click_events() -> Vec<TelemetryEvent> {
        use MouseButton::Left;
        vec![
            move_event(0.5, 0.5, 0.5),
            down(1.0, Left),
            down(1.02, Left),
            up(1.08, Left),
            up(1.1, Left),
            down(1.5, Left),
            up(1.58, Left),
        ]
    }
    #[test]
    fn sfx_plans_mapping_and_apply_cases() {
        let fixture = cases("autoedit-sfx");
        let keys = case(&fixture, "keys");
        let input = keys["input"].as_array().expect("input array");
        let actual: Vec<Value> = input
            .iter()
            .map(|v| Value::Bool(is_typing_sound_key(v.as_str().unwrap_or_default())))
            .collect();
        achk! { Value::Array(actual), &keys["output"], "keys" };
        let expected = &case(&fixture, "planSfx")["output"];
        let plan = plan_sfx(&telemetry(click_events()), &SfxPlanOptions::default());
        achk! { value_of(&plan), &expected["clicks"], "clicks" };
        // Fixture typed/split cases describe the typing planner, now opt-in.
        let typing_options = SfxPlanOptions {
            include_typing: true,
            ..SfxPlanOptions::default()
        };
        let typed_track = telemetry(typed_events("hi you", 2.0, 0.15));
        let typed = plan_sfx(&typed_track, &typing_options);
        achk! { value_of(&typed), &expected["typed"], "typed" };
        let mut split_events = typed_events("hi you", 2.0, 0.15);
        split_events.extend(typed_events("hi you", 6.0, 0.15));
        let split = plan_sfx(&telemetry(split_events), &typing_options);
        achk! { value_of(&split), &expected["split"], "split" };
        // Typing beds are off by default; clicks stay, opt-in restores beds.
        assert!(!SfxPlanOptions::default().include_typing);
        let mut events = click_events();
        events.extend(typed_events("hi you", 2.0, 0.15));
        let combined = telemetry(events);
        let default_plan = plan_sfx(&combined, &SfxPlanOptions::default());
        assert!(!default_plan.clicks.is_empty(), "click SFX stays on");
        assert!(
            default_plan.bursts.is_empty(),
            "typing beds off by default: {:?}",
            default_plan.bursts
        );
        let typing_plan = plan_sfx(&combined, &typing_options);
        assert_eq!(typing_plan.clicks, default_plan.clicks);
        assert!(
            !typing_plan.bursts.is_empty(),
            "opt-in restores typing beds"
        );
        let mapping = &case(&fixture, "mapping")["output"];
        let mapped: Vec<f64> = [0.0, 1.0, 2.0]
            .iter()
            .map(|t| source_time_to_timeline(*t, 5.0, 2.0))
            .collect();
        achk! { value_of(&mapped), &mapping["sourceToTimeline"], "sourceToTimeline" };
        let visible = [
            source_interval_visible(0.0, 1.0, 5.0, 10.0, 2.0),
            source_interval_visible(9.0, 12.0, 5.0, 10.0, 2.0),
        ];
        achk! { value_of(&visible), &mapping["visible"], "visible" };
        fn generate_project() -> Project {
            let mut project = Project::blank(ProjectId::from("project"), "Project");
            let clip = clip_with_window(5.0, 2.0, 10.0);
            let video = make_track("track-video", TrackKind::Video, "track-video", vec![clip]);
            let mic = make_track("track-mic", TrackKind::Audio, "track-mic", vec![]);
            project.tracks = vec![video, mic];
            project
        }
        let fixture = cases("editor-keys-generate");
        let expected = &case(&fixture, "applySfxFromTelemetry")["output"];
        let project = generate_project();
        use MouseButton::{Left, Right};
        let clicks = telemetry(vec![
            down(3.0, Left),
            up(3.08, Left),
            down(8.0, Right),
            up(8.08, Right),
        ]);
        let opts = SfxPlanOptions::default();
        let result = apply_sfx_from_telemetry(&project, "clip-screen", &clicks, &opts, true);
        assert_eq!(
            (result.clicks, result.bursts, result.removed, result.ok),
            (2, 0, 0, true)
        );
        let track_ids: Vec<String> = result
            .project
            .tracks
            .iter()
            .map(|t| t.id.as_str().to_owned())
            .collect();
        achk! { value_of(&track_ids), &expected["trackIds"], "trackIds" };
        let sfx_track = result
            .project
            .tracks
            .iter()
            .find(|track| track.id.as_str() == SFX_TRACK_ID)
            .expect("sfx track");
        achk! { value_of(sfx_track), &expected["sfxTrack"], "sfxTrack" };
        let cleared = clear_sfx_for_clip(&result.project, "clip-screen");
        assert_eq!(cleared.removed, 2);
        assert!(
            !cleared
                .project
                .tracks
                .iter()
                .any(|track| track.id.as_str() == SFX_TRACK_ID && !track.clips.is_empty())
        );
    }
}
