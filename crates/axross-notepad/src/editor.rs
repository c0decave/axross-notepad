//! The text view: gutter, text, selections and carets painted by hand (a
//! monospace grid; only the visible lines are ever laid out), keyboard and
//! mouse editing, and its own scrollbars (so a file of a billion lines scrolls
//! as smoothly as one of ten).

use std::ops::Range;

use axross_notepad_core::cols::column_sels;
use axross_notepad_core::doc::{Motion, Sel};
use axross_notepad_core::fold::Hidden;
use axross_notepad_core::highlight::classes_for_line;
use axross_notepad_core::lang::Class;
use axross_notepad_core::macros::Command;
use axross_notepad_core::session::Settings;
use egui::{
    Align2, Color32, CornerRadius, Event, FontId, Key, Modifiers, PointerButton, Pos2, Rect, Sense, Stroke, Ui, vec2,
};

use crate::tab::PasteJob;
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
    /// What the keys did, as editor commands (the macro recorder's input).
    pub commands: Vec<Command>,
    /// The view scrolled by itself (a click in the minimap, the caret): for synced scrolling.
    pub scrolled: bool,
    /// The widget id of the text area (the app tells it from a text field that has the keyboard).
    pub id: Option<egui::Id>,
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

use axross_notepad_core::cols::cell_w;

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

pub use axross_notepad_core::cols::vcol_of;

/// The cells of line `l` in the visual columns `v0..v1`; a long line is windowed, not walked.
fn cells_of_line(doc: &axross_notepad_core::doc::Document, l: usize, tab: usize, v0: usize, v1: usize) -> Vec<Cell> {
    let n = doc.line_len(l);
    if n <= LONG_LINE {
        return cells(line_chars(doc, l), tab, v0, v1);
    }
    let ls = doc.rope.line_to_char(l);
    let (a, b) = (v0.min(n), v1.min(n));
    doc.rope.slice(ls + a..ls + b).chars().enumerate().map(|(i, ch)| Cell { ch, col: a + i, v: a + i, w: 1 }).collect()
}

use axross_notepad_core::cols::{LONG_LINE, col_at_line, line_chars, vcol_of_line};

const BM_W: f32 = 14.0;
const FOLD_W: f32 = 18.0;

struct Geo {
    rect: Rect,
    text: Rect,
    vbar: Rect,
    hbar: Rect,
    visible_lines: usize,
    /// The minimap's place (empty when there is none).
    mm: Rect,
    /// Right edge of the line numbers; centres of the bookmark dot and the fold chevron.
    num_right: f32,
    bm_x: f32,
    fold_x: f32,
}

/// `folds`: the gutter has a bookmark column and a fold column (the text editor); `mm_w`: room
/// for the minimap.
fn geo(rect: Rect, m: &Metrics, line_count: u64, numbers: bool, folds: bool, mm_w: f32) -> Geo {
    let digits = (line_count.max(1).to_string().len()).max(3) as f32;
    let gutter_w = match (folds, numbers) {
        (true, true) => BM_W + digits * m.cw + 10.0 + FOLD_W,
        (true, false) => BM_W + FOLD_W,
        (false, true) => digits * m.cw + GUTTER_PAD * 2.0,
        (false, false) => GUTTER_PAD,
    };
    let num_right = if folds { rect.left() + BM_W + digits * m.cw } else { rect.left() + gutter_w - GUTTER_PAD };
    let text = Rect::from_min_max(
        egui::pos2(rect.left() + gutter_w, rect.top()),
        egui::pos2(rect.right() - BAR - mm_w, rect.bottom() - BAR),
    );
    let mm = if mm_w > 0.0 {
        Rect::from_min_max(
            egui::pos2(rect.right() - BAR - mm_w, rect.top()),
            egui::pos2(rect.right() - BAR, rect.bottom() - BAR),
        )
    } else {
        Rect::NOTHING
    };
    Geo {
        rect,
        mm,
        num_right,
        bm_x: rect.left() + BM_W / 2.0 + 1.0,
        fold_x: rect.left() + gutter_w - FOLD_W / 2.0,
        text,
        vbar: Rect::from_min_max(
            egui::pos2(rect.right() - BAR, rect.top()),
            egui::pos2(rect.right(), rect.bottom() - BAR),
        ),
        hbar: Rect::from_min_max(
            egui::pos2(rect.left() + gutter_w, rect.bottom() - BAR),
            egui::pos2(rect.right() - BAR - mm_w, rect.bottom()),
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
        // (a text area squeezed to nothing by banners and panels has no height: no thumb, no panic)
        let bar_h = g.vbar.height().max(0.0);
        let th = ((bar_h as f64 * page / total) as f32).clamp(28.0_f32.min(bar_h), bar_h);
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
        let bar_w = g.hbar.width().max(0.0);
        let tw = ((bar_w * bar_w / content_w.max(1.0)).clamp(28.0_f32.min(bar_w), bar_w)).min(bar_w);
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

fn wheel(ui: &Ui, rect: Rect, m: &Metrics, top: &mut f64, left: &mut f32, hidden: &Hidden, lines: usize) -> f32 {
    let mut zoom = 0.0;
    if ui.rect_contains_pointer(rect) {
        // (egui turns Ctrl+wheel and a pinch into a zoom factor and leaves no scroll)
        let (d, z) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
        if (z - 1.0).abs() > 1e-4 {
            zoom = if z > 1.0 { 1.0 } else { -1.0 };
        } else {
            *top = scroll_rows(*top, -(d.y / m.lh) as f64, hidden, lines);
            *left -= d.x;
        }
    }
    zoom
}

/// Move the top of the view by `delta` rows (folded lines are not rows).
pub fn scroll_rows(top: f64, delta: f64, hidden: &Hidden, lines: usize) -> f64 {
    if hidden.is_empty() || delta == 0.0 {
        return top + delta;
    }
    let first = hidden.visible_from(top.floor().max(0.0) as usize);
    let frac = if first == top.floor() as usize { top - first as f64 } else { 0.0 };
    let f = frac + delta;
    let steps = f.floor();
    let rem = f - steps;
    let l = if steps >= 0.0 {
        hidden.line_after_rows(first, steps as usize, lines)
    } else {
        hidden.line_before_rows(first, (-steps) as usize)
    };
    l as f64 + rem
}

pub fn paint_cells_pub(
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
    clip: Rect,
) {
    paint_cells(ui, line_rect_y, m, text_left, left_px, cl, classes, first_col, syn, ink, false, clip)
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
        if (c.ch as u32) < 0x20 || c.ch as u32 == 0x7F {
            // a control character (a CR kept in a text, a NUL of a binary file): its name, small
            flush(&mut run, run_v, run_class);
            painter.text(
                egui::pos2(x_of(c.v) + m.cw / 2.0, y + m.row_h / 2.0),
                Align2::CENTER_CENTER,
                control_name(c.ch),
                FontId::monospace(m.font.size * 0.32),
                syn.whitespace,
            );
            next_v = c.v + c.w;
            continue;
        }
        if simple && !run.is_empty() && class == run_class && c.v == next_v {
            run.push(shown(c.ch));
        } else {
            flush(&mut run, run_v, run_class);
            if simple || (c.ch as u32) < 0x300 {
                run.push(shown(c.ch));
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

/// The name of a control character, three letters (drawn small in its cell).
fn control_name(c: char) -> &'static str {
    const N: [&str; 32] = [
        "NUL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "BEL", "BS", "HT", "LF", "VT", "FF", "CR", "SO", "SI", "DLE",
        "DC1", "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM", "SUB", "ESC", "FS", "GS", "RS", "US",
    ];
    match c as u32 {
        n @ 0..=0x1F => N[n as usize],
        0x7F => "DEL",
        _ => "?",
    }
}

fn shown(c: char) -> char {
    c
}

/// The first visible line of the view and the fraction of it that is scrolled off.
pub fn view_first(top: f64, hidden: &Hidden, lines: usize) -> (usize, f32) {
    let t = top.floor().max(0.0) as usize;
    let first = hidden.visible_from(t).min(lines.saturating_sub(1));
    let frac = if first == t { (top - first as f64) as f32 } else { 0.0 };
    (first, frac.clamp(0.0, 1.0))
}

/// The visible lines of the view, from the top.
fn visible_rows(first: usize, count: usize, hidden: &Hidden, lines: usize) -> Vec<usize> {
    let mut rows = Vec::with_capacity(count);
    let mut l = first;
    rows.push(l);
    while rows.len() < count {
        match hidden.next(l, lines) {
            Some(n) => {
                rows.push(n);
                l = n;
            }
            None => break,
        }
    }
    rows
}

fn hidden_hash(h: &Hidden) -> usize {
    h.ranges.iter().fold(h.ranges.len(), |a, (x, y)| a.wrapping_mul(31).wrapping_add(x * 7 + y))
}

fn chevron(painter: &egui::Painter, c: egui::Pos2, open: bool, col: Color32) {
    let pts = if open {
        vec![c + vec2(-3.5, -2.0), c + vec2(3.5, -2.0), c + vec2(0.0, 2.5)]
    } else {
        vec![c + vec2(-2.0, -3.5), c + vec2(2.5, 0.0), c + vec2(-2.0, 3.5)]
    };
    painter.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
}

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
    out.id = Some(id);
    let mm_w = if cx.s.minimap && rect.width() > 360.0 { crate::minimap_view::PANEL_W } else { 0.0 };
    let g = geo(rect, &m, t.doc.line_count() as u64, cx.s.line_numbers, true, mm_w);
    ui.painter().rect_filled(rect, 0.0, ground);
    t.view.last_geo = Some((g.text, m.cw, m.lh, g.vbar));
    resp.context_menu(|ui| {
        let ro = t.read_only;
        let mut ask = None;
        if ui.add_enabled(!ro, egui::Button::new(t!("menu.edit.cut")).shortcut_text("Ctrl+X")).clicked() {
            ask = Some(egui::ViewportCommand::RequestCut);
        }
        if ui.add(egui::Button::new(t!("menu.edit.copy")).shortcut_text("Ctrl+C")).clicked() {
            ask = Some(egui::ViewportCommand::RequestCopy);
        }
        if ui.add_enabled(!ro, egui::Button::new(t!("menu.edit.paste")).shortcut_text("Ctrl+V")).clicked() {
            ask = Some(egui::ViewportCommand::RequestPaste);
        }
        ui.separator();
        if ui.add(egui::Button::new(t!("menu.edit.select_all")).shortcut_text("Ctrl+A")).clicked() {
            t.doc.select_all();
            ui.close();
        }
        if let Some(c) = ask {
            t.view.want_focus = true;
            ui.ctx().send_viewport_cmd(c);
            ui.ctx().request_repaint();
            ui.close();
        }
    });
    t.update_folds(ui.ctx(), tab);
    if t.view.want_focus && !cx.keyboard_elsewhere {
        resp.request_focus();
        t.view.want_focus = false;
    }
    let focused = resp.has_focus() && !cx.keyboard_elsewhere;
    // the canvas is one multi-line text input for a screen reader: its label, the line the caret is on, and where
    {
        let pr = t.doc.primary();
        let (line, col) = t.doc.line_col(pr.head);
        let cur: String =
            t.doc.rope.line(line.min(t.doc.line_count() - 1)).chars().take(400).filter(|c| *c != '\n').collect();
        let label = match t.lang() {
            Some(l) => t!("accessibility.editor_lang", lang = l.name()),
            None => t!("accessibility.editor"),
        };
        let pos = if t.doc.sels.len() > 1 {
            t!(
                "accessibility.position_cursors",
                line = line + 1,
                lines = t.doc.line_count(),
                col = col + 1,
                cursors = t!("status.cursors", count = t.doc.sels.len())
            )
        } else {
            t!("accessibility.position", line = line + 1, lines = t.doc.line_count(), col = col + 1)
        };
        let selected =
            (!pr.is_empty()).then(|| t.doc.slice_string(pr.range().start..pr.range().end.min(pr.range().start + 200)));
        ui.ctx().accesskit_node_builder(id, |n| {
            n.set_role(egui::accesskit::Role::MultilineTextInput);
            n.set_label(label);
            n.set_value(cur);
            n.set_description(match selected {
                Some(sel) => t!("accessibility.selected", pos = pos.as_str(), sel = sel),
                None => pos,
            });
            if t.read_only {
                n.set_read_only();
            }
        });
    }
    if focused {
        ui.memory_mut(|mem| {
            mem.set_focus_lock_filter(
                id,
                egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true },
            )
        });
    }

    // ---- input
    let mut keyed = false;
    if t.paste_job.is_some() {
        if step_paste(t, SLICE_BUDGET) {
            ui.ctx().request_repaint();
        }
        out.edited = true;
        keyed = true;
    }
    if focused && !t.read_only && t.paste_job.is_some() {
        // (the keys wait for the paste; Escape gives it up)
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            t.doc.end_batch(t.paste_job.take().map(|j| j.marker).unwrap_or(0));
            t.after_edit();
        }
    } else if focused && !t.read_only {
        keyed |= handle_events(ui, t, cx, &m, &g, &mut out);
    } else if focused {
        keyed = handle_read_only(ui, t, &mut out);
    }
    // a caret inside a fold opens it
    if keyed || t.view.reveal {
        t.unfold_caret = true;
    }
    if t.unfold_caret && t.folds_current() {
        if let Some(s) = Some(t.doc.primary()) {
            let l = t.doc.line_col(s.head).0;
            t.reveal_line(l);
        }
        t.unfold_caret = false;
    }
    let lines = t.doc.line_count();
    mouse(ui, &resp, t, &m, &g, tab, cx.s.wm_safe_keys, &mut out);
    let zoom = wheel(ui, g.rect, &m, &mut t.view.top, &mut t.view.left_px, &t.hidden, lines);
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
    let (first, frac) = view_first(t.view.top, &t.hidden, lines);
    let rows = visible_rows(first, g.visible_lines, &t.hidden, lines);
    let last = rows.last().map(|l| l + 1).unwrap_or(first);
    let origin_y = g.text.top() - frac * m.lh;
    // highlight spans of the visible lines (cached while nothing changes); a fold in view splits them
    let key =
        (t.hl.generation, t.doc.version, first, last, hidden_hash(&t.hidden), (t.view.left_px / (m.cw * 16.0)) as i64);
    if t.view.span_cache.as_ref().map(|c| c.key) != Some(key) {
        let mut spans = vec![];
        let mut i = 0;
        while i < rows.len() {
            let mut j = i;
            while j + 1 < rows.len() && rows[j + 1] == rows[j] + 1 {
                j += 1;
            }
            let (l0, l1) = (rows[i], rows[j] + 1);
            let mut b0 = t.doc.rope.line_to_byte(l0);
            let mut b1 = if l1 >= lines { t.doc.rope.len_bytes() } else { t.doc.rope.line_to_byte(l1) };
            if l1 == l0 + 1 && t.doc.line_len(l0) > LONG_LINE {
                // one huge line: only the columns on screen are coloured
                let ls = t.doc.rope.line_to_char(l0);
                let ll = t.doc.line_len(l0);
                let c0 = (t.view.left_px / m.cw) as usize;
                let c1 = c0 + (g.text.width() / m.cw) as usize + 2;
                b0 = t.doc.rope.char_to_byte(ls + c0.saturating_sub(64).min(ll));
                b1 = t.doc.rope.char_to_byte(ls + (c1 + 64).min(ll));
            }
            spans.extend(t.hl.spans(&t.doc.rope, b0..b1));
            i = j + 1;
        }
        t.view.span_cache = Some(SpanCache { key, spans });
    }
    let spans = &t.view.span_cache.as_ref().unwrap().spans;
    let text_clip = g.text;
    let painter = ui.painter_at(g.rect);
    let sels = t.doc.sels.clone();
    let head_lines: Vec<usize> = sels.iter().map(|s| t.doc.line_col(s.head).0).collect();
    let bookmarks = t.doc.bookmark_lines();
    let v0 = (t.view.left_px / m.cw).floor() as usize;
    let v1 = v0 + (g.text.width() / m.cw).ceil() as usize + 2;
    let mut max_v = t.view.max_vcols;
    let mut chips: Vec<(Rect, usize)> = vec![];
    let pointer = ui.input(|i| i.pointer.hover_pos());
    for (ri, &l) in rows.iter().enumerate() {
        let y = origin_y + ri as f32 * m.lh;
        let row = Rect::from_min_max(egui::pos2(g.text.left(), y), egui::pos2(g.text.right(), y + m.lh));
        if cx.s.highlight_current_line
            && head_lines.contains(&l)
            && sels.iter().all(|s| s.is_empty() || t.doc.line_col(s.start()).0 == t.doc.line_col(s.end()).0)
        {
            painter.rect_filled(row.intersect(g.text), 0.0, syn.current_line);
        }
        // marks, search matches and selections on this line
        let ls = t.doc.rope.line_to_char(l);
        let ll = t.doc.line_len(l);
        let x_of_col = |col: usize| g.text.left() + vcol_of_line(&t.doc, l, tab, col) as f32 * m.cw - t.view.left_px;
        let band = |r: &Range<usize>, col: Color32, inset: f32, rounding: u8| {
            if r.end > ls && r.start <= ls + ll {
                let (a, b) = (r.start.max(ls) - ls, (r.end.min(ls + ll)) - ls);
                painter.rect_filled(
                    Rect::from_min_max(egui::pos2(x_of_col(a), y + inset), egui::pos2(x_of_col(b), y + m.lh - inset))
                        .intersect(text_clip),
                    CornerRadius::same(rounding),
                    col,
                );
            }
        };
        for r in &t.doc.anchors.marks {
            band(r, syn.mark_bg, 1.0, 2);
        }
        for r in cx.matches {
            let col = if cx.active_match.as_ref() == Some(r) { syn.match_active_bg } else { syn.match_bg };
            band(r, col, 1.0, 2);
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
        let cl = cells_of_line(&t.doc, l, tab, v0, v1);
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
        let line_v = if ll < 4000 { vcol_of_line(&t.doc, l, tab, ll) } else { v1 };
        max_v = max_v.max(line_v);
        // a folded line: how much is behind it
        let fold = t.folds.binary_search_by_key(&l, |f| f.start).ok().map(|i| t.folds[i]);
        let folded = fold.filter(|f| t.hidden.is_hidden(f.start + 1) && t.hidden.owner(f.start + 1) == Some(f.start));
        if let Some(f) = folded {
            let label = t!("count.lines", count = f.hide_to - f.start);
            let w = label.chars().count() as f32 * m.cw * 0.62 + 32.0;
            let x = g.text.left() + (line_v as f32 + 2.0) * m.cw - t.view.left_px;
            let r = Rect::from_min_size(egui::pos2(x, y + 3.0), vec2(w, m.lh - 6.0));
            if r.right() > g.text.left() && r.left() < g.text.right() {
                painter.rect_filled(r.intersect(text_clip), CornerRadius::same(4), syn.fold_chip);
                for k in 0..3 {
                    painter.circle_filled(egui::pos2(r.left() + 9.0 + k as f32 * 4.5, r.center().y), 1.3, p.ink2);
                }
                painter.text(
                    egui::pos2(r.left() + 24.0, r.center().y),
                    Align2::LEFT_CENTER,
                    &label,
                    egui::FontId::proportional((m.row_h * 0.78).max(10.0)),
                    p.ink2,
                );
                chips.push((r, f.start));
            }
        }
        // the gutter: bookmark, number, fold chevron
        if bookmarks.binary_search(&l).is_ok() {
            painter.circle_filled(egui::pos2(g.bm_x, y + m.lh / 2.0), 4.2, syn.bookmark);
        }
        if cx.s.line_numbers {
            let active = head_lines.contains(&l);
            painter.text(
                egui::pos2(g.num_right, y + (m.lh - m.row_h) / 2.0),
                Align2::RIGHT_TOP,
                (l + 1).to_string(),
                m.font.clone(),
                if active { syn.gutter_active } else { syn.gutter },
            );
        }
        if fold.is_some() {
            let hot = pointer.is_some_and(|q| q.y >= y && q.y < y + m.lh && q.x < g.text.left());
            let col = if folded.is_some() {
                p.accent
            } else if hot {
                syn.gutter_active
            } else {
                syn.gutter
            };
            chevron(&painter, egui::pos2(g.fold_x, y + m.lh / 2.0), folded.is_none(), col);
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
        let on = !focused || !cx.s.caret_blink || (now % 1.1) < 0.7 || keyed;
        if focused && cx.s.caret_blink {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        if on {
            for (i, s) in sels.iter().enumerate() {
                let (l, c) = t.doc.line_col(s.head);
                let Some(ri) = rows.iter().position(|r| *r == l) else { continue };
                let x = g.text.left() + vcol_of_line(&t.doc, l, tab, c) as f32 * m.cw - t.view.left_px;
                let y = origin_y + ri as f32 * m.lh;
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
    // an input method (CJK, compose) needs to know where the caret is, and shows what it is composing
    if focused && !t.read_only {
        let (l, c) = t.doc.line_col(t.doc.primary().head);
        if let Some(ri) = rows.iter().position(|r| *r == l) {
            let x = g.text.left() + vcol_of_line(&t.doc, l, tab, c) as f32 * m.cw - t.view.left_px;
            let y = origin_y + ri as f32 * m.lh;
            let cursor_rect = Rect::from_min_size(egui::pos2(x, y), vec2(2.0, m.lh));
            ui.ctx().output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput {
                    purpose: egui::IMEPurpose::Normal,
                    rect: g.text,
                    cursor_rect,
                    should_interrupt_composition: false,
                })
            });
            if !t.view.preedit.is_empty() {
                let galley = ui.painter().layout_no_wrap(t.view.preedit.clone(), m.font.clone(), p.ink);
                let r = Rect::from_min_size(egui::pos2(x, y + m.lh), galley.size() + vec2(8.0, 4.0));
                painter.rect_filled(r, 3.0, p.paper2);
                painter.rect_stroke(r, 3.0, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
                painter.galley(r.min + vec2(4.0, 2.0), galley, p.ink);
            }
        }
    }
    // gutter clicks: bookmarks, folds, and the chips of folded lines
    let clicked_at = ui.input(|i| {
        (i.pointer.button_pressed(PointerButton::Primary)
            && !i.modifiers.alt
            && !i.pointer.button_down(PointerButton::Middle))
        .then(|| i.pointer.interact_pos())
        .flatten()
    });
    if let Some(pos) = clicked_at {
        if g.rect.contains(pos) && resp.hovered() {
            let row = ((pos.y - g.text.top()) / m.lh + frac).floor();
            let line = (row >= 0.0).then(|| rows.get(row as usize).copied()).flatten();
            if let Some(l) = line {
                if pos.x < g.rect.left() + BM_W + 2.0 {
                    t.doc.toggle_bookmark(l);
                    out.clicked = true;
                } else if pos.x >= g.text.left() - FOLD_W - 2.0 && pos.x < g.text.left() {
                    t.toggle_fold(l);
                    out.clicked = true;
                }
            }
            if let Some((_, start)) = chips.iter().find(|(r, _)| r.contains(pos)) {
                t.toggle_fold(*start);
                out.clicked = true;
            }
        }
    }
    // the minimap
    if g.mm.width() > 0.0 {
        let visible = rows.len().min(g.visible_lines) as f64;
        let geom = crate::minimap_view::Geometry { rect: g.mm, top: t.view.top, visible_lines: visible };
        let (version, tabw) = (t.doc.version, tab);
        if let Some(new_top) = t.mini.show(ui, &geom, &t.doc.rope, version, &t.hl, tabw, cx.dark) {
            t.view.top = new_top;
            out.scrolled = true;
        }
    }
    // scrollbars
    let page = (g.text.height() / m.lh) as f64;
    let top_before = t.view.top;
    scrollbars(ui, id, &g, p, &mut t.view.top, max_top, page, &mut t.view.left_px, max_left, content_w);
    if t.view.top != top_before {
        out.scrolled = true;
    }
    ui.painter().rect_filled(
        Rect::from_min_max(egui::pos2(g.rect.right() - BAR, g.rect.bottom() - BAR), g.rect.max),
        0.0,
        p.paper2,
    );
    out
}

fn reveal(t: &mut TextTab, m: &Metrics, g: &Geo, tab: usize) {
    let Some(s) = Some(t.doc.primary()) else { return };
    let (l, c) = t.doc.line_col(s.head);
    let lines = t.doc.line_count();
    let page = ((g.text.height() / m.lh) as usize).max(1);
    let (first, _) = view_first(t.view.top, &t.hidden, lines);
    if l < first || (l == first && t.view.top > first as f64) {
        t.view.top = l as f64;
    } else {
        let rows_below = t.hidden.rows_between(first, l);
        if rows_below + 1 > page {
            t.view.top = t.hidden.line_before_rows(l, page.saturating_sub(1)) as f64;
        }
    }
    let x = vcol_of_line(&t.doc, l, tab, c) as f32 * m.cw;
    let w = g.text.width();
    if x < t.view.left_px + m.cw * 2.0 {
        t.view.left_px = (x - m.cw * 6.0).max(0.0);
    } else if x + m.cw * 3.0 > t.view.left_px + w {
        t.view.left_px = x + m.cw * 6.0 - w;
    }
}

/// The text position at a point; the line and visual column too.
fn pos_at(t: &TextTab, m: &Metrics, g: &Geo, tab: usize, pos: Pos2) -> (usize, (usize, usize)) {
    let lines = t.doc.line_count();
    let (first, frac) = view_first(t.view.top, &t.hidden, lines);
    let rel = ((pos.y - g.text.top()) / m.lh + frac).floor();
    let l = if rel < 0.0 {
        t.hidden.line_before_rows(first, (-rel) as usize)
    } else {
        t.hidden.line_after_rows(first, rel as usize, lines)
    }
    .min(lines - 1);
    let x = (pos.x - g.text.left() + t.view.left_px) / m.cw;
    let col = col_at_line(&t.doc, l, tab, x.max(0.0));
    let vx = x.round().max(0.0) as usize;
    (t.doc.rope.line_to_char(l) + col.min(t.doc.line_len(l)), (l, vx))
}

/// The mouse: caret, selection, column selection; a middle click pastes the PRIMARY selection;
/// a selection made with the mouse is offered as the PRIMARY selection (X11 and Wayland).
fn mouse(
    ui: &mut Ui,
    resp: &egui::Response,
    t: &mut TextTab,
    m: &Metrics,
    g: &Geo,
    tab: usize,
    wm_safe: bool,
    out: &mut Out,
) {
    let (mid_pressed, mid_released, primary_released, dbl, tri, pos, pasted) = ui.input(|i| {
        (
            i.pointer.button_pressed(PointerButton::Middle),
            i.pointer.button_released(PointerButton::Middle),
            i.pointer.button_released(PointerButton::Primary),
            i.pointer.button_double_clicked(PointerButton::Primary),
            i.pointer.button_triple_clicked(PointerButton::Primary),
            i.pointer.interact_pos(),
            i.events.iter().find_map(|e| match e {
                Event::MiddleClickPaste { text, .. } => Some(text.clone()),
                _ => None,
            }),
        )
    });
    if mid_pressed && resp.hovered() {
        if let Some(p) = pos {
            t.view.middle = Some((p, None));
        }
    }
    // (the window sends the PRIMARY selection with the press, in the same frame)
    if let (Some(m), Some(text)) = (t.view.middle.as_mut(), pasted) {
        m.1 = Some(text);
    }
    mouse_inner(ui, resp, t, m, g, tab, wm_safe, out);
    if mid_released {
        // a click (not a column drag): the PRIMARY selection goes in where it was made
        if let (Some((p0, Some(text))), Some(p1)) = (t.view.middle.take(), pos) {
            if p0.distance(p1) < 5.0 && g.text.contains(p0) && !t.read_only {
                let (at, _) = pos_at(t, m, g, tab, p0);
                t.doc.sels = vec![Sel::caret(at)];
                t.doc.goal_col = None;
                let before = t.doc.version;
                paste(t, text, out);
                if t.doc.version != before {
                    out.edited = true;
                    t.after_edit();
                    t.view.reveal = true;
                }
            }
        }
    }
    if primary_released || dbl || tri {
        offer_primary(ui, t);
    }
}

const MAX_PRIMARY_CHARS: usize = 1 << 20;

/// What the mouse selected is the PRIMARY selection now (where the system has one).
fn offer_primary(ui: &Ui, t: &mut TextTab) {
    if t.doc.sels.iter().all(|s| s.is_empty()) || t.view.primary_sent.as_ref() == Some(&t.doc.sels) {
        return;
    }
    let n: usize = t.doc.sels.iter().map(|s| s.end() - s.start()).sum();
    if n > MAX_PRIMARY_CHARS {
        return;
    }
    t.view.primary_sent = Some(t.doc.sels.clone());
    let text = if block_is_live(t) { t.doc.selected_text_per_selection() } else { t.doc.selected_text() };
    ui.ctx().output_mut(|o| o.commands.push(egui::OutputCommand::TextSelectionSettled(text)));
}

fn mouse_inner(
    ui: &mut Ui,
    resp: &egui::Response,
    t: &mut TextTab,
    m: &Metrics,
    g: &Geo,
    tab: usize,
    wm_safe: bool,
    out: &mut Out,
) {
    let (pressed, down, pos, shift, ctrl, alt, dbl, tri) = ui.input(|i| {
        (
            i.pointer.button_pressed(PointerButton::Primary) || i.pointer.button_pressed(PointerButton::Middle),
            i.pointer.button_down(PointerButton::Primary) || i.pointer.button_down(PointerButton::Middle),
            i.pointer.interact_pos(),
            i.modifiers.shift,
            i.modifiers.command,
            // a column selection: the middle button, Alt+Shift, or (unless a window manager
            // owns it) Alt
            i.pointer.button_down(PointerButton::Middle) || (i.modifiers.alt && (i.modifiers.shift || !wm_safe)),
            i.pointer.button_double_clicked(PointerButton::Primary),
            i.pointer.button_triple_clicked(PointerButton::Primary),
        )
    });
    let Some(pos) = pos else { return };
    // a double or triple click is known when the button is let go (egui counts it on the release)
    if (dbl || tri) && !pressed {
        if g.text.contains(pos) {
            let (at, _) = pos_at(t, m, g, tab, pos);
            let doc = &mut t.doc;
            if tri {
                let (l, _) = doc.line_col(at);
                let a = doc.rope.line_to_char(l);
                let b = if l + 1 < doc.line_count() { doc.rope.line_to_char(l + 1) } else { doc.len_chars() };
                doc.sels = vec![Sel { anchor: a, head: b }];
            } else {
                let w = doc.word_at(at);
                doc.sels = vec![Sel { anchor: w.start, head: w.end }];
            }
            doc.goal_col = None;
            t.view.block = None;
            t.view.dragging = false;
            t.view.block_drag = false;
            return;
        }
    }
    // the bookmark and fold columns do not move the caret
    let in_text = g.text.contains(pos)
        || (pos.x < g.text.left() - FOLD_W - 2.0
            && pos.x >= g.rect.left() + BM_W + 2.0
            && g.rect.contains(pos)
            && pos.y < g.text.bottom());
    if pressed && in_text && resp.hovered() {
        out.clicked = true;
        resp.request_focus();
        let (at, corner) = pos_at(t, m, g, tab, Pos2::new(pos.x.max(g.text.left()), pos.y));
        if alt && !tri && !dbl {
            // a column selection: from here to wherever the pointer goes
            t.view.block = Some((corner, corner));
            t.view.block_drag = true;
            let cs = column_sels(&t.doc, corner, corner, tab);
            t.doc.set_sels(cs);
            t.view.block_sels = t.doc.sels.clone();
            t.doc.goal_col = None;
            t.view.dragging = true;
            return;
        }
        t.view.block_drag = false;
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
            let a = Some(doc.primary()).map(|s| s.anchor).unwrap_or(at);
            doc.sels = vec![Sel { anchor: a, head: at }];
        } else if ctrl {
            doc.add_selection(at..at);
        } else {
            doc.sels = vec![Sel::caret(at)];
        }
        doc.goal_col = None;
        t.view.dragging = true;
    } else if down && t.view.dragging {
        let (at, corner) =
            pos_at(t, m, g, tab, Pos2::new(pos.x.max(g.text.left()), pos.y.clamp(g.text.top(), g.text.bottom())));
        // keep dragging past the edge: scroll
        if pos.y < g.text.top() {
            t.view.top = (t.view.top - (((g.text.top() - pos.y) / m.lh).min(3.0) as f64 * 0.3 + 0.05)).max(0.0);
            ui.ctx().request_repaint();
        } else if pos.y > g.text.bottom() {
            t.view.top += ((pos.y - g.text.bottom()) / m.lh).min(3.0) as f64 * 0.3 + 0.05;
            ui.ctx().request_repaint();
        }
        if t.view.block_drag {
            if let Some((a, _)) = t.view.block {
                let vx = ((pos.x - g.text.left() + t.view.left_px) / m.cw).round().max(0.0) as usize;
                let head = (corner.0, vx);
                t.view.block = Some((a, head));
                let cs = column_sels(&t.doc, a, head, tab);
                t.doc.set_sels(cs);
                t.view.block_sels = t.doc.sels.clone();
            }
            return;
        }
        if let Some(s) = Some(t.doc.primary_mut()) {
            s.head = at;
        }
        t.doc.normalize();
    } else if !down {
        t.view.dragging = false;
        t.view.block_drag = false;
    }
}

fn handle_read_only(ui: &mut Ui, t: &mut TextTab, out: &mut Out) -> bool {
    let mut keyed = false;
    let events = ui.input(|i| i.events.clone());
    for ev in events {
        match ev {
            Event::Copy | Event::Cut => copy(ui, t, out, false),
            Event::Key { key, pressed: true, modifiers, .. } => {
                if clipboard_key(ui, key, modifiers) {
                    continue;
                }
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

/// On Windows AltGr is reported as Ctrl+Alt: a letter or digit key with both down types a character
/// (the text event comes with it) and is not a shortcut (Ctrl+A must not select all for AltGr+A).
fn altgr_char_key(key: Key, m: Modifiers, windows: bool) -> bool {
    windows
        && m.ctrl
        && m.alt
        && !m.shift
        && (key.name().chars().count() == 1
            || matches!(
                key,
                Key::Slash
                    | Key::Backslash
                    | Key::Comma
                    | Key::Period
                    | Key::Semicolon
                    | Key::Colon
                    | Key::Quote
                    | Key::Backtick
                    | Key::OpenBracket
                    | Key::CloseBracket
                    | Key::Minus
                    | Key::Plus
                    | Key::Equals
                    | Key::Pipe
                    | Key::Questionmark
                    | Key::Exclamationmark
                    | Key::OpenCurlyBracket
                    | Key::CloseCurlyBracket
            ))
}

/// The old clipboard keys. egui-winit turns them into copy, cut and paste events on Windows only:
/// elsewhere the window is asked for the same (it answers with the events).
fn clipboard_key(ui: &Ui, key: Key, m: Modifiers) -> bool {
    if cfg!(target_os = "windows") {
        return false;
    }
    let cmd = if key == Key::Insert && m.shift && !m.ctrl && !m.alt {
        egui::ViewportCommand::RequestPaste
    } else if key == Key::Insert && m.ctrl && !m.shift && !m.alt {
        egui::ViewportCommand::RequestCopy
    } else if key == Key::Delete && m.shift && !m.ctrl && !m.alt {
        egui::ViewportCommand::RequestCut
    } else {
        return false;
    };
    ui.ctx().send_viewport_cmd(cmd);
    true
}

fn motion(key: Key, m: Modifiers) -> Option<Motion> {
    if m.alt && m.shift {
        return None; // a column selection
    }
    if m.command && m.alt {
        return None; // carets above and below
    }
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
const SLICE_BUDGET: std::time::Duration = std::time::Duration::from_millis(8);

fn copy(ui: &Ui, t: &mut TextTab, out: &mut Out, cut: bool) {
    let whole_line = t.doc.sels.iter().all(|s| s.is_empty());
    let block = block_is_live(t);
    let saved = t.doc.sels.clone();
    if whole_line {
        t.doc.expand_empty_to_lines();
    }
    let n: usize = t.doc.sels.iter().map(|s| s.end() - s.start()).sum();
    if n > MAX_CLIP_CHARS {
        out.message = Some(t!("editor.clip_too_large"));
        t.doc.sels = saved;
        return;
    }
    let text = if whole_line {
        // each line with its newline (the last one too, so that it pastes as a line)
        let mut s = String::new();
        for sel in &t.doc.sels {
            s.push_str(&t.doc.slice_string(sel.range()));
            if !s.ends_with('\n') {
                s.push('\n');
            }
        }
        s
    } else if block {
        // (a short line in a column selection is an empty line, so that a paste lines up again)
        t.doc.selected_text_per_selection()
    } else {
        t.doc.selected_text()
    };
    t.view.line_clip = whole_line.then(|| text.clone());
    ui.ctx().copy_text(text);
    if cut && !t.read_only {
        t.doc.backspace();
        out.commands.push(Command::Backspace);
        out.edited = true;
    } else if whole_line {
        t.doc.sels = saved;
    }
}

/// From this size a paste is taken in slices (bytes).
const SLICED_PASTE: usize = 1 << 20;
const PASTE_PIECE: usize = 1 << 16;

/// Put the next slice of a big paste in; true while there is more.
pub fn step_paste(t: &mut TextTab, budget: std::time::Duration) -> bool {
    let start = std::time::Instant::now();
    let Some(job) = t.paste_job.as_mut() else { return false };
    let v0 = t.doc.version;
    while job.pos < job.raw.len() {
        let mut end = (job.pos + PASTE_PIECE).min(job.raw.len());
        while !job.raw.is_char_boundary(end) {
            end += 1;
        }
        let piece = job.cleaner.clean(&job.raw[job.pos..end]);
        let piece = axross_notepad_core::clip::with_eol(&piece, job.crlf);
        if !piece.is_empty() {
            t.doc.insert_text(&piece);
        }
        job.pos = end;
        if start.elapsed() >= budget {
            break;
        }
    }
    let done = job.pos >= job.raw.len();
    if done {
        t.doc.end_batch(job.marker);
        t.paste_job = None;
    }
    if t.doc.version != v0 {
        t.after_edit();
    }
    !done
}

/// The selections are those of a column selection that is still on.
fn block_is_live(t: &TextTab) -> bool {
    t.view.block.is_some() && t.doc.sels == t.view.block_sels && !t.view.block_sels.is_empty()
}

/// Text from the clipboard (or the PRIMARY selection) into the document: line endings and control
/// characters cleaned, the document's own line ending, one line per caret for as many carets.
/// A line copied without a selection comes back as a line: above the line the caret is on.
fn paste(t: &mut TextTab, raw: String, out: &mut Out) {
    if raw.len() > SLICED_PASTE && t.doc.sels.len() == 1 && t.paste_job.is_none() {
        // a big text goes in a slice a frame, as one undo step
        let crlf = t.raw_eol && doc_is_crlf(&t.doc);
        t.paste_job = Some(PasteJob { raw, pos: 0, marker: t.doc.begin_batch(), cleaner: Default::default(), crlf });
        return;
    }
    let clean = axross_notepad_core::clip::clean_paste(&raw);
    if clean.is_empty() {
        return;
    }
    let as_line = t.view.line_clip.as_deref() == Some(&*clean)
        && t.doc.sels.len() == 1
        && t.doc.sels[0].is_empty()
        && clean.matches('\n').count() == 1;
    let crlf = t.raw_eol && doc_is_crlf(&t.doc);
    let text = axross_notepad_core::clip::with_eol(&clean, crlf);
    let text_chars = text.chars().count();
    if as_line {
        let l = t.doc.line_col(t.doc.sels[0].head).0;
        let at = t.doc.pos(l, 0);
        let keep = t.doc.sels[0].head;
        t.doc.apply(vec![(at..at, text.into_owned())], axross_notepad_core::doc::Kind::Other, None);
        // (the caret stays where it was in its line, which moved down)
        let moved = keep + text_chars;
        t.doc.set_sels(vec![Sel::caret(moved)]);
        out.commands.push(Command::Insert(clean.into_owned()));
        return;
    }
    let c = Command::Insert(text.into_owned());
    if let Command::Insert(s) = &c {
        t.doc.insert_text(s);
    }
    out.commands.push(c);
}

/// A document that keeps its CR characters: does its first line end in CR LF?
fn doc_is_crlf(d: &axross_notepad_core::doc::Document) -> bool {
    let mut prev = ' ';
    for c in d.rope.chars().take(1 << 20) {
        if c == '\n' {
            return prev == '\r';
        }
        prev = c;
    }
    false
}

/// Move the corner of a column selection with the keys and make its selections.
fn block_key(t: &mut TextTab, key: Key, tab: usize) {
    let doc = &t.doc;
    let live = t.view.block.is_some() && doc.sels == t.view.block_sels && !t.view.block_sels.is_empty();
    let (a, mut head) = if live {
        t.view.block.unwrap()
    } else {
        let h = Some(doc.primary()).map(|s| s.head).unwrap_or(0);
        let (l, c) = doc.line_col(h);
        let corner = (l, vcol_of_line(doc, l, tab, c));
        (corner, corner)
    };
    match key {
        Key::ArrowLeft => head.1 = head.1.saturating_sub(1),
        Key::ArrowRight => head.1 += 1,
        Key::ArrowUp => head.0 = head.0.saturating_sub(1),
        Key::ArrowDown => head.0 = (head.0 + 1).min(doc.line_count() - 1),
        Key::Home => head.1 = 0,
        Key::End => {
            let (lo, hi) = (a.0.min(head.0), a.0.max(head.0));
            head.1 = (lo..=hi).map(|l| vcol_of_line(doc, l, tab, doc.line_len(l))).max().unwrap_or(0);
        }
        _ => {}
    }
    t.view.block = Some((a, head));
    let cs = column_sels(&t.doc, a, head, tab);
    t.doc.set_sels(cs);
    t.view.block_sels = t.doc.sels.clone();
    t.doc.goal_col = None;
}

fn handle_events(ui: &mut Ui, t: &mut TextTab, cx: &Ctx, m: &Metrics, g: &Geo, out: &mut Out) -> bool {
    // (a big paste is moved out, not copied with the other events)
    let big: Vec<String> = ui.input_mut(|i| {
        let mut v = vec![];
        i.events.retain_mut(|e| match e {
            Event::Paste(s) if s.len() > SLICED_PASTE => {
                v.push(std::mem::take(s));
                false
            }
            _ => true,
        });
        v
    });
    for s in big {
        paste(t, s, out);
    }
    let events = ui.input(|i| i.events.clone());
    let mut keyed = false;
    let page = (g.text.height() / m.lh) as usize;
    let tab = cx.s.tab_width.max(1) as usize;
    let v_before = t.doc.version;
    for ev in events {
        // one command: run it and let the recorder know
        macro_rules! run {
            ($c:expr) => {{
                let c: Command = $c;
                axross_notepad_core::macros::exec(&mut t.doc, &c, page);
                out.commands.push(c);
            }};
        }
        match ev {
            Event::Ime(egui::ImeEvent::Preedit { text, .. }) => t.view.preedit = text,
            Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars, after_chars }) => {
                let h = t.doc.primary().head;
                let n = t.doc.len_chars();
                t.doc.apply(
                    vec![
                        (h.saturating_sub(before_chars)..h, String::new()),
                        (h..(h + after_chars).min(n), String::new()),
                    ],
                    axross_notepad_core::doc::Kind::Other,
                    None,
                );
                keyed = true;
            }
            Event::Text(s) | Event::Ime(egui::ImeEvent::Commit(s)) => {
                t.view.preedit.clear();
                let s: String = s.chars().filter(|c| !c.is_control() || *c == '\t').collect();
                if !s.is_empty() {
                    run!(Command::Insert(s));
                    keyed = true;
                }
            }
            Event::Paste(s) => {
                paste(t, s, out);
                keyed = true;
            }
            Event::Copy => copy(ui, t, out, false),
            Event::Cut => {
                copy(ui, t, out, true);
                keyed = true;
            }
            Event::Key { key, pressed: true, modifiers: md, .. } => {
                if altgr_char_key(key, md, cfg!(windows)) {
                    continue;
                }
                if clipboard_key(ui, key, md) {
                    keyed = true;
                    continue;
                }
                if md.alt && md.shift && !md.command {
                    if matches!(
                        key,
                        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End
                    ) {
                        block_key(t, key, tab);
                        keyed = true;
                        continue;
                    }
                }
                if md.command
                    && md.alt
                    && (md.shift || !cx.s.wm_safe_keys)
                    && matches!(key, Key::ArrowUp | Key::ArrowDown)
                {
                    t.doc.add_caret_vertical(if key == Key::ArrowUp { -1 } else { 1 });
                    keyed = true;
                    continue;
                }
                if let Some(mo) = motion(key, md) {
                    run!(Command::Move { motion: mo, extend: md.shift });
                    keyed = true;
                    // a caret never rests inside a fold: go on to the line after it (or back to its start)
                    let l = Some(t.doc.primary()).map(|s| t.doc.line_col(s.head).0).unwrap_or(0);
                    if t.hidden.is_hidden(l) {
                        let down = matches!(mo, Motion::Down | Motion::PageDown | Motion::Right | Motion::DocEnd);
                        let target = if down {
                            t.hidden.visible_from(l).min(t.doc.line_count() - 1)
                        } else {
                            t.hidden.visible_back(l)
                        };
                        let col = t.doc.goal_col.unwrap_or(0);
                        let at = t.doc.pos(target, col);
                        if let Some(s) = Some(t.doc.primary_mut()) {
                            s.head = at;
                            if !md.shift {
                                s.anchor = at;
                            }
                        }
                    }
                    continue;
                }
                keyed = true;
                match key {
                    Key::Backspace if md.command => run!(Command::DeleteWordBack),
                    Key::Backspace => run!(Command::Backspace),
                    Key::Delete if md.command => run!(Command::DeleteWordForward),
                    Key::Delete => run!(Command::DeleteForward),
                    Key::Enter => run!(Command::Newline),
                    Key::Tab => run!(if md.shift { Command::Outdent } else { Command::Tab }),
                    Key::A if md.command => run!(Command::SelectAll),
                    // (a big composite step is taken back a slice a frame: see `TextTab::keep_slicing`)
                    Key::Z if md.command && md.shift => {
                        t.doc.redo_sliced(SLICE_BUDGET);
                        out.commands.push(Command::Redo);
                    }
                    Key::Z if md.command => {
                        t.doc.undo_sliced(SLICE_BUDGET);
                        out.commands.push(Command::Undo);
                    }
                    Key::Y if md.command => {
                        t.doc.redo_sliced(SLICE_BUDGET);
                        out.commands.push(Command::Redo);
                    }
                    Key::D if md.command && md.shift => run!(Command::DuplicateLine),
                    Key::K if md.command && md.shift => run!(Command::DeleteLine),
                    Key::ArrowUp if (md.alt && !md.command) || (md.command && md.shift && !md.alt) => {
                        run!(Command::MoveLines(-1))
                    }
                    Key::ArrowDown if (md.alt && !md.command) || (md.command && md.shift && !md.alt) => {
                        run!(Command::MoveLines(1))
                    }
                    Key::Slash if md.command => {
                        if let Some(c) = t.hl.lang().and_then(|l| l.line_comment()) {
                            run!(Command::ToggleComment(c.to_string()));
                        }
                    }
                    Key::Escape => {
                        let d = &mut t.doc;
                        if d.sels.len() > 1 {
                            let l = d.primary();
                            d.set_sels(vec![l]);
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
    out.id = Some(resp.id);
    let lines = t.file.line_count();
    let g = geo(rect, &m, lines, true, false, 0.0);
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
    out.font_delta += wheel(ui, g.rect, &m, &mut t.top, &mut t.left_px, &Hidden::default(), usize::MAX);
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
            egui::pos2(g.num_right, y + (m.lh - m.row_h) / 2.0),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn altgr_is_not_a_shortcut_on_windows() {
        let altgr = Modifiers { ctrl: true, alt: true, command: true, ..Default::default() };
        assert!(altgr_char_key(Key::A, altgr, true));
        assert!(altgr_char_key(Key::Num7, altgr, true));
        assert!(altgr_char_key(Key::Slash, altgr, true));
        assert!(altgr_char_key(Key::Slash, altgr, true));
        assert!(!altgr_char_key(Key::A, altgr, false));
        assert!(!altgr_char_key(Key::ArrowUp, altgr, true));
        assert!(!altgr_char_key(Key::A, Modifiers::COMMAND, true));
    }

    #[test]
    fn control_characters_have_names() {
        assert_eq!(control_name('\r'), "CR");
        assert_eq!(control_name('\0'), "NUL");
        assert_eq!(control_name('\u{7f}'), "DEL");
    }
}
