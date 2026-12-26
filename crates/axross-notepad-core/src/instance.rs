//! One editor per user. The first process takes a lock in the state folder and listens for
//! the others; a later start hands its files to it and ends. Where that is not possible (no
//! lock, no answer) the later process runs with its own, separate session folder: it never reads,
//! writes or cleans the shared session and backups.
//!
//! Transport: a unix socket (in `$XDG_RUNTIME_DIR/axross-notepad`, mode 0700, or in the state
//! folder, also 0700) on unix; elsewhere (Windows) an inbox folder in the per-user state folder
//! that the first process polls. A named pipe would need unsafe FFI that cannot be tested here.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

const MAX_MESSAGE: u64 = 4 << 20;
const IO_TIMEOUT: Duration = Duration::from_secs(2);
const LOCK_FILE: &str = "instance.lock";
const SOCKET_FILE: &str = "instance.sock";
const INBOX: &str = "inbox";

/// What a later start asks the running editor to do.
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Default)]
pub struct Request {
    pub open: Vec<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Transport {
    Socket,
    Inbox,
}

impl Transport {
    pub fn native() -> Transport {
        if cfg!(unix) { Transport::Socket } else { Transport::Inbox }
    }
}

pub enum Role {
    /// This process is the editor; later starts send it their files.
    Primary(Primary),
    /// The running editor has the files: this process has nothing left to do.
    Forwarded,
    /// Another editor holds the lock but did not answer (or no lock could be taken): run with
    /// a session folder of its own.
    Separate,
}

pub struct Primary {
    _lock: File,
    pub requests: Receiver<Request>,
    waker: Arc<Mutex<Option<Box<dyn Fn() + Send>>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    socket: Option<PathBuf>,
}

impl Primary {
    /// Called after a request arrived (to wake the window).
    pub fn set_waker(&self, f: impl Fn() + Send + 'static) {
        *self.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(f));
    }
}

impl Drop for Primary {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(s) = &self.socket {
            let _ = fs::remove_file(s);
        }
    }
}

fn private_dir(d: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(d)
}

/// Try to become the editor of `state`; otherwise hand `files` to the one that is.
/// `runtime` is where the socket lives (`$XDG_RUNTIME_DIR`), if there is one.
pub fn acquire(state: &Path, runtime: Option<&Path>, files: &[PathBuf], transport: Transport) -> Role {
    if private_dir(state).is_err() {
        return Role::Separate;
    }
    let lock = match open_lock(&state.join(LOCK_FILE)) {
        Ok(l) => l,
        Err(_) => return Role::Separate,
    };
    match lock.try_lock() {
        Ok(()) => match listen(state, runtime, transport, lock) {
            Ok(p) => Role::Primary(p),
            Err(e) => {
                log::warn!("single instance: cannot listen ({e}); later starts will run on their own");
                Role::Separate
            }
        },
        Err(fs::TryLockError::WouldBlock) => {
            let req = Request { open: files.to_vec() };
            match send(state, runtime, transport, &req) {
                Ok(()) => Role::Forwarded,
                Err(e) => {
                    log::warn!("single instance: the running editor did not answer ({e}); separate session");
                    Role::Separate
                }
            }
        }
        Err(_) => Role::Separate,
    }
}

fn open_lock(p: &Path) -> io::Result<File> {
    let mut o = fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(p)
}

fn socket_path(state: &Path, runtime: Option<&Path>) -> io::Result<PathBuf> {
    match runtime.filter(|r| r.is_absolute()) {
        Some(r) => {
            let d = r.join("axross-notepad");
            private_dir(&d)?;
            Ok(d.join(SOCKET_FILE))
        }
        None => Ok(state.join(SOCKET_FILE)),
    }
}

fn listen(state: &Path, runtime: Option<&Path>, transport: Transport, lock: File) -> io::Result<Primary> {
    let (tx, rx) = channel();
    let waker: Arc<Mutex<Option<Box<dyn Fn() + Send>>>> = Arc::new(Mutex::new(None));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut socket = None;
    match transport {
        #[cfg(unix)]
        Transport::Socket => {
            use std::os::unix::net::UnixListener;
            let path = socket_path(state, runtime)?;
            // (the lock is ours: a socket file that is still there is a leftover)
            let _ = fs::remove_file(&path);
            let l = UnixListener::bind(&path)?;
            socket = Some(path);
            let (w, s) = (waker.clone(), stop.clone());
            std::thread::Builder::new().name("instance".into()).spawn(move || serve_socket(l, tx, w, s))?;
        }
        #[cfg(not(unix))]
        Transport::Socket => return Err(io::Error::other("no unix sockets here")),
        Transport::Inbox => {
            let dir = state.join(INBOX);
            private_dir(&dir)?;
            // (leftovers of a crashed start)
            if let Ok(rd) = fs::read_dir(&dir) {
                for e in rd.flatten() {
                    let _ = fs::remove_file(e.path());
                }
            }
            let (w, s) = (waker.clone(), stop.clone());
            std::thread::Builder::new().name("instance".into()).spawn(move || serve_inbox(dir, tx, w, s))?;
        }
    }
    Ok(Primary { _lock: lock, requests: rx, waker, stop, socket })
}

fn deliver(tx: &Sender<Request>, waker: &Mutex<Option<Box<dyn Fn() + Send>>>, r: Request) -> bool {
    let ok = tx.send(r).is_ok();
    if let Some(w) = waker.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        w();
    }
    ok
}

fn parse(bytes: &[u8]) -> Option<Request> {
    let r: Request = serde_json::from_slice(bytes).ok()?;
    // (only absolute paths: a relative one would mean the folder of the editor, not of the sender)
    r.open.iter().all(|p| p.is_absolute()).then_some(r)
}

#[cfg(unix)]
fn serve_socket(
    l: std::os::unix::net::UnixListener,
    tx: Sender<Request>,
    waker: Arc<Mutex<Option<Box<dyn Fn() + Send>>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
) {
    for c in l.incoming() {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let Ok(c) = c else { continue };
        let _ = c.set_read_timeout(Some(IO_TIMEOUT));
        let _ = c.set_write_timeout(Some(IO_TIMEOUT));
        let mut line = vec![];
        let mut rd = BufReader::new((&c).take(MAX_MESSAGE));
        if rd.read_until(b'\n', &mut line).is_err() {
            continue;
        }
        let Some(req) = parse(&line) else {
            let _ = (&c).write_all(b"bad\n");
            continue;
        };
        if deliver(&tx, &waker, req) {
            let _ = (&c).write_all(b"ok\n");
        } else {
            return;
        }
    }
}

fn serve_inbox(
    dir: PathBuf,
    tx: Sender<Request>,
    waker: Arc<Mutex<Option<Box<dyn Fn() + Send>>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
) {
    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        if let Ok(rd) = fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_none_or(|x| x != "req") {
                    continue;
                }
                let bytes = fs::File::open(&p).and_then(|f| {
                    let mut v = vec![];
                    f.take(MAX_MESSAGE).read_to_end(&mut v).map(|_| v)
                });
                // (the sender waits for the file to go away: that is the answer)
                let _ = fs::remove_file(&p);
                if let Some(r) = bytes.ok().and_then(|b| parse(&b)) {
                    if !deliver(&tx, &waker, r) {
                        return;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn send(state: &Path, runtime: Option<&Path>, transport: Transport, req: &Request) -> io::Result<()> {
    let mut msg = serde_json::to_vec(req).map_err(io::Error::other)?;
    msg.push(b'\n');
    // (the first editor may still be starting up: try for a moment)
    let end = Instant::now() + Duration::from_secs(3);
    let mut last = io::Error::other("no answer");
    while Instant::now() < end {
        match send_once(state, runtime, transport, &msg) {
            Ok(()) => return Ok(()),
            Err(e) => last = e,
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(last)
}

fn send_once(state: &Path, runtime: Option<&Path>, transport: Transport, msg: &[u8]) -> io::Result<()> {
    match transport {
        #[cfg(unix)]
        Transport::Socket => {
            let mut c = std::os::unix::net::UnixStream::connect(socket_path(state, runtime)?)?;
            c.set_read_timeout(Some(IO_TIMEOUT))?;
            c.set_write_timeout(Some(IO_TIMEOUT))?;
            c.write_all(msg)?;
            let mut ans = String::new();
            BufReader::new(&c).read_line(&mut ans)?;
            if ans.trim() == "ok" { Ok(()) } else { Err(io::Error::other("refused")) }
        }
        #[cfg(not(unix))]
        Transport::Socket => Err(io::Error::other("no unix sockets here")),
        Transport::Inbox => {
            let dir = state.join(INBOX);
            if !dir.is_dir() {
                return Err(io::Error::new(io::ErrorKind::NotFound, "no inbox"));
            }
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let nanos =
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let name =
                format!("{}-{nanos}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
            let tmp = dir.join(format!("{name}.tmp"));
            let fin = dir.join(format!("{name}.req"));
            fs::write(&tmp, msg)?;
            fs::rename(&tmp, &fin)?;
            let end = Instant::now() + IO_TIMEOUT;
            while Instant::now() < end {
                if !fin.exists() {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            let _ = fs::remove_file(&fin);
            Err(io::Error::new(io::ErrorKind::TimedOut, "the running editor did not pick the request up"))
        }
    }
}

/// The session folder of a process that could not hand over to the running editor: it is the
/// process's own (named after its pid), so nothing it does can touch the shared one.
pub fn separate_state(state: &Path) -> PathBuf {
    state.join("separate").join(std::process::id().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("axn-inst-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn roundtrip(t: Transport, n: &str) {
        let root = tmp(n);
        let (state, run) = (root.join("state"), root.join("run"));
        let Role::Primary(p) = acquire(&state, Some(&run), &[], t) else { panic!("first start is the editor") };
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let w2 = woken.clone();
        p.set_waker(move || {
            w2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let files = vec![PathBuf::from("/tmp/a.txt"), PathBuf::from("/tmp/b b.txt")];
        assert!(matches!(acquire(&state, Some(&run), &files, t), Role::Forwarded));
        let got = p.requests.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(got.open, files);
        assert!(woken.load(std::sync::atomic::Ordering::SeqCst) >= 1);
        // a third one, a start without files (raise the window)
        assert!(matches!(acquire(&state, Some(&run), &[], t), Role::Forwarded));
        assert!(p.requests.recv_timeout(Duration::from_secs(3)).unwrap().open.is_empty());
        #[cfg(unix)]
        if t == Transport::Socket {
            use std::os::unix::fs::PermissionsExt;
            let m = fs::metadata(run.join("axross-notepad")).unwrap().permissions().mode();
            assert_eq!(m & 0o077, 0, "the socket folder is private");
        }
        drop(p);
        // the editor ended: the next start is the editor again
        assert!(matches!(acquire(&state, Some(&run), &[], t), Role::Primary(_)));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_second_start_hands_its_files_to_the_first_over_the_socket() {
        roundtrip(Transport::Socket, "sock");
    }

    #[test]
    fn a_second_start_hands_its_files_to_the_first_over_the_inbox() {
        roundtrip(Transport::Inbox, "inbox");
    }

    #[test]
    fn the_socket_lives_in_the_state_folder_without_a_runtime_dir() {
        let root = tmp("norun");
        let t = Transport::native();
        let Role::Primary(p) = acquire(&root, None, &[], t) else { panic!() };
        assert!(matches!(acquire(&root, None, &["/x/y".into()], t), Role::Forwarded));
        assert_eq!(p.requests.recv_timeout(Duration::from_secs(3)).unwrap().open, vec![PathBuf::from("/x/y")]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_holder_that_does_not_answer_means_a_separate_session() {
        let root = tmp("deaf");
        // the lock is held, but nothing listens
        let l = open_lock(&root.join(LOCK_FILE)).unwrap();
        l.try_lock().unwrap();
        let t0 = Instant::now();
        assert!(matches!(acquire(&root, None, &["/a".into()], Transport::native()), Role::Separate));
        assert!(t0.elapsed() < Duration::from_secs(10));
        let s = separate_state(&root);
        assert!(s.starts_with(&root) && s != root);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn relative_paths_in_a_request_are_refused() {
        assert!(parse(br#"{"open":["rel/x"]}"#).is_none());
        assert!(parse(b"nonsense").is_none());
        assert_eq!(parse(br#"{"open":["/abs"]}"#).unwrap().open, vec![PathBuf::from("/abs")]);
    }
}
