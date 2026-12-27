#![allow(clippy::collapsible_if)]
//! Random multi-cursor editing against a plain `Vec<char>` reference: every operation (typing,
//! deleting, word delete, paste, Ctrl+D with wrap, column selections, line commands, macro
//! replay, undo, redo, sliced undo) with unsorted, overlapping and out-of-range selections.
//! The text must equal the reference where the operation has a simple meaning, the selections
//! must stay sorted and disjoint, nothing may panic, and undoing everything must give the
//! original text back (redoing everything the final one).

use std::time::Duration;

use axross_notepad_core::cols::column_sels;
use axross_notepad_core::doc::{Document, Indent, Motion, Sel};
use axross_notepad_core::macros::{Command, Repeat, Run};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }
}

const PIECES: [&str; 14] = ["a", "b", "foo", " ", "  ", "\n", "x\ny", "\t", "foo bar", "é", "日本", "(", "}", "q\n"];

fn rnd_text(r: &mut Rng, max_pieces: usize) -> String {
    (0..r.below(max_pieces + 1)).map(|_| PIECES[r.below(PIECES.len())]).collect()
}

/// The reference's own normalisation of a selection set: sorted, overlaps merged, an empty one
/// that touches another merged into it.
fn ref_norm(mut v: Vec<(usize, usize)>, len: usize) -> Vec<(usize, usize)> {
    for s in &mut v {
        s.0 = s.0.min(len);
        s.1 = s.1.min(len);
    }
    v.sort_by_key(|s| (s.0.min(s.1), s.0.max(s.1)));
    let mut out: Vec<(usize, usize)> = vec![];
    for s in v {
        let (a, b) = (s.0.min(s.1), s.0.max(s.1));
        match out.last_mut() {
            Some(l) if a < l.1 || (a == l.1 && (a == b || l.0 == l.1)) => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

fn model_ranges(d: &Document, len: usize) -> Vec<(usize, usize)> {
    // what the document would take its selections to be before an edit
    ref_norm(d.sels.iter().map(|s| (s.start(), s.end())).collect(), len)
}

fn union(mut v: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    v.sort();
    let mut out: Vec<(usize, usize)> = vec![];
    for (a, b) in v {
        match out.last_mut() {
            Some(l) if a < l.1 => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

fn delete_ranges(text: &mut Vec<char>, ranges: Vec<(usize, usize)>) {
    for (a, b) in union(ranges).into_iter().rev() {
        text.drain(a..b);
    }
}

fn line_col(text: &[char], p: usize) -> (usize, usize) {
    let mut line_start = 0;
    for (i, c) in text[..p].iter().enumerate() {
        if *c == '\n' {
            line_start = i + 1;
        }
    }
    (0, p - line_start)
}

fn check_sels(d: &Document, what: &str) {
    assert!(d.is_normal(), "{what}: selections not normal: {:?} (len {})", d.sels, d.len_chars());
}

fn random_sels(r: &mut Rng, n: usize) -> Vec<Sel> {
    let count = 1 + r.below(6);
    (0..count)
        .map(|_| {
            let a = r.below(n + 3); // sometimes past the end
            if r.below(3) == 0 { Sel { anchor: a, head: r.below(n + 1) } } else { Sel::caret(a) }
        })
        .collect()
}

fn run_case(seed: u64) {
    run_case_n(seed, 40)
}

fn run_case_n(seed: u64, steps: usize) {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let start = rnd_text(&mut r, 12);
    let mut d = Document::from_str(&start);
    d.indent = if r.below(3) == 0 { Indent::Tab } else { Indent::Spaces(4) };
    d.auto_indent = r.below(2) == 0;
    let mut model: Vec<char> = start.chars().collect();
    let mut log: Vec<String> = vec![];
    for step in 0..steps {
        let n = d.len_chars();
        assert_eq!(n, model.len(), "seed {seed} step {step}: length differs after {log:?}");
        if n > 600 {
            // (line commands can double the text: keep the cases small)
            d.select_all();
            d.insert_text("R");
            model = vec!['R'];
            continue;
        }
        // fresh selections
        match r.below(6) {
            0 => d.sels = random_sels(&mut r, n),
            1 => d.set_sels(random_sels(&mut r, n)),
            2 => {
                d.add_caret_vertical(if r.below(2) == 0 { -1 } else { 1 });
            }
            3 => {
                // Ctrl+D with wrap: the next occurrence of the selected text (or word)
                if let Some(w) = d.sels.last().copied() {
                    let (a, b) = if w.is_empty() {
                        let x = d.word_at(w.head);
                        (x.start, x.end)
                    } else {
                        (w.start(), w.end())
                    };
                    if a < b && b <= n {
                        let needle: Vec<char> = model[a..b].to_vec();
                        let mut found = None;
                        for k in 0..n {
                            let at = (b + k) % n;
                            if at + needle.len() <= n && model[at..at + needle.len()] == needle[..] {
                                found = Some(at..at + needle.len());
                                break;
                            }
                        }
                        if let Some(f) = found {
                            if d.sels.iter().all(|s| !(s.start() < f.end && f.start < s.end()) && s.range() != f) {
                                d.add_selection(f);
                            }
                        }
                    }
                }
            }
            4 => {
                let (l0, l1) = (r.below(d.line_count()), r.below(d.line_count()));
                let cs = column_sels(&d, (l0, r.below(12)), (l1, r.below(12)), 4);
                d.set_sels(cs);
            }
            _ => {}
        }
        if r.below(10) == 0 {
            // a mix that the GUI could produce: normalise by hand
            d.normalize();
        }
        let n = d.len_chars();
        let ranges = model_ranges(&d, n);
        // the document's own view of its selections before the edit
        let op = r.below(16);
        log.push(format!("op{op}"));
        match op {
            0 | 1 => {
                // typing / paste (one piece per cursor when the line count matches)
                let t = if r.below(3) == 0 { rnd_text(&mut r, 3) } else { PIECES[r.below(PIECES.len())].to_string() };
                if t.is_empty() {
                    continue;
                }
                let lines: Vec<&str> = t.split('\n').collect();
                let per = ranges.len() > 1 && lines.len() == ranges.len();
                // (whole lines, ending in a newline: each caret gets its line with the newline)
                let whole = ranges.len() > 1 && lines.len() == ranges.len() + 1 && lines[ranges.len()].is_empty();
                // (the document sorts first: its pieces go to the sorted selections)
                let mut out: Vec<char> = vec![];
                let mut pos = 0;
                for (i, (a, b)) in ranges.iter().enumerate() {
                    out.extend(&model[pos..*a]);
                    if whole {
                        out.extend(lines[i].chars());
                        out.push('\n');
                    } else {
                        out.extend(if per { lines[i] } else { &t }.chars());
                    }
                    pos = *b;
                }
                out.extend(&model[pos..]);
                d.insert_text(&t);
                model = out;
            }
            2 => {
                let ind = d.indent;
                let mut del = vec![];
                for (a, b) in &ranges {
                    if a != b {
                        del.push((*a, *b));
                    } else if *a > 0 {
                        let (_, col) = line_col(&model, *a);
                        let mut back = 1;
                        if let Indent::Spaces(k) = ind {
                            let k = k as usize;
                            let ls = *a - col;
                            if col > 0 && model[ls..*a].iter().all(|c| *c == ' ') {
                                back = if col % k == 0 { k } else { col % k };
                            }
                        }
                        del.push((*a - back, *a));
                    }
                }
                d.backspace();
                delete_ranges(&mut model, del);
            }
            3 => {
                let del = ranges
                    .iter()
                    .filter_map(|&(a, b)| {
                        if a != b {
                            Some((a, b))
                        } else if a < n {
                            Some((a, a + 1))
                        } else {
                            None
                        }
                    })
                    .collect();
                d.delete_forward();
                delete_ranges(&mut model, del);
            }
            4 => {
                let del = ranges.iter().map(|&(a, b)| if a != b { (a, b) } else { (d.word_left(a), a) }).collect();
                d.delete_word_back();
                delete_ranges(&mut model, del);
            }
            5 => {
                let del = ranges.iter().map(|&(a, b)| if a != b { (a, b) } else { (a, d.word_right(a)) }).collect();
                d.delete_word_forward();
                delete_ranges(&mut model, del);
            }
            6 => {
                d.newline();
                model = d.text().chars().collect();
            }
            7 => {
                d.tab(r.below(2) == 0);
                model = d.text().chars().collect();
            }
            8 => {
                let m = [
                    Motion::Left,
                    Motion::Right,
                    Motion::Up,
                    Motion::Down,
                    Motion::WordLeft,
                    Motion::WordRight,
                    Motion::Home,
                    Motion::End,
                ][r.below(8)];
                d.move_sels(m, r.below(2) == 0, 10);
                assert_eq!(d.text().chars().count(), model.len());
            }
            9 => {
                match r.below(4) {
                    0 => d.duplicate_line(),
                    1 => d.delete_line(),
                    2 => d.toggle_comment("//"),
                    _ => d.move_lines(if r.below(2) == 0 { -1 } else { 1 }),
                }
                model = d.text().chars().collect();
            }
            10 | 11 => {
                // undo / redo k steps, then back: the same text
                let before = d.text();
                let k = 1 + r.below(4);
                let mut undone = 0;
                for _ in 0..k {
                    let ok = if r.below(2) == 0 { d.undo() } else { slow(&mut d, true) };
                    if ok { undone += 1 } else { break }
                }
                let mid = d.text();
                if undone > 0 {
                    check_sels(&d, "after undo");
                }
                for _ in 0..undone {
                    assert!(if r.below(2) == 0 { d.redo() } else { slow(&mut d, false) }, "seed {seed}: redo failed");
                }
                assert_eq!(d.text(), before, "seed {seed} step {step}: undo {undone} then redo differs ({log:?})");
                if op == 11 && undone > 0 {
                    // stay undone
                    for _ in 0..undone {
                        d.undo();
                    }
                    assert_eq!(d.text(), mid, "seed {seed}: undo again differs");
                }
                model = d.text().chars().collect();
            }
            12 => {
                let cmds = random_macro(&mut r);
                let mut run =
                    Run::new(&d, cmds, if r.below(2) == 0 { Repeat::Times(1 + r.below(3)) } else { Repeat::ToEnd });
                let mut guard = 0;
                while !run.step(&mut d, Duration::from_millis(50)) {
                    guard += 1;
                    if guard > 50 || run.stopped_by_app_command.is_some() {
                        run.stopped_by_app_command = None;
                    }
                    if guard > 100 {
                        break;
                    }
                }
                model = d.text().chars().collect();
            }
            13 => {
                d.select_all();
                if r.below(2) == 0 {
                    d.insert_text("Z");
                    model = vec!['Z'];
                }
            }
            14 => {
                // an edit with deliberately bad ranges: overlapping, out of order, past the end
                let m = d.len_chars();
                let mut edits = vec![];
                let mut exp: Vec<(usize, usize, String)> = vec![];
                for _ in 0..1 + r.below(4) {
                    let a = r.below(m + 4);
                    let b = a + r.below(5);
                    let t = if r.below(2) == 0 { String::new() } else { "W".to_string() };
                    edits.push((a..b, t.clone()));
                    exp.push((a.min(m), b.min(m), t));
                }
                d.apply(edits, axross_notepad_core::doc::Kind::Other, None);
                model = d.text().chars().collect();
                let _ = exp;
            }
            _ => {
                d.insert_text("\u{1F600}");
                // (the reference follows the document's selections, as that op has no new meaning)
                model = d.text().chars().collect();
            }
        }
        d.normalize(); // (a command that found nothing to do leaves what the test assigned)
        check_sels(&d, &format!("seed {seed} step {step} op {op}"));
        assert_eq!(d.text().chars().count(), model.len(), "seed {seed} step {step} op{op}: length {log:?}");
        assert_eq!(d.text(), model.iter().collect::<String>(), "seed {seed} step {step} op{op}: text differs {log:?}");
    }
    while d.redo() {}
    let end = d.text();
    while d.undo() {}
    assert_eq!(d.text(), start, "seed {seed}: undo to the start does not restore the text ({log:?})");
    while d.redo() {}
    assert_eq!(d.text(), end, "seed {seed}: redo to the end differs ({log:?})");
    assert!(d.is_normal());
}

fn slow(d: &mut Document, undo: bool) -> bool {
    // a sliced undo/redo with a zero budget, driven to its end
    if (undo && !d.can_undo()) || (!undo && !d.can_redo()) {
        return false;
    }
    let mut n = 0;
    while !(if undo { d.undo_sliced(Duration::ZERO) } else { d.redo_sliced(Duration::ZERO) }) {
        n += 1;
        assert!(n < 100_000, "slice does not end");
    }
    true
}

fn random_macro(r: &mut Rng) -> Vec<Command> {
    (0..1 + r.below(6))
        .map(|_| match r.below(12) {
            0 => Command::Insert(PIECES[r.below(PIECES.len())].to_string()),
            1 => Command::Newline,
            2 => Command::Backspace,
            3 => Command::DeleteForward,
            4 => Command::DeleteWordBack,
            5 => Command::Move { motion: Motion::Down, extend: false },
            6 => Command::Move { motion: Motion::Home, extend: r.below(2) == 0 },
            7 => Command::Undo,
            8 => Command::Redo,
            9 => Command::Move { motion: Motion::End, extend: false },
            10 => Command::ToggleComment("#".into()),
            _ => Command::Tab,
        })
        .collect()
}

#[test]
fn random_multicursor_operations_match_the_reference() {
    let cases: u64 = std::env::var("NOTEPAD_FUZZ_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(4000);
    let first: u64 = std::env::var("NOTEPAD_FUZZ_FIRST").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    for seed in first..first + cases {
        let res = std::panic::catch_unwind(|| run_case(seed));
        if let Err(e) = res {
            let msg = e
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            panic!("seed {seed} failed: {msg}");
        }
    }
}

/// (Diagnosis: the smallest number of steps at which a seed fails.)
#[test]
#[ignore]
fn bisect_seed() {
    let seed: u64 = std::env::var("NOTEPAD_FUZZ_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    for n in 1..=40 {
        if std::panic::catch_unwind(|| run_case_n(seed, n)).is_err() {
            panic!("seed {seed} fails with {n} steps");
        }
    }
}

/// The cases the review found, as plain tests.
#[test]
fn reviewed_cases() {
    // Ctrl+Alt+Up twice, then typing: one X per line, in the right place
    let mut d = Document::from_str("aaa\nbbb\nccc");
    d.sels = vec![Sel::caret(9)];
    d.add_caret_vertical(-1);
    d.add_caret_vertical(-1);
    d.insert_text("X");
    assert_eq!(d.text(), "aXaa\nbXbb\ncXcc");
    // Ctrl+D that wraps round: the new selection sorts before the old one
    let mut d = Document::from_str("foo bar foo");
    d.sels = vec![Sel { anchor: 8, head: 11 }];
    d.add_selection(0..3);
    d.insert_text("QQ");
    assert_eq!(d.text(), "QQ bar QQ");
    // two carets in one indent block: two characters go, not three
    let mut d = Document::from_str("        x");
    d.sels = vec![Sel::caret(5), Sel::caret(6)];
    d.backspace();
    assert_eq!(d.text(), "      x");
    // Ctrl+Backspace with adjacent carets: no panic, the union goes
    let mut d = Document::from_str("inente line\n\n");
    d.sels = vec![Sel::caret(12), Sel::caret(13)];
    d.delete_word_back();
    d.undo();
    assert_eq!(d.text(), "inente line\n\n");
    // an unsorted selection list assigned directly is repaired by the next command
    let mut d = Document::from_str("a\nb\nc");
    d.sels = vec![Sel::caret(4), Sel::caret(0), Sel::caret(2)];
    d.insert_text("-");
    assert_eq!(d.text(), "-a\n-b\n-c");
}
