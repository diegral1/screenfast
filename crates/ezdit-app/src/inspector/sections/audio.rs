use super::super::{Host, Section, widgets};
use crate::ui::{hairline, section_label, vcol};
use ezdit_model::{Clip, ClipKind, ClipPatch};
use rune::El;
fn is_video_clip(clip: &Clip) -> bool {
    matches!(
        clip.kind,
        ClipKind::Screen | ClipKind::Video | ClipKind::Webcam
    )
}
fn sfx_family(clip: &Clip, track_name: &str) -> Option<&'static str> {
    if clip.kind != ClipKind::Audio {
        return None;
    }
    let media = clip.media_id.as_ref().map(|id| id.as_str()).unwrap_or("");
    let track = track_name.to_lowercase();
    if media == "sfx-typing" || (media.is_empty() && track.contains("keys")) {
        return Some("typing");
    }
    if media == "sfx-click" || track.contains("sfx") {
        return Some("click");
    }
    None
}
fn sfx_kind<S: Host>(state: &S, clip: &Clip) -> Option<&'static str> {
    let track = state.project().find_track_of_clip(&clip.id)?;
    sfx_family(clip, &track.name)
}
fn edit_sfx<S: Host>(
    state: &mut S,
    label: &'static str,
    kind: &'static str,
    edit: impl Fn(&mut Clip) -> bool,
) {
    state.edit_project(label, move |project| {
        let mut changed = false;
        for track in &mut project.tracks {
            for clip in &mut track.clips {
                if sfx_family(clip, &track.name) == Some(kind) && edit(clip) {
                    changed = true;
                }
            }
        }
        changed
    });
}
fn sfx_summary<S: Host>(state: &S, kind: &'static str) -> Option<(f64, bool)> {
    let mut found = None;
    for clip in state.project().clips() {
        if sfx_kind(state, clip) == Some(kind) {
            match &mut found {
                None => found = Some((clip.volume, clip.muted)),
                Some((_, muted)) => *muted &= clip.muted,
            }
        }
    }
    found
}
fn sfx_controls<S: Host>(state: &S, kind: &'static str, label: &'static str) -> Option<El> {
    let (volume, muted) = sfx_summary(state, kind)?;
    let slider = widgets::pct_slider(
        state,
        format!("audio/general/{kind}-volume"),
        label,
        volume,
        0.0..1.5,
        muted,
        move |s, value| {
            edit_sfx(s, "SFX volume", kind, |clip| {
                let changed = (clip.volume - value).abs() > 1e-9;
                clip.volume = value;
                changed
            });
        },
    );
    let toggle = widgets::toggle_row(format!("{label} mute"), muted, move |s: &mut S, on| {
        edit_sfx(s, "Mute SFX", kind, |clip| {
            let changed = clip.muted != on;
            clip.muted = on;
            changed
        });
    });
    Some(vcol(5.0).w_full().child(slider).child(toggle))
}
pub(crate) fn general<S: Host>(state: &S) -> El {
    let project = state.project();
    let video = state
        .selected_clip()
        .and_then(|id| project.find_clip(&id))
        .filter(|clip| is_video_clip(clip))
        .or_else(|| project.clips().find(|clip| is_video_clip(clip)));
    let (volume, muted, video_id) = match video {
        Some(clip) => (clip.volume, clip.muted, Some(clip.id.clone())),
        None => (1.0, false, None),
    };
    let video_volume = widgets::pct_slider(
        state,
        "audio/general/video-volume",
        "Video volume",
        volume,
        0.0..1.5,
        video_id.is_none() || muted,
        move |s, value| {
            if let Some(id) = &video_id {
                s.set_volume("Video volume", id, value);
            }
        },
    );
    let click = sfx_controls(state, "click", "Click SFX");
    let typing = sfx_controls(state, "typing", "Typing SFX");
    let video_block = vcol(6.0)
        .w_full()
        .child(section_label("VIDEO"))
        .child(video_volume);
    let mut items = vec![video_block];
    if click.is_some() || typing.is_some() {
        let mut sfx = vcol(6.0).w_full().child(section_label("SFX"));
        if let Some(click) = click {
            sfx = sfx.child(click);
        }
        if let Some(typing) = typing {
            sfx = sfx.child(typing);
        }
        items.push(hairline());
        items.push(sfx);
    }
    widgets::stack(8.0, items)
}
pub(crate) fn card<S: Host>(state: &S, clip: &Clip, fades: bool) -> El {
    let muted = clip.muted;
    let mute = (fades || !is_video_clip(clip)).then(|| {
        widgets::clip_toggle::<S>(&clip.id, "Mute clip", muted, "Mute clip", |on| ClipPatch {
            muted: Some(on),
            ..Default::default()
        })
    });
    let volume_id = clip.id.clone();
    let volume = widgets::pct_slider(
        state,
        "audio/volume",
        "Volume",
        clip.volume,
        0.0..1.5,
        muted,
        move |s, value| s.set_volume("Volume", &volume_id, value),
    );
    let fade_max = if clip.duration.is_finite() && clip.duration > 0.0 {
        (clip.duration * 0.5).clamp(0.1, 5.0)
    } else {
        1.0
    } as f32;
    let fade_sliders: Vec<El> = if fades {
        [
            ("audio/fade-in", "Fade in", clip.fade_in, true),
            ("audio/fade-out", "Fade out", clip.fade_out, false),
        ]
        .into_iter()
        .map(|(key, label, value, fade_in)| {
            widgets::clip_slider(
                state,
                &clip.id,
                (
                    key,
                    label,
                    value.clamp(0.0, f64::from(fade_max)) as f32,
                    0.0,
                    fade_max,
                    "s",
                    muted,
                ),
                label,
                move |v| {
                    if fade_in {
                        ClipPatch {
                            fade_in: Some(f64::from(v)),
                            ..Default::default()
                        }
                    } else {
                        ClipPatch {
                            fade_out: Some(f64::from(v)),
                            ..Default::default()
                        }
                    }
                },
            )
        })
        .collect()
    } else {
        Vec::new()
    };
    widgets::section(state, Section::Audio, None, None, move || {
        let mut items = Vec::new();
        if let Some(mute) = mute {
            items.push(mute);
        }
        items.push(volume);
        items.extend(fade_sliders);
        widgets::stack(8.0, items)
    })
}
