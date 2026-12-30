//! A tab: one open document in one of its states (loading, text, huge read-only file).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axross_notepad_core::doc::{Document, Indent, Sel};
use axross_notepad_core::encoding::{Encoding, LineEnding};
use axross_notepad_core::fold::{Fold, Hidden};
use axross_notepad_core::fsops::FsOps;
use axross_notepad_core::highlight::{Highlighter, Span};
use axross_notepad_core::lang::Lang;
use axross_notepad_core::large::LargeFile;
use axross_notepad_core::loader::{self, Loaded, Progress, Stamp};
use axross_notepad_core::session::{Settings, TabState};

use crate::bg::Bg;

pub struct Tab {
    pub id: u64,
    pub title: String,
    pub path: Option<PathBuf>,
    pub body: Body,
    pub pinned: bool,
    /// An untitled tab started "here" (a folder argument): its dialogs begin in this folder.
    pub start_dir: Option<PathBuf>,
    /// Where to put the caret once the file has loaded: (line, column, length in chars).
    pub jump: Option<(usize, usize, usize)>,
}

impl Tab {
    /// The text this tab holds in memory: also while it is read again (a reload).
    pub fn held_text(&self) -> Option<&TextTab> {
        match &self.body {
            Body::Text(x) => Some(x),
            Body::Loading(l) => l.previous.as_deref(),
            _ => None,
        }
    }

    /// Whether the tab has text that is in no file (changed, or never saved) - also a tab that is
    /// still loading the stored text of the run before.
    pub fn unsaved(&self) -> bool {
        match (self.held_text(), &self.body) {
            (Some(x), _) => x.unsaved(self.path.as_deref()),
            (None, Body::Loading(l)) => l.restore.as_ref().is_some_and(|r| r.dirty),
            _ => false,
        }
    }
}

#[allow(clippy::large_enum_variant)] // (one per tab; a box would only add a hop)
pub enum Body {
    Loading(Loading),
    Text(Box<TextTab>),
    Large(Box<LargeTab>),
    /// Two texts side by side, with their differences.
    Diff(Box<crate::diff_view::DiffTab>),
    Failed(String),
}

pub struct Loading {
    pub progress: Arc<Progress>,
    pub job: Bg<io::Result<Opened>>,
    pub restore: Option<TabState>,
    /// A fresh open: a folder starts a new tab there. False for a reload or a file of the
    /// session, where a folder in the file's place is an error.
    pub start_here: bool,
    /// A reload: the text shown until now. It stays the tab's text until the new one is there, and
    /// comes back when the read fails or is cancelled.
    pub previous: Option<Box<TextTab>>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Notice {
    /// The file changed on disk and the buffer has edits.
    DiskChangedDirty,
    /// The file was deleted or is not readable any more.
    DiskGone,
    Binary,
    FellBack,
    MixedEol,
    /// A save found the file changed by someone else; nothing was written.
    SaveChanged,
    /// A save found the file read-only; nothing was written.
    SaveReadOnly,
    /// A save failed (the reason: our own text or the system's); stays until dismissed.
    SaveFailed(String),
    /// A file of the last session could not be read (the reason); its saved text is shown instead.
    RestoreFailed(String),
}

pub struct View {
    /// First visible line, fractional (own scrolling: files of billions of lines).
    pub top: f64,
    pub left_px: f32,
    pub reveal: bool,
    pub max_vcols: usize,
    pub want_focus: bool,
    pub dragging: bool,
    pub span_cache: Option<SpanCache>,
    /// A column (block) selection: the corners as (line, visual column), and the selections
    /// they made (the block is live only while the document's selections are these).
    pub block: Option<((usize, usize), (usize, usize))>,
    pub block_sels: Vec<Sel>,
    pub block_drag: bool,
    /// The text of the last copy that had no selection (a whole line): it pastes as a line.
    pub line_clip: Option<String>,
    /// A middle click is down: where, and the PRIMARY selection the window read at that moment.
    pub middle: Option<(egui::Pos2, Option<String>)>,
    /// The selection last offered as the PRIMARY selection.
    pub primary_sent: Option<Vec<Sel>>,
    /// Where the text was drawn last: the text area, one cell's width, a line's height (tests aim the mouse with it).
    pub last_geo: Option<(egui::Rect, f32, f32, egui::Rect)>,
    /// The text an input method is composing (not in the document until it is committed).
    pub preedit: String,
}

impl Default for View {
    fn default() -> View {
        View {
            top: 0.0,
            left_px: 0.0,
            reveal: true,
            max_vcols: 0,
            want_focus: true,
            dragging: false,
            span_cache: None,
            block: None,
            block_sels: vec![],
            block_drag: false,
            line_clip: None,
            middle: None,
            primary_sent: None,
            last_geo: None,
            preedit: String::new(),
        }
    }
}

pub struct SpanCache {
    pub key: (u64, u64, usize, usize, usize, i64),
    pub spans: Vec<Span>,
}

/// A big paste that goes in a slice a frame (one undo step at the end).
pub struct PasteJob {
    pub raw: String,
    pub pos: usize,
    pub marker: usize,
    pub cleaner: axross_notepad_core::clip::PasteCleaner,
    pub crlf: bool,
}

pub struct TextTab {
    pub doc: Document,
    pub paste_job: Option<PasteJob>,
    pub hl: Highlighter,
    pub encoding: Encoding,
    pub eol: LineEnding,
    pub mixed_eol: bool,
    pub stamp: Option<Stamp>,
    pub view: View,
    /// The second view of the same text (split view).
    pub view2: View,
    pub folds: Vec<Fold>,
    /// (highlighter generation, text version) the folds were computed for.
    pub folds_key: Option<(u64, u64)>,
    /// A caret that landed in a fold opens it, once the fold ranges are current.
    pub unfold_caret: bool,
    pub fold_job: Option<Bg<((u64, u64), Vec<Fold>)>>,
    pub hidden: Hidden,
    pub mini: crate::minimap_view::MiniMap,
    pub notices: Vec<Notice>,
    pub save: Option<Bg<io::Result<loader::Saved>>>,
    /// Hash of the bytes the file had when it was read or last written here.
    pub content_hash: u64,
    /// The line endings were kept as they are in the text (CR characters are part of it).
    pub raw_eol: bool,
    /// A save asked for while a sliced operation runs: done when it is over.
    pub queued_save: Option<Option<PathBuf>>,
    /// A save asked for while one runs: done again when it is over.
    pub resave: bool,
    /// The next save may overwrite a changed or read-only file (the user said so).
    pub force_overwrite: bool,
    pub save_progress: Arc<Progress>,
    /// `doc.version` of the last backup written.
    pub backup_version: u64,
    pub dirty_since: Option<Instant>,
    pub read_only: bool,
    pub pending_save: Option<(PathBuf, usize, u64, u64)>,
}

impl TextTab {
    pub fn new(doc: Document, lang: Option<Lang>, ctx: &egui::Context, s: &Settings) -> TextTab {
        let c = ctx.clone();
        let mut hl = Highlighter::new(move || c.request_repaint());
        hl.set_lang(lang);
        hl.sync(&doc.rope);
        let mut doc = doc;
        doc.indent = if s.use_tabs { Indent::Tab } else { Indent::Spaces(s.tab_width) };
        doc.auto_indent = s.auto_indent;
        TextTab {
            doc,
            paste_job: None,
            hl,
            encoding: Encoding::UTF8,
            eol: LineEnding::Lf,
            mixed_eol: false,
            stamp: None,
            view: View::default(),
            view2: View { want_focus: false, ..View::default() },
            folds: vec![],
            folds_key: None,
            unfold_caret: false,
            fold_job: None,
            hidden: Hidden::default(),
            mini: Default::default(),
            notices: vec![],
            save: None,
            content_hash: 0,
            raw_eol: false,
            queued_save: None,
            resave: false,
            force_overwrite: false,
            save_progress: Arc::new(Progress::default()),
            backup_version: 0,
            dirty_since: None,
            read_only: false,
            pending_save: None,
        }
    }

    /// Go on with an undo or redo that is done a slice at a time; true while it is not finished.
    pub fn keep_slicing(&mut self) -> bool {
        if !self.doc.slicing() {
            return false;
        }
        let done = self.doc.continue_slice(std::time::Duration::from_millis(8));
        if done {
            self.after_edit();
        }
        !done
    }

    /// After any edit: tell the highlighter, note the time, show the caret.
    pub fn after_edit(&mut self) {
        let edits = std::mem::take(&mut self.doc.ts_edits);
        self.hl.edited(&edits);
        self.hl.sync(&self.doc.rope);
        self.view.reveal = true;
        if self.doc.is_dirty() {
            self.dirty_since.get_or_insert_with(Instant::now);
        }
    }

    pub fn lang(&self) -> Option<Lang> {
        self.hl.lang()
    }

    /// Whether this text is in no file: changed, or typed into a tab that was never saved.
    pub fn unsaved(&self, path: Option<&Path>) -> bool {
        self.doc.is_dirty() || path.is_none() && self.doc.len_chars() > 0
    }

    /// Keep the fold ranges current: a worker computes them from the tree (or by indentation)
    /// whenever the text or the tree is newer than the ranges it last delivered.
    pub fn update_folds(&mut self, ctx: &egui::Context, tab_width: usize) {
        if let Some(j) = self.fold_job.as_mut() {
            if let Some((key, folds)) = j.poll() {
                self.fold_job = None;
                self.folds = folds;
                self.folds_key = Some(key);
            }
        }
        let key = (self.hl.generation, self.doc.version);
        if self.hl.lang().is_some() && self.hl.failed().is_none() {
            // the helper process computes the folds from the tree, with the spans
            if let Some(f) = self.hl.take_folds() {
                self.folds = f;
            }
            if self.hl.folds_in_sync() {
                self.folds_key = Some(key);
            }
        } else if self.fold_job.is_none() && self.folds_key != Some(key) && self.doc.line_count() <= 2_000_000 {
            // (no tree: by indentation; a text still being typed waits a moment: the next frame asks again)
            let rope = self.doc.rope.clone();
            self.fold_job = Some(Bg::spawn(ctx, "folds", move |cancel| {
                (key, axross_notepad_core::fold::compute(&rope, None, tab_width, cancel))
            }));
        }
        let lines: Vec<usize> =
            self.doc.anchors.folded.iter().map(|&p| self.doc.rope.char_to_line(p.min(self.doc.len_chars()))).collect();
        let mut lines = lines;
        lines.sort_unstable();
        lines.dedup();
        self.hidden = Hidden::new(&self.folds, &lines);
    }

    /// Do the fold ranges describe the text as it is now?
    pub fn folds_current(&self) -> bool {
        self.folds_key == Some((self.hl.generation, self.doc.version))
    }

    /// Fold or unfold the fold that starts at `line`.
    pub fn toggle_fold(&mut self, line: usize) {
        let p = self.doc.rope.line_to_char(line.min(self.doc.line_count() - 1));
        if let Some(i) = self.doc.anchors.folded.iter().position(|&x| x == p) {
            self.doc.anchors.folded.remove(i);
        } else if self.folds.binary_search_by_key(&line, |f| f.start).is_ok() {
            self.doc.anchors.folded.push(p);
            self.doc.anchors.folded.sort_unstable();
            // a caret inside what is folded now goes to the line that stays
            let f = self.folds[self.folds.binary_search_by_key(&line, |f| f.start).unwrap()];
            let end_of_line = p + self.doc.line_len(line);
            for s in &mut self.doc.sels {
                let (l, _) = (self.doc.rope.char_to_line(s.head.min(self.doc.rope.len_chars())), 0);
                if l > f.start && l <= f.hide_to {
                    s.head = end_of_line;
                    s.anchor = end_of_line;
                }
            }
        }
    }

    pub fn fold_all(&mut self) {
        let rope = &self.doc.rope;
        let mut v: Vec<usize> = self.folds.iter().map(|f| rope.line_to_char(f.start)).collect();
        v.sort_unstable();
        v.dedup();
        self.doc.anchors.folded = v;
        self.update_hidden_only();
        // a caret inside what is folded now goes to the line that stays
        let n = self.doc.len_chars();
        for i in 0..self.doc.sels.len() {
            let s = self.doc.sels[i];
            let l = self.doc.rope.char_to_line(s.head.min(n));
            if let Some(owner) = self.hidden.owner(l) {
                let at = self.doc.rope.line_to_char(owner) + self.doc.line_len(owner);
                self.doc.sels[i] = Sel::caret(at);
            }
        }
        self.doc.normalize();
    }

    pub fn unfold_all(&mut self) {
        self.doc.anchors.folded.clear();
    }

    /// Open every fold that hides `line`.
    pub fn reveal_line(&mut self, line: usize) {
        while let Some(owner) = self.hidden.owner(line) {
            let p = self.doc.rope.line_to_char(owner);
            self.doc.anchors.folded.retain(|&x| x != p);
            self.update_hidden_only();
        }
    }

    fn update_hidden_only(&mut self) {
        let mut lines: Vec<usize> =
            self.doc.anchors.folded.iter().map(|&p| self.doc.rope.char_to_line(p.min(self.doc.len_chars()))).collect();
        lines.sort_unstable();
        lines.dedup();
        self.hidden = Hidden::new(&self.folds, &lines);
    }

    pub fn set_lang(&mut self, l: Option<Lang>) {
        self.hl.set_lang(l);
        self.hl.sync(&self.doc.rope);
    }
}

/// A read-only view of a file too big to hold as text.
pub struct LargeTab {
    pub file: Arc<LargeFile>,
    pub top: f64,
    pub left_px: f32,
    pub fetcher: Fetcher,
    /// Last match, as byte offsets.
    pub found: Option<(u64, u64)>,
    pub max_vcols: usize,
    /// The file on disk is not the one this view was opened on (changed, replaced or gone).
    pub changed: bool,
}

impl LargeTab {
    pub fn open(path: &Path, ctx: &egui::Context) -> io::Result<LargeTab> {
        let file = Arc::new(LargeFile::open(path)?);
        let fetcher = Fetcher::new(file.clone(), ctx);
        Ok(LargeTab { file, top: 0.0, left_px: 0.0, fetcher, found: None, max_vcols: 0, changed: false })
    }
}

/// Reads the visible lines on a thread of its own; the window shows what has arrived.
pub struct Fetcher {
    shared: Arc<FetchShared>,
}

struct FetchShared {
    want: Mutex<Option<(u64, usize)>>,
    cv: std::sync::Condvar,
    have: Mutex<Option<(u64, Vec<String>)>>,
    stop: std::sync::atomic::AtomicBool,
}

impl Fetcher {
    fn new(lf: Arc<LargeFile>, ctx: &egui::Context) -> Fetcher {
        let shared = Arc::new(FetchShared {
            want: Mutex::new(None),
            cv: std::sync::Condvar::new(),
            have: Mutex::new(None),
            stop: Default::default(),
        });
        let (s2, ctx) = (shared.clone(), ctx.clone());
        std::thread::Builder::new()
            .name("axn-large-lines".into())
            .spawn(move || {
                crate::diag::register_thread();
                loop {
                    let w = {
                        let mut g = s2.want.lock().unwrap();
                        loop {
                            if s2.stop.load(Ordering::Relaxed) {
                                return;
                            }
                            if let Some(w) = g.take() {
                                break w;
                            }
                            g = s2.cv.wait(g).unwrap();
                        }
                    };
                    if let Ok(lines) = lf.read_lines(w.0, w.1) {
                        *s2.have.lock().unwrap() = Some((w.0, lines));
                        ctx.request_repaint();
                    }
                }
            })
            .ok();
        Fetcher { shared }
    }

    pub fn want(&self, first: u64, count: usize) {
        {
            let have = self.shared.have.lock().unwrap();
            if let Some((f, l)) = have.as_ref() {
                if *f <= first && first + count as u64 <= *f + l.len() as u64 {
                    return;
                }
            }
        }
        // read a screenful above and below as well
        let pad = count as u64;
        *self.shared.want.lock().unwrap() = Some((first.saturating_sub(pad / 2), count * 2));
        self.shared.cv.notify_one();
    }

    pub fn line(&self, n: u64) -> Option<String> {
        let have = self.shared.have.lock().unwrap();
        let (f, l) = have.as_ref()?;
        n.checked_sub(*f).and_then(|i| l.get(i as usize)).cloned()
    }
}

impl Drop for Fetcher {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.cv.notify_all();
    }
}

/// What a worker made of a path: the canonical path and the text, or the big-file viewer.
pub struct Opened {
    pub path: PathBuf,
    pub kind: OpenedKind,
}

pub enum OpenedKind {
    Text(Box<Loaded>),
    Large(Box<LargeTab>),
    /// The path is a folder that can be listed: a new empty tab starts there.
    Folder,
}

/// Start opening `path` on a thread: every file-system call (resolving the path, its size, the
/// read) happens there, so a share that does not answer can only keep this tab on "Opening".
/// Files over `large_over` bytes open in the viewer.
pub fn start_load(
    ctx: &egui::Context,
    fs: Arc<dyn FsOps>,
    path: &Path,
    force: Option<Encoding>,
    restore: Option<TabState>,
    large_over: u64,
) -> Loading {
    let progress = Arc::new(Progress::default());
    let (p, pr, c2) = (path.to_path_buf(), progress.clone(), ctx.clone());
    let job = Bg::spawn_queued(ctx, move |_| {
        let canon = fs.canonicalize(&p).unwrap_or_else(|_| p.clone());
        if let Some(listed) = fs.folder(&canon) {
            listed?;
            return Ok(Opened { path: canon, kind: OpenedKind::Folder });
        }
        let size = fs.len(&canon).unwrap_or(0);
        if size > large_over && fs.ascii_compatible(&canon) {
            let l = LargeTab::open(&canon, &c2)
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", canon.display())))?;
            return Ok(Opened { path: canon, kind: OpenedKind::Large(Box::new(l)) });
        }
        let l = fs.load(&canon, force, &pr)?;
        Ok(Opened { path: canon, kind: OpenedKind::Text(Box::new(l)) })
    });
    Loading { progress, job, restore, start_here: false, previous: None }
}

impl Drop for Loading {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }
}

/// Lines (0-based) of the folded-line anchors.
pub fn folded_lines(doc: &Document) -> Vec<usize> {
    let mut v: Vec<usize> = doc.anchors.folded.iter().map(|&p| doc.rope.char_to_line(p.min(doc.len_chars()))).collect();
    v.sort_unstable();
    v.dedup();
    v
}

pub fn restore_anchors(doc: &mut Document, s: &TabState) {
    let n = doc.line_count();
    let len = doc.len_chars();
    doc.anchors.bookmarks = s.bookmarks.iter().filter(|l| **l < n).map(|&l| doc.rope.line_to_char(l)).collect();
    doc.anchors.marks = s.marks.iter().filter(|(a, b)| a < b && *b <= len).map(|&(a, b)| a..b).collect();
    doc.anchors.folded = s.folded.iter().filter(|l| **l < n).map(|&l| doc.rope.line_to_char(l)).collect();
}

pub fn selection_state(doc: &Document) -> Vec<(usize, usize)> {
    doc.sels.iter().map(|s| (s.anchor, s.head)).collect()
}

pub fn restore_selection(doc: &mut Document, s: &[(usize, usize)]) {
    if !s.is_empty() {
        doc.set_sels(s.iter().map(|&(anchor, head)| Sel { anchor, head }).collect());
        doc.normalize();
    }
}
