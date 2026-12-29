//! The highlight helper process.
//!
//! The 50 tree-sitter grammars are C scanners: memory-unsafe code that parses whatever file the
//! user opens, and one of them (YAML, 540 bytes) is known to segfault. A crash cannot be caught
//! in-process, so no grammar ever runs in the editor: the text goes to a helper process (the
//! same executable with `--highlight-helper`, or the `axn-highlight-helper` binary) over a pipe,
//! and only spans and fold ranges come back. If the helper crashes, hangs, or runs out of memory
//! it is killed and restarted, the document that was being parsed falls back to plain text with
//! a notice, and every other document and the unsaved text of the editor are untouched.
//!
//! Wire format: frames of `u32 length, u8 tag, payload`, little endian. The proxy sends one
//! request at a time (so a watchdog knows what the helper is busy with) and cancels the running
//! one when a newer text of the same document is waiting.

use std::collections::{HashMap, VecDeque};
use std::io::{BufReader, BufWriter, Read, Write};
use std::ops::{ControlFlow, Range};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use ropey::Rope;
use tree_sitter::{InputEdit, ParseOptions, Parser, Point, QueryCursor, StreamingIterator, Tree};

use crate::fold::Fold;
use crate::highlight::Span;
use crate::lang::{Class, Lang, data};

/// A parse that takes longer than this is abandoned and the text is shown plain.
pub const PARSE_DEADLINE: Duration = Duration::from_secs(4);
/// The proxy kills a helper that has not answered a request in this long (a scanner stuck in a loop).
const WATCHDOG: Duration = Duration::from_secs(12);
/// Estimated bytes of tree per byte of text: the helper keeps the sum under `HELPER_BUDGET`.
const TREE_COST: usize = 24;
const HELPER_BUDGET: usize = 768 << 20;
/// Address-space limit of the helper (an allocation beyond it fails the helper, not the editor).
const HELPER_AS_LIMIT: u64 = 3 << 30;
/// Folds from the tree are only computed for texts up to this size.
const FOLD_MAX_BYTES: usize = 8 << 20;
const MAX_SPANS_PER_RANGE: usize = 200_000;
const MAX_FRAME: usize = 1 << 30;

// ------------------------------------------------------------------------ wire

#[derive(Default)]
struct Enc(Vec<u8>);

impl Enc {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn usize(&mut self, v: usize) {
        self.u64(v as u64);
    }
}

struct Dec<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Dec<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.p.checked_add(n)?;
        let s = self.b.get(self.p..end)?;
        self.p = end;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap()))
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|s| u64::from_le_bytes(s.try_into().unwrap()))
    }
    fn usize(&mut self) -> Option<usize> {
        self.u64().map(|v| v as usize)
    }
    fn rest(&mut self) -> &'a [u8] {
        let s = &self.b[self.p..];
        self.p = self.b.len();
        s
    }
}

fn write_frame(w: &mut impl Write, tag: u8, parts: &[&[u8]]) -> std::io::Result<()> {
    let len: usize = 1 + parts.iter().map(|p| p.len()).sum::<usize>();
    w.write_all(&(len as u32).to_le_bytes())?;
    w.write_all(&[tag])?;
    for p in parts {
        w.write_all(p)?;
    }
    w.flush()
}

fn read_frame(r: &mut impl Read, max: usize) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > max {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "bad frame length"));
    }
    let mut tag = [0u8; 1];
    r.read_exact(&mut tag)?;
    // (grown as the data arrives: a lying length must not allocate before the bytes do)
    let mut body = Vec::with_capacity((len - 1).min(1 << 20));
    r.take((len - 1) as u64).read_to_end(&mut body)?;
    if body.len() != len - 1 {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    Ok(Some((tag[0], body)))
}

const REQ_JOB: u8 = 1;
const REQ_QUERY: u8 = 2;
const REQ_FORGET: u8 = 3;
const REQ_CANCEL: u8 = 4;
/// First frame of a session: says which build the editor is (see [`fingerprint`]).
const REQ_HELLO: u8 = 9;
/// Exit status of a helper that finds the editor is another build.
const EXIT_VERSION: i32 = 3;

/// Identifies the wire format: the version and the order of the languages (their number travels as an index).
fn fingerprint() -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for l in Lang::ALL {
        for b in l.name().bytes().chain([0]) {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
    }
    format!("{}:{h:016x}", env!("CARGO_PKG_VERSION"))
}
const RESP_PARSED: u8 = 1;
const RESP_SPANS: u8 = 2;

/// Outcome of a parse as the helper reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Ok = 0,
    /// Replaced by a newer text (or the document was closed): not a failure.
    Superseded = 1,
    /// Over the deadline.
    TimedOut = 2,
    /// The grammar could not be loaded or gave no tree.
    Failed = 3,
}

fn enc_edit(e: &mut Enc, i: &InputEdit) {
    e.usize(i.start_byte);
    e.usize(i.old_end_byte);
    e.usize(i.new_end_byte);
    for p in [i.start_position, i.old_end_position, i.new_end_position] {
        e.usize(p.row);
        e.usize(p.column);
    }
}

fn dec_edit(d: &mut Dec) -> Option<InputEdit> {
    let (start_byte, old_end_byte, new_end_byte) = (d.usize()?, d.usize()?, d.usize()?);
    let mut p = || Some(Point { row: d.usize()?, column: d.usize()? });
    let (start_position, old_end_position, new_end_position) = (p()?, p()?, p()?);
    Some(InputEdit { start_byte, old_end_byte, new_end_byte, start_position, old_end_position, new_end_position })
}

fn enc_spans(e: &mut Enc, spans: &[Span]) {
    e.u32(spans.len() as u32);
    for s in spans {
        e.usize(s.start);
        e.usize(s.end);
        e.u8(s.class as u8);
    }
}

fn dec_spans(d: &mut Dec) -> Option<Vec<Span>> {
    let n = d.u32()? as usize;
    if n > MAX_SPANS_PER_RANGE + 1 {
        return None;
    }
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        let (start, end) = (d.usize()?, d.usize()?);
        let class = Class::from_u8(d.u8()?)?;
        if start > end {
            return None;
        }
        v.push(Span { start, end, class });
    }
    Some(v)
}

// ------------------------------------------------------------------------ messages to a document

/// What the helper (or its absence) tells one document.
pub enum Msg {
    /// A parse finished: the spans of the requested ranges and the folds.
    Parsed { seq: u64, blocks: Vec<(Range<usize>, Vec<Span>)>, folds: Option<Vec<Fold>> },
    /// An answer to a span query.
    Spans { seq: u64, range: Range<usize>, spans: Vec<Span> },
    /// Highlighting of this document is switched off, with the reason (shown to the user).
    Failed(String),
}

type Wake = Arc<dyn Fn() + Send + Sync>;

struct Sink {
    tx: Sender<Msg>,
    wake: Wake,
}

pub struct JobOut {
    pub id: u64,
    pub seq: u64,
    pub lang: Lang,
    pub rope: Rope,
    pub edits: Vec<InputEdit>,
    pub reset: bool,
    pub views: Vec<Range<usize>>,
    pub tab: usize,
    pub deadline: Duration,
}

struct QueryOut {
    id: u64,
    qid: u64,
    range: Range<usize>,
    /// Where the answer goes: the document's channel, or a one-shot for a blocking asker.
    reply: Option<Sender<Vec<Span>>>,
}

struct InFlight {
    id: u64,
    seq: u64,
    qid: Option<u64>,
    started: Instant,
    cancel_sent: bool,
    deadline: Duration,
}

struct Conn {
    child: Arc<Mutex<Child>>,
    stdin: BufWriter<ChildStdin>,
    epoch: u64,
}

#[derive(Default)]
struct PState {
    sinks: HashMap<u64, Sink>,
    jobs: HashMap<u64, JobOut>,
    queries: VecDeque<QueryOut>,
    forget: Vec<u64>,
    inflight: Option<InFlight>,
    replies: HashMap<u64, Sender<Vec<Span>>>,
    /// The generation of the live helper (0: none), and its child for the watchdog.
    epoch: u64,
    child: Option<Arc<Mutex<Child>>>,
    killed_by_watchdog: bool,
    spawn_error: Option<String>,
}

struct Proxy {
    st: Mutex<PState>,
    cv: Condvar,
}

fn lock(p: &Proxy) -> MutexGuard<'_, PState> {
    p.st.lock().unwrap_or_else(|e| e.into_inner())
}

static PROXY: OnceLock<Arc<Proxy>> = OnceLock::new();
static HELPER: Mutex<Option<(PathBuf, Vec<String>)>> = Mutex::new(None);
static NEXT_QID: AtomicU64 = AtomicU64::new(1);

/// Say which executable runs the helper (the editor sets its own, tests use the sibling binary).
pub fn configure_helper(exe: PathBuf, args: Vec<String>) {
    *HELPER.lock().unwrap_or_else(|e| e.into_inner()) = Some((exe, args));
}

/// Linux names the path of a binary that was replaced (or deleted) while it runs `... (deleted)`.
/// The new file is another build: the old one is still reachable as `/proc/self/exe`.
fn replaced_binary(exe: &std::path::Path) -> Option<(PathBuf, Vec<String>)> {
    exe.to_string_lossy()
        .ends_with(" (deleted)")
        .then(|| (PathBuf::from("/proc/self/exe"), vec!["--highlight-helper".to_string()]))
}

fn helper_command() -> Option<(PathBuf, Vec<String>)> {
    if let Some(c) = HELPER.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Some(c);
    }
    if let Some(p) = std::env::var_os("AXN_HIGHLIGHT_HELPER") {
        return Some((PathBuf::from(p), vec![]));
    }
    let exe = std::env::current_exe().ok()?;
    if let Some(c) = replaced_binary(&exe) {
        log::info!("the program was replaced while running: the helper is started from the old copy");
        return Some(c);
    }
    let name = if cfg!(windows) { "axn-highlight-helper.exe" } else { "axn-highlight-helper" };
    // (development builds only: a test binary lives a few folders below target/<profile>/ and cannot be
    // its own helper. A release is its own helper: a separate program lying beside it - left by a
    // package or an earlier version - would be another build and be refused, without highlighting)
    let depth = if cfg!(debug_assertions) { 6 } else { 0 };
    for dir in exe.ancestors().skip(1).take(depth) {
        let c = dir.join(name);
        if c.is_file() {
            return Some((c, vec![]));
        }
    }
    // the editor itself runs as its helper
    Some((exe, vec!["--highlight-helper".into()]))
}

fn proxy() -> &'static Arc<Proxy> {
    PROXY.get_or_init(|| {
        let p = Arc::new(Proxy { st: Mutex::new(PState::default()), cv: Condvar::new() });
        let a = p.clone();
        std::thread::Builder::new().name("axn-hl-proxy".into()).spawn(move || proxy_loop(a)).expect("proxy thread");
        let b = p.clone();
        std::thread::Builder::new().name("axn-hl-watchdog".into()).spawn(move || watchdog(b)).expect("watchdog thread");
        p
    })
}

/// A document registers its channel; it is forgotten (and its tree dropped in the helper) on `unregister`.
pub fn register(id: u64, tx: Sender<Msg>, wake: Wake) {
    lock(proxy()).sinks.insert(id, Sink { tx, wake });
}

pub fn unregister(id: u64) {
    let p = proxy();
    let mut g = lock(p);
    g.sinks.remove(&id);
    g.jobs.remove(&id);
    g.queries.retain(|q| q.id != id);
    g.forget.push(id);
    p.cv.notify_all();
}

/// Drop the helper's tree of a document that stays open (no language any more).
pub fn forget(id: u64) {
    let p = proxy();
    let mut g = lock(p);
    g.jobs.remove(&id);
    g.queries.retain(|q| q.id != id);
    g.forget.push(id);
    p.cv.notify_all();
}

pub fn submit(job: JobOut) {
    let p = proxy();
    let mut g = lock(p);
    if !g.sinks.contains_key(&job.id) {
        return;
    }
    match g.jobs.remove(&job.id) {
        // not yet sent: this one replaces it and carries its edits too
        Some(mut old) => {
            let mut e = std::mem::take(&mut old.edits);
            e.extend(job.edits.iter().copied());
            let reset = job.reset || old.reset;
            g.jobs.insert(job.id, JobOut { edits: e, reset, ..job });
        }
        None => {
            g.jobs.insert(job.id, job);
        }
    }
    p.cv.notify_all();
}

/// Ask for the spans of a range of the document's current tree; the answer arrives as `Msg::Spans`.
pub fn query(id: u64, range: Range<usize>) {
    let p = proxy();
    let mut g = lock(p);
    g.queries.retain(|q| !(q.id == id && q.reply.is_none()));
    g.queries.push_back(QueryOut { id, qid: NEXT_QID.fetch_add(1, Ordering::Relaxed), range, reply: None });
    p.cv.notify_all();
}

/// Ask and wait (for a worker thread, such as the minimap's); `None` on failure or timeout.
pub fn query_blocking(id: u64, range: Range<usize>, timeout: Duration, cancel: &AtomicBool) -> Option<Vec<Span>> {
    let (tx, rx) = channel();
    let p = proxy();
    let qid = NEXT_QID.fetch_add(1, Ordering::Relaxed);
    {
        let mut g = lock(p);
        g.queries.push_back(QueryOut { id, qid, range, reply: Some(tx) });
        p.cv.notify_all();
    }
    let t0 = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(v) => return Some(v),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(_) => {
                if cancel.load(Ordering::Relaxed) || t0.elapsed() > timeout {
                    // (the answer, if it still comes, finds no taker)
                    lock(p).queries.retain(|q| q.qid != qid);
                    lock(p).replies.remove(&qid);
                    return None;
                }
            }
        }
    }
}

fn deliver(g: &PState, id: u64, msg: Msg) {
    if let Some(s) = g.sinks.get(&id) {
        let _ = s.tx.send(msg);
        (s.wake)();
    }
}

fn fail_inflight(p: &Proxy, epoch: u64, why: &str) {
    let mut g = lock(p);
    if g.epoch != epoch {
        return;
    }
    g.epoch = 0;
    g.child = None;
    if let Some(f) = g.inflight.take() {
        let by_watchdog = std::mem::take(&mut g.killed_by_watchdog);
        let reason = if by_watchdog {
            "this file took the highlighter too long".to_string()
        } else {
            format!("the highlighter helper stopped ({why})")
        };
        log::warn!("highlighting: {}", crate::sys::esc(&reason));
        if let Some(q) = f.qid {
            g.replies.remove(&q);
        }
        deliver(&g, f.id, Msg::Failed(reason));
    }
    g.killed_by_watchdog = false;
    p.cv.notify_all();
}

fn watchdog(p: Arc<Proxy>) {
    loop {
        std::thread::sleep(Duration::from_millis(250));
        let kill = {
            let mut g = lock(&p);
            match (&g.inflight, &g.child) {
                (Some(f), Some(c)) if f.started.elapsed() > f.deadline + WATCHDOG => {
                    let c = c.clone();
                    g.killed_by_watchdog = true;
                    Some(c)
                }
                _ => None,
            }
        };
        if let Some(c) = kill {
            if let Ok(mut c) = c.lock() {
                let _ = c.kill();
            }
        }
    }
}

fn spawn_helper(p: &Arc<Proxy>) -> Result<Conn, String> {
    let (exe, args) = helper_command().ok_or("no helper program")?;
    let mut cmd = Command::new(&exe);
    cmd.args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // (no console window for the helper)
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| {
        log::error!("highlighting: cannot start {}: {}", crate::sys::esc(exe.display()), crate::sys::esc(&e));
        format!("cannot start {}: {e}", exe.display())
    })?;
    let mut stdin = child.stdin.take().ok_or("no pipe")?;
    let _ = write_frame(&mut stdin, REQ_HELLO, &[fingerprint().as_bytes()]);
    let stdout = child.stdout.take().ok_or("no pipe")?;
    let child = Arc::new(Mutex::new(child));
    let epoch = {
        let mut g = lock(p);
        static EPOCH: AtomicU64 = AtomicU64::new(1);
        let epoch = EPOCH.fetch_add(1, Ordering::Relaxed);
        g.epoch = epoch;
        g.killed_by_watchdog = false;
        g.child = Some(child.clone());
        epoch
    };
    let (pp, cc) = (p.clone(), child.clone());
    std::thread::Builder::new()
        .name("axn-hl-reader".into())
        .spawn(move || {
            let why = reader_loop(&pp, epoch, BufReader::new(stdout));
            // reap the child and say how it ended
            let status = cc.lock().ok().and_then(|mut c| {
                let _ = c.kill();
                c.wait().ok()
            });
            let how = match status {
                #[cfg(unix)]
                Some(s) => {
                    use std::os::unix::process::ExitStatusExt;
                    match s.signal() {
                        Some(sig) => format!("signal {sig}"),
                        None if s.code() == Some(EXIT_VERSION) => {
                            "it is another version of the program: restart axross-notepad".to_string()
                        }
                        None if s.code() == Some(137) => "it used too much memory".to_string(),
                        None => format!("{s}"),
                    }
                }
                #[cfg(not(unix))]
                Some(s) => format!("{s}"),
                None => why,
            };
            fail_inflight(&pp, epoch, &how);
        })
        .map_err(|e| e.to_string())?;
    Ok(Conn { child, stdin: BufWriter::with_capacity(1 << 16, stdin), epoch })
}

fn reader_loop(p: &Arc<Proxy>, epoch: u64, mut r: BufReader<std::process::ChildStdout>) -> String {
    loop {
        let (tag, body) = match read_frame(&mut r, 512 << 20) {
            Ok(Some(f)) => f,
            Ok(None) => return "it exited".into(),
            Err(e) => return format!("bad answer: {e}"),
        };
        let mut d = Dec { b: &body, p: 0 };
        let ok = (|| -> Option<()> {
            match tag {
                RESP_PARSED => {
                    let (id, seq, status) = (d.u64()?, d.u64()?, d.u8()?);
                    let mut blocks = vec![];
                    let mut folds = None;
                    if status == Status::Ok as u8 {
                        let nb = d.u32()? as usize;
                        if nb > 64 {
                            return None;
                        }
                        for _ in 0..nb {
                            let (a, b) = (d.usize()?, d.usize()?);
                            blocks.push((a..b, dec_spans(&mut d)?));
                        }
                        if d.u8()? == 1 {
                            let n = d.u32()? as usize;
                            if n > 1_000_000 {
                                return None;
                            }
                            let mut v = Vec::with_capacity(n);
                            for _ in 0..n {
                                v.push(Fold { start: d.usize()?, hide_to: d.usize()? });
                            }
                            folds = Some(v);
                        }
                    }
                    let mut g = lock(p);
                    if g.epoch != epoch {
                        return Some(());
                    }
                    if g.inflight.as_ref().is_some_and(|f| f.id == id && f.seq == seq && f.qid.is_none()) {
                        g.inflight = None;
                    }
                    match status {
                        s if s == Status::Ok as u8 => deliver(&g, id, Msg::Parsed { seq, blocks, folds }),
                        s if s == Status::TimedOut as u8 => deliver(
                            &g,
                            id,
                            Msg::Failed("this file takes too long to highlight; shown as plain text".into()),
                        ),
                        s if s == Status::Failed as u8 => {
                            deliver(&g, id, Msg::Failed("the syntax highlighter cannot read this file".into()))
                        }
                        _ => {}
                    }
                    p.cv.notify_all();
                    Some(())
                }
                RESP_SPANS => {
                    let (id, qid, seq) = (d.u64()?, d.u64()?, d.u64()?);
                    let (a, b) = (d.usize()?, d.usize()?);
                    let spans = dec_spans(&mut d)?;
                    let mut g = lock(p);
                    if g.epoch != epoch {
                        return Some(());
                    }
                    if g.inflight.as_ref().is_some_and(|f| f.qid == Some(qid)) {
                        g.inflight = None;
                    }
                    if let Some(tx) = g.replies.remove(&qid) {
                        let _ = tx.send(spans);
                    } else {
                        deliver(&g, id, Msg::Spans { seq, range: a..b, spans });
                    }
                    p.cv.notify_all();
                    Some(())
                }
                _ => None,
            }
        })();
        if ok.is_none() {
            return "it sent something unreadable".into();
        }
    }
}

fn proxy_loop(p: Arc<Proxy>) {
    let mut conn: Option<Conn> = None;
    loop {
        enum Act {
            Forget(Vec<u64>),
            Cancel(u64, u64),
            Job(Box<JobOut>),
            Query(QueryOut),
        }
        let act = {
            let mut g = lock(&p);
            loop {
                if g.epoch == 0 {
                    conn = None; // the helper died: a new one starts with the next request
                }
                if !g.forget.is_empty() && conn.is_some() {
                    break Act::Forget(std::mem::take(&mut g.forget));
                } else if conn.is_none() {
                    g.forget.clear(); // a fresh helper knows no documents
                }
                if let Some(f) = &g.inflight {
                    if !f.cancel_sent {
                        let newer = g.jobs.get(&f.id).map(|j| j.seq);
                        if let (Some(seq), None) = (newer, f.qid) {
                            let (id, _) = (f.id, seq);
                            if let Some(f) = g.inflight.as_mut() {
                                f.cancel_sent = true;
                            }
                            break Act::Cancel(id, seq);
                        }
                    }
                    g = p.cv.wait_timeout(g, Duration::from_millis(200)).unwrap_or_else(|e| e.into_inner()).0;
                    continue;
                }
                if let Some(q) = g.queries.pop_front() {
                    break Act::Query(q);
                }
                if let Some(&id) = g.jobs.keys().next() {
                    let j = g.jobs.remove(&id).unwrap();
                    break Act::Job(Box::new(j));
                }
                g = p.cv.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        };
        // make sure a helper runs
        if conn.is_none() {
            if matches!(act, Act::Forget(_) | Act::Cancel(..)) {
                continue;
            }
            match spawn_helper(&p) {
                Ok(c) => conn = Some(c),
                Err(e) => {
                    let mut g = lock(&p);
                    g.spawn_error = Some(e.clone());
                    let why = format!("syntax highlighting is not available ({e})");
                    match act {
                        Act::Job(j) => deliver(&g, j.id, Msg::Failed(why)),
                        Act::Query(q) if q.reply.is_none() => deliver(&g, q.id, Msg::Failed(why)),
                        _ => {}
                    }
                    // (do not start a new process for every keystroke)
                    drop(g);
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
            }
        }
        let c = conn.as_mut().unwrap();
        let epoch = c.epoch;
        let res = match act {
            Act::Forget(ids) => {
                let mut e = Enc::default();
                e.u32(ids.len() as u32);
                for i in ids {
                    e.u64(i);
                }
                write_frame(&mut c.stdin, REQ_FORGET, &[&e.0])
            }
            Act::Cancel(id, seq) => {
                let mut e = Enc::default();
                e.u64(id);
                e.u64(seq);
                write_frame(&mut c.stdin, REQ_CANCEL, &[&e.0])
            }
            Act::Query(q) => {
                {
                    let mut g = lock(&p);
                    if let Some(tx) = q.reply {
                        g.replies.insert(q.qid, tx);
                    }
                    g.inflight = Some(InFlight {
                        id: q.id,
                        seq: 0,
                        qid: Some(q.qid),
                        started: Instant::now(),
                        cancel_sent: false,
                        deadline: Duration::ZERO,
                    });
                }
                let mut e = Enc::default();
                e.u64(q.id);
                e.u64(q.qid);
                e.usize(q.range.start);
                e.usize(q.range.end);
                write_frame(&mut c.stdin, REQ_QUERY, &[&e.0])
            }
            Act::Job(j) => {
                {
                    let mut g = lock(&p);
                    g.inflight = Some(InFlight {
                        id: j.id,
                        seq: j.seq,
                        qid: None,
                        started: Instant::now(),
                        cancel_sent: false,
                        deadline: j.deadline,
                    });
                }
                send_job(&mut c.stdin, &j)
            }
        };
        if let Err(e) = res {
            // the helper is gone (the reader thread reports it); make sure it is
            if let Ok(mut ch) = c.child.lock() {
                let _ = ch.kill();
            }
            let _ = e;
            let g = epoch;
            conn = None;
            // (fail_inflight runs from the reader thread on EOF; this covers a pipe that broke first)
            std::thread::sleep(Duration::from_millis(20));
            fail_inflight(&p, g, "its pipe broke");
        }
    }
}

fn send_job(w: &mut BufWriter<ChildStdin>, j: &JobOut) -> std::io::Result<()> {
    let mut e = Enc::default();
    e.u64(j.id);
    e.u64(j.seq);
    e.u8(Lang::ALL.iter().position(|l| *l == j.lang).unwrap_or(0) as u8);
    e.u8(u8::from(j.reset));
    e.u32(j.tab as u32);
    e.u32(j.deadline.as_millis().min(u32::MAX as u128) as u32);
    e.u32(j.views.len() as u32);
    for v in &j.views {
        e.usize(v.start);
        e.usize(v.end);
    }
    e.u32(j.edits.len() as u32);
    for i in &j.edits {
        enc_edit(&mut e, i);
    }
    let text_len = j.rope.len_bytes();
    e.usize(text_len);
    let total = 1 + e.0.len() + text_len;
    w.write_all(&(total as u32).to_le_bytes())?;
    w.write_all(&[REQ_JOB])?;
    w.write_all(&e.0)?;
    for chunk in j.rope.chunks() {
        w.write_all(chunk.as_bytes())?;
    }
    w.flush()
}

// ------------------------------------------------------------------------ the helper process

struct HDoc {
    parser: Parser,
    lang: Lang,
    tree: Option<Tree>,
    text: Vec<u8>,
    seq: u64,
    used: u64,
    /// Does `text` belong to `tree`? (Not after a parse that was abandoned half way.)
    valid: bool,
}

impl HDoc {
    fn cost(&self) -> usize {
        self.text.len().saturating_mul(TREE_COST + 1)
    }
}

struct HJob {
    id: u64,
    seq: u64,
    lang: Lang,
    reset: bool,
    tab: usize,
    deadline: Duration,
    views: Vec<Range<usize>>,
    edits: Vec<InputEdit>,
    text: Vec<u8>,
}

#[derive(Default)]
struct HState {
    jobs: HashMap<u64, HJob>,
    queries: VecDeque<(u64, u64, Range<usize>)>,
    forget: Vec<u64>,
    cancel: HashMap<u64, Arc<AtomicU64>>,
    eof: bool,
}

struct HShared {
    m: Mutex<HState>,
    cv: Condvar,
}

fn hlock(s: &HShared) -> MutexGuard<'_, HState> {
    s.m.lock().unwrap_or_else(|e| e.into_inner())
}

fn read_requests(s: Arc<HShared>) {
    let stdin = std::io::stdin();
    let mut r = BufReader::with_capacity(1 << 16, stdin.lock());
    while let Ok(Some((tag, body))) = read_frame(&mut r, MAX_FRAME) {
        if tag == REQ_HELLO {
            if body != fingerprint().as_bytes() {
                // (an update replaced the program under a running editor: the editor says so)
                std::process::exit(EXIT_VERSION);
            }
            continue;
        }
        let mut d = Dec { b: &body, p: 0 };
        let ok = (|| -> Option<()> {
            match tag {
                REQ_JOB => {
                    let (id, seq) = (d.u64()?, d.u64()?);
                    let lang = *Lang::ALL.get(d.u8()? as usize)?;
                    let reset = d.u8()? == 1;
                    let tab = d.u32()? as usize;
                    let deadline = Duration::from_millis(d.u32()? as u64);
                    let nv = d.u32()? as usize;
                    if nv > 64 {
                        return None;
                    }
                    let mut views = vec![];
                    for _ in 0..nv {
                        views.push(d.usize()?..d.usize()?);
                    }
                    let ne = d.u32()? as usize;
                    if ne > 4_000_000 {
                        return None;
                    }
                    let mut edits = Vec::with_capacity(ne.min(1 << 16));
                    for _ in 0..ne {
                        edits.push(dec_edit(&mut d)?);
                    }
                    let n = d.usize()?;
                    let text = d.rest();
                    if text.len() != n {
                        return None;
                    }
                    let mut g = hlock(&s);
                    g.cancel.entry(id).or_default().store(seq, Ordering::Relaxed);
                    // a newer text replaces one not started yet, and keeps its edits
                    let (mut edits, mut reset) = (edits, reset);
                    if let Some(old) = g.jobs.remove(&id) {
                        let mut e = old.edits;
                        e.extend(edits);
                        edits = e;
                        reset |= old.reset;
                    }
                    g.jobs.insert(id, HJob { id, seq, lang, reset, tab, deadline, views, edits, text: text.to_vec() });
                    s.cv.notify_all();
                }
                REQ_QUERY => {
                    let (id, qid) = (d.u64()?, d.u64()?);
                    let r = d.usize()?..d.usize()?;
                    let mut g = hlock(&s);
                    g.queries.push_back((id, qid, r));
                    s.cv.notify_all();
                }
                REQ_FORGET => {
                    let n = d.u32()? as usize;
                    let mut g = hlock(&s);
                    for _ in 0..n {
                        let id = d.u64()?;
                        g.jobs.remove(&id);
                        if let Some(c) = g.cancel.get(&id) {
                            c.store(u64::MAX, Ordering::Relaxed);
                        }
                        g.forget.push(id);
                    }
                    s.cv.notify_all();
                }
                REQ_CANCEL => {
                    let (id, seq) = (d.u64()?, d.u64()?);
                    let g = hlock(&s);
                    if let Some(c) = g.cancel.get(&id) {
                        c.store(seq, Ordering::Relaxed);
                    }
                }
                _ => return None,
            }
            Some(())
        })();
        if ok.is_none() {
            break;
        }
    }
    hlock(&s).eof = true;
    s.cv.notify_all();
    // the editor is gone (or sent rubbish): end now, even in the middle of a parse
    std::process::exit(0);
}

struct SliceText<'a>(&'a [u8]);

impl<'a> tree_sitter::TextProvider<&'a [u8]> for SliceText<'a> {
    type I = std::iter::Once<&'a [u8]>;
    fn text(&mut self, node: tree_sitter::Node) -> Self::I {
        let r = node.byte_range();
        let end = r.end.min(self.0.len());
        std::iter::once(&self.0[r.start.min(end)..end])
    }
}

/// Spans of `bytes` (a byte range of `text`), in document order, at most `MAX_SPANS_PER_RANGE`.
pub fn spans_in_text(lang: Lang, tree: &Tree, text: &[u8], bytes: Range<usize>) -> Vec<Span> {
    let d = data(lang);
    let Some(q) = d.query.as_ref() else { return vec![] };
    let mut cur = QueryCursor::new();
    let end = bytes.end.min(text.len());
    cur.set_byte_range(bytes.start.min(end)..end);
    let mut out = vec![];
    let mut caps = cur.captures(q, tree.root_node(), SliceText(text));
    while let Some((m, i)) = caps.next() {
        let c = m.captures()[*i];
        if let Some(Some(class)) = d.classes.get(c.index as usize) {
            let r = c.node.byte_range();
            out.push(Span { start: r.start, end: r.end.min(text.len()), class: *class });
            if out.len() >= MAX_SPANS_PER_RANGE {
                break;
            }
        }
    }
    out
}

fn respond(out: &Mutex<std::io::Stdout>, tag: u8, e: &Enc) -> bool {
    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
    write_frame(&mut *o, tag, &[&e.0]).is_ok()
}

/// The helper's whole life: read requests from stdin, answer on stdout, exit at end of input.
pub fn helper_main() -> ! {
    crate::sys::limit_this_process(HELPER_AS_LIMIT);
    crate::sys::die_with_parent();
    let shared = Arc::new(HShared { m: Mutex::new(HState::default()), cv: Condvar::new() });
    let s2 = shared.clone();
    std::thread::Builder::new().name("hl-reader".into()).spawn(move || read_requests(s2)).expect("reader");
    let out = Mutex::new(std::io::stdout());
    let mut docs: HashMap<u64, HDoc> = HashMap::new();
    let mut clock = 0u64;
    loop {
        enum Work {
            Job(HJob),
            Query(u64, u64, Range<usize>),
        }
        let (work, cancel) = {
            let mut g = hlock(&shared);
            loop {
                for id in std::mem::take(&mut g.forget) {
                    docs.remove(&id);
                    g.cancel.remove(&id);
                }
                if g.eof {
                    std::process::exit(0);
                }
                if let Some((id, qid, r)) = g.queries.pop_front() {
                    break (Work::Query(id, qid, r), None);
                }
                if let Some(&id) = g.jobs.keys().next() {
                    let j = g.jobs.remove(&id).unwrap();
                    let c = g.cancel.entry(id).or_default().clone();
                    break (Work::Job(j), Some(c));
                }
                g = shared.cv.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        };
        clock += 1;
        match work {
            Work::Query(id, qid, r) => {
                let mut e = Enc::default();
                e.u64(id);
                e.u64(qid);
                let (seq, spans) = match docs.get_mut(&id) {
                    Some(d) if d.tree.is_some() && d.valid => {
                        d.used = clock;
                        (d.seq, spans_in_text(d.lang, d.tree.as_ref().unwrap(), &d.text, r.clone()))
                    }
                    _ => (0, vec![]),
                };
                e.u64(seq);
                e.usize(r.start);
                e.usize(r.end);
                enc_spans(&mut e, &spans);
                if !respond(&out, RESP_SPANS, &e) {
                    std::process::exit(0);
                }
            }
            Work::Job(job) => {
                let cancel = cancel.unwrap();
                let mut job = job;
                let (status, spans_blocks, folds) = run_job(&mut docs, job.id, &mut job, &cancel, clock);
                let mut e = Enc::default();
                e.u64(job.id);
                e.u64(job.seq);
                e.u8(status as u8);
                if status == Status::Ok {
                    e.u32(spans_blocks.len() as u32);
                    for (r, v) in &spans_blocks {
                        e.usize(r.start);
                        e.usize(r.end);
                        enc_spans(&mut e, v);
                    }
                    match &folds {
                        Some(f) => {
                            e.u8(1);
                            e.u32(f.len() as u32);
                            for x in f {
                                e.usize(x.start);
                                e.usize(x.hide_to);
                            }
                        }
                        None => e.u8(0),
                    }
                }
                if !respond(&out, RESP_PARSED, &e) {
                    std::process::exit(0);
                }
                // bound the memory: the least recently used documents go first
                let mut total: usize = docs.values().map(|d| d.cost()).sum();
                while total > HELPER_BUDGET && docs.len() > 1 {
                    let Some((&victim, _)) = docs.iter().filter(|(k, _)| **k != job.id).min_by_key(|(_, d)| d.used)
                    else {
                        break;
                    };
                    if let Some(d) = docs.remove(&victim) {
                        total = total.saturating_sub(d.cost());
                    }
                }
            }
        }
    }
}

type Blocks = Vec<(Range<usize>, Vec<Span>)>;

fn run_job(
    docs: &mut HashMap<u64, HDoc>,
    id: u64,
    job: &mut HJob,
    cancel: &Arc<AtomicU64>,
    clock: u64,
) -> (Status, Blocks, Option<Vec<Fold>>) {
    let st = docs.entry(id).or_insert_with(|| HDoc {
        parser: Parser::new(),
        lang: job.lang,
        tree: None,
        text: vec![],
        seq: 0,
        used: clock,
        valid: false,
    });
    st.used = clock;
    if cancel.load(Ordering::Relaxed) != job.seq {
        return (Status::Superseded, vec![], None);
    }
    if st.lang != job.lang || job.reset || st.tree.is_none() {
        st.lang = job.lang;
        st.tree = None;
        if st.parser.set_language(&data(job.lang).language).is_err() {
            return (Status::Failed, vec![], None);
        }
    } else if let Some(t) = st.tree.as_mut() {
        for e in &job.edits {
            t.edit(e);
        }
    }
    let text_owned = std::mem::take(&mut job.text);
    let text: &[u8] = &text_owned;
    let mut cb = |byte: usize, _p: Point| -> &[u8] { text.get(byte..).unwrap_or(&[]) };
    let (c, seq) = (cancel.clone(), job.seq);
    let t0 = Instant::now();
    let deadline = job.deadline;
    let timed_out = AtomicBool::new(false);
    let mut progress = |_: &tree_sitter::ParseState| {
        if c.load(Ordering::Relaxed) != seq {
            ControlFlow::Break(())
        } else if t0.elapsed() > deadline {
            timed_out.store(true, Ordering::Relaxed);
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let opts = ParseOptions::new().progress_callback(&mut progress);
    let tree = st.parser.parse_with_options(&mut cb, st.tree.as_ref(), Some(opts));
    let Some(tree) = tree else {
        // abandoned: after a newer text the edited old tree stays the base of the next job;
        // after a timeout nothing is kept (the next try starts from scratch)
        st.parser.reset();
        st.valid = false;
        if timed_out.load(Ordering::Relaxed) {
            st.tree = None;
            return (Status::TimedOut, vec![], None);
        }
        return (Status::Superseded, vec![], None);
    };
    let blocks: Blocks = job
        .views
        .iter()
        .map(|v| {
            let end = v.end.min(text.len());
            let r = v.start.min(end)..end;
            (r.clone(), spans_in_text(job.lang, &tree, text, r))
        })
        .collect();
    let folds = (text.len() <= FOLD_MAX_BYTES)
        .then(|| std::str::from_utf8(text).ok())
        .flatten()
        .map(|s| crate::fold::from_tree(&Rope::from_str(s), &tree, &AtomicBool::new(false)));
    let _ = job.tab;
    st.tree = Some(tree);
    st.text = text_owned;
    st.seq = job.seq;
    st.valid = true;
    (Status::Ok, blocks, folds)
}

// ------------------------------------------------------------------------ the document's side

/// A handle for blocking span queries from a worker thread (the minimap).
#[derive(Clone)]
pub struct SpanQuery {
    pub id: u64,
}

impl SpanQuery {
    pub fn get(&self, range: Range<usize>, cancel: &AtomicBool) -> Option<Vec<Span>> {
        query_blocking(self.id, range, Duration::from_secs(8), cancel)
    }
}

/// Parsed spans, one answer.
pub type Answers = Receiver<Msg>;

#[cfg(test)]
mod replaced_tests {
    use super::*;

    #[test]
    fn a_binary_replaced_while_running_starts_its_helper_from_the_old_copy() {
        let (exe, args) = replaced_binary(std::path::Path::new("/usr/bin/axross-notepad (deleted)")).unwrap();
        assert_eq!(exe, PathBuf::from("/proc/self/exe"));
        assert_eq!(args, vec!["--highlight-helper".to_string()]);
        assert!(replaced_binary(std::path::Path::new("/usr/bin/axross-notepad")).is_none());
    }

    #[test]
    fn the_fingerprint_names_the_version_and_the_language_order() {
        let f = fingerprint();
        assert!(f.starts_with(env!("CARGO_PKG_VERSION")) && f.contains(':'));
    }
}
