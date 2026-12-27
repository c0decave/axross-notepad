//! The results panel at the bottom: find in files (the form, the results grouped by file with
//! a checkbox per file and per hit, replace in files), the bookmarks of all open files, and the
//! marks. It owns the search job and drains its results a few at a time per frame; what the
//! user chose (open a place, replace, close) goes back to the app as an [`Action`].

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use axross_notepad_core::fif::{self, FileHits, Hit};
use axross_notepad_core::loader::Stamp;
use axross_notepad_core::regex::Regex;
use axross_notepad_core::search::Options;
use egui::{Align, Align2, Color32, CornerRadius, Layout, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResTab {
    Files,
    Bookmarks,
    Marks,
}

pub struct Group {
    pub path: PathBuf,
    pub stamp: Stamp,
    pub hits: Vec<Hit>,
    pub checked: Vec<bool>,
    pub collapsed: bool,
    pub from_buffer: bool,
    pub truncated: bool,
    /// What a replace did to this file.
    pub outcome: Option<GroupOutcome>,
}

/// What a replace did to one file (the panel turns it into a text of the language in use).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupOutcome {
    Replaced(usize),
    /// Replaced, but there is no undo for this file (the system's text says why).
    ReplacedNoUndo(usize, String),
    /// The file is not what was searched any more.
    Changed,
    NothingToReplace,
    Skipped(fif::SkipReason),
    /// The system's text.
    Failed(String),
    NoSafetyCopy(String),
    NoJournal(String),
}

impl GroupOutcome {
    /// The words under the file's row.
    pub fn text(&self) -> String {
        use fif::SkipReason;
        match self {
            GroupOutcome::Replaced(n) => t!("outcome.replaced", count = *n),
            GroupOutcome::ReplacedNoUndo(n, e) => t!("outcome.replaced_no_undo", count = *n, detail = e.as_str()),
            GroupOutcome::Changed => t!("outcome.changed"),
            GroupOutcome::NothingToReplace => t!("outcome.nothing"),
            GroupOutcome::Skipped(SkipReason::OutsideLink) => t!("outcome.skip.outside_link"),
            GroupOutcome::Skipped(SkipReason::Binary) => t!("outcome.skip.binary"),
            GroupOutcome::Skipped(SkipReason::MixedEol) => t!("outcome.skip.mixed_eol"),
            GroupOutcome::Skipped(SkipReason::ReadOnly) => t!("outcome.skip.read_only"),
            GroupOutcome::Failed(e) => t!("outcome.failed", detail = e.as_str()),
            GroupOutcome::NoSafetyCopy(e) => t!("outcome.no_safety_copy", detail = e.as_str()),
            GroupOutcome::NoJournal(e) => t!("outcome.no_journal", detail = e.as_str()),
        }
    }
}

#[derive(Clone, Copy)]
enum RowRef {
    File(usize),
    Hit(usize, usize),
}

/// A line in the bookmark or mark list.
#[derive(Clone)]
pub struct ListRow {
    pub tab_id: u64,
    pub title: String,
    pub line: usize,
    pub col: usize,
    pub len: usize,
    pub preview: String,
}

pub enum Action {
    /// Open this place: file, line, column, length in chars.
    Open(PathBuf, usize, usize, usize),
    OpenTab(u64, usize, usize, usize),
    Search,
    Cancel,
    /// Replace the checked hits.
    Replace,
    /// Put the old content back (true: also into files edited since).
    UndoReplace(bool),
    PickFolder,
    UseCurrentFolder,
    ClearBookmarks,
    ClearMarks,
    Close,
}

pub struct Fif {
    pub folder: String,
    pub include: String,
    pub exclude: String,
    pub hidden: bool,
    pub max_mb: u32,
    pub opts: Options,
    pub replace: String,
    pub job: Option<fif::Job>,
    pub groups: Vec<Group>,
    rows: Vec<RowRef>,
    rows_dirty: bool,
    pub total_hits: usize,
    pub started: Option<Instant>,
    pub elapsed: Option<Duration>,
    pub error: Option<String>,
    pub selected: Option<(usize, usize)>,
    pub replace_job: Option<fif::ReplaceJob>,
    /// The journal folder of the last replace over files on disk (its undo).
    pub journal: Option<PathBuf>,
    /// The journal of the replace that is running: offered only once it has an entry
    /// (the previous one stays offered until then).
    pub new_journal: Option<PathBuf>,
    pub undo_job: Option<crate::bg::Bg<Vec<(PathBuf, fif::Undone)>>>,
    /// Files the last undo left alone because they were edited after the replace.
    pub undo_changed: usize,
    /// The first click on "Replace" arms it; the second does it.
    pub armed: bool,
    pub summary: String,
    pub focus: bool,
    /// The options the shown results were found with.
    pub searched: Option<Options>,
    re: Option<Regex>,
    /// Text versions of the open buffers when the search began (path -> version).
    pub buffer_versions: std::collections::HashMap<PathBuf, u64>,
}

impl Default for Fif {
    fn default() -> Fif {
        Fif {
            folder: String::new(),
            include: String::new(),
            exclude: ".git, node_modules, target".into(),
            hidden: false,
            max_mb: 32,
            opts: Options::default(),
            replace: String::new(),
            job: None,
            groups: vec![],
            rows: vec![],
            rows_dirty: false,
            total_hits: 0,
            started: None,
            elapsed: None,
            error: None,
            selected: None,
            replace_job: None,
            journal: None,
            new_journal: None,
            undo_job: None,
            undo_changed: 0,
            armed: false,
            summary: String::new(),
            focus: false,
            searched: None,
            re: None,
            buffer_versions: Default::default(),
        }
    }
}

impl Fif {
    pub fn clear_results(&mut self) {
        self.groups.clear();
        self.rows.clear();
        self.rows_dirty = false;
        self.total_hits = 0;
        self.selected = None;
        self.armed = false;
        self.summary.clear();
    }

    pub fn running(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.counters.done.load(Ordering::Relaxed))
    }

    pub fn begin(&mut self, job: fif::Job) {
        self.clear_results();
        self.error = None;
        self.job = Some(job);
        self.started = Some(Instant::now());
        self.elapsed = None;
        self.searched = Some(self.opts.clone());
        self.re = self.opts.compile().ok();
    }

    /// Take what the workers found, a bounded amount per frame.
    pub fn drain(&mut self) -> bool {
        let mut got = false;
        if let Some(j) = &self.job {
            for _ in 0..200 {
                match j.rx.try_recv() {
                    Ok(FileHits { path, stamp, hits, truncated, from_buffer }) => {
                        self.total_hits += hits.len();
                        self.groups.push(Group {
                            checked: vec![true; hits.len()],
                            path,
                            stamp,
                            hits,
                            collapsed: false,
                            from_buffer,
                            truncated,
                            outcome: None,
                        });
                        self.rows_dirty = true;
                        got = true;
                    }
                    Err(_) => break,
                }
            }
            if j.counters.done.load(Ordering::Relaxed) && self.elapsed.is_none() {
                // everything has been sent: wait until the channel is empty
                if j.rx.try_recv().is_err() {
                    self.elapsed = self.started.map(|s| s.elapsed());
                }
            }
        }
        if self.rows_dirty {
            self.rebuild_rows();
        }
        got
    }

    fn rebuild_rows(&mut self) {
        self.rows.clear();
        for (i, g) in self.groups.iter().enumerate() {
            self.rows.push(RowRef::File(i));
            if !g.collapsed {
                for j in 0..g.hits.len() {
                    self.rows.push(RowRef::Hit(i, j));
                }
            }
        }
        self.rows_dirty = false;
    }

    pub fn checked_counts(&self) -> (usize, usize) {
        let mut hits = 0;
        let mut files = 0;
        for g in &self.groups {
            if g.outcome.is_some() {
                continue;
            }
            let n = g.checked.iter().filter(|c| **c).count();
            if n > 0 {
                files += 1;
                hits += n;
            }
        }
        (hits, files)
    }

    /// The text a hit would become.
    fn replaced_preview(&self, h: &Hit) -> String {
        if !self.searched.as_ref().is_some_and(|o| o.regex) {
            return self.replace.clone();
        }
        let Some(re) = &self.re else { return self.replace.clone() };
        let start_b: usize = h.preview.chars().take(h.pm.start).map(|c| c.len_utf8()).sum();
        let end_b: usize = h.preview.chars().take(h.pm.end).map(|c| c.len_utf8()).sum();
        match re
            .captures_at(&h.preview, start_b)
            .filter(|c| c.get(0).is_some_and(|g| g.start() == start_b && g.end() == end_b))
        {
            Some(c) => {
                let mut s = String::new();
                c.expand(&self.replace, &mut s);
                s
            }
            None => self.replace.clone(),
        }
    }
}

pub struct Results {
    pub open: bool,
    pub tab: ResTab,
    pub fif: Fif,
    /// Height of the panel in points (dragged at its top edge).
    pub height: f32,
}

impl Default for Results {
    fn default() -> Results {
        Results { open: false, tab: ResTab::Files, fif: Fif::default(), height: 330.0 }
    }
}

fn pill(ui: &mut Ui, label: &str, on: bool, p: &theme::Palette) -> bool {
    let b = egui::Button::new(RichText::new(label).size(12.5).color(if on { p.accent_ink } else { p.ink2 }))
        .fill(if on { p.accent } else { Color32::TRANSPARENT })
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(theme::RADIUS_CONTROL))
        .min_size(vec2(0.0, 24.0));
    ui.add(b).clicked()
}

fn toggle(ui: &mut Ui, label: &str, tip: &str, on: &mut bool, p: &theme::Palette) -> bool {
    let b = egui::Button::new(RichText::new(label).size(12.5).color(if *on { p.accent_ink } else { p.ink2 }))
        .fill(if *on { p.accent } else { p.paper3 })
        .min_size(vec2(30.0, 26.0));
    if ui.add(b).on_hover_text(tip).clicked() {
        *on = !*on;
        return true;
    }
    false
}

/// A small check box; true when clicked.
fn check(ui: &mut Ui, rect: Rect, on: bool, p: &theme::Palette) -> bool {
    let r = ui.interact(rect, ui.scope_id().with(("chk", rect.min.x as i32, rect.min.y as i32)), Sense::click());
    let b = Rect::from_center_size(rect.center(), vec2(13.0, 13.0));
    ui.painter().rect(
        b,
        CornerRadius::same(3),
        if on { p.accent } else { p.paper3 },
        Stroke::new(1.0, if on { p.accent } else { p.rule2 }),
        egui::StrokeKind::Inside,
    );
    if on {
        let c = b.center();
        let s = Stroke::new(1.6, p.accent_ink);
        ui.painter().line_segment([c + vec2(-3.0, 0.5), c + vec2(-0.8, 3.0)], s);
        ui.painter().line_segment([c + vec2(-0.8, 3.0), c + vec2(3.5, -2.8)], s);
    }
    r.clicked()
}

fn short_path(path: &std::path::Path, root: &str) -> String {
    let s = path.display().to_string();
    let root = root.trim_end_matches('/');
    if !root.is_empty() {
        if let Some(r) = s.strip_prefix(root) {
            return r.trim_start_matches('/').to_string();
        }
    }
    s
}

impl Results {
    /// Draw the panel's content; what the user asked for.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        dark: bool,
        bookmarks: &[ListRow],
        marks: &[ListRow],
        current_file: Option<&str>,
    ) -> Vec<Action> {
        let p = if dark { &theme::DARK } else { &theme::LIGHT };
        let mut acts = vec![];
        // a compact form: the list is what the panel is for
        ui.spacing_mut().interact_size.y = 26.0;
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.spacing_mut().button_padding = vec2(10.0, 3.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (t, label) in [
                (ResTab::Files, t!("results.tab.files")),
                (ResTab::Bookmarks, t!("results.tab.bookmarks")),
                (ResTab::Marks, t!("results.tab.marks")),
            ] {
                if pill(ui, &label, self.tab == t, p) {
                    self.tab = t;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new(t!("button.close")).min_size(vec2(0.0, 24.0))).clicked() {
                    acts.push(Action::Close);
                }
            });
        });
        ui.add_space(2.0);
        match self.tab {
            ResTab::Files => self.show_files(ui, p, &mut acts, current_file),
            ResTab::Bookmarks => list(
                ui,
                p,
                bookmarks,
                &t!("results.no_bookmarks"),
                &mut acts,
                Action::ClearBookmarks,
                &t!("results.clear_all"),
            ),
            ResTab::Marks => {
                list(ui, p, marks, &t!("results.no_marks"), &mut acts, Action::ClearMarks, &t!("results.clear_all"))
            }
        }
        acts
    }

    fn show_files(&mut self, ui: &mut Ui, p: &theme::Palette, acts: &mut Vec<Action>, current_file: Option<&str>) {
        let f = &mut self.fif;
        let running = f.running();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(t!("fif.find")).size(12.5).color(p.muted));
            let r = ui.add(
                egui::TextEdit::singleline(&mut f.opts.pattern)
                    .hint_text(t!("fif.hint_pattern"))
                    .desired_width(280.0)
                    .align(Align2::LEFT_CENTER)
                    .font(egui::TextStyle::Monospace),
            );
            if f.focus {
                r.request_focus();
                f.focus = false;
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            toggle(ui, "Aa", &t!("tooltip.find.case"), &mut f.opts.case_sensitive, p);
            toggle(ui, ".*", &t!("tooltip.find.regex"), &mut f.opts.regex, p);
            toggle(ui, "W", &t!("tooltip.find.word"), &mut f.opts.whole_word, p);
            let go = ui.add(
                egui::Button::new(RichText::new(t!("fif.find_all")).color(p.accent_ink))
                    .fill(p.accent)
                    .min_size(vec2(84.0, 26.0)),
            );
            if go.clicked() || enter {
                acts.push(Action::Search);
            }
            if running && ui.add(egui::Button::new(t!("button.cancel")).min_size(vec2(0.0, 26.0))).clicked() {
                acts.push(Action::Cancel);
            }
            if running {
                ui.spinner();
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(t!("fif.folder")).size(12.5).color(p.muted));
            ui.add(
                egui::TextEdit::singleline(&mut f.folder)
                    .hint_text(t!("fif.hint_folder"))
                    .desired_width(360.0)
                    .align(Align2::LEFT_CENTER)
                    .font(egui::TextStyle::Monospace),
            );
            if ui.add(egui::Button::new(t!("fif.browse")).min_size(vec2(0.0, 26.0))).clicked() {
                acts.push(Action::PickFolder);
            }
            if ui
                .add_enabled(current_file.is_some(), egui::Button::new(t!("fif.this_folder")).min_size(vec2(0.0, 26.0)))
                .clicked()
            {
                acts.push(Action::UseCurrentFolder);
            }
            ui.label(RichText::new(t!("fif.files")).size(12.5).color(p.muted));
            ui.add(
                egui::TextEdit::singleline(&mut f.include)
                    .hint_text("*.rs, *.toml")
                    .align(Align2::LEFT_CENTER)
                    .desired_width(130.0),
            );
            ui.label(RichText::new(t!("fif.skip")).size(12.5).color(p.muted));
            ui.add(egui::TextEdit::singleline(&mut f.exclude).align(Align2::LEFT_CENTER).desired_width(150.0));
            ui.checkbox(&mut f.hidden, t!("fif.hidden"));
            ui.add(egui::DragValue::new(&mut f.max_mb).range(1..=1024).suffix(format!(" {}", t!("fif.max_mb"))));
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(t!("fif.replace")).size(12.5).color(p.muted));
            let r = ui.add(
                egui::TextEdit::singleline(&mut f.replace)
                    .hint_text(t!("fif.hint_replace"))
                    .desired_width(280.0)
                    .align(Align2::LEFT_CENTER)
                    .font(egui::TextStyle::Monospace),
            );
            if r.changed() {
                f.armed = false;
            }
            let (hits, files) = f.checked_counts();
            let busy = f.replace_job.is_some();
            let label = if f.armed {
                t!("fif.armed", hits = hits, files = t!("fif.in_files", count = files))
            } else {
                t!("fif.replace_checked", hits = hits)
            };
            let b = egui::Button::new(RichText::new(label).color(if f.armed { p.accent_ink } else { p.ink }))
                .fill(if f.armed { p.bad } else { p.paper3 })
                .min_size(vec2(0.0, 26.0));
            if ui.add_enabled(hits > 0 && !busy && !running, b).clicked() {
                if f.armed {
                    f.armed = false;
                    acts.push(Action::Replace);
                } else {
                    f.armed = true;
                }
            }
            if f.armed && ui.add(egui::Button::new(t!("fif.never_mind")).min_size(vec2(0.0, 26.0))).clicked() {
                f.armed = false;
            }
            if f.journal.is_some() && f.replace_job.is_none() && f.undo_job.is_none() {
                if ui
                    .add(egui::Button::new(t!("fif.undo_replace")).min_size(vec2(0.0, 26.0)))
                    .on_hover_text(t!("tooltip.fif.undo"))
                    .clicked()
                {
                    acts.push(Action::UndoReplace(false));
                }
                if f.undo_changed > 0
                    && ui
                        .add(egui::Button::new(t!("fif.restore_edited", count = f.undo_changed)).fill(p.paper3))
                        .on_hover_text(t!("tooltip.fif.restore_edited"))
                        .clicked()
                {
                    acts.push(Action::UndoReplace(true));
                }
            }
            if let Some(j) = &f.replace_job {
                ui.add(
                    egui::ProgressBar::new(j.done.load(Ordering::Relaxed) as f32 / j.total.max(1) as f32)
                        .desired_width(90.0)
                        .fill(p.accent),
                );
            }
            // status
            let status = if let Some(e) = &f.error {
                RichText::new(e.clone()).color(p.bad)
            } else if !f.summary.is_empty() {
                RichText::new(f.summary.clone()).color(p.ok)
            } else if let Some(j) = &f.job {
                let c = &j.counters;
                let t = f.elapsed.or_else(|| f.started.map(|s| s.elapsed())).unwrap_or_default().as_secs_f32();
                let mut s = format!(
                    "{}, {}",
                    t!(
                        "fif.status.found",
                        hits = t!("fif.hits", count = f.total_hits),
                        files = t!("fif.in_files", count = f.groups.len())
                    ),
                    t!("fif.status.searched", count = c.files_searched.load(Ordering::Relaxed))
                );
                let (b, l) = (c.skipped_binary.load(Ordering::Relaxed), c.skipped_large.load(Ordering::Relaxed));
                if b + l > 0 {
                    s.push_str(&format!(", {}", t!("fif.status.skipped", binary = b, large = l)));
                }
                s.push_str(&format!("  {}", t!("unit.seconds", secs = format!("{t:.1}"))));
                RichText::new(s).color(p.muted)
            } else {
                RichText::new("").color(p.muted)
            };
            ui.label(status.size(12.5));
        });
        ui.add_space(2.0);
        if f.groups.is_empty() {
            ui.add_space(6.0);
            let msg = if running {
                t!("fif.searching")
            } else if f.job.is_some() && f.error.is_none() {
                t!("fif.no_match")
            } else {
                t!("fif.empty_hint")
            };
            ui.label(RichText::new(msg).color(p.muted));
            return;
        }
        let row_h = 22.0;
        let total = f.rows.len();
        let root = f.folder.clone();
        let replace_on = !f.replace.is_empty() || f.armed;
        let mut toggled_collapse = None;
        let mut file_toggle: Option<(usize, bool)> = None;
        let mut hit_toggle: Option<(usize, usize)> = None;
        let mut open_hit: Option<(usize, usize)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, total, |ui, range| {
            for ri in range {
                let w = ui.available_width();
                let (rect, resp) = ui.allocate_exact_size(vec2(w, row_h), Sense::click());
                match f.rows[ri] {
                    RowRef::File(gi) => {
                        let g = &f.groups[gi];
                        ui.painter().rect_filled(rect, 0.0, p.paper3);
                        let all = g.checked.iter().all(|c| *c);
                        let any = g.checked.iter().any(|c| *c);
                        if check(ui, Rect::from_min_size(rect.min + vec2(4.0, 0.0), vec2(20.0, row_h)), all && any, p) {
                            file_toggle = Some((gi, !all));
                        }
                        let c = pos2(rect.left() + 38.0, rect.center().y);
                        let pts = if g.collapsed {
                            vec![c + vec2(-2.5, -4.0), c + vec2(3.0, 0.0), c + vec2(-2.5, 4.0)]
                        } else {
                            vec![c + vec2(-4.0, -2.5), c + vec2(4.0, -2.5), c + vec2(0.0, 3.0)]
                        };
                        ui.painter().add(egui::Shape::convex_polygon(pts, p.muted, Stroke::NONE));
                        let rel = short_path(&g.path, &root);
                        let name = rel.rsplit('/').next().unwrap_or(&rel).to_string();
                        let dir = rel[..rel.len() - name.len()].to_string();
                        let gal = ui.painter().layout_no_wrap(name.clone(), egui::FontId::proportional(13.5), p.ink);
                        let nw = gal.size().x;
                        ui.painter().galley(pos2(rect.left() + 52.0, rect.center().y - gal.size().y / 2.0), gal, p.ink);
                        ui.painter().text(
                            pos2(rect.left() + 62.0 + nw, rect.center().y),
                            Align2::LEFT_CENTER,
                            dir,
                            egui::FontId::proportional(12.0),
                            p.muted,
                        );
                        let mut tail = format!("{}", g.hits.len());
                        if g.truncated {
                            tail.push('+');
                        }
                        if g.from_buffer {
                            tail.push_str(&format!("  {}", t!("fif.tag_open")));
                        }
                        if let Some(o) = &g.outcome {
                            tail = o.text();
                        }
                        ui.painter().text(
                            pos2(rect.right() - 10.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            tail,
                            egui::FontId::proportional(12.0),
                            if g.outcome.is_some() { p.ok } else { p.muted },
                        );
                        if resp.clicked()
                            && ui.input(|i| i.pointer.interact_pos()).is_some_and(|q| q.x > rect.left() + 28.0)
                        {
                            toggled_collapse = Some(gi);
                        }
                    }
                    RowRef::Hit(gi, hi) => {
                        let g = &f.groups[gi];
                        let h = &g.hits[hi];
                        let sel = f.selected == Some((gi, hi));
                        if sel {
                            ui.painter().rect_filled(rect, 0.0, p.accent_soft);
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rect, 0.0, p.paper2);
                        }
                        if check(
                            ui,
                            Rect::from_min_size(rect.min + vec2(18.0, 0.0), vec2(20.0, row_h)),
                            g.checked[hi],
                            p,
                        ) {
                            hit_toggle = Some((gi, hi));
                        }
                        let x = rect.left() + 46.0;
                        let pos = format!("{}:{}", h.line + 1, h.col + 1);
                        ui.painter().text(
                            pos2(x + 54.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            pos,
                            egui::FontId::monospace(12.5),
                            p.muted,
                        );
                        let font = egui::FontId::monospace(13.0);
                        let chars: Vec<char> = h.preview.chars().collect();
                        let lead = chars.iter().take_while(|c| c.is_whitespace()).count().min(h.pm.start);
                        let pre: String = chars[lead..h.pm.start.min(chars.len())].iter().collect();
                        let mid: String =
                            chars[h.pm.start.min(chars.len())..h.pm.end.min(chars.len())].iter().collect();
                        let post: String = chars[h.pm.end.min(chars.len())..].iter().collect();
                        let clip = ui.painter().with_clip_rect(rect);
                        let mut cx = x + 66.0;
                        let g_pre = clip.layout_no_wrap(pre, font.clone(), p.ink2);
                        let wpre = g_pre.size().x;
                        clip.galley(pos2(cx, rect.center().y - g_pre.size().y / 2.0), g_pre, p.ink2);
                        cx += wpre;
                        let (mid_col, mid_bg) = if replace_on {
                            (p.bad, p.bad_soft)
                        } else {
                            (p.ink, theme::syntax(p.paper == theme::DARK.paper).match_active_bg)
                        };
                        let mut g_mid = clip.layout_no_wrap(mid, font.clone(), mid_col);
                        if replace_on {
                            // struck through: a line over the old text
                            let _ = &mut g_mid;
                        }
                        let wmid = g_mid.size().x;
                        clip.rect_filled(
                            Rect::from_min_size(pos2(cx - 1.0, rect.top() + 2.0), vec2(wmid + 2.0, row_h - 4.0)),
                            CornerRadius::same(3),
                            mid_bg,
                        );
                        clip.galley(pos2(cx, rect.center().y - g_mid.size().y / 2.0), g_mid, mid_col);
                        if replace_on {
                            clip.line_segment(
                                [pos2(cx, rect.center().y), pos2(cx + wmid, rect.center().y)],
                                Stroke::new(1.0, p.bad),
                            );
                        }
                        cx += wmid;
                        if replace_on {
                            let new = f.replaced_preview(h);
                            let g_new = clip.layout_no_wrap(new, font.clone(), p.ok);
                            let wn = g_new.size().x;
                            clip.rect_filled(
                                Rect::from_min_size(pos2(cx, rect.top() + 2.0), vec2(wn + 2.0, row_h - 4.0)),
                                CornerRadius::same(3),
                                p.ok_soft,
                            );
                            clip.galley(pos2(cx + 1.0, rect.center().y - g_new.size().y / 2.0), g_new, p.ok);
                            cx += wn + 2.0;
                        }
                        let g_post = clip.layout_no_wrap(post, font, p.ink2);
                        clip.galley(pos2(cx, rect.center().y - g_post.size().y / 2.0), g_post, p.ink2);
                        if resp.double_clicked() || (resp.clicked() && ui.input(|i| i.modifiers.command)) {
                            open_hit = Some((gi, hi));
                        } else if resp.clicked() {
                            f.selected = Some((gi, hi));
                            open_hit = Some((gi, hi));
                        }
                    }
                }
            }
        });
        if let Some((gi, v)) = file_toggle {
            f.groups[gi].checked.iter_mut().for_each(|c| *c = v);
            f.armed = false;
        }
        if let Some((gi, hi)) = hit_toggle {
            let c = &mut f.groups[gi].checked[hi];
            *c = !*c;
            f.armed = false;
        }
        if let Some(gi) = toggled_collapse {
            f.groups[gi].collapsed ^= true;
            f.rows_dirty = true;
        }
        if let Some((gi, hi)) = open_hit {
            let g = &f.groups[gi];
            let h = &g.hits[hi];
            acts.push(Action::Open(g.path.clone(), h.line, h.col, h.pm.end - h.pm.start));
        }
    }
}

fn list(
    ui: &mut Ui,
    p: &theme::Palette,
    rows: &[ListRow],
    empty: &str,
    acts: &mut Vec<Action>,
    clear: Action,
    clear_label: &str,
) {
    if rows.is_empty() {
        ui.add_space(6.0);
        ui.label(RichText::new(empty).color(p.muted));
        return;
    }
    let mut clear = Some(clear);
    ui.horizontal(|ui| {
        ui.label(RichText::new(t!("results.entries", count = rows.len())).size(12.5).color(p.muted));
        if ui.small_button(clear_label).clicked() {
            acts.extend(clear.take());
        }
    });
    let row_h = 22.0;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, rows.len(), |ui, range| {
        for i in range {
            let r = &rows[i];
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(rect, 0.0, p.paper2);
            }
            ui.painter().text(
                pos2(rect.left() + 12.0, rect.center().y),
                Align2::LEFT_CENTER,
                &r.title,
                egui::FontId::proportional(13.0),
                p.ink,
            );
            ui.painter().text(
                pos2(rect.left() + 190.0, rect.center().y),
                Align2::RIGHT_CENTER,
                format!("{}:{}", r.line + 1, r.col + 1),
                egui::FontId::monospace(12.5),
                p.muted,
            );
            ui.painter().with_clip_rect(rect).text(
                pos2(rect.left() + 204.0, rect.center().y),
                Align2::LEFT_CENTER,
                r.preview.trim(),
                egui::FontId::monospace(13.0),
                p.ink2,
            );
            if resp.clicked() {
                acts.push(Action::OpenTab(r.tab_id, r.line, r.col, r.len));
            }
        }
    });
}
