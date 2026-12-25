use super::geometry::{
    HIDDEN_PLAYHEAD_X, SPRING_REST, clamp_scroll, fit_pixels_per_second, spring_step,
    track_viewport_x, zoom_fraction,
};
use ezdit_core::Transport;
use ezdit_editor::timeline_math::{DEFAULT_PIXELS_PER_SECOND, LABEL_WIDTH as LANE_LABEL_WIDTH};
use ezdit_editor::{
    TimeRange, TimelineLaneVisibility, TimelineSelection, anchored_scroll_left,
    clamp_pixels_per_second, time_at_cursor, time_to_x, visible_time_range,
};
use ezdit_model::{
    BlurBlockId, CameraFocusId, CaptionId, ClipId, KeystrokeId, Project, TrackId, ZoomId,
};
use rune::Live;
use std::collections::HashSet;
pub(crate) const LABEL_WIDTH: f64 = LANE_LABEL_WIDTH;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LaneAddMenu {
    Effects,
    Text,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Start,
    End,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SegmentRef {
    Zoom(ZoomId),
    Caption(CaptionId),
    Keystroke(KeystrokeId),
    Blur(BlurBlockId),
    CameraFocus(CameraFocusId),
}
impl SegmentRef {
    fn parts(&self) -> (&'static str, &str, TimelineSelection) {
        match self {
            Self::Zoom(id) => ("zoom", id.as_str(), TimelineSelection::Zoom(id.to_string())),
            Self::Caption(id) => (
                "caption",
                id.as_str(),
                TimelineSelection::Caption(id.to_string()),
            ),
            Self::Keystroke(id) => (
                "keystroke",
                id.as_str(),
                TimelineSelection::Keystroke(id.to_string()),
            ),
            Self::Blur(id) => ("blur", id.as_str(), TimelineSelection::Blur(id.to_string())),
            Self::CameraFocus(id) => (
                "camera-focus",
                id.as_str(),
                TimelineSelection::CameraFocus(id.to_string()),
            ),
        }
    }
    pub(crate) fn kind(&self) -> &'static str {
        self.parts().0
    }
    pub(crate) fn id(&self) -> &str {
        self.parts().1
    }
    pub(crate) fn selection(&self) -> TimelineSelection {
        self.parts().2
    }
    pub(crate) fn from_selection(selection: &TimelineSelection) -> Option<Self> {
        match selection {
            TimelineSelection::Zoom(id) => Some(Self::Zoom(ZoomId::from(id.as_str()))),
            TimelineSelection::Caption(id) => Some(Self::Caption(CaptionId::from(id.as_str()))),
            TimelineSelection::Keystroke(id) => {
                Some(Self::Keystroke(KeystrokeId::from(id.as_str())))
            }
            TimelineSelection::Blur(id) => Some(Self::Blur(BlurBlockId::from(id.as_str()))),
            TimelineSelection::CameraFocus(id) => {
                Some(Self::CameraFocus(CameraFocusId::from(id.as_str())))
            }
            TimelineSelection::Clip(_) => None,
        }
    }
}
fn clip_order(project: &Project) -> Vec<ClipId> {
    let mut order = Vec::new();
    for track in &project.tracks {
        let mut clips: Vec<&ezdit_model::Clip> = track.clips.iter().collect();
        clips.sort_by(|a, b| {
            a.start
                .total_cmp(&b.start)
                .then_with(|| a.id.as_str().cmp(b.id.as_str()))
        });
        order.extend(clips.into_iter().map(|clip| clip.id.clone()));
    }
    order
}
#[derive(Clone, Debug)]
pub(crate) struct ClipMember {
    pub(crate) clip_id: ClipId,
    pub(crate) track_id: TrackId,
    pub(crate) origin_start: f64,
}
#[derive(Clone, Debug)]
pub(crate) struct ClipDrag {
    pub(crate) original: Project,
    pub(crate) clip_id: ClipId,
    pub(crate) source_track: TrackId,
    pub(crate) origin_start: f64,
    pub(crate) duration: f64,
    pub(crate) pending_track: Option<TrackId>,
    pub(crate) pending_start: f64,
    pub(crate) members: Vec<ClipMember>,
}
#[derive(Clone, Debug)]
pub(crate) struct TrimDrag {
    pub(crate) original: Project,
    pub(crate) clip_id: ClipId,
    pub(crate) edge: Edge,
}
#[derive(Clone, Debug)]
pub(crate) struct SegmentDrag {
    pub(crate) original: Project,
    pub(crate) target: SegmentRef,
    pub(crate) edge: Option<Edge>,
    pub(crate) start: f64,
    pub(crate) end_on_timeline: f64,
}
#[derive(Clone, Debug)]
pub(crate) struct FadeDrag {
    pub(crate) original: Project,
    pub(crate) origin_fade: f64,
}
#[derive(Clone, Debug)]
pub(crate) struct Marquee {
    pub(crate) start_x: f64,
    pub(crate) start_y: f64,
    pub(crate) current_x: f64,
    pub(crate) current_y: f64,
    pub(crate) additive: bool,
    pub(crate) base: HashSet<ClipId>,
    pub(crate) base_segments: HashSet<SegmentRef>,
}
impl Marquee {
    pub(crate) fn bounds(&self) -> [f32; 4] {
        let x = self.start_x.min(self.current_x);
        let y = self.start_y.min(self.current_y);
        let w = (self.start_x - self.current_x).abs();
        let h = (self.start_y - self.current_y).abs();
        [x as f32, y as f32, w as f32, h as f32]
    }
}
#[derive(Clone, Debug)]
pub(crate) enum Drag {
    Clip(ClipDrag),
    Trim(TrimDrag),
    Fade(FadeDrag),
    Segment(SegmentDrag),
    Marquee,
    Scrub,
}
#[derive(Debug)]
pub(crate) struct TimelineState {
    pub(crate) pixels_per_second: f64,
    pub(crate) target_pixels_per_second: f64,
    pub(crate) scroll_left: f64,
    pub(crate) target_scroll_left: f64,
    pub(crate) scroll_top: f64,
    pub(crate) viewport_width: f32,
    pub(crate) viewport_height: f32,
    pub(crate) selection: Option<TimelineSelection>,
    pub(crate) selected_clips: HashSet<ClipId>,
    pub(crate) selected_segments: HashSet<SegmentRef>,
    pub(crate) selection_anchor: Option<ClipId>,
    pub(crate) selected_blur: Option<BlurBlockId>,
    pub(crate) marquee: Option<Marquee>,
    pub(crate) snapping: bool,
    pub(crate) lanes: TimelineLaneVisibility,
    pub(crate) guide: Option<f64>,
    pub(crate) drag: Option<Drag>,
    pub(crate) add_menu: Option<LaneAddMenu>,
    pub(crate) auto_follow_playhead: bool,
    /// Whether playback was running when the current scrub drag began.
    /// Cleared when the scrub ends, so a stray `end_drag` cannot resume.
    pub(crate) resume_after_scrub: bool,
    scrub_origin_time: f64,
    zoom_velocity: f64,
    scroll_velocity: f64,
    playhead: Live<[f32; 2]>,
    playhead_ruler: Live<[f32; 2]>,
    playhead_time: f64,
}
impl Default for TimelineState {
    fn default() -> Self {
        let pixels_per_second = DEFAULT_PIXELS_PER_SECOND;
        let mut state = Self {
            pixels_per_second,
            target_pixels_per_second: pixels_per_second,
            scroll_left: 0.0,
            target_scroll_left: 0.0,
            scroll_top: 0.0,
            viewport_width: 0.0,
            viewport_height: 0.0,
            selection: None,
            selected_clips: HashSet::new(),
            selected_segments: HashSet::new(),
            selection_anchor: None,
            selected_blur: None,
            marquee: None,
            snapping: true,
            lanes: TimelineLaneVisibility {
                effects: Some(true),
                captions: Some(true),
            },
            guide: None,
            drag: None,
            add_menu: None,
            auto_follow_playhead: true,
            resume_after_scrub: false,
            scrub_origin_time: 0.0,
            zoom_velocity: 0.0,
            scroll_velocity: 0.0,
            playhead: Live::new([LABEL_WIDTH as f32, 0.0]),
            playhead_ruler: Live::new([0.0, 0.0]),
            playhead_time: 0.0,
        };
        state.sync_playhead(0.0);
        state
    }
}
impl TimelineState {
    pub(crate) fn new() -> Self {
        Self::default()
    }
    pub(crate) fn toggle_add_menu(&mut self, menu: LaneAddMenu) {
        self.add_menu = if self.add_menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
    }
    pub(crate) fn playhead(&self) -> &Live<[f32; 2]> {
        &self.playhead
    }
    pub(crate) fn playhead_ruler(&self) -> &Live<[f32; 2]> {
        &self.playhead_ruler
    }
    pub(crate) fn set_viewport(
        &mut self,
        width: f32,
        height: f32,
        content_height: f64,
        duration: f64,
    ) {
        if (self.viewport_width - width).abs() > 0.5 || (self.viewport_height - height).abs() > 0.5
        {
            self.viewport_width = width;
            self.viewport_height = height;
        }
        self.scroll_top = clamp_scroll(
            self.scroll_top,
            content_height,
            f64::from(self.viewport_height),
        );
        let max_scroll = self.max_scroll_now(duration);
        self.target_scroll_left = self.target_scroll_left.clamp(0.0, max_scroll);
        self.scroll_left = self.scroll_left.clamp(0.0, max_scroll);
    }
    pub(crate) fn max_scroll(duration: f64, pixels_per_second: f64, viewport_width: f64) -> f64 {
        let visible_width = (viewport_width - LABEL_WIDTH).max(1.0);
        if !duration.is_finite() || duration <= 0.0 {
            return 0.0;
        }
        let content_width = time_to_x(duration, pixels_per_second);
        if !content_width.is_finite() || content_width <= visible_width {
            return 0.0;
        }
        (content_width - visible_width + 16.0).max(0.0)
    }
    fn max_scroll_now(&self, duration: f64) -> f64 {
        Self::max_scroll(
            duration,
            self.target_pixels_per_second,
            f64::from(self.viewport_width),
        )
    }
    pub(crate) fn visible_range(&self) -> TimeRange {
        visible_time_range(
            self.scroll_left,
            f64::from(self.viewport_width),
            self.pixels_per_second,
            LABEL_WIDTH,
            120.0,
        )
    }
    pub(crate) fn x_for_time(&self, time: f64) -> f64 {
        LABEL_WIDTH + time_to_x(time, self.pixels_per_second) - self.scroll_left
    }
    pub(crate) fn time_at(&self, x: f64) -> f64 {
        time_at_cursor(self.scroll_left, x, self.pixels_per_second, LABEL_WIDTH)
    }
    pub(crate) fn visible_x_for_time(&self, time: f64) -> Option<f64> {
        track_viewport_x(
            self.x_for_time(time),
            f64::from(self.viewport_width),
            LABEL_WIDTH,
        )
    }
    pub(crate) fn playhead_visible(&self) -> bool {
        self.visible_x_for_time(self.playhead_time).is_some()
    }
    pub(crate) fn sync_playhead(&mut self, time: f64) {
        self.playhead_time = time.max(0.0);
        match self.visible_x_for_time(self.playhead_time) {
            Some(x) => {
                let x = x as f32;
                self.playhead.set([x, 0.0]);
                self.playhead_ruler.set([x - LABEL_WIDTH as f32, 0.0]);
            }
            None => {
                self.playhead.set([HIDDEN_PLAYHEAD_X, 0.0]);
                self.playhead_ruler.set([HIDDEN_PLAYHEAD_X, 0.0]);
            }
        }
    }
    pub(crate) fn resync_playhead(&mut self) {
        self.sync_playhead(self.playhead_time);
    }
    pub(crate) fn poll(&mut self, time: f64, dt: f64, duration: f64) -> bool {
        let max_scroll = self.max_scroll_now(duration);
        self.target_scroll_left = self.target_scroll_left.clamp(0.0, max_scroll);
        let spring = |value: f64, velocity: f64, target: f64, clamp: fn(f64) -> f64| {
            let (next, next_velocity) = spring_step(value, velocity, target, dt);
            if (next - target).abs() <= SPRING_REST && next_velocity.abs() <= SPRING_REST {
                if (value - target).abs() > f64::EPSILON {
                    (target, 0.0, true)
                } else {
                    (value, velocity, false)
                }
            } else {
                (clamp(next), next_velocity, true)
            }
        };
        let (pixels, zoom_velocity, zoom_changed) = spring(
            self.pixels_per_second,
            self.zoom_velocity,
            self.target_pixels_per_second,
            clamp_pixels_per_second,
        );
        self.pixels_per_second = pixels;
        self.zoom_velocity = zoom_velocity;
        let (scroll, scroll_velocity, scroll_changed) = spring(
            self.scroll_left,
            self.scroll_velocity,
            self.target_scroll_left,
            |v| v.max(0.0),
        );
        self.scroll_left = scroll;
        self.scroll_velocity = scroll_velocity;
        let changed = zoom_changed || scroll_changed;
        let clamped = self.scroll_left.clamp(0.0, max_scroll);
        if (clamped - self.scroll_left).abs() > f64::EPSILON {
            self.scroll_left = clamped;
            self.scroll_velocity = 0.0;
        }
        self.sync_playhead(time);
        changed
    }
    pub(crate) fn zoom_to(&mut self, pixels_per_second: f64, anchor_x: Option<f32>, duration: f64) {
        let next = clamp_pixels_per_second(pixels_per_second);
        let offset = f64::from(anchor_x.unwrap_or(self.viewport_width * 0.5));
        let anchor_time = self.time_at(offset);
        self.target_pixels_per_second = next;
        let max_scroll = Self::max_scroll(duration, next, f64::from(self.viewport_width));
        self.target_scroll_left =
            anchored_scroll_left(anchor_time, next, offset, LABEL_WIDTH).clamp(0.0, max_scroll);
        self.scroll_left = self.scroll_left.clamp(0.0, max_scroll);
        if self.scroll_left > self.target_scroll_left {
            self.scroll_left = self.target_scroll_left;
        }
        self.scroll_velocity = 0.0;
    }
    pub(crate) fn zoom_by(&mut self, factor: f64, anchor_x: Option<f32>, duration: f64) {
        self.zoom_to(self.target_pixels_per_second * factor, anchor_x, duration);
    }
    pub(crate) fn zoom_fraction_to(&mut self, fraction: f64, anchor_x: Option<f32>, duration: f64) {
        self.zoom_to(
            super::geometry::pixels_per_second_at(fraction),
            anchor_x,
            duration,
        );
    }
    pub(crate) fn zoom_fraction(&self) -> f64 {
        zoom_fraction(self.target_pixels_per_second)
    }
    pub(crate) fn fit(&mut self, duration: f64) {
        let width = f64::from(self.viewport_width) - LABEL_WIDTH;
        self.target_pixels_per_second = fit_pixels_per_second(duration, width);
        self.target_scroll_left = 0.0;
        self.scroll_top = 0.0;
    }
    pub(crate) fn scroll_by(&mut self, dx: f64, dy: f64, content_height: f64, duration: f64) {
        let dx = if dx.is_finite() { dx } else { 0.0 };
        let dy = if dy.is_finite() { dy } else { 0.0 };
        let viewport = f64::from(self.viewport_height);
        let max_scroll = self.max_scroll_now(duration);
        if dx.abs() > f64::EPSILON {
            self.auto_follow_playhead = false;
        }
        self.target_scroll_left = (self.target_scroll_left - dx).clamp(0.0, max_scroll);
        self.scroll_left = (self.scroll_left - dx).clamp(0.0, max_scroll);
        self.scroll_velocity = 0.0;
        self.scroll_top = clamp_scroll(self.scroll_top + dy, content_height, viewport);
        self.resync_playhead();
    }
    pub(crate) fn select_clip(&mut self, clip_id: &ClipId, store: &mut ezdit_model::Store) {
        self.selected_blur = None;
        self.selected_segments.clear();
        self.selection_anchor = Some(clip_id.clone());
        if self.selected_clips.len() != 1 || !self.selected_clips.contains(clip_id) {
            self.selected_clips.clear();
            self.selected_clips.insert(clip_id.clone());
        }
        self.selection = Some(TimelineSelection::Clip(clip_id.to_string()));
        store.select_clip(Some(clip_id.clone()));
    }
    pub(crate) fn toggle_clip(&mut self, clip_id: &ClipId, store: &mut ezdit_model::Store) {
        self.selected_blur = None;
        self.selected_segments.clear();
        if !self.selected_clips.remove(clip_id) {
            self.selected_clips.insert(clip_id.clone());
            self.selection_anchor = Some(clip_id.clone());
        }
        self.sync_primary_selection(Some(clip_id), store);
    }
    pub(crate) fn select_clip_range(
        &mut self,
        project: &Project,
        clip_id: &ClipId,
        store: &mut ezdit_model::Store,
    ) {
        self.selected_blur = None;
        self.selected_segments.clear();
        let order = clip_order(project);
        let Some(target) = order.iter().position(|id| id == clip_id) else {
            self.select_clip(clip_id, store);
            return;
        };
        let anchor = self
            .selection_anchor
            .as_ref()
            .and_then(|anchor| order.iter().position(|id| id == anchor))
            .unwrap_or(target);
        let (lo, hi) = if anchor <= target {
            (anchor, target)
        } else {
            (target, anchor)
        };
        self.selected_clips = order[lo..=hi].iter().cloned().collect();
        self.selection = Some(TimelineSelection::Clip(clip_id.to_string()));
        store.select_clip(Some(clip_id.clone()));
        if self.selection_anchor.is_none() {
            self.selection_anchor = Some(clip_id.clone());
        }
    }
    fn primary_of(&self, preferred: Option<&ClipId>) -> Option<ClipId> {
        preferred
            .filter(|id| self.selected_clips.contains(*id))
            .cloned()
            .or_else(|| {
                self.selection_anchor
                    .as_ref()
                    .filter(|id| self.selected_clips.contains(*id))
                    .cloned()
            })
            .or_else(|| self.selected_clips.iter().next().cloned())
    }
    pub(crate) fn replace_selection(
        &mut self,
        clips: HashSet<ClipId>,
        store: &mut ezdit_model::Store,
    ) {
        self.selected_segments.clear();
        self.selected_clips = clips;
        let primary = self.primary_of(None);
        self.selection = primary
            .as_ref()
            .map(|id| TimelineSelection::Clip(id.to_string()));
        if self.selection_anchor.is_none() {
            self.selection_anchor = primary.clone();
        } else if primary.is_none() {
            self.selection_anchor = None;
        }
        store.select_clip(primary);
    }
    fn selected_segment_snapshot(&self) -> HashSet<SegmentRef> {
        let mut segments = self.selected_segments.clone();
        if let Some(segment) = self.selection.as_ref().and_then(SegmentRef::from_selection) {
            segments.insert(segment);
        }
        if let Some(blur) = &self.selected_blur {
            segments.insert(SegmentRef::Blur(blur.clone()));
        }
        segments
    }
    pub(crate) fn begin_marquee(&mut self, x: f64, y: f64, additive: bool) {
        let (base, base_segments) = if additive {
            (
                self.selected_clips.clone(),
                self.selected_segment_snapshot(),
            )
        } else {
            (HashSet::new(), HashSet::new())
        };
        self.selected_blur = None;
        self.marquee = Some(Marquee {
            start_x: x,
            start_y: y,
            current_x: x,
            current_y: y,
            additive,
            base,
            base_segments,
        });
        self.drag = Some(Drag::Marquee);
    }
    pub(crate) fn update_marquee(&mut self, x: f64, y: f64) {
        if let Some(marquee) = self.marquee.as_mut() {
            marquee.current_x = x;
            marquee.current_y = y;
        }
    }
    pub(crate) fn apply_marquee(
        &mut self,
        clips: Vec<ClipId>,
        segments: Vec<SegmentRef>,
        store: &mut ezdit_model::Store,
    ) {
        let Some(marquee) = self.marquee.as_ref() else {
            return;
        };
        let mut next = if marquee.additive {
            marquee.base.clone()
        } else {
            HashSet::new()
        };
        next.extend(clips);
        let mut next_segments = if marquee.additive {
            marquee.base_segments.clone()
        } else {
            HashSet::new()
        };
        next_segments.extend(segments);
        self.replace_selection(next, store);
        self.selected_segments = next_segments;
        self.selected_blur = None;
    }
    fn sync_primary_selection(
        &mut self,
        preferred: Option<&ClipId>,
        store: &mut ezdit_model::Store,
    ) {
        if self.selected_clips.is_empty() {
            self.selection = None;
            self.selection_anchor = None;
            store.select_clip(None);
            return;
        }
        let Some(primary) = self.primary_of(preferred) else {
            return;
        };
        self.selection = Some(TimelineSelection::Clip(primary.to_string()));
        self.selection_anchor = Some(primary.clone());
        store.select_clip(Some(primary));
    }
    pub(crate) fn select_segment(&mut self, target: &SegmentRef, store: &mut ezdit_model::Store) {
        self.selected_clips.clear();
        self.selected_segments.clear();
        self.selection_anchor = None;
        self.marquee = None;
        if let SegmentRef::Blur(id) = target {
            self.selected_blur = Some(id.clone());
            self.selection = None;
            store.select_clip(None);
            return;
        }
        self.selected_blur = None;
        self.selection = Some(target.selection());
        store.select_clip(None);
    }
    pub(crate) fn segment_is_selected(&self, target: &SegmentRef) -> bool {
        if self.selected_segments.contains(target) {
            return true;
        }
        match target {
            SegmentRef::Blur(id) => self.selected_blur.as_ref() == Some(id),
            other => self.is_selected(&other.selection()),
        }
    }
    pub(crate) fn clear_selection(&mut self, store: &mut ezdit_model::Store) {
        self.selection = None;
        self.selected_clips.clear();
        self.selected_segments.clear();
        self.selection_anchor = None;
        self.selected_blur = None;
        self.marquee = None;
        store.select_clip(None);
    }
    pub(crate) fn is_selected(&self, selection: &TimelineSelection) -> bool {
        self.selection.as_ref() == Some(selection)
            || self
                .selected_segments
                .iter()
                .any(|segment| &segment.selection() == selection)
    }
    pub(crate) fn clip_is_selected(&self, clip_id: &ClipId) -> bool {
        self.selected_clips.contains(clip_id)
            || matches!(self.selection, Some(TimelineSelection::Clip(ref id)) if id == clip_id.as_str())
    }
    pub(crate) fn marquee_bounds(&self) -> Option<[f32; 4]> {
        self.marquee.as_ref().map(Marquee::bounds)
    }
    pub(crate) fn begin_clip_drag(
        &mut self,
        project: &Project,
        clip_id: &ClipId,
        track_id: &TrackId,
    ) {
        let Some(clip) = project.find_clip(clip_id) else {
            return;
        };
        let members = if self.selected_clips.contains(clip_id) && self.selected_clips.len() > 1 {
            self.selected_clips
                .iter()
                .filter_map(|id| {
                    let track = project.find_track_of_clip(id)?;
                    if track.locked {
                        return None;
                    }
                    let clip = project.find_clip(id)?;
                    Some(ClipMember {
                        clip_id: id.clone(),
                        track_id: track.id.clone(),
                        origin_start: clip.start,
                    })
                })
                .collect()
        } else {
            vec![ClipMember {
                clip_id: clip_id.clone(),
                track_id: track_id.clone(),
                origin_start: clip.start,
            }]
        };
        self.drag = Some(Drag::Clip(ClipDrag {
            original: project.clone(),
            clip_id: clip_id.clone(),
            source_track: track_id.clone(),
            origin_start: clip.start,
            duration: clip.duration,
            pending_track: None,
            pending_start: clip.start,
            members,
        }));
    }
    pub(crate) fn begin_trim(&mut self, project: &Project, clip_id: &ClipId, edge: Edge) {
        self.drag = Some(Drag::Trim(TrimDrag {
            original: project.clone(),
            clip_id: clip_id.clone(),
            edge,
        }));
    }
    pub(crate) fn begin_fade(&mut self, project: &Project, origin_fade: f64) {
        self.drag = Some(Drag::Fade(FadeDrag {
            original: project.clone(),
            origin_fade,
        }));
    }
    pub(crate) fn begin_segment(
        &mut self,
        project: &Project,
        target: SegmentRef,
        edge: Option<Edge>,
        start: f64,
        end_on_timeline: f64,
    ) {
        self.drag = Some(Drag::Segment(SegmentDrag {
            original: project.clone(),
            target,
            edge,
            start,
            end_on_timeline,
        }));
    }
    pub(crate) fn pending_drop_track(&self) -> Option<&TrackId> {
        match self.drag.as_ref() {
            Some(Drag::Clip(drag)) => drag.pending_track.as_ref(),
            _ => None,
        }
    }
    pub(crate) fn end_drag(&mut self) {
        self.drag = None;
        self.guide = None;
        self.marquee = None;
        self.resume_after_scrub = false;
    }
    pub(crate) fn is_scrubbing(&self) -> bool {
        matches!(self.drag, Some(Drag::Scrub))
    }
    fn scrub_to(&mut self, transport: &Transport, x: f64, duration: f64) -> f64 {
        let time = self.time_at(x).clamp(0.0, duration.max(0.0));
        transport.seek(time);
        self.sync_playhead(time);
        time
    }
    /// Starts a playhead scrub at `x`. If playback was running it is paused
    /// (and remembered in `resume_after_scrub`) so the playback clock and
    /// timeline auto-follow cannot fight the pointer for the whole drag.
    /// Returns whether playback should resume when the scrub ends.
    pub(crate) fn begin_scrub(&mut self, transport: &Transport, x: f64, duration: f64) -> bool {
        if self.is_scrubbing() {
            self.update_scrub(transport, x, duration);
            return self.resume_after_scrub;
        }
        self.resume_after_scrub = transport.is_playing();
        self.scrub_origin_time = transport.time();
        if self.resume_after_scrub {
            transport.pause();
        }
        self.auto_follow_playhead = false;
        self.drag = Some(Drag::Scrub);
        self.scrub_to(transport, x, duration);
        self.resume_after_scrub
    }
    /// Moves the playhead to `x` mid-scrub. Playback stays paused and
    /// auto-follow stays off, so repeated moves track the pointer smoothly.
    pub(crate) fn update_scrub(&mut self, transport: &Transport, x: f64, duration: f64) -> f64 {
        if !self.is_scrubbing() {
            self.begin_scrub(transport, x, duration);
            return self.playhead_time;
        }
        self.auto_follow_playhead = false;
        self.scrub_to(transport, x, duration)
    }
    /// Ends a scrub. Returns the final time (the pre-scrub time when
    /// `cancelled`) and whether playback was running at scrub start, so the
    /// caller can seek once and resume. `None` when not scrubbing.
    pub(crate) fn end_scrub(
        &mut self,
        transport: &Transport,
        cancelled: bool,
    ) -> Option<(f64, bool)> {
        if !self.is_scrubbing() {
            return None;
        }
        let resume = self.resume_after_scrub;
        let time = if cancelled {
            self.scrub_origin_time
        } else {
            self.playhead_time
        };
        transport.seek(time);
        self.sync_playhead(time);
        self.end_drag();
        self.auto_follow_playhead = true;
        Some((time, resume))
    }
    pub(crate) fn follow_playhead(&mut self, time: f64) -> bool {
        if self.is_scrubbing() || !self.auto_follow_playhead {
            return false;
        }
        let viewport = f64::from(self.viewport_width);
        if !viewport.is_finite() || viewport <= LABEL_WIDTH + 48.0 {
            return false;
        }
        let x = self.x_for_time(time);
        let right = viewport - 48.0;
        if x <= right && x >= LABEL_WIDTH {
            return false;
        }
        let next_scroll = (time_to_x(time, self.pixels_per_second) - 48.0).max(0.0);
        let changed = (next_scroll - self.scroll_left).abs() > 1e-9;
        self.target_scroll_left = next_scroll;
        self.scroll_left = next_scroll;
        self.scroll_velocity = 0.0;
        changed
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn scrubbing_state() -> (TimelineState, Transport) {
        let mut state = TimelineState::new();
        state.pixels_per_second = 100.0;
        state.target_pixels_per_second = 100.0;
        state.set_viewport(1000.0, 600.0, 600.0, 100.0);
        state.scroll_left = 0.0;
        state.target_scroll_left = 0.0;
        (state, Transport::new(100.0))
    }
    fn x_at(time: f64) -> f64 {
        LABEL_WIDTH + time * 100.0
    }

    #[test]
    fn scrub_while_playing_pauses_then_resumes_at_final_time() {
        let (mut state, transport) = scrubbing_state();
        transport.play();
        assert!(transport.advance(2.0), "playback clock reaches t=2");
        assert!(transport.is_playing());

        // Scrub start pauses playback and remembers to resume.
        let resume = state.begin_scrub(&transport, x_at(10.0), 100.0);
        assert!(resume);
        assert!(state.resume_after_scrub);
        assert!(state.is_scrubbing());
        assert!(!transport.is_playing(), "scrub start pauses the transport");
        assert!((transport.time() - 10.0).abs() < 1e-9);
        assert!(!state.auto_follow_playhead);

        // Mid-drag updates track the pointer; the clock cannot fight them.
        state.update_scrub(&transport, x_at(30.0), 100.0);
        assert!((transport.time() - 30.0).abs() < 1e-9);
        assert!(
            !transport.advance(5.0),
            "a paused transport ignores clock advances"
        );
        assert!((transport.time() - 30.0).abs() < 1e-9);
        assert!(!state.follow_playhead(30.0), "follow stays off mid-scrub");
        assert_eq!(state.scroll_left, 0.0);
        assert!(
            state.resume_after_scrub,
            "resume flag survives move updates"
        );

        // Release ends the scrub at the final time, flagged for resume.
        let ended = state.end_scrub(&transport, false);
        assert_eq!(ended, Some((30.0, true)));
        assert!((transport.time() - 30.0).abs() < 1e-9);
        assert!(!state.is_scrubbing());
        assert!(!state.resume_after_scrub);
        assert!(state.auto_follow_playhead);
        assert_eq!(state.end_scrub(&transport, false), None);
    }

    #[test]
    fn scrub_while_paused_stays_paused_and_cancel_restores_origin() {
        let (mut state, transport) = scrubbing_state();
        transport.seek(4.0);
        assert!(!state.begin_scrub(&transport, x_at(20.0), 100.0));
        assert!((transport.time() - 20.0).abs() < 1e-9);
        assert_eq!(state.end_scrub(&transport, false), Some((20.0, false)));
        assert!(!transport.is_playing());

        // A cancelled scrub while playing rewinds to the origin and resumes there.
        let (mut state, transport) = scrubbing_state();
        transport.play();
        transport.advance(3.0);
        assert!(state.begin_scrub(&transport, x_at(50.0), 100.0));
        assert_eq!(state.end_scrub(&transport, true), Some((3.0, true)));
        assert!((transport.time() - 3.0).abs() < 1e-9);
    }
}
