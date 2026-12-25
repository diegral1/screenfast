//! State shared between a backend handle and its listener threads.
use crate::keys::{KeyInfo, Modifier};
use crate::{InputEvent, InputSink};
use ezdit_core::KeyModifiers;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Instant;
const CTRL: u8 = 1 << 0;
const SHIFT: u8 = 1 << 1;
const ALT: u8 = 1 << 2;
const META: u8 = 1 << 3;
#[derive(Default)]
pub(crate) struct Shared {
    running: AtomicBool,
    sink: Mutex<Option<InputSink>>,
    origin: Mutex<Option<Instant>>,
    modifiers: AtomicU8,
}
impl Shared {
    pub(crate) fn begin(&self, origin: Instant, sink: InputSink) {
        *self.sink.lock().unwrap_or_else(|p| p.into_inner()) = Some(sink);
        *self.origin.lock().unwrap_or_else(|p| p.into_inner()) = Some(origin);
        self.modifiers.store(0, Ordering::Relaxed);
        self.running.store(true, Ordering::Release);
    }
    pub(crate) fn end(&self) {
        self.running.store(false, Ordering::Release);
        *self.sink.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *self.origin.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
    pub(crate) fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }
    pub(crate) fn origin(&self) -> Option<Instant> {
        *self.origin.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub(crate) fn set_modifier(&self, modifier: Modifier, down: bool) {
        let bit = match modifier {
            Modifier::Ctrl => CTRL,
            Modifier::Shift => SHIFT,
            Modifier::Alt => ALT,
            Modifier::Meta => META,
        };
        let previous = self.modifiers.load(Ordering::Relaxed);
        let next = match down {
            true => previous | bit,
            false => previous & !bit,
        };
        self.modifiers.store(next, Ordering::Relaxed);
    }
    pub(crate) fn modifiers(&self) -> KeyModifiers {
        let bits = self.modifiers.load(Ordering::Relaxed);
        KeyModifiers {
            ctrl: bits & CTRL != 0,
            shift: bits & SHIFT != 0,
            alt: bits & ALT != 0,
            meta: bits & META != 0,
        }
    }
    pub(crate) fn emit(&self, build: impl FnOnce(f64) -> InputEvent) {
        if !self.is_running() {
            return;
        }
        let origin = self.origin();
        let event = build(origin.map_or(0.0, |origin| origin.elapsed().as_secs_f64()));
        if let Some(sink) = self.sink.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            sink(event);
        }
    }
    pub(crate) fn emit_key(&self, info: KeyInfo, modifiers: KeyModifiers, down: bool) {
        self.emit(|t| InputEvent::Key {
            t,
            key: info.key.to_owned(),
            code: info.code.to_owned(),
            modifiers,
            down,
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gate_modifiers_and_clock() {
        let shared = Shared::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let sink: InputSink = Box::new(move |event| {
            let _ = tx.send(event.time());
        });
        shared.begin(Instant::now(), sink);
        shared.set_modifier(Modifier::Ctrl, true);
        shared.set_modifier(Modifier::Shift, true);
        assert!(shared.modifiers().ctrl && shared.modifiers().shift);
        shared.set_modifier(Modifier::Ctrl, false);
        assert!(!shared.modifiers().ctrl);
        let (dx, dy) = (1.0, 0.0);
        for _ in 0..2 {
            shared.emit(|t| InputEvent::MoveRel { t, dx, dy });
        }
        shared.end();
        let times: Vec<f64> = rx.try_iter().collect();
        assert_eq!(times.len(), 2);
        assert!(times[0] >= 0.0 && times[1] >= times[0]);
        let (tx2, rx2) = std::sync::mpsc::channel();
        let sink: InputSink = Box::new(move |event| {
            let _ = tx2.send(event.time());
        });
        shared.begin(Instant::now(), sink);
        shared.end();
        let (dx, dy) = (0.0, 1.0);
        shared.emit(|t| InputEvent::Wheel { t, dx, dy });
        assert!(rx2.try_recv().is_err());
    }
}
