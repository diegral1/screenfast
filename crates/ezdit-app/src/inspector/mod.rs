use crate::ui::{self, ElExt};
use crate::{icons, theme::palette};
use ezdit_model::{
    BackgroundType, BlurBlockId, CameraFocusId, CameraFocusSegment, Caption, CaptionId,
    CaptionPatch, Clip, ClipId, ClipKind, ClipPatch, KeystrokeId, KeystrokeStylePatch, Project,
    TransformPatch, ZoomId, ZoomSegment,
};
use rune::edit::TextEdit;
use rune::{El, col, icon};
use std::sync::Arc;
pub(crate) mod pure;
mod sections;
mod widgets;
pub(crate) use widgets::Swatch;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Clip,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LeftTab {
    #[default]
    Media,
    Canvas,
    Effects,
    Cursor,
    Audio,
    Text,
}
const LEFT_TAB_KEYS: [&str; 6] = ["media", "canvas", "effects", "cursor", "audio", "text"];
const LEFT_TAB_LABELS: [&str; 6] = ["Media", "Canvas", "Effects", "Cursor", "Audio", "Text"];
const LEFT_TAB_TITLES: [&str; 6] = [
    "MEDIA",
    "CANVAS & BACKGROUND",
    "EFFECTS",
    "CURSOR",
    "AUDIO",
    "TEXT & CAPTIONS",
];
const LEFT_TAB_GLYPHS: [&rune::text::Icon; 6] = [
    &icons::FolderOpen,
    &icons::Monitor,
    &icons::Sparkles,
    &icons::Pointer,
    &icons::Volume,
    &icons::Captions,
];
impl LeftTab {
    pub(crate) const ALL: [Self; 6] = [
        Self::Media,
        Self::Canvas,
        Self::Effects,
        Self::Cursor,
        Self::Audio,
        Self::Text,
    ];
    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .unwrap_or_default()
    }
    pub(crate) fn key(self) -> &'static str {
        LEFT_TAB_KEYS[self.index()]
    }
    pub(crate) fn label(self) -> &'static str {
        LEFT_TAB_LABELS[self.index()]
    }
    pub(crate) fn title(self) -> &'static str {
        LEFT_TAB_TITLES[self.index()]
    }
    pub(crate) fn glyph(self) -> &'static rune::text::Icon {
        LEFT_TAB_GLYPHS[self.index()]
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ContextPanel {
    Clip(ClipId),
    Zoom(ZoomId),
    Blur(BlurBlockId),
    CameraFocus(CameraFocusId),
    Caption(CaptionId),
    Keystroke(KeystrokeId),
}
impl ContextPanel {
    fn parts(&self) -> (&'static str, &'static str, &str) {
        match self {
            Self::Clip(id) => ("clip-", "CLIP", id.as_str()),
            Self::Zoom(id) => ("zoom-", "ZOOM", id.as_str()),
            Self::Blur(id) => ("blur-", "BLUR", id.as_str()),
            Self::CameraFocus(id) => ("camera-focus-", "CAMERA", id.as_str()),
            Self::Caption(id) => ("caption-", "CAPTION", id.as_str()),
            Self::Keystroke(id) => ("keystroke-", "KEYSTROKE", id.as_str()),
        }
    }
    pub(crate) fn key(&self) -> String {
        let (prefix, _, id) = self.parts();
        format!("{prefix}{id}")
    }
    pub(crate) fn badge(&self) -> &'static str {
        self.parts().1
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    Transform,
    Appearance,
    Webcam,
    Cursor,
    Zoom,
    ZoomSegment,
    CameraFocusSegment,
    Captions,
    Keys,
    Blur,
    Background,
    Audio,
    Canvas,
}
const SECTION_META: [(Section, &str, &str, &rune::text::Icon); 13] = [
    (
        Section::Transform,
        "transform",
        "TRANSFORM",
        &icons::Maximize,
    ),
    (
        Section::Appearance,
        "appearance",
        "APPEARANCE",
        &icons::Wand,
    ),
    (Section::Webcam, "webcam", "WEBCAM", &icons::Video),
    (Section::Cursor, "cursor", "CURSOR", &icons::Pointer),
    (Section::Zoom, "zoom", "ZOOM", &icons::ZoomIn),
    (
        Section::ZoomSegment,
        "zoom-segment",
        "ZOOM SEGMENT",
        &icons::ZoomIn,
    ),
    (
        Section::CameraFocusSegment,
        "camera-focus-segment",
        "CAMERA FULLSCREEN",
        &icons::Maximize,
    ),
    (Section::Captions, "captions", "CAPTIONS", &icons::Captions),
    (Section::Keys, "keys", "KEYS", &icons::Keyboard),
    (Section::Blur, "blur", "BLUR / REDACTION", &icons::Eye),
    (
        Section::Background,
        "background",
        "BACKGROUND",
        &icons::Image,
    ),
    (Section::Audio, "audio", "AUDIO", &icons::Volume),
    (Section::Canvas, "canvas", "CANVAS", &icons::Monitor),
];
impl Section {
    pub(crate) const ALL: [Self; 13] = [
        Self::Transform,
        Self::Appearance,
        Self::Webcam,
        Self::Cursor,
        Self::Zoom,
        Self::ZoomSegment,
        Self::CameraFocusSegment,
        Self::Captions,
        Self::Keys,
        Self::Blur,
        Self::Background,
        Self::Audio,
        Self::Canvas,
    ];
    fn meta(self) -> (&'static str, &'static str, &'static rune::text::Icon) {
        let (_, key, title, glyph) = SECTION_META[self.index()];
        (key, title, glyph)
    }
    pub(crate) fn key(self) -> &'static str {
        self.meta().0
    }
    pub(crate) fn title(self) -> &'static str {
        self.meta().1
    }
    pub(crate) fn glyph(self) -> &'static rune::text::Icon {
        self.meta().2
    }
    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .unwrap_or_default()
    }
}
pub(crate) struct InspectorUi {
    pub(crate) tab: Tab,
    pub(crate) left_tab: LeftTab,
    pub(crate) context: Option<ContextPanel>,
    pub(crate) selected_zoom: Option<ZoomId>,
    pub(crate) selected_caption: Option<CaptionId>,
    pub(crate) selected_blur: Option<BlurBlockId>,
    pub(crate) selected_camera_focus: Option<CameraFocusId>,
    pub(crate) selected_keystroke: Option<KeystrokeId>,
    pub(crate) caption_edit: TextEdit,
    pub(crate) caption_edit_id: Option<CaptionId>,
    pub(crate) keystroke_edit: TextEdit,
    pub(crate) keystroke_edit_id: Option<KeystrokeId>,
    open: [bool; Section::ALL.len()],
}
impl InspectorUi {
    pub(crate) fn new() -> Self {
        Self {
            tab: Tab::Clip,
            left_tab: LeftTab::Media,
            context: None,
            selected_zoom: None,
            selected_caption: None,
            selected_blur: None,
            selected_camera_focus: None,
            selected_keystroke: None,
            caption_edit: TextEdit::new(""),
            caption_edit_id: None,
            keystroke_edit: TextEdit::new(""),
            keystroke_edit_id: None,
            open: [true; Section::ALL.len()],
        }
    }
    pub(crate) fn is_open(&self, section: Section) -> bool {
        self.open[section.index()]
    }
    pub(crate) fn toggle(&mut self, section: Section) {
        let index = section.index();
        self.open[index] = !self.open[index];
    }
    pub(crate) fn open_context(&mut self, context: ContextPanel) {
        self.context = Some(context);
    }
    pub(crate) fn close_context(&mut self) {
        self.context = None;
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BlurStatus {
    Ready,
    Preparing(f64),
    MissingModel,
    Downloading(f64),
    Failed(String),
}
pub(crate) trait Host: 'static {
    fn project(&self) -> &Project;
    fn project_arc(&self) -> Arc<Project>;
    fn playhead(&self) -> f64;
    fn selected_clip(&self) -> Option<ClipId>;
    fn ui(&self) -> &InspectorUi;
    fn ui_mut(&mut self) -> &mut InspectorUi;
    fn commit(&mut self, label: &'static str, next: Arc<Project>);
    fn begin_gesture(&mut self, label: &'static str);
    fn end_gesture(&mut self);
    fn edit_project(&mut self, label: &'static str, edit: impl FnOnce(&mut Project) -> bool) {
        let current = self.project_arc();
        let mut next = (*current).clone();
        if !edit(&mut next) {
            return;
        }
        next.updated_at = ezdit_model::now_iso8601();
        self.commit(label, Arc::new(next));
    }
    fn commit_op(&mut self, label: &'static str, op: impl FnOnce(&Arc<Project>) -> Arc<Project>) {
        let project = self.project_arc();
        let next = op(&project);
        self.commit(label, next);
    }
    fn edit_clip(&mut self, label: &'static str, clip_id: &ClipId, patch: ClipPatch) {
        self.commit_op(label, |p| ezdit_model::update_clip(p, clip_id, patch));
    }
    fn edit_transform(&mut self, label: &'static str, clip_id: &ClipId, patch: TransformPatch) {
        self.commit_op(label, |p| {
            ezdit_model::set_clip_transform(p, clip_id, patch)
        });
    }
    fn set_volume(&mut self, label: &'static str, clip_id: &ClipId, volume: f64) {
        self.commit_op(label, |p| ezdit_model::set_clip_volume(p, clip_id, volume));
    }
    fn edit_caption(&mut self, label: &'static str, caption_id: &CaptionId, patch: CaptionPatch) {
        self.commit_op(label, |p| ezdit_model::update_caption(p, caption_id, patch));
    }
    fn set_captions(&mut self, label: &'static str, captions: Vec<Caption>) {
        self.commit_op(label, |p| ezdit_model::set_project_captions(p, captions));
    }
    fn set_zooms(&mut self, label: &'static str, zooms: Vec<ZoomSegment>) {
        self.commit_op(label, |p| ezdit_model::set_project_zooms(p, zooms));
    }
    fn set_blurs(&mut self, label: &'static str, blurs: Vec<ezdit_model::BlurBlock>) {
        self.commit_op(label, |p| ezdit_model::set_project_blurs(p, blurs));
    }
    fn add_camera_focus(&mut self, label: &'static str, segment: CameraFocusSegment) {
        self.commit_op(label, |p| ezdit_model::add_camera_focus(p, segment));
    }
    fn remove_camera_focus(&mut self, label: &'static str, id: &CameraFocusId) {
        self.commit_op(label, |p| ezdit_model::remove_camera_focus(p, id));
    }
    fn set_keystrokes(&mut self, label: &'static str, chips: Vec<ezdit_model::KeystrokeChip>) {
        self.commit_op(label, |p| ezdit_model::set_project_keystrokes(p, chips));
    }
    fn edit_keystroke_style(&mut self, label: &'static str, patch: KeystrokeStylePatch) {
        self.commit_op(label, |p| ezdit_model::update_keystroke_style(p, patch));
    }
    fn set_all_caption_positions(&mut self, position: ezdit_model::CaptionPosition) {
        self.commit_op("Caption position", |p| {
            ezdit_model::set_all_caption_positions(p, position)
        });
    }
    fn set_all_caption_style(&mut self, style: ezdit_model::CaptionStyle) {
        self.commit_op("Caption style", |p| {
            ezdit_model::set_all_caption_style(p, style)
        });
    }
    fn set_all_caption_preset(&mut self, preset: &'static ezdit_model::CaptionPreset) {
        self.commit_op("Caption preset", |p| {
            ezdit_model::apply_caption_preset_to_all(p, preset)
        });
    }
    fn set_all_keystroke_positions(&mut self, position: ezdit_model::KeystrokePosition) {
        self.commit_op("Keystroke position", |p| {
            ezdit_model::set_all_keystroke_positions(p, position)
        });
    }
    fn can_regenerate_auto_edit(&self, _clip: &ClipId) -> bool {
        false
    }
    fn regenerate_auto_edit(&mut self, _clip: &ClipId) {}
    fn open_captions(&mut self) {}
    fn upload_background(&mut self, _kind: BackgroundType) {}
    fn background_blur_status(&self, _clip: &Clip) -> BlurStatus {
        BlurStatus::Ready
    }
    fn download_matte_model(&mut self) {}
    fn cancel_matte_download(&mut self) {}
}
fn clip_has_embedded_audio(project: &Project, clip: &Clip) -> bool {
    let Some(media_id) = clip.media_id.as_ref() else {
        return false;
    };
    project
        .assets
        .as_deref()
        .unwrap_or_default()
        .iter()
        .find(|asset| &asset.id == media_id)
        .is_some_and(|asset| asset.metadata.has_audio)
}
fn any_id<T, ID: PartialEq>(items: &[T], id: &ID, get: impl Fn(&T) -> &ID) -> bool {
    items.iter().any(|item| get(item) == id)
}
fn find_id<'a, T, ID: PartialEq>(
    items: &'a [T],
    id: &ID,
    get: impl Fn(&T) -> &ID,
) -> Option<&'a T> {
    items.iter().find(|item| get(item) == id)
}
pub(crate) fn context_is_live<S: Host>(state: &S, context: &ContextPanel) -> bool {
    let project = state.project();
    match context {
        ContextPanel::Clip(id) => project.find_clip(id).is_some(),
        ContextPanel::Zoom(id) => {
            any_id(project.zooms.as_deref().unwrap_or_default(), id, |s| &s.id)
        }
        ContextPanel::Blur(id) => {
            any_id(project.blurs.as_deref().unwrap_or_default(), id, |b| &b.id)
        }
        ContextPanel::CameraFocus(id) => any_id(&project.camera_focus, id, |s| &s.id),
        ContextPanel::Caption(id) => any_id(&project.captions, id, |c| &c.id),
        ContextPanel::Keystroke(id) => {
            any_id(project.keystrokes.as_deref().unwrap_or_default(), id, |c| {
                &c.id
            })
        }
    }
}
pub(crate) fn options<S: Host>(state: &S, tab: LeftTab) -> El {
    match state
        .ui()
        .context
        .as_ref()
        .filter(|context| context_is_live(state, context))
    {
        Some(context) => context_options(state, context),
        None => general_options(state, tab),
    }
}
fn options_scroll(body: El) -> El {
    ui::vcol(8.0)
        .key("options-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(rune::ScrollSpec::default())
        .padding(10.0)
        .child(body)
}
fn context_options<S: Host>(state: &S, context: &ContextPanel) -> El {
    let p = palette();
    let project = state.project();
    let header = ui::hrow(7.0)
        .key("options-context-header")
        .h(34.0)
        .px(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(icon(&icons::Sliders, 13.0).color(p.steel))
        .children([ui::section_label(context.badge()), ui::spacer()])
        .child(
            ui::icon_button(
                &icons::ChevronLeft,
                "Back to general options",
                ui::Size::Sm,
                |s: &mut S| s.ui_mut().close_context(),
            )
            .key("options-context/back"),
        );
    let mut body = ui::vcol(8.0)
        .key(format!("options-body/context/{}", context.key()))
        .w_full();
    match context {
        ContextPanel::Clip(id) => {
            let Some(clip) = project.find_clip(id) else {
                return col().key("options-context-missing").w_full().child(header);
            };
            body = body.child(clip_header(clip, project));
            if clip.kind == ClipKind::Audio {
                body = body.child(sections::audio::card(state, clip, false));
            } else {
                body = body.child(sections::transform::view(state, clip));
                if clip.kind == ClipKind::Webcam {
                    body = body.child(sections::webcam::view(state, clip));
                }
                body = body.child(sections::appearance::view(
                    state,
                    clip,
                    clip.kind != ClipKind::Webcam,
                ));
                if clip_has_embedded_audio(project, clip) {
                    body = body.child(sections::audio::card(state, clip, true));
                }
            }
        }
        ContextPanel::Zoom(id) => {
            if let Some(seg) = find_id(project.zooms.as_deref().unwrap_or_default(), id, |s| &s.id)
            {
                body = body.child(sections::zoom_segment::view(state, seg));
            }
        }
        ContextPanel::Blur(id) => {
            if let Some(block) =
                find_id(project.blurs.as_deref().unwrap_or_default(), id, |b| &b.id)
            {
                body = body.child(sections::blur::item(state, block));
            }
        }
        ContextPanel::CameraFocus(id) => {
            if let Some(seg) = find_id(&project.camera_focus, id, |s| &s.id) {
                body = body.child(sections::camera_focus_segment::view(state, seg));
            }
        }
        ContextPanel::Caption(id) => {
            if let Some(caption) = find_id(&project.captions, id, |c| &c.id) {
                body = body.child(sections::captions::item(state, caption));
            }
        }
        ContextPanel::Keystroke(id) => {
            if let Some(chip) =
                find_id(project.keystrokes.as_deref().unwrap_or_default(), id, |c| {
                    &c.id
                })
            {
                body = body.child(sections::keys::item(state, chip));
            }
        }
    }
    ui::vcol(0.0)
        .key("options-context")
        .w_full()
        .h_full()
        .min_h(0.0)
        .children([header, options_scroll(body)])
}
fn general_options<S: Host>(state: &S, tab: LeftTab) -> El {
    let mut body = ui::vcol(8.0)
        .key(format!("options-body/{}", tab.key()))
        .w_full();
    match tab {
        LeftTab::Media => {}
        LeftTab::Canvas => body = body.child(sections::background::view(state)),
        LeftTab::Effects => {
            body = body
                .children([
                    sections::zoom::general(state),
                    sections::blur::general(state),
                ])
                .child(sections::camera_focus_segment::general(state));
        }
        LeftTab::Cursor => body = body.child(sections::cursor::general(state)),
        LeftTab::Audio => body = body.child(sections::audio::general(state)),
        LeftTab::Text => {
            body = body
                .child(sections::captions::general(state))
                .child(sections::keys::general(state));
        }
    }
    options_scroll(body)
}
fn clip_header(clip: &Clip, project: &Project) -> El {
    let p = palette();
    let track = project.find_track_of_clip(&clip.id);
    let kind_glyph = match clip.kind {
        ClipKind::Screen => &icons::Monitor,
        ClipKind::Webcam => &icons::Video,
        ClipKind::Video => &icons::Film,
        ClipKind::Image => &icons::Image,
        ClipKind::Audio => &icons::Music,
    };
    let subtitle = format!(
        "{} · {:.2}s",
        track.map(|track| track.name.as_str()).unwrap_or("Track"),
        clip.duration
    );
    ui::hrow(8.0)
        .w_full()
        .child(
            ui::surface_box(6.0, p.raised, p.line_strong)
                .size(30.0, 30.0)
                .centered()
                .child(icon(kind_glyph, 15.0).color(p.muted)),
        )
        .child(
            ui::vcol(0.0)
                .grow(1.0)
                .min_w(0.0)
                .child(ui::body(clip.name.clone(), p.ink).truncate())
                .child(ui::caption(subtitle, p.faint).truncate()),
        )
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{drag as tk_drag, tap};
    use ezdit_model::{Clip, ClipId, Project, Store, create_demo_project};
    use rune::{Cx, El, Runtime};
    use std::sync::Arc;
    pub(super) struct TestApp {
        store: Store,
        ui: InspectorUi,
        playhead: f64,
        blur_status: BlurStatus,
    }
    impl TestApp {
        fn new(project: Project) -> Self {
            Self {
                store: Store::new(project),
                ui: InspectorUi::new(),
                playhead: 4.0,
                blur_status: BlurStatus::Ready,
            }
        }
    }
    impl Host for TestApp {
        fn project(&self) -> &Project {
            self.store.project()
        }
        fn project_arc(&self) -> Arc<Project> {
            self.store.project_arc()
        }
        fn playhead(&self) -> f64 {
            self.playhead
        }
        fn selected_clip(&self) -> Option<ClipId> {
            self.store.selected_clip().cloned()
        }
        fn ui(&self) -> &InspectorUi {
            &self.ui
        }
        fn ui_mut(&mut self) -> &mut InspectorUi {
            &mut self.ui
        }
        fn commit(&mut self, label: &'static str, next: Arc<Project>) {
            if Arc::ptr_eq(&self.store.project_arc(), &next) {
                return;
            }
            self.store.execute(
                label,
                Box::new(move |project| {
                    *project = (*next).clone();
                    true
                }),
            );
        }
        fn begin_gesture(&mut self, label: &'static str) {
            self.store.begin_transaction(label);
        }
        fn end_gesture(&mut self) {
            self.store.commit_transaction();
        }
        fn background_blur_status(&self, _clip: &Clip) -> BlurStatus {
            self.blur_status.clone()
        }
    }
    fn test_view(state: &TestApp, _cx: &mut Cx<TestApp>) -> El {
        options(state, state.ui.left_tab)
    }
    fn runtime(app: TestApp) -> Runtime<TestApp> {
        crate::testkit::runtime(app, test_view, (crate::theme::metrics::MEDIA_W, 1600.0))
    }
    fn screen() -> TestApp {
        TestApp::new(create_demo_project())
    }
    fn drag(rt: &mut Runtime<TestApp>, key: &str, dx: f32) {
        tk_drag(rt, key, dx, 0.0);
    }
    fn clip(rt: &Runtime<TestApp>, id: &str) -> Clip {
        rt.state
            .store
            .project()
            .find_clip(&ClipId::from(id))
            .expect("clip")
            .clone()
    }
    fn keys(rt: &Runtime<TestApp>, present: &[&str], absent: &[&str]) {
        for key in present {
            assert!(rt.find(key).is_some(), "{key} renders");
        }
        for key in absent {
            assert!(rt.find(key).is_none(), "{key} is gone");
        }
    }
    fn history(rt: &Runtime<TestApp>) -> usize {
        rt.state.store.history_len()
    }
    fn select_clip(rt: &mut Runtime<TestApp>, id: &str) {
        let id = ClipId::from(id);
        rt.update(|app, _| {
            app.store.select_clip(Some(id.clone()));
            app.ui.open_context(ContextPanel::Clip(id));
        });
        rt.frame(0.02);
    }
    fn show_tab(rt: &mut Runtime<TestApp>, tab: LeftTab) {
        rt.update(|app, _| {
            app.store.select_clip(None);
            app.ui.close_context();
            app.ui.left_tab = tab;
        });
        rt.frame(0.02);
    }
    fn open_panel(rt: &mut Runtime<TestApp>, ctx: ContextPanel) {
        rt.update(|app, _| {
            match &ctx {
                ContextPanel::Clip(id) => app.store.select_clip(Some(id.clone())),
                ContextPanel::Zoom(id) => app.ui.selected_zoom = Some(id.clone()),
                ContextPanel::Blur(id) => app.ui.selected_blur = Some(id.clone()),
                ContextPanel::CameraFocus(id) => app.ui.selected_camera_focus = Some(id.clone()),
                ContextPanel::Caption(id) => app.ui.selected_caption = Some(id.clone()),
                ContextPanel::Keystroke(id) => app.ui.selected_keystroke = Some(id.clone()),
            }
            app.ui.open_context(ctx);
        });
        rt.frame(0.02);
    }
    #[test]
    fn clip_controls_and_contexts_commit_one_entry_each() {
        let mut rt = runtime(screen());
        select_clip(&mut rt, "clip-screen");
        let geometry = [
            "transform/x",
            "transform/y",
            "transform/width",
            "transform/height",
            "transform/scale",
            "transform/rotation",
        ];
        keys(&rt, &[], &geometry);
        drag(&mut rt, "transform/opacity", -40.0);
        assert!(clip(&rt, "clip-screen").transform.opacity < 1.0);
        assert_eq!(history(&rt), 1);
        assert!(rt.state.store.undo());
        assert!((clip(&rt, "clip-screen").transform.opacity - 1.0).abs() < 1e-9);
        drag(&mut rt, "appearance/radius", 30.0);
        assert!(clip(&rt, "clip-screen").transform.radius > 0.0);
        assert_eq!(history(&rt), 1);
        tap(&mut rt, "options-context/back");
        assert!(rt.state.ui.context.is_none());
        select_clip(&mut rt, "clip-mic");
        tap(&mut rt, "toggle/Mute clip");
        assert!(clip(&rt, "clip-mic").muted);
        assert_eq!(history(&rt), 2);
        keys(&rt, &["audio/volume"], &[]);
        show_tab(&mut rt, LeftTab::Cursor);
        keys(
            &rt,
            &["toggle/Synthetic cursor"],
            &["cursor/style", "cursor/idle-hide", "cursor/motion-blur"],
        );
        drag(&mut rt, "cursor/size", 30.0);
        assert!(clip(&rt, "clip-screen").effects.cursor_size.unwrap_or(1.0) > 1.0);
        assert_eq!(history(&rt), 3);
        let block = pure::create_blur_block(2.0);
        let id = block.id.clone();
        rt.update(|app, _| {
            app.store.execute(
                "Add blur",
                Box::new(move |project| {
                    project.blurs = Some(vec![block]);
                    true
                }),
            );
        });
        open_panel(&mut rt, ContextPanel::Blur(id));
        assert!(rt.find("section/blur").is_some());
    }
}
