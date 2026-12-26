//! Code folding: which line ranges can be folded (from the tree-sitter tree: every named node
//! that spans lines; without a tree: by indentation), and the map of what is currently hidden.
//!
//! A [`Fold`] hides the lines `start + 1 ..= hide_to`. When the node ends on a line that only
//! closes it (`}`, `)`, `end`), that line stays visible.

use std::sync::atomic::{AtomicBool, Ordering};

use ropey::Rope;
use tree_sitter::Tree;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fold {
    pub start: usize,
    pub hide_to: usize,
}

const MAX_FOLDS: usize = 400_000;

fn closes_only(rope: &Rope, line: usize) -> bool {
    let t = rope.line(line);
    let s: String = t.chars().take(24).collect();
    let s = s.trim();
    !s.is_empty()
        && (s.chars().all(|c| matches!(c, '}' | ']' | ')' | '>' | ';' | ','))
            || matches!(s, "end" | "end;" | "fi" | "done" | "esac" | "endif" | "endfor" | "endwhile" | "end)" | "end,"))
}

/// Folds from the tree: every named node that begins on one line and ends on a later one.
pub fn from_tree(rope: &Rope, tree: &Tree, cancel: &AtomicBool) -> Vec<Fold> {
    use std::collections::HashMap;
    let mut by_start: HashMap<usize, usize> = HashMap::new();
    let mut cur = tree.walk();
    let root_id = tree.root_node().id();
    let last_line = rope.len_lines().saturating_sub(1);
    let mut n = 0usize;
    'walk: loop {
        let node = cur.node();
        if node.is_named() && node.id() != root_id {
            let (s, e) = (node.start_position(), node.end_position());
            let mut end = e.row;
            if e.column == 0 && end > s.row {
                end -= 1;
            }
            if end > s.row && end <= last_line {
                let slot = by_start.entry(s.row).or_insert(end);
                *slot = (*slot).max(end);
            }
        }
        n += 1;
        if n.is_multiple_of(4096) && cancel.load(Ordering::Relaxed) {
            break;
        }
        if by_start.len() >= MAX_FOLDS {
            break;
        }
        // single-line nodes have nothing to fold below them
        if node.start_position().row != node.end_position().row && cur.goto_first_child() {
            continue;
        }
        loop {
            if cur.goto_next_sibling() {
                break;
            }
            if !cur.goto_parent() {
                break 'walk;
            }
        }
    }
    let mut out: Vec<Fold> = by_start
        .into_iter()
        .filter_map(|(start, end)| {
            let hide_to = if end > start + 1 && closes_only(rope, end) { end - 1 } else { end };
            (hide_to > start).then_some(Fold { start, hide_to })
        })
        .collect();
    out.sort_by_key(|f| f.start);
    out
}

fn indent_of(rope: &Rope, line: usize, tab: usize) -> Option<usize> {
    let mut w = 0;
    for c in rope.line(line).chars() {
        match c {
            ' ' => w += 1,
            '\t' => w += tab - w % tab,
            '\n' | '\r' => return None,
            _ => return Some(w),
        }
    }
    None
}

/// Folds by indentation: a line folds the more indented lines that follow it.
pub fn from_indent(rope: &Rope, tab: usize, cancel: &AtomicBool) -> Vec<Fold> {
    let lines = rope.len_lines();
    let mut out = vec![];
    // open candidates: (line, indent)
    let mut stack: Vec<(usize, usize)> = vec![];
    let mut last_text = 0usize;
    for l in 0..lines {
        if l.is_multiple_of(8192) && cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(ind) = indent_of(rope, l, tab) else { continue };
        while let Some(&(s, si)) = stack.last() {
            if si >= ind {
                stack.pop();
                if last_text > s {
                    out.push(Fold { start: s, hide_to: last_text });
                }
            } else {
                break;
            }
        }
        stack.push((l, ind));
        last_text = l;
        if out.len() > MAX_FOLDS {
            break;
        }
    }
    while let Some((s, _)) = stack.pop() {
        if last_text > s {
            out.push(Fold { start: s, hide_to: last_text });
        }
    }
    out.sort_by_key(|f| f.start);
    out
}

/// The folds of a text: from its tree when there is one with structure, else by indentation.
pub fn compute(rope: &Rope, tree: Option<&Tree>, tab: usize, cancel: &AtomicBool) -> Vec<Fold> {
    if let Some(t) = tree {
        let f = from_tree(rope, t, cancel);
        if !f.is_empty() {
            return f;
        }
    }
    from_indent(rope, tab, cancel)
}

/// The hidden line ranges at the moment: sorted, not overlapping.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hidden {
    /// (first hidden line, last hidden line), with the fold's start line before it.
    pub ranges: Vec<(usize, usize)>,
}

impl Hidden {
    /// Build from the folds and the start lines that are folded; an outer fold hides inner ones.
    pub fn new(folds: &[Fold], folded_lines: &[usize]) -> Hidden {
        let mut r: Vec<(usize, usize)> = vec![];
        for &l in folded_lines {
            if let Ok(i) = folds.binary_search_by_key(&l, |f| f.start) {
                let f = folds[i];
                r.push((f.start.saturating_add(1), f.hide_to));
            }
        }
        r.sort();
        let mut out: Vec<(usize, usize)> = vec![];
        for (a, b) in r {
            match out.last_mut() {
                Some(l) if a <= l.1 + 1 => l.1 = l.1.max(b),
                _ => out.push((a, b)),
            }
        }
        Hidden { ranges: out }
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    fn find(&self, line: usize) -> Result<usize, usize> {
        self.ranges.binary_search_by(|&(a, b)| {
            if line < a {
                std::cmp::Ordering::Greater
            } else if line > b {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
    }

    pub fn is_hidden(&self, line: usize) -> bool {
        self.find(line).is_ok()
    }

    /// The first visible line at or after `line`.
    pub fn visible_from(&self, line: usize) -> usize {
        match self.find(line) {
            Ok(i) => self.ranges[i].1 + 1,
            Err(_) => line,
        }
    }

    /// The last visible line at or before `line` (a hidden line gives the fold's start line).
    pub fn visible_back(&self, line: usize) -> usize {
        match self.find(line) {
            Ok(i) => self.ranges[i].0 - 1,
            Err(_) => line,
        }
    }

    /// The visible line after `line` (`line` itself visible), if any below `total`.
    pub fn next(&self, line: usize, total: usize) -> Option<usize> {
        let n = self.visible_from(line + 1);
        (n < total).then_some(n)
    }

    pub fn prev(&self, line: usize) -> Option<usize> {
        if line == 0 { None } else { Some(self.visible_back(line - 1)) }
    }

    /// How many lines in `a..b` are hidden.
    pub fn hidden_in(&self, a: usize, b: usize) -> usize {
        if a >= b {
            return 0;
        }
        let mut n = 0;
        let from = self.ranges.partition_point(|&(_, e)| e < a);
        for &(x, y) in &self.ranges[from..] {
            if x >= b {
                break;
            }
            n += y.min(b - 1) + 1 - x.max(a);
        }
        n
    }

    /// Visible lines between `a` and `b` (a < b): the rows from a to b.
    pub fn rows_between(&self, a: usize, b: usize) -> usize {
        (b - a) - self.hidden_in(a, b)
    }

    /// The visible line `rows` rows above visible line `from`.
    pub fn line_before_rows(&self, from: usize, rows: usize) -> usize {
        let mut l = from;
        for _ in 0..rows {
            match self.prev(l) {
                Some(p) => l = p,
                None => break,
            }
        }
        l
    }

    /// The visible line `rows` rows below visible line `from`.
    pub fn line_after_rows(&self, from: usize, rows: usize, total: usize) -> usize {
        let mut l = from;
        let mut left = rows;
        while left > 0 {
            match self.next(l, total) {
                Some(n) => {
                    l = n;
                    left -= 1;
                }
                None => break,
            }
        }
        l
    }

    /// The fold start line that hides `line`, if hidden.
    pub fn owner(&self, line: usize) -> Option<usize> {
        self.find(line).ok().map(|i| self.ranges[i].0 - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::Lang;

    static NC: AtomicBool = AtomicBool::new(false);

    fn folds(lang: Lang, src: &str) -> Vec<Fold> {
        let rope = Rope::from_str(src);
        let t = crate::highlight::parse_now(lang, &rope).unwrap();
        from_tree(&rope, &t, &NC)
    }

    #[test]
    fn braces_keep_the_closing_line_and_python_uses_the_tree() {
        let f = folds(Lang::Rust, "fn a() {\n    let x = 1;\n    if x > 0 {\n        x;\n    }\n}\nfn b() {}\n");
        assert!(f.contains(&Fold { start: 0, hide_to: 4 }), "{f:?}");
        assert!(f.contains(&Fold { start: 2, hide_to: 3 }), "{f:?}");
        assert!(!f.iter().any(|x| x.start == 6));
        let p = folds(Lang::Python, "def f():\n    a = 1\n    if a:\n        b = 2\n\nx = 3\n");
        assert!(p.iter().any(|x| x.start == 0 && x.hide_to >= 3), "{p:?}");
    }

    #[test]
    fn indent_fallback() {
        let r = Rope::from_str("a\n  b\n  c\n    d\n\ne\n  f\n");
        let f = from_indent(&r, 4, &NC);
        assert!(f.contains(&Fold { start: 0, hide_to: 3 }), "{f:?}");
        assert!(f.contains(&Fold { start: 2, hide_to: 3 }));
        assert!(f.contains(&Fold { start: 5, hide_to: 6 }));
        // a plain text file without a tree
        assert_eq!(compute(&r, None, 4, &NC), f);
    }

    #[test]
    fn hidden_map_arithmetic() {
        let folds = [Fold { start: 1, hide_to: 4 }, Fold { start: 2, hide_to: 3 }, Fold { start: 8, hide_to: 9 }];
        let h = Hidden::new(&folds, &[1, 2, 8]);
        assert_eq!(h.ranges, vec![(2, 4), (9, 9)]);
        assert!(h.is_hidden(3) && !h.is_hidden(5) && h.is_hidden(9));
        assert_eq!(h.visible_from(2), 5);
        assert_eq!(h.visible_back(3), 1);
        assert_eq!(h.next(1, 20), Some(5));
        assert_eq!(h.prev(5), Some(1));
        assert_eq!(h.rows_between(0, 10), 10 - 4);
        assert_eq!(h.line_after_rows(0, 3, 20), 6);
        assert_eq!(h.owner(3), Some(1));
        // a stale fold list (no fold starts there) hides nothing
        assert!(Hidden::new(&folds, &[5]).is_empty());
    }
}
