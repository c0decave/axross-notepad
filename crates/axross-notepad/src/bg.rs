//! Work off the window's thread: a job that can be cancelled, whose answer is
//! picked up by `poll` in a frame. Dropping the handle cancels the job.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Workers that open files: 4, and up to 16 when a job has waited 2 seconds (a share that never
/// answers holds a worker; the other files must still open).
const POOL_BASE: usize = 4;
const POOL_MAX: usize = 16;
const POOL_PATIENCE: Duration = Duration::from_secs(2);

type Job = Box<dyn FnOnce() + Send>;

struct PoolState {
    queue: VecDeque<(Instant, Job)>,
    workers: usize,
    idle: usize,
    timer: bool,
}

struct Pool {
    st: Mutex<PoolState>,
    cv: Condvar,
}

fn pool() -> &'static Pool {
    static P: OnceLock<Pool> = OnceLock::new();
    P.get_or_init(|| Pool {
        st: Mutex::new(PoolState { queue: VecDeque::new(), workers: 0, idle: 0, timer: false }),
        cv: Condvar::new(),
    })
}

fn lock(p: &Pool) -> std::sync::MutexGuard<'_, PoolState> {
    p.st.lock().unwrap_or_else(|e| e.into_inner())
}

/// Start one more worker (the state is locked by the caller); false if the thread cannot start.
fn add_worker(st: &mut PoolState) -> bool {
    let spawned = std::thread::Builder::new().name("axn-open".into()).spawn(|| {
        crate::diag::register_thread();
        let p = pool();
        loop {
            let job = {
                let mut st = lock(p);
                loop {
                    if let Some((_, j)) = st.queue.pop_front() {
                        break j;
                    }
                    st.idle += 1;
                    st = p.cv.wait(st).unwrap_or_else(|e| e.into_inner());
                    st.idle -= 1;
                }
            };
            // (a job that panics ends with its sender dropped: its tab shows an error; the worker stays)
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        }
    });
    match spawned {
        Ok(_) => {
            st.workers += 1;
            true
        }
        Err(e) => {
            log::error!("cannot start an open worker: {e}");
            false
        }
    }
}

fn submit(job: Job) {
    let p = pool();
    let mut st = lock(p);
    st.queue.push_back((Instant::now(), job));
    if st.idle < st.queue.len() && st.workers < POOL_BASE {
        add_worker(&mut st);
    }
    if st.workers == 0 {
        // no thread at all: the jobs are dropped, their handles report "dead" (an error on the tab)
        st.queue.clear();
        return;
    }
    if !st.timer && st.workers < POOL_MAX {
        st.timer = true;
        let ok = std::thread::Builder::new().name("axn-open-timer".into()).spawn(|| {
            let p = pool();
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let mut st = lock(p);
                match st.queue.front() {
                    None => {
                        st.timer = false;
                        return;
                    }
                    Some((t, _)) if t.elapsed() > POOL_PATIENCE && st.idle == 0 && st.workers < POOL_MAX => {
                        add_worker(&mut st);
                    }
                    _ => {}
                }
            }
        });
        if ok.is_err() {
            st.timer = false;
        }
    }
    drop(st);
    p.cv.notify_one();
}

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

    /// Like [`Bg::spawn`], but on one of a few shared workers (a start with thousands of files is
    /// a queue, not thousands of threads). A job dropped before its turn never runs. If no thread
    /// can be had, `poll_or` answers with its fallback.
    pub fn spawn_queued(ctx: &egui::Context, f: impl FnOnce(&AtomicBool) -> T + Send + 'static) -> Bg<T> {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (c2, ctx) = (cancel.clone(), ctx.clone());
        submit(Box::new(move || {
            if c2.load(Ordering::Relaxed) {
                return;
            }
            let r = f(&c2);
            let _ = tx.send(r);
            ctx.request_repaint();
        }));
        Bg { rx, cancel, started: Instant::now() }
    }

    /// Wait for the answer (at exit, where nothing is left to keep responsive).
    pub fn wait(&mut self, d: std::time::Duration) -> Option<T> {
        self.rx.recv_timeout(d).ok()
    }

    pub fn poll(&mut self) -> Option<T> {
        self.rx.try_recv().ok()
    }

    /// The answer, or `dead()` if the job can never answer (its thread did not start, or panicked).
    pub fn poll_or(&mut self, dead: impl FnOnce() -> T) -> Option<T> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(dead()),
        }
    }
}

impl<T> Drop for Bg<T> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crowd_of_jobs_runs_on_a_few_threads_and_a_panic_is_an_answer_of_its_own() {
        let ctx = egui::Context::default();
        let seen = Arc::new(Mutex::new(std::collections::HashSet::new()));
        let mut jobs: Vec<Bg<usize>> = (0..200)
            .map(|i| {
                let seen = seen.clone();
                Bg::spawn_queued(&ctx, move |_| {
                    seen.lock().unwrap().insert(std::thread::current().id());
                    std::thread::sleep(Duration::from_millis(1));
                    i
                })
            })
            .collect();
        let boom = Bg::spawn_queued(&ctx, |_| -> usize { panic!("a loader that dies") });
        let mut boom = boom;
        let t = Instant::now();
        let mut got = 0;
        while got < jobs.len() && t.elapsed() < Duration::from_secs(20) {
            for (i, j) in jobs.iter_mut().enumerate() {
                if let Some(v) = j.poll() {
                    assert_eq!(v, i);
                    got += 1;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(got, 200);
        assert!(seen.lock().unwrap().len() <= POOL_MAX, "{} threads", seen.lock().unwrap().len());
        // (the dead job answers with the fallback, so a tab shows an error instead of "Loading")
        let mut r = None;
        while r.is_none() && t.elapsed() < Duration::from_secs(20) {
            r = boom.poll_or(|| 999);
        }
        assert_eq!(r, Some(999));
    }
}
