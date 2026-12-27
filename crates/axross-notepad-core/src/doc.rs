//! The document: a rope of `\n`-separated text, any number of selections
//! (cursors), and the undo history. Every change goes through
//! [`Document::apply`], which records it, keeps the selections right and
//! queues the tree-sitter edit for the highlighter.

use std::ops::Range;
use std::time::{Duration, Instant};

use ropey::Rope;

/// One selection: `anchor` stays, `head` is the caret. Char indices.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Sel {
    pub anchor: usize,
    pub head: usize,
}

impl Sel {
    pub fn caret(at: usize) -> Sel {
        Sel { anchor: at, head: at }
    }
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }
    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }
}

/// One replacement, in the coordinates of the text before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub at: usize,
    pub removed: String,
    pub inserted: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Typing,
    Deleting,
    Other,
}

struct Slice {
    group: Group,
    undoing: bool,
    /// Steps still to do (an undo counts down from the number of steps, a redo up from 0).
    left: usize,
    done: usize,
}

struct Group {
    changes: Vec<Change>,
    /// Further steps of a composite group (a macro run, a sliced replace-all), in the order
    /// they were applied; each step's changes are in the coordinates after the one before.
    tail: Vec<Vec<Change>>,
    before: Vec<Sel>,
    after: Vec<Sel>,
    kind: Kind,
    at: Instant,
}

impl Group {
    fn bytes(&self) -> usize {
        let f = |v: &Vec<Change>| v.iter().map(|c| c.removed.len() + c.inserted.len() + 32).sum::<usize>();
        f(&self.changes) + self.tail.iter().map(f).sum::<usize>()
    }
}

/// A tree-sitter style edit (bytes and row/column-in-bytes), for the highlighter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TsEdit {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
    pub start: (usize, usize),
    pub old_end: (usize, usize),
    pub new_end: (usize, usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Indent {
    Spaces(u8),
    Tab,
}

impl Indent {
    pub fn unit(&self) -> String {
        match self {
            Indent::Spaces(n) => " ".repeat(*n as usize),
            Indent::Tab => "\t".into(),
        }
    }
}

/// Positions that follow the text through every edit: bookmarks (the start of a line),
/// marks (ranges painted by "mark all") and folded lines (the start of the line that is folded).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Anchors {
    pub bookmarks: Vec<usize>,
    pub marks: Vec<Range<usize>>,
    pub folded: Vec<usize>,
}

fn map_start(p: usize, at: usize, removed: usize, inserted: usize) -> usize {
    if p < at {
        p
    } else if p >= at + removed {
        p - removed + inserted
    } else {
        at
    }
}

fn map_end(p: usize, at: usize, removed: usize, inserted: usize) -> usize {
    if p <= at {
        p
    } else if p >= at + removed {
        p - removed + inserted
    } else {
        at
    }
}

impl Anchors {
    pub fn is_empty(&self) -> bool {
        self.bookmarks.is_empty() && self.marks.is_empty() && self.folded.is_empty()
    }

    fn shift(&mut self, at: usize, removed: usize, inserted: usize) {
        if self.is_empty() {
            return;
        }
        for p in self.bookmarks.iter_mut().chain(self.folded.iter_mut()) {
            // an insertion exactly at the line start pushes the anchor on with its text
            *p = map_start(*p, at, removed, inserted);
        }
        let mut dropped = false;
        for r in &mut self.marks {
            r.start = map_start(r.start, at, removed, inserted);
            r.end = map_end(r.end, at, removed, inserted);
            dropped |= r.start >= r.end;
        }
        if dropped {
            self.marks.retain(|r| r.start < r.end);
        }
        self.bookmarks.dedup();
        self.folded.dedup();
    }
}

/// Make a list of edits safe to apply: clipped to a text of `len` chars, sorted, no empty no-ops,
/// and overlapping ranges merged (the replacement texts are joined, the same text only once).
pub fn sanitize_edits(edits: Vec<(Range<usize>, String)>, len: usize) -> Vec<(Range<usize>, String)> {
    let mut v: Vec<(Range<usize>, String)> = edits
        .into_iter()
        .map(|(r, t)| {
            let e = r.end.min(len);
            (r.start.min(e)..e, t)
        })
        .filter(|(r, t)| !(r.is_empty() && t.is_empty()))
        .collect();
    v.sort_by_key(|(r, _)| (r.start, r.end));
    let mut out: Vec<(Range<usize>, String)> = Vec::with_capacity(v.len());
    for (r, t) in v {
        match out.last_mut() {
            Some((lr, lt)) if r.start < lr.end => {
                lr.end = lr.end.max(r.end);
                if lt.is_empty() {
                    *lt = t;
                } else if !t.is_empty() && *lt != t {
                    lt.push_str(&t);
                }
            }
            _ => out.push((r, t)),
        }
    }
    debug_assert!(out.windows(2).all(|w| w[0].0.end <= w[1].0.start));
    out
}

pub struct Document {
    pub rope: Rope,
    pub anchors: Anchors,
    /// Always sorted, inside the text and not overlapping (every command makes sure: see
    /// [`Document::normalize`]); assign through [`Document::set_sels`].
    pub sels: Vec<Sel>,
    /// Which of `sels` is the one the view follows and Ctrl+D continues from.
    pub active: usize,
    /// The column up/down keep (chars), until a horizontal move.
    pub goal_col: Option<usize>,
    pub indent: Indent,
    pub auto_indent: bool,
    undo: Vec<Group>,
    redo: Vec<Group>,
    /// An undo or redo of a big composite step that is being done a slice at a time.
    slice: Option<Slice>,
    /// `undo.len()` when the text equals what is on disk; `None` when no state of the history does.
    clean_at: Option<usize>,
    history_bytes: usize,
    /// Counts every change of the text (the highlighter's and the search's cache key).
    pub version: u64,
    pub ts_edits: Vec<TsEdit>,
}

pub const HISTORY_BUDGET: usize = 256 << 20;
const MERGE_WINDOW: Duration = Duration::from_millis(1200);

impl Document {
    pub fn new(rope: Rope) -> Document {
        Document {
            rope,
            anchors: Anchors::default(),
            sels: vec![Sel::caret(0)],
            active: 0,
            goal_col: None,
            indent: Indent::Spaces(4),
            auto_indent: true,
            undo: vec![],
            redo: vec![],
            slice: None,
            clean_at: Some(0),
            history_bytes: 0,
            version: 0,
            ts_edits: vec![],
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Document {
        Document::new(Rope::from_str(s))
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn is_dirty(&self) -> bool {
        self.clean_at != Some(self.undo.len())
    }

    /// The text counts as changed (it holds something that is not on disk).
    pub fn mark_dirty(&mut self) {
        self.clean_at = None;
    }

    /// Turn every `\r\n` and lone `\r` into `\n` (one undoable step): the line endings of a
    /// file that was kept as it is are then the ones of the chosen style. False if there was none.
    pub fn normalize_line_endings(&mut self) -> bool {
        if self.rope.chars().all(|c| c != '\r') {
            return false;
        }
        let old = self.rope.to_string();
        let new = old.replace("\r\n", "\n").replace('\r', "\n");
        let n = self.len_chars();
        self.set_sels(vec![Sel::caret(0)]);
        self.apply(vec![(0..n, new)], Kind::Other, Some(vec![Sel::caret(0)]));
        true
    }

    pub fn mark_clean(&mut self) {
        self.clean_at = Some(self.undo.len());
    }

    /// Where the history is now (to mark a state clean later: a save takes time).
    pub fn history_depth(&self) -> usize {
        self.undo.len()
    }

    pub fn mark_clean_at(&mut self, depth: usize) {
        self.clean_at = Some(depth);
    }

    /// A save of the text as it was at `version` / `depth` has finished. The state counts as clean
    /// only when nothing was changed meanwhile: typing merges into the last undo step, so the depth alone
    /// cannot tell. Otherwise the text stays dirty (it holds something that is not on disk).
    pub fn mark_saved(&mut self, depth: usize, version: u64) {
        self.clean_at = if self.version == version { Some(depth) } else { None };
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The text of a line without its `\n`.
    pub fn line_text(&self, line: usize) -> String {
        let l = self.rope.line(line.min(self.rope.len_lines() - 1));
        let mut s = l.to_string();
        if s.ends_with('\n') {
            s.pop();
        }
        s
    }

    /// Length of a line in chars, without its `\n`.
    pub fn line_len(&self, line: usize) -> usize {
        let l = self.rope.line(line.min(self.rope.len_lines() - 1));
        let n = l.len_chars();
        if n > 0 && l.char(n - 1) == '\n' { n - 1 } else { n }
    }

    pub fn line_col(&self, char_idx: usize) -> (usize, usize) {
        let i = char_idx.min(self.len_chars());
        let line = self.rope.char_to_line(i);
        (line, i - self.rope.line_to_char(line))
    }

    pub fn pos(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.line_count() - 1);
        self.rope.line_to_char(line) + col.min(self.line_len(line))
    }

    pub fn slice_string(&self, r: Range<usize>) -> String {
        let e = r.end.min(self.len_chars());
        self.rope.slice(r.start.min(e)..e).to_string()
    }

    // ---------------------------------------------------------------- core edit

    /// Replace each `(range, text)` (char indices of the text as it is now) in one undo step.
    /// The edits may come in any order and may overlap: they are sorted, clipped to the text and
    /// overlapping ones are merged first, so no combination of cursors can address text twice.
    /// Each selection then becomes a caret after its inserted text, unless `new_sels` says otherwise.
    pub fn apply(&mut self, edits: Vec<(Range<usize>, String)>, kind: Kind, new_sels: Option<Vec<Sel>>) {
        if self.slice.is_some() {
            return;
        }
        let edits = sanitize_edits(edits, self.len_chars());
        if edits.is_empty() {
            return;
        }
        self.ensure_normal();
        let before = self.sels.clone();
        let mut changes = Vec::with_capacity(edits.len());
        // ascending positions of the carets after the edits
        let mut carets = Vec::with_capacity(edits.len());
        let mut shift: isize = 0;
        for (r, t) in &edits {
            let tl = t.chars().count();
            carets.push((r.start as isize + shift) as usize + tl);
            shift += tl as isize - (r.end - r.start) as isize;
            changes.push(Change { at: r.start, removed: self.rope.slice(r.clone()).to_string(), inserted: t.clone() });
        }
        // back to front: the earlier coordinates stay valid
        for c in changes.iter().rev() {
            self.apply_change(c);
        }
        // forward: the Change coordinates (original text) are what undo needs reversed
        let after = new_sels.unwrap_or_else(|| carets.into_iter().map(Sel::caret).collect());
        self.sels = after;
        self.active = self.sels.len().saturating_sub(1);
        self.normalize();
        let after = self.sels.clone();
        self.goal_col = None;
        self.push_group(Group { changes, tail: vec![], before, after, kind, at: Instant::now() });
    }

    fn push_group(&mut self, g: Group) {
        if self.redo.is_empty() {
            // (a clean state that lay in the discarded redo can never come back)
        } else {
            if self.clean_at.is_some_and(|c| c > self.undo.len()) {
                self.clean_at = None;
            }
            self.redo.clear();
        }
        // merge a run of typing (or of backspaces) into one step
        let not_clean_here = self.clean_at != Some(self.undo.len());
        if let Some(last) = self.undo.last_mut() {
            let mergeable = g.kind != Kind::Other
                && last.tail.is_empty()
                && last.kind == g.kind
                && g.at.duration_since(last.at) < MERGE_WINDOW
                && last.after == g.before
                && g.changes.len() == last.changes.len()
                && not_clean_here
                && !g.changes.iter().any(|c| c.inserted.contains('\n'))
                && !(g.kind == Kind::Typing
                    && g.changes.iter().any(|c| c.inserted.chars().all(char::is_whitespace))
                    && !last.changes.iter().all(|c| c.inserted.chars().all(char::is_whitespace)));
            if mergeable && Self::contiguous(last, &g) {
                self.history_bytes += g.bytes();
                last.at = g.at;
                last.after = g.after;
                // compose change by change
                let n = last.changes.len();
                let old = std::mem::take(&mut last.changes);
                let mut shift: isize = 0;
                let mut out = Vec::with_capacity(n);
                for (a, b) in old.into_iter().zip(g.changes) {
                    out.push(Self::compose(a, b, &mut shift));
                }
                last.changes = out;
                return;
            }
        }
        self.history_bytes += g.bytes();
        self.undo.push(g);
        while self.history_bytes > HISTORY_BUDGET && self.undo.len() > 1 {
            let old = self.undo.remove(0);
            self.history_bytes = self.history_bytes.saturating_sub(old.bytes());
            self.clean_at = self.clean_at.and_then(|c| c.checked_sub(1)).filter(|_| self.clean_at != Some(0));
        }
    }

    // Typing/backspace merging only for the common case of identical cursor counts where each new
    // change continues its predecessor: insert right after the previous insertion, or delete just before it.
    fn contiguous(last: &Group, g: &Group) -> bool {
        last.changes.len() == 1 && g.changes.len() == 1 && {
            let (a, b) = (&last.changes[0], &g.changes[0]);
            let a_end = a.at + a.inserted.chars().count();
            if b.removed.is_empty() {
                b.at == a_end
            } else if b.inserted.is_empty() {
                // backspace/delete inside or at the edge of what is there
                let b_end = b.at + b.removed.chars().count();
                a.removed.is_empty() && b_end == a_end && b.at >= a.at
                    || a.inserted.is_empty() && (b_end == a.at || b.at == a.at)
            } else {
                false
            }
        }
    }

    fn compose(a: Change, b: Change, _shift: &mut isize) -> Change {
        // b is in the coordinates after a. Single-change groups only (see contiguous).
        let a_ins_len = a.inserted.chars().count();
        if b.removed.is_empty() {
            let mut ins = a.inserted;
            ins.push_str(&b.inserted);
            Change { at: a.at, removed: a.removed, inserted: ins }
        } else if a.removed.is_empty() && a.at + a_ins_len >= b.at + b.removed.chars().count() && b.at >= a.at {
            // deleted from the text a inserted
            let mut chars: Vec<char> = a.inserted.chars().collect();
            let s = b.at - a.at;
            chars.drain(s..s + b.removed.chars().count());
            Change { at: a.at, removed: a.removed, inserted: chars.into_iter().collect() }
        } else {
            // deleting before a deletion (backspace run) or forward deletes at the same place
            if b.at + b.removed.chars().count() == a.at {
                let mut r = b.removed;
                r.push_str(&a.removed);
                Change { at: b.at, removed: r, inserted: String::new() }
            } else {
                let mut r = a.removed;
                r.push_str(&b.removed);
                Change { at: a.at, removed: r, inserted: String::new() }
            }
        }
    }

    fn apply_change(&mut self, c: &Change) {
        // (never trusted: a position past the text must not reach ropey, which panics on it)
        let len = self.rope.len_chars();
        let at = c.at.min(len);
        let removed_chars = c.removed.chars().count().min(len - at);
        debug_assert!(at == c.at && removed_chars == c.removed.chars().count(), "change outside the text");
        let (line, col_b) = self.byte_point(at);
        let start_byte = self.rope.char_to_byte(at);
        let old_end = advance((line, col_b), &c.removed);
        let new_end = advance((line, col_b), &c.inserted);
        if removed_chars > 0 {
            self.rope.remove(at..at + removed_chars);
        }
        if !c.inserted.is_empty() {
            self.rope.insert(at, &c.inserted);
        }
        self.anchors.shift(at, removed_chars, c.inserted.chars().count());
        self.version += 1;
        self.ts_edits.push(TsEdit {
            start_byte,
            old_end_byte: start_byte + c.removed.len(),
            new_end_byte: start_byte + c.inserted.len(),
            start: (line, col_b),
            old_end,
            new_end,
        });
    }

    /// (line, byte column) of a char index.
    fn byte_point(&self, char_idx: usize) -> (usize, usize) {
        let char_idx = char_idx.min(self.rope.len_chars());
        let line = self.rope.char_to_line(char_idx);
        (line, self.rope.char_to_byte(char_idx) - self.rope.line_to_byte(line))
    }

    /// Sort, clip and merge overlapping selections (an empty one touching another goes into it).
    /// `active` follows its selection through the merge.
    pub fn normalize(&mut self) {
        let n = self.len_chars();
        for s in &mut self.sels {
            s.anchor = s.anchor.min(n);
            s.head = s.head.min(n);
        }
        if self.sels.is_empty() {
            self.sels.push(Sel::caret(0));
        }
        let act = self.sels.get(self.active).copied().unwrap_or_else(|| *self.sels.last().unwrap());
        self.sels.sort_by_key(|s| (s.start(), s.end()));
        let mut out: Vec<Sel> = Vec::with_capacity(self.sels.len());
        for s in self.sels.drain(..) {
            match out.last_mut() {
                Some(l) if s.start() < l.end() || (s.start() == l.end() && (s.is_empty() || l.is_empty())) => {
                    let (a, b) = (l.start().min(s.start()), l.end().max(s.end()));
                    *l = if l.head >= l.anchor { Sel { anchor: a, head: b } } else { Sel { anchor: b, head: a } };
                }
                _ => out.push(s),
            }
        }
        self.active = out
            .iter()
            .position(|s| *s == act)
            .or_else(|| out.iter().position(|s| s.start() <= act.head && act.head <= s.end()))
            .unwrap_or(out.len() - 1);
        self.sels = out;
    }

    /// Is `sels` sorted, inside the text and free of overlaps?
    pub fn is_normal(&self) -> bool {
        let n = self.len_chars();
        !self.sels.is_empty()
            && self.active < self.sels.len()
            && self.sels.iter().all(|s| s.end() <= n)
            && self.sels.windows(2).all(|w| {
                w[0].start() <= w[1].start()
                    && (w[0].end() < w[1].start()
                        || (w[0].end() == w[1].start() && !w[0].is_empty() && !w[1].is_empty()))
            })
    }

    fn ensure_normal(&mut self) {
        if !self.is_normal() {
            self.normalize();
        }
    }

    /// Replace the selections (the last one becomes the active one).
    pub fn set_sels(&mut self, sels: Vec<Sel>) {
        self.sels = sels;
        self.active = self.sels.len().saturating_sub(1);
        self.normalize();
    }

    /// The selection the view follows.
    pub fn primary(&self) -> Sel {
        self.sels.get(self.active).or(self.sels.last()).copied().unwrap_or_default()
    }

    pub fn primary_mut(&mut self) -> &mut Sel {
        if self.sels.is_empty() {
            self.sels.push(Sel::caret(0));
        }
        let i = self.active.min(self.sels.len() - 1);
        &mut self.sels[i]
    }

    // ---------------------------------------------------------------- undo / redo

    /// Undo one step's changes (they are in the coordinates before the step).
    fn unapply_step(&mut self, changes: &[Change]) {
        let mut shift: isize = 0;
        let mut inv = Vec::with_capacity(changes.len());
        for c in changes {
            let at = (c.at as isize + shift) as usize;
            inv.push(Change { at, removed: c.inserted.clone(), inserted: c.removed.clone() });
            shift += c.inserted.chars().count() as isize - c.removed.chars().count() as isize;
        }
        for c in inv.iter().rev() {
            self.apply_change(c);
        }
    }

    fn reapply_step(&mut self, changes: &[Change]) {
        for c in changes.iter().rev() {
            self.apply_change(c);
        }
    }

    // ---------------------------------------------------------------- undo and redo in slices

    /// Is an undo or redo of a big step half done? (Keep editing away from the text meanwhile.)
    pub fn slicing(&self) -> bool {
        self.slice.is_some()
    }

    /// Undo like [`Document::undo`], but a composite step (a macro run, a replace-all that was
    /// applied in slices) is taken back a few milliseconds at a time: if it is not done within
    /// `budget`, `false` is returned and [`Document::continue_slice`] goes on.
    pub fn undo_sliced(&mut self, budget: std::time::Duration) -> bool {
        if self.slice.is_some() {
            return self.continue_slice(budget);
        }
        let Some(g) = self.undo.pop() else { return true };
        self.history_bytes = self.history_bytes.saturating_sub(g.bytes());
        let left = g.tail.len() + 1;
        self.slice = Some(Slice { group: g, undoing: true, left, done: 0 });
        self.continue_slice(budget)
    }

    pub fn redo_sliced(&mut self, budget: std::time::Duration) -> bool {
        if self.slice.is_some() {
            return self.continue_slice(budget);
        }
        let Some(g) = self.redo.pop() else { return true };
        let left = g.tail.len() + 1;
        self.slice = Some(Slice { group: g, undoing: false, left, done: 0 });
        self.continue_slice(budget)
    }

    /// Go on with a half done undo or redo for at most `budget`; true when it is finished.
    pub fn continue_slice(&mut self, budget: std::time::Duration) -> bool {
        let Some(mut sl) = self.slice.take() else { return true };
        let t0 = Instant::now();
        while sl.left > 0 {
            if sl.undoing {
                // tail steps backwards, then the first step
                let i = sl.left - 1;
                let step = if i == 0 { &sl.group.changes } else { &sl.group.tail[i - 1] };
                self.unapply_step(step);
            } else {
                let i = sl.done;
                let step = if i == 0 { &sl.group.changes } else { &sl.group.tail[i - 1] };
                self.reapply_step(step);
            }
            sl.left -= 1;
            sl.done += 1;
            if t0.elapsed() >= budget && sl.left > 0 {
                self.slice = Some(sl);
                return false;
            }
        }
        let g = sl.group;
        if sl.undoing {
            self.sels = g.before.clone();
            self.active = self.sels.len().saturating_sub(1);
            self.redo.push(g);
        } else {
            self.sels = g.after.clone();
            self.active = self.sels.len().saturating_sub(1);
            self.history_bytes += g.bytes();
            self.undo.push(g);
        }
        self.normalize();
        self.goal_col = None;
        true
    }

    pub fn undo(&mut self) -> bool {
        if self.slice.is_some() {
            return false;
        }
        let Some(g) = self.undo.pop() else { return false };
        self.history_bytes = self.history_bytes.saturating_sub(g.bytes());
        for step in g.tail.iter().rev() {
            self.unapply_step(step);
        }
        self.unapply_step(&g.changes);
        self.sels = g.before.clone();
        self.active = self.sels.len().saturating_sub(1);
        self.normalize();
        self.goal_col = None;
        self.redo.push(g);
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.slice.is_some() {
            return false;
        }
        let Some(g) = self.redo.pop() else { return false };
        self.reapply_step(&g.changes);
        for step in &g.tail {
            self.reapply_step(step);
        }
        self.sels = g.after.clone();
        self.active = self.sels.len().saturating_sub(1);
        self.normalize();
        self.goal_col = None;
        self.history_bytes += g.bytes();
        self.undo.push(g);
        true
    }

    /// Start a run of edits (a macro replay, a sliced replace-all) that undo takes back in one
    /// step: the marker is given to [`Document::end_batch`].
    pub fn begin_batch(&self) -> usize {
        self.undo.len()
    }

    /// Merge every undo step made since `marker` into one.
    pub fn end_batch(&mut self, marker: usize) {
        if self.undo.len() <= marker + 1 {
            return;
        }
        let rest = self.undo.split_off(marker);
        let n = rest.len();
        let mut it = rest.into_iter();
        let mut first = it.next().unwrap();
        for g in it {
            first.tail.push(g.changes);
            first.tail.extend(g.tail);
            first.after = g.after;
            first.at = g.at;
        }
        first.kind = Kind::Other;
        // (a clean state inside the merged steps cannot be reached any more)
        if self.clean_at.is_some_and(|c| c > marker) {
            self.clean_at = if self.clean_at == Some(marker + n) { Some(marker + 1) } else { None };
        }
        self.undo.push(first);
    }

    // ---------------------------------------------------------------- editing commands

    pub fn insert_text(&mut self, text: &str) {
        self.ensure_normal();
        if text.is_empty() {
            return;
        }
        // one piece of text per cursor when the paste has as many lines as there are cursors
        // (a text of whole lines, ending in a newline, gives each cursor its line with the newline)
        let n = self.sels.len();
        let mut pieces: Vec<String> = vec![];
        if n > 1 {
            let lines: Vec<&str> = text.split('\n').collect();
            if lines.len() == n {
                pieces = lines.iter().map(|l| l.to_string()).collect();
            } else if lines.len() == n + 1 && lines[n].is_empty() {
                pieces = lines[..n].iter().map(|l| format!("{l}\n")).collect();
            }
        }
        let per_cursor = !pieces.is_empty();
        let edits = self
            .sels
            .iter()
            .enumerate()
            .map(|(i, s)| (s.range(), if per_cursor { std::mem::take(&mut pieces[i]) } else { text.to_string() }))
            .collect();
        let kind = if text.chars().count() == 1 && text != "\n" { Kind::Typing } else { Kind::Other };
        self.apply(edits, kind, None);
    }

    pub fn newline(&mut self) {
        self.ensure_normal();
        let edits = self
            .sels
            .iter()
            .map(|s| {
                let mut t = String::from("\n");
                if self.auto_indent {
                    let (line, col) = self.line_col(s.start());
                    // (the leading blanks only: a huge line is never copied)
                    t.extend(self.rope.line(line).chars().take(col).take_while(|c| *c == ' ' || *c == '\t'));
                }
                (s.range(), t)
            })
            .collect();
        self.apply(edits, Kind::Other, None);
    }

    pub fn backspace(&mut self) {
        self.ensure_normal();
        let edits: Vec<_> = self
            .sels
            .iter()
            .filter_map(|s| {
                if !s.is_empty() {
                    Some((s.range(), String::new()))
                } else if s.head > 0 {
                    // inside leading spaces: back to the previous indent stop
                    let (line, col) = self.line_col(s.head);
                    if let Indent::Spaces(n) = self.indent {
                        let n = n as usize;
                        if col > 0 && self.rope.line(line).chars().take(col).all(|c| c == ' ') {
                            let back = if col % n == 0 { n } else { col % n };
                            return Some((s.head - back..s.head, String::new()));
                        }
                    }
                    Some((self.prev_grapheme(s.head)..s.head, String::new()))
                } else {
                    None
                }
            })
            .collect();
        self.apply(edits, Kind::Deleting, None);
    }

    pub fn delete_forward(&mut self) {
        self.ensure_normal();
        let n = self.len_chars();
        let edits: Vec<_> = self
            .sels
            .iter()
            .filter_map(|s| {
                if !s.is_empty() {
                    Some((s.range(), String::new()))
                } else if s.head < n {
                    Some((s.head..self.next_grapheme(s.head), String::new()))
                } else {
                    None
                }
            })
            .collect();
        self.apply(edits, Kind::Deleting, None);
    }

    pub fn delete_word_back(&mut self) {
        self.ensure_normal();
        let edits: Vec<_> = self
            .sels
            .iter()
            .map(|s| (if s.is_empty() { self.word_left(s.head)..s.head } else { s.range() }, String::new()))
            .collect();
        self.apply(edits, Kind::Other, None);
    }

    pub fn delete_word_forward(&mut self) {
        self.ensure_normal();
        let edits: Vec<_> = self
            .sels
            .iter()
            .map(|s| (if s.is_empty() { s.head..self.word_right(s.head) } else { s.range() }, String::new()))
            .collect();
        self.apply(edits, Kind::Other, None);
    }

    /// Tab: insert one indent unit (at a caret) or indent the selected lines.
    pub fn tab(&mut self, outdent: bool) {
        self.ensure_normal();
        let multi_line =
            self.sels.iter().any(|s| !s.is_empty() && self.line_col(s.start()).0 != self.line_col(s.end()).0);
        if outdent || multi_line {
            self.indent_lines(outdent);
            return;
        }
        match self.indent {
            Indent::Tab => self.insert_text("\t"),
            Indent::Spaces(n) => {
                let edits = self
                    .sels
                    .iter()
                    .map(|s| {
                        let col = self.line_col(s.start()).1;
                        (s.range(), " ".repeat(n as usize - col % n as usize))
                    })
                    .collect();
                self.apply(edits, Kind::Other, None);
            }
        }
    }

    pub fn indent_lines(&mut self, outdent: bool) {
        self.ensure_normal();
        let mut lines: Vec<usize> = vec![];
        for s in &self.sels {
            let (a, _) = self.line_col(s.start());
            let (mut b, bc) = self.line_col(s.end());
            if b > a && bc == 0 {
                b -= 1; // a selection ending at a line start does not take that line
            }
            lines.extend(a..=b);
        }
        lines.sort_unstable();
        lines.dedup();
        let unit = self.indent.unit();
        let mut edits = vec![];
        for l in lines {
            let start = self.rope.line_to_char(l);
            if !outdent {
                if self.line_len(l) > 0 {
                    edits.push((start..start, unit.clone()));
                }
            } else {
                let mut it = self.rope.line(l).chars();
                let n = if self.rope.line(l).chars().next() == Some('\t') {
                    1
                } else {
                    it.by_ref().take(unit.len()).take_while(|c| *c == ' ').count()
                };
                if n > 0 {
                    edits.push((start..start + n, String::new()));
                }
            }
        }
        if edits.is_empty() {
            return;
        }
        // selections follow the text: map every end through the edits
        let map = |p: usize, edits: &[(Range<usize>, String)], prefer_after: bool| -> usize {
            let mut shift: isize = 0;
            for (r, t) in edits {
                let tl = t.chars().count() as isize;
                if p > r.end
                    || (p == r.end && (prefer_after || !r.is_empty()))
                        && !(r.is_empty() && p == r.start && !prefer_after)
                {
                    shift += tl - (r.end - r.start) as isize;
                } else if p > r.start {
                    return (r.start as isize + shift) as usize;
                } else {
                    break;
                }
            }
            (p as isize + shift).max(0) as usize
        };
        let sels = self
            .sels
            .iter()
            .map(|s| Sel {
                anchor: map(s.anchor, &edits, s.anchor >= s.head),
                head: map(s.head, &edits, s.head >= s.anchor),
            })
            .collect();
        self.apply(edits, Kind::Other, Some(sels));
    }

    /// Comment or uncomment the selected lines with the line-comment marker `c` (`//`, `#`).
    pub fn toggle_comment(&mut self, c: &str) {
        self.ensure_normal();
        let mut lines: Vec<usize> = vec![];
        for s in &self.sels {
            let (a, _) = self.line_col(s.start());
            let (mut b, bc) = self.line_col(s.end());
            if b > a && bc == 0 {
                b -= 1;
            }
            lines.extend(a..=b);
        }
        lines.sort_unstable();
        lines.dedup();
        // (the start of each line is enough: a huge line is never copied)
        const HEAD: usize = 4096;
        let heads: Vec<(String, bool)> = lines
            .iter()
            .map(|&l| {
                let h: String = self.rope.line(l).chars().take(HEAD).take_while(|c| *c != '\n').collect();
                let blank = h.trim().is_empty() && self.line_len(l) <= HEAD;
                (h, blank)
            })
            .collect();
        let all = heads.iter().filter(|(_, b)| !b).all(|(t, _)| t.trim_start().starts_with(c));
        let mut edits = vec![];
        for (&l, (t, blank)) in lines.iter().zip(&heads) {
            if *blank {
                continue;
            }
            let ls = self.rope.line_to_char(l);
            let ind = t.chars().take_while(|c| *c == ' ' || *c == '\t').count();
            if all {
                let after = &t.trim_start()[c.len()..];
                let n = c.chars().count() + usize::from(after.starts_with(' '));
                edits.push((ls + ind..ls + ind + n, String::new()));
            } else {
                edits.push((ls + ind..ls + ind, format!("{c} ")));
            }
        }
        self.apply(edits, Kind::Other, None);
    }

    pub fn duplicate_line(&mut self) {
        self.ensure_normal();
        let mut edits = vec![];
        let mut seen = vec![];
        for s in &self.sels {
            let (a, _) = self.line_col(s.start());
            let (mut b, bc) = self.line_col(s.end());
            if b > a && bc == 0 {
                b -= 1;
            }
            if seen.contains(&a) {
                continue;
            }
            seen.push(a);
            let from = self.rope.line_to_char(a);
            let to = if b + 1 < self.line_count() { self.rope.line_to_char(b + 1) } else { self.len_chars() };
            let mut t = self.slice_string(from..to);
            if !t.ends_with('\n') {
                t.insert(0, '\n');
            }
            edits.push((to..to, t));
        }
        // the cursors go to the copies
        let mut shift = 0;
        let mut sels = vec![];
        let mut k = 0;
        for s in &self.sels.clone() {
            let (a, _) = self.line_col(s.start());
            let first_seen = self.sels.iter().position(|o| self.line_col(o.start()).0 == a) == Some(k);
            if first_seen && k < edits.len() {
                shift += edits[k].1.chars().count();
            }
            k += usize::from(first_seen);
            sels.push(Sel { anchor: s.anchor + shift, head: s.head + shift });
        }
        self.apply(edits, Kind::Other, Some(sels));
    }

    pub fn delete_line(&mut self) {
        self.ensure_normal();
        let mut ranges: Vec<Range<usize>> = vec![];
        for s in &self.sels {
            let (a, _) = self.line_col(s.start());
            let (mut b, bc) = self.line_col(s.end());
            if b > a && bc == 0 {
                b -= 1;
            }
            let mut from = self.rope.line_to_char(a);
            let to = if b + 1 < self.line_count() { self.rope.line_to_char(b + 1) } else { self.len_chars() };
            if to == self.len_chars() && from > 0 && (to == from || !self.slice_string(from..to).ends_with('\n')) {
                from -= 1; // the last line takes the break before it with it
            }
            match ranges.last_mut() {
                Some(l) if from <= l.end => l.end = l.end.max(to),
                _ => ranges.push(from..to),
            }
        }
        self.apply(ranges.into_iter().map(|r| (r, String::new())).collect(), Kind::Other, None);
    }

    /// Move the selected lines up (`-1`) or down (`1`).
    pub fn move_lines(&mut self, dir: i32) {
        self.ensure_normal();
        if self.sels.len() != 1 {
            return;
        }
        let s = self.sels[0];
        let (a, _) = self.line_col(s.start());
        let (mut b, bc) = self.line_col(s.end());
        if b > a && bc == 0 {
            b -= 1;
        }
        let last = self.line_count() - 1;
        if (dir < 0 && a == 0) || (dir > 0 && b >= last) {
            return;
        }
        let (lo, hi) = if dir < 0 { (a - 1, b) } else { (a, b + 1) };
        let from = self.rope.line_to_char(lo);
        let to = if hi + 1 < self.line_count() { self.rope.line_to_char(hi + 1) } else { self.len_chars() };
        let mut lines: Vec<String> = (lo..=hi).map(|l| self.line_text(l)).collect();
        let had_nl = self.slice_string(from..to).ends_with('\n');
        if dir < 0 {
            lines.rotate_left(1);
        } else {
            lines.rotate_right(1);
        }
        let mut t = lines.join("\n");
        if had_nl {
            t.push('\n');
        }
        // the moved block keeps its relative selection: shift by the length of the line that jumped over it
        let jump = if dir < 0 { self.line_len(a - 1) + 1 } else { self.line_len(b + 1) + 1 } as isize;
        let sh = if dir < 0 { -jump } else { jump };
        let sel =
            Sel { anchor: (s.anchor as isize + sh).max(0) as usize, head: (s.head as isize + sh).max(0) as usize };
        self.apply(vec![(from..to, t)], Kind::Other, Some(vec![sel]));
    }

    // ---------------------------------------------------------------- movement

    pub fn word_left(&self, mut p: usize) -> usize {
        while p > 0 && class(self.rope.char(p - 1)) == Class::Space {
            p -= 1;
        }
        if p > 0 {
            let c = class(self.rope.char(p - 1));
            while p > 0 && class(self.rope.char(p - 1)) == c {
                p -= 1;
            }
        }
        p
    }

    pub fn word_right(&self, mut p: usize) -> usize {
        let n = self.len_chars();
        if p < n {
            let c = class(self.rope.char(p));
            while p < n && class(self.rope.char(p)) == c && c != Class::Space {
                p += 1;
            }
        }
        while p < n && class(self.rope.char(p)) == Class::Space && self.rope.char(p) != '\n' {
            p += 1;
        }
        p
    }

    /// The word around `p` (for a double click).
    pub fn word_at(&self, p: usize) -> Range<usize> {
        let n = self.len_chars();
        if n == 0 {
            return 0..0;
        }
        let p = p.min(n - 1);
        let c = class(self.rope.char(p));
        let (mut a, mut b) = (p, p + 1);
        while a > 0 && class(self.rope.char(a - 1)) == c {
            a -= 1;
        }
        while b < n && class(self.rope.char(b)) == c {
            b += 1;
        }
        a..b
    }

    /// Where the user-perceived character (a grapheme cluster: a letter with its accents, an emoji
    /// sequence, a flag, CR LF) that ends at or before `pos` begins. Looks at a bounded window.
    pub fn prev_grapheme(&self, pos: usize) -> usize {
        let pos = pos.min(self.len_chars());
        if pos == 0 {
            return 0;
        }
        self.cluster_bounds(pos).0
    }

    /// Where the cluster that starts at or after `pos` ends.
    pub fn next_grapheme(&self, pos: usize) -> usize {
        let n = self.len_chars();
        if pos >= n {
            return n;
        }
        self.cluster_bounds(pos).1
    }

    /// (the last cluster boundary before `pos`, the first after it).
    fn cluster_bounds(&self, pos: usize) -> (usize, usize) {
        use unicode_segmentation::UnicodeSegmentation;
        const WINDOW: usize = 48;
        let n = self.len_chars();
        let from = pos.saturating_sub(WINDOW);
        let to = (pos + WINDOW).min(n);
        let s = self.slice_string(from..to);
        let (mut prev, mut next) = (from, to);
        let mut chars = 0;
        for (_, g) in s.grapheme_indices(true) {
            let start = from + chars;
            chars += g.chars().count();
            if start < pos {
                prev = start;
            }
            if start + g.chars().count() > pos && next == to {
                next = start + g.chars().count();
            }
        }
        (prev, next)
    }

    pub fn move_sels(&mut self, m: Motion, extend: bool, page: usize) {
        self.ensure_normal();
        let keep_goal = matches!(m, Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown);
        let goal = self.goal_col;
        let mut new_goal = goal;
        let sels = self.sels.clone();
        let mut out = Vec::with_capacity(sels.len());
        for s in sels {
            let h = s.head;
            let (line, col) = self.line_col(h);
            let target = match m {
                Motion::Left if !extend && !s.is_empty() => s.start(),
                Motion::Right if !extend && !s.is_empty() => s.end(),
                Motion::Left => self.prev_grapheme(h),
                Motion::Right => self.next_grapheme(h),
                Motion::WordLeft => self.word_left(h),
                Motion::WordRight => self.word_right(h),
                Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown => {
                    let g = goal.unwrap_or(col);
                    new_goal = Some(g);
                    let step = if matches!(m, Motion::PageUp | Motion::PageDown) { page.max(1) } else { 1 };
                    let up = matches!(m, Motion::Up | Motion::PageUp);
                    if up && line == 0 {
                        0
                    } else if !up && line + 1 >= self.line_count() {
                        self.len_chars()
                    } else {
                        let nl = if up { line.saturating_sub(step) } else { (line + step).min(self.line_count() - 1) };
                        self.pos(nl, g)
                    }
                }
                Motion::Home => {
                    let first = self.rope.line(line).chars().take_while(|c| *c == ' ' || *c == '\t').count();
                    let ls = self.rope.line_to_char(line);
                    if col == first { ls } else { ls + first }
                }
                Motion::End => self.rope.line_to_char(line) + self.line_len(line),
                Motion::DocStart => 0,
                Motion::DocEnd => self.len_chars(),
            };
            out.push(if extend { Sel { anchor: s.anchor, head: target } } else { Sel::caret(target) });
        }
        self.sels = out;
        self.normalize();
        self.goal_col = if keep_goal { new_goal } else { None };
    }

    pub fn select_all(&mut self) {
        self.sels = vec![Sel { anchor: 0, head: self.len_chars() }];
        self.active = 0;
        self.goal_col = None;
    }

    /// The selected text, one piece per selection joined by newlines (clipboard).
    pub fn selected_text(&self) -> String {
        let parts: Vec<String> =
            self.sels.iter().filter(|s| !s.is_empty()).map(|s| self.slice_string(s.range())).collect();
        parts.join("\n")
    }

    /// Like [`Self::selected_text`], but an empty selection gives an empty line: the pieces stay
    /// in step with the carets (a column selection over short lines).
    pub fn selected_text_per_selection(&self) -> String {
        let parts: Vec<String> = self.sels.iter().map(|s| self.slice_string(s.range())).collect();
        parts.join("\n")
    }

    /// Cut or copy without a selection works on the whole line.
    pub fn expand_empty_to_lines(&mut self) -> bool {
        self.ensure_normal();
        if self.sels.iter().any(|s| !s.is_empty()) {
            return false;
        }
        let sels: Vec<Sel> = self
            .sels
            .iter()
            .map(|s| {
                let (l, _) = self.line_col(s.head);
                let a = self.rope.line_to_char(l);
                let b = if l + 1 < self.line_count() { self.rope.line_to_char(l + 1) } else { self.len_chars() };
                Sel { anchor: a, head: b }
            })
            .collect();
        self.sels = sels;
        true
    }
}

/// Bookmarks, marks and the carets added from several places.
impl Document {
    /// The bookmarked lines, ascending, each once.
    pub fn bookmark_lines(&self) -> Vec<usize> {
        let mut v: Vec<usize> =
            self.anchors.bookmarks.iter().map(|&p| self.rope.char_to_line(p.min(self.len_chars()))).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    pub fn has_bookmark(&self, line: usize) -> bool {
        self.bookmark_lines().binary_search(&line).is_ok()
    }

    /// Set or clear the bookmark of a line; returns whether it is set now.
    pub fn toggle_bookmark(&mut self, line: usize) -> bool {
        let line = line.min(self.line_count().saturating_sub(1));
        if self.has_bookmark(line) {
            let rope = &self.rope;
            self.anchors.bookmarks.retain(|&p| rope.char_to_line(p.min(rope.len_chars())) != line);
            false
        } else {
            let p = self.rope.line_to_char(line);
            self.anchors.bookmarks.push(p);
            self.anchors.bookmarks.sort_unstable();
            self.anchors.bookmarks.dedup();
            true
        }
    }

    pub fn clear_bookmarks(&mut self) {
        self.anchors.bookmarks.clear();
    }

    /// The next (or previous) bookmarked line after `line`, wrapping round.
    pub fn next_bookmark(&self, line: usize, forward: bool) -> Option<usize> {
        let v = self.bookmark_lines();
        if forward {
            v.iter().copied().find(|&l| l > line).or(v.first().copied())
        } else {
            v.iter().rev().copied().find(|&l| l < line).or(v.last().copied())
        }
    }

    /// Replace the marks by these ranges (chars).
    pub fn set_marks(&mut self, r: Vec<Range<usize>>) {
        self.anchors.marks = r;
    }

    /// Add a caret one line above the topmost (`dir < 0`) or below the lowest selection, in the same column.
    pub fn add_caret_vertical(&mut self, dir: i32) {
        self.ensure_normal();
        let base = if dir < 0 { self.sels.first() } else { self.sels.last() };
        let Some(base) = base.copied() else { return };
        let (line, col) = self.line_col(base.head);
        let col = self.goal_col.unwrap_or(col);
        let target = if dir < 0 { line.checked_sub(1) } else { (line + 1 < self.line_count()).then_some(line + 1) };
        let Some(t) = target else { return };
        let at = self.pos(t, col);
        self.add_selection(at..at);
        self.goal_col = Some(col);
    }

    /// Make every empty selection the word it is in or next to. True when any changed.
    pub fn select_words_at_carets(&mut self) -> bool {
        self.ensure_normal();
        let mut changed = false;
        for i in 0..self.sels.len() {
            let s = self.sels[i];
            if s.is_empty() {
                let w = self.word_at(s.head);
                if w.start < w.end && self.rope.slice(w.clone()).chars().any(|c| c.is_alphanumeric() || c == '_') {
                    self.sels[i] = Sel { anchor: w.start, head: w.end };
                    changed = true;
                }
            }
        }
        changed
    }

    /// Add a selection (the new last one, the one the view follows).
    pub fn add_selection(&mut self, r: Range<usize>) {
        self.sels.push(Sel { anchor: r.start, head: r.end });
        self.active = self.sels.len() - 1;
        self.normalize();
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    Home,
    End,
    PageUp,
    PageDown,
    DocStart,
    DocEnd,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Other,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Other
    }
}

/// (row, byte column) after `text` that starts at `p`.
fn advance(p: (usize, usize), text: &str) -> (usize, usize) {
    match text.rfind('\n') {
        None => (p.0, p.1 + text.len()),
        Some(i) => (p.0 + text.matches('\n').count(), text.len() - i - 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(s: &str) -> Document {
        Document::from_str(s)
    }

    #[test]
    fn typing_merges_into_one_undo_step() {
        let mut d = doc("");
        for c in "hello".chars() {
            d.insert_text(&c.to_string());
        }
        assert_eq!(d.text(), "hello");
        assert!(d.is_dirty());
        assert!(d.undo());
        assert_eq!(d.text(), "");
        assert!(!d.is_dirty());
        assert!(d.redo());
        assert_eq!(d.text(), "hello");
        assert_eq!(d.sels, vec![Sel::caret(5)]);
    }

    #[test]
    fn typing_while_a_save_runs_is_never_marked_clean() {
        // review N1, probe A: typing merges into the last undo step, so the depth does not move
        let mut d = doc("");
        for c in "abc".chars() {
            d.insert_text(&c.to_string());
        }
        let (depth, version) = (d.history_depth(), d.version);
        d.insert_text("d");
        assert_eq!(d.history_depth(), depth);
        d.mark_saved(depth, version);
        assert!(d.is_dirty());
        // probe B: undo, then another edit that reaches the same depth
        let mut d = doc("x");
        d.set_sels(vec![Sel::caret(1)]);
        d.insert_text("\n");
        d.insert_text("one");
        let (depth, version) = (d.history_depth(), d.version);
        d.undo();
        d.undo();
        d.insert_text("\n");
        d.insert_text("TWO");
        d.mark_saved(depth, version);
        assert!(d.is_dirty());
        // nothing happened meanwhile: clean
        let mut d = doc("");
        d.insert_text("a");
        let (depth, version) = (d.history_depth(), d.version);
        d.mark_saved(depth, version);
        assert!(!d.is_dirty());
    }

    #[test]
    fn dirty_follows_the_save_point() {
        let mut d = doc("abc");
        d.sels = vec![Sel::caret(3)];
        d.insert_text("d");
        d.mark_clean();
        assert!(!d.is_dirty());
        d.insert_text("\n");
        assert!(d.is_dirty());
        d.undo();
        assert!(!d.is_dirty());
        d.undo();
        assert!(d.is_dirty());
        // a new edit after undoing past the save point: never clean again by undo alone
        d.insert_text("x");
        d.undo();
        assert!(d.is_dirty());
    }

    #[test]
    fn multi_cursor_edit_and_undo() {
        let mut d = doc("a\nb\nc");
        d.sels = vec![Sel::caret(1), Sel::caret(3), Sel::caret(5)];
        d.insert_text("!");
        assert_eq!(d.text(), "a!\nb!\nc!");
        assert_eq!(d.sels, vec![Sel::caret(2), Sel::caret(5), Sel::caret(8)]);
        d.backspace();
        assert_eq!(d.text(), "a\nb\nc");
        d.undo();
        d.undo();
        assert_eq!(d.text(), "a\nb\nc");
        assert_eq!(d.sels, vec![Sel::caret(1), Sel::caret(3), Sel::caret(5)]);
    }

    #[test]
    fn newline_keeps_indent() {
        let mut d = doc("    foo");
        d.sels = vec![Sel::caret(7)];
        d.newline();
        assert_eq!(d.text(), "    foo\n    ");
    }

    #[test]
    fn indent_and_outdent_lines() {
        let mut d = doc("a\nb\nc");
        d.sels = vec![Sel { anchor: 0, head: 5 }];
        d.tab(false);
        assert_eq!(d.text(), "    a\n    b\n    c");
        d.tab(true);
        assert_eq!(d.text(), "a\nb\nc");
        d.undo();
        d.undo();
        assert_eq!(d.text(), "a\nb\nc");
    }

    #[test]
    fn line_commands() {
        let mut d = doc("one\ntwo\nthree");
        d.sels = vec![Sel::caret(5)];
        d.duplicate_line();
        assert_eq!(d.text(), "one\ntwo\ntwo\nthree");
        d.delete_line();
        assert_eq!(d.text(), "one\ntwo\nthree");
        d.sels = vec![Sel::caret(5)];
        d.move_lines(1);
        assert_eq!(d.text(), "one\nthree\ntwo");
        d.move_lines(-1);
        assert_eq!(d.text(), "one\ntwo\nthree");
        d.sels = vec![Sel::caret(10)];
        d.delete_line();
        assert_eq!(d.text(), "one\ntwo");
    }

    #[test]
    fn comments_toggle() {
        let mut d = doc("a\n  b\n\nc");
        d.sels = vec![Sel { anchor: 0, head: 8 }];
        d.toggle_comment("//");
        assert_eq!(d.text(), "// a\n  // b\n\n// c");
        d.toggle_comment("//");
        assert_eq!(d.text(), "a\n  b\n\nc");
    }

    #[test]
    fn motion_and_goal_column() {
        let mut d = doc("abcdef\nab\nabcdef");
        d.sels = vec![Sel::caret(5)];
        d.move_sels(Motion::Down, false, 10);
        assert_eq!(d.sels[0].head, 9); // end of "ab"
        d.move_sels(Motion::Down, false, 10);
        assert_eq!(d.line_col(d.sels[0].head), (2, 5));
        d.move_sels(Motion::DocStart, true, 10);
        assert_eq!(d.sels[0], Sel { anchor: 15, head: 0 });
    }

    #[test]
    fn words() {
        let d = doc("foo_bar  baz.qux");
        assert_eq!(d.word_right(0), 9);
        assert_eq!(d.word_left(16), 13);
        assert_eq!(d.word_at(1), 0..7);
    }

    #[test]
    fn ts_edits_have_byte_positions() {
        let mut d = doc("é\nab");
        d.ts_edits.clear();
        d.sels = vec![Sel::caret(2)];
        d.insert_text("xé");
        let e = d.ts_edits[0];
        assert_eq!((e.start_byte, e.old_end_byte, e.new_end_byte), (3, 3, 6));
        assert_eq!(e.start, (1, 0));
        assert_eq!(e.new_end, (1, 3));
    }

    /// Random edit sequences always undo back to the start and redo to the end.
    #[test]
    fn random_edits_undo_redo() {
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut rnd = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _ in 0..200 {
            let mut d = doc("hello world\nsecond line\n\nlast");
            let start = d.text();
            let steps = 1 + rnd(25);
            for _ in 0..steps {
                let n = d.len_chars();
                match rnd(8) {
                    0 => d.sels = vec![Sel::caret(rnd(n + 1))],
                    1 => d.sels = vec![Sel { anchor: rnd(n + 1), head: rnd(n + 1) }],
                    2 => d.insert_text("é"),
                    3 => d.insert_text("a"),
                    4 => d.newline(),
                    5 => d.backspace(),
                    6 => d.delete_forward(),
                    _ => d.insert_text("xy\nz"),
                }
            }
            let end = d.text();
            while d.undo() {}
            assert_eq!(d.text(), start);
            while d.redo() {}
            assert_eq!(d.text(), end);
        }
    }

    #[test]
    fn bookmarks_and_marks_follow_edits() {
        let mut d = doc("a\nb\nc\nd\n");
        assert!(d.toggle_bookmark(2));
        assert!(d.toggle_bookmark(0));
        assert_eq!(d.bookmark_lines(), vec![0, 2]);
        // a line inserted above pushes the bookmark down
        d.sels = vec![Sel::caret(0)];
        d.insert_text("new\n");
        assert_eq!(d.bookmark_lines(), vec![1, 3]);
        // typing at the start of the bookmarked line keeps it on that line
        d.sels = vec![Sel::caret(d.pos(3, 0))];
        d.insert_text("xx");
        assert_eq!(d.bookmark_lines(), vec![1, 3]);
        // Enter at the start of the line: the bookmark goes with its text
        d.sels = vec![Sel::caret(d.pos(3, 0))];
        d.newline();
        assert_eq!(d.bookmark_lines(), vec![1, 4]);
        // undo puts it back, redo again
        d.undo();
        assert_eq!(d.bookmark_lines(), vec![1, 3]);
        d.redo();
        assert_eq!(d.bookmark_lines(), vec![1, 4]);
        assert_eq!(d.next_bookmark(1, true), Some(4));
        assert_eq!(d.next_bookmark(4, true), Some(1), "wraps");
        assert_eq!(d.next_bookmark(1, false), Some(4), "wraps");
        assert!(!d.toggle_bookmark(1));
        assert_eq!(d.bookmark_lines(), vec![4]);
        // marks: a range follows, and vanishes with its text
        d.set_marks(vec![d.pos(2, 0)..d.pos(2, 1)]);
        d.sels = vec![Sel::caret(0)];
        d.insert_text("12");
        assert_eq!(d.anchors.marks, vec![d.pos(2, 0)..d.pos(2, 1)]);
        d.sels = vec![Sel { anchor: d.pos(2, 0), head: d.pos(2, 1) }];
        d.backspace();
        assert!(d.anchors.marks.is_empty());
    }

    #[test]
    fn a_batch_is_one_undo_step_even_with_moving_coordinates() {
        let mut d = doc("one\ntwo\nthree");
        let before = d.text();
        let m = d.begin_batch();
        d.sels = vec![Sel::caret(0)];
        d.insert_text("A");
        d.sels = vec![Sel::caret(d.pos(1, 0))];
        d.insert_text("BB");
        d.sels = vec![Sel::caret(d.len_chars())];
        d.insert_text("!");
        d.sels = vec![Sel { anchor: 0, head: 2 }];
        d.backspace();
        d.end_batch(m);
        let after = d.text();
        assert_ne!(after, before);
        assert!(d.undo());
        assert_eq!(d.text(), before);
        assert!(!d.can_undo());
        assert!(d.redo());
        assert_eq!(d.text(), after);
        // saved state inside a batch is not reachable, the one before and after are
        let mut d = doc("x");
        d.mark_clean();
        let m = d.begin_batch();
        d.insert_text("1");
        d.insert_text("\n");
        d.end_batch(m);
        assert!(d.is_dirty());
        d.undo();
        assert!(!d.is_dirty());
    }

    #[test]
    fn carets_above_and_below_and_words() {
        let mut d = doc("abc def\nxy\nlonger line");
        d.sels = vec![Sel::caret(5)];
        d.add_caret_vertical(1);
        d.add_caret_vertical(1);
        assert_eq!(d.sels.len(), 3);
        assert_eq!(d.line_col(d.sels[1].head), (1, 2), "short line: caret at its end");
        assert_eq!(d.line_col(d.sels[2].head).0, 2);
        d.sels = vec![Sel::caret(1)];
        assert!(d.select_words_at_carets());
        assert_eq!(d.selected_text(), "abc");
        d.add_selection(8..10);
        assert_eq!(d.sels.len(), 2);
        assert_eq!(d.sels.last().unwrap().range(), 8..10);
    }

    #[test]
    fn a_big_composite_step_undoes_and_redoes_in_slices() {
        let text: String = (0..3000).map(|i| format!("line {i}\n")).collect();
        let mut d = doc(&text);
        let m = d.begin_batch();
        for i in (0..3000).rev() {
            let at = d.pos(i, 0);
            d.apply(vec![(at..at, "> ".into())], Kind::Other, Some(vec![Sel::caret(at)]));
        }
        d.end_batch(m);
        let edited = d.text();
        assert_ne!(edited, text);
        // a zero budget does one step per call
        let mut calls = 1;
        while !d.undo_sliced(std::time::Duration::ZERO) {
            calls += 1;
            assert!(d.slicing());
            // meanwhile nothing can edit the text
            d.sels = vec![Sel::caret(0)];
            d.insert_text("x");
            assert!(calls < 100_000);
        }
        assert!(calls > 100, "{calls}");
        assert_eq!(d.text(), text);
        assert!(!d.slicing() && !d.can_undo() && d.can_redo());
        while !d.redo_sliced(std::time::Duration::ZERO) {}
        assert_eq!(d.text(), edited);
        // and the ordinary way still works on the same history
        assert!(d.undo());
        assert_eq!(d.text(), text);
    }

    #[test]
    fn commands_on_one_huge_line_stay_quick() {
        // 20 million characters on one line: nothing may walk or copy it for a single keystroke
        let text = "ab cd\t".repeat(3_400_000);
        let mut d = Document::from_str(&text);
        d.indent = Indent::Spaces(4);
        let n = d.len_chars();
        let mut time = |what: &str, f: &mut dyn FnMut(&mut Document)| {
            let t = Instant::now();
            f(&mut d);
            let e = t.elapsed();
            assert!(e < Duration::from_millis(600), "{what} took {e:?} on a huge line");
        };
        time("end", &mut |d| {
            d.sels = vec![Sel::caret(n)];
            d.move_sels(Motion::End, false, 10);
        });
        time("home", &mut |d| d.move_sels(Motion::Home, false, 10));
        time("type", &mut |d| d.insert_text("x"));
        time("backspace", &mut |d| d.backspace());
        time("enter", &mut |d| {
            d.sels = vec![Sel::caret(n / 2)];
            d.newline();
        });
        time("undo", &mut |d| {
            d.undo();
        });
        time("comment", &mut |d| {
            d.sels = vec![Sel::caret(5)];
            d.toggle_comment("//");
        });
    }
}
