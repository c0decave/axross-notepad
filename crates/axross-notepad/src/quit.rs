//! Quitting: the menu's Quit, Ctrl+Q (Cmd+Q on macOS), the window's close button and *Restart now*
//! all come here. While there is unsaved text, a change in a comparison, a save or a replace still
//! running, or an update being downloaded, the program asks first. Unsaved text is normally kept for
//! the next start (the session): the window says so, and before it closes it writes the session and
//! looks whether that worked. A signal (SIGTERM, SIGINT) never asks (`signals.rs`).

use std::sync::{Arc, Mutex};

use axross_notepad_update::Installed;
use egui::{Key, RichText};

use axross_notepad_core::session::Release;

use crate::app::App;
use crate::bg::Bg;
use crate::tab::Body;
use crate::theme;

/// Quit: Ctrl+Q (Cmd+Q on macOS).
pub const QUIT: egui::KeyboardShortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, Key::Q);

/// Quit's keys pressed this frame, taken from the events: exactly Ctrl+Q (Cmd+Q) - not with Shift or
/// Alt as well (AltGr+Q is how "@" is typed on a German keyboard under Windows).
pub fn take_quit(i: &mut egui::InputState) -> bool {
    let mut found = false;
    i.events.retain(|e| {
        let quit = matches!(
            e,
            egui::Event::Key { key: Key::Q, pressed: true, modifiers, .. } if modifiers.matches_exact(QUIT.modifiers)
        );
        found |= quit;
        !quit
    });
    found
}

/// Where the window hands the update to start to `main`, which starts it once the window is gone.
pub type RestartSlot = Arc<Mutex<Option<Installed>>>;

#[derive(Default)]
pub struct QuitState {
    /// The question is shown.
    pub asking: bool,
    /// "Save all" was answered: the quit goes on once everything is saved.
    then_go: bool,
    /// The answer was given: the next close goes through.
    pub allow: bool,
    /// The question is about *Restart now*: the program to start afterwards.
    pub restart: Option<Installed>,
    /// The session could not be written: said, and quitting then loses what was not written.
    pub write_error: Option<String>,
    /// The session being written before the close (on a thread of its own).
    writing: Option<Bg<std::io::Result<()>>>,
}

/// What a quit now would meet.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pending {
    /// The names of the tabs with unsaved text.
    pub unsaved: Vec<String>,
    /// How many of them have a file that "Save all" writes.
    pub saveable: usize,
    /// Changes in a comparison: they are not part of the session.
    pub compare: bool,
    /// A save, a replace or a macro still running.
    pub busy: bool,
}

impl App {
    /// Whether unsaved text comes back at the next start of a plain quit.
    fn keeps_text(&self) -> bool {
        // (a window beside another one: what it leaves is offered again by the next start)
        self.settings.restore_session || self.separate
    }

    pub fn pending(&self) -> Pending {
        let mut p = Pending::default();
        for t in &self.tabs {
            // (also a tab still loading: a reload, or the stored text of the run before)
            if t.unsaved() {
                p.unsaved.push(t.title.clone());
                p.saveable += usize::from(t.path.is_some() && matches!(t.body, Body::Text(_)));
            }
            match &t.body {
                Body::Text(x) => p.busy |= x.save.is_some() || x.queued_save.is_some() || x.doc.slicing(),
                Body::Diff(d) => p.compare |= d.left.doc.is_dirty() || d.right.doc.is_dirty(),
                Body::Loading(_) | Body::Large(_) | Body::Failed(_) => {}
            }
        }
        p.busy |= !self.edit_jobs.is_empty()
            || self.macro_run.is_some()
            || !self.open_replace.is_empty()
            || self.results.fif.replace_job.is_some()
            || self.results.fif.undo_job.is_some();
        p
    }

    /// Whether the close needs a question first. *Restart now* keeps unsaved text in any case.
    fn must_ask(&self, restart: bool) -> bool {
        let p = self.pending();
        p.compare || p.busy || self.updater.quit_cuts_off().is_some() || (!restart && !p.unsaved.is_empty())
    }

    /// Quit (menu, Ctrl+Q / Cmd+Q).
    pub fn request_quit(&mut self) {
        // (a quit or restart already under way goes on as it was)
        if self.quit.writing.is_some() {
            return;
        }
        self.quit.restart = None;
        if self.quit.allow || !self.must_ask(false) {
            self.close_window();
        } else {
            self.ask_quit();
        }
    }

    /// *Restart now*: asked only when something would be lost.
    pub fn request_restart(&mut self, installed: Installed) {
        // (a window beside another editor cannot hand its session to the next program: the new
        // version runs from the next start)
        if self.separate {
            self.say(t!("update.in_place", version = installed.version.to_string()));
            return;
        }
        self.quit.restart = Some(installed);
        if self.must_ask(true) {
            self.ask_quit();
        } else {
            self.finish_quit();
        }
    }

    fn close_window(&mut self) {
        self.quit.allow = true;
        self.ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
    }

    fn ask_quit(&mut self) {
        self.quit.asking = true;
        self.quit.write_error = None;
        self.ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Minimized(false));
        self.ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
        self.ctx.request_repaint();
    }

    /// The close after a yes: the session is written and looked at first (on a thread: a disk that
    /// hangs does not freeze the window), so that "kept" is true. A failure is said and the window
    /// stays (asked again, the user may still go).
    pub(crate) fn finish_quit(&mut self) {
        let restart = self.quit.restart.is_some();
        // (the user was told the text is not kept and went on: it is discarded, so the next start
        // does not offer it)
        if self.quit.asking && !restart && !self.keeps_text() {
            for t in &self.tabs {
                if t.unsaved() {
                    self.store.release_backup(t.id, Release::Discarded);
                }
            }
        }
        let keeps = restart || !self.pending().unsaved.is_empty() && self.keeps_text();
        self.quit.asking = false;
        if !keeps || self.quit.write_error.is_some() {
            self.go();
            return;
        }
        let write = self.session_job(vec![], restart);
        self.quit.writing = Some(Bg::spawn(&self.ctx, "quit-write", move |_| write()));
    }

    /// The session is written: the window may go.
    pub(crate) fn poll_quit(&mut self) {
        let Some(job) = self.quit.writing.as_mut() else { return };
        let Some(written) = job.poll_or(|| Err(std::io::Error::other(t!("error.no_reader")))) else { return };
        self.quit.writing = None;
        match written {
            Ok(()) => self.go(),
            Err(e) => {
                log::error!("the session could not be written: {}", axross_notepad_core::esc(&e));
                self.quit.asking = true;
                self.quit.write_error = Some(e.to_string());
            }
        }
    }

    fn go(&mut self) {
        if let Some(installed) = self.quit.restart.clone() {
            *self.restart_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(installed); // gui-ok: main takes it only after the window is gone
        }
        self.close_window();
    }

    /// The window's close (its button, the desktop): held and asked about when something is at
    /// stake - a signal's never (a logout is not held up by a question).
    pub(crate) fn hold_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.quit.allow {
            return;
        }
        if crate::signals::ended_by_signal() {
            let p = self.pending();
            if p.compare || p.busy {
                log::warn!("ended by a signal: changes in a comparison or a running replace are not kept");
            }
            return;
        }
        if self.quit.writing.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        } else if self.must_ask(false) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.quit.restart = None;
            self.ask_quit();
        }
    }

    /// Ctrl+Q / Cmd+Q, each frame (also from a text field or a dialog).
    pub(crate) fn quit_keys(&mut self, ctx: &egui::Context) {
        // (egui's own Quit keys off: they closed the window past the question and the exact keys)
        if ctx.options(|o| !o.quit_shortcuts.is_empty()) {
            ctx.options_mut(|o| o.quit_shortcuts.clear());
        }
        if ctx.input_mut(take_quit) && !self.quit.asking && self.quit.writing.is_none() {
            self.request_quit();
        }
    }

    pub(crate) fn quit_dialog(&mut self, ctx: &egui::Context) {
        if !self.quit.asking || self.quit.writing.is_some() {
            return;
        }
        let restart = self.quit.restart.is_some();
        // (everything is saved after "Save all": the quit asked for goes on. A question whose reason
        // ended by itself waits for its answer)
        if self.quit.then_go && !self.must_ask(restart) && self.quit.write_error.is_none() {
            self.finish_quit();
            return;
        }
        let p = if self.dark() { &theme::DARK } else { &theme::LIGHT };
        let pending = self.pending();
        let update = self.updater.quit_cuts_off();
        let kept = restart || self.keeps_text();
        let lost = pending.compare || !kept && !pending.unsaved.is_empty() || self.quit.write_error.is_some();
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("axn-quit-ask")).show(ctx, |ui| {
            ui.set_max_width(460.0);
            let title = if restart { t!("quit.restart.title") } else { t!("quit.title") };
            ui.label(RichText::new(title).strong().color(p.ink));
            ui.add_space(6.0);
            if !pending.unsaved.is_empty() {
                ui.label(t!("quit.unsaved", count = pending.unsaved.len()));
                for name in pending.unsaved.iter().take(6) {
                    ui.label(RichText::new(name).color(p.muted));
                }
                if pending.unsaved.len() > 6 {
                    ui.label(RichText::new(t!("quit.more", count = pending.unsaved.len() - 6)).color(p.muted));
                }
                ui.label(if kept { t!("quit.kept") } else { t!("quit.not_kept") });
            }
            if pending.compare {
                ui.label(t!("quit.compare"));
            }
            if pending.busy {
                ui.label(t!("quit.busy"));
            }
            if let Some(why) = &update {
                ui.label(why);
            }
            if let Some(e) = &self.quit.write_error {
                ui.label(RichText::new(t!("quit.write_failed", reason = e.as_str())).color(p.bad));
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let cancel = ui.button(t!("button.cancel"));
                if ui.memory(|m| m.focused().is_none()) {
                    cancel.request_focus();
                }
                if cancel.clicked() {
                    answer = Some(Answer::Cancel);
                }
                if pending.saveable > 0 && !pending.busy && ui.button(t!("quit.save_all")).clicked() {
                    answer = Some(Answer::SaveAll);
                }
                let go = if restart {
                    if lost || pending.busy { t!("quit.restart.discard") } else { t!("update.restart") }
                } else if pending.busy || update.is_some() {
                    t!("quit.anyway")
                } else if lost {
                    t!("quit.discard")
                } else if pending.unsaved.is_empty() {
                    t!("menu.file.quit")
                } else {
                    t!("quit.keep")
                };
                if ui.button(go).clicked() {
                    answer = Some(Answer::Go);
                }
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                answer = Some(Answer::Cancel);
            }
        });
        match answer {
            Some(Answer::Go) => self.finish_quit(),
            Some(Answer::SaveAll) => {
                self.quit.then_go = true;
                let dirty: Vec<usize> = (0..self.tabs.len())
                    .filter(|&i| {
                        self.tabs[i].path.is_some() && matches!(&self.tabs[i].body, Body::Text(x) if x.doc.is_dirty())
                    })
                    .collect();
                for i in dirty {
                    self.save(i, None);
                }
            }
            Some(Answer::Cancel) => self.quit = QuitState::default(),
            None => {}
        }
    }
}

enum Answer {
    Cancel,
    SaveAll,
    Go,
}
