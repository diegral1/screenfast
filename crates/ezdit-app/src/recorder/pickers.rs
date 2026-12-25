use crate::icons;
use crate::recorder::onboarding::{self, Onboarding, Permission};
use crate::recorder::state::PhoneCameraUi;
use crate::recorder::state::{COUNTDOWNS, FRAME_RATES, Msg, Platform, Recorder};
use crate::theme::palette;
use crate::ui::{self, ElExt, Size, Variant, caption, hrow, lbl, title};
use rune::tok::TextStyle;
use rune::{Color, El, col, el, icon, row, text};
use std::rc::Rc;
type Handler<S> = Rc<dyn Fn(&mut S, Msg) + 'static>;
fn handler<S: 'static>(on: impl Fn(&mut S, Msg) + 'static) -> Handler<S> {
    Rc::new(on)
}
pub(crate) fn note(message: impl Into<String>) -> El {
    caption(message.into(), palette().faint).wrap()
}
pub(crate) fn heading(label: impl Into<String>) -> El {
    ui::section_label(label)
}
pub(crate) fn toggle_row<S: 'static>(
    label: impl Into<String>,
    description: impl Into<String>,
    checked: bool,
    on_change: impl Fn(&mut S, bool) + 'static,
) -> El {
    col()
        .w_full()
        .gap(2.0)
        .child(ui::toggle(label, checked, on_change))
        .child(caption(description.into(), palette().faint).wrap())
}
pub(crate) fn field(label: impl Into<String>, control: El) -> El {
    col()
        .w_full()
        .gap(4.0)
        .children([caption(label.into(), palette().muted), control])
}
fn apply_choice(rows: &[(String, String)], index: usize) -> crate::recorder::state::SourceChoice {
    use crate::recorder::state::SourceChoice;
    match rows.get(index) {
        Some((id, label)) if index >= 2 => SourceChoice::from_device(id, label),
        Some(_) if index == 0 => SourceChoice::Off,
        _ => SourceChoice::Default,
    }
}
fn dropdown_field<S: 'static>(
    on: &Handler<S>,
    id: &'static str,
    label: &str,
    value: impl Into<String>,
    rows: &[(String, String)],
    open: bool,
    choose: impl Fn(&[(String, String)], usize) -> Msg + 'static,
) -> El {
    let labels: Vec<String> = rows.iter().map(|(_, label)| label.clone()).collect();
    let value = value.into();
    let choose = Rc::new(choose);
    field(
        label,
        ui::select_owned(
            id,
            value.as_str(),
            &labels,
            open,
            {
                let on = Rc::clone(on);
                move |state| on(state, Msg::OpenSelect(Some(id)))
            },
            {
                let on = Rc::clone(on);
                let rows: Vec<(String, String)> = rows.to_vec();
                move |state, index| on(state, choose(&rows, index))
            },
            {
                let on = Rc::clone(on);
                move |state| on(state, Msg::OpenSelect(None))
            },
        ),
    )
}
fn toggle_field<S: 'static>(
    on: &Handler<S>,
    label: &str,
    description: &str,
    checked: bool,
    to_msg: fn(bool) -> Msg,
) -> El {
    let on = Rc::clone(on);
    toggle_row(label, description, checked, move |state, value| {
        on(state, to_msg(value))
    })
}
type ToggleSpec = (&'static str, &'static str, bool, fn(bool) -> Msg);
fn segmented_field<S: 'static>(
    on: &Handler<S>,
    label: &str,
    prefix: &'static str,
    items: &[&'static str],
    values: &[u32],
    selected: u32,
    to_msg: fn(u32) -> Msg,
) -> El {
    let on = Rc::clone(on);
    field(
        label,
        ui::segmented_with_prefix(
            prefix,
            items,
            values.iter().position(|v| *v == selected).unwrap_or(1),
            {
                let values: Vec<u32> = values.to_vec();
                move |state, index| {
                    if let Some(value) = values.get(index) {
                        on(state, to_msg(*value));
                    }
                }
            },
        ),
    )
}
pub(crate) fn share_screen_panel<S: 'static>(
    recorder: &Recorder,
    on: impl Fn(&mut S, Msg) + 'static,
) -> El {
    let p = palette();
    let on = handler(on);
    let detail = if matches!(
        recorder.platform,
        Platform::LinuxX11 | Platform::LinuxWayland | Platform::Windows
    ) {
        "When you start recording, your desktop's screen-sharing dialog lets you choose a window or a whole screen."
    } else {
        "Your primary display is captured automatically when you start recording."
    };
    let refresh = ui::icon_button(&icons::Loader, "Refresh sources", Size::Sm, {
        let on = Rc::clone(&on);
        move |state| on(state, Msg::RefreshSources)
    });
    let tile = el()
        .size(36.0, 36.0)
        .centered()
        .surface(8.0, p.sunken, Color::default())
        .child(icon(&icons::Monitor, 18.0).color(p.muted));
    let texts = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(lbl("Share screen", p.ink))
        .child(caption(detail, p.faint).wrap());
    hrow(10.0)
        .key("recorder/share-screen")
        .w_full()
        .padding(10.0)
        .surface(8.0, p.surface, p.line)
        .children([tile, texts, refresh])
}
fn phone_qr(ui: &PhoneCameraUi) -> El {
    let p = palette();
    let n = ui.qr.len();
    if n == 0 {
        let dots = text("…").font(TextStyle::new(20.0, 520.0)).color(p.faint);
        return el()
            .key("recorder/phone-qr")
            .size(150.0, 150.0)
            .centered()
            .surface(8.0, Color::WHITE, Color::default())
            .child(dots);
    }
    const QUIET: usize = 4;
    let total = (n + QUIET * 2) as f32;
    let cell = 150.0 / total;
    let width = cell * total;
    let quiet_w = cell * QUIET as f32;
    let run = |dark: bool, count: usize, h: f32| {
        el().w(cell * count as f32)
            .h(h)
            .fill(if dark { Color::BLACK } else { Color::WHITE })
    };
    let mut grid = col().key("recorder/phone-qr").gap(0.0);
    grid = grid.child(el().w(width).h(quiet_w).fill(Color::WHITE));
    for row_modules in &ui.qr {
        let mut strip = row().h(cell).gap(0.0).child(run(false, QUIET, cell));
        let mut idx = 0;
        while idx < row_modules.len() {
            let dark = row_modules[idx];
            let mut count = 1;
            while idx + count < row_modules.len() && row_modules[idx + count] == dark {
                count += 1;
            }
            strip = strip.child(run(dark, count, cell));
            idx += count;
        }
        strip = strip.child(run(false, QUIET, cell));
        grid = grid.child(strip);
    }
    grid = grid.child(el().w(width).h(quiet_w).fill(Color::WHITE));
    el().radius(8.0).fill(Color::WHITE).padding(8.0).child(grid)
}
pub(crate) fn phone_camera_panel(recorder: &Recorder) -> El {
    let p = palette();
    let (url, connected) = match &recorder.phone_camera {
        Some(ui) => (
            ui.url.clone(),
            ui.status.connected || ui.status.mic_connected,
        ),
        None => (String::new(), false),
    };
    let qr = match &recorder.phone_camera {
        Some(ui) => phone_qr(ui),
        None => phone_qr(&PhoneCameraUi {
            url: String::new(),
            status: ezdit_capture::PhoneCameraStatus::default(),
            qr: Vec::new(),
        }),
    };
    let url_text = if url.is_empty() {
        "Starting phone…".to_owned()
    } else {
        url
    };
    let status_tone = [p.muted, p.success][connected as usize];
    let mut side = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(caption(url_text, p.muted).wrap())
        .child(caption("Same Wi-Fi · First time: tap Advanced → Proceed", p.faint).wrap())
        .child(lbl(recorder.phone_status_label(), status_tone));
    let mode = recorder.phone_mode();
    if mode.cam && mode.mic {
        side = side.child(caption(
            "One QR scan streams both camera and microphone from this phone.",
            p.faint,
        ));
    }
    col()
        .key("recorder/phone-panel")
        .w_full()
        .gap(8.0)
        .children([
            lbl(mode.label(), p.ink),
            row().w_full().gap(12.0).child(qr).child(side),
        ])
}
pub(crate) fn setup<S: 'static>(
    recorder: &Recorder,
    onboarding: &Onboarding,
    on: impl Fn(&mut S, Msg) + 'static,
    on_permission: impl Fn(&mut S, Permission) + 'static,
    dismiss_onboarding: fn(&mut S),
) -> El {
    let p = palette();
    let on = handler(on);
    let mut body = col()
        .w_full()
        .gap(10.0)
        .child(share_screen_panel(recorder, {
            let on = Rc::clone(&on);
            move |state, msg| on(state, msg)
        }));
    if let Some(cards) = onboarding::view(
        onboarding,
        recorder.platform,
        on_permission,
        dismiss_onboarding,
    ) {
        body = body.child(cards);
    }
    let camera_rows = recorder.camera_rows();
    let microphone_rows = recorder.microphone_rows();
    let basic_col = col()
        .w_full()
        .min_w(0.0)
        .gap(7.0)
        .child(heading("Capture"))
        .child(dropdown_field(
            &on,
            "recorder/camera",
            "Camera",
            recorder.preferences.camera.label("Default camera"),
            &camera_rows,
            recorder.open_select == Some("recorder/camera"),
            |rows, index| Msg::SetCamera(apply_choice(rows, index)),
        ))
        .child(dropdown_field(
            &on,
            "recorder/microphone",
            "Microphone",
            recorder.preferences.microphone.label("Default microphone"),
            &microphone_rows,
            recorder.open_select == Some("recorder/microphone"),
            |rows, index| Msg::SetMicrophone(apply_choice(rows, index)),
        ));
    let mut advanced_col = col().w_full().min_w(0.0).gap(7.0).child(toggle_field(
        &on,
        "System audio",
        "Include the sound playing on this device.",
        recorder.preferences.system_audio,
        Msg::ToggleSystemAudio,
    ));
    let system_audio_rows = recorder.system_audio_rows();
    if recorder.preferences.system_audio && !system_audio_rows.is_empty() {
        let current = recorder
            .preferences
            .system_audio_device
            .as_deref()
            .and_then(|id| system_audio_rows.iter().find(|(row_id, _)| row_id == id))
            .map_or("From shared device", |(_, label)| label.as_str());
        advanced_col = advanced_col.child(dropdown_field(
            &on,
            "recorder/system-audio",
            "System audio source",
            current,
            &system_audio_rows,
            recorder.open_select == Some("recorder/system-audio"),
            |rows, index| Msg::SetSystemAudioDevice(rows.get(index).map(|(id, _)| id.clone())),
        ));
    }
    advanced_col = advanced_col
        .child(segmented_field(
            &on,
            "Frame rate",
            "recorder/fps",
            &["30 fps", "60 fps"],
            &FRAME_RATES,
            recorder.preferences.frame_rate,
            Msg::SetFrameRate,
        ))
        .child(segmented_field(
            &on,
            "Countdown",
            "recorder/countdown",
            &["Off", "3s", "5s"],
            &COUNTDOWNS,
            recorder.preferences.countdown,
            Msg::SetCountdown,
        ));
    advanced_col = advanced_col
        .child(ui::hairline())
        .child(heading("Telemetry & Controls"));
    let prefs = &recorder.preferences;
    let toggles: [ToggleSpec; 5] = [
        (
            "Cursor & clicks",
            "Capture pointer telemetry for zooms.",
            prefs.telemetry,
            Msg::ToggleTelemetry,
        ),
        (
            "Auto-zoom",
            "Add zoom blocks from recorded clicks.",
            prefs.auto_zoom,
            Msg::ToggleAutoZoom,
        ),
        (
            "Keystroke overlay",
            "Show shortcuts pressed during the take.",
            prefs.keys.overlay,
            Msg::ToggleKeysOverlay,
        ),
        (
            "Click sounds",
            "Add click and typing SFX from telemetry.",
            prefs.keys.sfx,
            Msg::ToggleKeysSfx,
        ),
        (
            "Global hotkeys",
            "Start, pause and stop from any window.",
            prefs.hotkeys,
            Msg::ToggleHotkeys,
        ),
    ];
    for (label, desc, on_state, to_msg) in toggles {
        advanced_col = advanced_col.child(toggle_field(&on, label, desc, on_state, to_msg));
    }
    if recorder.preferences.hotkeys {
        let labels = crate::recorder::hotkeys::HotkeyAction::ALL
            .iter()
            .map(|action| recorder.hotkeys.label(*action, recorder.platform))
            .collect::<Vec<_>>();
        advanced_col = advanced_col.child(note(format!(
            "{} pause · {} stop · {} start",
            labels[1], labels[2], labels[0]
        )));
    }
    advanced_col = advanced_col
        .child(toggle_field(
            &on,
            "Floating HUD",
            "Keep recording controls above other windows.",
            recorder.preferences.floating_hud,
            Msg::ToggleFloatingHud,
        ))
        .child(note(recorder.hud_mode.explanation()));
    body = body.child(basic_col);
    body = body.child(ui::section_header(
        "recorder/advanced",
        "Advanced",
        recorder.advanced_open,
        {
            let on = Rc::clone(&on);
            move |state| on(state, Msg::ToggleAdvanced)
        },
    ));
    if recorder.advanced_open {
        body = body.child(advanced_col);
    }
    if recorder.phone_selected() {
        body = body
            .child(ui::hairline())
            .child(phone_camera_panel(recorder));
    }
    let can_start = recorder.can_start();
    let start = ui::button_with_icon(
        &icons::Play,
        "Start recording",
        Variant::Primary,
        Size::Lg,
        {
            let on = Rc::clone(&on);
            move |state| on(state, Msg::Start)
        },
    );
    let start = if can_start {
        start.key("recorder/start")
    } else {
        start.key("recorder/start").opacity(0.45)
    };
    let saved_el = match &recorder.saved {
        Some(saved) => ui::badge(saved.summary(), p.success),
        None => el(),
    };
    let foot = hrow(0.0)
        .w_full()
        .justify_between()
        .child(saved_el)
        .child(start);
    body = body.child(ui::hairline()).child(foot);
    let body = body.max_h(560.0).scroll(rune::ScrollSpec::default());
    col()
        .key("recorder/setup")
        .role("dialog")
        .label("New recording")
        .w(540.0)
        .max_w(640.0)
        .padding(14.0)
        .gap(10.0)
        .surface(12.0, p.overlay, p.line_strong)
        .shadow(18.0, 48.0, p.scrim)
        .children([title("New recording", p.ink).truncate(), body])
}
