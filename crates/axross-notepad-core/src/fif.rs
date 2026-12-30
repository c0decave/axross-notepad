//! Find in files and replace in files, with no GUI types: a walker thread
//! lists the files below a folder (include/exclude globs, no symlinked
//! folders, hidden files optional), a small pool of searcher threads reads and
//! searches them (binary files and files above the size cap are skipped and
//! counted), and the results arrive as one [`FileHits`] per file with a hit.
//! One cancel flag stops everything; a job whose handle is dropped is cancelled.
//!
//! Open buffers are searched from their rope (what the window shows), not from
//! the disk. Replacing re-reads each file, checks that it is the file that was
//! searched (size and time stamp) and that every chosen hit still matches, and
//! writes it back atomically with its own encoding and line-ending style.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex};

use std::time::{Duration, SystemTime};

use regex::Regex;
use ropey::Rope;
use serde::{Deserialize, Serialize};

use crate::encoding::{self, Decoder, Encoding, EolNormalizer, LineEnding};
use crate::glob::GlobList;
use crate::loader::{self, Progress, Stamp};
use crate::search::Options;

#[derive(Clone, Debug)]
pub struct FifOptions {
    pub root: PathBuf,
    /// Globs for the files to search (empty: all). `*.rs, *.toml`
    pub include: String,
    /// Globs for files and folders to leave out. `target, .git`
    pub exclude: String,
    pub search: Options,
    pub max_file_bytes: u64,
    /// Search hidden files and folders (names starting with a dot).
    pub hidden: bool,
    pub max_hits_per_file: usize,
    pub threads: usize,
}

impl FifOptions {
    pub fn new(root: PathBuf, search: Options) -> FifOptions {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        FifOptions {
            root,
            include: String::new(),
            exclude: ".git, node_modules, target".into(),
            search,
            max_file_bytes: 32 << 20,
            hidden: false,
            max_hits_per_file: 5000,
            threads: cores.saturating_sub(1).clamp(1, 4),
        }
    }
}

/// One match: where, and the line it is on (cut around the match when it is long).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// 0-based line and char column of the start.
    pub line: usize,
    pub col: usize,
    /// Byte range in the file's text (UTF-8, LF line breaks).
    pub start: usize,
    pub end: usize,
    pub preview: String,
    /// The match inside `preview`, in chars.
    pub pm: Range<usize>,
}

#[derive(Clone, Debug)]
pub struct FileHits {
    pub path: PathBuf,
    pub stamp: Stamp,
    pub hits: Vec<Hit>,
    /// More hits than `max_hits_per_file` were found; the rest are not listed.
    pub truncated: bool,
    /// Searched from an open buffer: its rope text, not the disk.
    pub from_buffer: bool,
}

#[derive(Default)]
pub struct Counters {
    pub dirs: AtomicU64,
    pub files_seen: AtomicU64,
    pub files_searched: AtomicU64,
    pub files_with_hits: AtomicU64,
    pub skipped_binary: AtomicU64,
    pub skipped_large: AtomicU64,
    pub skipped_error: AtomicU64,
    pub hits: AtomicU64,
    pub bytes: AtomicU64,
    /// The walker has listed everything.
    pub walk_done: AtomicBool,
    /// Walker and searchers are all finished (or cancelled).
    pub done: AtomicBool,
}

pub struct Job {
    pub rx: Receiver<FileHits>,
    pub counters: Arc<Counters>,
    pub cancel: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Start the search; `wake` is called when something new has arrived (request a repaint).
/// `buffers`: open documents by canonical path.
pub fn start(
    opts: FifOptions,
    buffers: Arc<HashMap<PathBuf, Rope>>,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Result<Job, String> {
    let re = opts.search.compile()?;
    let (tx, rx) = channel::<FileHits>();
    let counters = Arc::new(Counters::default());
    let cancel = Arc::new(AtomicBool::new(false));
    let (ptx, prx) = sync_channel::<PathBuf>(512);
    let prx = Arc::new(Mutex::new(prx));
    let include = GlobList::parse(&opts.include);
    let exclude = GlobList::parse(&opts.exclude);
    let mut handles = vec![];
    // the walker
    {
        let (c, k, root, hidden) = (counters.clone(), cancel.clone(), opts.root.clone(), opts.hidden);
        handles.push(
            std::thread::Builder::new()
                .name("axn-fif-walk".into())
                .spawn(move || {
                    walk(&root, hidden, &include, &exclude, &ptx, &c, &k);
                    c.walk_done.store(true, Ordering::Relaxed);
                })
                .map_err(|e| e.to_string())?,
        );
    }
    // the searchers
    for i in 0..opts.threads.max(1) {
        let (c, k, re, tx, prx, wake) =
            (counters.clone(), cancel.clone(), re.clone(), tx.clone(), prx.clone(), wake.clone());
        let (buffers, max, cap) = (buffers.clone(), opts.max_file_bytes, opts.max_hits_per_file);
        handles.push(
            std::thread::Builder::new()
                .name(format!("axn-fif-{i}"))
                .spawn(move || {
                    loop {
                        if k.load(Ordering::Relaxed) {
                            break;
                        }
                        let next = { prx.lock().unwrap().recv() };
                        let Ok(path) = next else { break };
                        c.files_seen.fetch_add(1, Ordering::Relaxed);
                        if let Some(fh) = search_file(&path, &re, &buffers, max, cap, &c) {
                            c.files_with_hits.fetch_add(1, Ordering::Relaxed);
                            c.hits.fetch_add(fh.hits.len() as u64, Ordering::Relaxed);
                            if tx.send(fh).is_err() {
                                break;
                            }
                            wake();
                        }
                    }
                })
                .map_err(|e| e.to_string())?,
        );
    }
    drop(tx);
    // the finisher: marks the job done when every thread has ended
    {
        let (c, wake) = (counters.clone(), wake);
        std::thread::Builder::new()
            .name("axn-fif-end".into())
            .spawn(move || {
                for h in handles {
                    let _ = h.join();
                }
                c.done.store(true, Ordering::Relaxed);
                wake();
            })
            .map_err(|e| e.to_string())?;
    }
    Ok(Job { rx, counters, cancel })
}

#[allow(clippy::too_many_arguments)]
fn walk(
    root: &Path,
    hidden: bool,
    include: &GlobList,
    exclude: &GlobList,
    out: &SyncSender<PathBuf>,
    c: &Counters,
    cancel: &AtomicBool,
) {
    // a single file as the "folder"
    if root.is_file() {
        let _ = out.send(root.to_path_buf());
        return;
    }
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            c.skipped_error.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        c.dirs.fetch_add(1, Ordering::Relaxed);
        let mut dirs = vec![];
        for e in rd.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if !hidden && name.starts_with('.') {
                continue;
            }
            let rel_path = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if exclude.matches(&name, &rel_path) {
                    continue;
                }
                dirs.push((e.path(), rel_path));
            } else if ft.is_file() || (ft.is_symlink() && e.path().is_file()) {
                if exclude.matches(&name, &rel_path) {
                    continue;
                }
                if !include.is_empty() && !include.matches(&name, &rel_path) {
                    continue;
                }
                let p = e.path();
                if out.send(p).is_err() {
                    return;
                }
            }
            // symlinks to folders and special files are not followed
        }
        // walk the folders in name order (the stack pops the last first)
        dirs.sort_by(|a, b| b.1.cmp(&a.1));
        stack.extend(dirs);
    }
}

/// What a file's text is: decoded, line breaks as `\n`, and how to write it back.
pub struct Text {
    pub text: String,
    pub encoding: Encoding,
    pub eol: LineEnding,
    pub mixed_eol: bool,
    pub stamp: Stamp,
    pub binary: bool,
}

/// Read and decode a whole file (the caller checked its size). Not valid in the detected
/// encoding: read as Windows-1252, as the editor's loader does.
pub fn read_text(path: &Path) -> io::Result<Text> {
    let (bytes, stamp) = read_bytes(path)?;
    decode(&bytes, stamp)
}

const MAX_FILE_BYTES: u64 = 256 << 20;

fn read_bytes(path: &Path) -> io::Result<(Vec<u8>, Stamp)> {
    let (f, meta) = loader::open_regular(path)?;
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(64 << 20));
    // (a file that says it is empty and streams, such as one under /proc, is cut off)
    f.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "too big"));
    }
    Ok((bytes, Stamp::from_meta(&meta)))
}

fn decode(bytes: &[u8], stamp: Stamp) -> io::Result<Text> {
    let sample = &bytes[..bytes.len().min(64 * 1024)];
    let detected = encoding::detect(sample, bytes.len() <= 64 * 1024);
    let binary = encoding::looks_binary(sample, detected);
    // `keep`: the `\r` characters stay in the text (mixed endings, binary, not valid in its encoding),
    // so that writing the text back writes the same bytes
    let decode = |enc: Encoding, keep: bool| -> Result<(String, EolNormalizer), encoding::Malformed> {
        let mut dec = Decoder::new(enc);
        let mut raw = String::new();
        dec.decode(bytes, true, &mut raw)?;
        let mut norm = EolNormalizer::default();
        if keep {
            norm.count_only(&raw);
            let mut sink = String::new();
            norm.finish(&mut sink);
            return Ok((raw, norm));
        }
        let mut out = String::with_capacity(raw.len());
        norm.push(&raw, &mut out);
        norm.finish(&mut out);
        Ok((out, norm))
    };
    let (enc, (text, norm), mut keep) = match decode(detected, binary) {
        Ok(r) => (detected, r, binary),
        Err(_) => {
            (Encoding::WIN1252, decode(Encoding::WIN1252, true).map_err(|_| io::Error::other("cannot decode"))?, true)
        }
    };
    let mut text = text;
    let mut norm = norm;
    if !keep && norm.counts.mixed() {
        keep = true;
        (text, norm) = decode(enc, true).map_err(|_| io::Error::other("cannot decode"))?;
    }
    Ok(Text {
        text,
        encoding: enc,
        eol: if keep { LineEnding::Lf } else { norm.counts.dominant() },
        mixed_eol: norm.counts.mixed(),
        stamp,
        binary,
    })
}

fn search_file(
    path: &Path,
    re: &Regex,
    buffers: &HashMap<PathBuf, Rope>,
    max: u64,
    cap: usize,
    c: &Counters,
) -> Option<FileHits> {
    let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(rope) = buffers.get(&canon) {
        c.files_searched.fetch_add(1, Ordering::Relaxed);
        let text = rope.to_string();
        c.bytes.fetch_add(text.len() as u64, Ordering::Relaxed);
        let stamp = Stamp::of(&canon).unwrap_or_default();
        return scan(&text, re, cap).map(|(hits, truncated)| FileHits {
            path: canon,
            stamp,
            hits,
            truncated,
            from_buffer: true,
        });
    }
    let meta = fs::metadata(path).ok()?;
    if meta.len() > max {
        c.skipped_large.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    // a cheap look at the start first: a binary file is not read any further
    {
        let mut f = loader::open_regular(path).ok().map(|x| x.0).or_else(|| {
            c.skipped_error.fetch_add(1, Ordering::Relaxed);
            None
        })?;
        let mut head = vec![0u8; 8192.min(meta.len() as usize)];
        f.read_exact(&mut head).ok()?;
        let enc = encoding::detect(&head, meta.len() <= 8192);
        if encoding::looks_binary(&head, enc) {
            c.skipped_binary.fetch_add(1, Ordering::Relaxed);
            return None;
        }
    }
    let (bytes, stamp) = match read_bytes(path) {
        Ok(r) => r,
        Err(_) => {
            c.skipped_error.fetch_add(1, Ordering::Relaxed);
            return None;
        }
    };
    c.files_searched.fetch_add(1, Ordering::Relaxed);
    c.bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
    // the common case: plain UTF-8 with LF breaks is searched where it lies, with no copy
    if !bytes.starts_with(&[0xEF, 0xBB, 0xBF])
        && !bytes.starts_with(&[0xFF, 0xFE])
        && !bytes.starts_with(&[0xFE, 0xFF])
        && memchr::memchr2(b'\r', 0, &bytes).is_none()
        && let Ok(text) = std::str::from_utf8(&bytes)
    {
        return scan(text, re, cap).map(|(hits, truncated)| FileHits {
            path: canon,
            stamp,
            hits,
            truncated,
            from_buffer: false,
        });
    }
    let t = match decode(&bytes, stamp) {
        Ok(t) => t,
        Err(_) => {
            c.skipped_error.fetch_add(1, Ordering::Relaxed);
            return None;
        }
    };
    if t.binary {
        c.skipped_binary.fetch_add(1, Ordering::Relaxed);
        c.files_searched.fetch_sub(1, Ordering::Relaxed);
        return None;
    }
    scan(&t.text, re, cap).map(|(hits, truncated)| FileHits {
        path: canon,
        stamp: t.stamp,
        hits,
        truncated,
        from_buffer: false,
    })
}

const PREVIEW_BEFORE: usize = 80;
const PREVIEW_AFTER: usize = 160;

/// All matches in a text, with their lines. `None` when there is none.
pub fn scan(text: &str, re: &Regex, cap: usize) -> Option<(Vec<Hit>, bool)> {
    let mut hits: Vec<Hit> = vec![];
    let mut line = 0usize;
    let mut line_start = 0usize;
    let mut counted_to = 0usize;
    let mut truncated = false;
    for m in re.find_iter(text) {
        if m.is_empty() {
            continue;
        }
        if hits.len() >= cap {
            truncated = true;
            break;
        }
        // advance the line counter to the match
        let seg = &text.as_bytes()[counted_to..m.start()];
        let n = memchr::memchr_iter(b'\n', seg).count();
        if n > 0 {
            line += n;
            line_start = counted_to + memchr::memrchr(b'\n', seg).unwrap() + 1;
        }
        counted_to = m.start();
        let line_end =
            memchr::memchr(b'\n', &text.as_bytes()[m.start()..]).map(|i| m.start() + i).unwrap_or(text.len());
        let before = &text[line_start..m.start()];
        let col = before.chars().count();
        // the visible part of the line
        let cut_start = if col > PREVIEW_BEFORE {
            before.char_indices().nth(col - PREVIEW_BEFORE).map(|(i, _)| line_start + i).unwrap_or(line_start)
        } else {
            line_start
        };
        let m_end_in_line = m.end().min(line_end);
        let after = &text[m_end_in_line..line_end];
        let cut_end = if after.chars().count() > PREVIEW_AFTER {
            after.char_indices().nth(PREVIEW_AFTER).map(|(i, _)| m_end_in_line + i).unwrap_or(line_end)
        } else {
            line_end
        };
        let preview = text[cut_start..cut_end].trim_end_matches('\r').to_string();
        let a = text[cut_start..m.start()].chars().count();
        let b = a + text[m.start()..m_end_in_line].chars().count();
        hits.push(Hit { line, col, start: m.start(), end: m.end(), preview, pm: a..b });
    }
    if hits.is_empty() { None } else { Some((hits, truncated)) }
}

// ------------------------------------------------------------------ replace

/// What to replace in one file: the hits that stay checked.
#[derive(Clone, Debug)]
pub struct FilePlan {
    pub path: PathBuf,
    pub stamp: Stamp,
    /// Byte ranges of the chosen hits (as found).
    pub hits: Vec<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Replaced(usize),
    /// Replaced, but the journal line could not be written: there is no undo for this file.
    ReplacedNoUndo(usize, String),
    /// The file is not what was searched (changed since).
    Changed,
    Skipped(SkipReason),
    /// The reason is the system's own text (shown as data).
    Failed(String),
    /// No safety copy could be made (the system's text): the file was not touched.
    NoSafetyCopy(String),
    /// The undo journal could not be written (the system's text): the file was not touched.
    NoJournal(String),
}

/// Why a file was left alone by a replace (the window turns each into a text of the chosen language).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    OutsideLink,
    Binary,
    MixedEol,
    ReadOnly,
}

/// The replacements of the chosen hits as edits over byte ranges (ascending), each hit
/// checked against the text again; the number of hits that no longer match is the second value.
pub fn replacement_edits(
    text: &str,
    hits: &[Range<usize>],
    re: &Regex,
    template: &str,
    expand: bool,
) -> (Vec<(Range<usize>, String)>, usize) {
    let mut sorted: Vec<&Range<usize>> = hits.iter().collect();
    sorted.sort_by_key(|r| r.start);
    let mut out = Vec::with_capacity(sorted.len());
    let (mut at, mut stale) = (0usize, 0usize);
    for h in sorted {
        if h.start < at || h.end > text.len() || !text.is_char_boundary(h.start) || !text.is_char_boundary(h.end) {
            stale += 1;
            continue;
        }
        let Some(caps) = re
            .captures_at(text, h.start)
            .filter(|c| c.get(0).is_some_and(|g| g.start() == h.start && g.end() == h.end))
        else {
            stale += 1;
            continue;
        };
        let mut r = String::new();
        if expand {
            caps.expand(template, &mut r);
        } else {
            r.push_str(template);
        }
        out.push((h.clone(), r));
        at = h.end;
    }
    (out, stale)
}

/// The text with the chosen hits replaced: (new text, replaced, stale).
pub fn replace_in_text(
    text: &str,
    hits: &[Range<usize>],
    re: &Regex,
    template: &str,
    expand: bool,
) -> (String, usize, usize) {
    let (edits, stale) = replacement_edits(text, hits, re, template, expand);
    let mut out = String::with_capacity(text.len());
    let mut at = 0usize;
    for (r, t) in &edits {
        out.push_str(&text[at..r.start]);
        out.push_str(t);
        at = r.end;
    }
    out.push_str(&text[at..]);
    (out, edits.len(), stale)
}

/// What a replace over many files takes care of.
#[derive(Clone, Debug, Default)]
pub struct Safety {
    /// The folder that was searched: a symlink that leads out of it is not written through.
    pub root: Option<PathBuf>,
    /// The journal of this replace: the old content of every changed file is copied here first,
    /// and `journal.jsonl` says which copy belongs to which file (see [`undo_replace`]).
    pub backup_dir: Option<PathBuf>,
}

/// One changed file in `journal.jsonl`.
#[derive(Serialize, Deserialize)]
struct JournalEntry {
    path: crate::instance::WirePath,
    /// The name of the copy of the old content, in the journal folder.
    copy: String,
    /// Hash of the old content (the copy) and of the content this replace wrote.
    before: u64,
    after: u64,
    /// Written before the file is: `after` is not known yet (a kill between the two leaves only this).
    #[serde(default)]
    pending: bool,
}

const JOURNAL: &str = "journal.jsonl";

/// Copy the file as it is to `dir/<n>-<name>` (private); returns the copy's name.
fn keep_copy(dir: &Path, path: &Path) -> io::Result<String> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let name: String = name.chars().map(|c| if c.is_control() || c == '/' || c == '\\' { '_' } else { c }).collect();
    for n in 0..100_000u32 {
        let copy = format!("{n}-{name}");
        let mut o = fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        match o.open(dir.join(&copy)) {
            Ok(mut f) => {
                let r = File::open(path).and_then(|mut src| io::copy(&mut src, &mut f)).and_then(|_| f.sync_all());
                if let Err(e) = r {
                    // (no partial copy stays behind)
                    drop(f);
                    let _ = fs::remove_file(dir.join(&copy));
                    return Err(e);
                }
                return Ok(copy);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free name for the copy"))
}

/// Note a file in the journal. Called twice per file: with `after: None` BEFORE the file is
/// written (so a replace whose journal cannot be written never runs), and with the hash of
/// what was written once it is.
fn journal_add(dir: &Path, path: &Path, copy: &str, after: Option<u64>) -> io::Result<()> {
    let before = loader::hash_file(&dir.join(copy)).ok_or_else(|| io::Error::other("copy unreadable"))?;
    let (after, pending) = match after {
        Some(a) => (a, false),
        None => (0, true),
    };
    let e = JournalEntry { path: crate::instance::WirePath::of(path), copy: copy.to_owned(), before, after, pending };
    let mut line = serde_json::to_vec(&e).map_err(io::Error::other)?;
    line.push(b'\n');
    let mut idx = fs::OpenOptions::new().append(true).create(true).open(dir.join(JOURNAL))?;
    idx.write_all(&line)?;
    idx.sync_all()
}

/// What undoing a replace did to one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Undone {
    Restored,
    /// Already the old content.
    Same,
    /// The file is not what the replace wrote (edited since): not restored unless forced.
    Changed,
    Missing,
    Failed(String),
}

fn restore_file(copy: &Path, path: &Path) -> io::Result<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let meta = fs::metadata(&target).ok();
    #[cfg(unix)]
    let linked = {
        use std::os::unix::fs::MetadataExt;
        meta.as_ref().is_some_and(|m| m.nlink() > 1)
    };
    #[cfg(not(unix))]
    let linked = false;
    if linked || meta.is_none() {
        // (a hard-linked file keeps its links: written in place; a missing one is made again)
        let mut out = fs::OpenOptions::new().write(true).create(true).truncate(true).open(&target)?;
        io::copy(&mut File::open(copy)?, &mut out)?;
        return out.sync_all();
    }
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = target.with_file_name(format!(".{name}.axn-undo{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let r = (|| {
        let mut o = fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut out = o.open(&tmp)?;
        io::copy(&mut File::open(copy)?, &mut out)?;
        if let Some(m) = &meta {
            let _ = fs::set_permissions(&tmp, m.permissions());
        }
        out.sync_all()?;
        drop(out);
        fs::rename(&tmp, &target)
    })();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

/// Is the (shorter) file the first bytes of `copy`?
fn is_prefix_of(file: &Path, copy: &Path) -> bool {
    use std::io::Read;
    let (Ok(mut a), Ok(mut b)) = (File::open(file), File::open(copy)) else { return false };
    let (Ok(la), Ok(lb)) = (a.metadata().map(|m| m.len()), b.metadata().map(|m| m.len())) else { return false };
    if la >= lb {
        return false;
    }
    let (mut x, mut y) = ([0u8; 1 << 16], [0u8; 1 << 16]);
    loop {
        let n = match a.read(&mut x) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if n == 0 {
            return true;
        }
        if b.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
            return false;
        }
    }
}

/// Put the old content back into every file of the replace journalled in `dir`, newest first.
/// A file is only restored if it is still what the replace wrote (hash); one that was edited
/// since is reported as [`Undone::Changed`] and left alone, unless `force`.
pub fn undo_replace(dir: &Path, force: bool) -> Vec<(PathBuf, Undone)> {
    let Ok(text) = fs::read(dir.join(JOURNAL)) else { return vec![] };
    let mut entries: Vec<(PathBuf, JournalEntry)> = vec![];
    for l in text.split(|b| *b == b'\n') {
        let Some((p, e)) = serde_json::from_slice::<JournalEntry>(l).ok().and_then(|e| Some((e.path.to_path()?, e)))
        else {
            continue;
        };
        // (the line written after the save replaces the one written before it)
        match entries.iter_mut().find(|(_, o)| o.copy == e.copy) {
            Some(slot) => *slot = (p, e),
            None => entries.push((p, e)),
        }
    }
    let mut out = vec![];
    for (path, e) in entries.into_iter().rev() {
        let copy = dir.join(&e.copy);
        let now = loader::hash_file(&path);
        let r = if loader::hash_file(&copy) != Some(e.before) {
            Undone::Failed("the saved old version is damaged".into())
        } else if now == Some(e.before) {
            Undone::Same
        } else if now.is_none() && !force {
            Undone::Missing
        } else if now.is_some() && is_prefix_of(&path, &copy) && !force {
            // (an in-place restore that was cut short: what is there is the start of the old copy)
            match restore_file(&copy, &path) {
                Ok(()) => Undone::Restored,
                Err(err) => Undone::Failed(err.to_string()),
            }
        } else if now.is_some() && (e.pending || now != Some(e.after)) && !force {
            Undone::Changed
        } else {
            match restore_file(&copy, &path) {
                Ok(()) => Undone::Restored,
                Err(err) => Undone::Failed(err.to_string()),
            }
        };
        out.push((path, r));
    }
    out
}

/// Delete journals older than `max_age`, then the oldest ones until the rest is under
/// `max_bytes`; never `keep` (the one being written). Folders that are not journals' are left.
pub fn prune_journals(parent: &Path, keep: Option<&Path>, max_age: Duration, max_bytes: u64) {
    let Ok(rd) = fs::read_dir(parent) else { return };
    let mut all: Vec<(SystemTime, u64, PathBuf)> = vec![];
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_dir() || Some(p.as_path()) == keep {
            continue;
        }
        let size = fs::read_dir(&p)
            .map(|r| r.flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum::<u64>())
            .unwrap_or(0);
        let when = e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        all.push((when, size, p));
    }
    all.sort();
    let now = SystemTime::now();
    let mut total: u64 = all.iter().map(|a| a.1).sum();
    for (when, size, p) in all {
        let old = now.duration_since(when).is_ok_and(|a| a > max_age);
        if old || total > max_bytes {
            if fs::remove_dir_all(&p).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}

/// Replace the planned hits in one file on disk.
pub fn replace_in_file(plan: &FilePlan, re: &Regex, template: &str, expand: bool, safety: &Safety) -> Outcome {
    if let Some(root) = &safety.root {
        // (a symlink to a file elsewhere is somebody else's file: a replace under a folder stays under it)
        let linked = fs::symlink_metadata(&plan.path).is_ok_and(|m| m.file_type().is_symlink());
        if linked {
            let inside = match (fs::canonicalize(&plan.path), fs::canonicalize(root)) {
                (Ok(p), Ok(r)) => p.starts_with(r),
                _ => false,
            };
            if !inside {
                return Outcome::Skipped(SkipReason::OutsideLink);
            }
        }
    }
    let now = match Stamp::of(&plan.path) {
        Ok(s) => s,
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    if now != plan.stamp {
        return Outcome::Changed;
    }
    // (of the bytes as they are now, before they are read: a write from here on is seen by the save)
    let Some(hash) = loader::hash_file(&plan.path) else { return Outcome::Failed("cannot be read".into()) };
    let t = match read_text(&plan.path) {
        Ok(t) => t,
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    if t.binary {
        return Outcome::Skipped(SkipReason::Binary);
    }
    if t.mixed_eol {
        return Outcome::Skipped(SkipReason::MixedEol);
    }
    let (new, done, stale) = replace_in_text(&t.text, &plan.hits, re, template, expand);
    if done == 0 {
        return if stale > 0 { Outcome::Changed } else { Outcome::Replaced(0) };
    }
    let rope = Rope::from_str(&new);
    let mut copy = None;
    if let Some(dir) = &safety.backup_dir {
        copy = match keep_copy(dir, &plan.path) {
            Ok(c) => Some(c),
            Err(e) => return Outcome::NoSafetyCopy(e.to_string()),
        };
        // (the journal first: with no way to undo, the file is not touched)
        if let Some(c) = &copy {
            if let Err(e) = journal_add(dir, &plan.path, c, None) {
                let _ = fs::remove_file(dir.join(c));
                return Outcome::NoJournal(e.to_string());
            }
        }
    }
    let expect = Some(loader::Expect { stamp: plan.stamp, hash });
    let opts = loader::SaveOpts { overwrite_readonly: false, expect };
    match loader::save_checked(&rope, &plan.path, t.encoding, t.eol, &Progress::default(), opts) {
        Ok(saved) => {
            if let (Some(dir), Some(c)) = (&safety.backup_dir, &copy) {
                let after = loader::hash_file(&plan.path).unwrap_or(saved.hash);
                if let Err(e) = journal_add(dir, &plan.path, c, Some(after)) {
                    log::warn!("replace journal: {}", crate::sys::esc(&e));
                    return Outcome::ReplacedNoUndo(done, e.to_string());
                }
            }
            Outcome::Replaced(done)
        }
        Err(e) if loader::is_read_only_file(&e) => Outcome::Skipped(SkipReason::ReadOnly),
        Err(e) if loader::is_changed_on_disk(&e) => Outcome::Changed,
        Err(e) => Outcome::Failed(e.to_string()),
    }
}

/// A running replace over many files, on its own thread.
pub struct ReplaceJob {
    pub rx: Receiver<(PathBuf, Outcome)>,
    pub cancel: Arc<AtomicBool>,
    pub total: usize,
    pub done: Arc<AtomicU64>,
}

impl Drop for ReplaceJob {
    fn drop(&mut self) {
        // (a started file is finished; no new one starts)
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn start_replace(
    plans: Vec<FilePlan>,
    search: Options,
    template: String,
    safety: Safety,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Result<ReplaceJob, String> {
    let re = search.compile()?;
    let expand = search.regex;
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicU64::new(0));
    let total = plans.len();
    let (k, d) = (cancel.clone(), done.clone());
    std::thread::Builder::new()
        .name("axn-replace-files".into())
        .spawn(move || {
            // (old journals go: older than 30 days, or the oldest beyond 2 GiB)
            if let Some(dir) = &safety.backup_dir {
                if let Some(parent) = dir.parent() {
                    prune_journals(parent, Some(dir), Duration::from_secs(30 * 24 * 3600), 2 << 30);
                }
            }
            for p in plans {
                if k.load(Ordering::Relaxed) {
                    break;
                }
                let o = replace_in_file(&p, &re, &template, expand, &safety);
                d.fetch_add(1, Ordering::Relaxed);
                if tx.send((p.path, o)).is_err() {
                    break;
                }
                wake();
            }
            wake();
        })
        .map_err(|e| e.to_string())?;
    Ok(ReplaceJob { rx, cancel, total, done })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("axn-fif-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn run(opts: FifOptions, buffers: HashMap<PathBuf, Rope>) -> (Vec<FileHits>, Arc<Counters>) {
        let job = start(opts, Arc::new(buffers), Arc::new(|| {})).unwrap();
        let start = Instant::now();
        let mut out = vec![];
        while !job.counters.done.load(Ordering::Relaxed) {
            while let Ok(h) = job.rx.try_recv() {
                out.push(h);
            }
            assert!(start.elapsed() < Duration::from_secs(60), "find in files timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
        while let Ok(h) = job.rx.try_recv() {
            out.push(h);
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        (out, job.counters.clone())
    }

    fn so(p: &str) -> Options {
        Options { pattern: p.into(), regex: false, case_sensitive: true, whole_word: false }
    }

    #[test]
    fn scan_gives_lines_columns_and_previews() {
        let re = so("needle").compile().unwrap();
        let (h, t) = scan("one\ntwo needle x\n\nnéedle needle", &re, 10).unwrap();
        assert!(!t);
        assert_eq!(h.len(), 2);
        assert_eq!((h[0].line, h[0].col), (1, 4));
        assert_eq!(h[0].preview, "two needle x");
        assert_eq!(h[0].pm, 4..10);
        assert_eq!((h[1].line, h[1].col), (3, 7));
        assert!(scan("nothing", &re, 10).is_none());
        let (h, t) = scan(&"needle ".repeat(10), &re, 3).unwrap();
        assert!(t && h.len() == 3);
        // a long line is cut around the match
        let long = format!("{}needle{}", "a".repeat(500), "b".repeat(500));
        let (h, _) = scan(&long, &re, 3).unwrap();
        assert!(h[0].preview.chars().count() < 260);
        assert_eq!(&h[0].preview.chars().skip(h[0].pm.start).take(6).collect::<String>(), "needle");
    }

    #[test]
    fn replace_in_files_keeps_copies_and_leaves_links_and_read_only_files_alone() {
        // review D11
        let d = tmp("safety");
        let (root, other) = (d.join("root"), d.join("elsewhere"));
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&other).unwrap();
        let plan = |p: &Path| FilePlan { path: p.to_path_buf(), stamp: Stamp::of(p).unwrap(), hits: vec![0..3] };
        let re = so("old").compile().unwrap();
        let safety = Safety { root: Some(root.clone()), backup_dir: Some(d.join("backups/1")) };
        // a normal file: replaced, and the old content is kept
        let a = root.join("a.txt");
        fs::write(&a, "old text").unwrap();
        assert_eq!(replace_in_file(&plan(&a), &re, "new", false, &safety), Outcome::Replaced(1));
        assert_eq!(fs::read_to_string(&a).unwrap(), "new text");
        let kept: Vec<_> = fs::read_dir(d.join("backups/1")).unwrap().flatten().collect();
        assert_eq!(kept.len(), 2, "one copy and the journal");
        assert!(fs::read_to_string(d.join("backups/1/journal.jsonl")).unwrap().contains("a.txt"));
        assert_eq!(fs::read_to_string(d.join("backups/1/0-a.txt")).unwrap(), "old text");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // a link to a file outside the folder
            let out = other.join("secret.txt");
            fs::write(&out, "old secret").unwrap();
            let link = root.join("link.txt");
            std::os::unix::fs::symlink(&out, &link).unwrap();
            let o = replace_in_file(&plan(&link), &re, "new", false, &safety);
            assert!(matches!(o, Outcome::Skipped(_)), "{o:?}");
            assert_eq!(fs::read_to_string(&out).unwrap(), "old secret");
            // a read-only file is not overwritten
            let ro = root.join("ro.txt");
            fs::write(&ro, "old ro").unwrap();
            fs::set_permissions(&ro, fs::Permissions::from_mode(0o444)).unwrap();
            let o = replace_in_file(&plan(&ro), &re, "new", false, &safety);
            if fs::OpenOptions::new().write(true).open(&ro).is_err() {
                assert!(matches!(o, Outcome::Skipped(_)), "{o:?}");
                assert_eq!(fs::read_to_string(&ro).unwrap(), "old ro");
            }
        }
        let _ = fs::remove_dir_all(&d);
    }

    fn journalled_replace(d: &Path, files: &[(&str, &str)]) -> (PathBuf, Vec<PathBuf>) {
        let root = d.join("root");
        fs::create_dir_all(&root).unwrap();
        let jd = d.join("journal/1");
        let safety = Safety { root: Some(root.clone()), backup_dir: Some(jd.clone()) };
        let re = so("old").compile().unwrap();
        let mut paths = vec![];
        for (n, t) in files {
            let p = root.join(n);
            fs::write(&p, t).unwrap();
            let plan = FilePlan { path: p.clone(), stamp: Stamp::of(&p).unwrap(), hits: vec![0..3] };
            assert_eq!(replace_in_file(&plan, &re, "new", false, &safety), Outcome::Replaced(1));
            paths.push(p);
        }
        (jd, paths)
    }

    #[test]
    fn undo_puts_the_old_bytes_back_only_where_nothing_changed_since() {
        let d = tmp("undo");
        let (jd, p) = journalled_replace(&d, &[("a.txt", "old a\r\n"), ("b.txt", "old b"), ("c.txt", "old c")]);
        assert_eq!(fs::read_to_string(&p[0]).unwrap(), "new a\r\n");
        // b was edited after the replace, c was removed
        fs::write(&p[1], "new b, and my own edit").unwrap();
        fs::remove_file(&p[2]).unwrap();
        let r = undo_replace(&jd, false);
        let get = |name: &str| r.iter().find(|(p, _)| p.ends_with(name)).unwrap().1.clone();
        assert_eq!(get("a.txt"), Undone::Restored);
        assert_eq!(get("b.txt"), Undone::Changed);
        assert_eq!(get("c.txt"), Undone::Missing);
        // (byte for byte, line endings included)
        assert_eq!(fs::read(&p[0]).unwrap(), b"old a\r\n");
        assert_eq!(fs::read_to_string(&p[1]).unwrap(), "new b, and my own edit");
        assert!(!p[2].exists());
        // asked again with force: the edited file goes back too
        let r = undo_replace(&jd, true);
        let get = |name: &str| r.iter().find(|(p, _)| p.ends_with(name)).unwrap().1.clone();
        assert_eq!(get("a.txt"), Undone::Same);
        assert_eq!(get("b.txt"), Undone::Restored);
        assert_eq!(fs::read_to_string(&p[1]).unwrap(), "old b");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn no_journal_no_replace_and_a_cut_short_restore_is_restorable() {
        let d = tmp("nojournal");
        let root = d.join("root");
        fs::create_dir_all(&root).unwrap();
        let jd = d.join("journal/1");
        // the journal file cannot be appended to (a folder is in its place)
        fs::create_dir_all(jd.join(JOURNAL)).unwrap();
        let safety = Safety { root: Some(root.clone()), backup_dir: Some(jd.clone()) };
        let re = so("old").compile().unwrap();
        let p = root.join("a.txt");
        fs::write(&p, "old a").unwrap();
        let plan = FilePlan { path: p.clone(), stamp: Stamp::of(&p).unwrap(), hits: vec![0..3] };
        let o = replace_in_file(&plan, &re, "new", false, &safety);
        assert!(matches!(o, Outcome::NoJournal(_)), "{o:?}");
        assert_eq!(fs::read_to_string(&p).unwrap(), "old a");
        // no partial copy is left in the journal folder
        assert_eq!(fs::read_dir(&jd).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&d);

        // a restore cut short (the file is the start of the old copy) is restored, not "edited since"
        let d = tmp("cutshort");
        let (jd, p) = journalled_replace(&d, &[("a.txt", "old a is long enough")]);
        fs::write(&p[0], "old a is").unwrap();
        assert_eq!(undo_replace(&jd, false)[0].1, Undone::Restored);
        assert_eq!(fs::read_to_string(&p[0]).unwrap(), "old a is long enough");
        // a pending line alone (killed between journal and save): edited-looking file waits for force
        let d2 = tmp("pending");
        let (jd2, p2) = journalled_replace(&d2, &[("b.txt", "old b")]);
        let text = fs::read_to_string(jd2.join(JOURNAL)).unwrap().replace("\"pending\":false", "\"pending\":true");
        fs::write(jd2.join(JOURNAL), text).unwrap();
        fs::write(&p2[0], "new b, edited").unwrap();
        assert_eq!(undo_replace(&jd2, false)[0].1, Undone::Changed);
        assert_eq!(undo_replace(&jd2, true)[0].1, Undone::Restored);
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_dir_all(&d2);
    }

    #[cfg(unix)]
    #[test]
    fn undo_keeps_the_mode_of_the_file() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("undomode");
        let (jd, p) = journalled_replace(&d, &[("x.sh", "old run\n")]);
        fs::set_permissions(&p[0], fs::Permissions::from_mode(0o750)).unwrap();
        assert_eq!(undo_replace(&jd, false)[0].1, Undone::Restored);
        assert_eq!(fs::metadata(&p[0]).unwrap().permissions().mode() & 0o777, 0o750);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_damaged_copy_is_never_put_back_and_a_path_with_a_newline_is_fine() {
        let d = tmp("undodamage");
        // (a newline and a tab in a file name are not valid on Windows: there the name has the underscores the
        // copy gets on Unix, with the same checks of the journal)
        #[cfg(unix)]
        const ODD: &str = "we\nird\tname.txt";
        #[cfg(not(unix))]
        const ODD: &str = "we_ird_name.txt";
        let (jd, p) = journalled_replace(&d, &[(ODD, "old x"), ("ok.txt", "old y")]);
        fs::write(jd.join("0-we_ird_name.txt"), "tampered").unwrap();
        let r = undo_replace(&jd, true);
        assert!(matches!(r.iter().find(|(q, _)| *q == p[0]).unwrap().1, Undone::Failed(_)));
        assert_eq!(fs::read_to_string(&p[0]).unwrap(), "new x");
        assert_eq!(r.iter().find(|(q, _)| *q == p[1]).unwrap().1, Undone::Restored);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn old_and_oversized_journals_are_pruned_but_not_the_current_one() {
        let d = tmp("prune");
        for n in ["1", "2", "3"] {
            fs::create_dir_all(d.join(n)).unwrap();
            fs::write(d.join(n).join("f"), vec![0u8; 100]).unwrap();
            std::thread::sleep(Duration::from_millis(15));
        }
        // under the size and not old: everything stays
        prune_journals(&d, Some(&d.join("3")), Duration::from_secs(3600), 1000);
        assert!(d.join("1").exists() && d.join("2").exists());
        // a size bound of 50: the oldest go, the current one stays
        prune_journals(&d, Some(&d.join("3")), Duration::from_secs(3600), 50);
        assert!(!d.join("1").exists() && !d.join("2").exists() && d.join("3").exists());
        // an age bound
        std::thread::sleep(Duration::from_millis(20));
        prune_journals(&d, None, Duration::from_millis(5), u64::MAX);
        assert!(!d.join("3").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn walks_filters_and_skips() {
        let d = tmp("walk");
        fs::create_dir_all(d.join("src/deep")).unwrap();
        fs::create_dir_all(d.join("target")).unwrap();
        fs::create_dir_all(d.join(".git")).unwrap();
        fs::write(d.join("src/a.rs"), "fn needle() {}\n").unwrap();
        fs::write(d.join("src/deep/b.txt"), "a needle\r\nb needle\r\n").unwrap();
        fs::write(d.join("target/c.rs"), "needle\n").unwrap();
        fs::write(d.join(".git/config"), "needle\n").unwrap();
        fs::write(d.join("bin.dat"), b"needle\0\0\0binary").unwrap();
        fs::write(d.join("big.txt"), "needle ".repeat(1000)).unwrap();
        fs::write(d.join("latin.txt"), b"caf\xe9 needle\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&d, d.join("src/loop")).unwrap();
        let mut o = FifOptions::new(d.clone(), so("needle"));
        o.max_file_bytes = 5000;
        let (r, c) = run(o.clone(), HashMap::new());
        let names: Vec<String> = r
            .iter()
            .map(|h| {
                // (the OS spelling of a path is src\a.rs on Windows: compared with / on every platform)
                let rel = h.path.strip_prefix(fs::canonicalize(&d).unwrap()).unwrap();
                rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
            })
            .collect();
        assert_eq!(names, ["latin.txt", "src/a.rs", "src/deep/b.txt"], "{names:?}");
        assert_eq!(c.skipped_binary.load(Ordering::Relaxed), 1);
        assert_eq!(c.skipped_large.load(Ordering::Relaxed), 1);
        let crlf = r.iter().find(|h| h.path.ends_with("b.txt")).unwrap();
        assert_eq!(crlf.hits.len(), 2);
        assert_eq!(crlf.hits[1].line, 1);
        assert_eq!(crlf.hits[1].preview, "b needle");
        // include / exclude / hidden
        let mut o2 = o.clone();
        o2.include = "*.rs".into();
        o2.exclude = String::new();
        o2.hidden = false;
        let (r, _) = run(o2.clone(), HashMap::new());
        assert_eq!(r.len(), 2, "src/a.rs and target/c.rs");
        o2.hidden = true;
        o2.include = "config".into();
        let (r, _) = run(o2, HashMap::new());
        assert_eq!(r.len(), 1);
        // open buffers win over the disk
        let canon = fs::canonicalize(d.join("src/a.rs")).unwrap();
        let mut b = HashMap::new();
        b.insert(canon, Rope::from_str("changed\nneedle needle\n"));
        let mut o3 = o.clone();
        o3.include = "a.rs".into();
        let (r, _) = run(o3, b);
        assert!(r[0].from_buffer);
        assert_eq!(r[0].hits.len(), 2);
        assert_eq!(r[0].hits[0].line, 1);
        // cancel
        let job = start(o, Arc::new(HashMap::new()), Arc::new(|| {})).unwrap();
        job.cancel.store(true, Ordering::Relaxed);
        let t = Instant::now();
        while !job.counters.done.load(Ordering::Relaxed) {
            assert!(t.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn replace_keeps_encoding_eol_and_checks_hits() {
        let d = tmp("repl");
        let p = d.join("a.txt");
        fs::write(&p, b"caf\xe9 old\r\nold again\r\n").unwrap();
        let re = so("old").compile().unwrap();
        let t = read_text(&p).unwrap();
        assert_eq!(t.encoding, Encoding::WIN1252);
        assert_eq!(t.eol, LineEnding::CrLf);
        let (h, _) = scan(&t.text, &re, 10).unwrap();
        let plan = FilePlan { path: p.clone(), stamp: t.stamp, hits: vec![h[0].start..h[0].end] };
        assert_eq!(replace_in_file(&plan, &re, "new", false, &Safety::default()), Outcome::Replaced(1));
        assert_eq!(fs::read(&p).unwrap(), b"caf\xe9 new\r\nold again\r\n");
        // the file changed since the search: nothing is touched
        assert_eq!(replace_in_file(&plan, &re, "x", false, &Safety::default()), Outcome::Changed);
        // regex captures
        let re2 = Options { pattern: r"(\w+) again".into(), regex: true, case_sensitive: true, whole_word: false }
            .compile()
            .unwrap();
        let t = read_text(&p).unwrap();
        let (h, _) = scan(&t.text, &re2, 10).unwrap();
        let plan = FilePlan { path: p.clone(), stamp: t.stamp, hits: vec![h[0].start..h[0].end] };
        assert_eq!(replace_in_file(&plan, &re2, "${1}!", true, &Safety::default()), Outcome::Replaced(1));
        assert_eq!(fs::read(&p).unwrap(), b"caf\xe9 new\r\nold!\r\n");
        // mixed line endings are refused, not rewritten
        fs::write(&p, b"old\r\nold\n").unwrap();
        let t = read_text(&p).unwrap();
        let (h, _) = scan(&t.text, &re, 10).unwrap();
        let plan = FilePlan { path: p.clone(), stamp: t.stamp, hits: vec![h[0].start..h[0].end] };
        assert!(matches!(replace_in_file(&plan, &re, "x", false, &Safety::default()), Outcome::Skipped(_)));
        assert_eq!(fs::read(&p).unwrap(), b"old\r\nold\n");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn replace_job_runs_on_a_thread() {
        let d = tmp("job");
        let mut plans = vec![];
        let re = so("a").compile().unwrap();
        for i in 0..20 {
            let p = d.join(format!("{i}.txt"));
            fs::write(&p, "a b a\n").unwrap();
            let t = read_text(&p).unwrap();
            let (h, _) = scan(&t.text, &re, 10).unwrap();
            plans.push(FilePlan { path: p, stamp: t.stamp, hits: h.iter().map(|x| x.start..x.end).collect() });
        }
        let j = start_replace(plans, so("a"), "X".into(), Safety::default(), Arc::new(|| {})).unwrap();
        let mut n = 0;
        while n < 20 {
            let (_, o) = j.rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(o, Outcome::Replaced(2));
            n += 1;
        }
        assert_eq!(fs::read_to_string(d.join("3.txt")).unwrap(), "X b X\n");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_written_between_the_read_and_the_replace_is_left_as_it_is() {
        let d = tmp("between");
        let p = d.join("a.txt");
        fs::write(&p, "old a\n").unwrap();
        let plan = FilePlan { path: p.clone(), stamp: Stamp::of(&p).unwrap(), hits: vec![0..3] };
        let re = so("old").compile().unwrap();
        loader::TEST_BEFORE_REPLACE.with(|h| {
            *h.borrow_mut() = Some(Box::new(|t| fs::write(t, "another program's text\n").unwrap()));
        });
        let o = replace_in_file(&plan, &re, "new", false, &Safety::default());
        loader::TEST_BEFORE_REPLACE.with(|h| *h.borrow_mut() = None);
        assert!(matches!(o, Outcome::Changed), "{o:?}");
        assert_eq!(fs::read_to_string(&p).unwrap(), "another program's text\n");
    }
}
