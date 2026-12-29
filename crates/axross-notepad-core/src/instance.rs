//! One editor per user. The first process takes a lock in the state folder and listens for
//! the others; a later start hands its files to it and ends. Where that is not possible (no
//! lock, no answer) the later process runs with its own, separate session folder: it never reads,
//! writes or cleans the shared session and backups (what it leaves is offered again at a later
//! start, see `Store::stranded`).
//!
//! Transport: a unix socket (in `$XDG_RUNTIME_DIR/axross-notepad`, mode 0700, or in the state
//! folder, also 0700; a short path under the temporary folder when the path is too long for a
//! socket) on unix; elsewhere (Windows) an inbox folder in the per-user state folder that the
//! first process polls. A named pipe would need unsafe FFI that cannot be tested here.
//!
//! A closing editor stops taking requests first (`Primary::close`): it answers "closing", the
//! sender waits for the lock and becomes the editor itself. What arrived before the close is
//! handed back by `Primary::drain`, so nothing is lost in between.

use std::fs::{self, File};
use std::io;
#[cfg(unix)]
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

type Waker = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

/// The most one request may carry on the wire.
const MAX_MESSAGE: usize = 8 << 20;
/// More paths than this in one request are cut off (and counted in `Request::skipped`).
pub const MAX_PATHS: usize = 10_000;
/// A path longer than this (bytes) is skipped.
const MAX_PATH_LEN: usize = 4096;
/// One connection gets this long in total, however slowly it sends.
#[cfg_attr(not(unix), allow(dead_code))]
const CONN_DEADLINE: Duration = Duration::from_secs(2);
const IO_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg_attr(not(unix), allow(dead_code))]
const MAX_CONNS: usize = 8;
/// How long a start tries to reach an editor that is still starting.
const WAIT_NO_ANSWER: Duration = Duration::from_secs(3);
/// How long a start waits for an editor that said it is closing.
const WAIT_CLOSING: Duration = Duration::from_secs(20);
/// Inbox files older than this were left by a crashed process.
const STALE: Duration = Duration::from_secs(10 * 60);
const LOCK_FILE: &str = "instance.lock";
#[cfg(unix)]
const SOCKET_FILE: &str = "instance.sock";
/// `sun_path` is 108 bytes on Linux and 104 on macOS (with the NUL).
#[cfg(unix)]
const SOCKET_PATH_MAX: usize = 100;
const INBOX: &str = "inbox";

/// What a later start asks the running editor to do.
#[derive(Debug, PartialEq, Eq, Default, Clone)]
pub struct Request {
    pub open: Vec<PathBuf>,
    /// Where the caret goes: (index into `open`, line, column), line and column from 1.
    pub at: Vec<(usize, usize, usize)>,
    /// Paths that were left out (too many, or too long).
    pub skipped: usize,
}

/// A path on the wire: text when it is valid Unicode, else the raw units of the name
/// (bytes on unix, UTF-16 units on Windows).
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum WirePath {
    Text(String),
    Raw(Vec<u32>),
}

#[derive(Serialize, Deserialize, Default)]
struct Wire {
    open: Vec<WirePath>,
    #[serde(default)]
    skipped: usize,
    /// Left out when empty. An editor of an earlier build ignores it and still opens the files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    at: Vec<(usize, usize, usize)>,
}

impl WirePath {
    pub(crate) fn of(p: &Path) -> WirePath {
        match p.to_str() {
            Some(s) => WirePath::Text(s.to_owned()),
            None => WirePath::Raw(raw_units(p)),
        }
    }

    pub(crate) fn to_path(&self) -> Option<PathBuf> {
        match self {
            WirePath::Text(s) => Some(PathBuf::from(s)),
            WirePath::Raw(v) => from_raw(v),
        }
    }
}

#[cfg(unix)]
fn raw_units(p: &Path) -> Vec<u32> {
    use std::os::unix::ffi::OsStrExt;
    p.as_os_str().as_bytes().iter().map(|&b| u32::from(b)).collect()
}

#[cfg(windows)]
fn raw_units(p: &Path) -> Vec<u32> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().map(u32::from).collect()
}

#[cfg(not(any(unix, windows)))]
fn raw_units(p: &Path) -> Vec<u32> {
    p.to_string_lossy().chars().map(u32::from).collect()
}

#[cfg(unix)]
fn from_raw(v: &[u32]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let b: Option<Vec<u8>> = v.iter().map(|&u| u8::try_from(u).ok()).collect();
    Some(PathBuf::from(std::ffi::OsString::from_vec(b?)))
}

#[cfg(windows)]
fn from_raw(v: &[u32]) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let w: Option<Vec<u16>> = v.iter().map(|&u| u16::try_from(u).ok()).collect();
    Some(PathBuf::from(std::ffi::OsString::from_wide(&w?)))
}

#[cfg(not(any(unix, windows)))]
fn from_raw(v: &[u32]) -> Option<PathBuf> {
    Some(PathBuf::from(v.iter().filter_map(|&u| char::from_u32(u)).collect::<String>()))
}

impl Request {
    fn encode(&self) -> Vec<u8> {
        let open: Vec<WirePath> = self.open.iter().take(MAX_PATHS).map(|p| WirePath::of(p)).collect();
        let skipped = self.skipped + self.open.len().saturating_sub(MAX_PATHS);
        let at = self.at.iter().copied().filter(|a| a.0 < open.len()).collect();
        let mut v = serde_json::to_vec(&Wire { open, skipped, at }).unwrap_or_default();
        v.push(b'\n');
        v
    }
}

/// The request in `bytes`; `None` for anything that is not one (or has a relative path).
fn parse(bytes: &[u8]) -> Option<Request> {
    let w: Wire = serde_json::from_slice(bytes).ok()?;
    let mut r = Request { open: vec![], at: vec![], skipped: w.skipped };
    let at: std::collections::HashMap<usize, (usize, usize)> =
        w.at.into_iter().filter(|a| a.1 > 0 && a.2 > 0).map(|a| (a.0, (a.1, a.2))).collect();
    for (sent, p) in w.open.into_iter().enumerate() {
        let path = p.to_path()?;
        // (only absolute paths: a relative one would mean the folder of the editor, not of the sender)
        if !path.is_absolute() {
            return None;
        }
        if r.open.len() >= MAX_PATHS || path.as_os_str().len() > MAX_PATH_LEN {
            r.skipped += 1;
        } else {
            if let Some(&(line, col)) = at.get(&sent) {
                r.at.push((r.open.len(), line, col));
            }
            r.open.push(path);
        }
    }
    Some(r)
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

/// What the listener threads share with the editor.
struct Shared {
    tx: Sender<Request>,
    waker: Waker,
    /// True once the editor is closing: nothing is delivered any more.
    closed: Mutex<bool>,
    stop: AtomicBool,
    #[cfg_attr(not(unix), allow(dead_code))]
    conns: AtomicUsize,
}

impl Shared {
    /// The answer to one request's bytes.
    fn handle(&self, bytes: &[u8]) -> Answer {
        let Some(req) = parse(bytes) else { return Answer::Bad };
        {
            let closed = self.closed.lock().unwrap_or_else(|e| e.into_inner());
            if *closed || self.tx.send(req).is_err() {
                return Answer::Closing;
            }
        }
        if let Some(w) = self.waker.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            w();
        }
        Answer::Ok
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Answer {
    Ok,
    Bad,
    Closing,
}

impl Answer {
    #[cfg(unix)]
    fn line(self) -> &'static [u8] {
        match self {
            Answer::Ok => b"ok\n",
            Answer::Bad => b"bad\n",
            Answer::Closing => b"closing\n",
        }
    }
}

pub struct Primary {
    _lock: File,
    pub requests: Receiver<Request>,
    shared: Arc<Shared>,
    socket: Option<PathBuf>,
}

impl Primary {
    /// Called after a request arrived (to wake the window).
    pub fn set_waker(&self, f: impl Fn() + Send + 'static) {
        *self.shared.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(f));
    }

    /// The editor is closing: later requests are refused ("closing"), so their senders start an
    /// editor of their own. Requests that were accepted before are still in `requests` (see
    /// [`Primary::drain`]).
    pub fn close(&self) {
        *self.shared.closed.lock().unwrap_or_else(|e| e.into_inner()) = true;
    }

    /// Everything accepted so far and not yet taken (call after [`Primary::close`] to get the rest).
    pub fn drain(&self) -> Vec<Request> {
        let mut v = vec![];
        while let Ok(r) = self.requests.try_recv() {
            v.push(r);
        }
        v
    }
}

impl Drop for Primary {
    fn drop(&mut self) {
        self.close();
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(s) = &self.socket {
            let _ = fs::remove_file(s);
        }
    }
}

/// A folder only this user can use: created 0700, an existing one of ours is tightened, one of
/// somebody else's (or a link) is refused.
fn private_dir(d: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(d)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let m = fs::symlink_metadata(d)?;
        if !m.is_dir() || m.uid() != crate::sys::effective_uid() {
            return Err(io::Error::other("not a folder of this user"));
        }
        if m.mode() & 0o077 != 0 {
            fs::set_permissions(d, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// Try to become the editor of `state`; otherwise hand `files` to the one that is.
/// `runtime` is where the socket lives (`$XDG_RUNTIME_DIR`), if there is one.
pub fn acquire(state: &Path, runtime: Option<&Path>, files: &[PathBuf], transport: Transport) -> Role {
    acquire_at(state, runtime, files, &[], transport)
}

/// [`acquire`] with caret positions for some of the files (see [`Request::at`]).
pub fn acquire_at(
    state: &Path,
    runtime: Option<&Path>,
    files: &[PathBuf],
    at: &[(usize, usize, usize)],
    transport: Transport,
) -> Role {
    if private_dir(state).is_err() {
        return Role::Separate;
    }
    let lock = match open_lock(&state.join(LOCK_FILE)) {
        Ok(l) => l,
        Err(_) => return Role::Separate,
    };
    let msg = Request { open: files.to_vec(), at: at.to_vec(), skipped: 0 }.encode();
    let start = Instant::now();
    let mut deadline = start + WAIT_NO_ANSWER;
    let mut last = io::Error::other("no answer");
    loop {
        match lock.try_lock() {
            Ok(()) => {
                return Role::Primary(match listen(state, runtime, transport) {
                    Ok((requests, shared, socket)) => Primary { _lock: lock, requests, shared, socket },
                    Err(e) => {
                        // (the lock is ours: the session is this process's; only the hand-over fails)
                        log::warn!(
                            "single instance: cannot listen ({}); later starts will run on their own",
                            crate::sys::esc(&e)
                        );
                        no_listener(lock)
                    }
                });
            }
            Err(fs::TryLockError::WouldBlock) => {}
            Err(_) => return Role::Separate,
        }
        match send_once(state, runtime, transport, &msg) {
            Ok(Answer::Ok) => return Role::Forwarded,
            // (the editor is closing: its lock goes in a moment; this start becomes the editor)
            Ok(Answer::Closing) => deadline = deadline.max(start + WAIT_CLOSING),
            Ok(Answer::Bad) => last = io::Error::other("refused"),
            Err(e) => last = e,
        }
        if Instant::now() >= deadline {
            log::warn!(
                "single instance: the running editor did not answer ({}); separate session",
                crate::sys::esc(&last)
            );
            return Role::Separate;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A primary that cannot be reached (nothing listens), but holds the lock and so the session.
fn no_listener(lock: File) -> Primary {
    let (tx, requests) = channel();
    let shared = Arc::new(Shared {
        tx,
        waker: Arc::new(Mutex::new(None)),
        closed: Mutex::new(false),
        stop: AtomicBool::new(false),
        conns: AtomicUsize::new(0),
    });
    Primary { _lock: lock, requests, shared, socket: None }
}

fn open_lock(p: &Path) -> io::Result<File> {
    let mut o = fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(p)
}

/// Where the socket is: in the runtime folder when that is usable, else in the state folder;
/// a path too long for a socket address becomes a short one under the temporary folder.
/// (Sender and listener work it out the same way.)
#[cfg(unix)]
fn socket_path(state: &Path, runtime: Option<&Path>) -> io::Result<PathBuf> {
    let in_runtime = runtime.filter(|r| r.is_absolute()).and_then(|r| {
        let d = r.join("axross-notepad");
        private_dir(&d).ok().map(|()| d.join(SOCKET_FILE))
    });
    let p = in_runtime.unwrap_or_else(|| state.join(SOCKET_FILE));
    if p.as_os_str().len() < SOCKET_PATH_MAX {
        return Ok(p);
    }
    // (FNV-1a of the state folder: stable across runs and builds)
    let mut h: u64 = 0xcbf29ce484222325;
    for b in state.as_os_str().as_encoded_bytes() {
        h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
    }
    let d = std::env::temp_dir().join(format!("axn-{}", crate::sys::effective_uid()));
    private_dir(&d)?;
    Ok(d.join(format!("{h:016x}.sock")))
}

type Listening = (Receiver<Request>, Arc<Shared>, Option<PathBuf>);

fn listen(state: &Path, runtime: Option<&Path>, transport: Transport) -> io::Result<Listening> {
    let (tx, rx) = channel();
    let shared = Arc::new(Shared {
        tx,
        waker: Arc::new(Mutex::new(None)),
        closed: Mutex::new(false),
        stop: AtomicBool::new(false),
        conns: AtomicUsize::new(0),
    });
    #[allow(unused_mut)]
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
            let s = shared.clone();
            std::thread::Builder::new().name("instance".into()).spawn(move || serve_socket(l, s))?;
        }
        #[cfg(not(unix))]
        Transport::Socket => {
            let _ = runtime;
            return Err(io::Error::other("no unix sockets here"));
        }
        Transport::Inbox => {
            let dir = state.join(INBOX);
            private_dir(&dir)?;
            sweep_inbox(&dir, STALE);
            let s = shared.clone();
            std::thread::Builder::new().name("instance".into()).spawn(move || serve_inbox(dir, s))?;
        }
    }
    Ok((rx, shared, socket))
}

/// One line (to the newline) from `c`, within [`CONN_DEADLINE`] in total and `MAX_MESSAGE` bytes.
#[cfg(unix)]
fn read_request(c: &mut std::os::unix::net::UnixStream) -> Option<Vec<u8>> {
    let end = Instant::now() + CONN_DEADLINE;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let left = end.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?;
        timeout_set(c.set_read_timeout(Some(left))).ok()?;
        let n = c.read(&mut chunk).ok()?;
        if n == 0 {
            return Some(buf);
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_MESSAGE {
            return None;
        }
        if memchr_nl(&buf) {
            return Some(buf);
        }
    }
}

/// Setting a socket timeout: macOS (and the other Apple systems) says EINVAL once the other end
/// has closed the connection, although what it sent is still there to be read. The read or write
/// that follows cannot block then (it returns the rest, the end, or the real error).
#[cfg_attr(not(unix), allow(dead_code))]
fn timeout_set(r: io::Result<()>) -> io::Result<()> {
    timeout_set_on(cfg!(target_vendor = "apple"), r)
}

#[cfg_attr(not(unix), allow(dead_code))]
fn timeout_set_on(apple: bool, r: io::Result<()>) -> io::Result<()> {
    match r {
        Err(e) if apple && e.kind() == io::ErrorKind::InvalidInput => Ok(()),
        r => r,
    }
}

#[cfg(unix)]
fn memchr_nl(b: &[u8]) -> bool {
    b.contains(&b'\n')
}

#[cfg(unix)]
fn serve_socket(l: std::os::unix::net::UnixListener, sh: Arc<Shared>) {
    for c in l.incoming() {
        if sh.stop.load(Ordering::Relaxed) {
            return;
        }
        let Ok(mut c) = c else { continue };
        // (one thread per connection, each with its own deadline: a client that drips bytes
        // cannot hold the others up; too many at once are dropped, their senders retry)
        if sh.conns.fetch_add(1, Ordering::SeqCst) >= MAX_CONNS {
            sh.conns.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let sh2 = sh.clone();
        let spawned = std::thread::Builder::new().name("instance-conn".into()).spawn(move || {
            let _ = c.set_write_timeout(Some(IO_TIMEOUT));
            let ans = match read_request(&mut c) {
                Some(b) => sh2.handle(&b),
                None => Answer::Bad,
            };
            let _ = c.write_all(ans.line());
            sh2.conns.fetch_sub(1, Ordering::SeqCst);
        });
        if spawned.is_err() {
            sh.conns.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

fn age(p: &Path) -> Option<Duration> {
    fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok())
}

/// Move a file this code cannot make sense of aside (`<name>.bad`): never deleted.
fn quarantine(p: &Path) {
    let mut to = p.with_extension("bad");
    let mut n = 1;
    while to.exists() {
        to = p.with_extension(format!("bad{n}"));
        n += 1;
    }
    let _ = fs::rename(p, to);
}

/// Write `<name>.ok` / `<name>.no` (the sender's answer), atomically.
fn ack(req: &Path, a: Answer) {
    let ext = match a {
        Answer::Ok => "ok",
        Answer::Closing => "no",
        Answer::Bad => "rej",
    };
    let tmp = req.with_extension("acktmp");
    if fs::write(&tmp, a.name()).is_ok() {
        let _ = fs::rename(&tmp, req.with_extension(ext));
    }
}

impl Answer {
    fn name(self) -> &'static str {
        match self {
            Answer::Ok => "ok",
            Answer::Bad => "bad",
            Answer::Closing => "closing",
        }
    }
}

/// Clean up what a crashed start left in the inbox. Only entries older than `max_age` are
/// touched: answers nobody picked up are deleted; requests, half-written files and anything else
/// are moved aside as `.bad` (never deleted, never delivered late).
pub fn sweep_inbox(dir: &Path, max_age: Duration) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if age(&p).is_none_or(|a| a < max_age) {
            continue;
        }
        match p.extension().and_then(|x| x.to_str()) {
            Some("ok" | "no" | "rej" | "acktmp") => {
                let _ = fs::remove_file(&p);
            }
            Some("req" | "tmp") => quarantine(&p),
            _ => {}
        }
    }
}

/// One pass over the inbox: deliver every complete request and answer it.
fn inbox_pass(dir: &Path, sh: &Shared) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "req") {
            continue;
        }
        let read = fs::File::open(&p).and_then(|f| {
            use std::io::Read as _;
            let mut v = vec![];
            f.take(MAX_MESSAGE as u64 + 1).read_to_end(&mut v).map(|_| v)
        });
        // (unreadable now, perhaps locked by a scanner: left alone, tried again; the sweep
        // moves it aside once it is old)
        let Ok(bytes) = read else { continue };
        let ans = if bytes.len() > MAX_MESSAGE { Answer::Bad } else { sh.handle(&bytes) };
        ack(&p, ans);
        match ans {
            Answer::Ok => {
                let _ = fs::remove_file(&p);
            }
            // (a refused request is kept for a look)
            Answer::Bad => quarantine(&p),
            Answer::Closing => {
                let _ = fs::remove_file(&p);
            }
        }
    }
}

fn serve_inbox(dir: PathBuf, sh: Arc<Shared>) {
    let mut last_sweep = Instant::now();
    while !sh.stop.load(Ordering::Relaxed) {
        inbox_pass(&dir, &sh);
        if last_sweep.elapsed() > STALE {
            sweep_inbox(&dir, STALE);
            last_sweep = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn send_once(state: &Path, runtime: Option<&Path>, transport: Transport, msg: &[u8]) -> io::Result<Answer> {
    match transport {
        #[cfg(unix)]
        Transport::Socket => {
            use std::io::BufRead;
            let mut c = std::os::unix::net::UnixStream::connect(socket_path(state, runtime)?)?;
            timeout_set(c.set_read_timeout(Some(IO_TIMEOUT)))?;
            timeout_set(c.set_write_timeout(Some(IO_TIMEOUT)))?;
            c.write_all(msg)?;
            let mut ans = String::new();
            io::BufReader::new(&c).read_line(&mut ans)?;
            Ok(match ans.trim() {
                "ok" => Answer::Ok,
                "closing" => Answer::Closing,
                _ => Answer::Bad,
            })
        }
        #[cfg(not(unix))]
        Transport::Socket => {
            let _ = (state, runtime, msg);
            Err(io::Error::other("no unix sockets here"))
        }
        Transport::Inbox => {
            let _ = runtime;
            let dir = state.join(INBOX);
            if !dir.is_dir() {
                return Err(io::Error::new(io::ErrorKind::NotFound, "no inbox"));
            }
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let name = format!("{}-{nanos}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
            let (tmp, fin) = (dir.join(format!("{name}.tmp")), dir.join(format!("{name}.req")));
            let answers = [
                (fin.with_extension("ok"), Answer::Ok),
                (fin.with_extension("no"), Answer::Closing),
                (fin.with_extension("rej"), Answer::Bad),
            ];
            // (written whole, then renamed: the listener never sees half a request)
            fs::write(&tmp, msg)?;
            fs::rename(&tmp, &fin)?;
            let end = Instant::now() + IO_TIMEOUT;
            while Instant::now() < end {
                for (f, a) in &answers {
                    if f.exists() {
                        let _ = fs::remove_file(f);
                        return Ok(*a);
                    }
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            // (nobody took it: withdraw it, unless it was picked up just now)
            if fs::remove_file(&fin).is_err() {
                std::thread::sleep(Duration::from_millis(200));
                for (f, a) in &answers {
                    if f.exists() {
                        let _ = fs::remove_file(f);
                        return Ok(*a);
                    }
                }
            }
            Err(io::Error::new(io::ErrorKind::TimedOut, "the running editor did not pick the request up"))
        }
    }
}

/// The session folder of a process that could not hand over to the running editor: it is the
/// process's own (named after its pid), so nothing it does can touch the shared one.
pub fn separate_state(state: &Path) -> PathBuf {
    separate_root(state).join(std::process::id().to_string())
}

/// The folder that holds all separate sessions of `state`.
pub fn separate_root(state: &Path) -> PathBuf {
    state.join("separate")
}

/// The name of the lock file a live separate session holds in its folder.
pub const SEPARATE_LOCK: &str = LOCK_FILE;

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("axn-i-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// An absolute path on every platform.
    fn abs(root: &Path, name: &str) -> PathBuf {
        root.join(name)
    }

    fn roundtrip(t: Transport, n: &str) {
        let root = tmp(n);
        let (state, run) = (root.join("state"), root.join("run"));
        let Role::Primary(p) = acquire(&state, Some(&run), &[], t) else { panic!("first start is the editor") };
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let w2 = woken.clone();
        p.set_waker(move || {
            w2.fetch_add(1, Ordering::SeqCst);
        });
        let files = vec![abs(&root, "a.txt"), abs(&root, "b b.txt")];
        assert!(matches!(acquire(&state, Some(&run), &files, t), Role::Forwarded));
        let got = p.requests.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(got.open, files);
        assert!(woken.load(Ordering::SeqCst) >= 1);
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
        let f = abs(&root, "y");
        assert!(matches!(acquire(&root, None, std::slice::from_ref(&f), t), Role::Forwarded));
        assert_eq!(p.requests.recv_timeout(Duration::from_secs(3)).unwrap().open, vec![f]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_holder_that_does_not_answer_means_a_separate_session() {
        let root = tmp("deaf");
        // the lock is held, but nothing listens
        let l = open_lock(&root.join(LOCK_FILE)).unwrap();
        l.try_lock().unwrap();
        let t0 = Instant::now();
        assert!(matches!(acquire(&root, None, &[abs(&root, "a")], Transport::native()), Role::Separate));
        assert!(t0.elapsed() < Duration::from_secs(10));
        let s = separate_state(&root);
        assert!(s.starts_with(&root) && s != root);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn relative_paths_in_a_request_are_refused() {
        let a = std::env::temp_dir().join("abs");
        assert!(parse(br#"{"open":["rel/x"]}"#).is_none());
        assert!(parse(b"nonsense").is_none());
        let r = Request { open: vec![a.clone()], skipped: 0, ..Default::default() };
        assert_eq!(parse(&r.encode()).unwrap().open, vec![a]);
    }

    #[test]
    fn too_many_and_too_long_paths_are_cut_and_counted() {
        let base = std::env::temp_dir();
        let mut open: Vec<PathBuf> = (0..MAX_PATHS + 50).map(|i| base.join(format!("f{i}"))).collect();
        open.push(base.join("x".repeat(MAX_PATH_LEN + 1)));
        let got = parse(&Request { open, skipped: 0, ..Default::default() }.encode()).unwrap();
        assert_eq!(got.open.len(), MAX_PATHS);
        assert_eq!(got.skipped, 51);
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_utf8_reaches_the_running_editor() {
        use std::os::unix::ffi::OsStringExt;
        let root = tmp("raw");
        let Role::Primary(p) = acquire(&root, None, &[], Transport::Socket) else { panic!() };
        let mut name = b"bad-".to_vec();
        name.extend_from_slice(&[0xff, 0xfe, b'.', b't']);
        let f = root.join(std::ffi::OsString::from_vec(name));
        assert!(f.to_str().is_none());
        assert!(matches!(acquire(&root, None, std::slice::from_ref(&f), Transport::Socket), Role::Forwarded));
        assert_eq!(p.requests.recv_timeout(Duration::from_secs(3)).unwrap().open, vec![f]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_closing_editor_refuses_and_the_next_start_becomes_the_editor() {
        for t in [Transport::native(), Transport::Inbox] {
            let root = tmp("closing");
            let Role::Primary(p) = acquire(&root, None, &[], t) else { panic!() };
            let f = abs(&root, "before");
            assert!(matches!(acquire(&root, None, std::slice::from_ref(&f), t), Role::Forwarded));
            p.close();
            // (what came before the close is still there)
            assert_eq!(p.drain().iter().flat_map(|r| r.open.clone()).collect::<Vec<_>>(), vec![f]);
            // a start now is refused, waits for the lock, and is the editor once the old one is gone
            let ender = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(700));
                drop(p);
            });
            let t0 = Instant::now();
            let r = acquire(&root, None, &[abs(&root, "after")], t);
            assert!(matches!(r, Role::Primary(_)), "became the editor instead of a separate session");
            assert!(t0.elapsed() < Duration::from_secs(10));
            ender.join().unwrap();
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn nothing_is_accepted_after_close() {
        let root = tmp("afterclose");
        let t = Transport::native();
        let Role::Primary(p) = acquire(&root, None, &[], t) else { panic!() };
        p.close();
        let msg = Request { open: vec![abs(&root, "late")], skipped: 0, ..Default::default() }.encode();
        // (answered "closing" and not queued)
        assert_eq!(send_once(&root, None, t, &msg).unwrap(), Answer::Closing);
        assert!(p.drain().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_state_path_too_long_for_a_socket_still_gives_an_editor_that_can_be_reached() {
        let mut root = tmp("long");
        for _ in 0..8 {
            root = root.join("a-rather-long-folder-name");
        }
        let Role::Primary(p) = acquire(&root, None, &[], Transport::Socket) else { panic!() };
        let f = abs(&root, "x");
        assert!(matches!(acquire(&root, None, std::slice::from_ref(&f), Transport::Socket), Role::Forwarded));
        assert_eq!(p.requests.recv_timeout(Duration::from_secs(3)).unwrap().open, vec![f]);
        drop(p);
        let _ = fs::remove_dir_all(tmp("long"));
    }

    #[cfg(unix)]
    #[test]
    fn a_socket_that_cannot_be_bound_keeps_the_session() {
        let root = tmp("nobind");
        // the socket's place is taken by a folder that cannot be removed like a file
        fs::create_dir_all(root.join(SOCKET_FILE).join("x")).unwrap();
        let Role::Primary(p) = acquire(&root, None, &[], Transport::Socket) else {
            panic!("the lock is ours: this is the editor, only the hand-over is missing")
        };
        assert!(p.drain().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_client_that_drips_does_not_block_others_and_is_cut_off() {
        use std::os::unix::net::UnixStream;
        let root = tmp("drip");
        let Role::Primary(p) = acquire(&root, None, &[], Transport::Socket) else { panic!() };
        let sock = socket_path(&root, None).unwrap();
        let slow = std::thread::spawn(move || {
            let mut c = UnixStream::connect(sock).unwrap();
            let t0 = Instant::now();
            // one byte every 300 ms, never a newline
            while t0.elapsed() < Duration::from_secs(5) {
                if c.write_all(b"x").is_err() {
                    return t0.elapsed();
                }
                std::thread::sleep(Duration::from_millis(300));
            }
            t0.elapsed()
        });
        std::thread::sleep(Duration::from_millis(400));
        let t0 = Instant::now();
        assert!(matches!(acquire(&root, None, &[abs(&root, "q")], Transport::Socket), Role::Forwarded));
        assert!(t0.elapsed() < Duration::from_secs(1), "the second start did not wait for the dripper");
        assert!(p.requests.recv_timeout(Duration::from_secs(1)).is_ok());
        let cut = slow.join().unwrap();
        assert!(cut < Duration::from_millis(4500), "the dripper was cut off ({cut:?})");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_runtime_folder_open_to_others_is_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let root = tmp("perm");
        let run = root.join("run");
        fs::create_dir_all(run.join("axross-notepad")).unwrap();
        fs::set_permissions(run.join("axross-notepad"), fs::Permissions::from_mode(0o777)).unwrap();
        let Role::Primary(_p) = acquire(&root.join("s"), Some(&run), &[], Transport::Socket) else { panic!() };
        let m = fs::metadata(run.join("axross-notepad")).unwrap().permissions().mode();
        assert_eq!(m & 0o077, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_inbox_never_deletes_what_it_cannot_read_and_moves_old_entries_aside() {
        let root = tmp("sweep");
        let dir = root.join("inbox");
        fs::create_dir_all(&dir).unwrap();
        // a request that cannot be read (a folder in its place) stays where it is
        let unreadable = dir.join("1-1-1.req");
        fs::create_dir(&unreadable).unwrap();
        let sh = no_listener_shared();
        inbox_pass(&dir, &sh);
        assert!(unreadable.exists(), "not deleted");
        assert!(!unreadable.with_extension("ok").exists() && !unreadable.with_extension("no").exists());
        // old answers go, old requests and temp files are quarantined, young ones stay
        let ans = dir.join("2-2-2.ok");
        let old_req = dir.join("3-3-3.req");
        let old_tmp = dir.join("4-4-4.tmp");
        fs::write(&ans, "ok").unwrap();
        fs::write(&old_req, "{}").unwrap();
        fs::write(&old_tmp, "{").unwrap();
        sweep_inbox(&dir, Duration::from_secs(3600));
        assert!(ans.exists() && old_req.exists() && old_tmp.exists(), "young entries stay");
        std::thread::sleep(Duration::from_millis(20));
        sweep_inbox(&dir, Duration::from_millis(10));
        assert!(!ans.exists());
        assert!(!old_req.exists() && dir.join("3-3-3.bad").exists());
        assert!(!old_tmp.exists() && dir.join("4-4-4.bad").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_new_editor_does_not_wipe_requests_that_arrived_before_it_listened() {
        let root = tmp("race");
        let dir = root.join("inbox");
        fs::create_dir_all(&dir).unwrap();
        let f = abs(&root, "early");
        fs::write(dir.join("9-9-9.req"), Request { open: vec![f.clone()], skipped: 0, ..Default::default() }.encode())
            .unwrap();
        let Role::Primary(p) = acquire(&root, None, &[], Transport::Inbox) else { panic!() };
        assert_eq!(p.requests.recv_timeout(Duration::from_secs(3)).unwrap().open, vec![f]);
        let _ = fs::remove_dir_all(&root);
    }

    fn no_listener_shared() -> Shared {
        let (tx, _rx) = channel();
        Shared {
            tx,
            waker: Arc::new(Mutex::new(None)),
            closed: Mutex::new(false),
            stop: AtomicBool::new(false),
            conns: AtomicUsize::new(0),
        }
    }

    #[test]
    fn positions_travel_with_their_files_and_an_earlier_build_reads_past_them() {
        // (the shape an earlier build reads)
        #[derive(Deserialize)]
        struct Earlier {
            open: Vec<WirePath>,
        }
        let root = std::env::temp_dir();
        let open = vec![root.join("a"), root.join("x".repeat(MAX_PATH_LEN + 1)), root.join("b")];
        let r = Request { open: open.clone(), at: vec![(2, 7, 3), (9, 1, 1), (0, 0, 1)], skipped: 0 };
        let bytes = r.encode();
        assert_eq!(serde_json::from_slice::<Earlier>(&bytes).unwrap().open.len(), 3);
        let got = parse(&bytes).unwrap();
        // (the long path is left out: the position follows its file; unusable ones are dropped)
        assert_eq!((got.open, got.at), (vec![open[0].clone(), open[2].clone()], vec![(1, 7, 3)]));
        let plain = Request { open, at: vec![], skipped: 0 }.encode();
        assert!(!String::from_utf8(plain).unwrap().contains("\"at\""));
    }

    #[test]
    fn only_apples_einval_from_setting_a_timeout_is_passed_over() {
        let fail = |k: io::ErrorKind| Err::<(), _>(io::Error::from(k));
        assert!(timeout_set_on(true, fail(io::ErrorKind::InvalidInput)).is_ok());
        assert!(timeout_set_on(false, fail(io::ErrorKind::InvalidInput)).is_err());
        assert!(timeout_set_on(true, fail(io::ErrorKind::BrokenPipe)).is_err());
        assert!(timeout_set_on(false, Ok(())).is_ok());
    }
}
