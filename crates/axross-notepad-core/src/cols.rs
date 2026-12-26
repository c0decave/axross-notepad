//! Visual columns (the cell grid of the editor: a tab goes to the next stop, East-Asian wide
//! characters take two cells, combining marks none) and what is built on them: column
//! (block) selections, which are one selection per line over the same visual columns.

use crate::doc::{Document, Sel};

pub fn cell_w(c: char) -> usize {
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

/// The char column at visual position `x` (in cells, fractional): the nearest edge.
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

/// Char column whose visual column is at most `v` (a line shorter than `v` ends at its length).
pub fn col_at_vcol(line: impl Iterator<Item = char>, tab: usize, v: usize) -> usize {
    let mut cur = 0usize;
    let mut n = 0;
    for ch in line {
        let w = if ch == '\t' { tab - cur % tab } else { cell_w(ch) };
        if cur + w > v {
            // a tab or wide char straddling the column: the nearer edge
            return if v - cur > w / 2 && w > 1 { n + 1 } else { n };
        }
        cur += w;
        n += 1;
    }
    n
}

/// A line longer than this is laid out one cell per character (no tab stops, no wide
/// characters): the visual column of a position on a 100 MB line would otherwise cost a walk
/// over the whole line every frame.
pub const LONG_LINE: usize = 20_000;

/// [`vcol_of`] for line `l` of the document (O(1) on a long line).
pub fn vcol_of_line(doc: &Document, l: usize, tab: usize, col: usize) -> usize {
    if doc.line_len(l) > LONG_LINE { col } else { vcol_of(line_chars(doc, l), tab, col) }
}

/// [`col_at`] for line `l` (O(1) on a long line).
pub fn col_at_line(doc: &Document, l: usize, tab: usize, x: f32) -> usize {
    let n = doc.line_len(l);
    if n > LONG_LINE { ((x + 0.5).max(0.0) as usize).min(n) } else { col_at(line_chars(doc, l), tab, x) }
}

pub fn line_chars(doc: &Document, l: usize) -> impl Iterator<Item = char> + '_ {
    let n = doc.line_len(l);
    doc.rope.line(l).chars().take(n)
}

/// A block between two corners `(line, visual column)`: one selection per line, from the
/// left to the right column; the head of each is at the corner column that was dragged to.
/// Lines shorter than the block give a caret at their end (it still takes typing).
pub fn column_sels(doc: &Document, a: (usize, usize), b: (usize, usize), tab: usize) -> Vec<Sel> {
    let (l0, l1) = (a.0.min(b.0), a.0.max(b.0));
    let l1 = l1.min(doc.line_count().saturating_sub(1));
    let (v0, v1) = (a.1.min(b.1), a.1.max(b.1));
    let mut out = Vec::with_capacity(l1 + 1 - l0.min(l1));
    for l in l0..=l1 {
        let ls = doc.rope.line_to_char(l);
        let c0 = col_at_vcol(line_chars(doc, l), tab, v0);
        let c1 = col_at_vcol(line_chars(doc, l), tab, v1);
        let (anchor, head) = if b.1 >= a.1 { (ls + c0, ls + c1) } else { (ls + c1, ls + c0) };
        out.push(Sel { anchor, head });
    }
    // the dragged corner's line is the last selection (it is the one the caret scrolls to)
    if b.0 < a.0 {
        out.reverse();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_over_lines_of_different_length_and_tabs() {
        let d = Document::from_str("abcdef\nab\n\tx\nabcdef");
        let s = column_sels(&d, (0, 2), (3, 4), 4);
        assert_eq!(s.len(), 4);
        assert_eq!((s[0].anchor, s[0].head), (2, 4));
        // "ab" is shorter than the block: a caret at its end
        assert_eq!((s[1].anchor, s[1].head), (9, 9));
        // the tab spans columns 0..4: the block starts inside it (nearer the right edge)
        assert_eq!((s[2].start(), s[2].end()), (10, 11));
        let up = column_sels(&d, (3, 4), (0, 2), 4);
        assert_eq!(up.len(), 4);
        assert_eq!(up.last().unwrap().head, 2, "dragged corner last, head at its column");
    }

    #[test]
    fn visual_columns() {
        assert_eq!(vcol_of("a\tb".chars(), 4, 2), 4);
        assert_eq!(col_at_vcol("a\tb".chars(), 4, 4), 2);
        assert_eq!(col_at_vcol("日本x".chars(), 4, 2), 1);
        assert_eq!(col_at_vcol("ab".chars(), 4, 9), 2);
    }
}
