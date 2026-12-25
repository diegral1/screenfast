//! Turn media-bin assets into timed clips on the right tracks (one commit per import).
use crate::util::{EPSILON, js_round, new_uuid};
use ezdit_core::{AssetId, ClipId, MIN_DURATION, TrackId};
use ezdit_model::{
    Canvas, Clip, ClipEffects, ClipKind, MediaKind, Project, Track, TrackKind, Transform,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
/// Default still-image clip length.
pub const IMAGE_CLIP_DURATION: f64 = 5.0;
/// Default audio clip length.
pub const AUDIO_CLIP_DURATION: f64 = 10.0;
pub(crate) const VIDEO_CLIP_DURATION: f64 = 10.0;
/// Tier 1 voice/mic volume (100%).
pub const VOICE_VOLUME: f64 = 1.0;
/// Tier 2 system audio / SFX volume (60%).
pub const SYSTEM_AUDIO_VOLUME: f64 = 0.60;
pub(crate) const IMPORTED_AUDIO_VOLUME: f64 = 0.22;
const PADDING_FRACTION: f64 = 0.025;
fn is_zero_offset(value: &f64) -> bool {
    *value == 0.0
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A media-bin asset considered for placement.
pub struct PlacementAsset {
    /// Stable asset identifier.
    pub id: AssetId,
    /// Display name.
    pub name: String,
    /// Media kind of the asset.
    pub kind: MediaKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Explicit clip kind, when known.
    pub clip_kind: Option<ClipKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Known duration in seconds, when known.
    pub duration: Option<f64>,
    #[serde(default, skip_serializing_if = "is_zero_offset")]
    /// Offset from the drop time in seconds.
    pub start_offset: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Source width in pixels, when known.
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Source height in pixels, when known.
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Playback volume override, when set.
    pub volume: Option<f64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Placement options.
pub struct PlacementOptions {
    /// Drop time in seconds.
    pub at: f64,
    /// Project canvas the clip is placed on.
    pub canvas: Canvas,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Preferred track, when placing was targeted.
    pub track_id: Option<TrackId>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// The placed clip and its track.
pub struct PlacedClip {
    /// The clip that was created.
    pub clip_id: ClipId,
    /// Track the clip was placed on.
    pub track_id: TrackId,
}
#[derive(Clone, Debug, PartialEq)]
/// A placement result with the next document.
pub struct PlacementResult {
    /// Project after placement.
    pub project: Project,
    /// The clip that was created.
    pub clip_id: ClipId,
    /// Track the clip was placed on.
    pub track_id: TrackId,
}
#[derive(Clone, Debug, PartialEq)]
/// A whole take placed in one commit.
pub struct MultiPlacementResult {
    /// Project after the batch placement.
    pub project: Project,
    /// Every clip created, in placement order.
    pub clips: Vec<PlacedClip>,
}
/// Resolves the clip kind for an asset.
pub fn clip_kind_for_asset(asset: &PlacementAsset) -> ClipKind {
    asset.clip_kind.unwrap_or(match asset.kind {
        MediaKind::Image => ClipKind::Image,
        MediaKind::Audio => ClipKind::Audio,
        MediaKind::Video => ClipKind::Video,
    })
}
pub(crate) fn default_volume_for_clip_kind(kind: ClipKind) -> f64 {
    match kind {
        ClipKind::Webcam | ClipKind::Video | ClipKind::Image => VOICE_VOLUME,
        ClipKind::Screen => SYSTEM_AUDIO_VOLUME,
        ClipKind::Audio => IMPORTED_AUDIO_VOLUME,
    }
}
/// Resolves the clip duration, falling back to the per-kind defaults.
pub fn duration_for_asset(asset: &PlacementAsset) -> f64 {
    if let Some(known) = asset.duration.filter(|d| d.is_finite() && *d > 0.0) {
        return known;
    }
    match asset.kind {
        MediaKind::Image => IMAGE_CLIP_DURATION,
        MediaKind::Audio => AUDIO_CLIP_DURATION,
        MediaKind::Video => VIDEO_CLIP_DURATION,
    }
}
fn round(value: f64) -> f64 {
    js_round(value * 1000.0) / 1000.0
}
fn transform(x: f64, y: f64, width: f64, height: f64, radius: f64) -> Transform {
    Transform {
        x,
        y,
        width,
        height,
        radius,
        ..Transform::default()
    }
}
/// Sensible first layout: video fills the padded canvas, webcam is a bubble, audio has no box.
pub fn default_transform(
    clip_kind: ClipKind,
    canvas: &Canvas,
    source: Option<(u32, u32)>,
) -> Transform {
    if clip_kind == ClipKind::Audio {
        return transform(0.0, 0.0, 0.0, 0.0, 0.0);
    }
    let (cw, ch) = (
        f64::from(canvas.width.max(1)),
        f64::from(canvas.height.max(1)),
    );
    let aspect = source
        .filter(|(w, h)| *w > 0 && *h > 0)
        .map_or(16.0 / 9.0, |(w, h)| f64::from(w) / f64::from(h));
    if clip_kind == ClipKind::Webcam {
        let width = js_round(cw * 0.2);
        let height = js_round(width / aspect).max(1.0);
        let margin = js_round(cw * 0.025);
        let (x, y) = (
            (cw - width - margin).max(0.0),
            (ch - height - margin).max(0.0),
        );
        return transform(x, y, width, height, 18.0);
    }
    let (bw, bh) = (
        cw - cw * PADDING_FRACTION * 2.0,
        ch - ch * PADDING_FRACTION * 2.0,
    );
    let (mut width, mut height) = (bw, bw / aspect);
    if height > bh {
        (height, width) = (bh, bh * aspect);
    }
    transform(
        round((cw - width) / 2.0),
        round((ch - height) / 2.0),
        round(width),
        round(height),
        18.0,
    )
}
/// Builds a clip for an asset at `start`.
pub fn create_clip_for_asset(
    asset: &PlacementAsset,
    options: &PlacementOptions,
    start: f64,
) -> Clip {
    let kind = clip_kind_for_asset(asset);
    let duration = MIN_DURATION.max(duration_for_asset(asset));
    let name = if asset.name.is_empty() {
        "Untitled".to_owned()
    } else {
        asset.name.clone()
    };
    let volume = asset
        .volume
        .filter(|v| v.is_finite())
        .unwrap_or_else(|| default_volume_for_clip_kind(kind));
    let fade_in = if kind != ClipKind::Image {
        (duration * 0.2).min(0.15)
    } else {
        0.0
    };
    let fade_out = if kind != ClipKind::Image {
        (duration * 0.25).min(0.30)
    } else {
        0.0
    };
    let effects = ClipEffects {
        cursor: kind == ClipKind::Screen,
        ..ClipEffects::default()
    };
    Clip {
        id: ClipId::from(new_uuid()),
        name,
        kind,
        start: round(start).max(0.0),
        duration: round(duration),
        media_id: Some(asset.id.clone()),
        transform: default_transform(kind, &options.canvas, asset.width.zip(asset.height)),
        volume,
        fade_in,
        fade_out,
        effects,
        ..Clip::default()
    }
}
/// Id of the clip that already references this media file, if still on the timeline.
pub fn find_clip_id_for_media(project: &Project, media_id: &AssetId) -> Option<ClipId> {
    project
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| c.media_id.as_ref() == Some(media_id))
        .map(|c| c.id.clone())
}
pub(crate) fn track_has_room(track: &Track, start: f64, duration: f64) -> bool {
    let end = start + duration;
    !track
        .clips
        .iter()
        .any(|c| start < c.start + c.duration - EPSILON && c.start < end - EPSILON)
}
pub(crate) fn find_placement_track<'a>(
    project: &'a Project,
    kind: TrackKind,
    clip_kind: ClipKind,
    start: f64,
    duration: f64,
    preferred: Option<&TrackId>,
) -> Option<&'a Track> {
    let eligible = |t: &&Track| t.kind == kind && !t.locked && track_has_room(t, start, duration);
    if let Some(pref) = preferred
        && let Some(t) = project.tracks.iter().find(|t| &t.id == pref && eligible(t))
    {
        return Some(t);
    }
    project
        .tracks
        .iter()
        .filter(eligible)
        .find(|t| t.clips.iter().any(|c| c.kind == clip_kind))
        .or_else(|| project.tracks.iter().find(eligible))
}
fn insert_into_arc(
    arc: &Arc<Project>,
    asset: &PlacementAsset,
    options: &PlacementOptions,
) -> Option<(Arc<Project>, PlacedClip)> {
    let clip_kind = clip_kind_for_asset(asset);
    let track_kind = ezdit_model::ops::track_kind_for_clip(clip_kind);
    let duration = MIN_DURATION.max(duration_for_asset(asset));
    let offset = if asset.start_offset.is_finite() {
        asset.start_offset.max(0.0)
    } else {
        0.0
    };
    let start = if options.at.is_finite() {
        options.at.max(0.0) + offset
    } else {
        offset
    };
    let clip = create_clip_for_asset(asset, options, start);
    // The model rejects clips under its 0.05s floor; the editor floor is 0.01s (below both, rejected).
    if clip.duration < MIN_DURATION {
        return None;
    }
    let clip_id = clip.id.clone();
    let mut working = Arc::clone(arc);
    let track_id = match find_placement_track(
        &working,
        track_kind,
        clip_kind,
        start,
        duration,
        options.track_id.as_ref(),
    ) {
        Some(t) => t.id.clone(),
        None => {
            let before: Vec<TrackId> = working.tracks.iter().map(|t| t.id.clone()).collect();
            working = ezdit_model::ops::add_track(&working, track_kind, None);
            working
                .tracks
                .iter()
                .find(|t| !before.contains(&t.id))?
                .id
                .clone()
        }
    };
    let with_clip = ezdit_model::ops::add_clip(&working, &track_id, clip);
    if Arc::ptr_eq(&working, &with_clip) {
        return None;
    }
    let placed_track = with_clip
        .tracks
        .iter()
        .find(|t| t.clips.iter().any(|c| c.id == clip_id))?
        .id
        .clone();
    Some((
        with_clip,
        PlacedClip {
            clip_id,
            track_id: placed_track,
        },
    ))
}
fn unwrap_arc(arc: Arc<Project>) -> Project {
    Arc::try_unwrap(arc).unwrap_or_else(|a| (*a).clone())
}
/// Inserts one asset at `at`, creating a track when every existing one is busy.
pub fn insert_media_asset(
    project: &Project,
    asset: &PlacementAsset,
    options: &PlacementOptions,
) -> Option<PlacementResult> {
    let (arc, placed) = insert_into_arc(&Arc::new(project.clone()), asset, options)?;
    Some(PlacementResult {
        project: unwrap_arc(arc),
        clip_id: placed.clip_id,
        track_id: placed.track_id,
    })
}
/// Inserts several assets starting at the same time, threading one Arc through the take.
pub fn insert_media_assets(
    project: &Project,
    assets: &[PlacementAsset],
    options: &PlacementOptions,
) -> MultiPlacementResult {
    let mut working = Arc::new(project.clone());
    let mut clips = Vec::new();
    for asset in assets {
        if let Some((next, placed)) = insert_into_arc(&working, asset, options) {
            working = next;
            clips.push(placed);
        }
    }
    MultiPlacementResult {
        project: unwrap_arc(working),
        clips,
    }
}
