//! The floating recording HUD window.
use crate::ui::{self, ElExt, Size, hrow, mono, spacer};
use crate::{icons, recorder::glyphs, recorder::state::HudMode, theme::palette};
use ezdit_capture::{
    HUD_COLLAPSED_HEIGHT, HUD_COLLAPSED_WIDTH, HUD_DOT_HEIGHT, HUD_DOT_WIDTH, HUD_HEIGHT,
    HUD_WIDTH, RecorderPhase, format_elapsed,
};
use rune::{
    Align, ConfiguredOverlay, Cx, DisplayTarget, El, ExclusiveZone, KeyPolicy, OverlayHandle,
    OverlayInput, OverlayLevel, OverlayOptions, OverlayPlacement, OverlaySpec, ScreenEdge, Spring,
    Waker, WaylandLayer, el, row,
};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HudMsg {
    TogglePause,
    Stop,
    ToggleCollapsed,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HudState {
    pub(crate) phase: RecorderPhase,
    pub(crate) elapsed: f64,
    pub(crate) countdown: u32,
    pub(crate) mic: bool,
    pub(crate) camera: bool,
    pub(crate) mode: HudMode,
    pub(crate) collapsed: bool,
    /// Live phone-microphone peak level (`0.0` for local mics and silence).
    pub(crate) mic_level: f32,
}
impl HudState {
    pub(crate) fn is_paused(&self) -> bool {
        self.phase == RecorderPhase::Paused
    }
    pub(crate) fn is_counting(&self) -> bool {
        self.phase == RecorderPhase::Countdown
    }
    pub(crate) fn is_preparing(&self) -> bool {
        self.phase == RecorderPhase::Preparing
    }
    pub(crate) fn is_dot(&self) -> bool {
        self.mode == HudMode::CollapsedDot && self.collapsed
    }
    pub(crate) fn clock(&self) -> String {
        if self.is_preparing() || self.is_counting() {
            if self.countdown == 0 {
                "GO".to_owned()
            } else {
                self.countdown.to_string()
            }
        } else {
            format_elapsed(self.elapsed)
        }
    }
    pub(crate) fn window_size(&self) -> (u32, u32) {
        if self.is_dot() {
            (HUD_DOT_WIDTH as u32, HUD_DOT_HEIGHT as u32)
        } else if self.collapsed {
            (HUD_COLLAPSED_WIDTH as u32, HUD_COLLAPSED_HEIGHT as u32)
        } else {
            (HUD_WIDTH as u32, HUD_HEIGHT as u32)
        }
    }
    pub(crate) fn capture_excluded(&self) -> bool {
        self.mode == HudMode::Floating
    }
}
pub(crate) const HUD_MARGIN: f64 = 24.0;
/// Places the HUD in the bottom-right of a work area, inset by `margin`.
pub fn position(work_area: ((f64, f64), (f64, f64)), size: (u32, u32), margin: f64) -> (i32, i32) {
    let ((x, y), (w, h)) = work_area;
    let right = x + w - f64::from(size.0) - margin;
    let bottom = y + h - f64::from(size.1) - margin;
    (right.max(x) as i32, bottom.max(y) as i32)
}
pub(crate) fn overlay_rect(screen_size: (u32, u32), hud: &HudState) -> ezdit_capture::HudRect {
    let (w, h) = hud.window_size();
    let mapping = ezdit_capture::HudRectMapping {
        origin_x: 0.0,
        origin_y: 0.0,
        width: f64::from(screen_size.0),
        height: f64::from(screen_size.1),
    };
    let (x, y) = ezdit_capture::hud_position(f64::from(w), f64::from(h), mapping, HUD_MARGIN);
    ezdit_capture::HudRect {
        t: 0.0,
        x,
        y,
        w: f64::from(w),
        h: f64::from(h),
        space: ezdit_capture::HudRectSpace::Screen,
        collapsed: hud.collapsed,
    }
}
pub(crate) fn pause_button<S: 'static>(paused: bool, toggle: impl Fn(&mut S) + 'static) -> El {
    ui::icon_button(
        if paused { &icons::Play } else { &icons::Pause },
        if paused {
            "Resume recording"
        } else {
            "Pause recording"
        },
        Size::Sm,
        toggle,
    )
}
pub(crate) fn stop_button<S: 'static>(stop: impl Fn(&mut S) + 'static) -> El {
    ui::icon_button(&glyphs::STOP, "Stop recording", Size::Sm, stop)
}
fn dot<S: 'static>(hud: &HudState, on: impl Fn(&mut S, HudMsg) + 'static) -> El {
    let p = palette();
    let tone = if hud.is_paused() { p.warning } else { p.danger };
    let circle = row()
        .size(44.0, 44.0)
        .centered()
        .surface(22.0, p.panel_raised, p.line_strong)
        .shadow(8.0, 20.0, p.scrim)
        .motion(Spring::new(0.28, 0.2))
        .child(el().size(12.0, 12.0).radius(6.0).fill(tone));
    el().key("hud/dot")
        .role("button")
        .label("Recording controls, expand")
        .focusable(true)
        .w_full()
        .h_full()
        .centered()
        .on_press(move |s| on(s, HudMsg::ToggleCollapsed))
        .child(circle)
}
pub(crate) fn view<S: 'static>(hud: &HudState, on: impl Fn(&mut S, HudMsg) + 'static) -> El {
    if hud.is_dot() {
        return dot(hud, on);
    }
    if hud.collapsed {
        return collapsed_bar(hud, on);
    }
    let p = palette();
    let tone = if hud.is_paused() {
        p.warning
    } else if hud.is_counting() {
        p.steel
    } else {
        p.danger
    };
    let on = std::rc::Rc::new(on);
    let toggle = {
        let on = std::rc::Rc::clone(&on);
        move |s: &mut S| on(s, HudMsg::TogglePause)
    };
    let stop = {
        let on = std::rc::Rc::clone(&on);
        move |s: &mut S| on(s, HudMsg::Stop)
    };
    let collapse = move |s: &mut S| on(s, HudMsg::ToggleCollapsed);
    let chip = el()
        .irow(
            "hud/collapse",
            "button",
            "Collapse recording controls",
            22.0,
        )
        .size(22.0, 22.0)
        .justify_center()
        .radius(11.0)
        .on_press(collapse)
        .child(el().size(8.0, 8.0).radius(4.0).fill(tone));
    let level_bar = if hud.mic_level > 0.001 {
        let fill_w = (28.0 * hud.mic_level.clamp(0.0, 1.0)).max(2.0);
        el().key("hud/mic-level")
            .w(28.0)
            .h(4.0)
            .radius(2.0)
            .fill(p.line_strong)
            .child(el().w(fill_w).h(4.0).radius(2.0).fill(p.success))
    } else {
        el()
    };
    hrow(9.0)
        .key("hud/bar")
        .role("group")
        .label("Recording controls")
        .w_full()
        .h_full()
        .padding(7.0)
        .surface(22.0, p.panel_raised, p.line_strong)
        .shadow(12.0, 30.0, p.scrim)
        .child(chip)
        .child(mono(hud.clock(), p.ink))
        .child(level_bar)
        .children([
            spacer(),
            pause_button(hud.is_paused(), toggle),
            stop_button(stop),
        ])
}
pub(crate) fn collapsed_bar<S: 'static>(
    hud: &HudState,
    on: impl Fn(&mut S, HudMsg) + 'static,
) -> El {
    let p = palette();
    let tone = if hud.is_paused() { p.warning } else { p.danger };
    let on = std::rc::Rc::new(on);
    let stop = {
        let on = std::rc::Rc::clone(&on);
        move |s: &mut S| on(s, HudMsg::Stop)
    };
    let expand = move |s: &mut S| on(s, HudMsg::ToggleCollapsed);
    hrow(6.0)
        .key("hud/collapsed")
        .role("group")
        .label("Recording controls")
        .w_full()
        .h_full()
        .padding(6.0)
        .surface(9.0, p.panel_raised, p.line_strong)
        .shadow(10.0, 26.0, p.scrim)
        .child(el().size(6.0, 6.0).radius(3.0).fill(tone))
        .children([mono(hud.clock(), p.ink), spacer(), stop_button(stop)])
        .child(ui::icon_button(
            &icons::ChevronLeft,
            "Expand recording controls",
            Size::Sm,
            expand,
        ))
}
pub(crate) struct HudBridge {
    pub(crate) state: HudState,
    pub(crate) active: bool,
    pub(crate) size: (u32, u32),
    pub(crate) to_app: Sender<HudMsg>,
    pub(crate) overlay: Option<OverlayHandle<HudWindow>>,
    pub(crate) main_wake: Option<Waker>,
}
impl HudBridge {
    pub(crate) fn new(to_app: Sender<HudMsg>) -> Self {
        Self {
            state: idle_hud_state(),
            active: false,
            size: (HUD_WIDTH as u32, HUD_HEIGHT as u32),
            to_app,
            overlay: None,
            main_wake: None,
        }
    }
}
pub(crate) struct HudWindow {
    pub(crate) bridge: Arc<Mutex<HudBridge>>,
}
impl HudWindow {
    pub(crate) fn new(bridge: Arc<Mutex<HudBridge>>) -> Self {
        Self { bridge }
    }
}
fn post<B>(bridge: &Arc<Mutex<B>>, send: impl FnOnce(&B) -> Option<Waker>) {
    let wake = match bridge.lock() {
        Ok(lock) => send(&lock),
        Err(_) => None,
    };
    if let Some(wake) = wake {
        wake();
    }
}
fn idle_hud_state() -> HudState {
    HudState {
        phase: RecorderPhase::Idle,
        elapsed: 0.0,
        countdown: 0,
        mic: false,
        camera: false,
        mode: HudMode::Floating,
        collapsed: false,
        mic_level: 0.0,
    }
}
pub(crate) fn window_view(window: &HudWindow, _cx: &mut Cx<HudWindow>) -> El {
    let state = window
        .bridge
        .lock()
        .map(|b| b.state)
        .unwrap_or_else(|_| idle_hud_state());
    let bridge = Arc::clone(&window.bridge);
    let on = move |_state: &mut HudWindow, msg: HudMsg| {
        post(&bridge, |lock| {
            let _ = lock.to_app.send(msg);
            lock.main_wake.clone()
        });
    };
    el().w_full().h_full().child(view(&state, on))
}
pub(crate) fn overlay_spec() -> ConfiguredOverlay<HudWindow> {
    OverlaySpec::new("hud", (HUD_WIDTH as f32, HUD_HEIGHT as f32), window_view)
        .options(OverlayOptions {
            placement: Some(OverlayPlacement::Edge {
                edge: ScreenEdge::Bottom,
                margin: 24.0,
                align: Align::End,
                inset: 24.0,
            }),
            display: DisplayTarget::Primary,
            level: OverlayLevel::AboveOverlays,
            exclude_from_capture: true,
            keys: KeyPolicy::OnDemand,
            input: OverlayInput::All,
            inhibit_idle: true,
            ..OverlayOptions::default()
        })
        .wayland_layer(WaylandLayer::Overlay)
        .exclusive_zone(ExclusiveZone::None)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CountdownMsg {
    Cancel,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CountdownState {
    pub(crate) phase: RecorderPhase,
    pub(crate) countdown: u32,
}
fn idle_countdown_state() -> CountdownState {
    CountdownState {
        phase: RecorderPhase::Idle,
        countdown: 0,
    }
}
pub(crate) struct CountdownBridge {
    pub(crate) state: CountdownState,
    pub(crate) active: bool,
    pub(crate) to_app: Sender<CountdownMsg>,
    pub(crate) overlay: Option<OverlayHandle<CountdownWindow>>,
    pub(crate) main_wake: Option<Waker>,
}
impl CountdownBridge {
    pub(crate) fn new(to_app: Sender<CountdownMsg>) -> Self {
        Self {
            state: idle_countdown_state(),
            active: false,
            to_app,
            overlay: None,
            main_wake: None,
        }
    }
}
pub(crate) struct CountdownWindow {
    pub(crate) bridge: Arc<Mutex<CountdownBridge>>,
}
impl CountdownWindow {
    pub(crate) fn new(bridge: Arc<Mutex<CountdownBridge>>) -> Self {
        Self { bridge }
    }
}
pub(crate) fn countdown_window_view(window: &CountdownWindow, _cx: &mut Cx<CountdownWindow>) -> El {
    let state = window
        .bridge
        .lock()
        .map(|b| b.state)
        .unwrap_or_else(|_| idle_countdown_state());
    let bridge = Arc::clone(&window.bridge);
    let on_cancel = move |_state: &mut CountdownWindow| {
        post(&bridge, |lock| {
            let _ = lock.to_app.send(CountdownMsg::Cancel);
            lock.main_wake.clone()
        });
    };
    crate::recorder::countdown::overlay_view(state.phase, state.countdown, on_cancel)
}
pub(crate) fn countdown_overlay_spec() -> ConfiguredOverlay<CountdownWindow> {
    OverlaySpec::new("countdown", (280.0, 260.0), countdown_window_view)
        .options(OverlayOptions {
            placement: Some(OverlayPlacement::FullScreen),
            display: DisplayTarget::Primary,
            level: OverlayLevel::AboveOverlays,
            exclude_from_capture: true,
            keys: KeyPolicy::OnDemand,
            input: OverlayInput::All,
            inhibit_idle: true,
            ..OverlayOptions::default()
        })
        .wayland_layer(WaylandLayer::Overlay)
        .exclusive_zone(ExclusiveZone::None)
}
