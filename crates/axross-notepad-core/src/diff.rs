//! Comparing two texts: a line diff (Myers, with a time limit, from the `similar` crate) turned
//! into aligned rows for a side-by-side view, with a character diff inside lines that changed,
//! the list of changes (hunks) to step through, and what "copy this change to the other side" does.

use std::ops::Range;
use std::time::Duration;

use ropey::Rope;
use similar::{Algorithm, ChangeTag, DiffOp, TextDiff};

/// Texts with more lines than this are not compared.
pub const MAX_LINES: usize = 2_000_000;
/// A line longer than this gets no character diff inside it.
const MAX_INLINE_CHARS: usize = 1500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Equal,
    /// Only on the left (deleted on the right).
    Left,
    /// Only on the right.
    Right,
    /// On both sides, different.
    Changed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub left: Option<usize>,
    pub right: Option<usize>,
    pub kind: RowKind,
    /// Changed char ranges inside the left and the right line (for `Changed`).
    pub inline_left: Vec<Range<usize>>,
    pub inline_right: Vec<Range<usize>>,
}

#[derive(Clone, Debug, Default)]
pub struct Diff {
    pub rows: Vec<Row>,
    /// Row ranges of the changes (maximal runs of rows that are not `Equal`).
    pub hunks: Vec<Range<usize>>,
    pub left_lines: usize,
    pub right_lines: usize,
}

fn lines_of(r: &Rope) -> String {
    r.to_string()
}

/// Number of lines as a diff sees them (a final line break does not start a line).
fn n_lines(r: &Rope) -> usize {
    let n = r.len_lines();
    if n > 0 && r.line(n - 1).len_chars() == 0 { n - 1 } else { n }
}

fn inline(a: &str, b: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (a, b) = (a.trim_end_matches('\n'), b.trim_end_matches('\n'));
    if a.chars().count() > MAX_INLINE_CHARS || b.chars().count() > MAX_INLINE_CHARS {
        return (vec![], vec![]);
    }
    let d = TextDiff::configure().algorithm(Algorithm::Myers).timeout(Duration::from_millis(20)).diff_chars(a, b);
    let (mut l, mut r) = (vec![], vec![]);
    let push = |v: &mut Vec<Range<usize>>, i: usize| match v.last_mut() {
        Some(x) if x.end == i => x.end = i + 1,
        _ => v.push(i..i + 1),
    };
    for c in d.iter_all_changes() {
        match c.tag() {
            ChangeTag::Delete => push(&mut l, c.old_index().unwrap()),
            ChangeTag::Insert => push(&mut r, c.new_index().unwrap()),
            ChangeTag::Equal => {}
        }
    }
    (l, r)
}

/// Compare two ropes. `Err` when one is too big.
pub fn diff_ropes(a: &Rope, b: &Rope, limit: Duration) -> Result<Diff, String> {
    let (na, nb) = (n_lines(a), n_lines(b));
    if na > MAX_LINES || nb > MAX_LINES {
        return Err(format!("too many lines to compare (more than {MAX_LINES})"));
    }
    let (sa, sb) = (lines_of(a), lines_of(b));
    diff_texts(&sa, &sb, limit)
}

pub fn diff_texts(sa: &str, sb: &str, limit: Duration) -> Result<Diff, String> {
    let td = TextDiff::configure().algorithm(Algorithm::Myers).timeout(limit).diff_lines(sa, sb);
    let al: Vec<&str> = sa.split_inclusive('\n').collect();
    let bl: Vec<&str> = sb.split_inclusive('\n').collect();
    let mut rows: Vec<Row> = Vec::new();
    let row = |left, right, kind| Row { left, right, kind, inline_left: vec![], inline_right: vec![] };
    for op in td.ops() {
        match *op {
            DiffOp::Equal { old_index, new_index, len } => {
                for i in 0..len {
                    rows.push(row(Some(old_index + i), Some(new_index + i), RowKind::Equal));
                }
            }
            DiffOp::Delete { old_index, old_len, .. } => {
                for i in 0..old_len {
                    rows.push(row(Some(old_index + i), None, RowKind::Left));
                }
            }
            DiffOp::Insert { new_index, new_len, .. } => {
                for i in 0..new_len {
                    rows.push(row(None, Some(new_index + i), RowKind::Right));
                }
            }
            DiffOp::Replace { old_index, old_len, new_index, new_len } => {
                let pairs = old_len.min(new_len);
                for i in 0..pairs {
                    let (il, ir) =
                        if pairs <= 4000 { inline(al[old_index + i], bl[new_index + i]) } else { (vec![], vec![]) };
                    rows.push(Row {
                        left: Some(old_index + i),
                        right: Some(new_index + i),
                        kind: RowKind::Changed,
                        inline_left: il,
                        inline_right: ir,
                    });
                }
                for i in pairs..old_len {
                    rows.push(row(Some(old_index + i), None, RowKind::Left));
                }
                for i in pairs..new_len {
                    rows.push(row(None, Some(new_index + i), RowKind::Right));
                }
            }
        }
    }
    let mut hunks: Vec<Range<usize>> = vec![];
    for (i, r) in rows.iter().enumerate() {
        if r.kind != RowKind::Equal {
            match hunks.last_mut() {
                Some(h) if h.end == i => h.end = i + 1,
                _ => hunks.push(i..i + 1),
            }
        }
    }
    Ok(Diff { rows, hunks, left_lines: al.len(), right_lines: bl.len() })
}

impl Diff {
    /// Lines (left, right), as half-open line ranges, that make up hunk `h`. A side with no
    /// line in the hunk gets an empty range at the place where its lines would go.
    pub fn hunk_lines(&self, h: usize) -> (Range<usize>, Range<usize>) {
        let r = self.hunks[h].clone();
        let (mut l, mut rr) = (0usize, 0usize);
        for row in &self.rows[..r.start] {
            l += row.left.is_some() as usize;
            rr += row.right.is_some() as usize;
        }
        let (mut l1, mut r1) = (l, rr);
        for row in &self.rows[r] {
            l1 += row.left.is_some() as usize;
            r1 += row.right.is_some() as usize;
        }
        (l..l1, rr..r1)
    }

    /// The hunk containing or next after `row`, searching forward (wrapping).
    pub fn next_hunk(&self, row: usize) -> Option<usize> {
        self.hunks.iter().position(|h| h.start > row).or(if self.hunks.is_empty() { None } else { Some(0) })
    }

    pub fn prev_hunk(&self, row: usize) -> Option<usize> {
        self.hunks.iter().rposition(|h| h.end <= row).or(self.hunks.len().checked_sub(1))
    }

    /// The hunk a row belongs to.
    pub fn hunk_of(&self, row: usize) -> Option<usize> {
        self.hunks.iter().position(|h| h.contains(&row))
    }
}

/// The text of lines `r` of a rope (each with its line break, if it has one).
pub fn lines_text(rope: &Rope, r: Range<usize>) -> String {
    let n = rope.len_lines();
    let a = rope.line_to_char(r.start.min(n));
    let b = if r.end >= n { rope.len_chars() } else { rope.line_to_char(r.end) };
    rope.slice(a..b).to_string()
}

/// Edit that makes lines `target` of `dst` equal lines `src` of `from`: `(char range, new text)`.
/// A last line without a break is given one when more text follows it.
pub fn copy_lines_edit(dst: &Rope, target: Range<usize>, from: &Rope, src: Range<usize>) -> (Range<usize>, String) {
    let n = dst.len_lines();
    let a = dst.line_to_char(target.start.min(n));
    let b = if target.end >= n { dst.len_chars() } else { dst.line_to_char(target.end) };
    let mut text = lines_text(from, src);
    let dst_has_more = b < dst.len_chars() || target.start >= n;
    if !text.is_empty() && !text.ends_with('\n') && (dst_has_more || b < dst.len_chars()) {
        text.push('\n');
    }
    // inserting at the very end of a text whose last line has no break: put one in front
    let mut at = a..b;
    if at.start == at.end
        && at.start == dst.len_chars()
        && at.start > 0
        && dst.char(at.start - 1) != '\n'
        && !text.is_empty()
    {
        text.insert(0, '\n');
        at = a..b;
    }
    (at, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Document, Kind};

    const T: Duration = Duration::from_secs(5);

    #[test]
    fn rows_hunks_and_inline() {
        let d = diff_texts("a\nb\nc\nd\ne\n", "a\nB\nc\nnew\nd\n", T).unwrap();
        let kinds: Vec<_> = d.rows.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            [RowKind::Equal, RowKind::Changed, RowKind::Equal, RowKind::Right, RowKind::Equal, RowKind::Left]
        );
        assert_eq!(d.hunks, vec![1..2, 3..4, 5..6]);
        let c = diff_texts("let value = 1;\n", "let valve = 1;\n", T).unwrap();
        assert_eq!(c.rows[0].kind, RowKind::Changed);
        assert!(!c.rows[0].inline_left.is_empty() && !c.rows[0].inline_right.is_empty());
        assert!(diff_texts("same\n", "same\n", T).unwrap().hunks.is_empty());
        assert_eq!(d.next_hunk(0), Some(0));
        assert_eq!(d.next_hunk(5), Some(0), "wraps");
        assert_eq!(d.prev_hunk(1), Some(2), "wraps");
        assert_eq!(d.hunk_of(3), Some(1));
    }

    #[test]
    fn hunk_lines_and_copy_to_the_other_side() {
        let (a, b) = ("a\nb\nc\nd\n", "a\nB\nc\nnew\nd\n");
        let d = diff_texts(a, b, T).unwrap();
        let (ra, rb) = (Rope::from_str(a), Rope::from_str(b));
        // hunk 0: b -> B
        let (l, r) = d.hunk_lines(0);
        assert_eq!((l.clone(), r.clone()), (1..2, 1..2));
        let (at, text) = copy_lines_edit(&rb, r.clone(), &ra, l.clone());
        let mut doc = Document::new(rb.clone());
        doc.apply(vec![(at, text)], Kind::Other, None);
        assert_eq!(doc.text(), "a\nb\nc\nnew\nd\n");
        // hunk 1: "new" only on the right: copying right to left inserts it
        let (l, r) = d.hunk_lines(1);
        assert_eq!((l.clone(), r.clone()), (3..3, 3..4));
        let (at, text) = copy_lines_edit(&ra, l, &rb, r);
        let mut doc = Document::new(ra.clone());
        doc.apply(vec![(at, text)], Kind::Other, None);
        assert_eq!(doc.text(), "a\nb\nc\nnew\nd\n");
        // and deleting: copy left (nothing) over the right
        let (l, r) = d.hunk_lines(1);
        let (at, text) = copy_lines_edit(&rb, r, &ra, l);
        let mut doc = Document::new(rb);
        doc.apply(vec![(at, text)], Kind::Other, None);
        assert_eq!(doc.text(), "a\nB\nc\nd\n");
    }

    #[test]
    fn last_line_without_break() {
        let ra = Rope::from_str("x\ny");
        let rb = Rope::from_str("x\nz");
        let d = diff_ropes(&ra, &rb, T).unwrap();
        assert_eq!(d.hunks.len(), 1);
        let (l, r) = d.hunk_lines(0);
        let (at, text) = copy_lines_edit(&rb, r, &ra, l);
        let mut doc = Document::new(rb);
        doc.apply(vec![(at, text)], Kind::Other, None);
        assert_eq!(doc.text(), "x\ny");
    }

    #[test]
    fn a_big_diff_is_quick() {
        let a: String = (0..200_000).map(|i| format!("line {i}\n")).collect();
        let mut b = a.clone();
        b.insert_str(a.len() / 2, "inserted\n");
        let t = std::time::Instant::now();
        let d = diff_texts(&a, &b, T).unwrap();
        assert!(t.elapsed() < Duration::from_secs(10));
        assert_eq!(d.hunks.len(), 1);
    }
}
