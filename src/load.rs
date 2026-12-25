//! Background work: a value being fetched on another thread.
use anyhow::Result;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};

static DIRTY: AtomicBool = AtomicBool::new(true);
/// Ask for a redraw, from any thread.
pub fn mark_dirty() {
    DIRTY.store(true, Ordering::Release);
}
pub fn take_dirty() -> bool {
    DIRTY.swap(false, Ordering::AcqRel)
}

pub struct Load<T> {
    rx: Option<Receiver<Result<T>>>,
    done: Option<Result<T, String>>,
}
type Job = Box<dyn FnOnce() + Send>;
/// One thread for everything that changes something on the server, so that
/// changes arrive in the order they were made.
fn queue(j: Job) {
    static TX: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        std::thread::spawn(move || {
            for j in rx {
                // A failing job must not take the queue down with it.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(j));
            }
        });
        Mutex::new(tx)
    });
    let _ = tx.lock().unwrap().send(j);
}

impl<T: Send + 'static> Load<T> {
    /// Like `start`, but after all earlier queued work.
    pub fn queued(f: impl FnOnce() -> Result<T> + Send + 'static) -> Self {
        let (tx, rx) = channel();
        queue(Box::new(move || {
            let _ = tx.send(f());
            mark_dirty();
        }));
        Self { rx: Some(rx), done: None }
    }
    pub fn start(f: impl FnOnce() -> Result<T> + Send + 'static) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            mark_dirty();
        });
        Self { rx: Some(rx), done: None }
    }
    /// Collects a finished result. True exactly once, when it arrives.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        match rx.try_recv() {
            Ok(r) => {
                self.done = Some(r.map_err(|e| format!("{e:#}")));
                self.rx = None;
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(_) => {
                self.done = Some(Err("Something went wrong inside the app".into()));
                self.rx = None;
                true
            }
        }
    }
    pub fn ok(&self) -> Option<&T> {
        self.done.as_ref()?.as_ref().ok()
    }
    pub fn ok_mut(&mut self) -> Option<&mut T> {
        self.done.as_mut()?.as_mut().ok()
    }
    pub fn err(&self) -> Option<&str> {
        self.done.as_ref()?.as_ref().err().map(|s| s.as_str())
    }
    pub fn pending(&self) -> bool {
        self.done.is_none()
    }
}
