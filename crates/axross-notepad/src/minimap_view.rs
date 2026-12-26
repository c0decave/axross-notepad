//! The minimap: a narrow picture of the whole text at the right of the editor. Each chunk of
//! lines is a texture made on a worker from the same syntax classes as the editor (see
//! `axross_notepad_core::minimap`) and cached by chunk; only the chunks in view are kept and
//! drawn, so a million lines cost no more than a hundred. The shaded box is the part you are
//! looking at; a click or a drag in the minimap scrolls there.

use std::collections::HashMap;

use axross_notepad_core::highlight::{self, Highlighter};
use axross_notepad_core::lang::Class;
use axross_notepad_core::minimap::{self, CHUNK_LINES, LINE_PX, Strip, WIDTH};
use axross_notepad_core::ropey::Rope;
use egui::{Color32, CornerRadius, Rect, Sense, Stroke, TextureHandle, TextureOptions, Ui, pos2, vec2};

use crate::bg::Bg;
use crate::theme;

pub const PANEL_W: f32 = WIDTH as f32 + 8.0;

struct Chunk {
    tex: TextureHandle,
    /// Text version and highlighter generation it was drawn from.
    key: (u64, u64),
}

type Built = Vec<(usize, Strip, (u64, u64))>;

#[derive(Default)]
pub struct MiniMap {
    chunks: HashMap<usize, Chunk>,
    job: Option<Bg<Built>>,
    /// Chunks drawn so far (tests look at this).
    pub built: usize,
    pub dragging: bool,
}

fn class_colors(dark: bool) -> [[u8; 3]; 19] {
    let syn = theme::syntax(dark);
    let ink = if dark { theme::DARK.ink } else { theme::LIGHT.ink };
    let mut out = [[0u8; 3]; 19];
    for (i, o) in out.iter_mut().enumerate() {
        // (the Class enum is repr(u8), in declaration order)
        let class = [
            Class::Plain,
            Class::Keyword,
            Class::Function,
            Class::Type,
            Class::String,
            Class::Number,
            Class::Comment,
            Class::Constant,
            Class::Operator,
            Class::Property,
            Class::Variable,
            Class::Punctuation,
            Class::Tag,
            Class::Attribute,
            Class::Escape,
            Class::Title,
            Class::Emphasis,
            Class::Strong,
            Class::Link,
        ][i];
        let c = syn.color(class, ink);
        *o = [c.r(), c.g(), c.b()];
    }
    out
}

/// What the minimap shows of the editor's view: the line at the top and how many lines fit.
pub struct Geometry {
    pub rect: Rect,
    pub top: f64,
    pub visible_lines: f64,
}

impl MiniMap {
    pub fn clear(&mut self) {
        self.chunks.clear();
        self.job = None;
    }

    /// Draw it in `g.rect`; the new top line when the pointer scrolled it.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        g: &Geometry,
        rope: &Rope,
        version: u64,
        hl: &Highlighter,
        tab: usize,
        dark: bool,
    ) -> Option<f64> {
        let p = if dark { &theme::DARK } else { &theme::LIGHT };
        let rect = g.rect;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, p.paper2.gamma_multiply(0.55));
        painter.line_segment([rect.left_top(), rect.left_bottom()], Stroke::new(1.0, p.rule));
        let lines = {
            let n = rope.len_lines();
            if n > 1 && rope.line(n - 1).len_chars() == 0 { n - 1 } else { n }
        };
        let step = minimap::step_for(lines);
        let rows = lines.div_ceil(step);
        let total_px = (rows * LINE_PX) as f32;
        let panel_h = rect.height();
        let max_top = (lines as f64 - g.visible_lines).max(1.0);
        let frac = (g.top / max_top).clamp(0.0, 1.0) as f32;
        let win_top = ((total_px - panel_h).max(0.0)) * frac;
        let key = (version, hl.generation);

        // collect what came back from the worker
        if let Some(j) = self.job.as_mut() {
            if let Some(done) = j.poll() {
                self.job = None;
                for (idx, strip, k) in done {
                    let img = egui::ColorImage::from_rgba_unmultiplied([strip.w, strip.h], &strip.rgba);
                    let tex = ui.ctx().load_texture(format!("mm{idx}"), img, TextureOptions::NEAREST);
                    self.chunks.insert(idx, Chunk { tex, key: k });
                    self.built += 1;
                }
            }
        }
        // the chunks in view (and one more each way), missing or older than the text
        let chunk_px = (CHUNK_LINES * LINE_PX) as f32;
        let first_c = ((win_top / chunk_px).floor() as isize - 1).max(0) as usize;
        let last_c = (((win_top + panel_h) / chunk_px).floor() as usize + 1)
            .min(minimap::chunk_count(lines, step).saturating_sub(1));
        let want: Vec<usize> = (first_c..=last_c.max(first_c))
            .filter(|i| self.chunks.get(i).is_none_or(|c| c.key != key))
            .take(6)
            .collect();
        // forget the far ones
        self.chunks.retain(|i, _| *i + 6 >= first_c && *i <= last_c + 6);
        if !want.is_empty() && self.job.is_none() && lines > 0 {
            let rope = rope.clone();
            let tree = hl.tree().cloned();
            let lang = hl.lang();
            let colors = class_colors(dark);
            self.job = Some(Bg::spawn(ui.ctx(), "minimap", move |cancel| {
                let mut out: Built = vec![];
                for idx in want {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        break;
                    }
                    let first = idx * CHUNK_LINES * step;
                    let last = (first + CHUNK_LINES * step).min(rope.len_lines());
                    let b0 = rope.line_to_byte(first.min(rope.len_lines()));
                    let b1 = if last >= rope.len_lines() { rope.len_bytes() } else { rope.line_to_byte(last) };
                    let spans = match (lang, &tree) {
                        (Some(l), Some(t)) => highlight::spans(l, t, &rope, b0..b1),
                        _ => vec![],
                    };
                    let color = |c: Class| colors[c as usize];
                    out.push((idx, minimap::render(&rope, &spans, idx, step, tab, &color), key));
                }
                out
            }));
        }
        // draw the chunks
        for (idx, c) in &self.chunks {
            let y = rect.top() + *idx as f32 * chunk_px - win_top;
            let r = Rect::from_min_size(pos2(rect.left() + 4.0, y), vec2(WIDTH as f32, c.tex.size()[1] as f32));
            if r.bottom() < rect.top() || r.top() > rect.bottom() {
                continue;
            }
            painter.image(c.tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        // the part of the text in the window
        let vy0 = rect.top() + (g.top as f32 / step as f32) * LINE_PX as f32 - win_top;
        let vh = (g.visible_lines as f32 / step as f32 * LINE_PX as f32).max(8.0);
        let view = Rect::from_min_size(pos2(rect.left() + 1.0, vy0), vec2(rect.width() - 1.0, vh)).intersect(rect);
        painter.rect_filled(view, CornerRadius::ZERO, p.accent.gamma_multiply(0.14));
        painter.rect_stroke(
            view,
            CornerRadius::ZERO,
            Stroke::new(1.0, p.accent.gamma_multiply(0.55)),
            egui::StrokeKind::Inside,
        );
        // click and drag
        let r = ui.interact(rect, ui.scope_id().with("minimap"), Sense::click_and_drag());
        self.dragging = r.dragged();
        if (r.clicked() || r.dragged() || r.is_pointer_button_down_on())
            && let Some(pos) = r.interact_pointer_pos()
        {
            let row = ((pos.y - rect.top() + win_top) / LINE_PX as f32).max(0.0);
            let line = row as f64 * step as f64;
            return Some((line - g.visible_lines / 2.0).clamp(0.0, (lines as f64 - 1.0).max(0.0)));
        }
        None
    }
}
