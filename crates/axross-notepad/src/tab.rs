//! A tab: one open document in one of its states (loading, text, huge read-only file).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axross_notepad_core::doc::{Document, Indent, Sel};
use axross_notepad_core::encoding::{Encoding, LineEnding};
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
}

pub enum Body {
    Loading(Loading),
    Text(Box<TextTab>),
    Large(Box<LargeTab>),
    Failed(String),
}

pub struct Loading {
    pub progress: Arc<Progress>,
    pub job: Bg<io::Result<Loaded>>,
    pub restore: Option<TabState>,
    pub reload: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Notice {
    /// The file changed on disk and the buffer has edits.
    DiskChangedDirty,
    /// The file was deleted or is not readable any more.
    DiskGone,
    Binary,
    FellBack,
    MixedEol,
}

pub struct View {
    /// First visible line, fractional (own scrolling: files of billions of lines).
    pub top: f64,
    pub left_px: f32,
    pub reveal: bool,
    pub max_vcols: usize,
    pub want_focus: bool,
    pub dragging: bool,
}

pub struct SpanCache {
    pub key: (u64, u64, usize, usize),
    pub spans: Vec<Span>,
}

pub struct TextTab {
    pub doc: Document,
    pub hl: Highlighter,
    pub encoding: Encoding,
    pub eol: LineEnding,
    pub mixed_eol: bool,
    pub stamp: Option<Stamp>,
    pub view: View,
    pub notices: Vec<Notice>,
    pub save: Option<Bg<io::Result<Stamp>>>,
    pub save_progress: Arc<Progress>,
    /// `doc.version` of the last backup written.
    pub backup_version: u64,
    pub dirty_since: Option<Instant>,
    pub span_cache: Option<SpanCache>,
    pub read_only: bool,
    pub pending_save: Option<(PathBuf, usize, u64)>,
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
            hl,
            encoding: Encoding::UTF8,
            eol: LineEnding::Lf,
            mixed_eol: false,
            stamp: None,
            view: View { top: 0.0, left_px: 0.0, reveal: true, max_vcols: 0, want_focus: true, dragging: false },
            notices: vec![],
            save: None,
            save_progress: Arc::new(Progress::default()),
            backup_version: 0,
            dirty_since: None,
            span_cache: None,
            read_only: false,
            pending_save: None,
        }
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
}

impl LargeTab {
    pub fn open(path: &Path, ctx: &egui::Context) -> io::Result<LargeTab> {
        let file = Arc::new(LargeFile::open(path)?);
        let fetcher = Fetcher::new(file.clone(), ctx);
        Ok(LargeTab { file, top: 0.0, left_px: 0.0, fetcher, found: None, max_vcols: 0 })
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

/// Start reading `path` on a thread.
pub fn start_load(ctx: &egui::Context, path: &Path, force: Option<Encoding>, restore: Option<TabState>, reload: bool) -> Loading {
    let progress = Arc::new(Progress::default());
    let (p, pr) = (path.to_path_buf(), progress.clone());
    let job = Bg::spawn(ctx, "load", move |_| loader::load(&p, force, &pr));
    Loading { progress, job, restore, reload }
}

impl Drop for Loading {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn selection_state(doc: &Document) -> Vec<(usize, usize)> {
    doc.sels.iter().map(|s| (s.anchor, s.head)).collect()
}

pub fn restore_selection(doc: &mut Document, s: &[(usize, usize)]) {
    if !s.is_empty() {
        doc.sels = s.iter().map(|&(anchor, head)| Sel { anchor, head }).collect();
        doc.normalize();
    }
}
