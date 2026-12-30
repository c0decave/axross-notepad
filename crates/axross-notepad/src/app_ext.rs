//! The phase 2 and 3 parts of the application: find and replace in files, bookmarks and marks,
//! more cursors, macros, split view, compare, and the sliced jobs behind them. Everything that
//! can take longer than a frame runs on a worker or in slices of a few milliseconds.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axross_notepad_core::doc::{Document, Kind, Sel};
use axross_notepad_core::fif::{self, FifOptions, FilePlan, Outcome, Undone};
use axross_notepad_core::loader;
use axross_notepad_core::macros::{Command, Macro, Recorder, Repeat, Run};
use axross_notepad_core::ropey::Rope;
use axross_notepad_core::search::{self, Limited, Options};

use super::{App, CompareLoad, EditDone, EditJob, MacroJob, Modal, Split};
use crate::bg::Bg;
use crate::diff_view::{DiffTab, Side};
use crate::picker::{Mode, Picker};
use crate::results::{Action, GroupOutcome, ListRow, ResTab};
use crate::tab::{Body, Tab, TextTab};

static NO_CANCEL: AtomicBool = AtomicBool::new(false);
const SLICE: Duration = Duration::from_millis(8);

/// Put the caret on a place and make it show.
pub fn jump_in(t: &mut TextTab, line: usize, col: usize, len: usize) {
    let l = line.min(t.doc.line_count().saturating_sub(1));
    let a = t.doc.pos(l, col);
    let b = (a + len).min(t.doc.len_chars());
    t.doc.sels = vec![Sel { anchor: a, head: b }];
    t.view.top = (l as f64 - 6.0).max(0.0);
    t.view.reveal = true;
    t.view.want_focus = false;
}

impl App {
    // ------------------------------------------------------------------ places

    pub(super) fn apply_pending_jump(&mut self, i: usize) {
        let Some(Tab { jump, body, .. }) = self.tabs.get_mut(i) else { return };
        match body {
            Body::Text(t) => {
                if let Some((l, c, n)) = jump.take() {
                    jump_in(t, l, c, n);
                    // (a place to type at, not a found match: the keys go to the text)
                    t.view.want_focus |= n == 0;
                }
            }
            Body::Large(t) => {
                if let Some((l, _, _)) = jump.take() {
                    t.top = (l as u64).min(t.file.line_count().saturating_sub(1)) as f64;
                }
            }
            _ => {}
        }
    }

    /// Open a file with the caret at (line, column), both from 1, as the command line says it.
    /// A file still being read gets it when it is there.
    pub fn open_position(&mut self, path: &Path, at: Option<(usize, usize)>) {
        self.open_path(path);
        let Some((line, col)) = at else { return };
        let i = self.active;
        if let Some(tab) = self.tabs.get_mut(i) {
            tab.jump = Some((line.saturating_sub(1), col.saturating_sub(1), 0));
            self.apply_pending_jump(i);
        }
    }

    /// Open a file (or switch to its tab) and put the caret on a place in it.
    pub fn open_at(&mut self, path: &Path, line: usize, col: usize, len: usize) {
        self.open_path(path);
        let i = self.active;
        match self.tabs.get_mut(i) {
            Some(Tab { body: Body::Text(t), .. }) => jump_in(t, line, col, len),
            Some(tab) => tab.jump = Some((line, col, len)),
            None => {}
        }
    }

    pub fn open_tab_at(&mut self, id: u64, line: usize, col: usize, len: usize) {
        if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
            self.active = i;
            if let Body::Text(t) = &mut self.tabs[i].body {
                jump_in(t, line, col, len);
            }
        }
    }

    /// Record a command that the editor itself did not see (a search key).
    pub fn record(&mut self, c: Command) {
        if let Some(r) = &mut self.recorder {
            r.push(c);
        }
    }

    // ------------------------------------------------------------------ find in files

    pub fn open_fif(&mut self) {
        self.results.open = true;
        self.results.tab = ResTab::Files;
        self.results.fif.focus = true;
        let sel = match self.tabs.get(self.active).map(|t| &t.body) {
            Some(Body::Text(t)) => {
                let s = t.doc.primary();
                (!s.is_empty() && s.end() - s.start() < 200)
                    .then(|| t.doc.slice_string(s.range()))
                    .filter(|s| !s.contains('\n'))
            }
            _ => None,
        };
        let folder = self.current_folder().display().to_string();
        let f = &mut self.results.fif;
        if let Some(s) = sel {
            f.opts.pattern = s;
            f.opts.regex = false;
        } else if f.opts.pattern.is_empty() && !self.find.opts.pattern.is_empty() {
            f.opts = self.find.opts.clone();
        }
        if f.folder.trim().is_empty() {
            f.folder = folder;
        }
    }

    pub fn current_folder(&self) -> PathBuf {
        self.tab()
            .and_then(|t| {
                t.path.as_deref().and_then(|p| p.parent()).map(Path::to_path_buf).or_else(|| t.start_dir.clone())
            })
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")))
    }

    /// The open text buffers by canonical path (what a search of the folder should see).
    fn open_buffers(&self) -> (HashMap<PathBuf, Rope>, HashMap<PathBuf, u64>) {
        let mut ropes = HashMap::new();
        let mut versions = HashMap::new();
        for t in &self.tabs {
            if let (Some(p), Body::Text(x)) = (&t.path, &t.body) {
                let c = p.clone();
                ropes.insert(c.clone(), x.doc.rope.clone());
                versions.insert(c, x.doc.version);
            }
        }
        (ropes, versions)
    }

    pub fn start_fif(&mut self) {
        let (ropes, versions) = self.open_buffers();
        let ctx = self.ctx.clone();
        let f = &mut self.results.fif;
        f.armed = false;
        f.summary.clear();
        if f.opts.pattern.is_empty() {
            f.error = Some(t!("fif.error.nothing"));
            return;
        }
        let folder = f.folder.trim();
        let root = expand_folder(folder);
        if folder.is_empty() || !root.exists() {
            f.error = Some(t!(
                "fif.error.no_folder",
                folder = if folder.is_empty() { t!("fif.error.no_folder_given") } else { folder.to_string() }
            ));
            return;
        }
        let mut o = FifOptions::new(root, f.opts.clone());
        o.include = f.include.clone();
        o.exclude = f.exclude.clone();
        o.hidden = f.hidden;
        o.max_file_bytes = (f.max_mb as u64) << 20;
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || ctx.request_repaint());
        match fif::start(o, Arc::new(ropes), wake) {
            Ok(job) => {
                f.buffer_versions = versions;
                f.begin(job);
            }
            Err(e) => f.error = Some(e),
        }
    }

    pub fn cancel_fif(&mut self) {
        self.results.fif.job = None;
        self.results.fif.elapsed = self.results.fif.started.map(|s| s.elapsed());
    }

    /// Replace the checked hits: open files through their document (one undo step each, sliced),
    /// the others on a worker thread, each file written atomically.
    pub fn start_replace_files(&mut self) {
        let Some(opts) = self.results.fif.searched.clone() else { return };
        let Ok(re) = opts.compile() else { return };
        let template = self.results.fif.replace.clone();
        let expand = opts.regex;
        let mut disk = vec![];
        let mut open_jobs = vec![];
        let tabs: Vec<(u64, PathBuf, u64)> = self
            .tabs
            .iter()
            .filter_map(|t| match (&t.path, &t.body) {
                (Some(p), Body::Text(x)) => Some((t.id, p.clone(), x.doc.version)),
                _ => None,
            })
            .collect();
        let mut notes: Vec<(usize, GroupOutcome)> = vec![];
        for (gi, g) in self.results.fif.groups.iter().enumerate() {
            if g.outcome.is_some() {
                continue;
            }
            let ranges: Vec<Range<usize>> =
                g.hits.iter().zip(&g.checked).filter(|(_, c)| **c).map(|(h, _)| h.start..h.end).collect();
            if ranges.is_empty() {
                continue;
            }
            if let Some((id, _, version)) = tabs.iter().find(|(_, p, _)| *p == g.path) {
                if self.results.fif.buffer_versions.get(&g.path) != Some(version) {
                    notes.push((gi, GroupOutcome::Changed));
                    continue;
                }
                let Some(Body::Text(t)) = self.tabs.iter().find(|t| t.id == *id).map(|t| &t.body) else { continue };
                let rope = t.doc.rope.clone();
                let (re2, tpl) = (re.clone(), template.clone());
                let job = Bg::spawn(&self.ctx, "replace-open", move |_| {
                    let text = rope.to_string();
                    let (edits, stale) = fif::replacement_edits(&text, &ranges, &re2, &tpl, expand);
                    let (mut cb, mut cc) = (0usize, 0usize);
                    let mut out = Vec::with_capacity(edits.len());
                    for (r, s) in edits {
                        cc += text[cb..r.start].chars().count();
                        let len = text[r.start..r.end].chars().count();
                        out.push((cc..cc + len, s));
                        cc += len;
                        cb = r.end;
                    }
                    (out, stale)
                });
                open_jobs.push((g.path.clone(), *id, *version, job));
            } else {
                disk.push(FilePlan { path: g.path.clone(), stamp: g.stamp, hits: ranges });
            }
        }
        for (gi, n) in notes {
            self.results.fif.groups[gi].outcome = Some(n);
        }
        self.open_replace.extend(open_jobs);
        if !disk.is_empty() {
            let ctx = self.ctx.clone();
            let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || ctx.request_repaint());
            // every changed file is copied first: <state>/replace-backups/<time>/ (index.txt says which is which)
            let stamp =
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let dir = self.store.dir.join("replace-backups").join(stamp.to_string());
            // (the folder as it really is, so the check for links that lead out of it also holds for
            // a relative folder text such as "." or "src")
            let root = std::fs::canonicalize(expand_folder(self.results.fif.folder.trim())).ok();
            let safety = fif::Safety { root, backup_dir: Some(dir.clone()) };
            match fif::start_replace(disk, opts, template, safety, wake) {
                Ok(j) => {
                    self.results.fif.replace_job = Some(j);
                    self.results.fif.new_journal = Some(dir);
                    self.results.fif.undo_changed = 0;
                }
                Err(e) => self.results.fif.error = Some(e),
            }
        }
        self.results.fif.summary.clear();
    }

    /// Undo the last replace over files on disk (on a worker thread; see `fif::undo_replace`).
    pub fn undo_replace_files(&mut self, force: bool) {
        let Some(dir) = self.results.fif.journal.clone() else { return };
        self.results.fif.undo_job = Some(Bg::spawn(&self.ctx, "undo-replace", move |_| fif::undo_replace(&dir, force)));
        self.results.fif.summary = t!("fif.undoing");
    }

    fn finish_undo(&mut self, r: Vec<(PathBuf, Undone)>) {
        let count = |f: &dyn Fn(&Undone) -> bool| r.iter().filter(|(_, u)| f(u)).count();
        let restored = count(&|u| *u == Undone::Restored);
        let changed = count(&|u| *u == Undone::Changed);
        let missing = count(&|u| *u == Undone::Missing);
        let failed = count(&|u| matches!(u, Undone::Failed(_)));
        self.results.fif.undo_changed = changed;
        let mut s = t!("fif.undone.restored", count = restored);
        if changed > 0 {
            s.push_str(&format!(", {}", t!("fif.undone.changed", count = changed)));
        }
        if missing > 0 {
            s.push_str(&format!(", {}", t!("fif.undone.missing", count = missing)));
        }
        if failed > 0 {
            s.push_str(&format!(", {}", t!("fif.undone.failed", count = failed)));
        }
        for (p, u) in &r {
            if let Undone::Failed(e) = u {
                log::warn!("undo replace {}: {}", axross_notepad_core::esc(p.display()), axross_notepad_core::esc(e));
            }
        }
        // (nothing left to undo: the button goes)
        if changed == 0 && missing == 0 && failed == 0 {
            self.results.fif.journal = None;
        }
        self.results.fif.summary = s;
    }

    fn set_outcome(&mut self, path: &Path, text: GroupOutcome) {
        if let Some(g) = self.results.fif.groups.iter_mut().find(|g| g.path == path) {
            g.outcome = Some(text);
        }
    }

    fn finish_replace_summary(&mut self) {
        let f = &mut self.results.fif;
        if f.replace_job.is_some()
            || !self.open_replace.is_empty()
            || self.edit_jobs.iter().any(|j| matches!(j.done, EditDone::FifFile(_)))
        {
            return;
        }
        let mut files = 0;
        let mut skipped = 0;
        let mut hits = 0;
        let mut no_undo = 0;
        for g in &f.groups {
            match &g.outcome {
                Some(GroupOutcome::Replaced(n)) => {
                    files += 1;
                    hits += n;
                }
                Some(GroupOutcome::ReplacedNoUndo(n, _)) => {
                    files += 1;
                    no_undo += 1;
                    hits += n;
                }
                Some(_) => skipped += 1,
                None => {}
            }
        }
        if files + skipped > 0 && f.summary.is_empty() {
            f.summary = t!(
                "fif.summary.replaced",
                hits = t!("fif.hits", count = hits),
                files = t!("fif.in_files", count = files)
            );
            if skipped > 0 {
                f.summary.push_str(&format!(", {}", t!("fif.summary.not_touched", count = skipped)));
            }
            if no_undo > 0 {
                f.summary.push_str(&format!(". {}", t!("fif.summary.no_undo", count = no_undo)));
            }
        }
    }

    // ------------------------------------------------------------------ polling

    pub(super) fn poll_more(&mut self) {
        // find in files
        if self.results.fif.drain() || self.results.fif.running() {
            self.ctx.request_repaint_after(Duration::from_millis(60));
        }
        // replace in files: disk results
        let mut got = vec![];
        let mut done = false;
        if let Some(j) = &self.results.fif.replace_job {
            while let Ok(r) = j.rx.try_recv() {
                got.push(r);
            }
            done = j.done.load(Ordering::Relaxed) >= j.total as u64 && got.is_empty() && j.rx.try_recv().is_err();
        }
        for (path, o) in got {
            let text = match o {
                Outcome::Replaced(n) => GroupOutcome::Replaced(n),
                Outcome::ReplacedNoUndo(n, e) => GroupOutcome::ReplacedNoUndo(n, e),
                Outcome::Changed => GroupOutcome::Changed,
                Outcome::Skipped(s) => GroupOutcome::Skipped(s),
                Outcome::Failed(e) => GroupOutcome::Failed(e),
                Outcome::NoSafetyCopy(e) => GroupOutcome::NoSafetyCopy(e),
                Outcome::NoJournal(e) => GroupOutcome::NoJournal(e),
            };
            self.set_outcome(&path, text);
        }
        if done {
            self.results.fif.replace_job = None;
            // (nothing was written: nothing to undo)
            // (the new journal is offered only when it has an entry; otherwise the old one stays)
            if let Some(d) = self.results.fif.new_journal.take() {
                if d.join("journal.jsonl").exists() {
                    self.results.fif.journal = Some(d.clone());
                    self.say(t!("toast.fif_journal", dir = d.as_path(), button = t!("fif.undo_replace")));
                }
            }
        }
        let undone = self.results.fif.undo_job.as_mut().and_then(|j| j.poll());
        if let Some(r) = undone {
            self.results.fif.undo_job = None;
            self.finish_undo(r);
        }
        // replace in files: edits of open buffers are computed
        let mut ready = vec![];
        let mut i = 0;
        while i < self.open_replace.len() {
            if let Some(r) = self.open_replace[i].3.poll() {
                let (p, id, version, _) = self.open_replace.remove(i);
                ready.push((p, id, version, r));
            } else {
                i += 1;
            }
        }
        for (path, id, version, (edits, stale)) in ready {
            let ok = matches!(self.tabs.iter().find(|t| t.id == id).map(|t| &t.body), Some(Body::Text(t)) if t.doc.version == version);
            if !ok || edits.is_empty() {
                self.set_outcome(
                    &path,
                    if ok && stale == 0 { GroupOutcome::NothingToReplace } else { GroupOutcome::Changed },
                );
                continue;
            }
            if let Some(Body::Text(t)) = self.tabs.iter_mut().find(|t| t.id == id).map(|t| &mut t.body) {
                let n = edits.len();
                let marker = t.doc.begin_batch();
                self.edit_jobs.push(EditJob {
                    tab_id: id,
                    end: n,
                    total: n,
                    edits,
                    marker,
                    done: EditDone::FifFile(path),
                });
            }
        }
        self.run_edit_jobs();
        self.run_macro_slice();
        let mut more = false;
        for t in &mut self.tabs {
            if let Body::Text(x) = &mut t.body {
                more |= x.keep_slicing();
            }
        }
        if more {
            self.ctx.request_repaint();
        }
        self.finish_replace_summary();
        // all occurrences, marks
        if let Some(j) = self.occ_job.as_mut() {
            if let Some((id, version, ranges, total)) = j.poll() {
                self.occ_job = None;
                if let Some(Body::Text(t)) = self.tabs.iter_mut().find(|t| t.id == id).map(|t| &mut t.body) {
                    if t.doc.version == version && !ranges.is_empty() {
                        let n = ranges.len();
                        t.doc.set_sels(ranges.into_iter().map(|r| Sel { anchor: r.start, head: r.end }).collect());
                        t.view.reveal = true;
                        let msg = if total > n {
                            t!("toast.occurrences_of", n = n, count = total)
                        } else {
                            t!("toast.occurrences", count = n)
                        };
                        self.say(msg);
                    }
                }
            }
        }
        if let Some(j) = self.mark_job.as_mut() {
            if let Some((id, version, ranges)) = j.poll() {
                self.mark_job = None;
                if let Some(Body::Text(t)) = self.tabs.iter_mut().find(|t| t.id == id).map(|t| &mut t.body) {
                    if t.doc.version == version {
                        let n = ranges.len();
                        t.doc.set_marks(ranges);
                        self.say(t!("toast.marked", count = n));
                    }
                }
            }
        }
        // compare: the second file has loaded
        if let Some(c) = self.compare_load.as_mut() {
            if let Some(r) = c.job.poll() {
                let c = self.compare_load.take().unwrap();
                match r {
                    Ok(l) => {
                        let mut doc = Document::new(l.rope);
                        doc.mark_clean();
                        let lang = axross_notepad_core::lang::Lang::from_path(&c.path);
                        let mut right = Side::new(
                            &self.ctx,
                            c.right_title.clone(),
                            Some(c.path.clone()),
                            doc,
                            lang,
                            l.encoding,
                            l.eol,
                        );
                        right.expect = Some(loader::Expect { stamp: l.stamp, hash: l.hash });
                        self.add_diff_tab(c.left, right);
                    }
                    Err(e) => self.say(t!(
                        "toast.compare_failed",
                        path = c.path.as_path(),
                        detail = crate::app::io_error_text(&e)
                    )),
                }
            }
        }
        // saves of compare sides
        let mut notes = vec![];
        for t in &mut self.tabs {
            if let Body::Diff(d) = &mut t.body {
                for (right, s) in [(false, &mut d.left), (true, &mut d.right)] {
                    if let Some(j) = s.save.as_mut() {
                        if let Some(r) = j.poll() {
                            s.save = None;
                            match r {
                                Ok(saved) => {
                                    // (what was typed while the save ran stays unsaved)
                                    s.doc.mark_saved(s.saving.0, s.saving.1);
                                    s.expect = Some(loader::Expect { stamp: saved.stamp, hash: saved.hash });
                                    notes.push(t!("toast.saved", title = s.title.as_str()));
                                }
                                Err(e)
                                    if self.modal.is_none()
                                        && (loader::is_changed_on_disk(&e) || loader::is_read_only_file(&e)) =>
                                {
                                    let read_only = loader::is_read_only_file(&e);
                                    self.modal = Some(Modal::ConfirmOverwriteSide(t.id, right, read_only));
                                }
                                Err(e) => notes.push(t!("notice.save_failed", detail = crate::app::io_error_text(&e))),
                            }
                        }
                    }
                }
            }
        }
        for n in notes {
            self.say(n);
        }
    }

    /// Apply sliced edits for at most a few milliseconds.
    fn run_edit_jobs(&mut self) {
        if self.edit_jobs.is_empty() {
            return;
        }
        let t0 = Instant::now();
        let mut finished: Vec<EditJob> = vec![];
        let mut jobs = std::mem::take(&mut self.edit_jobs);
        jobs.retain_mut(|job| {
            let Some(Body::Text(t)) = self.tabs.iter_mut().find(|t| t.id == job.tab_id).map(|t| &mut t.body) else {
                return false;
            };
            while job.end > 0 && t0.elapsed() < SLICE {
                let n = job.end.min(2000);
                let start = job.end - n;
                let slice = job.edits[start..job.end].to_vec();
                let at = slice[0].0.start;
                t.doc.apply(slice, Kind::Other, Some(vec![Sel::caret(at)]));
                job.end = start;
            }
            if job.end == 0 {
                t.doc.end_batch(job.marker);
                t.after_edit();
                true
            } else {
                true
            }
        });
        let mut keep = vec![];
        for job in jobs {
            if job.end == 0 {
                finished.push(job);
            } else {
                keep.push(job);
            }
        }
        self.edit_jobs = keep;
        if !self.edit_jobs.is_empty() {
            self.ctx.request_repaint();
        }
        for job in finished {
            match job.done {
                EditDone::ReplaceAll => {
                    self.find.status = t!("outcome.replaced", count = job.total);
                    self.session_dirty = true;
                }
                EditDone::FifFile(p) => self.set_outcome(&p, GroupOutcome::Replaced(job.total)),
            }
        }
    }

    /// Progress of the sliced edits, for the status bar.
    pub fn edit_progress(&self) -> Option<(usize, usize)> {
        let j = self.edit_jobs.first()?;
        Some((j.total - j.end, j.total))
    }

    // ------------------------------------------------------------------ results panel

    pub(super) fn results_panel(&mut self, ui: &mut egui::Ui) {
        if !self.results.open {
            return;
        }
        let dark = self.dark();
        let p = if dark { &crate::theme::DARK } else { &crate::theme::LIGHT };
        let (bms, marks) = match self.results.tab {
            ResTab::Bookmarks => (self.bookmark_rows(), vec![]),
            ResTab::Marks => (vec![], self.mark_rows()),
            ResTab::Files => (vec![], vec![]),
        };
        let cur = self.tab().and_then(|t| t.path.as_ref()).map(|p| p.display().to_string());
        let mut acts = vec![];
        let height = self.results.height.clamp(130.0, 640.0);
        let mut drag = 0.0;
        egui::Panel::bottom("results")
            .exact_size(height)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(p.paper2)
                    .stroke(egui::Stroke::new(1.0, p.rule))
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| {
                // the grip: a strip on the top edge
                let r = ui.max_rect();
                let grip = egui::Rect::from_min_max(
                    egui::pos2(r.left() - 12.0, r.top() - 8.0),
                    egui::pos2(r.right() + 12.0, r.top() - 3.0),
                );
                let g = ui.interact(grip, ui.make_persistent_id("results-grip"), egui::Sense::drag());
                if g.hovered() || g.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    ui.painter().rect_filled(grip, 0.0, p.accent.gamma_multiply(0.5));
                }
                if g.dragged() {
                    drag = g.drag_delta().y;
                }
                acts = self.results.show(ui, dark, &bms, &marks, cur.as_deref());
            });
        self.results.height = (height - drag).clamp(130.0, 640.0);
        for a in acts {
            match a {
                Action::Open(path, l, c, n) => self.open_at(&path, l, c, n),
                Action::OpenTab(id, l, c, n) => self.open_tab_at(id, l, c, n),
                Action::Search => self.start_fif(),
                Action::Cancel => self.cancel_fif(),
                Action::Replace => self.start_replace_files(),
                Action::UndoReplace(force) => self.undo_replace_files(force),
                Action::PickFolder => {
                    let dir = PathBuf::from(self.results.fif.folder.trim());
                    let dir = if dir.is_dir() { dir } else { self.current_folder() };
                    self.folder_pick = true;
                    self.picker = Some(Picker::new(&self.ctx, Mode::Folder, dir, String::new()));
                }
                Action::UseCurrentFolder => self.results.fif.folder = self.current_folder().display().to_string(),
                Action::ClearBookmarks => {
                    for t in &mut self.tabs {
                        if let Body::Text(x) = &mut t.body {
                            x.doc.clear_bookmarks();
                        }
                    }
                }
                Action::ClearMarks => {
                    for t in &mut self.tabs {
                        if let Body::Text(x) = &mut t.body {
                            x.doc.set_marks(vec![]);
                        }
                    }
                }
                Action::Close => self.results.open = false,
            }
        }
    }

    fn bookmark_rows(&self) -> Vec<ListRow> {
        let mut out = vec![];
        for t in &self.tabs {
            if let Body::Text(x) = &t.body {
                for l in x.doc.bookmark_lines() {
                    if out.len() >= 5000 {
                        return out;
                    }
                    out.push(ListRow {
                        tab_id: t.id,
                        title: t.title.clone(),
                        line: l,
                        col: 0,
                        len: 0,
                        preview: x.doc.line_text(l),
                    });
                }
            }
        }
        out
    }

    fn mark_rows(&self) -> Vec<ListRow> {
        let mut out = vec![];
        for t in &self.tabs {
            if let Body::Text(x) = &t.body {
                for r in &x.doc.anchors.marks {
                    if out.len() >= 5000 {
                        return out;
                    }
                    let (l, c) = x.doc.line_col(r.start);
                    out.push(ListRow {
                        tab_id: t.id,
                        title: t.title.clone(),
                        line: l,
                        col: c,
                        len: r.end - r.start,
                        preview: x.doc.line_text(l),
                    });
                }
            }
        }
        out
    }

    // ------------------------------------------------------------------ bookmarks, marks, more cursors

    pub fn toggle_bookmark(&mut self) {
        if let Some(t) = self.text() {
            let l = Some(t.doc.primary()).map(|s| t.doc.line_col(s.head).0).unwrap_or(0);
            t.doc.toggle_bookmark(l);
        }
    }

    pub fn goto_bookmark(&mut self, forward: bool) {
        let mut msg = None;
        if let Some(t) = self.text() {
            let l = Some(t.doc.primary()).map(|s| t.doc.line_col(s.head).0).unwrap_or(0);
            match t.doc.next_bookmark(l, forward) {
                Some(n) => jump_in(t, n, 0, 0),
                None => msg = Some(t!("toast.no_bookmarks")),
            }
        }
        if let Some(m) = msg {
            self.say(m);
        }
    }

    pub fn clear_bookmarks_here(&mut self) {
        if let Some(t) = self.text() {
            t.doc.clear_bookmarks();
        }
    }

    /// The options a "mark all" or "all occurrences" works with: the find bar's, or the
    /// selected text (the word at the caret), as a literal.
    fn occurrence_options(&mut self) -> Option<Options> {
        let t = self.text()?;
        t.doc.select_words_at_carets();
        let s = Some(t.doc.primary())?;
        if s.is_empty() || s.end() - s.start() > 10_000 {
            return None;
        }
        Some(Options { pattern: t.doc.slice_string(s.range()), regex: false, case_sensitive: true, whole_word: false })
    }

    /// Ctrl+D: select the word, then add the next occurrence of the selected text.
    pub fn add_next_occurrence(&mut self) {
        self.record(Command::AddNextOccurrence);
        let Some(t) = self.text() else { return };
        let Some(last) = Some(t.doc.primary()) else { return };
        if last.is_empty() {
            t.doc.select_words_at_carets();
            return;
        }
        let Some(o) = self.occurrence_options() else { return };
        let Ok(re) = o.compile() else { return };
        let ctx = self.ctx.clone();
        if let Some(Body::Text(t)) = self.tabs.get(self.active).map(|t| &t.body) {
            let from = Some(t.doc.primary()).map(|s| s.end()).unwrap_or(0);
            self.add_mode = true;
            self.find.step = Some(crate::find::spawn_step(&ctx, t.doc.rope.clone(), re, from, true));
        }
    }

    /// Ctrl+Shift+L: a selection on every occurrence.
    pub fn select_all_occurrences(&mut self) {
        let Some(o) = self.occurrence_options() else { return };
        let Ok(re) = o.compile() else { return };
        let Some(Tab { id, body: Body::Text(t), .. }) = self.tabs.get(self.active) else { return };
        let (id, version, rope) = (*id, t.doc.version, t.doc.rope.clone());
        let keep = Some(t.doc.primary()).map(|s| s.range());
        self.occ_job = Some(Bg::spawn(&self.ctx, "occurrences", move |cancel| {
            let (mut v, total) = search::find_all(&rope, &re, 0..rope.len_chars(), 100_000, cancel);
            // the one that was selected stays the last (the caret the view follows)
            if let Some(k) = keep.and_then(|k| v.iter().position(|r| *r == k)) {
                let r = v.remove(k);
                v.push(r);
            }
            (id, version, v, total)
        }));
    }

    /// Mark every match of the find bar's pattern (or of the selected text).
    pub fn mark_all(&mut self) {
        let o = if self.find.open && !self.find.opts.pattern.is_empty() {
            Some(self.find.opts.clone())
        } else {
            self.occurrence_options().or_else(|| (!self.find.opts.pattern.is_empty()).then(|| self.find.opts.clone()))
        };
        let Some(o) = o else {
            self.say(t!("toast.mark_hint"));
            return;
        };
        let Ok(re) = o.compile() else { return };
        let Some(Tab { id, body: Body::Text(t), .. }) = self.tabs.get(self.active) else { return };
        let (id, version, rope) = (*id, t.doc.version, t.doc.rope.clone());
        self.mark_job = Some(Bg::spawn(&self.ctx, "mark-all", move |cancel| {
            let (v, _) = search::find_all(&rope, &re, 0..rope.len_chars(), 200_000, cancel);
            (id, version, v)
        }));
    }

    pub fn clear_marks(&mut self) {
        if let Some(t) = self.text() {
            t.doc.set_marks(vec![]);
        }
    }

    pub fn fold_all(&mut self, fold: bool) {
        if let Some(t) = self.text() {
            if fold {
                t.fold_all();
            } else {
                t.unfold_all();
            }
        }
    }

    pub fn toggle_fold_here(&mut self) {
        if let Some(t) = self.text() {
            let l = Some(t.doc.primary()).map(|s| t.doc.line_col(s.head).0).unwrap_or(0);
            // the innermost fold that starts on this line or contains it
            let f = t.folds.iter().rev().find(|f| f.start <= l && l <= f.hide_to).map(|f| f.start);
            if let Some(s) = f {
                t.toggle_fold(s);
            }
        }
    }

    // ------------------------------------------------------------------ macros

    pub fn start_recording(&mut self) {
        self.recorder = Some(Recorder::default());
        self.say(t!("toast.macro_recording"));
    }

    pub fn stop_recording(&mut self) {
        if let Some(r) = self.recorder.take() {
            if r.commands.is_empty() {
                self.say(t!("toast.macro_empty"));
            } else {
                let n = r.commands.len();
                self.last_macro = Some(r.commands);
                self.say(t!("toast.macro_recorded", count = n));
            }
        }
    }

    pub fn toggle_recording(&mut self) {
        if self.recorder.is_some() {
            self.stop_recording();
        } else {
            self.start_recording();
        }
    }

    pub fn play_macro(&mut self, commands: Vec<Command>, repeat: Repeat) {
        if self.macro_run.is_some() {
            return;
        }
        let Some(Tab { id, body: Body::Text(t), .. }) = self.tabs.get(self.active) else { return };
        if t.read_only {
            return;
        }
        let total = match repeat {
            Repeat::Times(n) => Some(n),
            Repeat::ToEnd => None,
        };
        self.macro_run = Some(MacroJob { tab_id: *id, run: Run::new(&t.doc, commands, repeat), total });
        self.ctx.request_repaint();
    }

    pub fn play_last_macro(&mut self, repeat: Repeat) {
        match self.last_macro.clone() {
            Some(c) => self.play_macro(c, repeat),
            None => self.say(t!("toast.macro_none")),
        }
    }

    pub fn save_last_macro(&mut self, name: String) {
        let Some(c) = self.last_macro.clone() else { return };
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        self.macros.retain(|m| m.name != name);
        self.macros.push(Macro { name: name.clone(), commands: c, shortcut: None });
        match self.store.save_macros(&self.macros) {
            Ok(()) => self.say(t!("toast.macro_saved", name = name.as_str())),
            Err(e) => self.say(t!("toast.macro_not_saved", detail = e.to_string())),
        }
    }

    pub fn delete_macro(&mut self, i: usize) {
        if i < self.macros.len() {
            self.macros.remove(i);
            let _ = self.store.save_macros(&self.macros);
        }
    }

    /// Run a macro for a few milliseconds; search commands are done here, in slices too.
    fn run_macro_slice(&mut self) {
        let Some(mut job) = self.macro_run.take() else { return };
        let re = self.find.compile().cloned();
        let Some(i) = self.tabs.iter().position(|t| t.id == job.tab_id) else { return };
        let Body::Text(t) = &mut self.tabs[i].body else { return };
        let t0 = Instant::now();
        let mut done = false;
        let mut resume: Option<usize> = None;
        loop {
            if let Some(cmd) = job.run.stopped_by_app_command.clone() {
                let ok = match (&cmd, &re) {
                    (Command::FindNext, Some(re)) => {
                        let s = t.doc.primary();
                        match search::find_next_limited(
                            &t.doc.rope,
                            re,
                            resume.take().unwrap_or(s.end()),
                            3,
                            &NO_CANCEL,
                        ) {
                            Limited::Found(r) => {
                                t.doc.sels = vec![Sel { anchor: r.start, head: r.end }];
                                Some(true)
                            }
                            Limited::Missing => Some(false),
                            Limited::More(c) => {
                                resume = Some(c);
                                None
                            }
                        }
                    }
                    (Command::FindPrev, Some(re)) => {
                        let s = t.doc.primary();
                        match search::find_prev(&t.doc.rope, re, s.start(), &NO_CANCEL) {
                            Some(r) => {
                                t.doc.sels = vec![Sel { anchor: r.start, head: r.end }];
                                Some(true)
                            }
                            None => Some(false),
                        }
                    }
                    (Command::ReplaceCurrent, Some(re)) => {
                        let s = t.doc.primary();
                        let template = self.find.replace.clone();
                        if !s.is_empty() {
                            let text = t.doc.slice_string(s.range());
                            if re.find(&text).is_some_and(|m| m.start() == 0 && m.end() == text.len()) {
                                let r =
                                    search::replacement(&t.doc.rope, re, &s.range(), &template, self.find.opts.regex);
                                t.doc.apply(vec![(s.range(), r)], Kind::Other, None);
                            }
                        }
                        Some(true)
                    }
                    (Command::AddNextOccurrence, _) => {
                        let Some(last) = Some(t.doc.primary()) else { break };
                        if last.is_empty() {
                            t.doc.select_words_at_carets();
                            Some(true)
                        } else {
                            let o = Options {
                                pattern: t.doc.slice_string(last.range()),
                                regex: false,
                                case_sensitive: true,
                                whole_word: false,
                            };
                            match o
                                .compile()
                                .ok()
                                .and_then(|re| search::find_next(&t.doc.rope, &re, last.end(), &NO_CANCEL))
                            {
                                Some(r) => {
                                    t.doc.add_selection(r);
                                    Some(true)
                                }
                                None => Some(false),
                            }
                        }
                    }
                    _ => Some(false),
                };
                match ok {
                    Some(ok) => {
                        job.run.app_done(&mut t.doc, ok);
                        if job.run.finished {
                            done = true;
                            break;
                        }
                    }
                    None => break,
                }
            } else {
                if job.run.step(&mut t.doc, SLICE) {
                    done = true;
                    break;
                }
                if job.run.stopped_by_app_command.is_none() {
                    break;
                }
            }
            if t0.elapsed() >= SLICE {
                break;
            }
        }
        t.after_edit();
        let passes = job.run.passes;
        if done || job.run.finished {
            if job.run.too_big {
                self.say(t!("toast.macro_too_big", count = passes, limit = job.run.char_limit));
            } else {
                self.say(t!("toast.macro_done", count = passes));
            }
            self.session_dirty = true;
        } else {
            // (an unfinished search resumes where it was: the run keeps its stop)
            let _ = resume;
            self.macro_run = Some(job);
            self.ctx.request_repaint();
        }
    }

    pub fn cancel_macro(&mut self) {
        if let Some(mut j) = self.macro_run.take() {
            if let Some(Body::Text(t)) = self.tabs.iter_mut().find(|t| t.id == j.tab_id).map(|t| &mut t.body) {
                j.run.cancel(&mut t.doc);
                t.after_edit();
            }
        }
    }

    // ------------------------------------------------------------------ split view

    pub fn split_same(&mut self, side_by_side: bool) {
        if self.text().is_none() {
            return;
        }
        if let Some(Body::Text(t)) = self.tabs.get_mut(self.active).map(|t| &mut t.body) {
            t.view2.top = t.view.top;
            t.view2.left_px = t.view.left_px;
            t.view2.want_focus = false;
        }
        self.split = Some(Split { other: None, side_by_side, ratio: 0.5, sync: false, last_tops: (0.0, 0.0) });
    }

    pub fn split_with(&mut self, other_id: u64, side_by_side: bool) {
        if self.text().is_none() {
            return;
        }
        let ok = self.tabs.iter().any(|t| t.id == other_id && matches!(t.body, Body::Text(_)));
        if ok && self.tabs.get(self.active).map(|t| t.id) != Some(other_id) {
            self.split =
                Some(Split { other: Some(other_id), side_by_side, ratio: 0.5, sync: false, last_tops: (0.0, 0.0) });
        }
    }

    // ------------------------------------------------------------------ compare

    fn side_of_tab(&self, i: usize) -> Option<Side> {
        let t = self.tabs.get(i)?;
        let Body::Text(x) = &t.body else { return None };
        let mut doc = Document::new(x.doc.rope.clone());
        doc.mark_clean();
        let mut side = Side::new(&self.ctx, t.title.clone(), t.path.clone(), doc, x.lang(), x.encoding, x.eol);
        side.expect = x.stamp.map(|stamp| loader::Expect { stamp, hash: x.content_hash });
        Some(side)
    }

    fn add_diff_tab(&mut self, left: Side, right: Side) {
        let title = t!("tab.diff_title", left = left.title.as_str(), right = right.title.as_str());
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab {
            id,
            title,
            path: None,
            body: Body::Diff(Box::new(DiffTab::new(left, right))),
            pinned: false,
            start_dir: None,
            jump: None,
        });
        self.active = self.tabs.len() - 1;
        self.split = None;
    }

    pub fn compare_with_tab(&mut self, other: usize) {
        let (Some(l), Some(r)) = (self.side_of_tab(self.active), self.side_of_tab(other)) else {
            self.say(t!("toast.compare_two"));
            return;
        };
        self.add_diff_tab(l, r);
    }

    /// The active tab against its file on disk (read on a worker).
    pub fn compare_with_disk(&mut self) {
        let Some(path) = self.tab().and_then(|t| t.path.clone()) else {
            self.say(t!("toast.compare_no_file"));
            return;
        };
        self.compare_with_file(&path, true);
    }

    pub fn compare_with_file(&mut self, path: &Path, on_disk: bool) {
        let Some(left) = self.side_of_tab(self.active) else {
            self.say(t!("toast.compare_one"));
            return;
        };
        let p = path.to_path_buf();
        let p2 = p.clone();
        let job = Bg::spawn(&self.ctx, "compare-load", move |_| loader::load(&p2, None, &loader::Progress::default()));
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.compare_load = Some(CompareLoad {
            left,
            right_title: if on_disk { t!("tab.on_disk", name = name.as_str()) } else { name },
            path: p,
            job,
        });
    }

    pub fn compare_pick_file(&mut self) {
        self.compare_pick = true;
        let dir = self.current_folder();
        self.picker = Some(Picker::new(&self.ctx, Mode::Open, dir, String::new()));
    }

    /// Save one side of a compare; `force`: the user said to write over a changed or read-only file.
    pub fn save_diff_side(&mut self, tab: usize, right: bool, force: bool) {
        let ctx = self.ctx.clone();
        let Some(Body::Diff(d)) = self.tabs.get_mut(tab).map(|t| &mut t.body) else { return };
        let s = if right { &mut d.right } else { &mut d.left };
        let Some(path) = s.path.clone() else { return };
        if s.save.is_some() {
            return;
        }
        let (rope, enc, eol) = (s.doc.rope.clone(), s.encoding, s.eol);
        s.saving = (s.doc.history_depth(), s.doc.version);
        let opts = loader::SaveOpts { expect: s.expect.filter(|_| !force), overwrite_readonly: force };
        s.save = Some(Bg::spawn(&ctx, "save-compare", move |_| {
            loader::save_checked(&rope, &path, enc, eol, &loader::Progress::default(), opts)
        }));
    }

    pub fn diff_step(&mut self, forward: bool) {
        if let Some(Body::Diff(d)) = self.tabs.get_mut(self.active).map(|t| &mut t.body) {
            d.step(forward);
        }
    }

    pub fn modal_close_diff(&mut self, id: u64) {
        self.modal = Some(Modal::ConfirmCloseDiff(id));
    }
}

/// The folder text of the search as a path (`~/` is the home folder).
fn expand_folder(folder: &str) -> PathBuf {
    if let Some(rest) = folder.strip_prefix("~/") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest)).unwrap_or_else(|| PathBuf::from(folder))
    } else {
        PathBuf::from(folder)
    }
}
