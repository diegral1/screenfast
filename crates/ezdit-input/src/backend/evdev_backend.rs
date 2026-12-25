//! evdev backend for Linux Wayland: reads `/dev/input/event*` without grabbing devices.
use super::spawn_named;
use super::state::Shared;
use crate::keys::{linux_key, linux_modifier};
use crate::{InputBackend, InputError, InputEvent, InputSink, PermissionKind, PermissionStatus};
use evdev::{Device, KeyCode, RelativeAxisCode};
use ezdit_core::MouseButton;
use std::io::{Error, ErrorKind};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
const POLL_INTERVAL: Duration = Duration::from_millis(5);
type Axis = RelativeAxisCode;
#[derive(Default)]
pub(crate) struct EvdevBackend {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}
impl InputBackend for EvdevBackend {
    fn start_at(&mut self, origin: Instant, sink: InputSink) -> Result<(), InputError> {
        if self.shared.is_running() {
            return Err(InputError::AlreadyRunning);
        }
        for (kind, status) in crate::probe_permissions() {
            if kind == PermissionKind::InputGroup {
                match status {
                    PermissionStatus::Denied | PermissionStatus::NotAsked => {
                        let message = kind.fix().to_owned();
                        return Err(InputError::Permission { message });
                    }
                    PermissionStatus::Unsupported(message) => {
                        return Err(InputError::Unsupported { message });
                    }
                    PermissionStatus::Granted => {}
                }
            }
        }
        self.shared.begin(origin, sink);
        let mut found_pointer = false;
        for (path, device) in evdev::enumerate() {
            let pointer = device
                .supported_relative_axes()
                .is_some_and(|axes| axes.contains(Axis::REL_X) && axes.contains(Axis::REL_Y))
                && matches!(device.supported_keys(), Some(keys) if keys.contains(KeyCode::BTN_LEFT));
            let keyboard = !pointer
                && [KeyCode::KEY_A, KeyCode::KEY_Z, KeyCode::KEY_ENTER]
                    .iter()
                    .any(|code| matches!(device.supported_keys(), Some(keys) if keys.contains(*code)));
            if (!pointer && !keyboard) || device.set_nonblocking(true).is_err() {
                continue;
            }
            found_pointer |= pointer;
            let name = device.name().unwrap_or("unknown").to_owned();
            let shared = Arc::clone(&self.shared);
            let kind = if pointer { "pointer" } else { "keyboard" };
            let thread_name = format!("ezdit-evdev-{kind}-{}", path.display());
            let spawned = spawn_named(thread_name, move || {
                tracing::info!(device = %name, path = %path.display(), kind, "evdev device opened");
                run_device(path, device, shared, kind, pointer);
            });
            match spawned {
                Ok(handle) => self.threads.push(handle),
                Err(error) => tracing::warn!(%error, kind, "could not start an evdev thread"),
            }
        }
        if !found_pointer {
            self.shared.end();
            let message = format!(
                "no readable pointer device was found; {}",
                PermissionKind::InputGroup.fix()
            );
            return Err(InputError::Hook { message });
        }
        Ok(())
    }
    fn stop(&mut self) -> Result<(), InputError> {
        self.shared.end();
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
        Ok(())
    }
    fn origin(&self) -> Option<Instant> {
        self.shared.origin()
    }
}
#[derive(Default)]
struct Motion {
    dx: i64,
    dy: i64,
    wheel: i64,
    horizontal: i64,
    wheel_high_res: i64,
    horizontal_high_res: i64,
}
impl Motion {
    fn flush(&mut self, shared: &Shared) {
        if self.dx != 0 || self.dy != 0 {
            let (dx, dy) = (self.dx as f64, self.dy as f64);
            shared.emit(|t| InputEvent::MoveRel { t, dx, dy });
        }
        let dy = match self.wheel_high_res {
            0 => -(self.wheel as f64),
            hi => -(hi as f64) / 120.0,
        };
        let dx = match self.horizontal_high_res {
            0 => self.horizontal as f64,
            hi => hi as f64 / 120.0,
        };
        if dx != 0.0 || dy != 0.0 {
            shared.emit(|t| InputEvent::Wheel { t, dx, dy });
        }
        *self = Self::default();
    }
}
fn reopen_backoff(attempt: u32) -> Duration {
    Duration::from_millis(100 << attempt.min(4)).min(Duration::from_secs(1))
}
fn reopen_device(path: &PathBuf, kind: &str, shared: &Shared) -> Option<Device> {
    let mut attempt = 0_u32;
    while shared.is_running() {
        match Device::open(path) {
            Ok(device) if device.set_nonblocking(true).is_ok() => {
                tracing::info!(kind, path = %path.display(), "evdev device reopened after a read failure");
                return Some(device);
            }
            Ok(_) => {
                tracing::warn!(kind, path = %path.display(), "evdev device reopened but could not be set non-blocking; retrying")
            }
            Err(error) => {
                tracing::warn!(%error, kind, attempt, path = %path.display(), "evdev device could not be reopened yet; retrying until the take stops")
            }
        }
        attempt += 1;
        thread::sleep(reopen_backoff(attempt));
    }
    None
}
fn run_device(path: PathBuf, mut device: Device, shared: Arc<Shared>, kind: &str, pointer: bool) {
    let mut motion = Motion::default();
    while shared.is_running() {
        match read_events(&mut device, &shared, pointer, &mut motion) {
            Ok(()) => return,
            Err(error) => {
                if !shared.is_running() {
                    return;
                }
                tracing::warn!(%error, kind, path = %path.display(), "evdev device read failed; reopening so events keep flowing");
                if pointer {
                    motion.flush(&shared);
                }
                match reopen_device(&path, kind, &shared) {
                    Some(fresh) => {
                        device = fresh;
                        motion = Motion::default();
                    }
                    None => return,
                }
            }
        }
    }
}
fn read_events(dev: &mut Device, sh: &Shared, ptr: bool, m: &mut Motion) -> Result<(), Error> {
    use evdev::EventSummary::*;
    use evdev::SynchronizationCode;
    while sh.is_running() {
        let events = match dev.fetch_events() {
            Ok(events) => events,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                thread::sleep(POLL_INTERVAL);
                continue;
            }
            Err(error) => return Err(error),
        };
        for event in events {
            match event.destructure() {
                RelativeAxis(_, Axis::REL_X, v) => m.dx += i64::from(v),
                RelativeAxis(_, Axis::REL_Y, v) => m.dy += i64::from(v),
                RelativeAxis(_, Axis::REL_WHEEL, v) => m.wheel += i64::from(v),
                RelativeAxis(_, Axis::REL_HWHEEL, v) => m.horizontal += i64::from(v),
                RelativeAxis(_, Axis::REL_WHEEL_HI_RES, v) => m.wheel_high_res += i64::from(v),
                RelativeAxis(_, Axis::REL_HWHEEL_HI_RES, v) => {
                    m.horizontal_high_res += i64::from(v)
                }
                Key(_, code, value) => {
                    if ptr {
                        if let Some(button) = button_of(code) {
                            match value {
                                1 => sh.emit(|t| InputEvent::Down { t, button }),
                                0 => sh.emit(|t| InputEvent::Up { t, button }),
                                _ => {}
                            }
                        }
                    } else if value != 2 {
                        let down = value == 1;
                        if let Some(modifier) = linux_modifier(code) {
                            sh.set_modifier(modifier, down);
                        }
                        if let Some(info) = linux_key(code) {
                            sh.emit_key(info, sh.modifiers(), down);
                        }
                    }
                }
                Synchronization(_, SynchronizationCode::SYN_REPORT, _) if ptr => m.flush(sh),
                _ => {}
            }
        }
        if ptr {
            m.flush(sh);
        }
    }
    Ok(())
}
fn button_of(code: KeyCode) -> Option<MouseButton> {
    match code {
        KeyCode::BTN_LEFT => Some(MouseButton::Left),
        KeyCode::BTN_RIGHT => Some(MouseButton::Right),
        KeyCode::BTN_MIDDLE => Some(MouseButton::Middle),
        _ => None,
    }
}
