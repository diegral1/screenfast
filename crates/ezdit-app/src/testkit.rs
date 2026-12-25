use crate::{
    dialogs::captions::CaptionsState, dialogs::export::ExportState,
    dialogs::settings::SettingsState, dialogs::voiceover::VoiceoverState,
    dialogs::youtube::YoutubeState,
};
use ezdit_model::Clip;
use rune::edit::TextEdit;
use rune::{Cx, El, Env, KeyEvent, Runtime};
pub(crate) fn runtime<S: 'static>(
    state: S,
    view: fn(&S, &mut Cx<S>) -> El,
    size: (f32, f32),
) -> Runtime<S> {
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}
pub(crate) fn centre<S: 'static>(rt: &Runtime<S>, key: &str) -> (f32, f32) {
    rt.find(key).unwrap_or_else(|| panic!("{key} is laid out"))
}
pub(crate) fn click<S: 'static>(rt: &mut Runtime<S>, x: f32, y: f32) {
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.2);
}
pub(crate) fn tap<S: 'static>(rt: &mut Runtime<S>, key: &str) {
    let (x, y) = centre(rt, key);
    click(rt, x, y);
}
pub(crate) fn drag_xy<S: 'static>(rt: &mut Runtime<S>, from: (f32, f32), to: (f32, f32)) {
    rt.pointer_down(from.0, from.1);
    rt.frame(0.02);
    for step in 1..=3 {
        let t = step as f32 / 3.0;
        rt.pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        rt.frame(0.03);
    }
    rt.pointer_up(to.0, to.1);
    rt.frame(0.1);
}
pub(crate) fn drag<S: 'static>(rt: &mut Runtime<S>, key: &str, dx: f32, dy: f32) {
    let (x, y) = centre(rt, key);
    drag_xy(rt, (x, y), (x + dx, y + dy));
}
pub(crate) fn key_event(key: rune::Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: rune::Mods::default(),
    }
}
pub(crate) trait DialogState {
    fn dialog_flag(&mut self) -> &mut bool;
    fn dialog_reset_open(&mut self) {}
    fn dialog_open(&mut self) {
        *self.dialog_flag() = true;
        self.dialog_reset_open();
    }
    fn dialog_close(&mut self) {
        *self.dialog_flag() = false;
    }
    fn dialog_edit(&mut self) -> &mut TextEdit {
        panic!("this dialog has no text field")
    }
}
impl DialogState for ExportState {
    fn dialog_flag(&mut self) -> &mut bool {
        &mut self.open
    }
    fn dialog_reset_open(&mut self) {
        self.reset();
    }
    fn dialog_edit(&mut self) -> &mut TextEdit {
        &mut self.filename
    }
}
impl DialogState for CaptionsState {
    fn dialog_flag(&mut self) -> &mut bool {
        &mut self.open
    }
    fn dialog_reset_open(&mut self) {
        self.status = None;
        self.reset();
    }
}
impl DialogState for YoutubeState {
    fn dialog_flag(&mut self) -> &mut bool {
        &mut self.open
    }
    fn dialog_reset_open(&mut self) {
        self.reset();
    }
    fn dialog_edit(&mut self) -> &mut TextEdit {
        &mut self.url
    }
}
impl DialogState for VoiceoverState {
    fn dialog_flag(&mut self) -> &mut bool {
        &mut self.open
    }
    fn dialog_reset_open(&mut self) {
        self.reset();
    }
    fn dialog_edit(&mut self) -> &mut TextEdit {
        &mut self.name
    }
}
impl DialogState for SettingsState {
    fn dialog_flag(&mut self) -> &mut bool {
        &mut self.open
    }
}
impl DialogState for bool {
    fn dialog_flag(&mut self) -> &mut bool {
        self
    }
}
pub(crate) struct DialogHarness<D: DialogState> {
    pub(crate) dialog: D,
}
impl<D: DialogState> DialogHarness<D> {
    pub(crate) fn new(dialog: D) -> Self {
        Self { dialog }
    }
    pub(crate) fn open(&mut self) {
        self.dialog.dialog_open();
    }
    pub(crate) fn close(&mut self) {
        self.dialog.dialog_close();
    }
    pub(crate) fn edit(&mut self) -> &mut TextEdit {
        self.dialog.dialog_edit()
    }
    pub(crate) fn runtime(
        state: Self,
        view: fn(&Self, &mut Cx<Self>) -> El,
        size: (f32, f32),
    ) -> Runtime<Self> {
        runtime(state, view, size)
    }
}
pub(crate) fn screen_clip(id: &str, start: f64, dur: f64) -> Clip {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": id, "kind": "screen", "start": start, "duration": dur,
        "transform": {"x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 1, "rotation": 0, "opacity": 1, "radius": 0}, "effects": {"cursor": true}
    }))
    .expect("screen clip")
}
pub(crate) fn temp_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("ezdit-test-")
        .tempdir()
        .expect("a temp directory can be created")
}
