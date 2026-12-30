//! The application: tabs, menus, find bar, dialogs, session, background results.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axross_notepad_core::doc::{Document, Kind, Sel};
use axross_notepad_core::encoding::{Encoding, LineEnding};
use axross_notepad_core::lang::Lang;
use axross_notepad_core::loader::{self, Progress, Stamp};
use axross_notepad_core::macros::{Command, Macro, Recorder, Run};
use axross_notepad_core::ropey::Rope;
use axross_notepad_core::session::{Release, SessionData, Settings, Store, TabState, Theme};

use crate::bg::Bg;
use crate::editor::{self, Ctx};
use crate::find::{self, Find, Step};
use crate::picker::{Done, Mode, Picker};
use crate::tab::{Body, Notice, Tab, TextTab, restore_anchors, restore_selection, selection_state, start_load};
use crate::theme;

#[path = "app_ext.rs"]
mod ext;

/// The two panes' rectangles and the divider between them.
fn split_rects(full: egui::Rect, side_by_side: bool, ratio: f32) -> (egui::Rect, egui::Rect, egui::Rect) {
    const W: f32 = 5.0;
    if side_by_side {
        let x = (full.left() + (full.width() - W) * ratio).round();
        (
            egui::Rect::from_min_max(full.min, egui::pos2(x, full.bottom())),
            egui::Rect::from_min_max(egui::pos2(x + W, full.top()), full.max),
            egui::Rect::from_min_max(egui::pos2(x, full.top()), egui::pos2(x + W, full.bottom())),
        )
    } else {
        let y = (full.top() + (full.height() - W) * ratio).round();
        (
            egui::Rect::from_min_max(full.min, egui::pos2(full.right(), y)),
            egui::Rect::from_min_max(egui::pos2(full.left(), y + W), full.max),
            egui::Rect::from_min_max(egui::pos2(full.left(), y), egui::pos2(full.right(), y + W)),
        )
    }
}

/// What a write of the backups and the session in the background did not manage.
pub struct Persisted {
    /// The tabs whose backup was not written.
    failed: Vec<u64>,
    session_failed: bool,
    error: Option<String>,
}

pub type DeskResult = (Result<crate::desktop_entry::Report, String>, crate::desktop_entry::State);
type DiskStamps = Vec<(u64, Option<Stamp>)>;
pub type LargeFind = std::io::Result<Option<(u64, u64)>>;

pub enum Modal {
    Goto(String),
    ConfirmClose(u64),
    /// Reload a file with unsaved changes: they are discarded.
    ConfirmReload(u64, Option<Encoding>),
    /// A compare tab with changed sides: discard them?
    ConfirmCloseDiff(u64),
    /// A save of a compare side (the right one?) found its file changed, or read-only (the last
    /// field): write over it?
    ConfirmOverwriteSide(u64, bool, bool),
    Prefs,
    About,
    Shortcuts,
    /// Run the macro: how many times, or to the end of the file.
    MacroRepeat {
        times: String,
        to_end: bool,
    },
    /// Name the recorded macro to keep it.
    MacroName(String),
}

/// The pane next to the one of the active tab.
pub struct Split {
    /// Another tab's text; `None`: the same text again (own scroll position).
    pub other: Option<u64>,
    /// Side by side (a vertical divider) or one above the other.
    pub side_by_side: bool,
    pub ratio: f32,
    pub sync: bool,
    pub last_tops: (f64, f64),
}

/// A macro being replayed on a tab, a slice of a frame at a time.
pub struct MacroJob {
    pub tab_id: u64,
    pub run: Run,
    pub total: Option<usize>,
}

/// Where the edits of a sliced job go when it is done.
pub enum EditDone {
    ReplaceAll,
    /// The file of the results list: its group is marked.
    FifFile(PathBuf),
}

/// Edits applied a few milliseconds a frame, from the end of the text to the start (so the
/// coordinates of the ones still waiting stay valid), as one undo step.
pub struct EditJob {
    pub tab_id: u64,
    pub edits: Vec<(std::ops::Range<usize>, String)>,
    /// Edits `0..end` are still to do.
    pub end: usize,
    pub total: usize,
    pub marker: usize,
    pub done: EditDone,
}

pub struct CompareLoad {
    pub left: crate::diff_view::Side,
    pub right_title: String,
    pub path: PathBuf,
    pub job: Bg<std::io::Result<loader::Loaded>>,
}

pub struct App {
    pub ctx: egui::Context,
    /// The window title as last set: the file, an asterisk while it holds changes.
    pub window_title: String,
    /// The file-system calls made to open and watch files (all from worker threads).
    pub fs: Arc<dyn axross_notepad_core::fsops::FsOps>,
    pub store: Arc<Store>,
    pub settings: Settings,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub next_id: u64,
    pub next_untitled: u32,
    pub find: Find,
    pub modal: Option<Modal>,
    pub picker: Option<Picker>,
    pub toast: Option<(String, Instant)>,
    persist: Option<Bg<Persisted>>,
    last_persist: Instant,
    session_dirty: bool,
    /// The last write of the backups or the session failed (said once).
    persist_failed: bool,
    disk_check: Option<Bg<DiskStamps>>,
    last_disk_check: Instant,
    pub large_find: Option<Bg<LargeFind>>,
    pub results: crate::results::Results,
    pub split: Option<Split>,
    pub recorder: Option<Recorder>,
    pub last_macro: Option<Vec<Command>>,
    pub macros: Vec<Macro>,
    pub macro_run: Option<MacroJob>,
    pub edit_jobs: Vec<EditJob>,
    /// Add (not replace) the selection when the next find step lands (Ctrl+D).
    pub add_mode: bool,
    pub occ_job: Option<Bg<(u64, u64, Vec<std::ops::Range<usize>>, usize)>>,
    pub mark_job: Option<Bg<(u64, u64, Vec<std::ops::Range<usize>>)>>,
    pub open_replace: Vec<(PathBuf, u64, u64, Bg<(Vec<(std::ops::Range<usize>, String)>, usize)>)>,
    pub compare_load: Option<CompareLoad>,
    /// The open-file dialog was asked for by "Compare with file...".
    pub compare_pick: bool,
    /// The dialog is choosing the folder for find in files.
    pub folder_pick: bool,
    /// The widget id of the text area drawn last frame.
    pub editor_id: Option<egui::Id>,
    pub quit: crate::quit::QuitState,
    /// The check for new releases and the self-update (the setting `update_mode`).
    pub updater: crate::updater::Updater,
    /// The update *Restart now* starts once this window is gone (`main`).
    pub restart_slot: crate::quit::RestartSlot,
    /// This window runs beside another editor, with a session of its own.
    pub separate: bool,
    /// The session was restored because of *Restart now*: the note of it goes once the window is drawn.
    restored_once: bool,
    /// ... or once this window has run this long (as long as the old program is kept).
    pub restore_note_for: Duration,
    started: Instant,
    /// Tabs to close as soon as their save is done.
    pub pending_close: Vec<u64>,
    pub desk_state: Option<crate::desktop_entry::State>,
    pub desk_task: Option<crate::desktop_entry::Task<crate::desktop_entry::State>>,
    pub desk_op: Option<crate::desktop_entry::Task<DeskResult>>,
    /// The listener for later starts (None: this process runs beside another editor, or in a test).
    pub instance: Option<axross_notepad_core::instance::Primary>,
}

fn untitled_name(n: u32) -> String {
    t!("tab.untitled", n = n)
}

/// The text of a reason highlighting is off, in the language in use.
pub fn hl_fail_text(kind: axross_notepad_core::highlight::FailKind) -> String {
    use axross_notepad_core::highlight::FailKind;
    match kind {
        FailKind::TooBig => t!("hl.too_big"),
        FailKind::TooSlow => t!("hl.too_slow"),
        FailKind::CannotRead => t!("hl.cannot_read"),
        FailKind::Unavailable => t!("hl.unavailable"),
        FailKind::Stopped => t!("hl.stopped"),
    }
}

/// The text of an error of a read or a write: our own reasons in the language in use, the system's own
/// text (data) for the rest.
pub fn io_error_text(e: &std::io::Error) -> String {
    use axross_notepad_core::loader::{UserError, user_error};
    match user_error(e) {
        Some(UserError::NotRegular) => t!("error.not_regular"),
        Some(UserError::TooBig) => t!("error.too_big"),
        Some(UserError::NotValid(enc)) => t!("error.not_valid", encoding = *enc),
        Some(UserError::Unencodable(c, enc)) => t!("error.unencodable", ch = c.to_string(), encoding = *enc),
        Some(UserError::NoReader) => t!("error.no_reader"),
        Some(UserError::ReadBack) => t!("error.read_back"),
        None => e.to_string(),
    }
}

impl App {
    pub fn new(ctx: &egui::Context, store: Store, restore: bool) -> App {
        let settings = store.load_settings();
        theme::apply(ctx, settings.theme == Theme::Dark);
        let mut a = App {
            ctx: ctx.clone(),
            window_title: String::new(),
            fs: Arc::new(axross_notepad_core::fsops::RealFs),
            store: Arc::new(store),
            settings,
            tabs: vec![],
            active: 0,
            next_id: 1,
            next_untitled: 1,
            find: Find::default(),
            modal: None,
            picker: None,
            toast: None,
            persist: None,
            last_persist: Instant::now(),
            session_dirty: false,
            persist_failed: false,
            disk_check: None,
            last_disk_check: Instant::now(),
            large_find: None,
            results: Default::default(),
            split: None,
            recorder: None,
            last_macro: None,
            macros: vec![],
            macro_run: None,
            edit_jobs: vec![],
            add_mode: false,
            occ_job: None,
            mark_job: None,
            open_replace: vec![],
            compare_load: None,
            compare_pick: false,
            folder_pick: false,
            editor_id: None,
            quit: Default::default(),
            updater: Default::default(),
            restart_slot: Default::default(),
            separate: false,
            restored_once: false,
            restore_note_for: Duration::from_secs(axross_notepad_update::KEEP_PREVIOUS_SECS),
            started: Instant::now(),
            pending_close: vec![],
            desk_state: None,
            desk_task: None,
            desk_op: None,
            instance: None,
        };
        a.macros = a.store.load_macros();
        // (after *Restart now*: also when restoring is off or the command line says otherwise - the
        // unsaved text of the window that closed is in it)
        a.restored_once = a.store.restore_once();
        let all = a.restored_once || restore && a.settings.restore_session;
        a.restore_session(all);
        a
    }

    /// Use another egui context (the tests' harness has its own).
    #[cfg(test)]
    pub fn rebind(&mut self, ctx: &egui::Context) {
        self.ctx = ctx.clone();
        theme::apply(ctx, self.dark());
    }

    pub fn dark(&self) -> bool {
        self.settings.theme == Theme::Dark
    }

    pub fn say(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
    }

    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn text(&mut self) -> Option<&mut TextTab> {
        match self.tabs.get_mut(self.active).map(|t| &mut t.body) {
            Some(Body::Text(t)) => Some(t),
            _ => None,
        }
    }

    // ------------------------------------------------------------------ opening

    fn alloc_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id - 1
    }

    pub fn new_tab(&mut self) {
        let n = self.next_untitled;
        self.next_untitled += 1;
        let mut t = TextTab::new(Document::from_str(""), None, &self.ctx, &self.settings);
        t.doc.mark_clean();
        let id = self.alloc_id();
        self.tabs.push(Tab {
            id,
            title: untitled_name(n),
            path: None,
            body: Body::Text(Box::new(t)),
            pinned: false,
            start_dir: None,
            jump: None,
        });
        self.active = self.tabs.len() - 1;
        self.session_dirty = true;
    }

    /// The loading tab `i` turned out to be a folder: it becomes a new empty tab that starts there.
    /// Nothing is created or written.
    fn start_here(&mut self, i: usize, dir: PathBuf) {
        let n = self.next_untitled;
        self.next_untitled += 1;
        let mut t = TextTab::new(Document::from_str(""), None, &self.ctx, &self.settings);
        t.doc.mark_clean();
        let tab = &mut self.tabs[i];
        tab.title = untitled_name(n);
        tab.path = None;
        tab.start_dir = Some(dir);
        tab.body = Body::Text(Box::new(t));
        self.session_dirty = true;
    }

    pub fn open_path(&mut self, path: &Path) {
        self.open_with(path, None, None);
    }

    fn open_with(&mut self, path: &Path, force: Option<Encoding>, restore: Option<TabState>) {
        // (no file-system call here: the worker resolves the path, a tab that opens the same file is
        // found again when it is done)
        let path = path.to_path_buf();
        // (a restored tab with unsaved text of its own is never folded into another one)
        if !restore.as_ref().is_some_and(|r| r.dirty)
            && let Some(i) = self.tabs.iter().position(|t| t.path.as_deref() == Some(path.as_path()))
        {
            self.active = i;
            return;
        }
        let title = safe_title(
            &path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string()),
        );
        let id = restore.as_ref().map(|r| r.id).unwrap_or_else(|| self.alloc_id());
        let start_here = restore.is_none();
        // (a restored tab with unsaved text is loaded to edit it: the large-file view would drop the text)
        let limit = if restore.as_ref().is_some_and(|r| r.dirty) { u64::MAX } else { self.settings.large_file_bytes };
        let mut load = start_load(&self.ctx, self.fs.clone(), &path, force, restore, limit);
        load.start_here = start_here;
        let body = Body::Loading(load);
        self.tabs.push(Tab { id, title, path: Some(path), body, pinned: false, start_dir: None, jump: None });
        self.active = self.tabs.len() - 1;
        self.session_dirty = true;
    }

    /// Open a big file for editing: read it into memory, in the background.
    pub fn load_large_for_editing(&mut self, i: usize) {
        let Some(t) = self.tabs.get_mut(i) else { return };
        let Some(p) = t.path.clone() else { return };
        if matches!(t.body, Body::Text(_) | Body::Loading(_)) {
            return;
        }
        t.body = Body::Loading(start_load(&self.ctx, self.fs.clone(), &p, None, None, u64::MAX));
    }

    /// Reload as the user asks for it: with unsaved changes it asks first.
    pub fn request_reload(&mut self, i: usize, force: Option<Encoding>) {
        match self.tabs.get(i) {
            Some(t) if t.path.is_some() && matches!(t.body, Body::Text(_)) && t.unsaved() => {
                self.modal = Some(Modal::ConfirmReload(t.id, force));
            }
            _ => self.reload(i, force),
        }
    }

    /// Read the file again, discarding what the tab holds - once the file was read: until then, and
    /// when that fails, the text stays.
    pub fn reload(&mut self, i: usize, force: Option<Encoding>) {
        let Some(t) = self.tabs.get_mut(i) else { return };
        let Some(p) = t.path.clone() else { return };
        // (a tab that is loading already is left to it)
        if matches!(t.body, Body::Loading(_)) {
            return;
        }
        let restore = match &t.body {
            Body::Text(x) => Some(TabState {
                id: t.id,
                path: Some(p.clone()),
                title: String::new(),
                sels: selection_state(&x.doc),
                scroll_line: x.view.top,
                scroll_col: x.view.left_px as f64,
                lang: x.lang(),
                encoding: None,
                eol: None,
                dirty: false,
                stamp: None,
                hash: 0,
                pinned: false,
                bookmarks: x.doc.bookmark_lines(),
                marks: x.doc.anchors.marks.iter().map(|r| (r.start, r.end)).collect(),
                folded: crate::tab::folded_lines(&x.doc),
                start_dir: t.start_dir.clone(),
            }),
            _ => None,
        };
        let mut load = start_load(&self.ctx, self.fs.clone(), &p, force, restore, u64::MAX);
        if let Body::Text(x) = std::mem::replace(&mut t.body, Body::Failed(String::new())) {
            load.previous = Some(x);
        }
        t.body = Body::Loading(load);
    }

    /// Stop loading tab `i` now (a read that hangs does not answer the flag): a reload keeps the
    /// text it had, unsaved text of the run before is shown, any other tab goes.
    pub fn cancel_load(&mut self, i: usize) {
        let Some(Body::Loading(l)) = self.tabs.get_mut(i).map(|t| &mut t.body) else { return };
        l.progress.cancel.store(true, Ordering::Relaxed);
        let (restore, start_here) = (l.restore.take(), l.start_here);
        self.finish_load(i, Err(std::io::ErrorKind::Interrupted.into()), restore, start_here);
    }

    /// The tab of unsaved text whose file it cannot be tied to any more becomes an untitled one.
    fn detach_tab(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        t.title = t!("tab.recovered_named", name = t.title.as_str());
        t.path = None;
        t.jump = None;
        self.session_dirty = true;
    }

    /// The text of the run before as a tab of its own, without the file (which could not be read,
    /// or is not to be written over by it).
    fn kept_tab(&mut self, s: &TabState, rope: Rope, path: Option<&Path>) -> Box<TextTab> {
        let lang = s.lang.or_else(|| path.and_then(Lang::from_path));
        let mut t = TextTab::new(Document::new(rope), lang, &self.ctx, &self.settings);
        t.doc.mark_dirty();
        // (a save later looks whether the file is still the one the text was made from)
        t.stamp = s.stamp;
        t.content_hash = s.hash;
        if let Some(e) = s.encoding {
            t.encoding = e;
        }
        if let Some(e) = s.eol {
            t.eol = e;
        }
        restore_selection(&mut t.doc, &s.sels);
        restore_anchors(&mut t.doc, s);
        t.view.reveal = false;
        Box::new(t)
    }

    fn finish_load(
        &mut self,
        i: usize,
        r: std::io::Result<crate::tab::Opened>,
        restore: Option<TabState>,
        start_here: bool,
    ) {
        let mut path = self.tabs[i].path.clone();
        let mut r = r;
        // (a reload: the text the tab had until now)
        let previous = match &mut self.tabs[i].body {
            Body::Loading(l) => l.previous.take(),
            _ => None,
        };
        if let Ok(o) = &r
            && matches!(o.kind, crate::tab::OpenedKind::Folder)
        {
            if start_here {
                let dir = o.path.clone();
                self.start_here(i, dir);
                return;
            }
            // (a file that is a folder now: an error, and unsaved text is kept, see below)
            r = Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, loader::UserError::NotRegular));
        }
        // (a reload that did not happen: unsaved text stays as it was, any text when it was cancelled)
        let stays = |e: &std::io::Error| {
            e.kind() == std::io::ErrorKind::Interrupted || previous.as_ref().is_some_and(|x| x.unsaved(path.as_deref()))
        };
        if r.as_ref().is_err_and(stays)
            && let Err(e) = &r
            && let Some(mut t) = previous
        {
            match e.kind() {
                std::io::ErrorKind::Interrupted => {}
                std::io::ErrorKind::NotFound => {
                    if !t.notices.contains(&Notice::DiskGone) {
                        t.notices.push(Notice::DiskGone);
                    }
                    // (the stamp stays: a file made again meanwhile is another one, and a save asks)
                }
                _ => self.say(io_error_text(e)),
            }
            self.tabs[i].body = Body::Text(t);
            self.session_dirty = true;
            return;
        }
        let unsaved =
            restore.as_ref().is_some_and(|s| s.dirty) || previous.as_ref().is_some_and(|x| x.unsaved(path.as_deref()));
        // the worker resolved the path: the tab goes under its real name, and a tab that already has it wins
        if let Ok(o) = &r {
            if path.as_deref() != Some(o.path.as_path()) {
                if let Some(j) = self.tabs.iter().position(|t| t.path.as_deref() == Some(o.path.as_path())) {
                    if j != i && unsaved {
                        // (unsaved text, and its file is now the one of another tab: kept as a
                        // tab of its own, never folded into that one)
                        let kept = match (previous, &restore) {
                            (Some(x), _) => Some(x),
                            (None, Some(s)) => {
                                self.store.read_backup(s.id).map(|r| self.kept_tab(s, r, path.as_deref()))
                            }
                            _ => None,
                        };
                        match kept {
                            Some(x) => {
                                self.tabs[i].body = Body::Text(x);
                                self.detach_tab(i);
                            }
                            // (the stored text cannot be read: it stays where it is)
                            None => {
                                self.tabs.remove(i);
                                self.active = self.active.min(self.tabs.len().saturating_sub(1));
                                self.session_dirty = true;
                            }
                        }
                        return;
                    }
                    if j != i {
                        let jump = self.tabs[i].jump.take();
                        self.tabs.remove(i);
                        self.active = if j > i { j - 1 } else { j };
                        self.session_dirty = true;
                        if jump.is_some() {
                            self.tabs[self.active].jump = jump;
                            self.apply_pending_jump(self.active);
                        }
                        return;
                    }
                }
                self.tabs[i].title =
                    safe_title(&o.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                self.tabs[i].path = Some(o.path.clone());
                path = Some(o.path.clone());
            }
        }
        let loaded = match r.as_mut() {
            Ok(o) => match std::mem::replace(&mut o.kind, crate::tab::OpenedKind::Text(Box::new(empty_loaded()))) {
                crate::tab::OpenedKind::Large(l) => {
                    self.tabs[i].body = Body::Large(l);
                    self.session_dirty = true;
                    return;
                }
                crate::tab::OpenedKind::Text(l) => Ok(*l),
                crate::tab::OpenedKind::Folder => {
                    Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, loader::UserError::NotRegular))
                }
            },
            Err(e) => Err(std::io::Error::new(e.kind(), e.to_string())),
        };
        match loaded {
            Ok(l) => {
                let lang = restore
                    .as_ref()
                    .and_then(|s| s.lang)
                    .or_else(|| path.as_deref().and_then(Lang::from_path))
                    .or_else(|| Lang::from_first_line(&l.rope.line(0).to_string()));
                let mut doc = Document::new(l.rope);
                doc.mark_clean();
                let mut t = TextTab::new(doc, lang, &self.ctx, &self.settings);
                t.encoding = l.encoding;
                t.eol = l.eol;
                t.mixed_eol = l.mixed_eol;
                t.raw_eol = l.raw_eol;
                t.content_hash = l.hash;
                t.stamp = Some(l.stamp);
                if l.binary {
                    t.notices.push(Notice::Binary);
                }
                if l.fell_back {
                    t.notices.push(Notice::FellBack);
                }
                if l.mixed_eol {
                    t.notices.push(Notice::MixedEol);
                }
                if let Some(s) = restore {
                    let backup = if s.dirty { self.store.read_backup(s.id) } else { None };
                    // (a stored text that cannot be read is left alone: the tab takes another id)
                    if s.dirty && backup.is_none() && self.store.has_backup(s.id) {
                        self.tabs[i].id = self.alloc_id();
                    }
                    if let Some(rope) = backup {
                        // the unsaved text on top of what is on disk: undo goes back to the file
                        let n = t.doc.len_chars();
                        t.doc.apply(vec![(0..n, rope.to_string())], Kind::Other, None);
                        t.after_edit();
                        if s.stamp.is_some() && s.stamp != Some(l.stamp) {
                            t.notices.push(Notice::DiskChangedDirty);
                        }
                        // (the text was made from the file as it was then: a save over another asks)
                        if s.stamp.is_some() {
                            t.stamp = s.stamp;
                            t.content_hash = s.hash;
                        }
                    }
                    restore_selection(&mut t.doc, &s.sels);
                    restore_anchors(&mut t.doc, &s);
                    t.view.top = s.scroll_line;
                    t.view.left_px = s.scroll_col as f32;
                    t.view.reveal = false;
                    if let Some(e) = s.encoding.filter(|_| s.dirty) {
                        t.encoding = e;
                    }
                    if let Some(e) = s.eol.filter(|_| s.dirty) {
                        t.eol = e;
                    }
                }
                self.tabs[i].body = Body::Text(Box::new(t));
            }
            Err(e) => {
                // a tab with unsaved text never turns into an error page: the text is shown (and
                // stays backed up) as a changed buffer that remembers its path
                let kept =
                    restore.as_ref().filter(|s| s.dirty).and_then(|s| self.store.read_backup(s.id).map(|r| (s, r)));
                // cancelled, or a restored tab whose file is gone and that has nothing unsaved:
                // just dropped
                let gone = restore.is_some() && e.kind() == std::io::ErrorKind::NotFound;
                if kept.is_none() && (gone || e.kind() == std::io::ErrorKind::Interrupted) {
                    self.tabs.remove(i);
                    self.active = self.active.min(self.tabs.len().saturating_sub(1));
                    self.session_dirty = true;
                    return;
                }
                if let Some((s, rope)) = kept {
                    let mut t = self.kept_tab(s, rope, path.as_deref());
                    match e.kind() {
                        std::io::ErrorKind::Interrupted => {}
                        std::io::ErrorKind::NotFound => t.notices.push(Notice::DiskGone),
                        _ => t.notices.push(Notice::RestoreFailed(io_error_text(&e))),
                    }
                    self.tabs[i].body = Body::Text(t);
                } else {
                    // (a path written with a separator at its end was meant as a folder to start in)
                    let folder = path.as_deref().is_some_and(|p| {
                        p.as_os_str().as_encoded_bytes().last().is_some_and(|&b| std::path::is_separator(b.into()))
                    });
                    let mut reason = io_error_text(&e);
                    if folder {
                        reason = t!("error.start_folder", reason = reason);
                    }
                    self.tabs[i].body = Body::Failed(format!(
                        "{}: {reason}",
                        path.map(|p| p.display().to_string()).unwrap_or_default(),
                    ));
                }
            }
        }
        self.session_dirty = true;
    }

    // ------------------------------------------------------------------ saving and closing

    pub fn save(&mut self, i: usize, to: Option<PathBuf>) {
        let to_arg = to.clone();
        let (id, path) = match self.tabs.get(i) {
            Some(t) => (t.id, to.or_else(|| t.path.clone())),
            None => return,
        };
        let Some(path) = path else {
            self.save_as_dialog();
            return;
        };
        let same_file = self.tabs.get(i).is_some_and(|t| t.path.as_deref() == Some(path.as_path()));
        let busy =
            self.edit_jobs.iter().any(|j| j.tab_id == id) || self.macro_run.as_ref().is_some_and(|m| m.tab_id == id);
        let Some(Body::Text(t)) = self.tabs.get_mut(i).map(|t| &mut t.body) else { return };
        // never a half-applied text: an undo, replace-all or macro in slices is finished first
        if busy || t.doc.slicing() {
            t.queued_save = Some(to_arg);
            self.toast = Some((t!("toast.save_queued"), Instant::now()));
            return;
        }
        if t.save.is_some() {
            t.resave = true;
            self.toast = Some((t!("toast.save_again"), Instant::now()));
            return;
        }
        let (rope, enc, eol, depth) = (t.doc.rope.clone(), t.encoding, t.eol, t.doc.history_depth());
        let version = t.doc.version;
        let progress = Arc::new(Progress::default());
        t.save_progress = progress.clone();
        let p2 = path.clone();
        let opts = loader::SaveOpts {
            expect: t
                .stamp
                .filter(|_| same_file && !t.force_overwrite)
                .map(|stamp| loader::Expect { stamp, hash: t.content_hash }),
            overwrite_readonly: t.force_overwrite,
        };
        t.force_overwrite = false;
        t.save =
            Some(Bg::spawn(&self.ctx, "save", move |_| loader::save_checked(&rope, &p2, enc, eol, &progress, opts)));
        t.pending_save = Some((path, depth, id, version));
    }

    fn save_as_dialog(&mut self) {
        let dir = self.current_folder();
        let name = self.tab().map(|t| t.title.clone()).unwrap_or_default();
        self.picker = Some(Picker::new(&self.ctx, Mode::SaveAs, dir, name));
    }

    /// Close tab `i`; `force`: the user chose to discard what is unsaved in it.
    pub fn close_tab(&mut self, i: usize, force: bool) {
        let Some(t) = self.tabs.get(i) else { return };
        if let Body::Diff(d) = &t.body {
            if !force && (d.left.doc.is_dirty() || d.right.doc.is_dirty()) {
                let id = t.id;
                self.active = i;
                self.modal_close_diff(id);
                return;
            }
        }
        if t.unsaved() && !force {
            let id = t.id;
            // (a tab still loading shows its text first: the question is about something, and
            // Save works)
            if matches!(t.body, Body::Loading(_)) {
                self.cancel_load(i);
            }
            // (no text to show, its stored one cannot be read: the tab goes, the stored text stays)
            if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                self.active = i;
                self.modal = Some(Modal::ConfirmClose(id));
            }
            return;
        }
        let id = t.id;
        // (only the stored text of what the tab holds: a tab that failed or never showed it keeps it)
        let release = t.held_text().map(|_| if t.unsaved() { Release::Discarded } else { Release::InFile });
        self.tabs.remove(i);
        if self.split.as_ref().is_some_and(|s| s.other == Some(id)) {
            self.split = None;
        }
        if let Some(why) = release {
            self.store.release_backup(id, why);
        }
        if (self.active >= self.tabs.len() && self.active > 0) || i < self.active {
            self.active -= 1;
        }
        self.session_dirty = true;
    }

    // ------------------------------------------------------------------ session

    /// The session of the run before. `all`: with every tab of it; else only the tabs with unsaved
    /// text (restoring is off: what was not discarded is still offered).
    fn restore_session(&mut self, all: bool) {
        let Some(s) = self.store.load_session() else {
            // no session, or one that could not be read: whatever unsaved text is still in the
            // backups comes back as new tabs (nothing is deleted)
            self.recover_orphans(&[]);
            return;
        };
        self.next_id = s.next_id.max(1);
        self.next_untitled = s.next_untitled.max(1);
        let known: Vec<u64> = s.tabs.iter().map(|t| t.id).collect();
        let active = s.active;
        for mut ts in s.tabs {
            // (a stored text newer than the session that names its tab counts as unsaved)
            ts.dirty |= self.store.has_backup(ts.id);
            if !all && !(ts.dirty && self.store.has_backup(ts.id)) {
                continue;
            }
            match ts.path.clone() {
                // (no check of the file here: the worker that opens it finds out)
                Some(p) => self.open_with(&p, ts.encoding.filter(|_| ts.dirty), Some(ts)),
                None => {
                    if let Some(rope) = self.store.read_backup(ts.id) {
                        let mut t = TextTab::new(Document::new(rope), ts.lang, &self.ctx, &self.settings);
                        restore_selection(&mut t.doc, &ts.sels);
                        t.view.top = ts.scroll_line;
                        t.view.reveal = false;
                        self.tabs.push(Tab {
                            id: ts.id,
                            title: ts.title,
                            path: None,
                            body: Body::Text(Box::new(t)),
                            pinned: ts.pinned,
                            start_dir: ts.start_dir,
                            jump: None,
                        });
                    }
                }
            }
        }
        self.active = active.min(self.tabs.len().saturating_sub(1));
        // (a text stored just before a crash, whose tab the session does not know yet)
        self.recover_orphans(&known);
    }

    /// Unsaved texts of separate sessions that ended (see `instance`): open each as a new tab,
    /// keep the text in this session's backups, then remove the old folder.
    pub fn recover_stranded(&mut self) {
        let mut n = 0;
        for old in self.store.stranded() {
            let titles: std::collections::HashMap<u64, String> = old
                .load_session()
                .map(|s| {
                    s.tabs
                        .into_iter()
                        .map(|t| {
                            let name = t
                                .path
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .map(|f| f.to_string_lossy().into_owned())
                                .unwrap_or(t.title);
                            (t.id, name)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut all_safe = true;
            for id in old.orphan_backups(&[]) {
                let Some(rope) = old.read_backup(id) else {
                    // (cannot read it: the folder stays)
                    all_safe = false;
                    continue;
                };
                if rope.len_chars() == 0 {
                    continue;
                }
                let new_id = self.next_id.max(1);
                self.next_id = new_id + 1;
                if self.store.write_backup(new_id, &rope).is_err() {
                    all_safe = false;
                    continue;
                }
                let mut t = TextTab::new(Document::new(rope), None, &self.ctx, &self.settings);
                t.doc.mark_dirty();
                n += 1;
                let title = match titles.get(&id).filter(|t| !t.is_empty()) {
                    Some(name) => t!("tab.recovered_named", name = name.as_str()),
                    None => t!("tab.recovered_session", n = n),
                };
                self.tabs.push(Tab {
                    id: new_id,
                    title,
                    path: None,
                    body: Body::Text(Box::new(t)),
                    pinned: false,
                    start_dir: None,
                    jump: None,
                });
            }
            if all_safe {
                old.discard();
            }
        }
        if n > 0 {
            self.say(t!("toast.recovered_window", count = n));
            self.session_dirty = true;
        }
    }

    /// Unsaved texts in the backup folder that no session describes: open each as a new tab.
    fn recover_orphans(&mut self, known: &[u64]) {
        let ids = self.store.orphan_backups(known);
        let mut n = 0;
        for id in ids {
            // (no new tab takes the id of a stored text: it would be written over)
            self.next_id = self.next_id.max(id + 1);
            let Some(rope) = self.store.read_backup(id) else { continue };
            if rope.len_chars() == 0 {
                continue;
            }
            let mut t = TextTab::new(Document::new(rope), None, &self.ctx, &self.settings);
            t.doc.mark_dirty();
            n += 1;
            self.tabs.push(Tab {
                id,
                title: t!("tab.recovered_numbered", n = n),
                path: None,
                body: Body::Text(Box::new(t)),
                pinned: false,
                start_dir: None,
                jump: None,
            });
        }
        if n > 0 {
            self.say(t!("toast.recovered_run", count = n));
            self.session_dirty = true;
        }
    }

    pub fn session_snapshot(&self) -> SessionData {
        let tabs = self
            .tabs
            .iter()
            .filter_map(|t| {
                let held = t.held_text();
                let (bookmarks, marks, folded) = match held {
                    Some(x) => (
                        x.doc.bookmark_lines(),
                        x.doc.anchors.marks.iter().map(|r| (r.start, r.end)).collect::<Vec<_>>(),
                        crate::tab::folded_lines(&x.doc),
                    ),
                    None => (vec![], vec![], vec![]),
                };
                let (sels, top, left, lang, enc, eol, dirty, stamp) = match (held, &t.body) {
                    (Some(x), _) => (
                        selection_state(&x.doc),
                        x.view.top,
                        x.view.left_px as f64,
                        x.lang(),
                        Some(x.encoding),
                        Some(x.eol),
                        x.unsaved(t.path.as_deref()),
                        x.stamp,
                    ),
                    (None, Body::Large(l)) => (vec![], l.top, l.left_px as f64, None, None, None, false, None),
                    (None, Body::Loading(l)) => match &l.restore {
                        Some(r) => return Some(r.clone()),
                        None => (vec![], 0.0, 0.0, None, None, None, false, None),
                    },
                    _ => return None,
                };
                if t.path.is_none() && !dirty {
                    return None;
                }
                Some(TabState {
                    id: t.id,
                    path: t.path.clone(),
                    title: t.title.clone(),
                    sels,
                    scroll_line: top,
                    scroll_col: left,
                    lang,
                    encoding: enc,
                    eol,
                    dirty,
                    stamp,
                    hash: held.map_or(0, |x| x.content_hash),
                    pinned: t.pinned,
                    bookmarks,
                    marks,
                    folded,
                    start_dir: t.start_dir.clone(),
                })
            })
            .collect();
        SessionData { version: 1, tabs, active: self.active, next_id: self.next_id, next_untitled: self.next_untitled }
    }

    /// The unsaved texts to store (all of them, or only the ones changed since the last write).
    fn unsaved_texts(&self, changed_only: bool) -> Vec<(u64, Rope)> {
        self.tabs
            .iter()
            .filter_map(|t| {
                let x = t.held_text()?;
                (x.unsaved(t.path.as_deref()) && !(changed_only && x.backup_version == x.doc.version + 1))
                    .then(|| (t.id, x.doc.rope.clone()))
            })
            .collect()
    }

    /// The tabs whose text is all in their file (or gone by the user's own editing): their stored
    /// text may go. Not one that is in the middle of an undo, a paste or a replace.
    fn in_file(&self) -> Vec<u64> {
        self.tabs
            .iter()
            .filter(|t| t.held_text().is_some_and(|x| !x.unsaved(t.path.as_deref()) && !x.doc.slicing()))
            .map(|t| t.id)
            .collect()
    }

    /// Write the session and the unsaved buffers, off the window's thread.
    fn persist_async(&mut self) {
        let snap = self.session_snapshot();
        let backups = self.unsaved_texts(true);
        let released = self.in_file();
        for t in &mut self.tabs {
            let needs = t.unsaved();
            if let Body::Text(x) = &mut t.body {
                x.backup_version = if needs { x.doc.version + 1 } else { 0 };
            }
        }
        let store = self.store.clone();
        self.persist = Some(Bg::spawn(&self.ctx, "persist", move |_| {
            // (first what is in its file: a stored text that is there later is newer than the
            // session, whatever a crash leaves)
            for id in released {
                store.release_backup(id, Release::InFile);
            }
            let mut done = Persisted { failed: vec![], session_failed: false, error: None };
            for (id, rope) in backups {
                if let Err(e) = store.write_backup(id, &rope) {
                    log::error!("backup of tab {id}: {}", axross_notepad_core::esc(&e));
                    done.failed.push(id);
                    done.error = Some(e.to_string());
                }
            }
            if let Err(e) = store.save_session(&snap) {
                log::error!("session: {}", axross_notepad_core::esc(&e));
                done.session_failed = true;
                done.error = Some(e.to_string());
            }
            store.sweep_temporaries();
            done
        }));
        self.last_persist = Instant::now();
        self.session_dirty = false;
    }

    /// A write in the background is over: what failed is tried again, and said once.
    fn persisted(&mut self, done: Persisted) {
        for t in &mut self.tabs {
            if done.failed.contains(&t.id)
                && let Body::Text(x) = &mut t.body
            {
                x.backup_version = 0;
            }
        }
        if !done.failed.is_empty() || done.session_failed {
            self.session_dirty = true;
        }
        match done.error {
            Some(e) if !self.persist_failed => {
                self.persist_failed = true;
                self.say(t!("toast.backup_failed", reason = e.as_str()));
            }
            Some(_) => {}
            None => self.persist_failed = false,
        }
    }

    /// A write in the background, as a frame starts one (tests).
    #[cfg(test)]
    pub(crate) fn start_persist(&mut self) {
        if self.persist.is_none() {
            self.persist_async();
        }
    }

    /// Wait for the write under way, if any (tests).
    #[cfg(test)]
    pub(crate) fn settle(&mut self) {
        if let Some(mut p) = self.persist.take()
            && let Some(done) = p.wait(Duration::from_secs(20))
        {
            self.persisted(done);
        }
    }

    /// Write what is due now and wait until it is on disk (tests).
    #[cfg(test)]
    pub(crate) fn flush(&mut self) {
        for _ in 0..2 {
            self.settle();
            self.persist_async();
        }
        self.settle();
    }

    /// Look at the files on disk at the next poll (tests).
    #[cfg(test)]
    pub(crate) fn check_disk_now(&mut self) {
        self.last_disk_check = Instant::now() - Duration::from_secs(10);
    }

    /// At exit: the same, now (the window is gone; nothing to keep responsive).
    pub fn persist_now(&mut self) {
        // (first: no more hand-overs; a later start is told to become the editor itself.
        // What was accepted before and not opened yet is saved as tabs of the session.)
        let mut late: Vec<PathBuf> = vec![];
        if let Some(p) = &self.instance {
            p.close();
            late = p.drain().into_iter().flat_map(|r| r.open).collect();
        }
        if let Err(e) = self.write_session(late) {
            log::error!("the session could not be written: {}", axross_notepad_core::esc(&e));
        }
        let _ = self.store.save_settings(&self.settings);
        // (closed by the user - not for a restart: what quitting said about the next start holds)
        if self.restored_once && self.restart_slot.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
            self.restored_once = false;
            self.store.clear_restore_once();
        }
    }

    fn write_session(&mut self, late: Vec<PathBuf>) -> std::io::Result<()> {
        self.session_job(late, false)()
    }

    /// The session and the unsaved texts as they are now, to be written on any thread (with
    /// *restore_once*: the note that the next window restores them, only when all of it is there).
    pub fn session_job(
        &mut self,
        late: Vec<PathBuf>,
        restore_once: bool,
    ) -> impl FnOnce() -> std::io::Result<()> + Send + 'static + use<> {
        let previous = self.persist.take();
        let mut snap = self.session_snapshot();
        for p in late {
            if snap.tabs.iter().any(|t| t.path.as_ref() == Some(&p)) {
                continue;
            }
            snap.tabs.push(TabState {
                id: snap.next_id,
                path: Some(p),
                title: String::new(),
                sels: vec![],
                scroll_line: 0.0,
                scroll_col: 0.0,
                lang: None,
                encoding: None,
                eol: None,
                dirty: false,
                stamp: None,
                hash: 0,
                pinned: false,
                bookmarks: vec![],
                marks: vec![],
                folded: vec![],
                start_dir: None,
            });
            snap.next_id += 1;
        }
        let backups = self.unsaved_texts(false);
        let released = self.in_file();
        let store = self.store.clone();
        move || {
            // (a running write is waited for: two writers on one file, and a clean-up with an old list, lose text)
            if let Some(mut p) = previous {
                let _ = p.wait(std::time::Duration::from_secs(10));
            }
            for id in released {
                store.release_backup(id, Release::InFile);
            }
            let mut failed = None;
            for (id, rope) in backups {
                if let Err(e) = store.write_backup(id, &rope) {
                    failed = Some(e);
                }
            }
            if let Err(e) = store.save_session(&snap) {
                failed = Some(e);
            }
            if let Some(e) = failed {
                return Err(e);
            }
            if restore_once { store.mark_restore_once() } else { Ok(()) }
        }
    }

    // ------------------------------------------------------------------ per frame

    /// Later starts of the editor hand over their files (see `instance`).
    fn poll_instance(&mut self) {
        let mut reqs = vec![];
        if let Some(p) = &self.instance {
            while let Ok(r) = p.requests.try_recv() {
                reqs.push(r);
            }
        }
        if reqs.is_empty() {
            return;
        }
        let mut skipped = 0;
        for r in reqs {
            skipped += r.skipped;
            for (i, f) in r.open.iter().enumerate() {
                self.open_position(f, r.at.iter().find(|a| a.0 == i).map(|a| (a.1, a.2)));
            }
        }
        if skipped > 0 {
            self.say(t!("toast.skipped_files", count = skipped));
        }
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    pub(crate) fn poll(&mut self) {
        self.poll_instance();
        // loads
        let mut finished = vec![];
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if let Body::Loading(l) = &mut t.body {
                if let Some(r) = l.job.poll_or(|| Err(std::io::Error::other(loader::UserError::NoReader))) {
                    finished.push((i, r, l.restore.take(), l.start_here));
                }
            }
        }
        for (i, r, restore, start_here) in finished.into_iter().rev() {
            self.finish_load(i, r, restore, start_here);
            self.apply_pending_jump(i);
        }
        // saves
        let mut notes = vec![];
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if let Body::Text(x) = &mut t.body {
                if let Some(j) = x.save.as_mut() {
                    if let Some(r) = j.poll() {
                        x.save = None;
                        let pending = x.pending_save.take();
                        match (r, pending) {
                            (Ok(saved), Some((path, depth, _, version))) => {
                                x.doc.mark_saved(depth, version);
                                x.stamp = Some(saved.stamp);
                                x.content_hash = saved.hash;
                                x.notices.retain(|n| {
                                    !matches!(n, Notice::SaveChanged | Notice::SaveReadOnly | Notice::SaveFailed(_))
                                });
                                x.dirty_since = None;
                                x.notices.retain(|n| !matches!(n, Notice::DiskChangedDirty | Notice::DiskGone));
                                if t.path.as_deref() != Some(path.as_path()) {
                                    t.title =
                                        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                                    if x.lang().is_none() {
                                        x.set_lang(Lang::from_path(&path));
                                    }
                                    t.path = Some(path);
                                }
                                notes.push((i, t!("toast.saved", title = t.title.as_str())));
                            }
                            (Err(e), _) => {
                                let n = if loader::is_changed_on_disk(&e) {
                                    Notice::SaveChanged
                                } else if loader::is_read_only_file(&e) {
                                    Notice::SaveReadOnly
                                } else {
                                    Notice::SaveFailed(io_error_text(&e))
                                };
                                x.notices.retain(|o| std::mem::discriminant(o) != std::mem::discriminant(&n));
                                x.notices.push(n);
                                x.resave = false;
                                // (a failed "save, then close" must not close the tab at the next good save)
                                self.pending_close.retain(|c| *c != t.id);
                                notes.push((i, t!("toast.not_saved")));
                            }
                            _ => {}
                        }
                    }
                }
                if x.hl.poll() {
                    self.ctx.request_repaint();
                }
            }
        }
        for (_, n) in notes {
            self.say(n);
            self.session_dirty = true;
        }
        // saves that waited for a running operation or another save
        let busy_ids: Vec<u64> =
            self.edit_jobs.iter().map(|j| j.tab_id).chain(self.macro_run.as_ref().map(|m| m.tab_id)).collect();
        let mut again = vec![];
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if let Body::Text(x) = &mut t.body {
                if x.save.is_none() && !x.doc.slicing() && !busy_ids.contains(&t.id) {
                    if let Some(to) = x.queued_save.take() {
                        again.push((i, to));
                    } else if std::mem::take(&mut x.resave) && x.doc.is_dirty() {
                        again.push((i, None));
                    }
                }
            }
        }
        for (i, to) in again {
            self.save(i, to);
        }
        // tabs waiting for their save
        let ready: Vec<u64> = self
            .pending_close
            .iter()
            .copied()
            .filter(|id| {
                self.tabs.iter().find(|t| t.id == *id).is_none_or(
                    |t| matches!(&t.body, Body::Text(x) if x.save.is_none() && !x.unsaved(t.path.as_deref())),
                )
            })
            .collect();
        for id in ready {
            self.pending_close.retain(|x| *x != id);
            if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                self.close_tab(i, false);
            }
        }
        // find
        if self.find.poll_compile(&self.ctx.clone()) && !self.find.opts.pattern.is_empty() {
            // incremental: jump to the first match from the start of the selection
            if let Some(Body::Text(t)) = self.tabs.get_mut(self.active).map(|t| &mut t.body) {
                let s = t.doc.primary_mut();
                s.head = s.start();
                s.anchor = s.head;
            }
            self.find_step(true);
        }
        self.poll_find();
        self.poll_more();
        // disk changes
        if let Some(j) = self.disk_check.as_mut() {
            if let Some(res) = j.poll() {
                self.disk_check = None;
                self.apply_disk_check(res);
            }
        } else if self.last_disk_check.elapsed() > Duration::from_secs(3) {
            self.last_disk_check = Instant::now();
            let list: Vec<(u64, PathBuf)> = self
                .tabs
                .iter()
                .filter(|t| matches!(t.body, Body::Text(_) | Body::Large(_)))
                .filter_map(|t| t.path.clone().map(|p| (t.id, p)))
                .collect();
            if !list.is_empty() {
                let fs = self.fs.clone();
                self.disk_check = Some(Bg::spawn(&self.ctx, "stat", move |_| {
                    list.into_iter().map(|(id, p)| (id, fs.stamp(&p).ok())).collect()
                }));
            }
        }
        // persistence
        if let Some(p) = self.persist.as_mut() {
            if let Some(done) = p.poll() {
                self.persist = None;
                self.persisted(done);
            }
        }
        let dirty_texts = self.tabs.iter().any(|t| matches!(&t.body, Body::Text(x) if x.dirty_since.is_some_and(|d| d.elapsed() > Duration::from_millis(250)) && x.backup_version != x.doc.version + 1));
        // the unsaved text is written about twice a second (a bigger text less often)
        let big = self
            .tabs
            .iter()
            .map(|t| match &t.body {
                Body::Text(x) if x.doc.is_dirty() => x.doc.len_chars(),
                _ => 0,
            })
            .max()
            .unwrap_or(0);
        let backup_every = Duration::from_millis(500 + (big / 40_000) as u64);
        if self.persist.is_none()
            && (self.session_dirty && self.last_persist.elapsed() > Duration::from_millis(500)
                || dirty_texts && self.last_persist.elapsed() > backup_every)
        {
            self.persist_async();
        }
        if let Some((_, t)) = &self.toast {
            if t.elapsed() > Duration::from_secs(5) {
                self.toast = None;
            } else {
                self.ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
    }

    fn apply_disk_check(&mut self, res: Vec<(u64, Option<Stamp>)>) {
        let mut reloads = vec![];
        for (id, now) in res {
            let Some(i) = self.tabs.iter().position(|t| t.id == id) else { continue };
            if let Body::Large(l) = &mut self.tabs[i].body {
                // (a read-only view of a file that changed: what it shows is no longer what is there)
                l.changed = l.file.stamp.is_some() && now != l.file.stamp;
                continue;
            }
            let Body::Text(x) = &mut self.tabs[i].body else { continue };
            if x.save.is_some() {
                continue;
            }
            match (now, x.stamp) {
                (Some(n), Some(old)) if n != old => {
                    if x.doc.is_dirty() {
                        if !x.notices.contains(&Notice::DiskChangedDirty) {
                            x.notices.push(Notice::DiskChangedDirty);
                        }
                    } else {
                        reloads.push(i);
                    }
                }
                (None, Some(_)) => {
                    if !x.notices.contains(&Notice::DiskGone) {
                        x.notices.push(Notice::DiskGone);
                    }
                }
                _ => {}
            }
        }
        for i in reloads {
            self.reload(i, None);
            self.say(t!("toast.reloaded"));
        }
    }

    // ------------------------------------------------------------------ find

    pub fn open_find(&mut self, replace: bool) {
        self.find.open = true;
        self.find.replace_mode = replace;
        self.find.focus = true;
        let sel = match self.tabs.get(self.active).map(|t| &t.body) {
            Some(Body::Text(t)) => {
                let s = t.doc.primary();
                (!s.is_empty() && s.end() - s.start() < 200)
                    .then(|| t.doc.slice_string(s.range()))
                    .filter(|s| !s.contains('\n'))
            }
            _ => None,
        };
        if let Some(s) = sel {
            self.find.opts.pattern = if self.find.opts.regex { axross_notepad_core::regex::escape(&s) } else { s };
        }
    }

    pub fn find_step(&mut self, forward: bool) {
        if self.find.compile().is_none() {
            return;
        }
        let re = self.find.regex.clone().unwrap();
        let ctx = self.ctx.clone();
        match self.tabs.get_mut(self.active).map(|t| &mut t.body) {
            Some(Body::Text(t)) => {
                let s = t.doc.primary();
                let from = if forward { s.end() } else { s.start() };
                self.find.step = Some(find::spawn_step(&ctx, t.doc.rope.clone(), re, from, forward));
                self.find.status = t!("find.status.searching");
            }
            Some(Body::Large(l)) => {
                let Ok(bre) = self.find.opts.compile_bytes() else { return };
                let file = l.file.clone();
                let from = l
                    .found
                    .map(|f| if forward { f.1 } else { f.0 })
                    .unwrap_or_else(|| file.offset_of_line(l.top as u64).unwrap_or(0));
                let progress = Arc::new(std::sync::atomic::AtomicU64::new(0));
                self.find.status = t!("find.status.searching");
                self.large_find = Some(Bg::spawn(&ctx, "find-large", move |cancel: &AtomicBool| {
                    let r = file.find(&bre, from, cancel, &progress)?;
                    if r.is_some() {
                        return Ok(r);
                    }
                    file.find(&bre, 0, cancel, &progress)
                }));
            }
            _ => {}
        }
    }

    fn poll_find(&mut self) {
        if let Some(j) = self.find.step.as_mut() {
            if let Some(r) = j.poll() {
                self.find.step = None;
                match r {
                    Step::Found { range, wrapped } => {
                        let add = std::mem::take(&mut self.add_mode);
                        let mut note = if wrapped { t!("find.status.wrapped") } else { String::new() };
                        if let Some(Body::Text(t)) = self.tabs.get_mut(self.active).map(|t| &mut t.body) {
                            if add {
                                if t.doc
                                    .sels
                                    .iter()
                                    .any(|s| s.range() == range || (s.start() < range.end && range.start < s.end()))
                                {
                                    note = t!("find.status.no_other");
                                } else {
                                    t.doc.add_selection(range);
                                }
                            } else {
                                t.doc.sels = vec![Sel { anchor: range.start, head: range.end }];
                            }
                            t.view.reveal = true;
                        }
                        if !note.is_empty() && add {
                            self.say(note.clone());
                        }
                        self.find.status = note;
                    }
                    Step::NotFound => {
                        self.add_mode = false;
                        self.find.status = t!("find.no_match")
                    }
                    Step::Cancelled => {
                        self.add_mode = false;
                        self.find.status = String::new()
                    }
                }
            }
        }
        if let Some(j) = self.large_find.as_mut() {
            if let Some(r) = j.poll() {
                self.large_find = None;
                match (r, self.tabs.get_mut(self.active).map(|t| &mut t.body)) {
                    (Ok(Some((a, b))), Some(Body::Large(l))) => {
                        l.found = Some((a, b));
                        self.find.status = String::new();
                        if let Ok(line) = l.file.line_of_offset(a) {
                            l.top = (line as f64 - 4.0).max(0.0);
                            self.find.status = t!("find.status.found_on_line", line = line + 1);
                        }
                    }
                    (Ok(None), _) => self.find.status = t!("find.no_match"),
                    (Err(e), _) if e.kind() == std::io::ErrorKind::Interrupted => self.find.status = String::new(),
                    (Err(e), _) => self.find.status = e.to_string(),
                    _ => {}
                }
            }
        }
        if let Some(j) = self.find.count.as_mut() {
            if let Some((n, cancelled)) = j.poll() {
                self.find.count = None;
                if !cancelled {
                    self.find.total = Some(n);
                }
            }
        }
        if let Some(j) = self.find.replace_all.as_mut() {
            if let Some((version, edits)) = j.poll() {
                self.find.replace_all = None;
                let n = edits.len();
                if let Some(Tab { id, body: Body::Text(t), .. }) = self.tabs.get_mut(self.active) {
                    if t.doc.version == version && n > 0 {
                        let (id, marker) = (*id, t.doc.begin_batch());
                        self.edit_jobs.push(EditJob {
                            tab_id: id,
                            end: n,
                            total: n,
                            edits,
                            marker,
                            done: EditDone::ReplaceAll,
                        });
                        self.find.status = t!("find.status.replacing_n", n = n);
                    } else if n == 0 {
                        self.find.status = t!("find.no_match");
                    } else {
                        self.find.status = t!("find.status.changed_meanwhile");
                    }
                }
            }
        }
    }

    /// Keep the match count and the visible matches current.
    fn refresh_find(&mut self, view_chars: Option<(usize, usize)>) {
        if !self.find.open {
            return;
        }
        let Some(re) = self.find.current().cloned() else {
            self.find.total = None;
            self.find.visible.clear();
            return;
        };
        let (version, tabid) = match self.tabs.get(self.active) {
            Some(Tab { id, body: Body::Text(t), .. }) => (t.doc.version, *id),
            _ => {
                self.find.visible.clear();
                return;
            }
        };
        let key = (tabid, version, self.find.opts.clone());
        if self.find.counted_for.as_ref() != Some(&key) && self.find.count.is_none() {
            self.find.counted_for = Some(key);
            self.find.total = None;
            if let Some(Body::Text(t)) = self.tabs.get(self.active).map(|t| &t.body) {
                self.find.count = Some(find::spawn_count(&self.ctx, t.doc.rope.clone(), re.clone()));
            }
        } else if self
            .find
            .counted_for
            .as_ref()
            .is_some_and(|k| (k.0, k.1) != (tabid, version) || k.2 != self.find.opts)
            && self.find.count.is_some()
        {
            self.find.count = None; // cancel; the next frame starts the new count
        }
        if let (Some((a, b)), Some(Body::Text(t))) = (view_chars, self.tabs.get(self.active).map(|t| &t.body)) {
            let key = (version, a, b, self.find.opts.clone());
            if self.find.visible_key.as_ref() != Some(&key) {
                self.find.visible = axross_notepad_core::search::matches_in(&t.doc.rope, &re, a..b, 2000);
                self.find.visible_key = Some(key);
            }
        }
    }

    pub fn replace_current(&mut self) {
        let Some(re) = self.find.compile().cloned() else { return };
        let expand = self.find.opts.regex;
        let template = self.find.replace.clone();
        if let Some(Body::Text(t)) = self.tabs.get_mut(self.active).map(|t| &mut t.body) {
            let s = t.doc.primary();
            if !s.is_empty() {
                let text = t.doc.slice_string(s.range());
                let whole = re.find(&text).is_some_and(|m| m.start() == 0 && m.end() == text.len());
                if whole {
                    let r = axross_notepad_core::search::replacement(&t.doc.rope, &re, &s.range(), &template, expand);
                    t.doc.apply(vec![(s.range(), r)], Kind::Other, None);
                    t.after_edit();
                }
            }
        }
        self.find_step(true);
    }

    pub fn replace_all(&mut self) {
        let Some(re) = self.find.compile().cloned() else { return };
        if let Some(Body::Text(t)) = self.tabs.get(self.active).map(|t| &t.body) {
            self.find.replace_all = Some(find::spawn_replace_all(
                &self.ctx,
                t.doc.rope.clone(),
                t.doc.version,
                re,
                self.find.replace.clone(),
                self.find.opts.regex,
            ));
            self.find.status = t!("find.status.replacing");
        }
    }

    // ------------------------------------------------------------------ one frame

    /// The update's work and what follows from it, each frame.
    fn update_frame(&mut self, ctx: &egui::Context) {
        let mode = crate::updater::mode_of(&self.settings);
        self.updater.background(ctx, mode);
        if let Some(notice) = self.updater.take_notice() {
            self.say(notice);
        }
        if let Some(installed) = self.updater.take_restart() {
            self.request_restart(installed);
        }
        // (not at the first frame: a new version that draws and then ends is put back, and the old
        // one is to restore the session too)
        if self.restored_once {
            if self.started.elapsed() >= self.restore_note_for {
                self.restored_once = false;
                let store = self.store.clone();
                std::thread::spawn(move || store.clear_restore_once());
            } else {
                ctx.request_repaint_after(self.restore_note_for);
            }
        }
    }

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let _frame = crate::diag::heartbeat();
        self.poll();
        let ctx = ui.ctx().clone();
        self.quit_keys(&ctx);
        self.hold_close(&ctx);
        self.poll_quit();
        self.update_frame(&ctx);
        self.shortcuts(ui);
        crate::chrome::menu_bar(self, ui);
        crate::chrome::tab_strip(self, ui);
        crate::chrome::status_bar(self, ui);
        if self.find.open {
            crate::chrome::find_bar(self, ui);
        }
        self.results_panel(ui);
        let mut view_chars = None;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::editor_bg(self.dark()))).show(ui, |ui| {
            view_chars = self.body(ui);
        });
        self.refresh_find(view_chars);
        crate::chrome::modals(self, ui);
        self.drops(ui);
        self.update_window_title(ui);
        if let Some(d) = self.picker.take() {
            let mut d = d;
            let mut done = None;
            egui::Window::new(match d.mode {
                Mode::Open if self.compare_pick => t!("picker.title.compare"),
                Mode::Open => t!("picker.title.open"),
                Mode::Folder => t!("picker.title.folder"),
                Mode::SaveAs => t!("picker.title.save_as"),
            })
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .fixed_size([560.0, 480.0])
            .show(ui.ctx(), |ui| {
                done = d.ui(ui, self.dark());
            });
            match done {
                None => self.picker = Some(d),
                Some(None) => {
                    self.compare_pick = false;
                    self.folder_pick = false;
                }
                Some(Some(Done::Open(v))) if self.compare_pick => {
                    self.compare_pick = false;
                    if let Some(p) = v.first() {
                        self.compare_with_file(p, false);
                    }
                }
                Some(Some(Done::Open(v))) => v.iter().for_each(|p| self.open_path(p)),
                Some(Some(Done::Folder(p))) => {
                    self.folder_pick = false;
                    self.results.fif.folder = p.display().to_string();
                }
                Some(Some(Done::Save(p))) => {
                    let i = self.active;
                    self.save(i, Some(p));
                }
            }
        }
        if self.updater.window(&ctx, &mut self.settings.update_mode) {
            let _ = self.store.save_settings(&self.settings);
        }
        self.quit_dialog(&ctx);
    }

    fn body(&mut self, ui: &mut egui::Ui) -> Option<(usize, usize)> {
        let dark = self.dark();
        let keyboard_elsewhere = self.modal.is_some()
            || self.quit.asking
            || self.picker.is_some()
            || (self.find.open && self.find.focus)
            || self.macro_run.is_some()
            || !self.edit_jobs.is_empty()
            || self.tabs.get(self.active).is_some_and(|t| matches!(&t.body, Body::Text(x) if x.doc.slicing()));
        let find_open = self.find.open;
        let active_i = self.active;
        let ctx = ui.ctx().clone();
        let settings = self.settings.clone();
        let visible = self.find.visible.clone();
        let mut view_chars = None;
        let mut font_delta = 0.0;
        let mut clicked = false;
        let mut message = None;
        let mut start_large_edit = None;
        let mut reload = None;
        let mut overwrite: Option<usize> = None;
        let mut rec_cmds: Vec<Command> = vec![];
        let mut cancel_load = false;
        let mut editor_id = None;
        let mut save_side = None;
        let p = if dark { &theme::DARK } else { &theme::LIGHT };
        // the other text of a split is taken out of its tab while both panes are drawn
        let mut other_taken: Option<(usize, Body)> = None;
        if let Some(oid) = self.split.as_ref().and_then(|s| s.other) {
            if let Some(j) = self.tabs.iter().position(|t| t.id == oid) {
                if j != active_i && active_i < self.tabs.len() && matches!(self.tabs[j].body, Body::Text(_)) {
                    other_taken = Some((j, std::mem::replace(&mut self.tabs[j].body, Body::Failed(String::new()))));
                }
            }
        }
        let split_cfg = self.split.as_ref().map(|s| (s.side_by_side, s.ratio, s.sync));
        let mut new_ratio = None;
        let Some(tab) = self.tabs.get_mut(active_i) else {
            crate::chrome::welcome(self, ui);
            return None;
        };
        let title = tab.title.clone();
        match &mut tab.body {
            Body::Loading(l) => {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(ui.available_height() / 3.0);
                        ui.label(egui::RichText::new(t!("loading.opening", title = title.as_str())).size(18.0));
                        ui.add_space(8.0);
                        ui.add(egui::ProgressBar::new(l.progress.fraction()).desired_width(320.0).fill(p.accent));
                        ui.add_space(8.0);
                        if ui.button(t!("button.cancel")).clicked() {
                            cancel_load = true;
                        }
                    });
                });
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Body::Failed(msg) => {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() / 3.0);
                    ui.label(egui::RichText::new(t!("error.open_title")).size(18.0));
                    ui.add_space(6.0);
                    ui.colored_label(p.bad, msg.as_str());
                    ui.add_space(10.0);
                    if ui.button(t!("menu.file.close_tab")).clicked() {
                        clicked = true;
                        reload = Some(usize::MAX);
                    }
                });
            }
            Body::Large(l) => {
                let cx = Ctx { s: &settings, dark, matches: &[], active_match: None, keyboard_elsewhere };
                if l.file.indexed_fraction() < 1.0 {
                    ctx.request_repaint_after(Duration::from_millis(80));
                }
                let o = ui.scope(|ui| {
                    egui::Panel::top("large-banner")
                        .show_separator_line(false)
                        .frame(egui::Frame::new().fill(p.cool_soft).inner_margin(egui::Margin::symmetric(14, 3)))
                        .show(ui, |ui| {
                            ui.spacing_mut().interact_size.y = 24.0;
                            ui.spacing_mut().button_padding = egui::vec2(10.0, 2.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(t!("banner.large", size = crate::picker::human(l.file.len)))
                                        .color(p.cool),
                                );
                                if l.changed {
                                    ui.label(egui::RichText::new(t!("banner.large_changed")).color(p.bad));
                                    if ui.button(t!("button.reload")).clicked() {
                                        reload = Some(active_i);
                                    }
                                }
                                if !l.file.index_done() {
                                    ui.label(
                                        egui::RichText::new(t!(
                                            "banner.large_counting",
                                            pct = format!("{:.0}", l.file.indexed_fraction() * 100.0)
                                        ))
                                        .color(p.muted),
                                    );
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if l.file.len < (2u64 << 30) && ui.button(t!("banner.large_edit")).clicked() {
                                        start_large_edit = Some(active_i);
                                    }
                                });
                            });
                        });
                    editor::large_viewer(ui, l, &cx)
                });
                font_delta = o.inner.font_delta;
                clicked = o.inner.clicked;
                editor_id = o.inner.id;
            }
            Body::Diff(d) => {
                let o = crate::diff_view::show(ui, d, dark, &settings);
                font_delta = o.font_delta;
                message = o.message;
                save_side = o.save;
                clicked = true;
            }
            Body::Text(t) => {
                // notices
                let mut dismiss = None;
                let mut action = None;
                for (i, n) in t.notices.iter().enumerate() {
                    let (text, act): (String, Option<String>) = match n {
                        Notice::DiskChangedDirty => (t!("notice.disk_changed_dirty"), Some(t!("menu.file.reload"))),
                        Notice::DiskGone => (t!("notice.disk_gone"), None),
                        Notice::Binary => (t!("notice.binary"), None),
                        Notice::FellBack => (t!("notice.fell_back"), None),
                        Notice::MixedEol => (t!("notice.mixed_eol"), None),
                        Notice::SaveChanged => (t!("notice.save_changed"), Some(t!("button.overwrite"))),
                        Notice::SaveReadOnly => (t!("notice.save_read_only"), Some(t!("button.overwrite_anyway"))),
                        Notice::SaveFailed(why) => (t!("notice.save_failed", detail = why.as_str()), None),
                        Notice::RestoreFailed(why) => (t!("notice.restore_failed", detail = why.as_str()), None),
                    };
                    egui::Panel::top(format!("notice{i}"))
                        .show_separator_line(false)
                        .frame(egui::Frame::new().fill(p.accent_soft).inner_margin(egui::Margin::symmetric(14, 6)))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(text).color(p.ink2));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button(t!("button.dismiss")).clicked() {
                                        dismiss = Some(i);
                                    }
                                    if let Some(a) = act {
                                        if ui.small_button(a.as_str()).clicked() {
                                            action = Some(i);
                                        }
                                    }
                                });
                            });
                        });
                }
                if let Some(i) = action {
                    if matches!(t.notices[i], Notice::SaveChanged | Notice::SaveReadOnly) {
                        t.force_overwrite = true;
                        overwrite = Some(active_i);
                        t.notices.remove(i);
                    } else {
                        // (the notice stays until the file was read)
                        reload = Some(active_i);
                    }
                } else if let Some(i) = dismiss {
                    t.notices.remove(i);
                }
                let cx = Ctx {
                    s: &settings,
                    dark,
                    matches: if find_open { &visible } else { &[] },
                    active_match: Some(t.doc.primary()).map(|s| s.range()),
                    keyboard_elsewhere,
                };
                let mut o = match split_cfg {
                    None => editor::text_editor(ui, t, &cx),
                    Some((side_by_side, ratio, _sync)) => {
                        let full = ui.available_rect_before_wrap();
                        let (ra, rb, div) = split_rects(full, side_by_side, ratio);
                        let o1 = ui
                            .scope_builder(egui::UiBuilder::new().id_salt("pane-a").max_rect(ra), |ui| {
                                editor::text_editor(ui, t, &cx)
                            })
                            .inner;
                        let o2;
                        if let Some((_, Body::Text(ot))) = other_taken.as_mut() {
                            let cx2 = Ctx {
                                s: &settings,
                                dark,
                                matches: &[],
                                active_match: Some(ot.doc.primary()).map(|s| s.range()),
                                keyboard_elsewhere,
                            };
                            o2 = ui
                                .scope_builder(egui::UiBuilder::new().id_salt("pane-b").max_rect(rb), |ui| {
                                    editor::text_editor(ui, ot, &cx2)
                                })
                                .inner;
                        } else {
                            std::mem::swap(&mut t.view, &mut t.view2);
                            o2 = ui
                                .scope_builder(egui::UiBuilder::new().id_salt("pane-b").max_rect(rb), |ui| {
                                    editor::text_editor(ui, t, &cx)
                                })
                                .inner;
                            std::mem::swap(&mut t.view, &mut t.view2);
                        }
                        // the divider
                        let r = ui.interact(div, ui.scope_id().with("split-divider"), egui::Sense::drag());
                        let col = if r.hovered() || r.dragged() { p.accent } else { p.rule };
                        ui.painter().rect_filled(div, 0.0, col);
                        if r.hovered() || r.dragged() {
                            ui.ctx().set_cursor_icon(if side_by_side {
                                egui::CursorIcon::ResizeHorizontal
                            } else {
                                egui::CursorIcon::ResizeVertical
                            });
                        }
                        if r.dragged() {
                            let total = if side_by_side { full.width() } else { full.height() };
                            let d = if side_by_side { r.drag_delta().x } else { r.drag_delta().y };
                            new_ratio = Some((ratio + d / total).clamp(0.15, 0.85));
                        }
                        ui.allocate_rect(full, egui::Sense::hover());
                        let mut o = o1;
                        o.edited |= o2.edited;
                        o.clicked |= o2.clicked;
                        o.font_delta += o2.font_delta;
                        o.message = o.message.or(o2.message);
                        o.commands.extend(o2.commands);
                        o
                    }
                };
                font_delta = o.font_delta;
                clicked = o.clicked;
                editor_id = o.id;
                message = o.message.take();
                rec_cmds = std::mem::take(&mut o.commands);
                if o.edited {
                    self.session_dirty = true;
                    self.find.visible_key = None;
                }
                let m = editor::metrics(ui, settings.font_size);
                let first = t.view.top.floor() as usize;
                let last = (first + (ui.min_rect().height() / m.lh) as usize + 3).min(t.doc.line_count());
                let a = t.doc.rope.line_to_char(first);
                let b = if last >= t.doc.line_count() { t.doc.len_chars() } else { t.doc.rope.line_to_char(last) };
                view_chars = Some((a, b));
                if find_open && !visible.is_empty() {}
            }
        }
        self.editor_id = editor_id;
        if let Some((j, b)) = other_taken {
            if let Some(tb) = self.tabs.get_mut(j) {
                tb.body = b;
            }
        }
        if let Some(r) = new_ratio {
            if let Some(sp) = self.split.as_mut() {
                sp.ratio = r;
            }
        }
        self.sync_split_scroll();
        if let Some(r) = self.recorder.as_mut() {
            for c in rec_cmds {
                r.push(c);
            }
        }
        if let Some(right) = save_side {
            self.save_diff_side(active_i, right, false);
        }
        if let Some(m) = message {
            self.say(m);
        }
        if font_delta != 0.0 {
            self.settings.font_size = (self.settings.font_size + font_delta).clamp(8.0, 40.0);
        }
        if let Some(i) = start_large_edit {
            self.load_large_for_editing(i);
        }
        if cancel_load {
            self.cancel_load(active_i);
        }
        if let Some(i) = overwrite {
            self.save(i, None);
        }
        match reload {
            Some(usize::MAX) => self.close_tab(active_i, true),
            Some(i) => self.request_reload(i, None),
            None => {}
        }
        if clicked && self.find.focus && !self.find.open {
            self.find.focus = false;
        }
        view_chars
    }

    /// Synchronised scrolling of the two panes: whichever moved drags the other by the same amount.
    fn sync_split_scroll(&mut self) {
        let Some(sp) = self.split.as_ref() else { return };
        let (other, sync) = (sp.other, sp.sync);
        let Some(ai) = self.tabs.get(self.active).map(|_| self.active) else { return };
        let oj = other.and_then(|id| self.tabs.iter().position(|t| t.id == id));
        let tops = match (&self.tabs[ai].body, oj.map(|j| &self.tabs[j].body)) {
            (Body::Text(t), Some(Body::Text(o))) => Some((t.view.top, o.view.top)),
            (Body::Text(t), None) if other.is_none() => Some((t.view.top, t.view2.top)),
            _ => None,
        };
        let Some((a, b)) = tops else { return };
        let last = sp.last_tops;
        let (da, db) = (a - last.0, b - last.1);
        let (mut na, mut nb) = (a, b);
        if sync {
            if da != 0.0 && db == 0.0 {
                nb = (b + da).max(0.0);
            } else if db != 0.0 && da == 0.0 {
                na = (a + db).max(0.0);
            }
            if na != a || nb != b {
                match (oj, &mut self.tabs[ai].body) {
                    (None, Body::Text(t)) => {
                        t.view.top = na;
                        t.view2.top = nb;
                    }
                    (Some(j), Body::Text(t)) => {
                        t.view.top = na;
                        if let Body::Text(o) = &mut self.tabs[j].body {
                            o.view.top = nb;
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(sp) = self.split.as_mut() {
            sp.last_tops = (na, nb);
        }
    }

    /// Files dropped on the window open in tabs (several at once: one tab each).
    fn drops(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let (dropped, hovering) = ctx.input(|i| (i.raw.dropped_files.clone(), !i.raw.hovered_files.is_empty()));
        if hovering {
            let screen = ctx.content_rect();
            let p = ui.painter();
            p.rect_filled(screen, 0.0, egui::Color32::from_black_alpha(110));
            p.text(
                screen.center(),
                egui::Align2::CENTER_CENTER,
                t!("drop.to_open"),
                egui::FontId::proportional(22.0),
                egui::Color32::WHITE,
            );
        }
        for f in dropped {
            let path = f.path().to_path_buf();
            if path.is_absolute() {
                self.open_path(&path);
            }
        }
    }

    /// The window title: `*name - axross-notepad` while the text holds changes.
    fn update_window_title(&mut self, ui: &mut egui::Ui) {
        let title = match self.tabs.get(self.active) {
            Some(t) => {
                let dirty = match &t.body {
                    Body::Text(x) => x.unsaved(t.path.as_deref()),
                    Body::Diff(d) => d.left.doc.is_dirty() || d.right.doc.is_dirty(),
                    _ => false,
                };
                let name = match &t.path {
                    Some(p) => safe_title(&p.display().to_string()),
                    None => safe_title(&t.title),
                };
                format!("{}{} - axross-notepad", if dirty { "*" } else { "" }, name)
            }
            None => "axross-notepad".to_string(),
        };
        if title != self.window_title {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    fn shortcuts(&mut self, ui: &mut egui::Ui) {
        use egui::{Key, KeyboardShortcut as K, Modifiers as M};
        let ctx = ui.ctx().clone();
        let hit = |m: M, k: Key| ctx.input_mut(|i| i.consume_shortcut(&K::new(m, k)));
        let cmd = M::COMMAND;
        let cmd_shift = M::COMMAND | M::SHIFT;
        if self.modal.is_some() || self.picker.is_some() || self.quit.asking {
            return;
        }
        if hit(cmd, Key::N) {
            self.new_tab();
        }
        if hit(cmd, Key::O) {
            let dir = self.current_folder();
            self.picker = Some(Picker::new(&self.ctx, Mode::Open, dir, String::new()));
        }
        if hit(cmd_shift, Key::S) {
            self.save_as_dialog();
        } else if hit(cmd, Key::S) {
            let i = self.active;
            self.save(i, None);
        }
        if hit(cmd, Key::W) {
            let i = self.active;
            self.close_tab(i, false);
        }
        // a text field (the find bar, a dialog) has the keys, not the text area
        let wants_text = ctx.memory(|m| m.focused()).is_some_and(|f| Some(f) != self.editor_id);
        if hit(cmd_shift, Key::F) {
            self.open_fif();
        } else if hit(cmd, Key::F) {
            self.open_find(false);
        }
        if hit(cmd, Key::H) {
            self.open_find(true);
        }
        if hit(cmd, Key::G) {
            self.modal = Some(Modal::Goto(String::new()));
        }
        if hit(M::SHIFT, Key::F3) {
            self.record(Command::FindPrev);
            self.find_step(false);
        } else if hit(M::NONE, Key::F3) {
            self.record(Command::FindNext);
            self.find_step(true);
        }
        // bookmarks, marks, more cursors, folds, macros, split (Notepad++'s keys where it has them)
        if hit(M::CTRL | M::SHIFT, Key::F2) {
            self.clear_bookmarks_here();
        } else if hit(M::CTRL, Key::F2) {
            self.toggle_bookmark();
        } else if hit(M::SHIFT, Key::F2) {
            self.goto_bookmark(false);
        } else if hit(M::NONE, Key::F2) {
            self.goto_bookmark(true);
        }
        if !wants_text {
            if hit(cmd_shift, Key::D) {
                if let Some(t) = self.text() {
                    t.doc.duplicate_line();
                    t.after_edit();
                }
                self.record(Command::DuplicateLine);
            } else if hit(cmd, Key::D) {
                self.add_next_occurrence();
            }
            if hit(cmd_shift, Key::L) {
                self.select_all_occurrences();
            }
            if hit(cmd_shift, Key::M) {
                self.clear_marks();
            } else if hit(cmd, Key::M) {
                self.mark_all();
            }
            if hit(M::ALT | M::SHIFT, Key::Num0) {
                self.fold_all(false);
            } else if hit(M::ALT, Key::Num0) {
                self.fold_all(true);
            }
            if hit(cmd_shift, Key::R) {
                self.toggle_recording();
            }
            if hit(cmd_shift, Key::P) {
                self.play_last_macro(axross_notepad_core::macros::Repeat::Times(1));
            }
            if hit(cmd, Key::Backslash) {
                if self.split.is_some() {
                    self.split = None;
                } else {
                    self.split_same(true);
                }
            }
        }
        if hit(M::NONE, Key::F1) {
            self.modal = Some(Modal::Shortcuts);
        }
        if hit(M::CTRL, Key::Tab) && self.tabs.len() > 1 {
            self.active = (self.active + 1) % self.tabs.len();
        }
        if hit(M::CTRL | M::SHIFT, Key::Tab) && self.tabs.len() > 1 {
            self.active = (self.active + self.tabs.len() - 1) % self.tabs.len();
        }
        if hit(cmd, Key::Equals) || hit(cmd | M::SHIFT, Key::Equals) {
            self.settings.font_size = (self.settings.font_size + 1.0).min(40.0);
        }
        if hit(cmd, Key::Minus) {
            self.settings.font_size = (self.settings.font_size - 1.0).max(8.0);
        }
        if hit(cmd, Key::Num0) {
            self.settings.font_size = 14.0;
        }
        if self.macro_run.is_some() && hit(M::NONE, Key::Escape) {
            self.cancel_macro();
        }
        if self.find.open && hit(M::NONE, Key::Escape) {
            self.find.open = false;
            self.find.focus = false;
            if let Some(Body::Text(t)) = self.tabs.get_mut(self.active).map(|t| &mut t.body) {
                t.view.want_focus = true;
            }
        }
    }

    pub fn set_theme(&mut self, t: Theme) {
        self.settings.theme = t;
        theme::apply(&self.ctx, t == Theme::Dark);
        let _ = self.store.save_settings(&self.settings);
    }

    pub fn goto_line(&mut self, text: &str) {
        let mut it = text.trim().split([':', ',']);
        let Some(line) = it.next().and_then(|l| l.trim().parse::<u64>().ok()) else { return };
        let col = it.next().and_then(|c| c.trim().parse::<usize>().ok()).unwrap_or(1);
        match self.tabs.get_mut(self.active).map(|t| &mut t.body) {
            Some(Body::Text(t)) => {
                let l = (line.saturating_sub(1) as usize).min(t.doc.line_count() - 1);
                let at = t.doc.pos(l, col.saturating_sub(1));
                t.doc.sels = vec![axross_notepad_core::doc::Sel::caret(at)];
                t.view.reveal = true;
                t.view.top = (l as f64 - 8.0).max(0.0);
            }
            Some(Body::Large(l)) => {
                l.top = line.saturating_sub(1).min(l.file.line_count().saturating_sub(1)) as f64;
            }
            _ => {}
        }
    }

    pub fn set_encoding(&mut self, e: Encoding) {
        if let Some(t) = self.text() {
            t.encoding = e;
            t.dirty_since = Some(Instant::now());
            // an encoding change is a change of the file: make the buffer dirty
            let n = t.doc.len_chars();
            if n == 0 {
                t.doc.insert_text(" ");
                t.doc.backspace();
            } else {
                let first = t.doc.slice_string(0..1);
                t.doc.apply(vec![(0..1, first)], Kind::Other, None);
            }
            t.after_edit();
        }
    }

    pub fn set_eol(&mut self, e: LineEnding) {
        if let Some(t) = self.text() {
            // a file that was kept as it is: its CR characters become the chosen style's
            if t.raw_eol {
                t.doc.normalize_line_endings();
                t.raw_eol = false;
            }
            t.eol = e;
            t.mixed_eol = false;
            t.notices.retain(|n| *n != Notice::MixedEol);
            let n = t.doc.len_chars();
            if n > 0 {
                let first = t.doc.slice_string(0..1);
                t.doc.apply(vec![(0..1, first)], Kind::Other, None);
                t.after_edit();
            } else {
                t.doc.insert_text(" ");
                t.doc.backspace();
                t.after_edit();
            }
        }
    }
}

/// A file name for the tab strip: control characters (a newline would break the layout) and
/// the bidi controls that reorder text become `?`.
fn safe_title(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control()
                || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}')
            {
                '?'
            } else {
                c
            }
        })
        .collect()
}

fn empty_loaded() -> loader::Loaded {
    loader::Loaded {
        rope: Rope::new(),
        encoding: Encoding::UTF8,
        eol: LineEnding::Lf,
        mixed_eol: false,
        raw_eol: false,
        stamp: Stamp::default(),
        hash: 0,
        binary: false,
        fell_back: false,
    }
}
