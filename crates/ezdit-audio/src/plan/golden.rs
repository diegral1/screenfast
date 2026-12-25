//! Golden fixture tests for the pure audio planner (repository `1e-6` tolerance).
use super::{audio_math::*, chunks::*, envelope::*, mix::*, schedule::*};
use crate::test_support::{clip, placed, project, track};
use ezdit_core::{AssetId, ClipId};
use ezdit_model::{ClipKind, Project, TrackKind};
use serde_json::{Value, json};
const TOLERANCE: f64 = 1e-6;
fn fixture(name: &str) -> Value {
    let path = format!(
        "{}/../../fixtures/golden/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("read golden fixture"))
        .expect("parse golden fixture")
}
fn case<'a>(fixture: &'a Value, name: &str) -> &'a Value {
    fixture
        .as_array()
        .expect("fixture array")
        .iter()
        .find(|e| e["name"] == name)
        .expect("golden case")
}
fn assert_close(expected: &Value, actual: &Value, path: &str) {
    match (expected, actual) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().expect("f64"), b.as_f64().expect("f64"));
            assert!((a - b).abs() <= TOLERANCE, "{path}: expected {a}, got {b}");
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path}: array length");
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                assert_close(x, y, &format!("{path}[{i}]"));
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            for (key, value) in a {
                assert_close(
                    value,
                    b.get(key)
                        .unwrap_or_else(|| panic!("{path}.{key}: missing key")),
                    &format!("{path}.{key}"),
                );
            }
            for key in b.keys() {
                assert!(a.contains_key(key), "{path}.{key}: unexpected key");
            }
        }
        _ => assert_eq!(expected, actual, "{path}: value mismatch"),
    }
}
fn to_value<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("serialize")
}
fn check(golden: &Value, case_name: &str, actual: Value) {
    assert_close(&case(golden, case_name)["output"], &actual, case_name);
}
fn audio_project() -> Project {
    let mut still = placed("still", ClipKind::Image, "asset-still", 4.0, 1.0, 0.0);
    still.media_id = None;
    let mut narration = placed(
        "narration",
        ClipKind::Audio,
        "asset-narration",
        2.0,
        8.0,
        1.0,
    );
    (narration.fade_in, narration.fade_out) = (0.5, 0.5);
    let mut muted = placed("muted", ClipKind::Audio, "asset-muted", 10.0, 1.0, 0.0);
    muted.muted = true;
    let mut audio = track("audio", TrackKind::Audio, vec![narration, muted]);
    audio
        .extra
        .insert("volume".to_owned(), Value::from(0.5_f64));
    let mut muted_track = track(
        "muted-track",
        TrackKind::Audio,
        vec![clip("ignored", ClipKind::Audio)],
    );
    muted_track.muted = true;
    let solo_clip = placed(
        "solo-clip",
        ClipKind::Audio,
        "asset-solo-clip",
        0.0,
        2.0,
        0.0,
    );
    let mut solo = track("solo", TrackKind::Audio, vec![solo_clip]);
    solo.extra.insert("solo".to_owned(), Value::Bool(true));
    let screen = placed("screen", ClipKind::Screen, "asset-screen", 0.0, 4.0, 0.0);
    project(vec![
        track("video", TrackKind::Video, vec![screen, still]),
        audio,
        muted_track,
        solo,
    ])
}
fn placement() -> AudioPlacement {
    let clip = placed("clip", ClipKind::Audio, "asset", 0.0, 1.0, 0.0);
    collect_audio_placements(
        &project(vec![track("track", TrackKind::Audio, vec![clip])]),
        None,
    )
    .remove(0)
}
fn pcm(channels: Vec<Vec<f32>>, sample_rate: f64, start: f64) -> PcmWindow {
    PcmWindow {
        channels,
        sample_rate,
        start,
    }
}
fn decoded(value: f32, duration: f64, sample_rate: f64, channels: usize) -> DecodedAudio {
    let frames = (duration * sample_rate).ceil() as usize;
    DecodedAudio {
        sample_rate,
        channels: vec![vec![value; frames]; channels],
    }
}
fn summarize_chunk(chunk: &super::chunks::AudioChunk) -> Value {
    let pick = |values: &[f32]| values.iter().map(|v| f64::from(*v)).collect::<Vec<_>>();
    let channels: Vec<Value> = chunk
        .channels
        .iter()
        .map(|channel| {
            let (min, max) = channel.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| (lo.min(v), hi.max(v)));
            json!({ "length": channel.len(), "first": pick(&channel[..channel.len().min(4)]),
                "last": pick(&channel[channel.len().saturating_sub(4)..]), "min": f64::from(min), "max": f64::from(max) })
        })
        .collect();
    json!({ "index": chunk.index, "startFrame": chunk.start_frame, "endFrame": chunk.end_frame,
        "frames": chunk.frames, "timestamp": chunk.timestamp, "duration": chunk.duration, "sampleRate": chunk.sample_rate, "channels": channels })
}
fn run_mix(
    out: &mut [Vec<f32>],
    placement: &AudioPlacement,
    source: &PcmWindow,
    out_start_frame: f64,
    sample_rate: f64,
    timeline_start: f64,
    master_gain: Option<f64>,
) -> Value {
    let options = MixWindowOptions {
        out_start_frame,
        sample_rate,
        timeline_start,
        placement,
        source,
        master_gain,
    };
    mix_audio_window(out, &options);
    to_value(
        &out.iter()
            .map(|row| row.iter().map(|v| f64::from(*v)).collect::<Vec<_>>())
            .collect::<Vec<_>>(),
    )
}
fn collect_chunks(project: &Project) -> Vec<Value> {
    let settings = MixdownSettings {
        sample_rate: Some(8000.0),
        channels: Some(2),
        chunk_seconds: Some(0.25),
        decode_seconds: Some(0.5),
        master_volume: Some(0.5),
        ..MixdownSettings::default()
    };
    let mut load =
        |_asset: &AssetId, _start: f64, _end: f64| Ok(Some(decoded(1.0, 1.0, 8000.0, 2)));
    let mut chunks = Vec::new();
    let report = render_mixdown_chunks(project, &settings, &mut load, &mut |chunk| {
        chunks.push(summarize_chunk(&chunk))
    })
    .expect("mixdown");
    assert_eq!(report.chunks as usize, chunks.len());
    chunks
}
fn golden_rows(golden: &Value, name: &str, key: &str) -> Vec<Value> {
    case(golden, name)[key].as_array().expect("array").clone()
}
fn nums(input: &Value) -> Vec<f64> {
    input
        .as_array()
        .expect("tuple")
        .iter()
        .map(|v| v.as_f64().expect("number"))
        .collect()
}
#[test]
fn audio_golden_cases() {
    {
        let golden = fixture("audio-envelope");
        let project = audio_project();
        let placements = collect_audio_placements(&project, None);
        let range = normalize_audio_range(&project, None);
        let explicit = normalize_audio_range(
            &project,
            Some(super::envelope::AudioRange {
                start: 3.0,
                end: 4.0,
            }),
        );
        check(
            &golden,
            "placements",
            json!({ "placements": placements.iter().map(to_value).collect::<Vec<_>>(),
    "ids": placements.iter().map(|p| p.clip_id.as_str()).collect::<Vec<_>>(), "range": { "start": range.start, "end": range.end }, "rangeExplicit": { "start": explicit.start, "end": explicit.end } }),
        );
        let previous = clip("a", ClipKind::Audio);
        let mut next = clip("b", ClipKind::Audio);
        (next.start, next.crossfade) = (1.5, Some(0.5));
        let mut touching = next.clone();
        (touching.start, touching.crossfade) = (2.0, None);
        check(
            &golden,
            "crossfade",
            json!({ "explicit": audio_crossfade_seconds(&previous, &next), "touching": audio_crossfade_seconds(&previous, &touching) }),
        );
        let mut faded = placement();
        (faded.fade_in, faded.fade_out) = (0.5, 0.5);
        let gains: Vec<f64> = [0.0, 0.25, 0.5, 1.0]
            .iter()
            .map(|t| clip_gain_at(&faded, *t))
            .collect();
        let mut ranged = placement();
        (ranged.end, ranged.source_in) = (2.0, 1.0);
        let wrap = |range: Option<(f64, f64)>| {
            range.map(|(start, end)| json!({ "start": start, "end": end }))
        };
        check(
            &golden,
            "gain",
            json!({ "gains": gains, "sourceRange": wrap(placement_source_range(&ranged, 0.5, 1.5)),
    "outside": wrap(placement_source_range(&ranged, 3.0, 4.0)) }),
        );
    }
    {
        let golden = fixture("audio-schedule");
        let project = audio_project();
        let plan = plan_audio_window(&project, 4.0, 2.0);
        let segment = plan_audio_segment(&project, &ClipId::from("narration"), 4.0, 6.0);
        let export: Vec<Value> = [0.0_f64, 30.0]
            .iter()
            .map(|time| to_value(&plan_audio_window(&project, *time, 0.5)))
            .collect();
        check(
            &golden,
            "window",
            json!({ "plan": to_value(&plan), "segment": segment.as_ref().map(to_value), "exportRange": export }),
        );
        let mut loud = project.tracks[1].clone();
        loud.extra.insert("volume".to_owned(), Value::from(9.0));
        check(
            &golden,
            "keys",
            json!({ "structure": audio_structure_key(&project), "audibility": audio_audibility_key(&project),
    "gain": audio_gain_key(&project), "trackVolume": [track_volume(project.tracks.get(1)), track_volume(None), track_volume(Some(&loud))], "soloed": project.tracks.iter().map(track_soloed).collect::<Vec<_>>() }),
        );
        let placements = collect_audio_placements(&project, None);
        let envelope = placements
            .first()
            .map(|first| build_clip_envelope(first, 0.0, 2.0, f64::NAN))
            .unwrap_or_default();
        let sampled: Vec<f64> = [0.0, 0.25, 0.5, 1.0, 1.5, 2.0]
            .iter()
            .map(|time| sample_gain_envelope(&envelope, *time))
            .collect();
        check(
            &golden,
            "envelope",
            json!({ "envelope": envelope.iter().map(to_value).collect::<Vec<_>>(), "sampled": sampled }),
        );
    }
    {
        let golden = fixture("audio-mix");
        let windows = plan_audio_windows(10.0, 8.0, 4.0)
            .iter()
            .map(to_value)
            .collect::<Vec<_>>();
        check(
            &golden,
            "windows",
            json!({ "windows": windows, "empty": plan_audio_windows(0.0, 48_000.0, 24_000.0) }),
        );
        let mut quiet = placement();
        quiet.volume = 0.5;
        let mut later = placement();
        (later.start, later.end, later.source_in) = (10.0, 12.0, 20.0);
        let actual = json!({
            "mono": run_mix(&mut [vec![0.0; 4], vec![0.0; 4]], &quiet, &pcm(vec![vec![1.0; 4]], 4.0, 0.0), 0.0, 4.0, 0.0, None), "resampled": run_mix(&mut [vec![0.0; 4]], &placement(), &pcm(vec![vec![0.0, 1.0]], 2.0, 0.0), 0.0, 4.0, 0.0, None),
            "later": run_mix(&mut [vec![0.0; 2]], &later, &pcm(vec![vec![0.0, 0.0, 0.0, 1.0]], 2.0, 20.0), 2.0, 2.0, 10.0, None), "master": run_mix(&mut [vec![0.0; 2]], &quiet, &pcm(vec![vec![1.0; 2]], 2.0, 0.0), 0.0, 2.0, 0.0, Some(0.5)),
        });
        check(&golden, "mixAudioWindow", actual);
        let frame_counts: Vec<u64> = [1.0_f64, 0.73, 0.0]
            .iter()
            .map(|d| audio_frame_count(*d, 48_000.0))
            .collect();
        check(
            &golden,
            "frames",
            json!({ "audioFrameCount": frame_counts, "sourceWindowFrames": source_window_frames(0.5, 1.5, 48_000.0),
    "normalizeChunkFrames": [normalize_chunk_frames(0.0, 48_000.0), normalize_chunk_frames(1.0, 48_000.0)] }),
        );
    }
    {
        let golden = fixture("audio-chunks");
        let mut voice = clip("voice", ClipKind::Audio);
        voice.duration = 1.0;
        let proj = project(vec![track("audio", TrackKind::Audio, vec![voice])]);
        check(&golden, "mixdown", Value::Array(collect_chunks(&proj)));
        let silent = project(vec![track("audio", TrackKind::Audio, Vec::new())]);
        check(&golden, "silent", Value::Array(collect_chunks(&silent)));
        let clips = vec![
            placed("screen", ClipKind::Screen, "asset-screen", 0.0, 4.0, 0.0),
            placed("cam", ClipKind::Webcam, "asset-cam", 4.0, 4.0, 0.0),
            placed("still", ClipKind::Image, "asset-still", 8.0, 2.0, 0.0),
        ];
        let screen_project = project(vec![track("video", TrackKind::Video, clips)]);
        let plan = plan_audio_window(&screen_project, 0.0, 9.0);
        let planned_ids: Vec<&str> = plan.clips.iter().map(|c| c.clip_id.as_str()).collect();
        assert!(
            planned_ids.contains(&"screen")
                && planned_ids.contains(&"cam")
                && !planned_ids.contains(&"still"),
            "{planned_ids:?}"
        );
        assert!(!collect_chunks(&screen_project).is_empty());
    }
    {
        let golden = fixture("media-audioMath");
        for (input, want) in golden_rows(&golden, "planAudioRange", "input")
            .iter()
            .zip(golden_rows(&golden, "planAudioRange", "output"))
        {
            let (v, raw) = (nums(input), input.as_array().expect("tuple"));
            let opt = |i: usize| raw.get(i).and_then(Value::as_f64);
            assert_close(
                &want,
                &to_value(&plan_audio_range(v[0], v[1], opt(2), opt(3))),
                "planAudioRange",
            );
        }
        for (input, want) in golden_rows(&golden, "placeAudioChunk", "input")
            .iter()
            .zip(golden_rows(&golden, "placeAudioChunk", "output"))
        {
            let v = nums(input);
            let actual = place_audio_chunk(v[0], v[1] as u64, v[2], v[3] as u64, v[4] as u64)
                .map(|x| to_value(&x))
                .unwrap_or(Value::Null);
            assert_close(&want, &actual, "placeAudioChunk");
        }
        for (input, want) in golden_rows(&golden, "estimateAudioBytes", "input")
            .iter()
            .zip(golden_rows(&golden, "estimateAudioBytes", "output"))
        {
            let v = nums(input);
            assert_close(
                &want,
                &Value::from(estimate_audio_bytes(v[0], v[1], v[2])),
                "estimateAudioBytes",
            );
        }
    }
}
