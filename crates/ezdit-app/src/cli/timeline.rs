use super::parse::{self, Args, CliError, usage};
use super::{
    CliResult, Ctx, Globals, Handler, Outcome, clip_json, error, list_outcome, require_clip,
    require_track, track_json, track_json_by_id,
};
use ezdit_core::TrackId;
use ezdit_model::{
    ClipEffects, ClipId, ClipKind, ClipPatch, DeviceFrame, DeviceFrameKind, MaskShape, Shadow,
    TrackKind, TransformPatch, TrimEdge, ops,
};
use serde_json::{Value, json};
use std::sync::Arc;
pub(crate) const TRACK_HANDLERS: &[(&str, Handler)] = &[
    ("list", track_list),
    ("add", track_add),
    ("remove", track_remove),
    ("set", track_set),
];
fn track_list(globals: &Globals, _args: &Args) -> CliResult {
    let ctx = Ctx::load(globals)?;
    let tracks: Vec<Value> = ctx.project.tracks.iter().map(track_json).collect();
    Ok(list_outcome("tracks", tracks, "No tracks.", |t| {
        Some(format!(
            "{}  [{}] {}  {} clip(s){}",
            t["id"].as_str()?,
            t["kind"].as_str()?,
            t["name"].as_str()?,
            t["clipCount"].as_u64()?,
            if t["muted"].as_bool()? {
                " · muted"
            } else {
                ""
            }
        ))
    }))
}
fn track_add(globals: &Globals, args: &Args) -> CliResult {
    args.require_positionals(1, "<video|audio|webcam|sfx>")?;
    let kind_word = args.positionals[0].to_ascii_lowercase();
    let (kind, default_name) = match kind_word.as_str() {
        "video" => (TrackKind::Video, None),
        "audio" => (TrackKind::Audio, None),
        "webcam" => (TrackKind::Video, Some("Webcam")),
        "sfx" => (TrackKind::Audio, Some("SFX")),
        other => {
            return Err(usage(format!(
                "track kind must be video, audio, webcam or sfx, got `{other}`"
            )));
        }
    };
    let mut ctx = Ctx::load(globals)?;
    let before = ctx.arc();
    let mut next = ops::add_track(&before, kind, None);
    let Some(created_id) = next
        .tracks
        .iter()
        .map(|t| t.id.clone())
        .find(|id| !before.tracks.iter().any(|t| &t.id == id))
    else {
        return Err(error("could not add a track to this project"));
    };
    if let Some(name) = args.get("name").map_or(default_name, Some) {
        next = ops::update_track(
            &next,
            &created_id,
            ezdit_model::TrackPatch {
                name: Some(name.to_owned()),
                ..Default::default()
            },
        );
    }
    let track_value = track_json_by_id(&next, created_id.as_str());
    ctx.save_arc(&before, next)?;
    Ok(Outcome::new(
        format!(
            "Added {} track {} `{}`",
            track_value["kind"].as_str().unwrap_or(&kind_word),
            track_value["id"].as_str().unwrap_or("?"),
            track_value["name"].as_str().unwrap_or("")
        ),
        json!({"track": track_value, "projectId": ctx.project.id.as_str()}),
    ))
}
fn track_remove(globals: &Globals, args: &Args) -> CliResult {
    let id = args.pos("<track-id>")?;
    let mut ctx = Ctx::load(globals)?;
    let removed_clips = require_track(&ctx.project, &id)?.clips.len();
    ctx.mutate_project(|p| {
        p.tracks.retain(|t| t.id.as_str() != id);
        Ok(())
    })?;
    Ok(Outcome::new(
        format!("Removed track `{id}` ({removed_clips} clip(s))"),
        json!({"id": id, "removed": true, "removedClips": removed_clips}),
    ))
}
fn track_set(globals: &Globals, args: &Args) -> CliResult {
    let track_pos = args.pos("<track-id>")?;
    let mut ctx = Ctx::load(globals)?;
    require_track(&ctx.project, &track_pos)?;
    let patch = ezdit_model::TrackPatch {
        name: args.get("name").map(str::to_owned),
        muted: parse::opt_bool(args, "mute")?,
        locked: parse::opt_bool(args, "lock")?,
    };
    if patch.name.is_none() && patch.muted.is_none() && patch.locked.is_none() {
        return Err(usage(
            "track set needs at least one of --mute, --lock, --name",
        ));
    }
    let before = ctx.arc();
    let id = TrackId::from(track_pos.clone());
    let next = ops::update_track(&before, &id, patch);
    let track_value = track_json_by_id(&next, id.as_str());
    ctx.save_arc(&before, next)?;
    Ok(Outcome::new(
        format!(
            "Track {} updated",
            track_value["id"].as_str().unwrap_or(&track_pos)
        ),
        json!({"track": track_value}),
    ))
}
pub(crate) const CLIP_HANDLERS: &[(&str, Handler)] = &[
    ("list", clip_list),
    ("move", clip_move),
    ("trim", clip_trim),
    ("split", clip_split),
    ("delete", clip_delete),
    ("set", clip_set),
    ("fill", clip_fill),
    ("center", clip_center),
];
fn clip_list(globals: &Globals, _args: &Args) -> CliResult {
    let ctx = Ctx::load(globals)?;
    let clips: Vec<Value> = ctx
        .project
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| clip_json(t, c)))
        .collect();
    Ok(list_outcome(
        "clips",
        clips,
        "No clips on the timeline. Run `screenfast media import <file>` to add one.",
        |c| {
            Some(format!(
                "{}  [{}] {}  {:.2}s..{:.2}s  {}",
                c["id"].as_str()?,
                c["kind"].as_str()?,
                c["name"].as_str()?,
                c["start"].as_f64()?,
                c["end"].as_f64()?,
                c["trackId"].as_str()?
            ))
        },
    ))
}
fn edited_clip_json(project: &ezdit_model::Project, clip_id: &str) -> Value {
    let id = ClipId::from(clip_id);
    project
        .tracks
        .iter()
        .find_map(|t| t.clips.iter().find(|c| c.id == id).map(|c| clip_json(t, c)))
        .unwrap_or(Value::Null)
}
fn clip_edit(
    globals: &Globals,
    clip_pos: &str,
    edit: impl FnOnce(
        &Arc<ezdit_model::Project>,
        &ezdit_model::Track,
        &ezdit_model::Clip,
    ) -> Result<(Arc<ezdit_model::Project>, String, Value), CliError>,
) -> CliResult {
    let mut ctx = Ctx::load(globals)?;
    let (track, clip) = require_clip(&ctx.project, clip_pos)?;
    let (track, clip) = (track.clone(), clip.clone());
    let before = ctx.arc();
    let (next, human, value) = edit(&before, &track, &clip)?;
    ctx.save_arc(&before, next)?;
    Ok(Outcome::new(human, value))
}
fn clip_move(globals: &Globals, args: &Args) -> CliResult {
    let clip_pos = args.pos("<clip-id>")?;
    let start = parse::non_negative("start", parse::req_f64(args, "start")?)?;
    clip_edit(globals, &clip_pos, |before, current_track, _clip| {
        let target_id = args
            .get("track")
            .map_or_else(|| current_track.id.clone(), TrackId::from);
        if let Some(track_ref) = args.get("track") {
            require_track(before, track_ref)?;
        }
        let clip_id = ClipId::from(clip_pos.clone());
        let next = ops::move_clip(before, &clip_id, &target_id, start);
        if Arc::ptr_eq(before, &next) {
            return Err(error(format!(
                "clip `{clip_pos}` could not be moved (locked track, kind mismatch, or already there)"
            )));
        }
        let value = edited_clip_json(&next, &clip_pos);
        Ok((
            next,
            format!("Moved clip {clip_pos} to {start:.2}s"),
            json!({"clip": value}),
        ))
    })
}
fn clip_trim(globals: &Globals, args: &Args) -> CliResult {
    let clip_pos = args.pos("<clip-id>")?;
    let edges = [
        (TrimEdge::Start, parse::opt_f64(args, "in")?),
        (TrimEdge::End, parse::opt_f64(args, "out")?),
    ];
    let duration = parse::opt_f64(args, "duration")?;
    if edges.iter().all(|(_, t)| t.is_none()) && duration.is_none() {
        return Err(usage(
            "clip trim needs at least one of --in, --out, --duration",
        ));
    }
    clip_edit(globals, &clip_pos, |before, _track, clip| {
        let clip_id = ClipId::from(clip_pos.clone());
        let mut current = before.clone();
        let start_of =
            |p: &ezdit_model::Project| p.find_clip(&clip_id).map_or(clip.start, |c| c.start);
        for (edge, time) in edges {
            if let Some(time) = time {
                let name = match edge {
                    TrimEdge::Start => "in",
                    TrimEdge::End => "out",
                };
                parse::non_negative(name, time)?;
                if edge == TrimEdge::End && time <= start_of(&current) {
                    return Err(usage("--out must be after the clip start"));
                }
                current = ops::trim_clip(&current, &clip_id, edge, time);
            }
        }
        if let Some(duration) = duration {
            if duration <= 0.0 {
                return Err(usage("--duration must be positive"));
            }
            let end = start_of(&current) + duration;
            current = ops::trim_clip(&current, &clip_id, TrimEdge::End, end);
        }
        let value = edited_clip_json(&current, &clip_pos);
        Ok((
            current,
            format!("Trimmed clip {clip_pos}"),
            json!({"clip": value}),
        ))
    })
}
fn clip_split(globals: &Globals, args: &Args) -> CliResult {
    let clip_pos = args.pos("<clip-id>")?;
    let at = parse::non_negative("at", parse::req_f64(args, "at")?)?;
    clip_edit(globals, &clip_pos, |before, _track, _clip| {
        let clip_id = ClipId::from(clip_pos.clone());
        let next = ops::split_clip(before, &clip_id, at);
        if Arc::ptr_eq(before, &next) {
            return Err(error(format!(
                "clip `{clip_pos}` cannot be split at {at:.2}s (too close to an edge)"
            )));
        }
        let mut halves: Vec<Value> = next
            .tracks
            .iter()
            .flat_map(|track| track.clips.iter().map(move |clip| (track, clip)))
            .filter(|(_, clip)| {
                clip.start >= at - 0.001 && (clip.id == clip_id || (clip.start - at).abs() < 0.001)
            })
            .map(|(track, clip)| clip_json(track, clip))
            .collect();
        if halves.is_empty() {
            halves = next
                .tracks
                .iter()
                .flat_map(|track| track.clips.iter().map(|clip| clip_json(track, clip)))
                .collect();
        }
        Ok((
            next,
            format!("Split clip {clip_pos} at {at:.2}s"),
            json!({"clips": halves}),
        ))
    })
}
fn clip_delete(globals: &Globals, args: &Args) -> CliResult {
    let clip_pos = args.pos("<clip-id>")?;
    clip_edit(globals, &clip_pos, |before, _track, _clip| {
        let clip_id = ClipId::from(clip_pos.clone());
        let next = ops::remove_clip(before, &clip_id);
        Ok((
            next,
            format!("Deleted clip {clip_pos}"),
            json!({"id": clip_pos, "deleted": true}),
        ))
    })
}
fn frame_kind(raw: &str) -> Result<Option<DeviceFrameKind>, CliError> {
    use DeviceFrameKind::*;
    parse::parse_choice(
        raw,
        "--frame",
        "none, browser, window, macos, laptop or phone",
        &[
            ("none", None),
            ("browser", Some(Browser)),
            ("window", Some(Macos)),
            ("macos", Some(Macos)),
            ("laptop", Some(Laptop)),
            ("phone", Some(Phone)),
        ],
    )
}
fn mask_shape(raw: &str) -> Result<MaskShape, CliError> {
    use MaskShape::*;
    parse::parse_choice(
        raw,
        "--webcam-shape",
        "rect, rounded, circle, square or full",
        &[
            ("rect", Rectangle),
            ("rectangle", Rectangle),
            ("rounded", Rounded),
            ("circle", Circle),
            ("square", Square),
            ("full", Full),
        ],
    )
}
fn clip_set(globals: &Globals, args: &Args) -> CliResult {
    let clip_pos = args.pos("<clip-id>")?;
    clip_edit(globals, &clip_pos, |before, track, clip| {
        let track_id = track.id.clone();
        let clip_id = ClipId::from(clip_pos.clone());
        let current_effects = clip.effects;
        let current_mask = clip.mask.clone();
        let current_frame_color = clip.frame.as_ref().and_then(|f| f.color.clone());
        let mut patch = ClipPatch::default();
        parse::apply_num(
            args,
            "volume",
            &mut patch,
            |p, v| p.volume = Some(v),
            parse::NumRule::NonNegative,
        )?;
        parse::apply_bool(args, "mute", &mut patch, |p, v| p.muted = Some(v))?;
        parse::apply_num(
            args,
            "shadow",
            &mut patch,
            |p, v| {
                p.shadow = Some(Some(Shadow {
                    opacity: Some(v),
                    ..Shadow::default()
                }))
            },
            parse::NumRule::Range(0.0, 1.0, "--shadow must be between 0 and 1"),
        )?;
        if let Some(raw) = args.get("frame") {
            let kind = frame_kind(raw)?;
            patch.frame = Some(kind.map(|kind| DeviceFrame {
                kind,
                color: current_frame_color.clone(),
            }));
        }
        if let Some(raw) = args.get("webcam-shape") {
            let mut mask = current_mask.clone().unwrap_or_default();
            mask.shape = mask_shape(raw)?;
            patch.mask = Some(Some(mask));
        }
        if let Some(matte) = parse::opt_bool(args, "webcam-matte")? {
            patch.effects = Some(ClipEffects {
                matte: Some(matte),
                ..current_effects
            });
        }
        let mut next = before.clone();
        let transform_patch = TransformPatch {
            x: parse::opt_f64(args, "x")?,
            y: parse::opt_f64(args, "y")?,
            width: parse::opt_f64(args, "width")?,
            height: parse::opt_f64(args, "height")?,
            scale: parse::opt_f64(args, "scale")?,
            rotation: parse::opt_f64(args, "rotate")?,
            opacity: parse::opt_f64(args, "opacity")?,
            radius: parse::opt_f64(args, "radius")?,
        };
        if transform_patch != TransformPatch::default() {
            next = ops::set_clip_transform(&next, &clip_id, transform_patch);
        }
        let (fade_in, fade_out) = (
            parse::opt_f64(args, "fade-in")?,
            parse::opt_f64(args, "fade-out")?,
        );
        if fade_in.is_some() || fade_out.is_some() {
            next = ops::set_clip_fades(
                &next,
                &clip_id,
                ezdit_model::ClipFades { fade_in, fade_out },
            );
        }
        if !patch.is_empty() {
            next = ops::update_clip(&next, &clip_id, patch);
        }
        if let Some(speed) = parse::opt_f64(args, "speed")? {
            if speed <= 0.0 {
                return Err(usage("--speed must be positive"));
            }
            let mut project = (*next).clone();
            let item = project
                .tracks
                .iter_mut()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter_mut().find(|item| item.id == clip_id));
            if let Some(item) = item {
                let old_speed = item
                    .extra
                    .get("speed")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0)
                    .max(f64::MIN_POSITIVE);
                item.duration = (item.duration * old_speed / speed).max(0.05);
                item.extra.insert("speed".to_owned(), Value::from(speed));
            }
            next = Arc::new(project);
        }
        let value = edited_clip_json(&next, &clip_pos);
        Ok((
            next,
            format!("Updated clip {clip_pos}"),
            json!({"clip": value}),
        ))
    })
}
fn clip_fill(globals: &Globals, args: &Args) -> CliResult {
    clip_fill_center(globals, args, true)
}
fn clip_center(globals: &Globals, args: &Args) -> CliResult {
    clip_fill_center(globals, args, false)
}
fn clip_fill_center(globals: &Globals, args: &Args, fill: bool) -> CliResult {
    let clip_pos = args.pos("<clip-id>")?;
    clip_edit(globals, &clip_pos, |before, _track, clip| {
        if clip.kind == ClipKind::Audio {
            return Err(error(
                "audio clips have no canvas transform to fill or center",
            ));
        }
        let canvas_w = f64::from(before.canvas.width.max(1));
        let canvas_h = f64::from(before.canvas.height.max(1));
        let transform = clip.transform;
        let clip_id = ClipId::from(clip_pos.clone());
        let mut patch = TransformPatch::default();
        if fill {
            let sw = if transform.width > 0.0 {
                transform.width
            } else {
                canvas_w
            };
            let sh = if transform.height > 0.0 {
                transform.height
            } else {
                canvas_h
            };
            let scale = (canvas_w / sw).max(canvas_h / sh);
            let (w, h) = (sw * scale, sh * scale);
            patch.x = Some((canvas_w - w) / 2.0);
            patch.y = Some((canvas_h - h) / 2.0);
            patch.width = Some(w);
            patch.height = Some(h);
            patch.scale = Some(1.0);
            patch.rotation = Some(0.0);
            patch.radius = Some(0.0);
        } else {
            patch.x = Some((canvas_w - transform.width) / 2.0);
            patch.y = Some((canvas_h - transform.height) / 2.0);
        }
        let next = ops::set_clip_transform(before, &clip_id, patch);
        if Arc::ptr_eq(before, &next) {
            let state = if fill {
                "filling the canvas"
            } else {
                "centered"
            };
            return Err(error(format!("clip `{clip_pos}` is already {state}")));
        }
        let value = edited_clip_json(&next, &clip_pos);
        let verb = if fill {
            "Filled canvas with"
        } else {
            "Centered"
        };
        Ok((
            next,
            format!("{verb} clip {clip_pos}"),
            json!({"clip": value}),
        ))
    })
}
