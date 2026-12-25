//! Headless parity tests: every feature in `docs/PRODUCT.md`, exercised through the same public
//! APIs the desktop shell calls.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use ezdit_app::flows;
use ezdit_app::media::recording_import::{TakeFile, import_recording};
use ezdit_app::preview::gesture::{Gesture, GestureContext};
use ezdit_app::projects::library::{DemoLibrary, ProjectProvider};
use ezdit_app::projects::menu::{self, ProjectAction, ProjectOutcome};
use ezdit_app::recorder::hud;
use ezdit_app::recorder::state::{
    HudMode, Msg, Platform, Recorder, RecorderPreferences, SourceChoice, SurfaceItem,
};
use ezdit_autoedit::{
    ClickEffectOptions, CursorBlurOptions, CursorOptions, CursorOverlay, CursorOverlayOptions,
    ReframeOptions, build_click_effects, build_cursor_path, cursor_appearance_size, plan_auto_zoom,
    plan_reframe,
};
use ezdit_capture::{AssetKind, CaptureSurface, PanelMode, RecordedAsset, RecordingResult};
use ezdit_core::{
    ClipId, CursorShape, MouseButton, Point, Size, TelemetryEvent, TelemetrySource, TelemetryTrack,
    Viewport,
};
use ezdit_editor::preview_gestures::{Camera, ResizeHandle};
use ezdit_export::{
    ExportAspect, ExportFormat, ExportQuality, ExportSettings, ReframeChoice, export_filename,
    plan_export,
};
use ezdit_model::{
    Background, BackgroundType, Caption, CaptionWord, Clip, ClipFades, ClipKind, ClipPatch, Extra,
    GradientPreset, MaskShape, MediaKind, Project, ProjectId, Store, Track, TrackId, TrackKind,
    Transform, ZoomFocus, ZoomSegment,
};
use ezdit_scene::{
    BuildSceneOptions, build_scene, crossfade_duration, find_scene_layer, mask_kind_index,
};
use ezdit_storage::{Bundle, ProjectBundle};
use rune::{Env, Runtime};
use std::sync::Arc;
fn clip(id: &str, kind: ClipKind, start: f64, duration: f64) -> Clip {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": id, "kind": kind, "start": start, "duration": duration,
        "mediaId": format!("asset-{id}"),
        "transform": {"x": 0, "y": 0, "width": 0, "height": 0, "scale": 1, "rotation": 0, "opacity": 1, "radius": 0}
    }))
    .expect("clip")
}
fn track(id: &str, kind: TrackKind, clips: Vec<Clip>) -> Track {
    serde_json::from_value(serde_json::json!({
        "id": id, "kind": kind, "name": id, "clips": clips
    }))
    .expect("track")
}
fn project_with(tracks: Vec<Track>) -> Arc<Project> {
    let mut project = Project::blank(ProjectId::from("qa"), "QA");
    project.tracks = tracks;
    Arc::new(project)
}
fn telemetry(events: Vec<TelemetryEvent>) -> TelemetryTrack {
    let mut track = TelemetryTrack::new(TelemetrySource::Companion, 1920, 1080);
    track.events = events;
    track
}
fn mv(t: f64, x: f64, y: f64) -> TelemetryEvent {
    TelemetryEvent::Move { t, x, y }
}
fn btn(t: f64, x: f64, y: f64, down: bool) -> TelemetryEvent {
    let button = MouseButton::Left;
    if down {
        TelemetryEvent::Down { t, x, y, button }
    } else {
        TelemetryEvent::Up { t, x, y, button }
    }
}
fn key(t: f64, ch: &str, code: &str, ctrl: bool, down: bool) -> TelemetryEvent {
    TelemetryEvent::Key {
        t,
        key: ch.to_owned(),
        code: code.to_owned(),
        modifiers: ezdit_core::KeyModifiers {
            ctrl,
            ..ezdit_core::KeyModifiers::default()
        },
        down,
    }
}
fn word(text: &str, start: f64, end: f64) -> CaptionWord {
    CaptionWord {
        text: text.to_owned(),
        start,
        end,
    }
}
fn zoom(id: &str, start: f64, end: f64, scale: f64) -> ZoomSegment {
    ZoomSegment {
        id: ezdit_core::ZoomId::from(id),
        start,
        end,
        scale,
        focus: ZoomFocus::default(),
        spotlight: None,
        ease: None,
        effect: None,
        ramp_in: None,
        ramp_out: None,
        clicks: None,
        focus_width: None,
        focus_height: None,
        extra: Extra::new(),
    }
}
fn click_track() -> TelemetryTrack {
    telemetry(vec![
        mv(0.5, 0.20, 0.20),
        btn(1.0, 0.30, 0.32, true),
        btn(1.04, 0.30, 0.32, false),
        btn(1.4, 0.32, 0.33, true),
        btn(1.44, 0.32, 0.33, false),
        key(2.0, "s", "KeyS", true, true),
        key(2.06, "s", "KeyS", true, false),
        mv(4.0, 0.72, 0.68),
        btn(5.0, 0.74, 0.70, true),
        btn(5.04, 0.74, 0.70, false),
    ])
}
fn recorded(kind: AssetKind, id: &str) -> RecordedAsset {
    RecordedAsset {
        start_offset: 0.0,
        id: id.to_owned(),
        kind,
        mime_type: "video/mp4".to_owned(),
        file_name: format!("{id}.mp4"),
        bytes: 1_024,
        duration: 6.0,
        width: matches!(kind, AssetKind::Screen | AssetKind::Webcam).then_some(1920),
        height: matches!(kind, AssetKind::Screen | AssetKind::Webcam).then_some(1080),
        has_audio: false,
    }
}
fn take() -> RecordingResult {
    RecordingResult {
        id: "take".to_owned(),
        started_at: 0,
        duration: 6.0,
        surface: CaptureSurface::Monitor,
        panel_mode: PanelMode::Overlay,
        screen: recorded(AssetKind::Screen, "take-screen"),
        webcam: Some(recorded(AssetKind::Webcam, "take-webcam")),
        mic: Some(recorded(AssetKind::Mic, "take-mic")),
        system_audio: Some(recorded(AssetKind::SystemAudio, "take-system")),
        telemetry: click_track(),
        telemetry_file: None,
        pip_rects: Vec::new(),
        warnings: Vec::new(),
    }
}
fn imported_take() -> ezdit_app::media::RecordingImport {
    import_recording(&take(), |asset| TakeFile::Ready {
        path: std::path::PathBuf::from(format!("/recordings/{}.mp4", asset.id)),
        fingerprint: format!("sha256-{}", asset.id),
    })
}
#[test]
fn recording_sources_land_as_independently_editable_clips() {
    let take = imported_take();
    assert_eq!(take.ready.len(), 4, "screen, webcam, mic and system audio");
    let mut store = Store::new(ezdit_model::create_empty_project("Record"));
    let result = flows::recording::commit_recording(
        &mut store,
        &take,
        &flows::recording::RecordingFlowOptions::default(),
    );
    assert!(result.screen_clip_id.is_some());
    assert_eq!(result.clips.len(), 4);
    // Both the 1.0s/1.4s cluster and the deliberate parked-cursor click at 5s zoom.
    assert_eq!(result.auto_zoom_added, 2);
    assert!(result.keystrokes_added > 0);
    assert_eq!(store.history_len(), 1);
    let clips: Vec<_> = store.project().clips().collect();
    assert!(clips.len() >= 4);
    let n = |kind: ClipKind| clips.iter().filter(|c| c.kind == kind).count();
    assert_eq!((n(ClipKind::Screen), n(ClipKind::Webcam)), (1, 1));
    let audio_n = clips
        .iter()
        .filter(|c| {
            c.kind == ClipKind::Audio
                && c.media_id
                    .as_ref()
                    .is_some_and(|id| id.as_str().starts_with("take-"))
        })
        .count();
    assert_eq!(audio_n, 2);
    let screen = clips.iter().find(|c| c.kind == ClipKind::Screen).unwrap();
    assert!(screen.effects.cursor, "the captured cursor is replaced");
    assert_eq!(
        screen.media_id.as_ref().map(|id| id.as_str()),
        Some("take-screen")
    );
    assert!(store.undo());
    assert_eq!(store.project().clips().count(), 0, "undo removes the take");
}
#[test]
fn a_missing_source_warns_without_losing_the_rest_of_the_take() {
    let result = take();
    let take = import_recording(&result, |asset| {
        if asset.kind == AssetKind::Webcam {
            TakeFile::Failed
        } else {
            TakeFile::Ready {
                path: std::path::PathBuf::from("ok.mp4"),
                fingerprint: "fp".to_owned(),
            }
        }
    });
    let warning = take.warning().expect("a readable warning");
    assert!(
        warning.contains("camera") && warning.contains("rest of the take"),
        "{warning}"
    );
    let project = ezdit_model::create_empty_project("Partial");
    let result = flows::recording::record_take(
        &project,
        &take,
        &flows::recording::RecordingFlowOptions::default(),
    );
    assert_eq!(result.clips.len(), 3, "screen and both audio sources land");
    assert!(result.warning.is_some());
}
#[test]
fn hud_placement_follows_the_platform_limits() {
    for (platform, mode, excluded) in [
        (Platform::Windows, HudMode::Floating, true),
        (Platform::MacOs, HudMode::Floating, true),
        (Platform::LinuxX11, HudMode::CollapsedDot, false),
        (Platform::LinuxWayland, HudMode::CollapsedDot, false),
    ] {
        assert_eq!(ezdit_app::recorder::state::hud_mode(platform, true), mode);
        assert_eq!(platform.excludes_hud_from_capture(), excluded);
        assert!(!mode.explanation().is_empty());
    }
    let (x, y) = hud::position(((0.0, 0.0), (1920.0, 1080.0)), (180, 48), 16.0);
    assert_eq!((x, y), (1920 - 180 - 16, 1080 - 48 - 16));
}
#[test]
fn recorder_settings_build_a_complete_capture_request() {
    let mut recorder = Recorder::new(RecorderPreferences::default(), Platform::LinuxWayland);
    assert_eq!(recorder.hud_mode, HudMode::CollapsedDot);
    assert!(recorder.can_start(), "screen capture is automatic");
    recorder
        .surfaces
        .push(SurfaceItem::screen("screen-1", "Display 1", 1920, 1080));
    recorder.apply(Msg::SelectSurface("screen-1".to_owned()));
    recorder.preferences.camera = SourceChoice::Default;
    recorder.preferences.microphone = SourceChoice::Default;
    assert!(recorder.can_start());
    assert_eq!(recorder.selected_surface.as_deref(), Some("screen-1"));
    let options = recorder.recording_options();
    assert!(options.webcam && options.mic && options.system_audio);
    assert_eq!(options.surface_id.as_deref(), Some("screen-1"));
    assert!(options.telemetry, "input telemetry is on for auto-edit");
}
#[test]
fn recorder_phone_sources_build_shared_capture_options() {
    let mut recorder = Recorder::new(RecorderPreferences::default(), Platform::LinuxWayland);
    // Phone mic only: webcam stays off, the mic id is the virtual phone microphone.
    recorder.apply(Msg::SetMicrophone(SourceChoice::Device {
        id: ezdit_capture::PHONE_MIC_DEVICE_ID.to_owned(),
        label: ezdit_capture::PHONE_MIC_LABEL.to_owned(),
    }));
    let options = recorder.recording_options();
    assert!(options.mic && !options.webcam);
    assert_eq!(
        options.mic_device_id.as_deref(),
        Some(ezdit_capture::PHONE_MIC_DEVICE_ID)
    );
    // Phone cam + phone mic together over the one phone connection.
    recorder.apply(Msg::SetCamera(SourceChoice::Device {
        id: ezdit_capture::PHONE_CAMERA_DEVICE_ID.to_owned(),
        label: ezdit_capture::PHONE_CAMERA_LABEL.to_owned(),
    }));
    let options = recorder.recording_options();
    assert!(options.webcam && options.mic);
    assert_eq!(
        options.cam_device_id.as_deref(),
        Some(ezdit_capture::PHONE_CAMERA_DEVICE_ID)
    );
    assert_eq!(
        options.mic_device_id.as_deref(),
        Some(ezdit_capture::PHONE_MIC_DEVICE_ID)
    );
    // Turning the camera back off keeps the phone microphone pick.
    recorder.apply(Msg::SetCamera(SourceChoice::Off));
    let options = recorder.recording_options();
    assert!(!options.webcam && options.mic);
    assert_eq!(
        options.mic_device_id.as_deref(),
        Some(ezdit_capture::PHONE_MIC_DEVICE_ID)
    );
}
#[test]
fn clicks_generate_editable_zooms_but_pointer_moves_do_not() {
    let options = ezdit_autoedit::AutoZoomOptions {
        end_time: Some(6.0),
        ..ezdit_autoedit::AutoZoomOptions::default()
    };
    let plan = plan_auto_zoom(&click_track(), &options);
    // The 1.0s/1.4s cluster becomes one shot, and the lone 5s click earns its
    // own shot: the cursor was parked at the click point for a second before
    // pressing, which counts as a deliberate settle-at-click.
    assert_eq!(plan.segments.len(), 2, "one scored shot per click cluster");
    assert!(
        !plan.keyframes.is_empty(),
        "preview and export share a camera"
    );
    for segment in &plan.segments {
        assert!(segment.start < segment.end && segment.scale > 1.0);
        assert!(segment.start >= 0.0 && segment.end <= 6.0);
    }
    assert!(plan.keyframes.iter().any(|frame| frame.scale > 1.0));
    let moves_only = telemetry(vec![mv(0.2, 0.2, 0.2), mv(0.8, 0.8, 0.8)]);
    assert!(plan_auto_zoom(&moves_only, &options).segments.is_empty());
}
#[test]
fn zooms_can_be_edited_and_deleted_like_any_other_document_data() {
    let mut project = ezdit_model::create_demo_project();
    project.zooms = None;
    let mut store = Store::new(project);
    let mut zoom = zoom("zoom-1", 1.0, 3.0, 1.5);
    zoom.clicks = Some(2);
    let zooms = vec![zoom];
    assert!(store.execute(
        "Add zoom",
        Box::new(move |project| {
            project.zooms = Some(zooms);
            true
        })
    ));
    assert_eq!(store.project().zooms.as_deref().unwrap().len(), 1);
    assert!(store.undo());
    assert!(store.project().zooms.is_none());
}
#[test]
fn cursor_style_size_and_motion_blur_are_configurable() {
    let track = click_track();
    let options = CursorOverlayOptions {
        style: ezdit_model::CursorStyle::Soft,
        size: 1.6,
        ripple: 0.8,
        ..CursorOverlayOptions::default()
    };
    let mut overlay = CursorOverlay::new(&track, &options);
    let sample = overlay.sample(1.02);
    assert!(sample.visible && sample.ripple_active);
    assert_eq!(sample.style, ezdit_model::CursorStyle::Soft);
    let large = cursor_appearance_size(CursorShape::Arrow, 1.6);
    assert!(large > cursor_appearance_size(CursorShape::Arrow, 0.8));
    let path = build_cursor_path(&track, &CursorOptions::default());
    let blurred = ezdit_autoedit::cursor_motion_blur(
        &path,
        1.0,
        &CursorBlurOptions {
            threshold: 0.01,
            ..CursorBlurOptions::default()
        },
    );
    assert!(blurred.active && !sample.blur_length.is_nan());
}
#[test]
fn click_effects_are_built_from_real_press_and_release_pairs() {
    let effects = build_click_effects(&click_track(), &ClickEffectOptions::default());
    assert_eq!(effects.len(), 3, "every click has one effect");
    assert_eq!((effects[0].x, effects[2].y), (0.30, 0.70));
}
#[test]
fn every_supported_background_type_reaches_the_compositor() {
    let project = ezdit_model::create_demo_project();
    let mut builder = ezdit_scene::SceneBuilder::new(project.canvas.width, project.canvas.height);
    let options = BuildSceneOptions::default();
    for (kind, preset, asset) in [
        (BackgroundType::Gradient, Some(GradientPreset::Aurora), None),
        (BackgroundType::Color, None, None),
        (BackgroundType::Image, None, Some("bg-image")),
        (BackgroundType::Video, None, Some("bg-video")),
    ] {
        let mut next = project.clone();
        next.background = Background {
            kind,
            preset,
            asset_id: asset.map(ezdit_core::AssetId::from),
            duration: (kind == BackgroundType::Video).then_some(2.0),
            padding: Some(0.05),
            ..Background::default()
        };
        let scene = builder.build(&next, 3.0, &options);
        assert_eq!(scene.background.kind, kind);
        if kind == BackgroundType::Gradient {
            assert!(scene.background.preset >= 0, "preset is resolved");
        }
        if kind == BackgroundType::Image || kind == BackgroundType::Video {
            assert!(scene.background.asset_id.is_some());
        }
        if kind == BackgroundType::Video {
            assert!((scene.background.source_time - 1.0).abs() < 1e-9);
        }
    }
}
#[test]
fn the_webcam_is_a_separate_masked_layer_with_a_shadow() {
    let project = ezdit_model::create_demo_project();
    let scene = build_scene(&project, 1.0, &BuildSceneOptions::default());
    assert_eq!(scene.active_layers().len(), 2, "screen + webcam");
    let webcam = find_scene_layer(&scene, &ClipId::from("clip-webcam")).expect("webcam layer");
    let screen = find_scene_layer(&scene, &ClipId::from("clip-screen")).expect("screen layer");
    assert_eq!(webcam.mask_kind, mask_kind_index(MaskShape::Circle));
    assert!(webcam.shadow_opacity > 0.0 && webcam.width < screen.width);
    assert_eq!(
        webcam.border_width, 0.0,
        "webcam layers never draw a border"
    );
}
#[test]
fn webcam_background_removal_is_toggled_per_clip() {
    let project = ezdit_model::create_demo_project();
    let arc = Arc::new(project);
    let mut effects = arc.find_clip(&ClipId::from("clip-webcam")).unwrap().effects;
    effects.matte = Some(true);
    effects.matte_softness = Some(0.6);
    let edited = ezdit_model::update_clip(
        &arc,
        &ClipId::from("clip-webcam"),
        ClipPatch {
            effects: Some(effects),
            ..ClipPatch::default()
        },
    );
    let webcam = edited.find_clip(&ClipId::from("clip-webcam")).unwrap();
    assert!(flows::matte::needs_matte(webcam));
    assert!(
        !flows::matte::needs_matte(edited.find_clip(&ClipId::from("clip-screen")).unwrap()),
        "the matte stays per clip"
    );
    let scene = build_scene(&edited, 1.0, &BuildSceneOptions::default());
    let layer = find_scene_layer(&scene, &ClipId::from("clip-webcam")).unwrap();
    assert!(layer.matte, "the compositor receives the matte flag");
    assert!((layer.matte_softness - 0.6).abs() < 1e-9);
}
#[test]
fn captions_keep_word_timing_and_edit_split_and_merge() {
    let words = vec![
        word("Hello", 0.0, 0.3),
        word("there", 0.35, 0.7),
        word("world.", 0.75, 1.1),
        word("New", 2.0, 2.3),
        word("sentence", 2.35, 2.9),
    ];
    let captions = ezdit_ml::layout_captions(&words, &ezdit_ml::CaptionLayoutOptions::default());
    assert_eq!(captions.len(), 2, "a long pause starts a new caption");
    assert_eq!(captions[0].words.len(), 3);
    assert!(captions[0].text.contains("Hello"));
    let first = captions[0].clone();
    let split = ezdit_ml::split_caption(&first, 0.55);
    assert_eq!(split.len(), 2);
    assert_eq!((split[0].start, split[1].end), (first.start, first.end));
    assert_eq!(
        split[0].words.len() + split[1].words.len(),
        first.words.len()
    );
    let merged = ezdit_ml::merge_captions(&split[0], &split[1]);
    assert_eq!(
        (merged.words.len(), merged.start, merged.end),
        (first.words.len(), first.start, first.end)
    );
    let edited = ezdit_ml::edit_caption_text(&first, "Hello brave world");
    assert_eq!(
        (edited.id, edited.start, edited.end),
        (first.id, first.start, first.end)
    );
    assert_eq!(edited.words.len(), 3, "editing never moves the block");
}
#[test]
fn generated_captions_commit_as_one_undo_entry() {
    let mut store = Store::new(ezdit_model::create_demo_project());
    let captions: Vec<Caption> = ezdit_ml::layout_captions(
        &[word("One", 0.0, 0.4), word("take", 0.45, 0.8)],
        &ezdit_ml::CaptionLayoutOptions::default(),
    );
    assert!(flows::captions::apply_to_store(
        &mut store,
        captions.clone()
    ));
    assert_eq!(store.project().captions, captions);
    assert_eq!(store.history_len(), 1);
    assert!(store.undo());
    assert!(store.project().captions.is_empty());
}
#[test]
fn eight_plus_tracks_keep_video_upward_and_audio_downward() {
    let mut blank = ezdit_model::create_empty_project("Tracks");
    blank.tracks.clear();
    let mut project = Arc::new(blank);
    for _ in 0..8 {
        project = ezdit_model::add_track(&project, TrackKind::Video, None);
    }
    for _ in 0..3 {
        project = ezdit_model::add_track(&project, TrackKind::Audio, None);
    }
    let n = |kind: TrackKind| project.tracks.iter().filter(|t| t.kind == kind).count();
    assert_eq!(
        (
            n(TrackKind::Video),
            n(TrackKind::Audio),
            project.tracks.len()
        ),
        (8, 3, 11)
    );
    let first_audio = project
        .tracks
        .iter()
        .position(|t| t.kind == TrackKind::Audio)
        .unwrap();
    assert!(
        project.tracks[..first_audio]
            .iter()
            .all(|t| t.kind == TrackKind::Video)
    );
    assert!(
        project.tracks[first_audio..]
            .iter()
            .all(|t| t.kind == TrackKind::Audio)
    );
    let mut names: Vec<_> = project.tracks.iter().map(|track| &track.name).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), project.tracks.len(), "track names are unique");
}
#[test]
fn split_trim_fades_and_crossfade_are_pure_ops() {
    let project = project_with(vec![track(
        "video",
        TrackKind::Video,
        vec![clip("a", ClipKind::Video, 0.0, 4.0)],
    )]);
    let split = ezdit_model::split_clip(&project, &ClipId::from("a"), 2.0);
    assert_eq!(split.tracks[0].clips.len(), 2);
    assert_eq!(split.tracks[0].clips[1].start, 2.0);
    assert_eq!(split.tracks[0].clips[1].duration, 2.0);
    let trimmed = ezdit_model::trim_clip(
        &split,
        &split.tracks[0].clips[0].id,
        ezdit_model::TrimEdge::End,
        1.5,
    );
    assert!((trimmed.tracks[0].clips[0].duration - 1.5).abs() < 1e-9);
    let faded = ezdit_model::set_clip_fades(
        &project,
        &ClipId::from("a"),
        ClipFades {
            fade_in: Some(0.5),
            fade_out: Some(0.75),
        },
    );
    let faded_clip = &faded.tracks[0].clips[0];
    assert!((faded_clip.video_fade_in - 0.5).abs() < 1e-9);
    assert!((faded_clip.video_fade_out - 0.75).abs() < 1e-9);
    let adjacent = project_with(vec![track(
        "video",
        TrackKind::Video,
        vec![
            clip("left", ClipKind::Video, 0.0, 2.0),
            clip("right", ClipKind::Video, 2.0, 2.0),
        ],
    )]);
    let crossfaded = ezdit_model::add_crossfade(
        &adjacent,
        &TrackId::from("video"),
        &ClipId::from("left"),
        &ClipId::from("right"),
        0.5,
    );
    let right = &crossfaded.tracks[0].clips[1];
    assert_eq!(right.crossfade, Some(0.5));
    assert!((right.start - 1.5).abs() < 1e-9);
    assert!((crossfaded.duration() - 3.5).abs() < 1e-9);
    assert!((crossfade_duration(&crossfaded.tracks[0].clips[0], right) - 0.5).abs() < 1e-9);
}
#[test]
fn audio_fades_and_crossfades_reach_the_mixdown_plan() {
    let project = project_with(vec![track(
        "audio",
        TrackKind::Audio,
        vec![
            clip("a", ClipKind::Audio, 0.0, 2.0),
            clip("b", ClipKind::Audio, 2.0, 2.0),
        ],
    )]);
    let faded = ezdit_model::set_clip_fades(
        &project,
        &ClipId::from("a"),
        ClipFades {
            fade_in: Some(0.5),
            fade_out: Some(0.25),
        },
    );
    let planned = ezdit_audio::plan_mixdown(&faded);
    assert_eq!(planned.segments.len(), 2);
    let first = &planned.segments[0];
    assert_eq!(first.gain, 1.0);
    assert!(first.envelope.len() >= 4);
    assert!(first.envelope[0].gain.abs() < 1e-6);
    assert!(first.envelope.last().unwrap().gain < 0.1);
    let crossfaded = ezdit_model::add_crossfade(
        &project,
        &TrackId::from("audio"),
        &ClipId::from("a"),
        &ClipId::from("b"),
        0.4,
    );
    let left = &crossfaded.tracks[0].clips[0];
    let right = &crossfaded.tracks[0].clips[1];
    assert!((ezdit_audio::crossfade_seconds(left, right) - 0.4).abs() < 1e-9);
}
#[test]
fn clips_drag_between_tracks_and_volume_clamps() {
    let project = project_with(vec![
        track(
            "video-1",
            TrackKind::Video,
            vec![clip("a", ClipKind::Video, 0.0, 4.0)],
        ),
        track("video-2", TrackKind::Video, Vec::new()),
        track(
            "audio",
            TrackKind::Audio,
            vec![clip("voice", ClipKind::Audio, 0.0, 4.0)],
        ),
    ]);
    let moved = ezdit_model::move_clip(
        &project,
        &ClipId::from("a"),
        &TrackId::from("video-2"),
        1.25,
    );
    assert!(moved.tracks[0].clips.is_empty());
    assert_eq!(moved.tracks[1].clips.len(), 1);
    assert!((moved.tracks[1].clips[0].start - 1.25).abs() < 1e-9);
    let loud = ezdit_model::set_clip_volume(&moved, &ClipId::from("voice"), 4.0);
    assert_eq!(loud.tracks[2].clips[0].volume, 1.0, "gain clamps to 0..1");
    let quiet = ezdit_model::set_clip_volume(&moved, &ClipId::from("voice"), 0.35);
    assert!((quiet.tracks[2].clips[0].volume - 0.35).abs() < 1e-9);
    let audio_faded = ezdit_model::set_clip_fades(
        &quiet,
        &ClipId::from("voice"),
        ClipFades {
            fade_in: Some(0.3),
            fade_out: Some(0.4),
        },
    );
    assert!((audio_faded.tracks[2].clips[0].fade_in - 0.3).abs() < 1e-9);
    assert_eq!(audio_faded.tracks[2].clips[0].video_fade_in, 0.0);
}
#[test]
fn every_edit_is_one_undo_entry_and_history_stops_at_one_hundred() {
    let mut store = Store::new(ezdit_model::create_empty_project("History"));
    for index in 0..120 {
        store.execute(
            "Rename",
            Box::new(move |project| {
                project.name = format!("Take {index}");
                true
            }),
        );
    }
    assert_eq!(store.history_len(), 100);
    let mut undone = 0;
    while store.undo() {
        undone += 1;
    }
    assert_eq!((undone, store.can_undo()), (100, false));
}
#[test]
fn direct_manipulation_locks_aspect_and_commits_one_edit() {
    let context = GestureContext {
        canvas: Size::new(1920.0, 1080.0),
        camera: Camera::centered(1920.0, 1080.0),
        viewport: Viewport::default(),
        safe_area: None,
        targets: Vec::new(),
    };
    let start = Transform {
        x: 100.0,
        y: 100.0,
        width: 400.0,
        height: 300.0,
        ..Transform::default()
    };
    let gesture = Gesture::resize_clip(
        &context,
        Point::new(500.0, 400.0),
        ClipId::from("clip"),
        start,
        ResizeHandle::Se,
    );
    let update = gesture.update(Point::new(700.0, 520.0), true);
    let (_, resized) = &update.transforms[0];
    assert!(
        (resized.height / resized.width - 0.75).abs() < 1e-6,
        "Shift keeps the ratio"
    );
    assert!(resized.width > 400.0);
    let elevated = project_with(vec![track(
        "video",
        TrackKind::Video,
        vec![clip("clip", ClipKind::Video, 0.0, 4.0)],
    )]);
    let mut store = Store::new((*elevated).clone());
    assert!(ezdit_app::preview::apply_transforms(
        &mut store,
        &[(ClipId::from("clip"), *resized)]
    ));
    assert_eq!(store.history_len(), 1);
    assert_eq!(
        store
            .project()
            .find_clip(&ClipId::from("clip"))
            .unwrap()
            .transform,
        *resized
    );
}
#[test]
fn shell_panels_and_overlays_compose_without_dead_ends() {
    let mut runtime = Runtime::new(
        ezdit_app::app::App::new(),
        ezdit_app::app::view,
        (1440.0, 900.0),
        Env::new(true, 1.0),
    );
    runtime.frame(0.0);
    for key in
        "header media-panel options-rail left-panel stage stage/preview timeline timeline/ruler"
            .split(' ')
    {
        assert!(runtime.find(key).is_some(), "{key}");
    }
    assert!(runtime.find("statusbar").is_none());
    runtime.update(|state, _| state.open_export());
    runtime.frame(0.05);
    assert!(runtime.find("dialog/Export video").is_none());
    runtime.update(|state, _| {
        state.store.execute(
            "Add clip",
            Box::new(|project| {
                if let Some(track) = project.tracks.first_mut() {
                    track.clips.push(clip("clip", ClipKind::Screen, 0.0, 5.0));
                    true
                } else {
                    false
                }
            }),
        );
        state.open_export();
    });
    runtime.frame(0.1);
    assert!(runtime.find("dialog/Export video").is_some());
    assert!(runtime.find("export/start").is_some());
    runtime.update(|state, _| {
        state.export_open = false;
        state.export_state.open = false;
        state.palette.open();
    });
    runtime.frame(0.1);
    assert!(runtime.find("palette/input").is_some());
    runtime.update(|state, _| {
        state.palette.close();
        state.toggle_media();
        state.toggle_inspector();
    });
    runtime.frame(0.15);
    assert!(runtime.find("left-panel").is_none() && runtime.find("options-rail").is_some());
    assert!(runtime.find("stage/preview").is_some());
}
#[test]
fn export_plans_a_1080p60_h264_aac_mp4_for_the_whole_project() {
    let mut project = ezdit_model::create_demo_project();
    for track in &mut project.tracks {
        for clip in &mut track.clips {
            clip.media_id = Some(ezdit_core::AssetId::from(format!("asset-{}", clip.id)));
        }
    }
    let settings = ExportSettings {
        resolution: Some(ezdit_export::ExportResolution::P1080),
        fps: Some(60.0),
        format: Some(ExportFormat::Mp4),
        quality: Some(ExportQuality::Best),
        audio: Some(true),
        hardware_acceleration: Some(ezdit_export::ExportHardwarePreference::PreferHardware),
        ..ExportSettings::default()
    };
    let plan = plan_export(&project, &settings).unwrap();
    assert_eq!((plan.width, plan.height), (1920, 1080));
    assert_eq!(plan.fps, 60.0);
    assert_eq!(plan.container, ezdit_export::ExportContainer::Mp4);
    assert!(plan.audio, "the demo has narration and system audio");
    assert_eq!((plan.audio_sample_rate, plan.audio_channels), (48_000, 2));
    assert_eq!(plan.frames, (plan.duration * 60.0).ceil() as u64);
    assert!((plan.duration - project.duration()).abs() < 1e-9);
    assert_eq!(plan.frame_duration, 1.0 / 60.0);
    assert!(plan.video_bitrate >= 1_000_000 && plan.estimated_bytes > 0);
    let filename = export_filename(&project.name, plan.container);
    assert!(
        filename.ends_with(".mp4") && !filename.contains('—'),
        "{filename}"
    );
}
#[test]
fn vertical_and_square_exports_reframe_the_canvas() {
    let project = ezdit_model::create_demo_project();
    for (aspect, expected) in [
        (ExportAspect::Vertical, (1080, 1920)),
        (ExportAspect::Square, (1080, 1080)),
    ] {
        let settings = ExportSettings {
            aspect: Some(aspect),
            fps: Some(60.0),
            format: Some(ExportFormat::Mp4),
            reframe: Some(ReframeChoice::Mode("auto".to_owned())),
            ..ExportSettings::default()
        };
        let plan = plan_export(&project, &settings).unwrap();
        assert_eq!((plan.width, plan.height), expected, "aspect {aspect:?}");
        assert!(plan.crop.width > 0.0 && plan.crop.height > 0.0);
    }
}
#[test]
fn export_frames_request_exact_source_times_and_deduplicate() {
    let request = |source_time| ezdit_export::FrameRequest {
        asset_id: ezdit_core::AssetId::from("asset"),
        source_time,
    };
    let (a, b, c) = (request(1.5), request(1.5), request(1.6));
    assert_eq!(a, b, "the same frame is requested once");
    assert_ne!(a, c, "timestamps stay distinct");
}
#[test]
fn auto_reframe_follows_the_cursor_into_a_vertical_export() {
    let keyframes = plan_reframe(&click_track(), &ReframeOptions::default());
    assert!(!keyframes.is_empty(), "the cursor drives the crop");
    for frame in keyframes {
        assert!(frame.w > 0.0 && frame.w <= 1.0);
        assert!(frame.h > 0.0 && frame.h <= 1.0);
        let pixel_aspect = (frame.w * 1920.0) / (frame.h * 1080.0);
        assert!((pixel_aspect - 9.0 / 16.0).abs() < 1e-6);
    }
}
#[test]
fn a_project_bundle_round_trips_every_product_field() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("QA.ezdit");
    let mut project = ezdit_model::create_demo_project();
    project.captions = ezdit_ml::layout_captions(
        &[word("Hello", 0.0, 0.5)],
        &ezdit_ml::CaptionLayoutOptions::default(),
    );
    project.zooms = Some(vec![zoom("z", 1.0, 2.0, 1.4)]);
    project.assets = Some(vec![ezdit_model::ProjectAsset {
        id: ezdit_core::AssetId::from("asset"),
        name: "screen.mp4".to_owned(),
        rel_path: Some("media/screen.mp4".to_owned()),
        abs_path: None,
        fingerprint: "sha256".to_owned(),
        metadata: ezdit_model::AssetMetadata {
            kind: MediaKind::Video,
            duration: 27.0,
            ..ezdit_model::AssetMetadata::image(1920, 1080, "video/mp4")
        },
        extra: Extra::new(),
    }]);
    let bundle = Bundle::create(&root, &project).unwrap();
    bundle.save(&project).unwrap();
    let loaded = Bundle::open(&root).unwrap().load().unwrap();
    assert_eq!(loaded, project, "save/open is lossless");
    assert!(root.join("project.json").is_file());
}
#[test]
fn newer_project_versions_fail_with_a_readable_message() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("Future.ezdit");
    let mut project = ezdit_model::create_empty_project("Future");
    let bundle = Bundle::create(&root, &project).unwrap();
    project.version = ezdit_model::PROJECT_VERSION + 1;
    bundle.save(&project).unwrap();
    let error = Bundle::open(&root).unwrap().load().unwrap_err();
    assert!(error.to_string().contains("newer version"), "{error}");
}
#[test]
fn project_menu_create_rename_duplicate_open_delete() {
    let mut library = DemoLibrary::new();
    let initial = library.entries().len();
    let created = menu::execute(&mut library, &ProjectAction::New).unwrap();
    let ProjectOutcome::Opened(summary) = created else {
        panic!("create opens the new project");
    };
    assert_eq!(summary.name, "Untitled project");
    assert_eq!(library.entries().len(), initial + 1);
    assert_eq!(library.last_opened(), Some(summary.id.clone()));
    let rename = ProjectAction::Rename {
        id: summary.id.clone(),
        name: "Launch demo".to_owned(),
    };
    assert!(matches!(
        menu::execute(&mut library, &rename).unwrap(),
        ProjectOutcome::Renamed(_)
    ));
    let found = library
        .entries()
        .iter()
        .find(|e| e.id == summary.id)
        .unwrap();
    assert_eq!(found.name, "Launch demo");
    let duplicated =
        menu::execute(&mut library, &ProjectAction::Duplicate(summary.id.clone())).unwrap();
    let ProjectOutcome::Opened(copy) = duplicated else {
        panic!("duplicate opens the copy");
    };
    assert!(copy.name.contains("copy"));
    let opened = menu::execute(&mut library, &ProjectAction::Open(summary.id.clone())).unwrap();
    let ProjectOutcome::Loaded(project) = opened else {
        panic!("open loads the document");
    };
    assert_eq!(project.name, "Launch demo");
    menu::execute(&mut library, &ProjectAction::Delete(copy.id.clone())).unwrap();
    assert!(library.entries().iter().all(|entry| entry.id != copy.id));
}
#[test]
fn renaming_to_an_empty_name_is_rejected_with_a_readable_error() {
    let mut library = DemoLibrary::new();
    let id = library.entries()[0].id.clone();
    let rename = ProjectAction::Rename {
        id,
        name: "   ".to_owned(),
    };
    let error = menu::execute(&mut library, &rename).unwrap_err();
    assert!(error.to_string().contains("name"), "{error}");
}
#[test]
fn cold_start_is_interactive_within_the_budget() {
    let started = std::time::Instant::now();
    let app = ezdit_app::app::App::new();
    let millis = started.elapsed().as_secs_f64() * 1000.0;
    assert!(millis < 500.0, "{millis:.1} ms");
    assert!(!app.store.project().tracks.is_empty());
    assert_eq!(app.store.project().canvas.fps, 60.0);
}
