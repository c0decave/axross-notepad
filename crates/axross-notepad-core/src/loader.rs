//! Reading a file into a rope (chunk by chunk, with progress and cancel, so a
//! caller can run it on a thread while the window stays alive) and writing
//! it back atomically.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use ropey::{Rope, RopeBuilder};

use crate::encoding::{self, Decoder, Encoding, EolNormalizer, LineEnding, apply_eol};

/// What a file looked like when it was read or written: a change means someone else touched it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Stamp {
    pub mtime_ns: u128,
    pub len: u64,
}

impl Stamp {
    pub fn of(path: &Path) -> io::Result<Stamp> {
        let m = fs::metadata(path)?;
        Ok(Stamp::from_meta(&m))
    }
    pub fn from_meta(m: &fs::Metadata) -> Stamp {
        let t = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Stamp { mtime_ns: t, len: m.len() }
    }
}

/// A fast, stable hash of a file's bytes (an FNV-1a variant over 8-byte words: not for security,
/// only to notice that the content under an unchanged stamp is another).
#[derive(Clone, Copy, Debug)]
pub struct ContentHash(u64, u64);

impl Default for ContentHash {
    fn default() -> Self {
        ContentHash(0xcbf2_9ce4_8422_2325, 0)
    }
}

impl ContentHash {
    pub fn update(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        for b in bytes {
            h = (h ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.0 = h;
        self.1 += bytes.len() as u64;
    }
    pub fn finish(&self) -> u64 {
        self.0 ^ self.1.rotate_left(32)
    }
}

/// Hash the bytes of a file (`None` when it cannot be read).
pub fn hash_file(path: &Path) -> Option<u64> {
    let (mut f, _) = open_regular(path).ok()?;
    let mut h = ContentHash::default();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            return Some(h.finish());
        }
        h.update(&buf[..n]);
    }
}

/// Open a file for reading, only if it is a regular file: a FIFO or a device must never be
/// opened as a text (a FIFO blocks the open for ever, `/dev/zero` never ends). Checked by path
/// first and again on the open handle (the file may be swapped in between); opened without blocking.
pub fn open_regular(path: &Path) -> io::Result<(File, fs::Metadata)> {
    let not_file = || io::Error::new(io::ErrorKind::InvalidInput, UserError::NotRegular);
    if !fs::metadata(path)?.is_file() {
        return Err(not_file());
    }
    let mut o = fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NONBLOCK);
    }
    let f = o.open(path)?;
    let m = f.metadata()?;
    if !m.is_file() {
        return Err(not_file());
    }
    Ok((f, m))
}

/// More than this is never read into memory by the loader (a file that says it is empty and
/// is not, such as one under /proc).
pub const MAX_LOAD_BYTES: u64 = 8 << 30;

/// Shared with the thread that works; read by the window.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        let t = self.total.load(Ordering::Relaxed).max(1);
        (self.done.load(Ordering::Relaxed) as f32 / t as f32).clamp(0.0, 1.0)
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

pub struct Loaded {
    pub rope: Rope,
    pub encoding: Encoding,
    pub eol: LineEnding,
    pub mixed_eol: bool,
    /// The line endings were not normalised: the text holds the file's `\r` characters as they
    /// are (a file with mixed endings or stray CRs, a binary file, a file that was read as
    /// Windows-1252 because it is not valid in its own encoding), so saving writes the same bytes.
    pub raw_eol: bool,
    pub stamp: Stamp,
    /// Hash of the bytes that were read.
    pub hash: u64,
    pub binary: bool,
    /// The file was not valid UTF-8 after all: read as Windows-1252.
    pub fell_back: bool,
}

const SAMPLE: usize = 64 * 1024;
const BLOCK: usize = 4 << 20;

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "cancelled")
}

pub fn load(path: &Path, force: Option<Encoding>, progress: &Progress) -> io::Result<Loaded> {
    let r = load_inner(path, force, progress);
    if r.is_ok() {
        sweep_orphans(path.parent());
    }
    r
}

fn load_inner(path: &Path, force: Option<Encoding>, progress: &Progress) -> io::Result<Loaded> {
    let (mut f, meta) = open_regular(path)?;
    progress.total.store(meta.len(), Ordering::Relaxed);
    let mut sample = vec![0u8; SAMPLE.min(meta.len() as usize)];
    f.read_exact(&mut sample)?;
    let at_eof = meta.len() as usize <= SAMPLE;
    let detected = encoding::detect(&sample, at_eof);
    let binary = encoding::looks_binary(&sample, detected);
    drop(f);
    let enc = force.unwrap_or(detected);
    let finish = |mut l: Loaded, fell_back: bool| {
        l.binary = binary;
        l.fell_back = fell_back;
        l.stamp = Stamp::from_meta(&meta);
        l
    };
    let res = read_all(path, enc, progress, binary).map(|l| finish(l, false));
    match res {
        Err(e)
            if e.kind() == io::ErrorKind::InvalidData
                && force.is_none()
                && enc.kind != encoding::EncKind::Windows1252 =>
        {
            // not what the start of the file promised: bytes that are no text in it
            progress.done.store(0, Ordering::Relaxed);
            Ok(finish(read_all(path, Encoding::WIN1252, progress, true)?, true))
        }
        other => other,
    }
}

/// Read the whole file. `raw`: keep every `\r` as a character (see [`Loaded::raw_eol`]); without it the
/// line endings are normalised, and if that turns out to change bytes (mixed endings) the file
/// is read again raw.
fn read_all(path: &Path, enc: Encoding, progress: &Progress, raw: bool) -> io::Result<Loaded> {
    let (mut f, _) = open_regular(path)?;
    let mut dec = Decoder::new(enc);
    let mut norm = EolNormalizer::default();
    let mut builder = RopeBuilder::new();
    let mut buf = vec![0u8; BLOCK];
    let mut text = String::new();
    let mut out = String::new();
    let mut hash = ContentHash::default();
    let mut total = 0u64;
    loop {
        if progress.cancelled() {
            return Err(cancelled());
        }
        // fill the block (a short read is not the end)
        let mut n = 0;
        while n < buf.len() {
            let r = match f.read(&mut buf[n..]) {
                Ok(r) => r,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    continue;
                }
                Err(e) => return Err(e),
            };
            if r == 0 {
                break;
            }
            n += r;
        }
        total += n as u64;
        if total > MAX_LOAD_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, UserError::TooBig));
        }
        hash.update(&buf[..n]);
        let last = n < buf.len();
        text.clear();
        dec.decode(&buf[..n], last, &mut text)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, UserError::NotValid(enc.label())))?;
        out.clear();
        if raw {
            // (counted only, for the notice)
            norm.count_only(&text);
            if last {
                norm.finish(&mut out);
            }
            builder.append(&text);
        } else {
            norm.push(&text, &mut out);
            if last {
                norm.finish(&mut out);
            }
            builder.append(&out);
        }
        progress.done.fetch_add(n as u64, Ordering::Relaxed);
        if last {
            break;
        }
    }
    let l = Loaded {
        rope: builder.finish(),
        encoding: enc,
        eol: if raw { LineEnding::Lf } else { norm.counts.dominant() },
        mixed_eol: norm.counts.mixed(),
        raw_eol: raw,
        stamp: Stamp::default(),
        hash: hash.finish(),
        binary: false,
        fell_back: false,
    };
    if !raw && norm.counts.mixed() {
        // normalising would change bytes (a stray CR, one CRLF among LFs): keep them all
        progress.done.store(0, Ordering::Relaxed);
        let mut r = read_all(path, enc, progress, true)?;
        r.mixed_eol = true;
        return Ok(r);
    }
    Ok(l)
}

// ------------------------------------------------------------------------ saving

/// What the editor knows of the file it is saving over: it must still look like this.
#[derive(Clone, Copy, Debug)]
pub struct Expect {
    pub stamp: Stamp,
    pub hash: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SaveOpts {
    /// Refuse (with [`ChangedOnDisk`]) when the file is no longer what was read.
    pub expect: Option<Expect>,
    /// Write over a file without write permission (otherwise [`ReadOnlyFile`]).
    pub overwrite_readonly: bool,
}

#[derive(Debug)]
pub struct Saved {
    pub stamp: Stamp,
    pub hash: u64,
}

/// An error with a reason of this program's own (not the system's): the window turns each into a
/// text of the chosen language; `Display` is the English text for logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserError {
    /// A folder, device or pipe where a file was expected.
    NotRegular,
    /// Above the load limit.
    TooBig,
    /// The bytes are not valid in this encoding (its label).
    NotValid(&'static str),
    /// A character the encoding (its label) cannot hold.
    Unencodable(char, &'static str),
    /// No thread could be started to read the file.
    NoReader,
    /// What was written does not read back as it was written.
    ReadBack,
}
impl std::fmt::Display for UserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UserError::NotRegular => f.write_str("not a regular file (a folder, device or pipe)"),
            UserError::TooBig => f.write_str("the file is too big to load"),
            UserError::NotValid(e) => write!(f, "not valid {e}"),
            UserError::Unencodable(c, e) => write!(f, "the character {c:?} cannot be saved as {e}"),
            UserError::NoReader => f.write_str("the file could not be opened (no thread to read it)"),
            UserError::ReadBack => f.write_str("the file does not read back as written"),
        }
    }
}
impl std::error::Error for UserError {}

/// The own reason of an error of this crate, if it has one.
pub fn user_error(e: &io::Error) -> Option<&UserError> {
    e.get_ref().and_then(|r| r.downcast_ref::<UserError>())
}

/// The error of a save that found the file changed by someone else.
#[derive(Debug)]
pub struct ChangedOnDisk;
impl std::fmt::Display for ChangedOnDisk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the file changed on disk since it was opened")
    }
}
impl std::error::Error for ChangedOnDisk {}

/// The error of a save over a file that is read-only.
#[derive(Debug)]
pub struct ReadOnlyFile;
impl std::fmt::Display for ReadOnlyFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the file is read-only")
    }
}
impl std::error::Error for ReadOnlyFile {}

pub fn is_changed_on_disk(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|r| r.is::<ChangedOnDisk>())
}
pub fn is_read_only_file(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|r| r.is::<ReadOnlyFile>())
}

/// Follow a symlink chain by hand: a dangling link is written through to its target (it is
/// created), as an existing one is.
fn resolve_target(path: &Path) -> PathBuf {
    if let Ok(c) = fs::canonicalize(path) {
        return c;
    }
    let mut cur = path.to_path_buf();
    for _ in 0..40 {
        match fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() => match fs::read_link(&cur) {
                Ok(l) => {
                    cur = if l.is_absolute() { l } else { cur.parent().map(|p| p.join(&l)).unwrap_or(l) };
                }
                Err(_) => break,
            },
            _ => break,
        }
    }
    // the folder of a not yet existing target, resolved
    match (cur.parent().and_then(|p| fs::canonicalize(p).ok()), cur.file_name()) {
        (Some(dir), Some(n)) => dir.join(n),
        _ => cur,
    }
}

fn encode_all(
    rope: &Rope,
    enc: Encoding,
    eol: LineEnding,
    progress: &Progress,
    mut sink: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    sink(enc.bom_bytes())?;
    let mut bytes = Vec::with_capacity(1 << 16);
    for chunk in rope.chunks() {
        if progress.cancelled() {
            return Err(cancelled());
        }
        bytes.clear();
        encoding::encode_chunk(enc, &apply_eol(chunk, eol), &mut bytes)
            .map_err(|c| io::Error::new(io::ErrorKind::InvalidData, UserError::Unencodable(c, enc.label())))?;
        sink(&bytes)?;
        progress.done.fetch_add(chunk.len() as u64, Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(unix)]
fn mode_of(m: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o7777
}

/// Is the file at `target` (whose metadata is `m`) other than what the editor read?
fn changed_since(target: &Path, m: &fs::Metadata, x: &Expect) -> bool {
    Stamp::from_meta(m) != x.stamp || (m.len() <= (64 << 20) && hash_file(target).is_some_and(|h| h != x.hash))
}

/// The same look once more, just before the file is replaced (writing takes as long as the text
/// is big: another program may have written in the meantime). A file that is gone is not a change.
fn recheck(target: &Path, expect: Option<&Expect>) -> io::Result<()> {
    #[cfg(test)]
    TEST_BEFORE_REPLACE.with(|h| {
        if let Some(f) = h.borrow().as_ref() {
            f(target);
        }
    });
    if let (Some(x), Ok(m)) = (expect, fs::metadata(target)) {
        if changed_since(target, &m, x) {
            return Err(io::Error::other(ChangedOnDisk));
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) type TestHook = Box<dyn Fn(&Path)>;

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_BEFORE_REPLACE: std::cell::RefCell<Option<TestHook>> = const { std::cell::RefCell::new(None) };
    static TEST_BEFORE_READ_BACK: std::cell::RefCell<Option<TestHook>> = const { std::cell::RefCell::new(None) };
}

/// Create the temporary file: new (never follows a planted link), with the mode of the file it
/// will replace from the first byte (a 0600 secret is never readable by others, not even for a moment).
fn create_temp(dir: &Path, name: &str, existing: Option<&fs::Metadata>) -> io::Result<(File, PathBuf)> {
    let mut last = None;
    for i in 0..16u32 {
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        let tmp = dir.join(format!(".{name}.axn-{}-{nanos:x}{i}.tmp", std::process::id()));
        let mut o = fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // (the umask can only take bits away; a new file starts private when there is no old one)
            o.mode(existing.map(mode_of).unwrap_or(0o644));
        }
        let _ = existing;
        match o.open(&tmp) {
            Ok(f) => return Ok((f, tmp)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("no temporary name")))
}

/// Is `n` one of the temporary names this editor makes: `.NAME.axn-<pid>-<hex>.tmp` (a save, a
/// safety copy) or `.NAME.axn-undo<pid>` (an undo)? Returns the pid.
fn orphan_pid(n: &str) -> Option<u32> {
    let rest = n.strip_prefix('.')?;
    let i = rest.rfind(".axn-")?;
    if i == 0 {
        return None;
    }
    let tail = &rest[i + 5..];
    if let Some(d) = tail.strip_prefix("undo") {
        return (!d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())).then(|| d.parse().ok()).flatten();
    }
    let body = tail.strip_suffix(".tmp")?;
    let (pid, hex) = body.split_once('-')?;
    let ok = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_hexdigit());
    (pid.bytes().all(|b| b.is_ascii_digit()) && ok(pid) && ok(hex)).then(|| pid.parse().ok()).flatten()
}

fn pid_alive(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    #[cfg(target_os = "linux")]
    return Path::new(&format!("/proc/{pid}")).exists();
    #[cfg(not(target_os = "linux"))]
    return false;
}

const ORPHAN_AGE: Duration = Duration::from_secs(10 * 60);
const ORPHAN_AGE_LIVE_PID: Duration = Duration::from_secs(24 * 3600);

/// Remove the temporary files that crashed saves of this editor left in `dir`: exactly our names,
/// plain files (never a link) of this user, not touched for 10 minutes, and (when the process
/// that made it still lives) not for a day; one that is open elsewhere is kept by the system
/// (Windows) or has a fresh time. Each folder is looked at once per run. Nothing else is touched.
pub fn sweep_orphans(dir: Option<&Path>) {
    static SEEN: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
    let Some(dir) = dir.filter(|d| !d.as_os_str().is_empty()) else { return };
    {
        let Ok(mut seen) = SEEN.lock() else { return };
        if seen.iter().any(|d| d == dir) {
            return;
        }
        if seen.len() >= 256 {
            seen.remove(0);
        }
        seen.push(dir.to_path_buf());
    }
    sweep_orphans_now(dir, ORPHAN_AGE, ORPHAN_AGE_LIVE_PID);
}

fn sweep_orphans_now(dir: &Path, age: Duration, age_live: Duration) -> usize {
    let Ok(rd) = fs::read_dir(dir) else { return 0 };
    let mut removed = 0;
    for e in rd.flatten().take(200_000) {
        let name = e.file_name();
        let Some(pid) = name.to_str().and_then(orphan_pid) else { continue };
        let Ok(m) = fs::symlink_metadata(e.path()) else { continue };
        if !m.is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if m.uid() != crate::sys::effective_uid() {
                continue;
            }
        }
        let Some(old) = m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()) else { continue };
        if old < age || (pid_alive(pid) && old < age_live) {
            continue;
        }
        if fs::remove_file(e.path()).is_ok() {
            log::info!(
                "removed an orphaned temporary file of a crashed save: {}",
                crate::sys::esc(name.to_string_lossy())
            );
            removed += 1;
        }
    }
    removed
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Write `rope` to `path`: to a temporary file beside it, synced, then renamed over it
/// (a crash or a full disk never leaves a half-written file). A symlink is written through.
/// No check of what is on disk (see [`save_checked`]).
pub fn save(rope: &Rope, path: &Path, enc: Encoding, eol: LineEnding, progress: &Progress) -> io::Result<Stamp> {
    save_checked(rope, path, enc, eol, progress, SaveOpts { overwrite_readonly: true, ..Default::default() })
        .map(|s| s.stamp)
}

/// Save with the safety checks: the file must still be what the editor read (stamp and, when
/// the stamp is unchanged, content hash), a read-only file needs `overwrite_readonly`. The
/// owner and mode are kept, a file with several hard links is written in place (after a copy
/// of the old content that is put back if the write fails), the text is encoded before the
/// old file is touched.
pub fn save_checked(
    rope: &Rope,
    path: &Path,
    enc: Encoding,
    eol: LineEnding,
    progress: &Progress,
    opts: SaveOpts,
) -> io::Result<Saved> {
    let r = save_checked_inner(rope, path, enc, eol, progress, opts).and_then(|saved| {
        // (only what reads back counts as saved: the stored copy of unsaved text goes after it)
        let target = resolve_target(path);
        #[cfg(test)]
        TEST_BEFORE_READ_BACK.with(|h| {
            if let Some(f) = h.borrow().as_ref() {
                f(&target);
            }
        });
        if hash_file(&target) != Some(saved.hash) {
            return Err(io::Error::other(UserError::ReadBack));
        }
        Ok(saved)
    });
    if r.is_ok() {
        sweep_orphans(resolve_target(path).parent());
    }
    r
}

fn save_checked_inner(
    rope: &Rope,
    path: &Path,
    enc: Encoding,
    eol: LineEnding,
    progress: &Progress,
    opts: SaveOpts,
) -> io::Result<Saved> {
    let target = resolve_target(path);
    let dir = target.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    progress.total.store(rope.len_bytes() as u64, Ordering::Relaxed);
    progress.done.store(0, Ordering::Relaxed);
    let existing = fs::metadata(&target).ok();
    if let (Some(m), Some(x)) = (&existing, &opts.expect) {
        if changed_since(&target, m, x) {
            return Err(io::Error::other(ChangedOnDisk));
        }
    }
    if let Some(m) = &existing {
        if !m.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, UserError::NotRegular));
        }
        if m.permissions().readonly() && !opts.overwrite_readonly {
            return Err(io::Error::other(ReadOnlyFile));
        }
    }
    // the text must be encodable before anything is touched
    encode_all(rope, enc, eol, progress, |_| Ok(()))?;
    progress.done.store(0, Ordering::Relaxed);

    #[cfg(unix)]
    let linked = existing.as_ref().is_some_and(|m| {
        use std::os::unix::fs::MetadataExt;
        m.nlink() > 1
    });
    #[cfg(not(unix))]
    let linked = false;
    let mut hash = ContentHash::default();
    if !linked {
        match write_via_temp(rope, &target, &dir, &name, existing.as_ref(), &opts, enc, eol, progress, &mut hash) {
            Ok(()) => {
                sync_dir(&dir);
                return Ok(Saved { stamp: Stamp::of(&target)?, hash: hash.finish() });
            }
            // a folder we may not write into, a file we may: write in place
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && existing.is_some() => {
                hash = ContentHash::default();
                progress.done.store(0, Ordering::Relaxed);
            }
            Err(e) => return Err(e),
        }
    }
    write_in_place(rope, &target, opts.expect.as_ref(), enc, eol, progress, &mut hash)?;
    Ok(Saved { stamp: Stamp::of(&target)?, hash: hash.finish() })
}

#[allow(clippy::too_many_arguments)]
fn write_via_temp(
    rope: &Rope,
    target: &Path,
    dir: &Path,
    name: &str,
    existing: Option<&fs::Metadata>,
    opts: &SaveOpts,
    enc: Encoding,
    eol: LineEnding,
    progress: &Progress,
    hash: &mut ContentHash,
) -> io::Result<()> {
    let (f, tmp) = create_temp(dir, name, existing)?;
    let res = (|| -> io::Result<()> {
        #[cfg(unix)]
        if let Some(m) = existing {
            use std::os::unix::fs::MetadataExt;
            crate::sys::copy_owner(&f, m.uid(), m.gid());
            // (the owner change can clear setuid bits: the mode is put back exactly)
            let _ = fs::set_permissions(&tmp, m.permissions());
        }
        #[cfg(not(unix))]
        if let Some(m) = existing {
            let _ = fs::set_permissions(&tmp, m.permissions());
        }
        let mut w = io::BufWriter::with_capacity(1 << 20, f);
        encode_all(rope, enc, eol, progress, |b| {
            hash.update(b);
            w.write_all(b)
        })?;
        w.flush()?;
        w.get_ref().sync_all()?;
        drop(w);
        recheck(target, opts.expect.as_ref())?;
        fs::rename(&tmp, target)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

/// Overwrite the file where it is (several hard links, or a folder we cannot write into). The
/// old content is copied aside first and put back if anything fails half way.
fn write_in_place(
    rope: &Rope,
    target: &Path,
    expect: Option<&Expect>,
    enc: Encoding,
    eol: LineEnding,
    progress: &Progress,
    hash: &mut ContentHash,
) -> io::Result<()> {
    let backup = make_backup(target)?;
    // (the copy of a big file takes time: look again before touching it; nothing was written, so
    // nothing is put back over what another program wrote)
    if let Err(e) = recheck(target, expect) {
        if let Some(b) = backup {
            let _ = fs::remove_file(b);
        }
        return Err(e);
    }
    let res = (|| -> io::Result<()> {
        let mut f = fs::OpenOptions::new().write(true).open(target)?;
        let mut w = io::BufWriter::with_capacity(1 << 20, &mut f);
        let mut written = 0u64;
        encode_all(rope, enc, eol, progress, |b| {
            hash.update(b);
            written += b.len() as u64;
            w.write_all(b)
        })?;
        w.flush()?;
        drop(w);
        f.set_len(written)?;
        f.sync_all()
    })();
    match (&res, backup) {
        (Ok(()), Some(b)) => {
            let _ = fs::remove_file(b);
        }
        (Err(_), Some(b)) => {
            // put the old content back; if that fails too, the copy stays and is named in the error
            let back = fs::OpenOptions::new().write(true).open(target).and_then(|mut f| {
                let mut src = File::open(&b)?;
                let n = io::copy(&mut src, &mut f)?;
                f.set_len(n)?;
                f.sync_all()
            });
            match back {
                Ok(()) => {
                    let _ = fs::remove_file(&b);
                }
                Err(e2) => {
                    return Err(io::Error::other(format!(
                        "{}; the old content is kept in {} ({e2})",
                        res.unwrap_err(),
                        b.display()
                    )));
                }
            }
        }
        _ => {}
    }
    res
}

/// A copy of the file's current bytes beside it (or in the temp folder when the folder is not
/// writable); `None` when there is nothing to keep (the file does not exist or is empty).
fn make_backup(target: &Path) -> io::Result<Option<PathBuf>> {
    let Ok(m) = fs::metadata(target) else { return Ok(None) };
    if m.len() == 0 {
        return Ok(None);
    }
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let dirs = [target.parent().map(Path::to_path_buf), Some(std::env::temp_dir())];
    let mut last = None;
    for dir in dirs.into_iter().flatten() {
        // (the copy has the mode of the file: a 0600 secret is never readable by others, not even for a moment)
        let (mut f, p) = match create_temp(&dir, &format!("{name}.bak"), Some(&m)) {
            Ok(x) => x,
            Err(e) => {
                last = Some(e);
                continue;
            }
        };
        let r = File::open(target).and_then(|mut s| io::copy(&mut s, &mut f)).and_then(|_| f.sync_all());
        match r {
            Ok(()) => return Ok(Some(p)),
            Err(e) => {
                let _ = fs::remove_file(&p);
                last = Some(e);
            }
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("cannot keep a copy of the old file")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_that_does_not_read_back_is_no_save() {
        let d = std::env::temp_dir().join(format!("axn-readback-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let p = d.join("a.txt");
        TEST_BEFORE_READ_BACK.with(|h| *h.borrow_mut() = Some(Box::new(|t| fs::write(t, b"something else").unwrap())));
        let r = save_checked(
            &Rope::from_str("text"),
            &p,
            Encoding::UTF8,
            LineEnding::Lf,
            &Progress::default(),
            SaveOpts::default(),
        );
        TEST_BEFORE_READ_BACK.with(|h| *h.borrow_mut() = None);
        assert_eq!(r.err().as_ref().and_then(user_error), Some(&UserError::ReadBack));
        let _ = fs::remove_dir_all(&d);
    }

    fn tmpdir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("axn-test-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(unix)]
    #[test]
    fn the_safety_copy_of_a_private_file_is_private() {
        // review N6: the copy of a 0600 file with a second hard link was created 0644
        use std::os::unix::fs::PermissionsExt;
        let d = tmpdir("bakmode");
        let p = d.join("secret.txt");
        fs::write(&p, "top secret").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        let b = make_backup(&p).unwrap().unwrap();
        assert_eq!(fs::metadata(&b).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read(&b).unwrap(), b"top secret");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_change_made_while_the_file_is_written_is_found_before_the_replace() {
        // review N7: the check happened only at the start of the save
        for linked in [false, true] {
            let d = tmpdir(if linked { "race-linked" } else { "race" });
            let p = d.join("f.txt");
            fs::write(&p, "one").unwrap();
            if linked {
                #[cfg(unix)]
                fs::hard_link(&p, d.join("other")).unwrap();
            }
            let expect = Expect { stamp: Stamp::of(&p).unwrap(), hash: hash_file(&p).unwrap() };
            let p2 = p.clone();
            TEST_BEFORE_REPLACE.with(|h| {
                *h.borrow_mut() = Some(Box::new(move |t| {
                    // (the save works on the resolved path: on macOS /var is /private/var, on Windows it has a
                    // \\?\ prefix, so the two spellings are compared as the file system resolves them)
                    if fs::canonicalize(t).ok() == fs::canonicalize(&p2).ok() {
                        fs::write(t, "another program wrote this, longer").unwrap();
                    }
                }))
            });
            let r = save_checked(
                &Rope::from_str("mine"),
                &p,
                Encoding::UTF8,
                LineEnding::Lf,
                &Progress::default(),
                SaveOpts { expect: Some(expect), ..Default::default() },
            );
            TEST_BEFORE_REPLACE.with(|h| *h.borrow_mut() = None);
            #[cfg(unix)]
            let skip = false;
            #[cfg(not(unix))]
            let skip = linked;
            if !skip {
                assert!(r.as_ref().is_err_and(is_changed_on_disk), "{linked}: {r:?}");
                assert_eq!(fs::read_to_string(&p).unwrap(), "another program wrote this, longer");
            }
            let stray: Vec<_> = fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name()).collect();
            assert!(stray.iter().all(|n| !n.to_string_lossy().contains(".tmp")), "{stray:?}");
            let _ = fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn load_save_roundtrip_every_encoding_and_eol() {
        let d = tmpdir("rt");
        let text = "héllo\nwörld €\n\nlast line";
        for enc in [Encoding::UTF8, Encoding::UTF8_BOM, Encoding::UTF16LE, Encoding::UTF16BE] {
            for eol in LineEnding::ALL {
                let p = d.join("f.txt");
                let pr = Progress::default();
                save(&Rope::from_str(text), &p, enc, eol, &pr).unwrap();
                let l = load(&p, None, &pr).unwrap();
                assert_eq!(l.rope.to_string(), text, "{enc:?} {eol:?}");
                assert_eq!(l.eol, eol);
                assert!(!l.mixed_eol);
                assert_eq!(l.encoding.kind, enc.kind);
                // saving what was loaded changes no byte
                let before = fs::read(&p).unwrap();
                save(&l.rope, &p, l.encoding, l.eol, &pr).unwrap();
                assert_eq!(fs::read(&p).unwrap(), before);
            }
        }
        for enc in [Encoding::WIN1252, Encoding::LATIN1] {
            let p = d.join("l.txt");
            let pr = Progress::default();
            save(&Rope::from_str("caf\u{e9}\nna\u{ef}ve"), &p, enc, LineEnding::CrLf, &pr).unwrap();
            let forced = load(&p, Some(enc), &pr).unwrap();
            assert_eq!(forced.rope.to_string(), "caf\u{e9}\nna\u{ef}ve");
            // detected: not valid UTF-8, so Windows-1252
            assert_eq!(load(&p, None, &pr).unwrap().encoding.kind, encoding::EncKind::Windows1252);
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn save_refuses_unmappable_and_keeps_the_old_file() {
        let d = tmpdir("unmap");
        let p = d.join("f.txt");
        fs::write(&p, "old").unwrap();
        let e = save(&Rope::from_str("日本"), &p, Encoding::LATIN1, LineEnding::Lf, &Progress::default()).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&p).unwrap(), "old");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "no temp file left");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn invalid_utf8_late_in_the_file_falls_back() {
        let d = tmpdir("late");
        let p = d.join("f.txt");
        let mut b = vec![b'a'; SAMPLE + 100];
        b.push(0xE9);
        b.extend_from_slice(b"tail");
        fs::write(&p, &b).unwrap();
        let l = load(&p, None, &Progress::default()).unwrap();
        assert!(l.fell_back);
        assert_eq!(l.encoding.kind, encoding::EncKind::Windows1252);
        assert!(l.rope.to_string().ends_with("\u{e9}tail"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn mixed_line_endings_are_reported() {
        let d = tmpdir("mixed");
        let p = d.join("f.txt");
        fs::write(&p, b"a\r\nb\r\nc\nd").unwrap();
        let l = load(&p, None, &Progress::default()).unwrap();
        assert!(l.mixed_eol);
        // kept as it is (the CRs stay in the text), so that saving changes nothing
        assert!(l.raw_eol);
        assert_eq!(l.eol, LineEnding::Lf);
        assert_eq!(l.rope.to_string(), "a\r\nb\r\nc\nd");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn cancel_stops_a_load() {
        let d = tmpdir("cancel");
        let p = d.join("f.txt");
        fs::write(&p, vec![b'x'; 10 << 20]).unwrap();
        let pr = Progress::default();
        pr.cancel.store(true, Ordering::Relaxed);
        assert_eq!(load(&p, None, &pr).err().map(|e| e.kind()), Some(io::ErrorKind::Interrupted));
        let _ = fs::remove_dir_all(&d);
    }

    fn rt(name: &str, bytes: &[u8]) -> Loaded {
        let d = tmpdir(name);
        let p = d.join("f.bin");
        fs::write(&p, bytes).unwrap();
        let pr = Progress::default();
        let l = load(&p, None, &pr).unwrap();
        // untouched: saving writes the same bytes
        save(&l.rope, &p, l.encoding, l.eol, &pr).unwrap();
        assert_eq!(fs::read(&p).unwrap(), bytes, "{name}: bytes changed");
        let _ = fs::remove_dir_all(&d);
        l
    }

    #[test]
    fn untouched_files_save_byte_for_byte() {
        let l = rt("progress", b"line1\nprogress 10%\rprogress 100%\nline3\n");
        assert!(l.mixed_eol && l.raw_eol);
        assert_eq!(l.rope.len_lines(), 4, "a stray CR is no line break");
        rt("mixed", b"a\r\nb\r\nc\nd\n");
        rt("trailing-cr", b"abc\r");
        rt("crlf-only", b"a\r\nb\r\n");
        rt("cr-only", b"a\rb\rc");
        rt("binary", &[0x00, 0x01, 0x0D, 0x0A, 0x02, 0x0D, 0x03, 0x0A, 0xFF, 0xFE, 0x00]);
        // malformed UTF-16: a BOM, "a\r\n" and a lone surrogate
        let l = rt("utf16-bad", &[0xFF, 0xFE, b'a', 0, 0x0D, 0, 0x0A, 0, 0x00, 0xD8]);
        assert!(l.fell_back);
        rt("utf8-bom-mixed", b"\xEF\xBB\xBFa\r\nb\n");
        rt("latin-late", &[b'a', b'\r', b'\n', 0xE9, b'\n']);
    }

    #[test]
    fn a_fifo_or_device_is_never_opened_as_a_file() {
        let d = tmpdir("fifo");
        let p = d.join("pipe");
        if std::process::Command::new("mkfifo").arg(&p).status().map(|s| s.success()).unwrap_or(false) {
            let t = std::time::Instant::now();
            assert!(load(&p, None, &Progress::default()).is_err());
            assert!(t.elapsed() < std::time::Duration::from_secs(2));
            assert!(open_regular(&p).is_err());
        }
        assert!(load(Path::new("/dev/zero"), None, &Progress::default()).is_err());
        assert!(load(Path::new("/dev/null"), None, &Progress::default()).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_hard_link_dangling_symlink_and_the_mode_survive_a_save() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let d = tmpdir("attrs");
        let pr = Progress::default();
        // hard link: both names see the new text
        let a = d.join("a.txt");
        let b = d.join("b.txt");
        fs::write(&a, "old").unwrap();
        fs::hard_link(&a, &b).unwrap();
        save(&Rope::from_str("new text"), &a, Encoding::UTF8, LineEnding::Lf, &pr).unwrap();
        assert_eq!(fs::read_to_string(&b).unwrap(), "new text");
        assert_eq!(fs::metadata(&a).unwrap().nlink(), 2);
        // an unmappable character: nothing is touched, the link is intact
        let e = save(&Rope::from_str("日本"), &a, Encoding::LATIN1, LineEnding::Lf, &pr).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&b).unwrap(), "new text");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2, "no backup or temp file left");
        // a dangling symlink is written through
        let t = d.join("target.txt");
        let l = d.join("link.txt");
        symlink("target.txt", &l).unwrap();
        save(&Rope::from_str("via link"), &l, Encoding::UTF8, LineEnding::Lf, &pr).unwrap();
        assert!(fs::symlink_metadata(&l).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&t).unwrap(), "via link");
        // the mode (0600) is kept, and the temp file is created with it
        let s = d.join("secret");
        fs::write(&s, "x").unwrap();
        fs::set_permissions(&s, fs::Permissions::from_mode(0o600)).unwrap();
        let m = fs::metadata(&s).unwrap();
        let (f, tmp) = create_temp(&d, "secret", Some(&m)).unwrap();
        assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600, "private from the first byte");
        drop(f);
        let _ = fs::remove_file(tmp);
        save(&Rope::from_str("y"), &s, Encoding::UTF8, LineEnding::Lf, &pr).unwrap();
        assert_eq!(fs::metadata(&s).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn save_notices_a_file_changed_behind_its_back_and_a_read_only_file() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmpdir("ext");
        let p = d.join("f.txt");
        let pr = Progress::default();
        fs::write(&p, "one").unwrap();
        let l = load(&p, None, &pr).unwrap();
        let expect = Some(Expect { stamp: l.stamp, hash: l.hash });
        let opts = SaveOpts { expect, overwrite_readonly: false };
        let r = Rope::from_str("mine");
        // untouched on disk: fine
        let saved = save_checked(&r, &p, l.encoding, l.eol, &pr, opts).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "mine");
        // someone else writes (different size)
        fs::write(&p, "theirs!!").unwrap();
        let e = save_checked(
            &r,
            &p,
            l.encoding,
            l.eol,
            &pr,
            SaveOpts { expect: Some(Expect { stamp: saved.stamp, hash: saved.hash }), ..opts },
        )
        .unwrap_err();
        assert!(is_changed_on_disk(&e), "{e}");
        assert_eq!(fs::read_to_string(&p).unwrap(), "theirs!!");
        // same size and same modification time, other bytes: the hash sees it
        fs::write(&p, "AAAA").unwrap();
        let st = Stamp::of(&p).unwrap();
        let h = hash_file(&p).unwrap();
        fs::write(&p, "BBBB").unwrap();
        let f = fs::OpenOptions::new().write(true).open(&p).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_nanos((st.mtime_ns / 1000 * 1000) as u64))
            .unwrap();
        drop(f);
        let e = save_checked(
            &r,
            &p,
            l.encoding,
            l.eol,
            &pr,
            SaveOpts { expect: Some(Expect { stamp: Stamp::of(&p).unwrap(), hash: h }), ..opts },
        )
        .unwrap_err();
        assert!(is_changed_on_disk(&e));
        // read-only: asks first
        fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).unwrap();
        let e = save_checked(&r, &p, l.encoding, l.eol, &pr, SaveOpts::default()).unwrap_err();
        assert!(is_read_only_file(&e));
        assert_eq!(fs::read_to_string(&p).unwrap(), "BBBB");
        save_checked(&r, &p, l.encoding, l.eol, &pr, SaveOpts { overwrite_readonly: true, expect: None }).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "mine");
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o444, "still read-only");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn orphaned_temp_files_of_crashed_saves_are_swept_and_nothing_else() {
        let d = tmpdir("orphans");
        let old = SystemTime::now() - Duration::from_secs(3600);
        let mk = |n: &str, aged: bool| {
            let p = d.join(n);
            fs::write(&p, "partial").unwrap();
            if aged {
                fs::OpenOptions::new().write(true).open(&p).unwrap().set_modified(old).unwrap();
            }
            p
        };
        // a pid that is surely not alive
        let ours = [
            mk(".a.txt.axn-4000000-1f3a0.tmp", true),
            mk(".a.txt.bak.axn-4000000-1f3a1.tmp", true),
            mk(".a.txt.axn-undo4000000", true),
        ];
        let keep = [
            mk(".a.txt.axn-4000000-1f3a2.tmp", false), // too young
            mk(".b.axn-undo", true),                   // not our number
            mk(".a.txt.tmp", true),                    // not our pattern
            mk("a.txt.axn-4000000-1f3a0.tmp", true),   // not hidden
            mk(".x.axn-4000000-zz.tmp", true),         // not hex
            mk("notes.txt", true),
        ];
        let live = mk(&format!(".l.axn-{}-ab.tmp", std::process::id()), true); // our own process
        assert_eq!(sweep_orphans_now(&d, Duration::from_secs(600), Duration::from_secs(86400)), 3);
        assert!(ours.iter().all(|p| !p.exists()));
        assert!(keep.iter().all(|p| p.exists()));
        assert!(live.exists());
        #[cfg(unix)]
        {
            // a link with our name is never followed or removed
            let target = mk("target.txt", true);
            let l = d.join(".t.axn-4000000-ab.tmp");
            std::os::unix::fs::symlink(&target, &l).unwrap();
            assert_eq!(sweep_orphans_now(&d, Duration::from_secs(600), Duration::from_secs(86400)), 0);
            assert!(l.exists() && target.exists());
        }
        let _ = fs::remove_dir_all(&d);
    }
}
