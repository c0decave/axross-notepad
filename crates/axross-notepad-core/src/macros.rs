//! Macros: a recorded list of editor commands (what the keys did, not the keys: typed text is
//! kept as text, so a keyboard layout does not matter), replayed on any document. Replay is
//! sliced: [`Run`] executes commands until a time budget is used up, so a macro run ten
//! thousand times, or to the end of a file, never stalls a frame.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::doc::{Document, Motion};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    Insert(String),
    Newline,
    Backspace,
    DeleteForward,
    DeleteWordBack,
    DeleteWordForward,
    Tab,
    Outdent,
    Move {
        motion: Motion,
        extend: bool,
    },
    SelectAll,
    DuplicateLine,
    DeleteLine,
    MoveLines(i32),
    /// The comment marker of the language it was recorded in.
    ToggleComment(String),
    Undo,
    Redo,
    /// Need the search state of the window: `Run` hands them back instead of running them.
    FindNext,
    FindPrev,
    ReplaceCurrent,
    AddNextOccurrence,
}

impl Command {
    /// Does this command need the application (search state), not just the document?
    pub fn needs_app(&self) -> bool {
        matches!(self, Command::FindNext | Command::FindPrev | Command::ReplaceCurrent | Command::AddNextOccurrence)
    }
}

/// Run one document command; `false` when it is one that needs the application.
pub fn exec(doc: &mut Document, c: &Command, page: usize) -> bool {
    match c {
        Command::Insert(s) => doc.insert_text(s),
        Command::Newline => doc.newline(),
        Command::Backspace => doc.backspace(),
        Command::DeleteForward => doc.delete_forward(),
        Command::DeleteWordBack => doc.delete_word_back(),
        Command::DeleteWordForward => doc.delete_word_forward(),
        Command::Tab => doc.tab(false),
        Command::Outdent => doc.tab(true),
        Command::Move { motion, extend } => doc.move_sels(*motion, *extend, page),
        Command::SelectAll => doc.select_all(),
        Command::DuplicateLine => doc.duplicate_line(),
        Command::DeleteLine => doc.delete_line(),
        Command::MoveLines(d) => doc.move_lines(*d),
        Command::ToggleComment(c) => doc.toggle_comment(c),
        Command::Undo => {
            doc.undo();
        }
        Command::Redo => {
            doc.redo();
        }
        Command::FindNext | Command::FindPrev | Command::ReplaceCurrent | Command::AddNextOccurrence => return false,
    }
    true
}

/// A named macro.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Macro {
    pub name: String,
    pub commands: Vec<Command>,
    /// Optional key, written as "Ctrl+Shift+1".
    #[serde(default)]
    pub shortcut: Option<String>,
}

/// Collects commands while recording; typed text in a row becomes one `Insert`.
#[derive(Default)]
pub struct Recorder {
    pub commands: Vec<Command>,
}

impl Recorder {
    pub fn push(&mut self, c: Command) {
        if let (Command::Insert(new), Some(Command::Insert(last))) = (&c, self.commands.last_mut()) {
            last.push_str(new);
            return;
        }
        self.commands.push(c);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat {
    Times(usize),
    /// Until the caret stops moving down, or at the end of the text.
    ToEnd,
}

/// A macro never grows the text past this many characters (a pass that adds text per caret doubles it).
pub const MAX_CHARS: usize = 256 << 20;

/// An upper bound for how many characters `c` can add to `doc` (it may add less: it ignores what
/// the command deletes). Checked BEFORE the command runs, so one command with many carets cannot
/// overshoot the limit by more than this estimate.
pub fn growth_bound(doc: &Document, c: &Command) -> usize {
    let carets = doc.sels.len();
    let lines_of = |s: &crate::doc::Sel| doc.line_col(s.end()).0 - doc.line_col(s.start()).0 + 1;
    match c {
        Command::Insert(s) => carets.saturating_mul(s.chars().count()),
        // (a line break plus the indent copied from the line)
        Command::Newline => doc
            .sels
            .iter()
            .map(|s| {
                let l = doc.line_col(s.head).0;
                1 + doc.line_len(l)
            })
            .fold(0usize, |a, n| a.saturating_add(n.min(1 + 4096))),
        Command::DuplicateLine => doc
            .sels
            .iter()
            .map(|s| (doc.line_col(s.start()).0..=doc.line_col(s.end()).0).map(|l| doc.line_len(l) + 1).sum::<usize>())
            .fold(0usize, usize::saturating_add),
        Command::Tab | Command::Outdent => {
            doc.sels.iter().map(|s| lines_of(s).saturating_mul(32)).fold(0usize, usize::saturating_add)
        }
        Command::ToggleComment(m) => doc
            .sels
            .iter()
            .map(|s| lines_of(s).saturating_mul(m.chars().count() + 1))
            .fold(0usize, usize::saturating_add),
        _ => 0,
    }
}

/// A replay in progress.
pub struct Run {
    pub commands: Vec<Command>,
    pub repeat: Repeat,
    /// Completed passes.
    pub passes: usize,
    pos: usize,
    marker: usize,
    pass_version: u64,
    /// The caret line at the start of the pass (for `ToEnd`).
    pass_line: usize,
    /// Passes allowed for `ToEnd`: a macro that adds lines as fast as it moves down must still end.
    max_passes: usize,
    pub finished: bool,
    /// The run was stopped because the text grew past [`Run::char_limit`].
    pub too_big: bool,
    /// The most characters the text may have during the run (4 times the start and 1 M, never over 256 M).
    pub char_limit: usize,
    pub stopped_by_app_command: Option<Command>,
}

impl Run {
    pub fn new(doc: &Document, commands: Vec<Command>, repeat: Repeat) -> Run {
        let line = Some(doc.primary()).map(|s| doc.line_col(s.head).0).unwrap_or(0);
        Run {
            commands,
            repeat,
            passes: 0,
            pos: 0,
            marker: doc.begin_batch(),
            pass_version: doc.version,
            pass_line: line,
            max_passes: doc.line_count() * 4 + 16,
            finished: false,
            too_big: false,
            char_limit: doc.len_chars().saturating_mul(4).saturating_add(1 << 20).min(MAX_CHARS).max(doc.len_chars()),
            stopped_by_app_command: None,
        }
    }

    pub fn progress(&self) -> Option<f32> {
        match self.repeat {
            Repeat::Times(n) if n > 0 => Some(self.passes as f32 / n as f32),
            _ => None,
        }
    }

    /// Run commands for at most `budget`. Returns true when the macro is finished (the whole
    /// run is then one undo step). A command that needs the application stops the run and is
    /// left in `stopped_by_app_command`; the application runs it and calls `step` again.
    pub fn step(&mut self, doc: &mut Document, budget: Duration) -> bool {
        if self.finished {
            return true;
        }
        let t0 = Instant::now();
        let mut since_check = 0u32;
        loop {
            if self.commands.is_empty() {
                self.finish(doc);
                return true;
            }
            if self.pos >= self.commands.len() {
                // one pass done
                self.pos = 0;
                self.passes += 1;
                match self.repeat {
                    Repeat::Times(n) if self.passes >= n => {
                        self.finish(doc);
                        return true;
                    }
                    Repeat::ToEnd => {
                        let head = Some(doc.primary()).map(|s| s.head).unwrap_or(0);
                        let line = doc.line_col(head).0;
                        let last = doc.line_count() - 1;
                        // the empty line after a final line break is not a line of the text
                        let phantom = head >= doc.len_chars() && last > 0 && doc.line_len(last) == 0;
                        if phantom
                            || line < self.pass_line
                            || (line == self.pass_line && (line == last || doc.version == self.pass_version))
                            || self.passes > self.max_passes
                        {
                            self.finish(doc);
                            return true;
                        }
                        self.pass_line = line;
                        self.pass_version = doc.version;
                    }
                    _ => {}
                }
            }
            let c = self.commands[self.pos].clone();
            if c.needs_app() {
                self.stopped_by_app_command = Some(c);
                self.pos += 1;
                return false;
            }
            // (the growth is checked before the step: one command with thousands of carets must not
            // overshoot the limit)
            if doc.len_chars().saturating_add(growth_bound(doc, &c)) > self.char_limit {
                self.too_big = true;
                self.finish(doc);
                return true;
            }
            // (an Undo or Redo of the macro must not reach below the steps this run made)
            if !matches!(c, Command::Undo | Command::Redo) || doc.history_depth() > self.marker {
                exec(doc, &c, 30);
            }
            self.pos += 1;
            if doc.len_chars() > self.char_limit {
                self.too_big = true;
                self.finish(doc);
                return true;
            }
            since_check += 1;
            if since_check >= 64 {
                since_check = 0;
                if t0.elapsed() >= budget {
                    return false;
                }
            }
        }
    }

    /// The application ran the command it was asked for (`ok` false: a find that found nothing,
    /// which ends a run to the end of the text).
    pub fn app_done(&mut self, doc: &mut Document, ok: bool) {
        self.stopped_by_app_command = None;
        if !ok && self.repeat == Repeat::ToEnd {
            self.finish(doc);
        }
    }

    fn finish(&mut self, doc: &mut Document) {
        if !self.finished {
            self.finished = true;
            doc.end_batch(self.marker);
        }
    }

    pub fn cancel(&mut self, doc: &mut Document) {
        self.finish(doc);
    }
}

/// Run a whole macro at once (tests, small macros).
pub fn run_all(doc: &mut Document, commands: &[Command], repeat: Repeat) -> usize {
    let mut r = Run::new(doc, commands.to_vec(), repeat);
    while !r.step(doc, Duration::from_secs(3600)) {
        if r.stopped_by_app_command.is_some() {
            break;
        }
    }
    r.passes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upcase_first_word() -> Vec<Command> {
        vec![
            Command::Move { motion: Motion::Home, extend: false },
            Command::Insert(">> ".into()),
            Command::Move { motion: Motion::End, extend: false },
            Command::Insert(" <<".into()),
            Command::Move { motion: Motion::Down, extend: false },
        ]
    }

    #[test]
    fn replay_n_times_is_one_undo_step() {
        let mut d = Document::from_str("a\nb\nc\nd\n");
        let before = d.text();
        let n = run_all(&mut d, &upcase_first_word(), Repeat::Times(3));
        assert_eq!(n, 3);
        assert_eq!(d.text(), ">> a <<\n>> b <<\n>> c <<\nd\n");
        assert!(d.undo());
        assert_eq!(d.text(), before);
        assert!(!d.can_undo());
        d.redo();
        assert_eq!(d.text(), ">> a <<\n>> b <<\n>> c <<\nd\n");
        d.undo();
        assert_eq!(d.text(), before);
    }

    #[test]
    fn to_end_of_file_stops_at_the_end() {
        let mut d = Document::from_str("a\nb\nc");
        run_all(&mut d, &upcase_first_word(), Repeat::ToEnd);
        assert_eq!(d.text(), ">> a <<\n>> b <<\n>> c <<");
        d.undo();
        assert_eq!(d.text(), "a\nb\nc");
    }

    #[test]
    fn recorder_merges_typing_and_json_round_trips() {
        let mut r = Recorder::default();
        r.push(Command::Insert("a".into()));
        r.push(Command::Insert("bc".into()));
        r.push(Command::Newline);
        r.push(Command::Insert("x".into()));
        assert_eq!(r.commands, vec![Command::Insert("abc".into()), Command::Newline, Command::Insert("x".into())]);
        let m = Macro { name: "m".into(), commands: r.commands.clone(), shortcut: Some("Ctrl+1".into()) };
        let j = serde_json::to_string(&m).unwrap();
        assert_eq!(serde_json::from_str::<Macro>(&j).unwrap(), m);
    }

    #[test]
    fn sliced_replay_yields_between_budgets() {
        let text = "x\n".repeat(20_000);
        let mut d = Document::from_str(&text);
        let mut run = Run::new(&d, upcase_first_word(), Repeat::ToEnd);
        let mut slices = 0;
        while !run.step(&mut d, Duration::from_micros(200)) {
            slices += 1;
            assert!(slices < 1_000_000);
        }
        assert!(slices > 1, "a tiny budget must split the run");
        assert!(d.text().starts_with(">> x <<\n>> x <<\n"));
        assert_eq!(d.text().matches(">> x <<").count(), 20_000 - 1 + usize::from(d.text().ends_with(">> x <<\n")));
        assert!(d.undo());
        assert_eq!(d.text(), text);
    }

    #[test]
    fn app_commands_hand_back() {
        let mut d = Document::from_str("a");
        let mut run = Run::new(&d, vec![Command::FindNext, Command::Insert("!".into())], Repeat::Times(1));
        assert!(!run.step(&mut d, Duration::from_secs(1)));
        assert_eq!(run.stopped_by_app_command, Some(Command::FindNext));
        run.app_done(&mut d, true);
        assert!(run.step(&mut d, Duration::from_secs(1)));
        assert_eq!(d.text(), "!a");
    }

    #[test]
    fn one_command_with_many_carets_is_refused_before_it_runs() {
        let mut d = Document::from_str(&"line\n".repeat(20_000));
        let sels: Vec<crate::doc::Sel> = (0..20_000).map(|i| crate::doc::Sel::caret(i * 5)).collect();
        d.set_sels(sels);
        let before = d.len_chars();
        let mut r = Run::new(&d, vec![Command::Insert("x".repeat(10_000))], Repeat::Times(1));
        let t0 = Instant::now();
        assert!(r.step(&mut d, Duration::from_secs(60)));
        assert!(r.too_big, "stopped by the growth check");
        // (nothing was applied: 200 M characters would have been, one command)
        assert_eq!(d.len_chars(), before);
        assert!(t0.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_small_insert_with_many_carets_still_runs() {
        let mut d = Document::from_str(&"line\n".repeat(1000));
        d.set_sels((0..1000).map(|i| crate::doc::Sel::caret(i * 5)).collect());
        let n = run_all(&mut d, &[Command::Insert("ab".into())], Repeat::Times(1));
        assert_eq!(n, 1);
        assert_eq!(d.len_chars(), 5000 + 2000);
    }

    #[test]
    fn a_text_over_the_cap_only_refuses_what_would_grow_it() {
        let mut d = Document::from_str("abc\n");
        let mut r = Run::new(&d, vec![Command::Move { motion: Motion::Home, extend: false }], Repeat::Times(1));
        r.char_limit = 2; // (smaller than the text)
        assert!(r.step(&mut d, Duration::from_secs(1)));
        assert!(r.too_big, "the post-check still reports a text over the limit");
        let mut d = Document::from_str("abc\n");
        let mut r = Run::new(&d, vec![Command::Insert("x".into())], Repeat::Times(1));
        r.char_limit = 4;
        assert!(r.step(&mut d, Duration::from_secs(1)));
        assert!(r.too_big);
        assert_eq!(d.text(), "abc\n");
    }
}
