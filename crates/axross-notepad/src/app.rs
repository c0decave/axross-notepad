//! The application: tabs, menus, find bar, dialogs, session, background results.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axross_notepad_core::doc::{Document, Kind};
use axross_notepad_core::encoding::{Encoding, LineEnding};
use axross_notepad_core::lang::Lang;
use axross_notepad_core::loader::{self, Progress, Stamp};
use axross_notepad_core::ropey::Rope;
use axross_notepad_core::session::{SessionData, Settings, Store, TabState, Theme};

use crate::bg::Bg;
use crate::editor::{self, Ctx};
use crate::find::{self, Find, Step};
use crate::picker::{Done, Mode, Picker};
use crate::tab::{Body, LargeTab, Notice, Tab, TextTab, restore_selection, selection_state, start_load};
use crate::theme;

pub type DeskResult = (Result<crate::desktop_entry::Report, String>, crate::desktop_entry::State);
type DiskStamps = Vec<(u64, Option<Stamp>)>;
pub type LargeFind = std::io::Result<Option<(u64, u64)>>;

pub enum Modal {
    Goto(String),
    ConfirmClose(u64),
    Prefs,
    About,
}

pub struct App {
    pub ctx: egui::Context,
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
    persist: Option<Bg<()>>,
    last_persist: Instant,
    session_dirty: bool,
    disk_check: Option<Bg<DiskStamps>>,
    last_disk_check: Instant,
    pub large_find: Option<Bg<LargeFind>>,
    pub quit: bool,
    /// Tabs to close as soon as their save is done.
    pub pending_close: Vec<u64>,
    pub desk_state: Option<crate::desktop_entry::State>,
    pub desk_task: Option<crate::desktop_entry::Task<crate::desktop_entry::State>>,
    pub desk_op: Option<crate::desktop_entry::Task<DeskResult>>,
}

fn untitled_name(n: u32) -> String {
    format!("new {n}")
}

impl App {
    pub fn new(ctx: &egui::Context, store: Store, restore: bool) -> App {
        let settings = store.load_settings();
        theme::apply(ctx, settings.theme == Theme::Dark);
        let mut a = App {
            ctx: ctx.clone(),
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
            disk_check: None,
            last_disk_check: Instant::now(),
            large_find: None,
            quit: false,
            pending_close: vec![],
            desk_state: None,
            desk_task: None,
            desk_op: None,
        };
        if restore && a.settings.restore_session {
            a.restore_session();
        }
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
        self.tabs.push(Tab { id, title: untitled_name(n), path: None, body: Body::Text(Box::new(t)), pinned: false });
        self.active = self.tabs.len() - 1;
        self.session_dirty = true;
    }

    pub fn open_path(&mut self, path: &Path) {
        self.open_with(path, None, None);
    }

    fn open_with(&mut self, path: &Path, force: Option<Encoding>, restore: Option<TabState>) {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(i) = self.tabs.iter().position(|t| t.path.as_deref() == Some(path.as_path())) {
            self.active = i;
            return;
        }
        let title =
            path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        let id = restore.as_ref().map(|r| r.id).unwrap_or_else(|| self.alloc_id());
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let body = if size > self.settings.large_file_bytes && is_ascii_compatible(&path) {
            match LargeTab::open(&path, &self.ctx) {
                Ok(l) => Body::Large(Box::new(l)),
                Err(e) => Body::Failed(format!("{}: {e}", path.display())),
            }
        } else {
            Body::Loading(start_load(&self.ctx, &path, force, restore))
        };
        self.tabs.push(Tab { id, title, path: Some(path), body, pinned: false });
        self.active = self.tabs.len() - 1;
        self.session_dirty = true;
    }

    /// Open a big file for editing: read it into memory, in the background.
    pub fn load_large_for_editing(&mut self, i: usize) {
        let Some(t) = self.tabs.get_mut(i) else { return };
        let Some(p) = t.path.clone() else { return };
        t.body = Body::Loading(start_load(&self.ctx, &p, None, None));
    }

    pub fn reload(&mut self, i: usize, force: Option<Encoding>) {
        let Some(t) = self.tabs.get_mut(i) else { return };
        let Some(p) = t.path.clone() else { return };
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
                pinned: false,
            }),
            _ => None,
        };
        t.body = Body::Loading(start_load(&self.ctx, &p, force, restore));
    }

    fn finish_load(&mut self, i: usize, r: std::io::Result<loader::Loaded>, restore: Option<TabState>) {
        let path = self.tabs[i].path.clone();
        match r {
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
                    if s.dirty
                        && let Some(rope) = self.store.read_backup(s.id)
                    {
                        // the unsaved text on top of what is on disk: undo goes back to the file
                        let n = t.doc.len_chars();
                        t.doc.apply(vec![(0..n, rope.to_string())], Kind::Other, None);
                        t.after_edit();
                        if s.stamp.is_some() && s.stamp != Some(l.stamp) {
                            t.notices.push(Notice::DiskChangedDirty);
                        }
                    }
                    restore_selection(&mut t.doc, &s.sels);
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
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                self.tabs.remove(i);
                self.active = self.active.min(self.tabs.len().saturating_sub(1));
            }
            Err(e) => {
                self.tabs[i].body =
                    Body::Failed(format!("{}: {e}", path.map(|p| p.display().to_string()).unwrap_or_default()));
            }
        }
        self.session_dirty = true;
    }

    // ------------------------------------------------------------------ saving and closing

    pub fn save(&mut self, i: usize, to: Option<PathBuf>) {
        let (id, path) = match self.tabs.get(i) {
            Some(t) => (t.id, to.or_else(|| t.path.clone())),
            None => return,
        };
        let Some(path) = path else {
            self.save_as_dialog();
            return;
        };
        let Some(Body::Text(t)) = self.tabs.get_mut(i).map(|t| &mut t.body) else { return };
        if t.save.is_some() {
            return;
        }
        let (rope, enc, eol, depth) = (t.doc.rope.clone(), t.encoding, t.eol, t.doc.history_depth());
        let progress = Arc::new(Progress::default());
        t.save_progress = progress.clone();
        let p2 = path.clone();
        t.save = Some(Bg::spawn(&self.ctx, "save", move |_| loader::save(&rope, &p2, enc, eol, &progress)));
        t.pending_save = Some((path, depth, id));
    }

    fn save_as_dialog(&mut self) {
        let dir = self
            .tab()
            .and_then(|t| t.path.as_deref().and_then(|p| p.parent()).map(Path::to_path_buf))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")));
        let name = self.tab().map(|t| t.title.clone()).unwrap_or_default();
        self.picker = Some(Picker::new(&self.ctx, Mode::SaveAs, dir, name));
    }

    pub fn close_tab(&mut self, i: usize, force: bool) {
        let Some(t) = self.tabs.get(i) else { return };
        let dirty = matches!(&t.body, Body::Text(x) if x.doc.is_dirty());
        if dirty && !force {
            self.active = i;
            self.modal = Some(Modal::ConfirmClose(t.id));
            return;
        }
        let id = t.id;
        self.tabs.remove(i);
        self.store.remove_backup(id);
        if (self.active >= self.tabs.len() && self.active > 0) || i < self.active {
            self.active -= 1;
        }
        self.session_dirty = true;
    }

    // ------------------------------------------------------------------ session

    fn restore_session(&mut self) {
        let Some(s) = self.store.load_session() else { return };
        self.next_id = s.next_id.max(1);
        self.next_untitled = s.next_untitled.max(1);
        for ts in s.tabs {
            match ts.path.clone() {
                Some(p) if p.exists() => self.open_with(&p, ts.encoding.filter(|_| ts.dirty), Some(ts)),
                Some(p) => {
                    // gone from disk: keep what was typed, if anything
                    if let (true, Some(rope)) = (ts.dirty, self.store.read_backup(ts.id)) {
                        let mut t = TextTab::new(
                            Document::new(rope),
                            ts.lang.or_else(|| Lang::from_path(&p)),
                            &self.ctx,
                            &self.settings,
                        );
                        t.notices.push(Notice::DiskGone);
                        restore_selection(&mut t.doc, &ts.sels);
                        let title = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        self.tabs.push(Tab {
                            id: ts.id,
                            title,
                            path: Some(p),
                            body: Body::Text(Box::new(t)),
                            pinned: ts.pinned,
                        });
                    }
                }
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
                        });
                    }
                }
            }
        }
        self.active = s.active.min(self.tabs.len().saturating_sub(1));
    }

    pub fn session_snapshot(&self) -> SessionData {
        let tabs = self
            .tabs
            .iter()
            .filter_map(|t| {
                let (sels, top, left, lang, enc, eol, dirty, stamp) = match &t.body {
                    Body::Text(x) => (
                        selection_state(&x.doc),
                        x.view.top,
                        x.view.left_px as f64,
                        x.lang(),
                        Some(x.encoding),
                        Some(x.eol),
                        x.doc.is_dirty() || t.path.is_none() && x.doc.len_chars() > 0,
                        x.stamp,
                    ),
                    Body::Large(l) => (vec![], l.top, l.left_px as f64, None, None, None, false, None),
                    Body::Loading(l) => match &l.restore {
                        Some(r) => return Some(r.clone()),
                        None => (vec![], 0.0, 0.0, None, None, None, false, None),
                    },
                    Body::Failed(_) => return None,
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
                    pinned: t.pinned,
                })
            })
            .collect();
        SessionData { version: 1, tabs, active: self.active, next_id: self.next_id, next_untitled: self.next_untitled }
    }

    /// Write the session and the unsaved buffers, off the window's thread.
    fn persist_async(&mut self) {
        let snap = self.session_snapshot();
        let mut backups: Vec<(u64, Rope)> = vec![];
        for t in &mut self.tabs {
            if let Body::Text(x) = &mut t.body {
                let needs = x.doc.is_dirty() || t.path.is_none() && x.doc.len_chars() > 0;
                if needs && x.backup_version != x.doc.version + 1 {
                    backups.push((t.id, x.doc.rope.clone()));
                    x.backup_version = x.doc.version + 1;
                }
                if !needs {
                    x.backup_version = 0;
                }
            }
        }
        let keep: Vec<u64> = snap.tabs.iter().map(|t| t.id).collect();
        let store = self.store.clone();
        self.persist = Some(Bg::spawn(&self.ctx, "persist", move |_| {
            for (id, rope) in backups {
                if let Err(e) = store.write_backup(id, &rope) {
                    log::error!("backup of tab {id}: {e}");
                }
            }
            if let Err(e) = store.save_session(&snap) {
                log::error!("session: {e}");
            }
            store.gc_backups(&keep);
        }));
        self.last_persist = Instant::now();
        self.session_dirty = false;
    }

    /// At exit: the same, now (the window is gone; nothing to keep responsive).
    pub fn persist_now(&mut self) {
        self.persist = None;
        let snap = self.session_snapshot();
        for t in &self.tabs {
            if let Body::Text(x) = &t.body
                && (x.doc.is_dirty() || t.path.is_none() && x.doc.len_chars() > 0)
            {
                let _ = self.store.write_backup(t.id, &x.doc.rope);
            }
        }
        let keep: Vec<u64> = snap.tabs.iter().map(|t| t.id).collect();
        let _ = self.store.save_session(&snap);
        self.store.gc_backups(&keep);
        let _ = self.store.save_settings(&self.settings);
    }

    // ------------------------------------------------------------------ per frame

    fn poll(&mut self) {
        // loads
        let mut finished = vec![];
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if let Body::Loading(l) = &mut t.body {
                if let Some(r) = l.job.poll() {
                    finished.push((i, r, l.restore.take()));
                }
            }
        }
        for (i, r, restore) in finished.into_iter().rev() {
            self.finish_load(i, r, restore);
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
                            (Ok(stamp), Some((path, depth, _))) => {
                                x.doc.mark_clean_at(depth);
                                x.stamp = Some(stamp);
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
                                notes.push((i, format!("Saved {}", t.title)));
                            }
                            (Err(e), _) => notes.push((i, format!("Not saved: {e}"))),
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
        // tabs waiting for their save
        let ready: Vec<u64> = self
            .pending_close
            .iter()
            .copied()
            .filter(|id| {
                self.tabs
                    .iter()
                    .find(|t| t.id == *id)
                    .is_none_or(|t| matches!(&t.body, Body::Text(x) if x.save.is_none() && !x.doc.is_dirty()))
            })
            .collect();
        for id in ready {
            self.pending_close.retain(|x| *x != id);
            if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                self.close_tab(i, false);
            }
        }
        // find
        self.poll_find();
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
                .filter(|t| matches!(t.body, Body::Text(_)))
                .filter_map(|t| t.path.clone().map(|p| (t.id, p)))
                .collect();
            if !list.is_empty() {
                self.disk_check = Some(Bg::spawn(&self.ctx, "stat", move |_| {
                    list.into_iter().map(|(id, p)| (id, Stamp::of(&p).ok())).collect()
                }));
            }
        }
        // persistence
        if let Some(p) = self.persist.as_mut() {
            if p.poll().is_some() {
                self.persist = None;
            }
        }
        let dirty_texts = self.tabs.iter().any(|t| matches!(&t.body, Body::Text(x) if x.dirty_since.is_some_and(|d| d.elapsed() > Duration::from_millis(1500)) && x.backup_version != x.doc.version + 1));
        if self.persist.is_none()
            && (self.session_dirty && self.last_persist.elapsed() > Duration::from_millis(500)
                || dirty_texts && self.last_persist.elapsed() > Duration::from_secs(2))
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
            self.say("Reloaded: the file changed on disk");
        }
    }

    // ------------------------------------------------------------------ find

    pub fn open_find(&mut self, replace: bool) {
        self.find.open = true;
        self.find.replace_mode = replace;
        self.find.focus = true;
        let sel = match self.tabs.get(self.active).map(|t| &t.body) {
            Some(Body::Text(t)) => {
                let s = t.doc.sels.last().copied().unwrap_or_default();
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
                let s = t.doc.sels.last().copied().unwrap_or_default();
                let from = if forward { s.end() } else { s.start() };
                self.find.step = Some(find::spawn_step(&ctx, t.doc.rope.clone(), re, from, forward));
                self.find.status = "searching...".into();
            }
            Some(Body::Large(l)) => {
                let Ok(bre) = self.find.opts.compile_bytes() else { return };
                let file = l.file.clone();
                let from = l
                    .found
                    .map(|f| if forward { f.1 } else { f.0 })
                    .unwrap_or_else(|| file.offset_of_line(l.top as u64).unwrap_or(0));
                let progress = Arc::new(std::sync::atomic::AtomicU64::new(0));
                self.find.status = "searching...".into();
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
                        if let Some(Body::Text(t)) = self.tabs.get_mut(self.active).map(|t| &mut t.body) {
                            t.doc.sels = vec![axross_notepad_core::doc::Sel { anchor: range.start, head: range.end }];
                            t.view.reveal = true;
                        }
                        self.find.status = if wrapped { "wrapped around".into() } else { String::new() };
                    }
                    Step::NotFound => self.find.status = "no match".into(),
                    Step::Cancelled => self.find.status = String::new(),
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
                            self.find.status = format!("found on line {}", line + 1);
                        }
                    }
                    (Ok(None), _) => self.find.status = "no match".into(),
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
                if let Some(Body::Text(t)) = self.tabs.get_mut(self.active).map(|t| &mut t.body) {
                    if t.doc.version == version && n > 0 {
                        t.doc.apply(edits, Kind::Other, None);
                        t.after_edit();
                        self.find.status = format!("replaced {n}");
                    } else if n == 0 {
                        self.find.status = "no match".into();
                    } else {
                        self.find.status = "the text changed meanwhile: nothing replaced".into();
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
        let Some(re) = self.find.compile().cloned() else {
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
            let s = t.doc.sels.last().copied().unwrap_or_default();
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
            self.find.status = "replacing...".into();
        }
    }

    // ------------------------------------------------------------------ one frame

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let _frame = crate::diag::heartbeat();
        self.poll();
        self.shortcuts(ui);
        crate::chrome::menu_bar(self, ui);
        crate::chrome::tab_strip(self, ui);
        crate::chrome::status_bar(self, ui);
        if self.find.open {
            crate::chrome::find_bar(self, ui);
        }
        let mut view_chars = None;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::editor_bg(self.dark()))).show(ui, |ui| {
            view_chars = self.body(ui);
        });
        self.refresh_find(view_chars);
        crate::chrome::modals(self, ui);
        if let Some(d) = self.picker.take() {
            let mut d = d;
            let mut done = None;
            egui::Window::new(if d.mode == Mode::Open { "Open file" } else { "Save as" })
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .fixed_size([560.0, 480.0])
                .show(ui.ctx(), |ui| {
                    done = d.ui(ui, self.dark());
                });
            match done {
                None => self.picker = Some(d),
                Some(None) => {}
                Some(Some(Done::Open(v))) => v.iter().for_each(|p| self.open_path(p)),
                Some(Some(Done::Save(p))) => {
                    let i = self.active;
                    self.save(i, Some(p));
                }
            }
        }
        if self.quit {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn body(&mut self, ui: &mut egui::Ui) -> Option<(usize, usize)> {
        let dark = self.dark();
        let keyboard_elsewhere = self.modal.is_some() || self.picker.is_some() || (self.find.open && self.find.focus);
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
        let p = if dark { &theme::DARK } else { &theme::LIGHT };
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
                        ui.label(egui::RichText::new(format!("Opening {title}")).size(18.0));
                        ui.add_space(8.0);
                        ui.add(egui::ProgressBar::new(l.progress.fraction()).desired_width(320.0).fill(p.accent));
                        ui.add_space(8.0);
                        if ui.button("Cancel").clicked() {
                            l.progress.cancel.store(true, Ordering::Relaxed);
                        }
                    });
                });
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Body::Failed(msg) => {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() / 3.0);
                    ui.label(egui::RichText::new("This file could not be opened").size(18.0));
                    ui.add_space(6.0);
                    ui.colored_label(p.bad, msg.as_str());
                    ui.add_space(10.0);
                    if ui.button("Close tab").clicked() {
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
                        .frame(egui::Frame::new().fill(p.cool_soft).inner_margin(egui::Margin::symmetric(14, 6)))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Large file, read-only view - {}",
                                        crate::picker::human(l.file.len)
                                    ))
                                    .color(p.cool),
                                );
                                if !l.file.index_done() {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "counting lines {:.0}%",
                                            l.file.indexed_fraction() * 100.0
                                        ))
                                        .color(p.muted),
                                    );
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if l.file.len < (2u64 << 30) && ui.button("Edit (load into memory)").clicked() {
                                        start_large_edit = Some(active_i);
                                    }
                                });
                            });
                        });
                    editor::large_viewer(ui, l, &cx)
                });
                font_delta = o.inner.font_delta;
                clicked = o.inner.clicked;
            }
            Body::Text(t) => {
                // notices
                let mut dismiss = None;
                let mut action = None;
                for (i, n) in t.notices.iter().enumerate() {
                    let (text, act): (&str, Option<&str>) = match n {
                        Notice::DiskChangedDirty => {
                            ("This file changed on disk, and you have unsaved edits.", Some("Reload from disk"))
                        }
                        Notice::DiskGone => {
                            ("This file is gone from disk (or unreadable). Saving writes it again.", None)
                        }
                        Notice::Binary => {
                            ("This looks like a binary file. It is shown byte for byte; saving keeps the bytes.", None)
                        }
                        Notice::FellBack => {
                            ("Not valid UTF-8: opened as Windows-1252, so no byte is changed on save.", None)
                        }
                        Notice::MixedEol => {
                            ("Mixed line endings: saving writes them all the same way (see the status bar).", None)
                        }
                    };
                    egui::Panel::top(format!("notice{i}"))
                        .show_separator_line(false)
                        .frame(egui::Frame::new().fill(p.accent_soft).inner_margin(egui::Margin::symmetric(14, 6)))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(text).color(p.ink2));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("Dismiss").clicked() {
                                        dismiss = Some(i);
                                    }
                                    if let Some(a) = act {
                                        if ui.small_button(a).clicked() {
                                            action = Some(i);
                                        }
                                    }
                                });
                            });
                        });
                }
                if let Some(i) = action {
                    reload = Some(active_i);
                    t.notices.remove(i);
                } else if let Some(i) = dismiss {
                    t.notices.remove(i);
                }
                let cx = Ctx {
                    s: &settings,
                    dark,
                    matches: if find_open { &visible } else { &[] },
                    active_match: t.doc.sels.last().map(|s| s.range()),
                    keyboard_elsewhere,
                };
                let o = editor::text_editor(ui, t, &cx);
                font_delta = o.font_delta;
                clicked = o.clicked;
                message = o.message;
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
        if let Some(m) = message {
            self.say(m);
        }
        if font_delta != 0.0 {
            self.settings.font_size = (self.settings.font_size + font_delta).clamp(8.0, 40.0);
        }
        if let Some(i) = start_large_edit {
            self.load_large_for_editing(i);
        }
        match reload {
            Some(usize::MAX) => self.close_tab(active_i, true),
            Some(i) => self.reload(i, None),
            None => {}
        }
        if clicked && self.find.focus && !self.find.open {
            self.find.focus = false;
        }
        view_chars
    }

    fn shortcuts(&mut self, ui: &mut egui::Ui) {
        use egui::{Key, KeyboardShortcut as K, Modifiers as M};
        let ctx = ui.ctx().clone();
        let hit = |m: M, k: Key| ctx.input_mut(|i| i.consume_shortcut(&K::new(m, k)));
        let cmd = M::COMMAND;
        let cmd_shift = M::COMMAND | M::SHIFT;
        if self.modal.is_some() || self.picker.is_some() {
            return;
        }
        if hit(cmd, Key::N) {
            self.new_tab();
        }
        if hit(cmd, Key::O) {
            let dir = self
                .tab()
                .and_then(|t| t.path.as_deref().and_then(|p| p.parent()).map(Path::to_path_buf))
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")));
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
        if hit(cmd, Key::F) {
            self.open_find(false);
        }
        if hit(cmd, Key::H) {
            self.open_find(true);
        }
        if hit(cmd, Key::G) {
            self.modal = Some(Modal::Goto(String::new()));
        }
        if hit(M::NONE, Key::F3) {
            self.find_step(true);
        }
        if hit(M::SHIFT, Key::F3) {
            self.find_step(false);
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

/// UTF-16 files cannot be viewed byte by byte.
fn is_ascii_compatible(p: &Path) -> bool {
    use std::io::Read;
    let mut b = [0u8; 4];
    let n = std::fs::File::open(p).and_then(|mut f| f.read(&mut b)).unwrap_or(0);
    !(n >= 2 && (b[..2] == [0xFF, 0xFE] || b[..2] == [0xFE, 0xFF]))
}
