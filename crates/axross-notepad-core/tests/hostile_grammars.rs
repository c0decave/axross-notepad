#![allow(clippy::collapsible_if)]
//! Hostile input for every grammar. The grammars are C scanners that run in a helper process:
//! whatever a file does to one (a segfault, an endless loop, a quadratic blow-up), the test
//! process must stay alive, every case must end (parsed, or switched off with a reason within a
//! deadline), and a normal file must still highlight afterwards.
//!
//! `NOTEPAD_GRAMMAR_FUZZ_SECS` bounds the run (default 100 s); the results are printed with
//! `--nocapture`.

use std::time::{Duration, Instant};

use axross_notepad_core::highlight::Highlighter;
use axross_notepad_core::lang::Lang;
use axross_notepad_core::ropey::Rope;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Outcome {
    Ok,
    /// Helper crashed (segfault, abort, out of memory): the document is plain text.
    Crashed,
    /// Took too long and was stopped: plain text.
    TimedOut,
    /// No answer at all within the harness limit: a bug of the isolation.
    Hung,
}

fn run(lang: Lang, text: &str, deadline: Duration) -> Outcome {
    let mut h = Highlighter::new(|| {});
    h.set_deadline(deadline);
    h.set_lang(Some(lang));
    let rope = Rope::from_str(text);
    h.sync(&rope);
    let t0 = Instant::now();
    loop {
        h.poll();
        if h.has_tree() {
            return Outcome::Ok;
        }
        if let Some(why) = h.failed() {
            return if why.contains("too long") || why.contains("takes too long") {
                Outcome::TimedOut
            } else {
                Outcome::Crashed
            };
        }
        if t0.elapsed() > deadline + Duration::from_secs(25) {
            return Outcome::Hung;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

const PATTERNS: &[&str] = &[
    "- ", "/*", "--- ", "<a>", "<", "#if ", " ", "\t", "[", "{", "\"", "'", "`", "(", "fn(", "if ", "<div>", "{\"a\":",
    "\n", "*", "#", "\\", "$(", "<!--", "%{", "((", ">>", "\u{0}", "é", "'''",
];

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn random_text(r: &mut Rng, n: usize) -> String {
    let alphabet: Vec<&str> =
        PATTERNS.iter().copied().chain(["a", "b", "1", ";", ",", ".", ":", "=", "}", "]", ")"]).collect();
    (0..n).map(|_| alphabet[(r.next() % alphabet.len() as u64) as usize]).collect()
}

#[test]
fn yaml_scanner_crash_does_not_take_the_process_down() {
    // 540 bytes: segfaults tree-sitter-yaml's C scanner (found by the review)
    let t = "- ".repeat(300);
    let o = run(Lang::Yaml, &t, Duration::from_secs(4));
    assert!(matches!(o, Outcome::Ok | Outcome::Crashed), "{o:?}");
    // and the next file highlights as if nothing happened
    assert_eq!(run(Lang::Rust, "fn main() { let x = 1; }", Duration::from_secs(4)), Outcome::Ok);
    assert_eq!(run(Lang::Yaml, "a:\n  - b\n", Duration::from_secs(4)), Outcome::Ok);
}

#[test]
fn all_grammars_survive_hostile_files() {
    let secs: u64 = std::env::var("NOTEPAD_GRAMMAR_FUZZ_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(100);
    let end = Instant::now() + Duration::from_secs(secs);
    let deadline = Duration::from_millis(1500);
    let mut bad: Vec<String> = vec![];
    let mut cases = 0usize;
    let mut skipped = 0usize;
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    // sizes: small first (all grammars), then the big ones while the time lasts
    'outer: for n in [300usize, 3_000, 100_000] {
        for (li, lang) in Lang::ALL.iter().enumerate() {
            // rotate the start so a time-limited run covers different patterns over the grammars
            for pi in 0..PATTERNS.len() + 3 {
                if Instant::now() > end {
                    skipped += 1;
                    if skipped == 1 {
                        eprintln!("time limit reached at n={n}, grammar {}", lang.name());
                    }
                    continue 'outer;
                }
                let text = if pi < PATTERNS.len() {
                    PATTERNS[(pi + li) % PATTERNS.len()].repeat(n)
                } else {
                    random_text(&mut rng, n)
                };
                let o = run(*lang, &text, deadline);
                cases += 1;
                if o != Outcome::Ok {
                    let head: String = text.chars().take(12).collect::<String>().escape_debug().to_string();
                    bad.push(format!("{} n={n} pattern {head:?}: {o:?}", lang.name()));
                }
                assert_ne!(o, Outcome::Hung, "{} n={n}: no answer at all", lang.name());
            }
        }
    }
    eprintln!("grammar fuzz: {cases} cases, {} not plainly parsed (crash or timeout, all contained):", bad.len());
    for b in &bad {
        eprintln!("  {b}");
    }
    // after all that, a normal file still highlights
    assert_eq!(run(Lang::Rust, "fn main() {}", Duration::from_secs(4)), Outcome::Ok);
}
