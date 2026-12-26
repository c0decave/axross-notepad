//! Work off the window's thread: a job that can be cancelled, whose answer is
//! picked up by `poll` in a frame. Dropping the handle cancels the job.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

pub struct Bg<T> {
    rx: Receiver<T>,
    pub cancel: Arc<AtomicBool>,
    pub started: Instant,
}

impl<T: Send + 'static> Bg<T> {
    pub fn spawn(ctx: &egui::Context, name: &str, f: impl FnOnce(&AtomicBool) -> T + Send + 'static) -> Bg<T> {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (c2, ctx) = (cancel.clone(), ctx.clone());
        let spawned = std::thread::Builder::new().name(format!("axn-{name}")).spawn(move || {
            crate::diag::register_thread();
            let r = f(&c2);
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        if let Err(e) = spawned {
            log::error!("cannot start thread {name}: {e}");
        }
        Bg { rx, cancel, started: Instant::now() }
    }

    /// Wait for the answer (at exit, where nothing is left to keep responsive).
    pub fn wait(&mut self, d: std::time::Duration) -> Option<T> {
        self.rx.recv_timeout(d).ok()
    }

    pub fn poll(&mut self) -> Option<T> {
        self.rx.try_recv().ok()
    }
}

impl<T> Drop for Bg<T> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
