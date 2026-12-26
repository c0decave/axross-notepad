//! The minimap's pictures: a strip per chunk of lines, drawn from the same syntax classes as the
//! editor (coloured blocks, not glyphs). A strip is a plain RGBA buffer built from a rope and
//! the spans of a tree, so it can be made on any thread and cached by (chunk, version).

use ropey::Rope;

use crate::highlight::{Span, classes_for_line};
use crate::lang::Class;

/// Width of a strip in pixels (one pixel per character cell).
pub const WIDTH: usize = 100;
/// Document lines in a chunk (before sampling).
pub const CHUNK_LINES: usize = 128;
/// Pixels per sampled line.
pub const LINE_PX: usize = 2;
/// Above this many lines only every n-th line is drawn.
pub const SAMPLE_ABOVE: usize = 200_000;

/// The sampling step for a document: 1 up to `SAMPLE_ABOVE` lines, then about one per 100k lines.
pub fn step_for(lines: usize) -> usize {
    if lines <= SAMPLE_ABOVE { 1 } else { lines.div_ceil(SAMPLE_ABOVE / 2).max(2) }
}

/// Chunks needed for `lines`.
pub fn chunk_count(lines: usize, step: usize) -> usize {
    lines.div_ceil(CHUNK_LINES * step)
}

#[derive(Clone)]
pub struct Strip {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

/// The strip of chunk `idx`. `color` maps a class to an RGB colour; whitespace stays clear.
/// `spans` must cover the chunk's bytes (they are looked up by byte position).
pub fn render(
    rope: &Rope,
    spans: &[Span],
    idx: usize,
    step: usize,
    tab: usize,
    color: &dyn Fn(Class) -> [u8; 3],
) -> Strip {
    let total = {
        let n = rope.len_lines();
        if n > 1 && rope.line(n - 1).len_chars() == 0 { n - 1 } else { n }
    };
    let first = idx * CHUNK_LINES * step;
    let n = CHUNK_LINES.min(total.saturating_sub(first).div_ceil(step.max(1)));
    let h = n * LINE_PX;
    let mut rgba = vec![0u8; WIDTH * h * 4];
    for i in 0..n {
        let line = first + i * step;
        if line >= total {
            break;
        }
        let ls = rope.line_to_char(line);
        let len = {
            let l = rope.line(line);
            let c = l.len_chars();
            if c > 0 && l.char(c - 1) == '\n' { c - 1 } else { c }
        };
        let take = len.min(WIDTH * 2);
        let classes = classes_for_line(rope, spans, line, 0..take);
        let mut v = 0usize;
        for (k, ch) in rope.slice(ls..ls + take).chars().enumerate() {
            let w = if ch == '\t' { tab - v % tab } else { 1 };
            if v >= WIDTH {
                break;
            }
            if !ch.is_whitespace() {
                let [r, g, b] = color(classes[k]);
                let a = if classes[k] == Class::Comment { 150 } else { 220 };
                for dy in 0..LINE_PX.min(2) {
                    // the upper pixel row carries the colour, the lower one is softer: lines stay apart
                    let alpha = if dy == 0 { a } else { a / 3 };
                    let o = ((i * LINE_PX + dy) * WIDTH + v) * 4;
                    rgba[o..o + 4].copy_from_slice(&[r, g, b, alpha]);
                }
            }
            v += w;
        }
    }
    Strip { w: WIDTH, h, rgba }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::{parse_now, spans};
    use crate::lang::Lang;

    #[test]
    fn strips_are_coloured_by_class_and_sized_by_lines() {
        let src: String = (0..300).map(|i| format!("fn f{i}() {{ let x = {i}; }}\n")).collect();
        let rope = Rope::from_str(&src);
        let tree = parse_now(Lang::Rust, &rope).unwrap();
        let sp = spans(Lang::Rust, &tree, &rope, 0..rope.len_bytes());
        let col = |c: Class| if c == Class::Keyword { [255, 0, 0] } else { [0, 0, 255] };
        let s = render(&rope, &sp, 0, 1, 4, &col);
        assert_eq!((s.w, s.h), (WIDTH, CHUNK_LINES * LINE_PX));
        // "fn" is a keyword: the first two pixels of the first row are red
        assert_eq!(&s.rgba[0..3], &[255, 0, 0]);
        assert_eq!(&s.rgba[4..7], &[255, 0, 0]);
        // the space after it is clear
        assert_eq!(s.rgba[8 + 3], 0);
        let last = render(&rope, &sp, 2, 1, 4, &col);
        assert_eq!(last.h, (300 - 256) * LINE_PX);
        assert_eq!(step_for(1000), 1);
        assert!(step_for(2_000_000) >= 10);
        assert_eq!(chunk_count(300, 1), 3);
    }
}
