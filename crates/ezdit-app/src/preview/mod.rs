//! The preview workstream: stage viewport, selection overlay and compositor feed.
pub(crate) mod actions;
pub mod gesture;
pub(crate) mod gpu;
pub(crate) mod overlay;
pub(crate) mod render;
pub(crate) mod viewport;
pub(crate) mod welcome;
use ezdit_core::{Point, Rect, Viewport};
use ezdit_editor::preview_gestures::{self, SnapGuide};
use ezdit_model::{BlurBlockId, ClipId, CropRect, Project, Store, Transform};
pub(crate) use gpu::{PREVIEW_MARK, PreviewCompositor};
pub(crate) use overlay::stage;
use rune::{Key, KeyEvent, NativeSurface};
pub(crate) use viewport::ViewportState;
pub(crate) use welcome::welcome;
pub(crate) struct Preview {
    pub(crate) view: ViewportState,
    pub(crate) selection: Vec<ClipId>,
    pub(crate) gesture: Option<gesture::Gesture>,
    pub(crate) crop_edit: bool,
    pub(crate) aspect_lock: bool,
    pub(crate) selected_blur: Option<BlurBlockId>,
    pub(crate) shift_held: bool,
    pub(crate) guides: Vec<SnapGuide>,
    pub(crate) marquee: Option<Rect>,
    pub(crate) status: Option<String>,
    reported_status: Option<String>,
    dirty: bool,
}
impl Preview {
    pub(crate) fn new(canvas_width: f64, canvas_height: f64) -> Self {
        Self {
            view: ViewportState::new(canvas_width, canvas_height),
            selection: Vec::new(),
            gesture: None,
            crop_edit: false,
            aspect_lock: false,
            selected_blur: None,
            shift_held: false,
            guides: Vec::new(),
            marquee: None,
            status: None,
            reported_status: None,
            dirty: true,
        }
    }
    pub(crate) fn layout(&mut self, width: f32, height: f32) {
        if self.view.layout(width, height) {
            self.dirty = true;
        }
    }
    pub(crate) fn request_render(&mut self) {
        self.dirty = true;
    }
    fn pixel_viewport(&self, pixels: [u32; 2]) -> Option<Viewport> {
        self.view.target_viewport(pixels)
    }
    pub(crate) fn set_media_engine(&mut self, _engine: std::sync::Arc<ezdit_media::MediaEngine>) {
        self.dirty = true;
    }
    pub(crate) fn set_matte_source(&mut self, _mattes: Option<ezdit_ml::ProjectMattes>) {
        self.dirty = true;
    }
    pub(crate) fn sync_selection(&mut self, store: &Store) {
        if self.gesture.is_some() {
            return;
        }
        let stored = store.selected_clip().cloned();
        match stored {
            None => {
                if !self.selection.is_empty() {
                    self.selection.clear();
                }
            }
            Some(id) => {
                if !self.selection.contains(&id) {
                    self.selection = vec![id];
                }
            }
        }
    }
    pub(crate) fn tick(
        &mut self,
        _time: f64,
        store: &Store,
        _surface: &NativeSurface,
        _dpr: f64,
    ) -> bool {
        self.sync_selection(store);
        self.dirty = false;
        let changed = self.status != self.reported_status;
        if changed {
            self.reported_status.clone_from(&self.status);
        }
        changed
    }
    pub(crate) fn keep_aspect(&self) -> bool {
        self.aspect_lock || self.shift_held
    }
    pub(crate) fn handle_key(&mut self, event: &KeyEvent, store: &mut Store) -> bool {
        self.shift_held = event.mods.shift;
        if event.mods.cmd || event.mods.ctrl || event.mods.alt || event.mods.logo {
            return false;
        }
        match &event.key {
            Key::Text(text) => {
                let center = Point::new(self.view.stage.width / 2.0, self.view.stage.height / 2.0);
                let changed = match text.as_str() {
                    "0" => {
                        self.view.reset();
                        true
                    }
                    "+" | "=" => self.view.zoom_at(center, 1.2),
                    "-" | "_" => self.view.zoom_at(center, 1.0 / 1.2),
                    _ => false,
                };
                if changed {
                    self.request_render();
                }
                changed
            }
            Key::Escape => {
                if self.selection.is_empty() && self.selected_blur.is_none() {
                    return false;
                }
                self.selection.clear();
                self.crop_edit = false;
                self.selected_blur = None;
                store.select_clip(None);
                self.request_render();
                true
            }
            Key::Delete | Key::Backspace => {
                let ids = self.selection.clone();
                if ids.is_empty() {
                    return false;
                }
                let changed = store.execute(
                    "Delete clips",
                    Box::new(move |project| {
                        let mut changed = false;
                        for track in &mut project.tracks {
                            let before = track.clips.len();
                            track.clips.retain(|clip| !ids.contains(&clip.id));
                            changed |= track.clips.len() != before;
                        }
                        changed
                    }),
                );
                if changed {
                    self.selection.clear();
                    self.selected_blur = None;
                    store.select_clip(None);
                    self.request_render();
                }
                true
            }
            Key::Left | Key::Right | Key::Up | Key::Down => {
                if self.selection.is_empty() {
                    return false;
                }
                let step = if event.mods.shift { 10.0 } else { 1.0 };
                let (dx, dy) = match &event.key {
                    Key::Left => (-step, 0.0),
                    Key::Right => (step, 0.0),
                    Key::Up => (0.0, -step),
                    Key::Down => (0.0, step),
                    _ => (0.0, 0.0),
                };
                let drafts: Vec<(ClipId, Transform)> = self
                    .selection
                    .iter()
                    .filter_map(|id| store.project().find_clip(id))
                    .map(|clip| {
                        (
                            clip.id.clone(),
                            preview_gestures::sanitize_transform(
                                &preview_gestures::translate_transform(&clip.transform, dx, dy),
                            ),
                        )
                    })
                    .collect();
                if drafts.is_empty() {
                    return false;
                }
                store.begin_transaction("Nudge clips");
                apply_transforms(store, &drafts);
                store.commit_transaction();
                self.request_render();
                true
            }
            _ => false,
        }
    }
}
fn edit(
    store: &mut Store,
    label: &'static str,
    op: impl FnOnce(&mut Project) -> bool + Send + 'static,
) -> bool {
    store.execute(label, Box::new(op))
}
/// Applies a batch of transforms as one edit.
pub fn apply_transforms(store: &mut Store, drafts: &[(ClipId, Transform)]) -> bool {
    if drafts.is_empty() {
        return false;
    }
    let drafts = drafts.to_vec();
    edit(store, "Transform clips", move |project| {
        let mut changed = false;
        for track in &mut project.tracks {
            for clip in &mut track.clips {
                if let Some((_, transform)) = drafts.iter().find(|(id, _)| id == &clip.id)
                    && clip.transform != *transform
                {
                    clip.transform = *transform;
                    changed = true;
                }
            }
        }
        changed
    })
}
pub(crate) fn apply_crop(store: &mut Store, clip_id: &ClipId, crop: CropRect) -> bool {
    let clip_id = clip_id.clone();
    edit(store, "Crop clip", move |project| {
        for track in &mut project.tracks {
            for clip in &mut track.clips {
                if clip.id == clip_id && clip.crop != Some(crop) {
                    clip.crop = Some(crop);
                    return true;
                }
            }
        }
        false
    })
}
pub(crate) fn apply_blur(store: &mut Store, block: ezdit_model::BlurBlock) -> bool {
    edit(store, "Edit blur", move |project| {
        let Some(blocks) = project.blurs.as_mut() else {
            return false;
        };
        let Some(existing) = blocks.iter_mut().find(|candidate| candidate.id == block.id) else {
            return false;
        };
        if *existing == block {
            return false;
        }
        *existing = block;
        true
    })
}
