//! Syntax highlighting. The grammars never run in the editor process (see `hlproc`): a helper
//! process parses (incrementally, the newest text wins, an obsolete parse is abandoned) and
//! answers with the spans of the lines the window shows and the fold ranges. The window asks
//! [`Highlighter::spans`] every frame; that never waits: it answers from the spans it has (moved
//! along with every edit since they were made) and asks the helper for a range it lacks.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ropey::Rope;
use tree_sitter::{InputEdit, Parser, Point, QueryCursor, StreamingIterator, TextProvider, Tree};

use crate::doc::TsEdit;
use crate::fold::Fold;
use crate::hlproc::{self, JobOut, Msg, PARSE_DEADLINE, SpanQuery};
use crate::lang::{Class, Lang, data};

/// Bigger texts are not parsed (the colours would arrive too late to matter, and the helper
/// holds the text and the tree).
pub const MAX_HIGHLIGHT_BYTES: usize = 16 << 20;

/// How far beyond the window the helper is asked to colour.
const PAD: usize = 48 << 10;
const MAX_BLOCKS: usize = 6;

pub fn to_input_edit(e: &TsEdit) -> InputEdit {
    let p = |(row, column): (usize, usize)| Point { row, column };
    InputEdit {
        start_byte: e.start_byte,
        old_end_byte: e.old_end_byte,
        new_end_byte: e.new_end_byte,
        start_position: p(e.start),
        old_end_position: p(e.old_end),
        new_end_position: p(e.new_end),
    }
}

/// Where a byte position goes through an edit (a position inside the removed text goes to its start).
fn map_byte(p: usize, e: &InputEdit) -> usize {
    if p <= e.start_byte {
        p
    } else if p >= e.old_end_byte {
        p - e.old_end_byte + e.new_end_byte
    } else {
        e.start_byte
    }
}

/// How a batch of edits (each in the coordinates after the one before) moves a byte position.
/// Up to `NAIVE_EDITS` edits are applied one by one. A longer batch that is monotone (ascending or
/// descending: what a multi-cursor edit, a replace-all or a macro slice makes) is turned into
/// sorted, non-overlapping hunks in the coordinates of the old text once; every position then costs
/// a binary search. Any other long batch cannot be remapped cheaply: its spans are dropped and the
/// helper is asked for fresh ones.
enum Remap {
    Naive(Vec<InputEdit>),
    Hunks(Vec<Hunk>),
    Drop,
}

/// `old` is the replaced byte range of the old text, `new_start..new_end` where it ended up.
struct Hunk {
    old_start: usize,
    old_end: usize,
    new_start: usize,
    new_end: usize,
}

const NAIVE_EDITS: usize = 8;

impl Remap {
    fn plan<'a>(edits: impl Iterator<Item = &'a InputEdit>) -> Remap {
        let es: Vec<&InputEdit> = edits.collect();
        if es.len() <= NAIVE_EDITS {
            return Remap::Naive(es.into_iter().cloned().collect());
        }
        // ascending: each edit starts at or after the end of the one before (in new coordinates)
        let asc = es.windows(2).all(|w| w[1].start_byte >= w[0].new_end_byte);
        let mut hunks = Vec::with_capacity(es.len());
        if asc {
            let mut delta: isize = 0;
            for e in &es {
                let old_start = (e.start_byte as isize - delta).max(0) as usize;
                let old_end = old_start + (e.old_end_byte - e.start_byte);
                hunks.push(Hunk { old_start, old_end, new_start: e.start_byte, new_end: e.new_end_byte });
                delta += e.new_end_byte as isize - e.old_end_byte as isize;
            }
            return Remap::Hunks(hunks);
        }
        // descending: each edit ends at or before the start of the one before; it is in old coordinates
        // (two edits at one start, an empty insertion and a range, order the caret ambiguously: not planned, the spans are re-queried)
        if es.windows(2).all(|w| w[1].old_end_byte <= w[0].start_byte && w[1].start_byte != w[0].start_byte) {
            let mut delta: isize = 0;
            for e in es.iter().rev() {
                let new_start = (e.start_byte as isize + delta).max(0) as usize;
                let new_end = new_start + (e.new_end_byte - e.start_byte);
                hunks.push(Hunk { old_start: e.start_byte, old_end: e.old_end_byte, new_start, new_end });
                delta += e.new_end_byte as isize - e.old_end_byte as isize;
            }
            return Remap::Hunks(hunks);
        }
        Remap::Drop
    }

    fn is_drop(&self) -> bool {
        matches!(self, Remap::Drop)
    }

    fn map(&self, p: usize) -> usize {
        match self {
            Remap::Naive(es) => es.iter().fold(p, map_byte),
            Remap::Hunks(hs) => {
                let i = hs.partition_point(|h| h.old_start < p);
                match i.checked_sub(1).map(|i| &hs[i]) {
                    None => p,
                    Some(h) if p >= h.old_end => p - h.old_end + h.new_end,
                    Some(h) => h.new_start,
                }
            }
            Remap::Drop => p,
        }
    }

    fn spans(&self, spans: &mut Vec<Span>) {
        if self.is_drop() {
            spans.clear();
            return;
        }
        for s in spans.iter_mut() {
            s.start = self.map(s.start);
            s.end = self.map(s.end);
        }
        spans.retain(|s| s.start < s.end);
    }

    fn range(&self, r: Range<usize>) -> Range<usize> {
        self.map(r.start)..self.map(r.end)
    }
}

struct Block {
    range: Range<usize>,
    spans: Vec<Span>,
    used: u64,
}

/// One document's side of the highlighter.
pub struct Highlighter {
    id: u64,
    lang: Option<Lang>,
    seq: u64,
    rx: Receiver<Msg>,
    blocks: Vec<Block>,
    /// A parse has delivered at least once for this language.
    parsed: bool,
    /// Edits since the last job was sent.
    unsent: Vec<InputEdit>,
    /// Edits sent in jobs not yet answered, oldest first, by job number.
    inflight: Vec<(u64, Vec<InputEdit>)>,
    reset: bool,
    /// What the window asked for last (bytes), and what the next job asks the helper to colour.
    want: Mutex<Option<Range<usize>>>,
    view: Range<usize>,
    queried: Option<Range<usize>>,
    /// Folds from the helper: the job they belong to, and whether the window took them.
    folds: Option<Vec<Fold>>,
    folds_seq: u64,
    folds_new: bool,
    failed: Option<String>,
    deadline: Duration,
    tab: usize,
    clock: u64,
    /// Changes whenever what a span query would return may have changed.
    pub generation: u64,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Drop for Highlighter {
    fn drop(&mut self) {
        hlproc::unregister(self.id);
    }
}

impl Highlighter {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Highlighter {
        let (tx, rx) = channel();
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        hlproc::register(id, tx, wake.clone());
        Highlighter {
            id,
            lang: None,
            seq: 0,
            rx,
            blocks: vec![],
            parsed: false,
            unsent: vec![],
            inflight: vec![],
            reset: true,
            want: Mutex::new(None),
            view: 0..2 * PAD,
            queried: None,
            folds: None,
            folds_seq: 0,
            folds_new: false,
            failed: None,
            deadline: PARSE_DEADLINE,
            tab: 4,
            clock: 0,
            generation: 0,
        }
    }

    pub fn lang(&self) -> Option<Lang> {
        self.lang
    }

    /// The kind of reason highlighting is off, for a text in the chosen language.
    pub fn failed_kind(&self) -> Option<FailKind> {
        self.failed.as_deref().map(FailKind::of)
    }

    /// The reason highlighting is off for this text, if it is (a crash or a timeout of the helper).
    pub fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// A shorter deadline for parses (tests).
    pub fn set_deadline(&mut self, d: Duration) {
        self.deadline = d;
    }

    pub fn set_tab_width(&mut self, w: usize) {
        self.tab = w;
    }

    pub fn set_lang(&mut self, lang: Option<Lang>) {
        if self.lang != lang {
            self.lang = lang;
            self.clear_state();
            if lang.is_none() {
                // the helper drops the tree (and stops a parse of it)
                hlproc::forget(self.id);
            }
        }
    }

    fn clear_state(&mut self) {
        self.blocks.clear();
        self.parsed = false;
        self.unsent.clear();
        self.inflight.clear();
        self.reset = true;
        self.failed = None;
        self.queried = None;
        self.folds = None;
        self.folds_new = false;
        self.generation += 1;
    }

    /// The text changed (`edits` from `Document::ts_edits`, drained by the caller).
    pub fn edited(&mut self, edits: &[TsEdit]) {
        if self.lang.is_none() || self.failed.is_some() {
            return;
        }
        let ies: Vec<InputEdit> = edits.iter().map(to_input_edit).collect();
        let remap = Remap::plan(ies.iter());
        if remap.is_drop() {
            self.blocks.clear();
            self.queried = None;
        } else {
            for b in &mut self.blocks {
                remap.spans(&mut b.spans);
                b.range = remap.range(b.range.clone());
            }
        }
        self.unsent.extend(ies);
        self.generation += 1;
    }

    /// Everything replaced (reload, encoding change): parse again from scratch (and try again
    /// after a failure).
    pub fn reset(&mut self) {
        self.clear_state();
    }

    /// Send the newest text if it changed; call after edits and once at the start.
    pub fn sync(&mut self, rope: &Rope) {
        let Some(lang) = self.lang else { return };
        if self.failed.is_some() || (!self.reset && self.unsent.is_empty()) {
            return;
        }
        if rope.len_bytes() > MAX_HIGHLIGHT_BYTES {
            self.failed = Some("this file is too big to highlight; shown as plain text".into());
            self.blocks.clear();
            self.generation += 1;
            return;
        }
        self.seq += 1;
        let edits = std::mem::take(&mut self.unsent);
        self.inflight.push((self.seq, edits.clone()));
        let len = rope.len_bytes();
        let view = self.view.start.min(len)..self.view.end.min(len);
        hlproc::submit(JobOut {
            id: self.id,
            seq: self.seq,
            lang,
            rope: rope.clone(),
            edits,
            reset: std::mem::take(&mut self.reset),
            views: vec![view],
            tab: self.tab,
            deadline: self.deadline,
        });
    }

    fn covered(&self, r: &Range<usize>) -> bool {
        self.blocks.iter().any(|b| b.range.start <= r.start && r.end <= b.range.end)
    }

    /// Take what the helper has delivered. True when spans or folds changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Parsed { seq, blocks, folds } => {
                    self.inflight.retain(|(s, _)| *s > seq);
                    self.blocks.clear();
                    // edits made after the job that produced this still apply to it
                    let remap = Remap::plan(self.inflight.iter().flat_map(|(_, es)| es).chain(&self.unsent));
                    for (range, mut spans) in blocks {
                        if remap.is_drop() {
                            continue;
                        }
                        remap.spans(&mut spans);
                        self.blocks.push(Block { range: remap.range(range), spans, used: self.clock });
                    }
                    if let Some(f) = folds {
                        self.folds = Some(f);
                        self.folds_seq = seq;
                        self.folds_new = true;
                    }
                    self.parsed = true;
                    self.queried = None;
                    changed = true;
                    self.generation += 1;
                }
                Msg::Spans { seq, range, spans } => {
                    // only an answer from the tree of the newest parse we know
                    if !self.parsed || seq == 0 || seq < self.newest_parsed() {
                        self.queried = None;
                        continue;
                    }
                    let mut spans = spans;
                    let remap = Remap::plan(
                        self.inflight.iter().filter(|(s, _)| *s > seq).flat_map(|(_, es)| es).chain(&self.unsent),
                    );
                    if remap.is_drop() {
                        self.queried = None;
                        continue;
                    }
                    remap.spans(&mut spans);
                    let r = remap.range(range);
                    self.blocks.retain(|b| !(r.start <= b.range.start && b.range.end <= r.end));
                    self.blocks.push(Block { range: r, spans, used: self.clock });
                    if self.blocks.len() > MAX_BLOCKS {
                        if let Some(i) = self.blocks.iter().enumerate().min_by_key(|(_, b)| b.used).map(|(i, _)| i) {
                            self.blocks.remove(i);
                        }
                    }
                    self.queried = None;
                    changed = true;
                    self.generation += 1;
                }
                Msg::Failed(why) => {
                    self.failed = Some(why);
                    self.blocks.clear();
                    self.unsent.clear();
                    self.inflight.clear();
                    self.folds = None;
                    changed = true;
                    self.generation += 1;
                }
            }
        }
        // the window looked at something the spans do not cover: ask for it
        let want = self.want.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let (Some(w), Some(_)) = (want, self.lang) {
            if !self.covered(&w) && self.failed.is_none() {
                let ask = w.start.saturating_sub(PAD)..w.end.saturating_add(PAD);
                self.view = ask.clone();
                if self.parsed && self.queried.as_ref() != Some(&ask) {
                    self.queried = Some(ask.clone());
                    hlproc::query(self.id, ask);
                }
            }
        }
        changed
    }

    fn newest_parsed(&self) -> u64 {
        // jobs are answered in order: the oldest in flight is newer than the newest answered
        self.inflight.first().map(|(s, _)| s.saturating_sub(1)).unwrap_or(self.seq)
    }

    /// Have the spans arrived for this language at all?
    pub fn has_tree(&self) -> bool {
        self.parsed && self.failed.is_none()
    }

    /// Folds from the helper that match the text now, once.
    pub fn take_folds(&mut self) -> Option<Vec<Fold>> {
        if self.folds_new && self.folds_in_sync() {
            self.folds_new = false;
            return self.folds.clone();
        }
        None
    }

    pub fn folds_in_sync(&self) -> bool {
        self.folds.is_some() && self.folds_seq == self.seq && self.unsent.is_empty() && !self.reset
    }

    /// For worker threads (the minimap): blocking span queries against this document's tree.
    pub fn query_handle(&self) -> Option<SpanQuery> {
        (self.lang.is_some() && self.has_tree()).then_some(SpanQuery { id: self.id })
    }

    /// Captures in `bytes`, in document order, from what has arrived (never waits). A range the
    /// spans do not reach is asked for; until it comes the part that is known is returned.
    pub fn spans(&self, rope: &Rope, bytes: Range<usize>) -> Vec<Span> {
        if self.lang.is_none() || !self.has_tree() {
            // (the first parse is on its way: the view it should colour)
            *self.want.lock().unwrap_or_else(|e| e.into_inner()) = Some(bytes);
            return vec![];
        }
        let end = bytes.end.min(rope.len_bytes());
        let r = bytes.start.min(end)..end;
        *self.want.lock().unwrap_or_else(|e| e.into_inner()) = Some(r.clone());
        let mut out: Vec<Span> = vec![];
        for b in &self.blocks {
            if b.range.end <= r.start || b.range.start >= r.end {
                continue;
            }
            out.extend(b.spans.iter().filter(|s| s.end > r.start && s.start < r.end).copied());
            if b.range.start <= r.start && r.end <= b.range.end {
                break; // one block covers it all
            }
        }
        out.sort_by_key(|s| (s.start, s.end));
        out.dedup();
        out
    }
}

/// Highlight a few lines through the helper process and look at the result: what `--self-test` runs, so
/// that a package or an update whose highlighting does not work fails it.
pub fn self_check(timeout: Duration) -> Result<(), String> {
    let text = Rope::from_str("fn main() { let x = 1; }\n");
    let mut h = Highlighter::new(|| {});
    h.set_lang(Some(Lang::Rust));
    h.sync(&text);
    let start = std::time::Instant::now();
    loop {
        h.poll();
        if let Some(why) = h.failed() {
            return Err(format!("highlighting does not work: {why}"));
        }
        if h.has_tree() && h.spans(&text, 0..2).iter().any(|s| s.class == Class::Keyword) {
            return Ok(());
        }
        if start.elapsed() > timeout {
            return Err("highlighting does not work: no answer from the helper".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub class: Class,
}

struct RopeText<'a>(&'a Rope);

impl<'a> TextProvider<&'a [u8]> for RopeText<'a> {
    type I = std::iter::Map<ropey::iter::Chunks<'a>, fn(&'a str) -> &'a [u8]>;
    fn text(&mut self, node: tree_sitter::Node) -> Self::I {
        let r = node.byte_range();
        let end = r.end.min(self.0.len_bytes());
        let start = r.start.min(end);
        self.0.byte_slice(start..end).chunks().map((|s: &'a str| s.as_bytes()) as fn(&'a str) -> &'a [u8])
    }
}

const MAX_CAPTURES: usize = 200_000;

pub fn spans(lang: Lang, tree: &Tree, rope: &Rope, bytes: Range<usize>) -> Vec<Span> {
    let d = data(lang);
    let Some(q) = d.query.as_ref() else { return vec![] };
    let mut cur = QueryCursor::new();
    cur.set_byte_range(bytes.start..bytes.end.min(rope.len_bytes()));
    let mut out = vec![];
    let mut caps = cur.captures(q, tree.root_node(), RopeText(rope));
    while let Some((m, i)) = caps.next() {
        let c = m.captures()[*i];
        if let Some(Some(class)) = d.classes.get(c.index as usize) {
            let r = c.node.byte_range();
            out.push(Span { start: r.start, end: r.end, class: *class });
            if out.len() >= MAX_CAPTURES {
                break;
            }
        }
    }
    out
}

/// Parse a whole text in this process (tests only: the editor never does).
pub fn parse_now(lang: Lang, rope: &Rope) -> Option<Tree> {
    let mut p = Parser::new();
    p.set_language(&data(lang).language).ok()?;
    let mut cb = |byte: usize, _: Point| -> &[u8] {
        if byte >= rope.len_bytes() {
            return &[];
        }
        let (chunk, start, _, _) = rope.chunk_at_byte(byte);
        &chunk.as_bytes()[byte - start..]
    };
    p.parse_with_options(&mut cb, None, None)
}

/// The class of every char of `line` between columns `cols`, from the spans of the view.
pub fn classes_for_line(rope: &Rope, spans: &[Span], line: usize, cols: Range<usize>) -> Vec<Class> {
    let n = cols.end.saturating_sub(cols.start);
    let mut out = vec![Class::Plain; n];
    if n == 0 || spans.is_empty() {
        return out;
    }
    let ls = rope.line_to_char(line);
    let nc = rope.len_chars();
    let (a, b) = (rope.char_to_byte((ls + cols.start).min(nc)), rope.char_to_byte((ls + cols.end).min(nc)));
    let nb = rope.len_bytes();
    // spans are ordered by start; those that began before this line can still cover it
    for s in spans {
        if s.start >= b {
            break;
        }
        if s.end <= a {
            continue;
        }
        let from = rope.byte_to_char(s.start.max(a).min(nb)).saturating_sub(ls);
        let to = rope.byte_to_char(s.end.min(b).min(nb)).saturating_sub(ls);
        for c in from.max(cols.start)..to.min(cols.end) {
            out[c - cols.start] = s.class;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Document;
    use std::time::{Duration, Instant};

    fn class_of(src: &str, lang: Lang, needle: &str) -> Class {
        let rope = Rope::from_str(src);
        let t = parse_now(lang, &rope).unwrap();
        let sp = spans(lang, &t, &rope, 0..rope.len_bytes());
        let at = src.find(needle).unwrap();
        sp.iter().rev().find(|s| s.start <= at && at < s.end).map(|s| s.class).unwrap_or(Class::Plain)
    }

    #[test]
    fn colours_the_basics() {
        assert_eq!(class_of("fn main() { let x = 1; }", Lang::Rust, "fn"), Class::Keyword);
        assert_ne!(class_of("fn main() { let x = 1; }", Lang::Rust, "1"), Class::Plain);
        assert_eq!(class_of("// hi\nfn a(){}", Lang::Rust, "hi"), Class::Comment);
        assert_eq!(class_of("def f():\n    return 'a'", Lang::Python, "'a'"), Class::String);
        assert_eq!(class_of("{\"k\": 12}", Lang::Json, "12"), Class::Number);
        assert_ne!(class_of("a = true # c", Lang::Toml, "true"), Class::Plain);
    }

    #[test]
    fn every_language_highlights_something() {
        let samples: [(Lang, &str); 18] = [
            (Lang::Rust, "pub fn f(a: u32) -> String { \"s\".into() }"),
            (Lang::Python, "import os\nclass A:\n  def f(self): return 1"),
            (Lang::JavaScript, "const f = (a) => { return `x${a}`; };"),
            (Lang::TypeScript, "interface A { x: number }\nlet a: A = { x: 1 };"),
            (Lang::Tsx, "const A = () => <div className=\"a\">hi</div>;"),
            (Lang::C, "#include <stdio.h>\nint main(void) { return 0; }"),
            (Lang::Cpp, "#include <vector>\nclass A { public: int f() const; };"),
            (Lang::Java, "public class A { public static void main(String[] a) { } }"),
            (Lang::Go, "package main\nfunc main() { x := 1 }"),
            (Lang::Bash, "if [ -f x ]; then echo \"$HOME\"; fi"),
            (Lang::Json, "{\"a\": [1, true, null, \"s\"]}"),
            (Lang::Yaml, "a:\n  - b\n  - 'c'\nk: 12"),
            (Lang::Toml, "[package]\nname = \"x\"\nn = 1"),
            (Lang::Markdown, "# Title\n\nsome *text* and `code`\n\n- item\n"),
            (Lang::Html, "<!doctype html><html><body class=\"a\">x</body></html>"),
            (Lang::Css, "a.b > c { color: #fff; margin: 0 }"),
            (Lang::Sql, "SELECT a, count(*) FROM t WHERE b = 'x' GROUP BY a;"),
            (Lang::Xml, "<?xml version=\"1.0\"?><a b=\"c\"><d>e</d></a>"),
        ];
        for (l, src) in samples {
            let rope = Rope::from_str(src);
            let t = parse_now(l, &rope).unwrap_or_else(|| panic!("{} parses", l.name()));
            let sp = spans(l, &t, &rope, 0..rope.len_bytes());
            assert!(!sp.is_empty(), "{}: no spans", l.name());
        }
    }

    #[test]
    fn the_other_languages_highlight_something_too() {
        let samples: &[(Lang, &str)] = &[
            (Lang::CSharp, "using System;\nclass A { public static void Main() { int x = 1; } }"),
            (Lang::Cmake, "cmake_minimum_required(VERSION 3.10)\nproject(x)\nadd_executable(x main.c)"),
            (Lang::Dart, "void main() { var x = 1; print('hi $x'); }"),
            (Lang::Diff, "--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-old\n+new\n"),
            (Lang::Elixir, "defmodule A do\n  def f(x), do: x + 1\nend"),
            (Lang::Erb, "<p><%= name %></p>"),
            (Lang::Erlang, "-module(a).\nf(X) -> X + 1."),
            (Lang::Fortran, "program p\n  integer :: i\n  i = 1\nend program p"),
            (Lang::Haskell, "module A where\nf :: Int -> Int\nf x = x + 1"),
            (Lang::Ini, "[core]\nname = value\n; comment"),
            (Lang::Lua, "local function f(a) return a + 1 end"),
            (Lang::Make, "all: x\n\tcc -o x x.c\n.PHONY: all"),
            (Lang::Nix, "{ pkgs }: let x = 1; in pkgs.hello"),
            (Lang::ObjC, "@interface A : NSObject\n- (void)f;\n@end"),
            (Lang::OCaml, "let f x = x + 1\nlet () = print_endline \"hi\""),
            (Lang::Php, "<?php\nfunction f($a) { return $a + 1; }"),
            (Lang::PowerShell, "function F { param($a) Write-Host \"hi $a\" }"),
            (Lang::Proto, "syntax = \"proto3\";\nmessage A { int32 x = 1; }"),
            (Lang::R, "f <- function(x) { x + 1 }\nprint(\"a\")"),
            (Lang::Ruby, "class A\n  def f(x)\n    x + 1\n  end\nend"),
            (Lang::Scala, "object A { def f(x: Int): Int = x + 1 }"),
            (Lang::Swift, "func f(x: Int) -> Int { return x + 1 }"),
            (Lang::Zig, "const std = @import(\"std\");\npub fn main() void {}"),
            (Lang::Julia, "function f(x)\n    return x + 1\nend"),
            (Lang::D, "import std.stdio;\nvoid main() { writeln(\"hi\"); }"),
            (Lang::Glsl, "#version 330\nvoid main() { gl_Position = vec4(0.0); }"),
            (Lang::Nginx, "server {\n  listen 80;\n  server_name example.com;\n}"),
            (Lang::Gleam, "pub fn main() { io.println(\"hi\") }"),
            (Lang::Odin, "package main\nmain :: proc() { x := 1 }"),
            (Lang::Elm, "module A exposing (f)\nf x = x + 1"),
            (Lang::Jsonnet, "local a = 1; { b: a, c: 'x' }"),
            (Lang::Typst, "= Title\n#let x = 1\nSome *bold* text"),
            (Lang::Vhdl, "entity e is port (a : in bit); end entity e;"),
            (Lang::Pascal, "program P;\nbegin\n  writeln('hi');\nend."),
        ];
        let mut bad = vec![];
        for (l, src) in samples {
            let rope = Rope::from_str(src);
            match parse_now(*l, &rope) {
                None => bad.push(format!("{}: no parse", l.name())),
                Some(t) => {
                    if spans(*l, &t, &rope, 0..rope.len_bytes()).is_empty() {
                        bad.push(format!("{}: no spans", l.name()));
                    }
                }
            }
        }
        // every language has a sample (the 18 above and these)
        assert_eq!(samples.len() + 18, Lang::ALL.len());
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn worker_parses_and_follows_edits() {
        let mut d = Document::from_str("fn a() {}\nfn b() {}\n");
        let mut h = Highlighter::new(|| {});
        h.set_lang(Some(Lang::Rust));
        h.sync(&d.rope);
        let wait = |h: &mut Highlighter| {
            let t = Instant::now();
            while !h.poll() {
                assert!(t.elapsed() < Duration::from_secs(10), "no parse");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        wait(&mut h);
        d.ts_edits.clear();
        d.sels = vec![crate::doc::Sel::caret(0)];
        d.insert_text("// hello\n");
        h.edited(&d.ts_edits);
        // before the new parse arrives the old tree is shifted: no panic, sane spans
        let sp = h.spans(&d.rope, 0..d.rope.len_bytes());
        assert!(sp.iter().all(|s| s.end <= d.rope.len_bytes() + 64));
        h.sync(&d.rope);
        wait(&mut h);
        let sp = h.spans(&d.rope, 0..d.rope.len_bytes());
        assert!(sp.iter().any(|s| s.class == Class::Comment && s.start == 0));
    }

    fn naive(p: usize, es: &[InputEdit]) -> usize {
        es.iter().fold(p, map_byte)
    }

    #[test]
    fn batch_remap_equals_the_edit_by_edit_remap() {
        // monotone batches (ascending and descending, with deletes, inserts and replaces)
        let mut seed = 12345u64;
        let mut rnd = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % n.max(1)
        };
        for round in 0..200 {
            let k = 9 + rnd(60);
            let mut starts: Vec<(usize, usize, usize)> = vec![];
            let mut at = 0;
            for _ in 0..k {
                at += 1 + rnd(20);
                let old = rnd(6);
                starts.push((at, at + old, rnd(8)));
                at += old;
            }
            let mut es = vec![];
            if round % 2 == 0 {
                let mut delta: isize = 0;
                for &(a, b, n) in &starts {
                    let s = (a as isize + delta) as usize;
                    es.push(InputEdit {
                        start_byte: s,
                        old_end_byte: s + (b - a),
                        new_end_byte: s + n,
                        start_position: Point { row: 0, column: s },
                        old_end_position: Point { row: 0, column: s },
                        new_end_position: Point { row: 0, column: s },
                    });
                    delta += n as isize - (b - a) as isize;
                }
            } else {
                for &(a, b, n) in starts.iter().rev() {
                    es.push(InputEdit {
                        start_byte: a,
                        old_end_byte: b,
                        new_end_byte: a + n,
                        start_position: Point { row: 0, column: a },
                        old_end_position: Point { row: 0, column: a },
                        new_end_position: Point { row: 0, column: a },
                    });
                }
            }
            let plan = Remap::plan(es.iter());
            assert!(matches!(plan, Remap::Hunks(_)), "round {round} is monotone");
            for p in 0..at + 10 {
                assert_eq!(plan.map(p), naive(p, &es), "round {round}, position {p}");
            }
        }
    }

    #[test]
    fn two_edits_at_one_start_are_not_planned_but_dropped() {
        let e = |s: usize, o: usize, n: usize| InputEdit {
            start_byte: s,
            old_end_byte: o,
            new_end_byte: n,
            start_position: Point { row: 0, column: s },
            old_end_position: Point { row: 0, column: o },
            new_end_position: Point { row: 0, column: n },
        };
        // nine descending edits; the last two share the start 0 (an empty insert and a range edit)
        let mut es: Vec<InputEdit> = (1..=7).rev().map(|i| e(i * 20, i * 20 + 2, i * 20 + 1)).collect();
        es.push(e(0, 5, 3));
        es.push(e(0, 0, 4));
        assert!(matches!(Remap::plan(es.iter()), Remap::Drop));
    }

    /// The reviewer's N3: 20 000 carets typing on a 3 000-line file froze the window for 2.4 s.
    /// This thread's CPU time; the wall clock where there is no such clock.
    #[allow(unsafe_code)]
    fn work_clock() -> Duration {
        #[cfg(unix)]
        {
            // SAFETY: fills the timespec given.
            let mut t: libc::timespec = unsafe { std::mem::zeroed() };
            if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) } == 0 {
                return Duration::new(t.tv_sec as u64, t.tv_nsec as u32);
            }
        }
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        START.get_or_init(Instant::now).elapsed()
    }

    #[test]
    fn twenty_thousand_edits_remap_within_the_frame_budget() {
        let src = "fn main() { let x = 1; println!(\"hi {}\", x); } // c\n".repeat(3000);
        let mut d = Document::from_str(&src);
        let mut h = Highlighter::new(|| {});
        h.set_lang(Some(Lang::Rust));
        h.sync(&d.rope);
        let t0 = Instant::now();
        while !h.has_tree() && t0.elapsed() < Duration::from_secs(20) {
            h.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(h.has_tree());
        let n = d.rope.len_chars() / 8;
        assert!(h.spans(&d.rope, 0..d.rope.len_bytes()).len() > 20_000);
        d.set_sels((0..20_000).map(|i| crate::doc::Sel::caret(i * 7)).collect());
        d.ts_edits.clear();
        d.insert_text("xx");
        assert!(d.ts_edits.len() >= 20_000, "{} edits ({n})", d.ts_edits.len());
        let mut best = Duration::MAX;
        for _ in 0..3 {
            let mut hh = Highlighter::new(|| {});
            hh.set_lang(Some(Lang::Rust));
            hh.sync(&Rope::from_str(&src));
            let t = Instant::now();
            while !hh.has_tree() && t.elapsed() < Duration::from_secs(20) {
                hh.poll();
                std::thread::sleep(Duration::from_millis(5));
            }
            let _ = hh.spans(&Rope::from_str(&src), 0..90_000);
            // (the work itself, not the waiting for a CPU on a busy machine: `edited` never blocks)
            let t = work_clock();
            hh.edited(&d.ts_edits);
            best = best.min(work_clock().saturating_sub(t));
        }
        assert!(best < Duration::from_millis(50), "edited() took {best:?} for {} edits", d.ts_edits.len());
    }

    #[test]
    fn classes_per_line_cover_multiline_spans() {
        let src = "/* a\n b */ fn x() {}";
        let rope = Rope::from_str(src);
        let t = parse_now(Lang::Rust, &rope).unwrap();
        let sp = spans(Lang::Rust, &t, &rope, 0..rope.len_bytes());
        let l1 = classes_for_line(&rope, &sp, 1, 0..12);
        assert_eq!(l1[1], Class::Comment);
        assert_eq!(l1[7], Class::Keyword);
    }
}

/// Why highlighting is off (the helper's reasons come as English text; this sorts them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailKind {
    TooBig,
    TooSlow,
    CannotRead,
    Unavailable,
    Stopped,
}

impl FailKind {
    pub fn of(reason: &str) -> FailKind {
        if reason.contains("too big") {
            FailKind::TooBig
        } else if reason.contains("too long") {
            FailKind::TooSlow
        } else if reason.contains("cannot read") {
            FailKind::CannotRead
        } else if reason.contains("not available") {
            FailKind::Unavailable
        } else {
            FailKind::Stopped
        }
    }
}

#[cfg(test)]
mod fail_kind_tests {
    use super::FailKind;

    #[test]
    fn the_helpers_reasons_are_sorted() {
        assert_eq!(FailKind::of("this file is too big to highlight; shown as plain text"), FailKind::TooBig);
        assert_eq!(FailKind::of("this file takes too long to highlight; shown as plain text"), FailKind::TooSlow);
        assert_eq!(FailKind::of("this file took the highlighter too long"), FailKind::TooSlow);
        assert_eq!(FailKind::of("the syntax highlighter cannot read this file"), FailKind::CannotRead);
        assert_eq!(FailKind::of("syntax highlighting is not available (x)"), FailKind::Unavailable);
        assert_eq!(FailKind::of("the highlighter helper stopped (signal)"), FailKind::Stopped);
    }
}
