//! The text view: gutter, text, selections and carets painted by hand (a
//! monospace grid; only the visible lines are ever laid out), keyboard and
//! mouse editing, and its own scrollbars (so a file of a billion lines scrolls
//! as smoothly as one of ten).

use std::ops::Range;

use axross_notepad_core::doc::{Document, Motion, Sel};
use axross_notepad_core::highlight::classes_for_line;
use axross_notepad_core::lang::Class;
use axross_notepad_core::session::Settings;
use egui::{
    Align2, Color32, CornerRadius, Event, FontId, Key, Modifiers, PointerButton, Pos2, Rect, Sense, Stroke, Ui, vec2,
};

use crate::tab::{LargeTab, SpanCache, TextTab};
use crate::theme;

pub struct Ctx<'a> {
    pub s: &'a Settings,
    pub dark: bool,
    /// Matches of the search in the visible part of the text.
    pub matches: &'a [Range<usize>],
    pub active_match: Option<Range<usize>>,
    /// Another widget (a dialog, the find bar) has the keyboard.
    pub keyboard_elsewhere: bool,
}

#[derive(Default)]
pub struct Out {
    pub edited: bool,
    pub message: Option<String>,
    pub font_delta: f32,
    pub clicked: bool,
}

pub const GUTTER_PAD: f32 = 14.0;
const BAR: f32 = 13.0;

pub struct Metrics {
    pub font: FontId,
    pub cw: f32,
    pub lh: f32,
    pub row_h: f32,
}

pub fn metrics(ui: &Ui, size: f32) -> Metrics {
    let font = FontId::monospace(size);
    let (cw, row_h) = ui.fonts_mut(|f| (f.glyph_width(&font, 'M'), f.row_height(&font)));
    Metrics { font, cw, lh: (row_h * 1.38).round().max(row_h + 2.0), row_h }
}

fn cell_w(c: char) -> usize {
    match c as u32 {
        0x0300..=0x036F | 0x200B..=0x200F | 0xFE00..=0xFE0F | 0x20D0..=0x20FF => 0,
        0x1100..=0x115F
        | 0x2E80..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE6F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F
        | 0x1F900..=0x1F9FF
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

pub struct Cell {
    pub ch: char,
    pub col: usize,
    pub v: usize,
    pub w: usize,
}

/// The cells of a line that fall in the visual columns `v0..v1`.
pub fn cells(line: impl Iterator<Item = char>, tab: usize, v0: usize, v1: usize) -> Vec<Cell> {
    let mut out = vec![];
    let mut v = 0usize;
    for (col, ch) in line.enumerate() {
        if v >= v1 {
            break;
        }
        let w = if ch == '\t' { tab - v % tab } else { cell_w(ch) };
        if v + w > v0 || (w == 0 && v >= v0) {
            out.push(Cell { ch, col, v, w });
        }
        v += w;
    }
    out
}

/// Visual column of char column `col`.
pub fn vcol_of(line: impl Iterator<Item = char>, tab: usize, col: usize) -> usize {
    let mut v = 0;
    for (i, ch) in line.enumerate() {
        if i >= col {
            break;
        }
        v += if ch == '\t' { tab - v % tab } else { cell_w(ch) };
    }
    v
}

/// The char column at visual position `x` (in cells, fractional).
pub fn col_at(line: impl Iterator<Item = char>, tab: usize, x: f32) -> usize {
    let mut v = 0usize;
    let mut n = 0;
    for (i, ch) in line.enumerate() {
        let w = if ch == '\t' { tab - v % tab } else { cell_w(ch) };
        if x < v as f32 + w as f32 / 2.0 {
            return i;
        }
        v += w;
        n = i + 1;
    }
    n
}

fn line_chars(doc: &Document, l: usize) -> impl Iterator<Item = char> + '_ {
    let n = doc.line_len(l);
    doc.rope.line(l).chars().take(n)
}

struct Geo {
    rect: Rect,
    gutter_w: f32,
    text: Rect,
    vbar: Rect,
    hbar: Rect,
    visible_lines: usize,
}

fn geo(rect: Rect, m: &Metrics, line_count: u64, numbers: bool) -> Geo {
    let digits = (line_count.max(1).to_string().len()).max(3) as f32;
    let gutter_w = if numbers { digits * m.cw + GUTTER_PAD * 2.0 } else { GUTTER_PAD };
    let text = Rect::from_min_max(
        egui::pos2(rect.left() + gutter_w, rect.top()),
        egui::pos2(rect.right() - BAR, rect.bottom() - BAR),
    );
    Geo {
        rect,
        gutter_w,
        text,
        vbar: Rect::from_min_max(
            egui::pos2(rect.right() - BAR, rect.top()),
            egui::pos2(rect.right(), rect.bottom() - BAR),
        ),
        hbar: Rect::from_min_max(
            egui::pos2(rect.left() + gutter_w, rect.bottom() - BAR),
            egui::pos2(rect.right() - BAR, rect.bottom()),
        ),
        visible_lines: (text.height() / m.lh).ceil() as usize + 1,
    }
}

/// Draw a vertical and a horizontal scrollbar; returns true when `top`/`left` were changed by them.
fn scrollbars(
    ui: &mut Ui,
    id: egui::Id,
    g: &Geo,
    p: &theme::Palette,
    top: &mut f64,
    max_top: f64,
    page: f64,
    left: &mut f32,
    max_left: f32,
    content_w: f32,
) -> bool {
    let mut changed = false;
    // vertical
    let painter = ui.painter();
    painter.rect_filled(g.vbar, 0.0, p.paper2);
    if max_top > 0.0 {
        let total = max_top + page;
        let th = ((g.vbar.height() as f64 * page / total) as f32).clamp(28.0, g.vbar.height());
        let travel = g.vbar.height() - th;
        let y = g.vbar.top() + (*top / max_top).clamp(0.0, 1.0) as f32 * travel;
        let thumb = Rect::from_min_size(egui::pos2(g.vbar.left() + 3.0, y), vec2(BAR - 6.0, th));
        let r = ui.interact(g.vbar, id.with("vbar"), Sense::click_and_drag());
        if let (true, Some(pos)) = (r.dragged() || r.is_pointer_button_down_on(), r.interact_pointer_pos()) {
            if travel > 0.0 {
                let f = ((pos.y - g.vbar.top() - th / 2.0) / travel).clamp(0.0, 1.0) as f64;
                *top = f * max_top;
                changed = true;
            }
        }
        let col = if r.hovered() || r.dragged() { p.muted } else { p.rule2 };
        ui.painter().rect_filled(thumb, CornerRadius::same(3), col);
    }
    // horizontal
    ui.painter().rect_filled(g.hbar, 0.0, p.paper2);
    if max_left > 0.0 {
        let tw =
            ((g.hbar.width() * g.hbar.width() / content_w.max(1.0)).clamp(28.0, g.hbar.width())).min(g.hbar.width());
        let travel = g.hbar.width() - tw;
        let x = g.hbar.left() + (*left / max_left).clamp(0.0, 1.0) * travel;
        let thumb = Rect::from_min_size(egui::pos2(x, g.hbar.top() + 3.0), vec2(tw, BAR - 6.0));
        let r = ui.interact(g.hbar, id.with("hbar"), Sense::click_and_drag());
        if let (true, Some(pos)) = (r.dragged() || r.is_pointer_button_down_on(), r.interact_pointer_pos()) {
            if travel > 0.0 {
                *left = ((pos.x - g.hbar.left() - tw / 2.0) / travel).clamp(0.0, 1.0) * max_left;
                changed = true;
            }
        }
        let col = if r.hovered() || r.dragged() { p.muted } else { p.rule2 };
        ui.painter().rect_filled(thumb, CornerRadius::same(3), col);
    }
    changed
}

fn wheel(ui: &Ui, rect: Rect, m: &Metrics, top: &mut f64, left: &mut f32) -> f32 {
    let mut zoom = 0.0;
    if ui.rect_contains_pointer(rect) {
        let (d, ctrl) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers.command));
        if ctrl {
            zoom = d.y.signum() * if d.y.abs() > 0.5 { 1.0 } else { 0.0 };
        } else {
            *top -= (d.y / m.lh) as f64;
            *left -= d.x;
        }
    }
    zoom
}

fn paint_cells(
    ui: &Ui,
    line_rect_y: f32,
    m: &Metrics,
    text_left: f32,
    left_px: f32,
    cl: &[Cell],
    classes: &[Class],
    first_col: usize,
    syn: &theme::Syntax,
    ink: Color32,
    show_ws: bool,
    clip: Rect,
) {
    let painter = ui.painter_at(clip);
    let y = line_rect_y + (m.lh - m.row_h) / 2.0;
    let x_of = |v: usize| text_left + v as f32 * m.cw - left_px;
    let mut run = String::new();
    let mut run_v = 0usize;
    let mut run_class = Class::Plain;
    let flush = |run: &mut String, run_v: usize, class: Class| {
        if !run.is_empty() {
            painter.text(
                egui::pos2(x_of(run_v), y),
                Align2::LEFT_TOP,
                run.as_str(),
                m.font.clone(),
                syn.color(class, ink),
            );
            run.clear();
        }
    };
    let mut next_v = 0usize;
    for c in cl {
        let class = classes.get(c.col - first_col).copied().unwrap_or(Class::Plain);
        let simple = c.ch.is_ascii_graphic() || (c.ch == ' ' && !show_ws);
        if c.ch == '\t' || c.ch == ' ' {
            flush(&mut run, run_v, run_class);
            if show_ws {
                let (mid, ws) = (x_of(c.v) + c.w as f32 * m.cw / 2.0, syn.whitespace);
                if c.ch == ' ' {
                    painter.circle_filled(egui::pos2(mid, y + m.row_h / 2.0), 1.1, ws);
                } else {
                    let (a, b) = (
                        egui::pos2(x_of(c.v) + 3.0, y + m.row_h / 2.0),
                        egui::pos2(x_of(c.v + c.w) - 3.0, y + m.row_h / 2.0),
                    );
                    painter.line_segment([a, b], Stroke::new(1.0, ws));
                    painter.line_segment([b, egui::pos2(b.x - 3.0, b.y - 3.0)], Stroke::new(1.0, ws));
                    painter.line_segment([b, egui::pos2(b.x - 3.0, b.y + 3.0)], Stroke::new(1.0, ws));
                }
            }
            next_v = c.v + c.w;
            continue;
        }
        if simple && !run.is_empty() && class == run_class && c.v == next_v {
            run.push(c.ch);
        } else {
            flush(&mut run, run_v, run_class);
            if simple || (c.ch as u32) < 0x300 {
                run.push(c.ch);
                run_v = c.v;
                run_class = class;
            } else if !c.ch.is_control() {
                // wide and exotic glyphs: one by one, at their own cell
                painter.text(
                    egui::pos2(x_of(c.v), y),
                    Align2::LEFT_TOP,
                    c.ch.to_string(),
                    m.font.clone(),
                    syn.color(class, ink),
                );
            }
        }
        next_v = c.v + c.w;
    }
    flush(&mut run, run_v, run_class);
}

// ------------------------------------------------------------------------ the text editor

pub fn text_editor(ui: &mut Ui, t: &mut TextTab, cx: &Ctx) -> Out {
    let mut out = Out::default();
    let p = if cx.dark { &theme::DARK } else { &theme::LIGHT };
    let syn = theme::syntax(cx.dark);
    let m = metrics(ui, cx.s.font_size);
    let tab = cx.s.tab_width.max(1) as usize;
    let ground = theme::editor_bg(cx.dark);
    let size = ui.available_size_before_wrap();
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let id = resp.id;
    let g = geo(rect, &m, t.doc.line_count() as u64, cx.s.line_numbers);
    ui.painter().rect_filled(rect, 0.0, ground);
    if t.view.want_focus && !cx.keyboard_elsewhere {
        resp.request_focus();
        t.view.want_focus = false;
    }
    let focused = resp.has_focus() && !cx.keyboard_elsewhere;
    if focused {
        ui.memory_mut(|mem| {
            mem.set_focus_lock_filter(
                id,
                egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false },
            )
        });
    }

    // ---- input
    let mut keyed = false;
    if focused && !t.read_only {
        keyed = handle_events(ui, t, cx, &m, &g, &mut out);
    } else if focused {
        keyed = handle_read_only(ui, t, &mut out);
    }
    let lines = t.doc.line_count();
    mouse(ui, &resp, t, &m, &g, tab, &mut out);
    let zoom = wheel(ui, g.rect, &m, &mut t.view.top, &mut t.view.left_px);
    out.font_delta += zoom;
    if keyed || t.view.reveal {
        reveal(t, &m, &g, tab);
        t.view.reveal = false;
    }
    let max_top = (lines.saturating_sub(1)) as f64;
    t.view.top = t.view.top.clamp(0.0, max_top);
    let content_w = (t.view.max_vcols as f32 + 4.0) * m.cw;
    let max_left = (content_w - g.text.width()).max(0.0);
    t.view.left_px = t.view.left_px.clamp(0.0, max_left);

    // ---- paint
    let first = t.view.top.floor() as usize;
    let frac = (t.view.top - first as f64) as f32;
    let last = (first + g.visible_lines).min(lines);
    let origin_y = g.text.top() - frac * m.lh;
    // highlight spans of the visible lines (cached while nothing changes)
    let (b0, b1) = (
        t.doc.rope.line_to_byte(first),
        if last >= lines { t.doc.rope.len_bytes() } else { t.doc.rope.line_to_byte(last) },
    );
    let key = (t.hl.generation, t.doc.version, first, last);
    if t.span_cache.as_ref().map(|c| c.key) != Some(key) {
        t.span_cache = Some(SpanCache { key, spans: t.hl.spans(&t.doc.rope, b0..b1) });
    }
    let spans = &t.span_cache.as_ref().unwrap().spans;
    let text_clip = g.text;
    let painter = ui.painter_at(g.rect);
    let sels = t.doc.sels.clone();
    let head_lines: Vec<usize> = sels.iter().map(|s| t.doc.line_col(s.head).0).collect();
    let v0 = (t.view.left_px / m.cw).floor() as usize;
    let v1 = v0 + (g.text.width() / m.cw).ceil() as usize + 2;
    let mut max_v = t.view.max_vcols;
    for l in first..last {
        let y = origin_y + (l - first) as f32 * m.lh;
        let row = Rect::from_min_max(egui::pos2(g.text.left(), y), egui::pos2(g.text.right(), y + m.lh));
        if cx.s.highlight_current_line
            && head_lines.contains(&l)
            && sels.iter().all(|s| s.is_empty() || t.doc.line_col(s.start()).0 == t.doc.line_col(s.end()).0)
        {
            painter.rect_filled(row.intersect(g.text), 0.0, syn.current_line);
        }
        // selections and search matches on this line
        let ls = t.doc.rope.line_to_char(l);
        let ll = t.doc.line_len(l);
        let x_of_col =
            |col: usize| g.text.left() + vcol_of(line_chars(&t.doc, l), tab, col) as f32 * m.cw - t.view.left_px;
        for r in cx.matches {
            if r.end > ls && r.start <= ls + ll {
                let (a, b) = (r.start.max(ls) - ls, (r.end.min(ls + ll)) - ls);
                let col = if cx.active_match.as_ref() == Some(r) { syn.match_active_bg } else { syn.match_bg };
                painter.rect_filled(
                    Rect::from_min_max(egui::pos2(x_of_col(a), y + 1.0), egui::pos2(x_of_col(b), y + m.lh - 1.0))
                        .intersect(text_clip),
                    CornerRadius::same(2),
                    col,
                );
            }
        }
        for s in &sels {
            if s.is_empty() || s.end() <= ls || s.start() > ls + ll {
                continue;
            }
            let (a, b) = (s.start().max(ls) - ls, s.end().min(ls + ll) - ls);
            let mut x1 = x_of_col(b);
            if s.end() > ls + ll {
                x1 += m.cw * 0.6; // the line break is part of it
            }
            painter.rect_filled(
                Rect::from_min_max(egui::pos2(x_of_col(a), y), egui::pos2(x1, y + m.lh)).intersect(text_clip),
                0.0,
                syn.selection,
            );
        }
        // the text
        let cl = cells(line_chars(&t.doc, l), tab, v0, v1);
        if let Some(c0) = cl.first() {
            let c1 = cl.last().unwrap().col + 1;
            let classes = classes_for_line(&t.doc.rope, spans, l, c0.col..c1);
            paint_cells(
                ui,
                y,
                &m,
                g.text.left(),
                t.view.left_px,
                &cl,
                &classes,
                c0.col,
                syn,
                p.ink,
                cx.s.show_whitespace,
                text_clip,
            );
        }
        max_v = max_v.max(if ll < 4000 { vcol_of(line_chars(&t.doc, l), tab, ll) } else { v1 });
        // gutter number
        if cx.s.line_numbers {
            let active = head_lines.contains(&l);
            painter.text(
                egui::pos2(g.rect.left() + g.gutter_w - GUTTER_PAD, y + (m.lh - m.row_h) / 2.0),
                Align2::RIGHT_TOP,
                (l + 1).to_string(),
                m.font.clone(),
                if active { syn.gutter_active } else { syn.gutter },
            );
        }
    }
    t.view.max_vcols = max_v;
    // gutter edge
    painter.line_segment(
        [egui::pos2(g.text.left() - 0.5, g.rect.top()), egui::pos2(g.text.left() - 0.5, g.rect.bottom() - BAR)],
        Stroke::new(1.0, p.rule),
    );
    // carets
    if focused || cx.keyboard_elsewhere {
        let now = ui.input(|i| i.time);
        let on = !focused || (now % 1.1) < 0.7 || keyed;
        if focused {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        if on {
            for (i, s) in sels.iter().enumerate() {
                let (l, c) = t.doc.line_col(s.head);
                if l < first || l >= last {
                    continue;
                }
                let x = g.text.left() + vcol_of(line_chars(&t.doc, l), tab, c) as f32 * m.cw - t.view.left_px;
                let y = origin_y + (l - first) as f32 * m.lh;
                let primary = i + 1 == sels.len();
                let col = if primary { p.accent } else { p.accent.gamma_multiply(0.75) };
                painter.rect_filled(
                    Rect::from_min_size(egui::pos2(x - 1.0, y + 1.0), vec2(2.0, m.lh - 2.0)).intersect(text_clip),
                    0.0,
                    col,
                );
            }
        }
    }
    // scrollbars
    let page = (g.text.height() / m.lh) as f64;
    scrollbars(ui, id, &g, p, &mut t.view.top, max_top, page, &mut t.view.left_px, max_left, content_w);
    ui.painter().rect_filled(
        Rect::from_min_max(egui::pos2(g.rect.right() - BAR, g.rect.bottom() - BAR), g.rect.max),
        0.0,
        p.paper2,
    );
    out
}

fn reveal(t: &mut TextTab, m: &Metrics, g: &Geo, tab: usize) {
    let Some(s) = t.doc.sels.last().copied() else { return };
    let (l, c) = t.doc.line_col(s.head);
    let page = (g.text.height() / m.lh) as f64;
    if (l as f64) < t.view.top {
        t.view.top = l as f64;
    } else if (l as f64 + 1.0) > t.view.top + page {
        t.view.top = l as f64 + 1.0 - page;
    }
    let x = vcol_of(line_chars(&t.doc, l), tab, c) as f32 * m.cw;
    let w = g.text.width();
    if x < t.view.left_px + m.cw * 2.0 {
        t.view.left_px = (x - m.cw * 6.0).max(0.0);
    } else if x + m.cw * 3.0 > t.view.left_px + w {
        t.view.left_px = x + m.cw * 6.0 - w;
    }
}

fn pos_at(t: &TextTab, m: &Metrics, g: &Geo, tab: usize, pos: Pos2) -> usize {
    let lines = t.doc.line_count();
    let rel = ((pos.y - g.text.top()) / m.lh) as f64 + t.view.top;
    let l = (rel.floor().max(0.0) as usize).min(lines - 1);
    let x = (pos.x - g.text.left() + t.view.left_px) / m.cw;
    let col = col_at(line_chars(&t.doc, l), tab, x.max(0.0));
    t.doc.rope.line_to_char(l) + col.min(t.doc.line_len(l))
}

fn mouse(ui: &mut Ui, resp: &egui::Response, t: &mut TextTab, m: &Metrics, g: &Geo, tab: usize, out: &mut Out) {
    let (pressed, down, pos, shift, ctrl, dbl, tri) = ui.input(|i| {
        (
            i.pointer.button_pressed(PointerButton::Primary),
            i.pointer.button_down(PointerButton::Primary),
            i.pointer.interact_pos(),
            i.modifiers.shift,
            i.modifiers.command,
            i.pointer.button_double_clicked(PointerButton::Primary),
            i.pointer.button_triple_clicked(PointerButton::Primary),
        )
    });
    let Some(pos) = pos else { return };
    let in_text = g.text.contains(pos) || (pos.x < g.text.left() && g.rect.contains(pos) && pos.y < g.text.bottom());
    if pressed && in_text && resp.hovered() {
        out.clicked = true;
        resp.request_focus();
        let at = pos_at(t, m, g, tab, Pos2::new(pos.x.max(g.text.left()), pos.y));
        let doc = &mut t.doc;
        if tri {
            let (l, _) = doc.line_col(at);
            let a = doc.rope.line_to_char(l);
            let b = if l + 1 < doc.line_count() { doc.rope.line_to_char(l + 1) } else { doc.len_chars() };
            doc.sels = vec![Sel { anchor: a, head: b }];
        } else if dbl {
            let w = doc.word_at(at);
            doc.sels = vec![Sel { anchor: w.start, head: w.end }];
        } else if shift {
            let a = doc.sels.last().map(|s| s.anchor).unwrap_or(at);
            doc.sels = vec![Sel { anchor: a, head: at }];
        } else if ctrl {
            doc.sels.push(Sel::caret(at));
            doc.normalize();
        } else {
            doc.sels = vec![Sel::caret(at)];
        }
        doc.goal_col = None;
        t.view.dragging = true;
    } else if down && t.view.dragging {
        let at = pos_at(t, m, g, tab, Pos2::new(pos.x.max(g.text.left()), pos.y.clamp(g.text.top(), g.text.bottom())));
        // keep dragging past the edge: scroll
        if pos.y < g.text.top() {
            t.view.top -= ((g.text.top() - pos.y) / m.lh).min(3.0) as f64 * 0.3 + 0.05;
            ui.ctx().request_repaint();
        } else if pos.y > g.text.bottom() {
            t.view.top += ((pos.y - g.text.bottom()) / m.lh).min(3.0) as f64 * 0.3 + 0.05;
            ui.ctx().request_repaint();
        }
        if let Some(s) = t.doc.sels.last_mut() {
            s.head = at;
        }
        t.doc.normalize_keep_last();
    } else if !down {
        t.view.dragging = false;
    }
}

fn handle_read_only(ui: &mut Ui, t: &mut TextTab, out: &mut Out) -> bool {
    let mut keyed = false;
    let events = ui.input(|i| i.events.clone());
    for ev in events {
        match ev {
            Event::Copy => copy(ui, t, out, false),
            Event::Key { key, pressed: true, modifiers, .. } => {
                if let Some(m) = motion(key, modifiers) {
                    t.doc.move_sels(m, modifiers.shift, 30);
                    keyed = true;
                } else if key == Key::A && modifiers.command {
                    t.doc.select_all();
                    keyed = true;
                }
            }
            _ => {}
        }
    }
    keyed
}

fn motion(key: Key, m: Modifiers) -> Option<Motion> {
    Some(match key {
        Key::ArrowLeft if m.command => Motion::WordLeft,
        Key::ArrowRight if m.command => Motion::WordRight,
        Key::ArrowLeft => Motion::Left,
        Key::ArrowRight => Motion::Right,
        Key::ArrowUp if !m.alt && !(m.command && m.shift) => Motion::Up,
        Key::ArrowDown if !m.alt && !(m.command && m.shift) => Motion::Down,
        Key::Home if m.command => Motion::DocStart,
        Key::End if m.command => Motion::DocEnd,
        Key::Home => Motion::Home,
        Key::End => Motion::End,
        Key::PageUp => Motion::PageUp,
        Key::PageDown => Motion::PageDown,
        _ => return None,
    })
}

const MAX_CLIP_CHARS: usize = 64 << 20;

fn copy(ui: &Ui, t: &mut TextTab, out: &mut Out, cut: bool) {
    let whole_line = t.doc.sels.iter().all(|s| s.is_empty());
    let saved = t.doc.sels.clone();
    if whole_line {
        t.doc.expand_empty_to_lines();
    }
    let n: usize = t.doc.sels.iter().map(|s| s.end() - s.start()).sum();
    if n > MAX_CLIP_CHARS {
        out.message = Some("The selection is too large for the clipboard.".into());
        t.doc.sels = saved;
        return;
    }
    let text = t.doc.selected_text();
    ui.ctx().copy_text(text);
    if cut && !t.read_only {
        t.doc.backspace();
        out.edited = true;
    } else if whole_line {
        t.doc.sels = saved;
    }
}

fn handle_events(ui: &mut Ui, t: &mut TextTab, cx: &Ctx, m: &Metrics, g: &Geo, out: &mut Out) -> bool {
    let events = ui.input(|i| i.events.clone());
    let mut keyed = false;
    let page = (g.text.height() / m.lh) as usize;
    let v_before = t.doc.version;
    for ev in events {
        match ev {
            Event::Text(s) | Event::Ime(egui::ImeEvent::Commit(s)) => {
                let s: String = s.chars().filter(|c| !c.is_control() || *c == '\t').collect();
                if !s.is_empty() {
                    t.doc.insert_text(&s);
                    keyed = true;
                }
            }
            Event::Paste(s) => {
                let s = s.replace("\r\n", "\n").replace('\r', "\n");
                t.doc.insert_text(&s);
                keyed = true;
            }
            Event::Copy => copy(ui, t, out, false),
            Event::Cut => {
                copy(ui, t, out, true);
                keyed = true;
            }
            Event::Key { key, pressed: true, modifiers: md, .. } => {
                let d = &mut t.doc;
                if let Some(mo) = motion(key, md) {
                    d.move_sels(mo, md.shift, page);
                    keyed = true;
                    continue;
                }
                keyed = true;
                match key {
                    Key::Backspace if md.command => d.delete_word_back(),
                    Key::Backspace => d.backspace(),
                    Key::Delete if md.command => d.delete_word_forward(),
                    Key::Delete => d.delete_forward(),
                    Key::Enter => d.newline(),
                    Key::Tab => d.tab(md.shift),
                    Key::A if md.command => d.select_all(),
                    Key::Z if md.command && md.shift => {
                        d.redo();
                    }
                    Key::Z if md.command => {
                        d.undo();
                    }
                    Key::Y if md.command => {
                        d.redo();
                    }
                    Key::D if md.command => d.duplicate_line(),
                    Key::K if md.command && md.shift => d.delete_line(),
                    Key::ArrowUp if md.alt || (md.command && md.shift) => d.move_lines(-1),
                    Key::ArrowDown if md.alt || (md.command && md.shift) => d.move_lines(1),
                    Key::Slash if md.command => {
                        if let Some(c) = t.hl.lang().and_then(|l| l.line_comment()) {
                            d.toggle_comment(c);
                        }
                    }
                    Key::Escape => {
                        if d.sels.len() > 1 {
                            let l = *d.sels.last().unwrap();
                            d.sels = vec![l];
                        } else if let Some(s) = d.sels.first_mut() {
                            s.anchor = s.head;
                        }
                    }
                    _ => keyed = false,
                }
            }
            _ => {}
        }
    }
    if t.doc.version != v_before {
        out.edited = true;
        t.after_edit();
    }
    let _ = cx;
    keyed
}

// ------------------------------------------------------------------------ the huge-file viewer

pub fn large_viewer(ui: &mut Ui, t: &mut LargeTab, cx: &Ctx) -> Out {
    let mut out = Out::default();
    let p = if cx.dark { &theme::DARK } else { &theme::LIGHT };
    let syn = theme::syntax(cx.dark);
    let m = metrics(ui, cx.s.font_size);
    let size = ui.available_size_before_wrap();
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let lines = t.file.line_count();
    let g = geo(rect, &m, lines, true);
    ui.painter().rect_filled(rect, 0.0, theme::editor_bg(cx.dark));
    if resp.clicked() {
        resp.request_focus();
        out.clicked = true;
    }
    let focused = resp.has_focus() && !cx.keyboard_elsewhere;
    let page = (g.text.height() / m.lh) as f64;
    if focused {
        let events = ui.input(|i| i.events.clone());
        for ev in events {
            if let Event::Key { key, pressed: true, modifiers, .. } = ev {
                match key {
                    Key::ArrowDown => t.top += 1.0,
                    Key::ArrowUp => t.top -= 1.0,
                    Key::PageDown => t.top += page - 1.0,
                    Key::PageUp => t.top -= page - 1.0,
                    Key::Home if modifiers.command => t.top = 0.0,
                    Key::End if modifiers.command => t.top = lines as f64,
                    Key::ArrowLeft => t.left_px -= m.cw * 4.0,
                    Key::ArrowRight => t.left_px += m.cw * 4.0,
                    _ => {}
                }
            }
        }
    }
    out.font_delta += wheel(ui, g.rect, &m, &mut t.top, &mut t.left_px);
    let max_top = lines.saturating_sub(1) as f64;
    t.top = t.top.clamp(0.0, max_top);
    let content_w = (t.max_vcols as f32 + 4.0) * m.cw;
    let max_left = (content_w - g.text.width()).max(0.0);
    t.left_px = t.left_px.clamp(0.0, max_left);
    let first = t.top.floor() as u64;
    let frac = (t.top - first as f64) as f32;
    let count = g.visible_lines;
    t.fetcher.want(first, count);
    let painter = ui.painter_at(g.rect);
    let mut max_v = t.max_vcols;
    let tab = cx.s.tab_width.max(1) as usize;
    let v0 = (t.left_px / m.cw).floor() as usize;
    let v1 = v0 + (g.text.width() / m.cw).ceil() as usize + 2;
    let found_line = t.found.and_then(|(s, _)| t.file.line_of_offset(s).ok());
    for i in 0..count as u64 {
        let l = first + i;
        if l >= lines {
            break;
        }
        let y = g.text.top() - frac * m.lh + i as f32 * m.lh;
        if found_line == Some(l) {
            painter.rect_filled(
                Rect::from_min_max(egui::pos2(g.text.left(), y), egui::pos2(g.text.right(), y + m.lh))
                    .intersect(g.text),
                0.0,
                syn.match_bg,
            );
        }
        painter.text(
            egui::pos2(g.rect.left() + g.gutter_w - GUTTER_PAD, y + (m.lh - m.row_h) / 2.0),
            Align2::RIGHT_TOP,
            (l + 1).to_string(),
            m.font.clone(),
            syn.gutter,
        );
        match t.fetcher.line(l) {
            Some(text) => {
                let cl = cells(text.chars(), tab, v0, v1);
                paint_cells(ui, y, &m, g.text.left(), t.left_px, &cl, &[], 0, syn, p.ink, false, g.text);
                max_v = max_v.max(vcol_of(text.chars(), tab, text.chars().count()));
            }
            None => {
                // not read yet: a quiet bar
                let w = 120.0 + ((l * 37) % 200) as f32;
                painter.rect_filled(
                    Rect::from_min_size(egui::pos2(g.text.left() + 4.0, y + m.lh * 0.3), vec2(w, m.lh * 0.4))
                        .intersect(g.text),
                    CornerRadius::same(3),
                    p.paper2,
                );
            }
        }
    }
    t.max_vcols = max_v;
    painter.line_segment(
        [egui::pos2(g.text.left() - 0.5, g.rect.top()), egui::pos2(g.text.left() - 0.5, g.rect.bottom() - BAR)],
        Stroke::new(1.0, p.rule),
    );
    scrollbars(ui, resp.id, &g, p, &mut t.top, max_top, page, &mut t.left_px, max_left, content_w);
    ui.painter().rect_filled(
        Rect::from_min_max(egui::pos2(g.rect.right() - BAR, g.rect.bottom() - BAR), g.rect.max),
        0.0,
        p.paper2,
    );
    out
}
