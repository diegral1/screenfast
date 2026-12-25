use crate::ui::{self, ElExt, Size, Variant, caption, hrow, lbl};
use crate::{icons, recorder::state::Platform, theme::palette};
use rune::{Color, El, col, el, icon, row};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Permission {
    Screen,
    Microphone,
    Camera,
    InputMonitoring,
    SystemAudio,
}
impl Permission {
    pub(crate) const ALL: [Self; 5] = [
        Self::Screen,
        Self::Microphone,
        Self::Camera,
        Self::InputMonitoring,
        Self::SystemAudio,
    ];
    fn index(self) -> usize {
        Self::ALL.iter().position(|&p| p == self).unwrap_or(0)
    }
    pub(crate) fn title(self) -> &'static str {
        const TITLES: [&str; 5] = [
            "Screen recording",
            "Microphone",
            "Camera",
            "Cursor & keystrokes",
            "System audio",
        ];
        TITLES[self.index()]
    }
    pub(crate) fn purpose(self) -> &'static str {
        const WHY: [&str; 5] = [
            "Records the screen or a single window for the edit.",
            "Adds narration and room audio to the take — a phone microphone streamed over Wi-Fi needs no desktop mic permission.",
            "Records a webcam layer for the picture-in-picture bubble.",
            "Places zooms and clicks from the real pointer path.",
            "Captures the sound playing on this device.",
        ];
        WHY[self.index()]
    }
    pub(crate) fn fix(self, platform: Platform) -> &'static str {
        macro_rules! table {
            ($($perm:ident $plat:ident = $text:literal);+ $(;)?) => {
                match (self, platform) { $( (Self::$perm, Platform::$plat) => $text ),+ }
            };
        }
        table! {
            Screen MacOs = "System Settings \u{2192} Privacy & Security \u{2192} Screen Recording, then enable ezdit.";
            Screen Windows = "Windows asks once per take; choose the screen and allow capture.";
            Screen LinuxX11 = "X11 captures without a prompt; pick a display or window in the picker.";
            Screen LinuxWayland = "The share dialog asks when recording starts \u{2014} pick a monitor or window.";
            Microphone MacOs = "System Settings \u{2192} Privacy & Security \u{2192} Microphone, then enable ezdit.";
            Microphone Windows = "Settings \u{2192} Privacy & security \u{2192} Microphone, then allow desktop apps.";
            Microphone LinuxX11 = "Pick the input in the Audio section of your sound settings.";
            Microphone LinuxWayland = "Pick the input in the Audio section of your sound settings.";
            Camera MacOs = "System Settings \u{2192} Privacy & Security \u{2192} Camera, then enable ezdit.";
            Camera Windows = "Settings \u{2192} Privacy & security \u{2192} Camera, then allow desktop apps.";
            Camera LinuxX11 = "Connect the camera and pick it in the Camera dropdown.";
            Camera LinuxWayland = "Connect the camera and pick it in the Camera dropdown.";
            InputMonitoring MacOs = "System Settings \u{2192} Privacy & Security \u{2192} Accessibility, then enable ezdit.";
            InputMonitoring Windows = "Windows records input without a prompt; ezdit hooks it only while recording.";
            InputMonitoring LinuxX11 = "X11 exposes input to the app while a take is running.";
            InputMonitoring LinuxWayland = "Pointer telemetry uses the desktop portal; no setup is needed.";
            SystemAudio MacOs = "ezdit records system audio natively on macOS 13 or newer; no extra driver is needed.";
            SystemAudio Windows = "WASAPI loopback is selected automatically; change it only to capture another output.";
            SystemAudio LinuxX11 = "The default output's monitor is selected automatically; change it only for another sink.";
            SystemAudio LinuxWayland = "The default output's monitor is selected automatically; change it only for another sink."
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PermissionState {
    Granted,
    Prompt,
    Missing,
}
impl PermissionState {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Granted => "Ready",
            Self::Prompt => "Asked on start",
            Self::Missing => "Action needed",
        }
    }
    pub(crate) fn tone(self) -> Color {
        match self {
            Self::Granted => palette().success,
            Self::Prompt => palette().steel,
            Self::Missing => palette().warning,
        }
    }
    pub(crate) fn needs_action(self) -> bool {
        matches!(self, Self::Missing)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PermissionCard {
    pub(crate) permission: Permission,
    pub(crate) state: PermissionState,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Onboarding {
    pub(crate) cards: Vec<PermissionCard>,
    pub(crate) dismissed: bool,
}
impl Onboarding {
    pub(crate) fn for_platform(platform: Platform) -> Self {
        let state = |permission: Permission| match permission {
            Permission::Screen => match platform {
                Platform::Windows | Platform::LinuxX11 => PermissionState::Granted,
                Platform::LinuxWayland => PermissionState::Prompt,
                Platform::MacOs => PermissionState::Missing,
            },
            Permission::Microphone | Permission::Camera => PermissionState::Prompt,
            Permission::InputMonitoring => match platform {
                Platform::MacOs => PermissionState::Missing,
                Platform::LinuxWayland => PermissionState::Prompt,
                Platform::Windows | Platform::LinuxX11 => PermissionState::Granted,
            },
            Permission::SystemAudio => match platform {
                Platform::Windows => PermissionState::Granted,
                Platform::MacOs => PermissionState::Missing,
                Platform::LinuxX11 | Platform::LinuxWayland => PermissionState::Prompt,
            },
        };
        Self {
            cards: Permission::ALL
                .into_iter()
                .map(|permission| PermissionCard {
                    permission,
                    state: state(permission),
                })
                .collect(),
            dismissed: false,
        }
    }
    pub(crate) fn is_visible(&self) -> bool {
        !self.dismissed && self.cards.iter().any(|card| card.state.needs_action())
    }
    pub(crate) fn outstanding(&self) -> Vec<Permission> {
        self.cards
            .iter()
            .filter(|card| card.state.needs_action())
            .map(|card| card.permission)
            .collect()
    }
    fn set_state(&mut self, permission: Permission, state: PermissionState) {
        if let Some(card) = self
            .cards
            .iter_mut()
            .find(|card| card.permission == permission)
        {
            card.state = state;
        }
    }
    pub(crate) fn granted(&mut self, permission: Permission) {
        self.set_state(permission, PermissionState::Granted);
    }
    pub(crate) fn dismiss(&mut self) {
        self.dismissed = true;
    }
}
pub(crate) fn settings_command(
    permission: Permission,
    platform: Platform,
) -> (&'static str, Vec<String>) {
    const MAC_PANES: [&str; 5] = [
        "Privacy_ScreenCapture",
        "Privacy_Microphone",
        "Privacy_Camera",
        "Privacy_Accessibility",
        "Privacy_Microphone",
    ];
    const WIN_PANES: [&str; 5] = [
        "privacy",
        "privacy-microphone",
        "privacy-webcam",
        "privacy",
        "privacy-microphone",
    ];
    const LINUX_PANES: [&str; 5] = [
        "privacy/screen-capture",
        "sound",
        "privacy/camera",
        "privacy/accessibility",
        "sound",
    ];
    let i = permission.index();
    match platform {
        Platform::MacOs => (
            "open",
            vec![format!(
                "x-apple.systempreferences:com.apple.preference.security?{}",
                MAC_PANES[i]
            )],
        ),
        Platform::Windows => (
            "cmd",
            vec![
                "/c".to_owned(),
                "start".to_owned(),
                format!("ms-settings:{}", WIN_PANES[i]),
            ],
        ),
        Platform::LinuxX11 | Platform::LinuxWayland => {
            ("xdg-open", vec![format!("x-settings://{}", LINUX_PANES[i])])
        }
    }
}
fn run_settings_command(permission: Permission, platform: Platform) {
    let (program, args) = settings_command(permission, platform);
    let opened = std::process::Command::new(program)
        .args(&args)
        .status()
        .is_ok_and(|status| status.success());
    if opened {
        return;
    }
    if matches!(platform, Platform::LinuxX11 | Platform::LinuxWayland) {
        const FALLBACK_PANES: [&str; 5] = ["display", "sound", "privacy", "privacy", "sound"];
        let panel = FALLBACK_PANES[permission.index()];
        if let Err(error) = std::process::Command::new("gnome-control-center")
            .arg(panel)
            .spawn()
        {
            tracing::warn!(%error, "could not open the platform settings app");
        }
    } else {
        tracing::warn!(%program, "could not open the platform settings app");
    }
}
pub(crate) fn open_settings(permission: Permission, platform: Platform) {
    if std::thread::Builder::new()
        .name("ezdit-settings".to_owned())
        .spawn(move || run_settings_command(permission, platform))
        .is_err()
    {
        tracing::warn!("could not start the settings helper thread");
    }
}
fn permission_icon(permission: Permission) -> &'static rune::text::Icon {
    const ICONS: [&rune::text::Icon; 5] = [
        &icons::Monitor,
        &icons::Mic,
        &icons::Video,
        &icons::Keyboard,
        &icons::Volume,
    ];
    ICONS[permission.index()]
}
pub(crate) fn card<S: 'static>(
    card: PermissionCard,
    platform: Platform,
    on_open: impl Fn(&mut S, Permission) + 'static,
) -> El {
    let p = palette();
    let head = hrow(7.0)
        .w_full()
        .child(lbl(card.permission.title(), p.ink))
        .child(ui::badge(card.state.label(), card.state.tone()));
    let body = col()
        .w_full()
        .gap(3.0)
        .child(head)
        .child(caption(card.permission.purpose(), p.muted).wrap());
    let actions = hrow(6.0);
    let actions = if card.state.needs_action() {
        actions.child(ui::button_with_icon(
            &icons::Settings,
            "Open settings",
            Variant::Secondary,
            Size::Sm,
            move |s| {
                open_settings(card.permission, platform);
                on_open(s, card.permission);
            },
        ))
    } else {
        actions
    };
    let tile = el()
        .size(26.0, 26.0)
        .centered()
        .surface(7.0, card.state.tone().alpha(0.12), Color::default())
        .child(icon(permission_icon(card.permission), 15.0).color(card.state.tone()));
    row()
        .key(format!("permission/{}", slug(card.permission)))
        .w_full()
        .padding(10.0)
        .gap(10.0)
        .surface(8.0, p.surface, p.line)
        .child(tile)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(body)
                .child(actions),
        )
}
fn slug(permission: Permission) -> &'static str {
    const SLUGS: [&str; 5] = ["screen", "microphone", "camera", "input", "system-audio"];
    SLUGS[permission.index()]
}
pub(crate) fn view<S: 'static>(
    onboarding: &Onboarding,
    platform: Platform,
    on_open: impl Fn(&mut S, Permission) + 'static,
    on_dismiss: fn(&mut S),
) -> Option<El> {
    if !onboarding.is_visible() {
        return None;
    }
    let p = palette();
    let on_open = std::rc::Rc::new(on_open);
    let outstanding = onboarding.outstanding().len();
    let tone = [p.success, p.warning][(outstanding > 0) as usize];
    let head = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(lbl("Before you record", p.ink))
        .child(ui::badge(format!("{outstanding} left"), tone));
    let mut column = col()
        .key("recorder/onboarding")
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .surface(10.0, p.panel_raised, p.line_strong)
        .child(head);
    for card_state in &onboarding.cards {
        if card_state.state.needs_action() {
            let open = std::rc::Rc::clone(&on_open);
            column = column.child(card(*card_state, platform, move |s, permission| {
                open(s, permission);
            }));
        }
    }
    let anyway = ui::button("Record anyway", Variant::Ghost, Size::Sm, on_dismiss);
    column = column.child(row().w_full().justify_end().child(anyway));
    Some(column)
}
