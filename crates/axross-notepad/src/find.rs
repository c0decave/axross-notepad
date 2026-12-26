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
}

pub enum Step {
    Found { range: Range<usize>, wrapped: bool },
    NotFound,
    Cancelled,
}

impl Find {
    pub fn compile(&mut self) -> Option<&Regex> {
        if self.opts.pattern.is_empty() {
            self.error = None;
            self.regex = None;
            return None;
        }
        match self.opts.compile() {
            Ok(r) => {
                self.error = None;
                if self.regex.as_ref().map(|x| x.as_str()) != Some(r.as_str()) {
                    self.regex = Some(r);
                }
            }
            Err(e) => {
                self.error = Some(e);
                self.regex = None;
            }
        }
        self.regex.as_ref()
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
