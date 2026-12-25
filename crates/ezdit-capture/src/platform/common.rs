//! Shared capture plumbing compiled on every platform: the shared frame sink, the
use crate::{CaptureError, CapturedFrame, FrameSink};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
#[cfg(any(target_os = "windows", test))]
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;
pub(crate) type SharedSink = Arc<Mutex<FrameSink>>;
pub(crate) fn shared_sink(sink: FrameSink) -> SharedSink {
    Arc::new(Mutex::new(sink))
}
pub(crate) fn deliver(sink: &SharedSink, frame: CapturedFrame) {
    if let Ok(mut sink) = sink.lock() {
        sink(frame);
    }
}
pub(crate) fn forwarding_sink(shared: &SharedSink) -> FrameSink {
    let shared = Arc::clone(shared);
    Box::new(move |frame| deliver(&shared, frame))
}
pub(crate) fn wait_ready(
    ready: Receiver<Result<(), CaptureError>>,
    what: &str,
    timeout: Duration,
) -> Result<(), CaptureError> {
    match ready.recv_timeout(timeout) {
        Ok(result) => result,
        Err(_) => Err(CaptureError::start(format!(
            "{what} did not start in time. Close other capture apps and try again."
        ))),
    }
}
#[cfg(any(target_os = "windows", test))]
pub(crate) fn spawn_ready<F>(
    name: &str,
    timeout: Duration,
    what: &str,
    worker: F,
) -> Result<std::thread::JoinHandle<()>, CaptureError>
where
    F: FnOnce(Sender<Result<(), CaptureError>>) + Send + 'static,
{
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let handle = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || worker(ready_tx))
        .map_err(|error| {
            CaptureError::start(format!("the {what} worker could not start: {error}"))
        })?;
    match wait_ready(ready_rx, what, timeout) {
        Ok(()) => Ok(handle),
        Err(error) => {
            let _ = handle.join();
            Err(error)
        }
    }
}
pub(crate) struct WorkerHandle {
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}
impl WorkerHandle {
    pub(crate) fn new(stop: Arc<AtomicBool>, join: std::thread::JoinHandle<()>) -> Self {
        Self {
            stop,
            join: Some(join),
        }
    }
    pub(crate) fn stop_flag() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }
    pub(crate) fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
    pub(crate) fn stop(&mut self) {
        self.request_stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
impl Drop for WorkerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::AssetKind;
    #[test]
    fn spawn_ready_reports_errors_and_deliver_reaches_the_sink() {
        let handle = spawn_ready("test-ok", Duration::from_secs(5), "thing", |ready| {
            let _ = ready.send(Ok(()));
        })
        .expect("worker ready");
        let _ = handle.join();
        let error = spawn_ready("test-err", Duration::from_secs(5), "thing", |ready| {
            let _ = ready.send(Err(CaptureError::Cancelled));
        })
        .expect_err("worker error propagates");
        assert!(matches!(error, CaptureError::Cancelled));
        let seen = Arc::new(Mutex::new(0_u32));
        let counter = Arc::clone(&seen);
        let shared = shared_sink(Box::new(move |frame| {
            *counter.lock().expect("counter") = frame.width;
        }));
        let frame = CapturedFrame {
            kind: AssetKind::Screen,
            width: 640,
            height: 360,
            ..CapturedFrame::default()
        };
        deliver(&shared, frame);
        assert_eq!(*seen.lock().expect("counter"), 640);
    }
}
