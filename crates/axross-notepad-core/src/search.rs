//! Regex search over a rope without copying the whole text: the text is
//! searched in windows of a few thousand lines (the matches of a window that
//! start in its first part are taken; the rest is searched again from the
//! next window), so a multi-line match is found when it is shorter than
//! the overlap. Every function is a plain function of a rope snapshot
//! (`Rope::clone` is O(1)), so it runs on any thread; `cancel` stops it.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use regex::{Regex, RegexBuilder};
use ropey::Rope;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Options {
    pub pattern: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
}

impl Options {
    /// The compiled search; `Err` is the pattern's error text.
    pub fn compile(&self) -> Result<Regex, String> {
        if self.pattern.is_empty() {
            return Err("empty".into());
        }
        let mut p = if self.regex { self.pattern.clone() } else { regex::escape(&self.pattern) };
        if self.whole_word {
            p = format!(r"\b(?:{p})\b");
        }
        RegexBuilder::new(&p)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .size_limit(4 << 20)
            .dfa_size_limit(16 << 20)
            .build()
            .map_err(|e| {
                let s = e.to_string();
                // the first line carries the point ("regex parse error:")
                s.lines().last().unwrap_or("bad pattern").trim().to_string()
            })
    }

    /// The same search as a byte regex (large files).
    pub fn compile_bytes(&self) -> Result<regex::bytes::Regex, String> {
        let re = self.compile()?;
        regex::bytes::RegexBuilder::new(re.as_str())
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .unicode(true)
            .size_limit(4 << 20)
            .dfa_size_limit(16 << 20)
            .build()
            .map_err(|e| e.to_string())
    }
}

const WINDOW_LINES: usize = 2048;
const OVERLAP_LINES: usize = 64;

/// Cost bound of one window (chars): a file of enormous lines is searched in smaller windows.
const WINDOW_CHARS: usize = 4 << 20;

struct Window {
    /// The window's text, from char `base`.
    text: String,
    base: usize,
    /// Matches starting at or after this byte are left for the next window.
    main_end: usize,
    last: bool,
}

fn window(rope: &Rope, from_line: usize) -> Window {
    let n = rope.len_lines();
    let mut end_line = (from_line + WINDOW_LINES).min(n);
    let base = rope.line_to_char(from_line);
    // bound by size
    while end_line > from_line + 1 && rope.line_to_char(end_line.min(n - 1)) - base > WINDOW_CHARS && end_line < n {
        end_line = from_line + (end_line - from_line) / 2;
    }
    let main_end_char = if end_line >= n { rope.len_chars() } else { rope.line_to_char(end_line) };
    let text_end_line = (end_line + OVERLAP_LINES).min(n);
    let text_end = if text_end_line >= n { rope.len_chars() } else { rope.line_to_char(text_end_line) };
    let text = rope.slice(base..text_end).to_string();
    let main_end = char_to_byte(&text, main_end_char - base);
    Window { text, base, main_end, last: end_line >= n }
}

fn char_to_byte(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map(|(i, _)| i).unwrap_or(s.len())
}

fn byte_to_char(s: &str, b: usize) -> usize {
    s[..b].chars().count()
}

/// Answer of a search that may stop early.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Limited {
    Found(Range<usize>),
    /// No match from here to the end.
    Missing,
    /// Not decided yet: look again from this char.
    More(usize),
}

/// Like [`find_next`], but looks at no more than `max_windows` windows (a few thousand lines
/// each): a caller on the window's thread keeps its time budget and goes on next frame.
pub fn find_next_limited(rope: &Rope, re: &Regex, from: usize, max_windows: usize, cancel: &AtomicBool) -> Limited {
    let from = from.min(rope.len_chars());
    let mut line = rope.char_to_line(from);
    let first_line = line;
    let mut windows = 0usize;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Limited::Missing;
        }
        if windows >= max_windows {
            return Limited::More(if line == first_line { from } else { rope.line_to_char(line) });
        }
        windows += 1;
        let w = window(rope, line);
        let start_b = if line == first_line { char_to_byte(&w.text, from - w.base) } else { 0 };
        if let Some(m) = re.find_at(&w.text, start_b).filter(|m| m.start() < w.main_end || w.last) {
            let s = w.base + byte_to_char(&w.text, m.start());
            let e = s + w.text[m.start()..m.end()].chars().count();
            return Limited::Found(s..e);
        }
        // matches that start past main_end are searched from the next window
        if w.last {
            return Limited::Missing;
        }
        let next = (line + WINDOW_LINES).min(rope.len_lines() - 1);
        // (a size-bounded window moved less: continue from where its main part ended)
        let main_end_line = rope.char_to_line((w.base + byte_to_char(&w.text, w.main_end)).min(rope.len_chars()));
        line = main_end_line.max(line + 1).min(next.max(line + 1));
        if line >= rope.len_lines() {
            return Limited::Missing;
        }
    }
}

/// First match starting at or after char `from`.
pub fn find_next(rope: &Rope, re: &Regex, from: usize, cancel: &AtomicBool) -> Option<Range<usize>> {
    match find_next_limited(rope, re, from, usize::MAX, cancel) {
        Limited::Found(r) => Some(r),
        _ => None,
    }
}

/// Last match that ends at or before char `before`.
pub fn find_prev(rope: &Rope, re: &Regex, before: usize, cancel: &AtomicBool) -> Option<Range<usize>> {
    let before = before.min(rope.len_chars());
    let mut hi_line = rope.char_to_line(before);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let lo_line = hi_line.saturating_sub(WINDOW_LINES);
        let base = rope.line_to_char(lo_line);
        let end_line = (hi_line + OVERLAP_LINES).min(rope.len_lines());
        let end = if end_line >= rope.len_lines() { rope.len_chars() } else { rope.line_to_char(end_line) };
        let text = rope.slice(base..end).to_string();
        let limit = char_to_byte(&text, before.saturating_sub(base).min(text.chars().count()));
        let mut best = None;
        for m in re.find_iter(&text) {
            if m.end() > limit {
                if m.start() >= limit {
                    break;
                }
                continue;
            }
            best = Some((m.start(), m.end()));
        }
        if let Some((s, e)) = best {
            let sc = base + byte_to_char(&text, s);
            return Some(sc..sc + text[s..e].chars().count());
        }
        if lo_line == 0 {
            return None;
        }
        hi_line = lo_line;
    }
}

/// All matches in `range` (chars), at most `cap` of them; the count goes on.
/// One pass over the windows (each is copied once), not one search per match.
pub fn find_all(
    rope: &Rope,
    re: &Regex,
    range: Range<usize>,
    cap: usize,
    cancel: &AtomicBool,
) -> (Vec<Range<usize>>, usize) {
    let mut out = vec![];
    let mut total = 0;
    let len = rope.len_chars();
    let (rs, re_end) = (range.start.min(len), range.end.min(len));
    let mut line = rope.char_to_line(rs);
    let first_line = line;
    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let w = window(rope, line);
        let mut at = if line == first_line { char_to_byte(&w.text, rs - w.base) } else { 0 };
        // running (byte, char) position inside the window
        let (mut cb, mut cc) = (0usize, 0usize);
        while let Some(m) = re.find_at(&w.text, at) {
            if m.start() >= w.main_end && !w.last {
                break;
            }
            cc += w.text[cb..m.start()].chars().count();
            cb = m.start();
            let s = w.base + cc;
            let e = s + w.text[m.start()..m.end()].chars().count();
            if e > re_end {
                return (out, total);
            }
            total += 1;
            if out.len() < cap {
                out.push(s..e);
            }
            at = if m.is_empty() {
                match w.text[m.end()..].chars().next() {
                    Some(c) => m.end() + c.len_utf8(),
                    None => break,
                }
            } else {
                m.end()
            };
            if total.is_multiple_of(4096) && cancel.load(Ordering::Relaxed) {
                return (out, total);
            }
        }
        if w.last {
            break;
        }
        let next = (line + WINDOW_LINES).min(rope.len_lines() - 1);
        let main_end_line = rope.char_to_line((w.base + byte_to_char(&w.text, w.main_end)).min(rope.len_chars()));
        line = main_end_line.max(line + 1).min(next.max(line + 1));
        if line >= rope.len_lines() {
            break;
        }
    }
    (out, total)
}

/// Matches inside `range` (chars), found in one pass over a copy of just that text:
/// for what is on screen. At most `cap` matches.
pub fn matches_in(rope: &Rope, re: &Regex, range: Range<usize>, cap: usize) -> Vec<Range<usize>> {
    let end = range.end.min(rope.len_chars());
    let start = range.start.min(end);
    let text = rope.slice(start..end).to_string();
    let mut out = vec![];
    let mut chars = 0usize;
    let mut last_b = 0usize;
    for m in re.find_iter(&text) {
        if m.is_empty() {
            continue;
        }
        chars += text[last_b..m.start()].chars().count();
        let len = text[m.start()..m.end()].chars().count();
        out.push(start + chars..start + chars + len);
        chars += len;
        last_b = m.end();
        if out.len() >= cap {
            break;
        }
    }
    out
}

/// The replacement text for a match (`$1`, `${name}` expand when `regex`).
///
/// The captures come from the match in a small window (one character either side, so `\b`, `^`
/// and `$` see their neighbours): the cost is the length of the match, not of its line. If the
/// window does not give back the same match (a pattern that looks further), the line(s) around
/// it are used.
pub fn replacement(rope: &Rope, re: &Regex, m: &Range<usize>, template: &str, expand: bool) -> String {
    if !expand {
        return template.to_string();
    }
    let len = rope.len_chars();
    let from_window = |base: usize, end: usize| -> Option<String> {
        let text = rope.slice(base..end).to_string();
        let bs = char_to_byte(&text, m.start - base);
        let c = re.captures_at(&text, bs)?;
        let g = c.get(0)?;
        let me = char_to_byte(&text, m.end - base);
        if g.start() != bs || g.end() != me {
            return None;
        }
        let mut dst = String::new();
        c.expand(template, &mut dst);
        Some(dst)
    };
    if let Some(r) = from_window(m.start.saturating_sub(1), (m.end + 1).min(len)) {
        return r;
    }
    // captures need the match in context: the line(s) around it
    let l0 = rope.char_to_line(m.start);
    let l1 = rope.char_to_line(m.end.min(len));
    let base = rope.line_to_char(l0);
    let end = if l1 + 1 < rope.len_lines() { rope.line_to_char(l1 + 1) } else { len };
    let text = rope.slice(base..end).to_string();
    let bs = char_to_byte(&text, m.start - base);
    if let Some(c) = re.captures_at(&text, bs).filter(|c| c.get(0).is_some_and(|g| g.start() == bs)) {
        let mut dst = String::new();
        c.expand(template, &mut dst);
        return dst;
    }
    template.to_string()
}

/// Every replacement of a replace-all, as edits (ascending, for `Document::apply`). Empty when cancelled.
pub fn replace_all_edits(
    rope: &Rope,
    re: &Regex,
    template: &str,
    expand: bool,
    cancel: &AtomicBool,
) -> Vec<(Range<usize>, String)> {
    let (all, _) = find_all(rope, re, 0..rope.len_chars(), usize::MAX, cancel);
    let mut out = Vec::with_capacity(all.len());
    for (i, m) in all.into_iter().enumerate() {
        if i % 1024 == 0 && cancel.load(Ordering::Relaxed) {
            return vec![];
        }
        let t = replacement(rope, re, &m, template, expand);
        out.push((m, t));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(p: &str, regex: bool) -> Regex {
        Options { pattern: p.into(), regex, case_sensitive: false, whole_word: false }.compile().unwrap()
    }
    static NC: AtomicBool = AtomicBool::new(false);

    #[test]
    fn replacement_with_captures_is_linear_in_the_line_length() {
        // review N10: a 200 000-char line with 10 527 matches took 646 ms; 2 M chars was out of reach
        let line = "ab12 ".repeat(400_000);
        let rope = Rope::from_str(&line);
        let re = opts(r"([a-z]+)(\d+)", true);
        let t = std::time::Instant::now();
        let edits = replace_all_edits(&rope, &re, "$2-$1", true, &NC);
        assert_eq!(edits.len(), 400_000);
        assert_eq!(edits[3].1, "12-ab");
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "{:?}", t.elapsed());
    }

    #[test]
    fn window_replacement_equals_line_replacement() {
        let text = "foo bar\nbaz foo\nfoobar foo\n\u{e9}\u{e9} foo";
        let rope = Rope::from_str(text);
        for (pat, tpl) in
            [(r"\bfoo\b", "[$0]"), (r"(?m)^(\w+)", "<$1>"), (r"(?m)(o+)$", "$1!"), (r"(\w)(\w)\b", "$2$1")]
        {
            let re = opts(pat, true);
            let (all, _) = find_all(&rope, &re, 0..rope.len_chars(), usize::MAX, &NC);
            for m in all {
                // the old way: the whole line(s) around the match
                let l0 = rope.char_to_line(m.start);
                let l1 = rope.char_to_line(m.end.min(rope.len_chars()));
                let base = rope.line_to_char(l0);
                let end = if l1 + 1 < rope.len_lines() { rope.line_to_char(l1 + 1) } else { rope.len_chars() };
                let t = rope.slice(base..end).to_string();
                let bs = char_to_byte(&t, m.start - base);
                let c = re.captures_at(&t, bs).unwrap();
                let mut want = String::new();
                c.expand(tpl, &mut want);
                assert_eq!(replacement(&rope, &re, &m, tpl, true), want, "{pat} at {m:?}");
            }
        }
    }

    #[test]
    fn find_next_prev_and_unicode_offsets() {
        let r = Rope::from_str("hello wörld\nHELLO again\nhello");
        let re = opts("hello", false);
        let a = find_next(&r, &re, 0, &NC).unwrap();
        assert_eq!(a, 0..5);
        let b = find_next(&r, &re, a.end, &NC).unwrap();
        assert_eq!(r.slice(b.clone()).to_string(), "HELLO");
        let c = find_next(&r, &re, b.end, &NC).unwrap();
        assert_eq!(c.end, r.len_chars());
        assert!(find_next(&r, &re, c.end, &NC).is_none());
        assert_eq!(find_prev(&r, &re, c.start, &NC).unwrap(), b);
        assert!(find_prev(&r, &re, 0, &NC).is_none());
        let w = opts("w.rld", true);
        assert_eq!(find_next(&r, &w, 0, &NC).unwrap(), 6..11);
    }

    #[test]
    fn case_and_whole_word() {
        let r = Rope::from_str("cat concat Cat");
        let o = Options { pattern: "cat".into(), regex: false, case_sensitive: true, whole_word: true };
        let re = o.compile().unwrap();
        let (all, n) = find_all(&r, &re, 0..14, 100, &NC);
        assert!(all.len() == 1 && all[0] == (0..3) && n == 1);
        assert!(Options { pattern: "(".into(), regex: true, ..Options::default() }.compile().is_err());
    }

    #[test]
    fn replace_with_capture_groups() {
        let r = Rope::from_str("name=alice\nname=bob\n");
        let re = opts(r"name=(\w+)", true);
        let e = replace_all_edits(&r, &re, "user: ${1}!", true, &NC);
        assert_eq!(e.len(), 2);
        let mut d = crate::doc::Document::new(r);
        d.apply(e, crate::doc::Kind::Other, None);
        assert_eq!(d.text(), "user: alice!\nuser: bob!\n");
        d.undo();
        assert_eq!(d.text(), "name=alice\nname=bob\n");
        // literal: $ stays
        let r = Rope::from_str("a");
        let e = replace_all_edits(&r, &opts("a", false), "$1", false, &NC);
        assert_eq!(e[0].1, "$1");
    }

    #[test]
    fn crosses_window_edges_in_a_big_text() {
        let mut s = String::new();
        for i in 0..30_000 {
            s.push_str(&format!("line {i}\n"));
        }
        s.push_str("needle one\ntwo");
        let r = Rope::from_str(&s);
        let re = opts("needle one\\ntwo", true);
        let m = find_next(&r, &re, 0, &NC).unwrap();
        assert_eq!(r.slice(m.clone()).to_string(), "needle one\ntwo");
        let re2 = opts("^line 9999$", true);
        let m2 = find_next(&r, &re2, 0, &NC).unwrap();
        assert_eq!(r.slice(m2).to_string(), "line 9999");
        let (all, n) = find_all(&r, &opts("line 1\\d\\d\\b", true), 0..r.len_chars(), 1000, &NC);
        assert_eq!((all.len(), n), (100, 100));
        let p = find_prev(&r, &re2, r.len_chars(), &NC).unwrap();
        assert_eq!(r.slice(p).to_string(), "line 9999");
    }

    #[test]
    fn matches_in_a_range() {
        let r = Rope::from_str("aXbXc\nXé X");
        let re = opts("x", false);
        assert_eq!(matches_in(&r, &re, 0..r.len_chars(), 10), vec![1..2, 3..4, 6..7, 9..10]);
        assert_eq!(matches_in(&r, &re, 2..7, 10), vec![3..4, 6..7]);
        assert_eq!(matches_in(&r, &re, 0..r.len_chars(), 2).len(), 2);
    }

    #[test]
    fn cancel_returns_none() {
        let r = Rope::from_str(&"x\n".repeat(100_000));
        let c = AtomicBool::new(true);
        assert!(find_next(&r, &opts("y", false), 0, &c).is_none());
    }
}
