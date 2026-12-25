//! `rdev` backend for Windows, macOS and X11; events are gated by `Shared` after `stop`.
use super::spawn_named;
use super::state::Shared;
use crate::keys::{rdev_key, rdev_modifier};
use crate::{InputBackend, InputError, InputEvent, InputSink};
use ezdit_core::MouseButton;
use rdev::{Button, Event, EventType};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
const MOVE_EPSILON: f64 = 0.5;
const MOVE_INTERVAL: Duration = Duration::from_millis(8);
#[derive(Default)]
pub(crate) struct RdevBackend {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}
impl RdevBackend {
    fn spawn_listener(&mut self) -> Result<(), InputError> {
        if matches!(&self.thread, Some(handle) if !handle.is_finished()) {
            return Ok(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        let shared = Arc::clone(&self.shared);
        let task = move || listen(shared);
        self.thread = Some(spawn_named("ezdit-rdev-input".to_owned(), task)?);
        Ok(())
    }
}
impl InputBackend for RdevBackend {
    fn start_at(&mut self, origin: Instant, sink: InputSink) -> Result<(), InputError> {
        if self.shared.is_running() {
            return Err(InputError::AlreadyRunning);
        }
        ensure_can_listen()?;
        self.shared.begin(origin, sink);
        if let Err(error) = self.spawn_listener() {
            self.shared.end();
            return Err(error);
        }
        Ok(())
    }
    fn stop(&mut self) -> Result<(), InputError> {
        self.shared.end();
        Ok(())
    }
    fn origin(&self) -> Option<Instant> {
        self.shared.origin()
    }
}
fn ensure_can_listen() -> Result<(), InputError> {
    #[cfg(target_os = "macos")]
    {
        for (kind, status) in crate::probe_permissions() {
            if status != crate::PermissionStatus::Granted {
                let message = kind.fix().to_owned();
                return Err(InputError::Permission { message });
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("DISPLAY").is_none() {
            let message = "No X11 display is available; run ezdit inside an X11 session or use the evdev backend on Wayland.".to_owned();
            return Err(InputError::Unsupported { message });
        }
    }
    Ok(())
}
#[derive(Default)]
struct Moves {
    last: Option<(f64, f64)>,
    at: Option<Instant>,
    pending: Option<(f64, f64)>,
}
impl Moves {
    fn flush(&mut self, shared: &Shared) {
        let Some((x, y)) = self.pending.take() else {
            return;
        };
        self.last = Some((x, y));
        self.at = Some(Instant::now());
        shared.emit(|t| InputEvent::MoveAbs { t, x, y });
    }
    fn push(&mut self, shared: &Shared, x: f64, y: f64) {
        let near = matches!(self.last, Some((lx, ly)) if (x - lx).abs() < MOVE_EPSILON && (y - ly).abs() < MOVE_EPSILON);
        if near {
            self.pending = None;
            return;
        }
        self.pending = Some((x, y));
        if self.at.is_none_or(|at| at.elapsed() >= MOVE_INTERVAL) {
            self.flush(shared);
        }
    }
}
fn listen(shared: Arc<Shared>) {
    let mut moves = Moves::default();
    let callback_shared = Arc::clone(&shared);
    let result = rdev::listen(move |event| {
        if !callback_shared.is_running() {
            return;
        }
        handle_event(&callback_shared, event, &mut moves);
    });
    if let Err(error) = result {
        tracing::error!(?error, "rdev input listener stopped");
        shared.end();
    }
}
fn handle_event(shared: &Shared, event: Event, moves: &mut Moves) {
    if !matches!(event.event_type, EventType::MouseMove { .. }) {
        moves.flush(shared);
    }
    match event.event_type {
        EventType::MouseMove { x, y } => moves.push(shared, x, y),
        EventType::ButtonPress(button) => {
            if let Some(button) = button_of(button) {
                shared.emit(|t| InputEvent::Down { t, button });
            }
        }
        EventType::ButtonRelease(button) => {
            if let Some(button) = button_of(button) {
                shared.emit(|t| InputEvent::Up { t, button });
            }
        }
        // Browser wheel deltas are positive downwards.
        EventType::Wheel { delta_x, delta_y } => {
            let (dx, dy) = (delta_x as f64, -(delta_y as f64));
            shared.emit(|t| InputEvent::Wheel { t, dx, dy });
        }
        EventType::KeyPress(key) => key_event(shared, key, true),
        EventType::KeyRelease(key) => key_event(shared, key, false),
    }
}
fn key_event(shared: &Shared, key: rdev::Key, down: bool) {
    if let Some(modifier) = rdev_modifier(key) {
        shared.set_modifier(modifier, down);
    }
    if let Some(info) = rdev_key(key) {
        shared.emit_key(info, shared.modifiers(), down);
    }
}
fn button_of(button: Button) -> Option<MouseButton> {
    match button {
        Button::Left => Some(MouseButton::Left),
        Button::Right => Some(MouseButton::Right),
        Button::Middle => Some(MouseButton::Middle),
        Button::Unknown(_) => None,
    }
}
