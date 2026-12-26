//! Syntax highlighting: tree-sitter parses on a worker thread (incrementally,
//! the newest text wins, an obsolete parse is abandoned); the window asks the
//! finished tree for the captures of just the lines it shows.

use std::collections::HashMap;
use std::ops::{ControlFlow, Range};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use ropey::Rope;
use tree_sitter::{InputEdit, ParseOptions, Parser, Point, QueryCursor, StreamingIterator, TextProvider, Tree};

use crate::doc::TsEdit;
use crate::lang::{Class, Lang, data};

/// Bigger texts are not parsed (the colours would arrive too late to matter).
pub const MAX_HIGHLIGHT_BYTES: usize = 48 << 20;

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

pub struct Parsed {
    pub tree: Option<Tree>,
    pub job: u64,
}

struct Job {
    id: u64,
    seq: u64,
    lang: Lang,
    rope: Rope,
    edits: Vec<InputEdit>,
    /// Parse from scratch (a new language or text replaced as a whole).
    reset: bool,
    latest: Arc<AtomicU64>,
    out: Sender<Parsed>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

struct Shared {
    pending: Mutex<HashMap<u64, Job>>,
    cv: Condvar,
}

fn shared() -> &'static Arc<Shared> {
    static S: OnceLock<Arc<Shared>> = OnceLock::new();
    S.get_or_init(|| {
        let s = Arc::new(Shared { pending: Mutex::new(HashMap::new()), cv: Condvar::new() });
        let w = s.clone();
        std::thread::Builder::new().name("axn-highlight".into()).spawn(move || worker(w)).expect("highlight thread");
        s
    })
}

struct DocState {
    parser: Parser,
    lang: Lang,
    tree: Option<Tree>,
}

fn worker(s: Arc<Shared>) {
    let mut docs: HashMap<u64, DocState> = HashMap::new();
    loop {
        let job = {
            let mut p = s.pending.lock().unwrap();
            loop {
                if let Some(&id) = p.keys().next() {
                    break p.remove(&id).unwrap();
                }
                p = s.cv.wait(p).unwrap();
            }
        };
        let st = docs.entry(job.id).or_insert_with(|| DocState { parser: Parser::new(), lang: job.lang, tree: None });
        if st.lang != job.lang || job.reset || st.tree.is_none() {
            st.lang = job.lang;
            st.tree = None;
            if st.parser.set_language(&data(job.lang).language).is_err() {
                continue;
            }
        } else if let Some(t) = st.tree.as_mut() {
            for e in &job.edits {
                t.edit(e);
            }
        }
        let rope = &job.rope;
        let mut cb = |byte: usize, _p: Point| -> &[u8] {
            if byte >= rope.len_bytes() {
                return &[];
            }
            let (chunk, start, _, _) = rope.chunk_at_byte(byte);
            &chunk.as_bytes()[byte - start..]
        };
        let latest = job.latest.clone();
        let seq = job.seq;
        let mut progress = move |_: &tree_sitter::ParseState| {
            if latest.load(Ordering::Relaxed) != seq { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
        };
        let opts = ParseOptions::new().progress_callback(&mut progress);
        let t = st.parser.parse_with_options(&mut cb, st.tree.as_ref(), Some(opts));
        match t {
            Some(t) => {
                st.tree = Some(t.clone());
                let _ = job.out.send(Parsed { tree: Some(t), job: job.seq });
                (job.wake)();
            }
            None => {
                // abandoned for a newer text: the half-edited old tree stays the base of the next job
                st.parser.reset();
            }
        }
        if docs.len() > 256 {
            // (closed documents never tell us: keep the table bounded)
            docs.retain(|k, _| *k == job.id);
        }
    }
}

/// One document's side of the highlighter.
pub struct Highlighter {
    id: u64,
    lang: Option<Lang>,
    seq: u64,
    latest: Arc<AtomicU64>,
    rx: Receiver<Parsed>,
    tx: Sender<Parsed>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// The tree to draw from, with the edits made after it was parsed applied.
    tree: Option<Tree>,
    /// Edits since the last job was sent.
    unsent: Vec<InputEdit>,
    /// Edits sent in jobs not yet answered, oldest first, by job number.
    inflight: Vec<(u64, Vec<InputEdit>)>,
    reset: bool,
    /// Changes whenever what a span query would return may have changed.
    pub generation: u64,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Highlighter {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Highlighter {
        let (tx, rx) = channel();
        Highlighter {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            lang: None,
            seq: 0,
            latest: Arc::new(AtomicU64::new(0)),
            rx,
            tx,
            wake: Arc::new(wake),
            tree: None,
            unsent: vec![],
            inflight: vec![],
            reset: true,
            generation: 0,
        }
    }

    pub fn lang(&self) -> Option<Lang> {
        self.lang
    }

    pub fn set_lang(&mut self, lang: Option<Lang>) {
        if self.lang != lang {
            self.lang = lang;
            self.tree = None;
            self.unsent.clear();
            self.inflight.clear();
            self.reset = true;
            self.generation += 1;
            if lang.is_none() {
                self.seq += 1;
                self.latest.store(self.seq, Ordering::Relaxed);
            }
        }
    }

    /// The text changed (`edits` from `Document::ts_edits`, drained by the caller).
    pub fn edited(&mut self, edits: &[TsEdit]) {
        if self.lang.is_none() {
            return;
        }
        for e in edits {
            let ie = to_input_edit(e);
            if let Some(t) = self.tree.as_mut() {
                t.edit(&ie);
            }
            self.unsent.push(ie);
        }
        self.generation += 1;
    }

    /// Everything replaced (reload, encoding change): parse again from scratch.
    pub fn reset(&mut self) {
        self.tree = None;
        self.unsent.clear();
        self.inflight.clear();
        self.reset = true;
        self.generation += 1;
    }

    /// Send the newest text if it changed; call after edits and once at the start.
    pub fn sync(&mut self, rope: &Rope) {
        let Some(lang) = self.lang else { return };
        if !self.reset && self.unsent.is_empty() {
            return;
        }
        if rope.len_bytes() > MAX_HIGHLIGHT_BYTES {
            return;
        }
        self.seq += 1;
        self.latest.store(self.seq, Ordering::Relaxed);
        let edits = std::mem::take(&mut self.unsent);
        self.inflight.push((self.seq, edits.clone()));
        let job = Job {
            id: self.id,
            seq: self.seq,
            lang,
            rope: rope.clone(),
            edits,
            reset: std::mem::take(&mut self.reset),
            latest: self.latest.clone(),
            out: self.tx.clone(),
            wake: self.wake.clone(),
        };
        let s = shared();
        let mut p = s.pending.lock().unwrap();
        match p.remove(&self.id) {
            // not yet taken: this job replaces it, and carries its edits too
            Some(mut old) => {
                let mut e = std::mem::take(&mut old.edits);
                e.extend(job.edits.iter().copied());
                p.insert(self.id, Job { edits: e, reset: job.reset || old.reset, ..job });
            }
            None => {
                p.insert(self.id, job);
            }
        }
        s.cv.notify_one();
    }

    /// Take finished parses. True when the tree changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(p) = self.rx.try_recv() {
            if let Some(t) = p.tree {
                // edits made after the job that produced this tree still apply to it
                let mut tree = t;
                self.inflight.retain(|(s, _)| *s > p.job);
                for (_, es) in &self.inflight {
                    for e in es {
                        tree.edit(e);
                    }
                }
                for e in &self.unsent {
                    tree.edit(e);
                }
                self.tree = Some(tree);
                changed = true;
                self.generation += 1;
            }
        }
        changed
    }

    pub fn has_tree(&self) -> bool {
        self.tree.is_some()
    }

    pub fn tree(&self) -> Option<&Tree> {
        self.tree.as_ref()
    }

    /// Captures in `bytes`, in document order.
    pub fn spans(&self, rope: &Rope, bytes: Range<usize>) -> Vec<Span> {
        match (self.lang, &self.tree) {
            (Some(l), Some(t)) => spans(l, t, rope, bytes),
            _ => vec![],
        }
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

/// Parse a whole text now (tests, tools): the tree.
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
    let (a, b) = (rope.char_to_byte(ls + cols.start), rope.char_to_byte((ls + cols.end).min(rope.len_chars())));
    // spans are ordered by start; those that began before this line can still cover it
    for s in spans {
        if s.start >= b {
            break;
        }
        if s.end <= a {
            continue;
        }
        let from = rope.byte_to_char(s.start.max(a)) - ls;
        let to = rope.byte_to_char(s.end.min(b)) - ls;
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
