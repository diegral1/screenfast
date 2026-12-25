//! Commits a finished recording take into the project.
use crate::media::recording_import::RecordingImport;
use ezdit_autoedit::{
    ApplyAutoZoomOptions, AutoZoomOptions, AutoZoomSpotlight, KeystrokeGenerateOptions,
    SfxPlanOptions, apply_auto_zoom_with_options, apply_keystrokes_from_telemetry,
    apply_sfx_from_telemetry, plan_auto_zoom, screen_rect_for_clip,
};
use ezdit_core::{ClipId, TelemetryTrack};
use ezdit_editor::placement::{
    PlacedClip, PlacementOptions, SYSTEM_AUDIO_VOLUME, VOICE_VOLUME, find_clip_id_for_media,
    insert_media_assets,
};
use ezdit_model::{Canvas, Project, ProjectAsset, Store};
pub(crate) const NO_CLICKS_NOTICE: &str = "No clicks detected — no auto-zoom added";
#[derive(Clone, Debug)]
pub(crate) struct AutoEditOptions {
    pub(crate) auto_zoom: bool,
    pub(crate) zoom: AutoZoomOptions,
    pub(crate) keystrokes: bool,
    pub(crate) keystroke: KeystrokeGenerateOptions,
    pub(crate) sfx: bool,
    pub(crate) sfx_options: SfxPlanOptions,
}
impl Default for AutoEditOptions {
    fn default() -> Self {
        Self {
            auto_zoom: true,
            zoom: AutoZoomOptions::default(),
            keystrokes: true,
            keystroke: KeystrokeGenerateOptions::default(),
            sfx: true,
            sfx_options: SfxPlanOptions::default(),
        }
    }
}
#[derive(Clone, Debug)]
/// Where and how a take lands on the timeline.
pub struct RecordingFlowOptions {
    pub(crate) at: f64,
    pub(crate) canvas: Canvas,
    pub(crate) auto_edit: AutoEditOptions,
}
impl Default for RecordingFlowOptions {
    fn default() -> Self {
        Self {
            at: 0.0,
            canvas: Canvas::default(),
            auto_edit: AutoEditOptions::default(),
        }
    }
}
#[derive(Clone, Debug)]
/// The next document plus what the flow produced, for toasts and selection.
pub struct RecordingFlowResult {
    pub(crate) project: Project,
    /// Clips created by placement, in source order (screen first).
    pub clips: Vec<PlacedClip>,
    /// The screen clip that received auto-edit, when the screen source was readable.
    pub screen_clip_id: Option<ClipId>,
    /// Auto-zoom blocks added.
    pub auto_zoom_added: usize,
    /// Keystroke chips added.
    pub keystrokes_added: usize,
    pub(crate) sfx_clicks: usize,
    pub(crate) sfx_bursts: usize,
    /// Import problems that kept part of the take off the timeline.
    pub warning: Option<String>,
    pub(crate) notice: Option<String>,
}
#[derive(Clone, Debug)]
pub(crate) struct AutoEditResult {
    pub(crate) project: Project,
    pub(crate) auto_zoom_added: usize,
    pub(crate) keystrokes_added: usize,
    pub(crate) sfx_clicks: usize,
    pub(crate) sfx_bursts: usize,
    pub(crate) notice: Option<String>,
    pub(crate) warning: Option<String>,
}
/// Places a finished take and generates every auto-edit layer.
pub fn record_take(
    project: &Project,
    take: &RecordingImport,
    options: &RecordingFlowOptions,
) -> RecordingFlowResult {
    use ezdit_capture::AssetKind;
    let embedded = |kind: AssetKind| {
        take.ready
            .iter()
            .any(|o| o.recorded.kind == kind && o.recorded.has_audio)
    };
    let (screen_embedded, webcam_embedded) =
        (embedded(AssetKind::Screen), embedded(AssetKind::Webcam));
    let keep = |kind: AssetKind| match kind {
        AssetKind::SystemAudio => !screen_embedded,
        AssetKind::Mic => !webcam_embedded,
        AssetKind::Screen | AssetKind::Webcam => true,
    };
    let sources: Vec<&crate::media::recording_import::ImportedRecordingAsset> = take
        .ready
        .iter()
        .filter(|a| keep(a.recorded.kind))
        .collect();
    let project_assets: Vec<ProjectAsset> = sources
        .iter()
        .map(|asset| asset.to_project_asset())
        .collect();
    let mut placements: Vec<_> = sources
        .iter()
        .map(|asset| asset.to_placement_asset())
        .collect();
    for (placement, source) in placements.iter_mut().zip(sources.iter()) {
        placement.volume = Some(recording_tier_volume(source.recorded.kind));
    }
    let with_assets = upsert_assets(project, &project_assets);
    let placed = insert_media_assets(
        &with_assets,
        &placements,
        &PlacementOptions {
            at: options.at,
            canvas: options.canvas,
            track_id: None,
        },
    );
    let screen_clip_id = take
        .screen()
        .and_then(|screen| find_clip_id_for_media(&placed.project, &screen.asset_id()));
    let duration = take.duration.max(0.0);
    let applied = screen_clip_id.as_ref().map_or_else(
        || AutoEditResult {
            project: placed.project.clone(),
            auto_zoom_added: 0,
            keystrokes_added: 0,
            sfx_clicks: 0,
            sfx_bursts: 0,
            notice: None,
            warning: None,
        },
        |clip_id| {
            apply_auto_edit_inner(
                &placed.project,
                clip_id,
                &take.telemetry,
                &options.auto_edit,
                false,
                duration,
            )
        },
    );
    RecordingFlowResult {
        project: applied.project,
        clips: placed.clips,
        screen_clip_id,
        auto_zoom_added: applied.auto_zoom_added,
        keystrokes_added: applied.keystrokes_added,
        sfx_clicks: applied.sfx_clicks,
        sfx_bursts: applied.sfx_bursts,
        warning: combine_warnings(take.warning(), applied.warning),
        notice: applied.notice,
    }
}
pub(crate) fn regenerate_auto_edit(
    project: &Project,
    clip_id: &ClipId,
    telemetry: &TelemetryTrack,
    options: &AutoEditOptions,
) -> AutoEditResult {
    let duration = project.find_clip(clip_id).map_or(0.0, |clip| clip.duration);
    apply_auto_edit_inner(project, clip_id, telemetry, options, true, duration)
}
fn commit_project(store: &mut Store, label: &str, next: Project) {
    store.replace(label, std::sync::Arc::new(next));
}
/// Runs [`record_take`] and commits the whole take as one undo entry.
pub fn commit_recording(
    store: &mut Store,
    take: &RecordingImport,
    options: &RecordingFlowOptions,
) -> RecordingFlowResult {
    let result = record_take(store.project(), take, options);
    commit_project(store, "Record take", result.project.clone());
    let selected = result
        .screen_clip_id
        .clone()
        .or_else(|| result.clips.first().map(|clip| clip.clip_id.clone()));
    store.select_clip(selected);
    result
}
pub(crate) fn commit_regenerated_auto_edit(
    store: &mut Store,
    clip_id: &ClipId,
    telemetry: &TelemetryTrack,
    options: &AutoEditOptions,
) -> AutoEditResult {
    let result = regenerate_auto_edit(store.project(), clip_id, telemetry, options);
    commit_project(store, "Regenerate auto-edit", result.project.clone());
    result
}
fn apply_auto_edit_inner(
    project: &Project,
    clip_id: &ClipId,
    telemetry: &TelemetryTrack,
    options: &AutoEditOptions,
    replace_existing: bool,
    duration: f64,
) -> AutoEditResult {
    let mut working = project.clone();
    let mut auto_zoom_added = 0;
    let mut keystrokes_added = 0;
    let mut sfx_clicks = 0;
    let mut sfx_bursts = 0;
    let mut notice = None;
    let mut warning = None;
    if options.auto_zoom {
        let mut zoom_options = zoom_options_for(&options.zoom, duration);
        // Author focus in true canvas space: map source-normalized cursor
        // points through the placed screen clip's rect (including canvas
        // padding) so auto-zoom framing/overscan matches the scene layout.
        if let Some(clip) = working.find_clip(clip_id) {
            zoom_options.screen_rect = screen_rect_for_clip(
                clip,
                f64::from(working.canvas.width.max(1)),
                f64::from(working.canvas.height.max(1)),
                working.background.padding,
            );
        }
        let plan = plan_auto_zoom(telemetry, &zoom_options);
        match apply_auto_zoom_with_options(
            &working,
            clip_id,
            &plan,
            &ApplyAutoZoomOptions {
                spotlight: AutoZoomSpotlight::Off,
                replace_existing,
                ..ApplyAutoZoomOptions::default()
            },
        ) {
            Ok(applied) => {
                working = applied.project;
                auto_zoom_added = applied.added;
                if plan.segments.is_empty() {
                    notice = Some(NO_CLICKS_NOTICE.to_owned());
                }
            }
            Err(error) => warning = Some(error.to_string()),
        }
    }
    if options.keystrokes {
        let mut keystroke_options = options.keystroke;
        keystroke_options.replace_existing = replace_existing;
        let applied = apply_keystrokes_from_telemetry(
            &working,
            clip_id.as_str(),
            telemetry,
            &keystroke_options,
        );
        working = applied.project;
        keystrokes_added = applied.added;
    }
    if options.sfx {
        let applied = apply_sfx_from_telemetry(
            &working,
            clip_id.as_str(),
            telemetry,
            &options.sfx_options,
            replace_existing,
        );
        working = applied.project;
        sfx_clicks = applied.clicks;
        sfx_bursts = applied.bursts;
        if applied.ok {
            apply_sfx_tier_volume(&mut working, clip_id.as_str());
        }
        if !applied.ok {
            warning = Some(
                "The SFX track is locked; unlock it to add click and typing sounds.".to_owned(),
            );
        }
    }
    AutoEditResult {
        project: working,
        auto_zoom_added,
        keystrokes_added,
        sfx_clicks,
        sfx_bursts,
        notice,
        warning,
    }
}
fn recording_tier_volume(kind: ezdit_capture::AssetKind) -> f64 {
    use ezdit_capture::AssetKind;
    match kind {
        AssetKind::Webcam | AssetKind::Mic => VOICE_VOLUME,
        AssetKind::Screen | AssetKind::SystemAudio => SYSTEM_AUDIO_VOLUME,
    }
}
fn apply_sfx_tier_volume(project: &mut Project, screen_clip_id: &str) {
    let click = format!("sfx-click-{screen_clip_id}-");
    let keys = format!("sfx-keys-{screen_clip_id}-");
    for clip in project.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()) {
        let id = clip.id.as_str();
        if id.starts_with(&click) || id.starts_with(&keys) {
            clip.volume = SYSTEM_AUDIO_VOLUME;
        }
    }
}
fn zoom_options_for(base: &AutoZoomOptions, duration: f64) -> AutoZoomOptions {
    let mut options = base.clone();
    if options.end_time.is_none() && duration.is_finite() && duration > 0.0 {
        options.end_time = Some(duration);
    }
    options
}
fn combine_warnings(import: Option<String>, generated: Option<String>) -> Option<String> {
    let parts: Vec<String> = [import, generated].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}
fn upsert_assets(project: &Project, assets: &[ProjectAsset]) -> Project {
    if assets.is_empty() {
        return project.clone();
    }
    let mut working = project.clone();
    let list = working.assets.get_or_insert_with(Vec::new);
    for asset in assets {
        if let Some(existing) = list.iter_mut().find(|entry| entry.id == asset.id) {
            *existing = asset.clone();
        } else {
            list.push(asset.clone());
        }
    }
    working
}
