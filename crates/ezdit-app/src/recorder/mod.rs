//! Recording setup, countdown, floating HUD and permission onboarding.
pub(crate) mod countdown;
pub(crate) mod encode;
pub(crate) mod glyphs;
pub(crate) mod hotkeys;
pub mod hud;
pub(crate) mod onboarding;
pub(crate) mod pickers;
pub(crate) mod session_worker;
pub(crate) mod sfx;
pub mod state;
pub(crate) use hud::HudMsg;
pub(crate) use onboarding::{Onboarding, Permission};
pub(crate) use state::{Msg, PhoneCameraUi, Recorder, SavedTake};
