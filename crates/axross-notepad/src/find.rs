//! Find and replace in the current document: the bar's state and the jobs it
//! starts. Searches run on a thread against a snapshot of the text; the bar
//! shows what is going on and can cancel.

use std::ops::Range;
use std::sync::atomic::AtomicBool;

use axross_notepad_core::regex::Regex;
use axross_notepad_core::ropey::Rope;
use axross_notepad_core::search::{self, Options};

use crate::bg::Bg;

#[derive(Default)]
pub struct Find {
    pub open: bool,
    pub replace_mode: bool,
    pub opts: Options,
    pub replace: String,
    pub focus: bool,
    pub error: Option<String>,
    pub step: Option<Bg<Step>>,
    pub count: Option<Bg<(usize, bool)>>,
    pub total: Option<usize>,
    /// What the count and the visible matches were computed for.
    pub counted_for: Option<(u64, u64, Options)>,
    pub status: String,
    pub visible: Vec<Range<usize>>,
    pub visible_key: Option<(u64, usize, usize, Options)>,
    pub replace_all: Option<Bg<(u64, Vec<(Range<usize>, String)>)>>,
    pub regex: Option<Regex>,
    /// The options `regex` and `error` were made for.
    pub compiled_for: Option<Options>,
    /// A compile on a worker (a heavy pattern never stops a frame), started after a short pause in typing.
    pub compile_job: Option<Bg<(Options, Result<Regex, String>)>>,
    pub compile_due: Option<std::time::Instant>,
}

pub enum Step {
    Found { range: Range<usize>, wrapped: bool },
    NotFound,
    Cancelled,
}

impl Find {
    /// The compiled search for the current options (made now, only if no worker has done it yet:
    /// for a key that asks for a result at once; the cache makes a second call free).
    pub fn compile(&mut self) -> Option<&Regex> {
        if self.opts.pattern.is_empty() {
            self.error = None;
            self.regex = None;
            self.compiled_for = None;
            return None;
        }
        if self.compiled_for.as_ref() != Some(&self.opts) {
            let r = self.opts.compile();
            self.set_compiled(self.opts.clone(), r);
        }
        self.regex.as_ref()
    }

    /// The compiled search if it is for the current options; never compiles (a worker is asked to).
    pub fn current(&mut self) -> Option<&Regex> {
        if self.opts.pattern.is_empty() {
            return None;
        }
        if self.compiled_for.as_ref() != Some(&self.opts) {
            if self.compile_due.is_none() && self.compile_job.is_none() {
                self.on_changed();
            }
            return None;
        }
        self.regex.as_ref()
    }

    fn set_compiled(&mut self, o: Options, r: Result<Regex, String>) {
        match r {
            Ok(r) => {
                self.error = None;
                self.regex = Some(r);
            }
            Err(e) => {
                self.error = Some(e);
                self.regex = None;
            }
        }
        self.compiled_for = Some(o);
    }

    /// The pattern or an option was edited: compile it on a worker after a pause.
    pub fn on_changed(&mut self) {
        self.compile_job = None;
        self.compile_due = Some(std::time::Instant::now() + std::time::Duration::from_millis(120));
        self.visible_key = None;
    }

    /// Start or collect the worker compile. True when a fresh pattern is ready (run the incremental search).
    pub fn poll_compile(&mut self, ctx: &egui::Context) -> bool {
        if let Some(due) = self.compile_due {
            if std::time::Instant::now() >= due {
                self.compile_due = None;
                if self.opts.pattern.is_empty() {
                    self.error = None;
                    self.regex = None;
                    self.compiled_for = None;
                } else if self.compiled_for.as_ref() != Some(&self.opts) {
                    let o = self.opts.clone();
                    self.compile_job = Some(Bg::spawn(ctx, "regex", move |_| (o.clone(), o.compile())));
                }
            } else {
                ctx.request_repaint_after(due - std::time::Instant::now());
            }
        }
        if let Some(j) = self.compile_job.as_mut() {
            if let Some((o, r)) = j.poll() {
                self.compile_job = None;
                if o == self.opts {
                    self.set_compiled(o, r);
                    return self.error.is_none();
                }
            }
        }
        false
    }

    pub fn busy(&self) -> bool {
        self.step.is_some() || self.replace_all.is_some()
    }
}

/// Find the next (or previous) match from a char position, wrapping once.
pub fn spawn_step(ctx: &egui::Context, rope: Rope, re: Regex, from: usize, forward: bool) -> Bg<Step> {
    Bg::spawn(ctx, "find", move |cancel: &AtomicBool| {
        let first = if forward {
            search::find_next(&rope, &re, from, cancel)
        } else {
            search::find_prev(&rope, &re, from, cancel)
        };
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Step::Cancelled;
        }
        if let Some(range) = first {
            return Step::Found { range, wrapped: false };
        }
        let second = if forward {
            search::find_next(&rope, &re, 0, cancel)
        } else {
            search::find_prev(&rope, &re, rope.len_chars(), cancel)
        };
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Step::Cancelled;
        }
        match second {
            Some(range) => Step::Found { range, wrapped: true },
            None => Step::NotFound,
        }
    })
}

pub fn spawn_count(ctx: &egui::Context, rope: Rope, re: Regex) -> Bg<(usize, bool)> {
    Bg::spawn(ctx, "count", move |cancel| {
        let (_, n) = search::find_all(&rope, &re, 0..rope.len_chars(), 0, cancel);
        (n, cancel.load(std::sync::atomic::Ordering::Relaxed))
    })
}

pub fn spawn_replace_all(
    ctx: &egui::Context,
    rope: Rope,
    version: u64,
    re: Regex,
    template: String,
    expand: bool,
) -> Bg<(u64, Vec<(Range<usize>, String)>)> {
    Bg::spawn(ctx, "replace", move |cancel| (version, search::replace_all_edits(&rope, &re, &template, expand, cancel)))
}
