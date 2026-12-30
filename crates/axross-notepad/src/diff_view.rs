//! Compare two texts: both sides next to each other with the rows of the line diff aligned (a
//! line that exists on one side only has an empty row opposite), changed lines tinted, the
//! changed characters inside them marked, a strip at the right with every change, and arrows
//! between the sides that copy a change over. The diff is computed on a worker, again a moment
//! after either side changes.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use axross_notepad_core::diff::{self, Diff, Row, RowKind};
use axross_notepad_core::doc::{Document, Kind};
use axross_notepad_core::encoding::{Encoding, LineEnding};
use axross_notepad_core::highlight::{Highlighter, Span, classes_for_line};
use axross_notepad_core::session::Settings;
use egui::{Align2, Color32, CornerRadius, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::bg::Bg;
use crate::editor::{cells, metrics, vcol_of};
use crate::theme;

pub struct Side {
    pub title: String,
    pub path: Option<PathBuf>,
    pub doc: Document,
    pub hl: Highlighter,
    pub encoding: Encoding,
    pub eol: LineEnding,
    /// What the file looked like when the side's text was taken from it: a save over another asks.
    pub expect: Option<axross_notepad_core::loader::Expect>,
    pub save: Option<Bg<std::io::Result<axross_notepad_core::loader::Saved>>>,
    /// History depth and version of the text being saved.
    pub saving: (usize, u64),
}

pub struct DiffTab {
    pub left: Side,
    pub right: Side,
    pub diff: Option<Diff>,
    job: Option<Bg<((u64, u64), Result<Diff, String>)>>,
    key: Option<(u64, u64)>,
    pub error: Option<String>,
    /// First visible row (fractional) and the horizontal scroll.
    pub top: f64,
    pub left_px: f32,
    /// The change the buttons are at.
    pub current: Option<usize>,
    changed_at: Instant,
    /// The side edited last (undo goes there).
    last_edit: Option<bool>,
    pub computing_since: Option<Instant>,
}

#[derive(Default)]
pub struct DiffOut {
    pub message: Option<String>,
    pub save: Option<bool>,
    pub font_delta: f32,
}

const MID: f32 = 34.0;
const STRIP: f32 = 14.0;
const LIMIT: Duration = Duration::from_secs(8);

impl Side {
    pub fn new(
        ctx: &egui::Context,
        title: String,
        path: Option<PathBuf>,
        doc: Document,
        lang: Option<axross_notepad_core::lang::Lang>,
        encoding: Encoding,
        eol: LineEnding,
    ) -> Side {
        let c = ctx.clone();
        let mut hl = Highlighter::new(move || c.request_repaint());
        hl.set_lang(lang);
        hl.sync(&doc.rope);
        Side { title, path, doc, hl, encoding, eol, expect: None, save: None, saving: (0, 0) }
    }
}

impl DiffTab {
    pub fn new(left: Side, right: Side) -> DiffTab {
        DiffTab {
            left,
            right,
            diff: None,
            job: None,
            key: None,
            error: None,
            top: 0.0,
            left_px: 0.0,
            current: None,
            changed_at: Instant::now() - Duration::from_secs(10),
            last_edit: None,
            computing_since: None,
        }
    }

    fn versions(&self) -> (u64, u64) {
        (self.left.doc.version, self.right.doc.version)
    }

    /// Start or collect the worker; true while a result is awaited.
    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        for s in [&mut self.left, &mut self.right] {
            s.hl.poll();
        }
        if let Some(j) = self.job.as_mut() {
            if let Some((key, r)) = j.poll() {
                self.job = None;
                self.computing_since = None;
                match r {
                    Ok(d) => {
                        // the hunk the buttons were at stays when it still exists
                        self.current = self.current.filter(|c| *c < d.hunks.len());
                        self.diff = Some(d);
                        self.error = None;
                    }
                    Err(e) => self.error = Some(e),
                }
                self.key = Some(key);
            }
        }
        let now = self.versions();
        if self.job.is_none() && self.key != Some(now) {
            if self.changed_at.elapsed() > Duration::from_millis(250) || self.diff.is_none() {
                let (a, b) = (self.left.doc.rope.clone(), self.right.doc.rope.clone());
                self.computing_since = Some(Instant::now());
                self.job = Some(Bg::spawn(ctx, "diff", move |_| (now, diff::diff_ropes(&a, &b, LIMIT))));
            } else {
                ctx.request_repaint_after(Duration::from_millis(260));
            }
        }
        self.job.is_some()
    }

    fn touch(&mut self, side_is_right: bool) {
        self.changed_at = Instant::now();
        self.last_edit = Some(side_is_right);
        let s = if side_is_right { &mut self.right } else { &mut self.left };
        let edits = std::mem::take(&mut s.doc.ts_edits);
        s.hl.edited(&edits);
        s.hl.sync(&s.doc.rope);
    }

    /// Make one side's lines of change `h` those of the other side.
    pub fn copy_hunk(&mut self, h: usize, to_right: bool) {
        let Some(d) = &self.diff else { return };
        if h >= d.hunks.len() || self.key != Some(self.versions()) {
            return;
        }
        let (l, r) = d.hunk_lines(h);
        let (dst, src, dr, sr) = if to_right {
            (&mut self.right.doc, &self.left.doc.rope, r, l)
        } else {
            (&mut self.left.doc, &self.right.doc.rope, l, r)
        };
        let (range, text) = diff::copy_lines_edit(&dst.rope, dr, src, sr);
        dst.apply(vec![(range, text)], Kind::Other, None);
        self.touch(to_right);
        self.current = Some(h);
    }

    pub fn undo(&mut self) -> bool {
        let right = self.last_edit.unwrap_or(true);
        let s = if right { &mut self.right } else { &mut self.left };
        let ok = s.doc.undo();
        if ok {
            self.touch(right);
        }
        ok
    }

    /// Step to the next or previous change (wrapping) and scroll it into view.
    pub fn step(&mut self, forward: bool) {
        let Some(d) = &self.diff else { return };
        let here = self.current.map(|c| d.hunks[c.min(d.hunks.len() - 1)].start).unwrap_or(self.top as usize);
        let next = if forward {
            match self.current {
                Some(c) if c + 1 < d.hunks.len() => Some(c + 1),
                Some(_) => d.hunks.first().map(|_| 0),
                None => d.next_hunk(here.saturating_sub(usize::from(self.top > 0.0))),
            }
        } else {
            match self.current {
                Some(c) if c > 0 => Some(c - 1),
                Some(_) => d.hunks.len().checked_sub(1),
                None => d.prev_hunk(here + 1),
            }
        };
        if let Some(h) = next {
            self.current = Some(h);
            self.top = (d.hunks[h].start as f64 - 3.0).max(0.0);
        }
    }

    pub fn change_count(&self) -> usize {
        self.diff.as_ref().map(|d| d.hunks.len()).unwrap_or(0)
    }
}

fn side_spans(s: &Side, lines: (usize, usize)) -> Vec<Span> {
    let r = &s.doc.rope;
    let n = r.len_lines();
    let (a, b) = (lines.0.min(n.saturating_sub(1)), lines.1.min(n));
    let b0 = r.line_to_byte(a);
    let b1 = if b >= n { r.len_bytes() } else { r.line_to_byte(b) };
    s.hl.spans(r, b0..b1)
}

fn line_range(rows: &[Row], pick: impl Fn(&Row) -> Option<usize>) -> (usize, usize) {
    let v: Vec<usize> = rows.iter().filter_map(pick).collect();
    (v.iter().copied().min().unwrap_or(0), v.iter().copied().max().map(|m| m + 1).unwrap_or(0))
}

pub fn show(ui: &mut Ui, d: &mut DiffTab, dark: bool, s: &Settings) -> DiffOut {
    let mut out = DiffOut::default();
    let p = if dark { &theme::DARK } else { &theme::LIGHT };
    let syn = theme::syntax(dark);
    let busy = d.poll(ui.ctx());
    // ---- toolbar
    egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 4)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.spacing_mut().button_padding = vec2(10.0, 3.0);
            ui.spacing_mut().interact_size.y = 26.0;
            let n = d.change_count();
            if ui.add_enabled(n > 0, egui::Button::new(t!("menu.compare.prev"))).on_hover_text("Alt+Up").clicked() {
                d.step(false);
            }
            if ui.add_enabled(n > 0, egui::Button::new(t!("menu.compare.next"))).on_hover_text("Alt+Down").clicked() {
                d.step(true);
            }
            let label = match (&d.diff, busy) {
                (None, _) => t!("diff.status.comparing"),
                (Some(_), true) => t!("diff.status.again", changes = t!("count.changes", count = n)),
                (Some(_), false) if n == 0 => t!("diff.status.same"),
                (Some(_), false) => match d.current {
                    Some(c) => t!("diff.status.at", n = c + 1, total = n),
                    None => t!("count.changes", count = n),
                },
            };
            ui.label(RichText::new(label).color(p.muted).size(12.5));
            if let Some(e) = &d.error {
                ui.label(RichText::new(e).color(p.bad).size(12.5));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (right, side) in [(true, &d.right), (false, &d.left)] {
                    let can = side.path.is_some() && side.doc.is_dirty() && side.save.is_none();
                    if ui
                        .add_enabled(
                            can,
                            egui::Button::new(if right { t!("diff.save_right") } else { t!("diff.save_left") }),
                        )
                        .on_disabled_hover_text(t!("diff.nothing_to_save"))
                        .clicked()
                    {
                        out.save = Some(right);
                    }
                }
            });
        });
    });
    let size = ui.available_size_before_wrap();
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let m = metrics(ui, s.font_size);
    let tab = s.tab_width.max(1) as usize;
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, theme::editor_bg(dark));
    let pane_w = ((rect.width() - MID - STRIP) / 2.0).floor();
    let lrect = Rect::from_min_size(rect.min, vec2(pane_w, rect.height()));
    let mrect = Rect::from_min_size(pos2(lrect.right(), rect.top()), vec2(MID, rect.height()));
    let rrect = Rect::from_min_size(pos2(mrect.right(), rect.top()), vec2(pane_w, rect.height()));
    let srect = Rect::from_min_max(pos2(rrect.right(), rect.top()), rect.max);
    // keyboard and wheel
    let hovered = ui.rect_contains_pointer(rect);
    if hovered {
        let (dd, ctrl) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers.command));
        if ctrl {
            if dd.y.abs() > 0.5 {
                out.font_delta += dd.y.signum();
            }
        } else {
            d.top -= (dd.y / m.lh) as f64;
            d.left_px = (d.left_px - dd.x).max(0.0);
        }
    }
    let (alt_up, alt_down, undo) = ui.input_mut(|i| {
        (
            i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::ALT, egui::Key::ArrowUp)),
            i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::ALT, egui::Key::ArrowDown)),
            i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Z)),
        )
    });
    if alt_up {
        d.step(false);
    }
    if alt_down {
        d.step(true);
    }
    if undo && !d.undo() {
        out.message = Some(t!("diff.nothing_to_undo"));
    }
    let Some(df) = d.diff.clone() else {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            t!("diff.status.comparing"),
            egui::FontId::proportional(16.0),
            p.muted,
        );
        return out;
    };
    let rows_n = df.rows.len();
    let page = (rect.height() / m.lh) as f64;
    d.top = d.top.clamp(0.0, (rows_n as f64 - 1.0).max(0.0));
    let first = d.top.floor() as usize;
    let frac = (d.top - first as f64) as f32;
    let count = (rect.height() / m.lh).ceil() as usize + 1;
    let last = (first + count).min(rows_n);
    let vis = &df.rows[first.min(rows_n)..last];
    let (la, lb) = line_range(vis, |r| r.left);
    let (ra, rb) = line_range(vis, |r| r.right);
    let lsp = side_spans(&d.left, (la, lb));
    let rsp = side_spans(&d.right, (ra, rb));
    let digits = df.left_lines.max(df.right_lines).to_string().len().max(3) as f32;
    let gw = digits * m.cw + 16.0;
    let v0 = (d.left_px / m.cw).floor() as usize;
    let v1 = v0 + (((pane_w - gw) / m.cw).ceil() as usize) + 2;
    let mut max_v = 0usize;

    let mut paint_side = |side: &Side,
                          spans: &[Span],
                          r: Rect,
                          line_of: &dyn Fn(&Row) -> Option<usize>,
                          strong: Color32,
                          soft: Color32,
                          own: RowKind,
                          inline_of: &dyn Fn(&Row) -> &Vec<std::ops::Range<usize>>| {
        let text_rect = Rect::from_min_max(pos2(r.left() + gw, r.top()), r.max);
        let clip = painter.with_clip_rect(r);
        for (i, row) in vis.iter().enumerate() {
            let y = rect.top() - frac * m.lh + i as f32 * m.lh;
            let band = Rect::from_min_max(pos2(r.left(), y), pos2(r.right(), y + m.lh));
            let line = line_of(row);
            let fill = match (row.kind, line) {
                (RowKind::Equal, _) => None,
                (RowKind::Changed, _) => Some(p.accent_soft),
                (k, Some(_)) if k == own => Some(soft),
                (_, None) => Some(p.paper3),
                _ => None,
            };
            if let Some(f) = fill {
                clip.rect_filled(band, 0.0, f);
            }
            if df.hunks.get(d.current.unwrap_or(usize::MAX)).is_some_and(|h| h.contains(&(first + i))) {
                clip.rect_filled(Rect::from_min_size(band.min, vec2(3.0, m.lh)), 0.0, p.accent);
            }
            let Some(l) = line else { continue };
            // the line number
            clip.text(
                pos2(r.left() + gw - 8.0, y + (m.lh - m.row_h) / 2.0),
                Align2::RIGHT_TOP,
                (l + 1).to_string(),
                m.font.clone(),
                syn.gutter,
            );
            let chars = || {
                let n = side.doc.line_len(l);
                side.doc.rope.line(l).chars().take(n)
            };
            // changed characters
            for ir in inline_of(row) {
                let (a, b) = (vcol_of(chars(), tab, ir.start), vcol_of(chars(), tab, ir.end));
                let x0 = text_rect.left() + a as f32 * m.cw - d.left_px;
                let x1 = text_rect.left() + b.max(a + 1) as f32 * m.cw - d.left_px;
                clip.rect_filled(
                    Rect::from_min_max(pos2(x0, y + 1.0), pos2(x1, y + m.lh - 1.0)).intersect(text_rect),
                    CornerRadius::same(2),
                    strong,
                );
            }
            let cl = cells(chars(), tab, v0, v1);
            if let Some(c0) = cl.first() {
                let c1 = cl.last().unwrap().col + 1;
                let classes = classes_for_line(&side.doc.rope, spans, l, c0.col..c1);
                crate::editor::paint_cells_pub(
                    ui,
                    y,
                    &m,
                    text_rect.left(),
                    d.left_px,
                    &cl,
                    &classes,
                    c0.col,
                    syn,
                    p.ink,
                    text_rect,
                );
            }
            max_v = max_v.max(vcol_of(chars(), tab, side.doc.line_len(l).min(4000)));
        }
        clip.line_segment(
            [pos2(r.left() + gw - 0.5, r.top()), pos2(r.left() + gw - 0.5, r.bottom())],
            Stroke::new(1.0, p.rule),
        );
    };
    paint_side(&d.left, &lsp, lrect, &|r| r.left, syn.diff_del_strong, p.bad_soft, RowKind::Left, &|r| &r.inline_left);
    paint_side(&d.right, &rsp, rrect, &|r| r.right, syn.diff_add_strong, p.ok_soft, RowKind::Right, &|r| {
        &r.inline_right
    });
    // the middle: copy arrows at the first row of every change in view
    painter.rect_filled(mrect, 0.0, p.paper2);
    painter.line_segment([pos2(mrect.left(), rect.top()), pos2(mrect.left(), rect.bottom())], Stroke::new(1.0, p.rule));
    painter
        .line_segment([pos2(mrect.right(), rect.top()), pos2(mrect.right(), rect.bottom())], Stroke::new(1.0, p.rule));
    let from_h = df.hunks.partition_point(|h| h.end <= first);
    let mut copy: Option<(usize, bool)> = None;
    for (hi, h) in df.hunks.iter().enumerate().skip(from_h) {
        if h.start >= last {
            break;
        }
        let y = rect.top() - frac * m.lh + (h.start as f32 - first as f32) * m.lh;
        for (k, (label, to_right)) in [("\u{2039}", false), ("\u{203A}", true)].into_iter().enumerate() {
            let b = Rect::from_min_size(
                pos2(mrect.left() + 3.0 + k as f32 * 15.0, y + 2.0),
                vec2(14.0, (m.lh - 4.0).max(14.0)),
            );
            let r = ui.interact(b, ui.scope_id().with(("copy", hi, k)), Sense::click());
            let col = if r.hovered() { p.accent } else { p.muted };
            painter.rect_filled(b, CornerRadius::same(3), if r.hovered() { p.accent_soft } else { p.paper3 });
            painter.text(b.center(), Align2::CENTER_CENTER, label, egui::FontId::proportional(15.0), col);
            r.clone().on_hover_text(if to_right { t!("diff.copy_right") } else { t!("diff.copy_left") });
            if r.clicked() {
                copy = Some((hi, to_right));
            }
        }
    }
    // the overview strip
    painter.rect_filled(srect, 0.0, p.paper2);
    if rows_n > 0 {
        let stride = (df.hunks.len() / 3000).max(1);
        for (hi, h) in df.hunks.iter().enumerate().step_by(stride) {
            let y0 = srect.top() + h.start as f32 / rows_n as f32 * srect.height();
            let y1 = (srect.top() + h.end as f32 / rows_n as f32 * srect.height()).max(y0 + 2.0);
            let kind = df.rows[h.start].kind;
            let col = match kind {
                RowKind::Left => p.bad,
                RowKind::Right => p.ok,
                _ => p.accent,
            };
            let col = if d.current == Some(hi) { p.ink } else { col };
            painter.rect_filled(
                Rect::from_min_max(pos2(srect.left() + 2.0, y0), pos2(srect.right() - 2.0, y1)),
                1.0,
                col,
            );
        }
        let vy = srect.top() + first as f32 / rows_n as f32 * srect.height();
        let vh = (page as f32 / rows_n as f32 * srect.height()).max(6.0);
        painter.rect_stroke(
            Rect::from_min_size(pos2(srect.left(), vy), vec2(srect.width(), vh)).intersect(srect),
            0.0,
            Stroke::new(1.0, p.rule2),
            egui::StrokeKind::Inside,
        );
        let sr = ui.interact(srect, ui.scope_id().with("diff-strip"), Sense::click_and_drag());
        if let (true, Some(pos)) = (sr.clicked() || sr.dragged(), sr.interact_pointer_pos()) {
            d.top = ((pos.y - srect.top()) / srect.height()) as f64 * rows_n as f64 - page / 2.0;
        }
    }
    let content_w = (max_v as f32 + 4.0) * m.cw;
    d.left_px = d.left_px.min((content_w - (pane_w - gw)).max(0.0));
    let _ = resp;
    if let Some((h, to_right)) = copy {
        d.copy_hunk(h, to_right);
        out.message =
            Some(if to_right { t!("diff.copied_right", n = h + 1) } else { t!("diff.copied_left", n = h + 1) });
    }
    out
}
