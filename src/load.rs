//! Background work: a value being fetched on another thread.
use anyhow::Result;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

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
impl<T: Send + 'static> Load<T> {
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
