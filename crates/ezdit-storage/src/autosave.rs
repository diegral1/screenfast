//! Debounced autosave: 600 ms window, newest snapshot only, serialised writes on one worker.
use crate::{SaveStatus, StorageError};
use ezdit_model::Project;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;
pub(crate) const AUTOSAVE_DELAY: Duration = Duration::from_millis(600);
type SaveFn = Box<dyn Fn(&Project) -> Result<(), StorageError> + Send + 'static>;
enum Command {
    Schedule(Arc<Project>),
    Flush(Sender<Result<(), StorageError>>),
    Cancel,
    Stop,
}
/// Debounced autosave with serialised, newest-only writes; status via [`Autosave::status`].
pub struct Autosave {
    sender: Sender<Command>,
    status: Arc<Mutex<SaveStatus>>,
    worker: Option<JoinHandle<()>>,
}
const STOPPED: &str = "Autosave stopped; save this project manually.";
fn set_shared_status(status: &Mutex<SaveStatus>, next: SaveStatus) {
    *status.lock().unwrap_or_else(PoisonError::into_inner) = next;
}
fn stopped() -> StorageError {
    StorageError::Io {
        path: "autosave".to_owned(),
        message: "the autosave worker stopped".to_owned(),
    }
}
impl Autosave {
    /// Starts autosave with an explicit debounce window.
    pub fn new(
        save: impl Fn(&Project) -> Result<(), StorageError> + Send + 'static,
        delay: Duration,
    ) -> Result<Self, StorageError> {
        let status = Arc::new(Mutex::new(SaveStatus::Idle));
        let (sender, receiver) = mpsc::channel();
        let worker_status = Arc::clone(&status);
        let save: SaveFn = Box::new(save);
        let worker = thread::Builder::new()
            .name("ezdit-autosave".to_owned())
            .spawn(move || run_worker(save, delay, &worker_status, &receiver))
            .map_err(|error| StorageError::Io {
                path: "autosave".to_owned(),
                message: error.to_string(),
            })?;
        Ok(Self {
            sender,
            status,
            worker: Some(worker),
        })
    }
    /// Starts autosave with the 600 ms reference debounce.
    pub fn with_default_delay(
        save: impl Fn(&Project) -> Result<(), StorageError> + Send + 'static,
    ) -> Result<Self, StorageError> {
        Self::new(save, AUTOSAVE_DELAY)
    }
    /// Queues an `Arc` snapshot (O(1) hand-off), replacing any older pending one.
    pub fn schedule(&self, project: Arc<Project>) {
        if self.sender.send(Command::Schedule(project)).is_err() {
            self.set_status(SaveStatus::Error(STOPPED.to_owned()));
        }
    }
    /// Drops the pending snapshot without writing it; an in-flight write finishes.
    pub fn cancel(&self) {
        if self.sender.send(Command::Cancel).is_err() {
            self.set_status(SaveStatus::Error(STOPPED.to_owned()));
        }
    }
    /// Cancels the debounce window and writes the newest snapshot now.
    pub fn flush(&self) -> Result<(), StorageError> {
        let (reply, answer) = mpsc::channel();
        self.sender
            .send(Command::Flush(reply))
            .map_err(|_| stopped())?;
        answer.recv().map_err(|_| stopped())?
    }
    /// Current save status.
    pub fn status(&self) -> SaveStatus {
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
    fn set_status(&self, status: SaveStatus) {
        set_shared_status(&self.status, status);
    }
}
impl Drop for Autosave {
    fn drop(&mut self) {
        let _ = self.sender.send(Command::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
fn save_pending(
    pending: &mut Option<Arc<Project>>,
    save: &SaveFn,
    status: &Mutex<SaveStatus>,
) -> Result<(), StorageError> {
    let Some(project) = pending.take() else {
        return Ok(());
    };
    set_shared_status(status, SaveStatus::Saving);
    let outcome = catch_unwind(AssertUnwindSafe(|| save(&project))).unwrap_or_else(|_| {
        Err(StorageError::Io {
            path: project.id.to_string(),
            message: "the save callback panicked".to_owned(),
        })
    });
    match &outcome {
        Ok(()) => set_shared_status(status, SaveStatus::Saved),
        Err(error) => set_shared_status(status, SaveStatus::Error(error.to_string())),
    }
    outcome
}
fn run_worker(
    save: SaveFn,
    delay: Duration,
    status: &Mutex<SaveStatus>,
    receiver: &Receiver<Command>,
) {
    let mut pending: Option<Arc<Project>> = None;
    loop {
        let received = if pending.is_some() {
            receiver.recv_timeout(delay)
        } else {
            receiver.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match received {
            Ok(Command::Schedule(project)) => pending = Some(project),
            Ok(Command::Flush(reply)) => {
                let result = save_pending(&mut pending, &save, status);
                let _ = reply.send(result);
            }
            Ok(Command::Cancel) => pending = None,
            Ok(Command::Stop) => return,
            Err(RecvTimeoutError::Timeout) => {
                let _ = save_pending(&mut pending, &save, status);
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::project;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Instant;
    type Names = Arc<Mutex<Vec<String>>>;
    fn recorder(saved: &Names) -> impl Fn(&Project) -> Result<(), StorageError> + use<> {
        let sink = Arc::clone(saved);
        move |project: &Project| {
            sink.lock().expect("sink").push(project.name.clone());
            Ok(())
        }
    }
    fn counter_fn(
        counter: &Arc<AtomicUsize>,
    ) -> impl Fn(&Project) -> Result<(), StorageError> + use<> {
        let counter = Arc::clone(counter);
        move |_project: &Project| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }
    fn names(saved: &Names) -> Vec<String> {
        saved.lock().expect("saved").clone()
    }
    #[test]
    fn debounce_flush_cancel_cases() {
        let saved = Arc::new(Mutex::new(Vec::new()));
        let a = Autosave::new(recorder(&saved), Duration::from_millis(30)).expect("autosave");
        for name in ["one", "two", "three"] {
            a.schedule(Arc::new(project(name)));
        }
        thread::sleep(Duration::from_millis(160));
        assert_eq!(names(&saved), vec!["three".to_owned()]);
        assert_eq!(a.status(), SaveStatus::Saved);
        drop(a);
        let saved = Arc::new(Mutex::new(Vec::<String>::new()));
        let (in_write, overlap) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let (sink, flag, raced) = (
            Arc::clone(&saved),
            Arc::clone(&in_write),
            Arc::clone(&overlap),
        );
        let a = Autosave::new(
            move |project| {
                if flag.swap(true, Ordering::SeqCst) {
                    raced.store(true, Ordering::SeqCst);
                }
                thread::sleep(Duration::from_millis(40));
                sink.lock().expect("sink").push(project.name.clone());
                flag.store(false, Ordering::SeqCst);
                Ok(())
            },
            Duration::from_millis(10),
        )
        .expect("autosave");
        a.schedule(Arc::new(project("first")));
        thread::sleep(Duration::from_millis(20));
        a.schedule(Arc::new(project("second")));
        thread::sleep(Duration::from_millis(200));
        assert_eq!(names(&saved), vec!["first".to_owned(), "second".to_owned()]);
        assert!(!overlap.load(Ordering::SeqCst), "writes must not overlap");
        drop(a);
        let saved = Arc::new(AtomicUsize::new(0));
        let a = Autosave::new(counter_fn(&saved), Duration::from_secs(60)).expect("autosave");
        let started = Instant::now();
        a.schedule(Arc::new(project("now")));
        a.flush().expect("flush");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(
            (saved.load(Ordering::SeqCst), a.status()),
            (1, SaveStatus::Saved)
        );
        let failing = Autosave::new(
            |_project| {
                Err(StorageError::InvalidProject {
                    message: "the disk went away".to_owned(),
                })
            },
            Duration::from_millis(10),
        )
        .expect("autosave");
        failing.schedule(Arc::new(project("doomed")));
        assert!(failing.flush().is_err());
        let SaveStatus::Error(message) = failing.status() else {
            panic!("expected an error status")
        };
        assert!(message.contains("the disk went away"));
        let saved = Arc::new(Mutex::new(Vec::new()));
        let a = Autosave::new(recorder(&saved), Duration::from_millis(150)).expect("autosave");
        a.schedule(Arc::new(project("discarded")));
        a.cancel();
        thread::sleep(Duration::from_millis(220));
        assert!(saved.lock().expect("saved").is_empty());
        assert_eq!(a.status(), SaveStatus::Idle);
        a.schedule(Arc::new(project("kept")));
        a.flush().expect("flush");
        assert_eq!(names(&saved), vec!["kept".to_owned()]);
        drop(a);
        let unsaved = Arc::new(AtomicUsize::new(0));
        {
            let a = Autosave::new(counter_fn(&unsaved), Duration::from_secs(60)).expect("autosave");
            a.schedule(Arc::new(project("unsaved")));
        }
        assert_eq!(unsaved.load(Ordering::SeqCst), 0);
    }
}
