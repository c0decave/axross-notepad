//! The rule for stored unsaved text (`Store::release_backup`): it goes only after the user chose to
//! discard it, or after it was written to the file and read back. Single cases, then random runs of
//! everything a user and the outside world can do.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use axross_notepad_core::session::Release;
use axross_notepad_update::{Installed, Version};
use egui_kittest::kittest::Queryable;

use crate::app::{App, Modal};
use crate::gui_tests::{Env, harness};
use crate::tab::{Body, Notice};

/// An app without a window: the tests call what the window's clicks call.
fn app(env: &Env, restore: bool) -> App {
    crate::gui_tests::english();
    App::new(&egui::Context::default(), env.store(), restore)
}

/// Poll until nothing is loading or saving.
fn pump(a: &mut App) {
    let start = Instant::now();
    loop {
        a.poll();
        let busy = a.tabs.iter().any(|t| match &t.body {
            Body::Loading(_) => true,
            Body::Text(x) => x.save.is_some(),
            _ => false,
        });
        if !busy {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "still busy");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn text_of(a: &App, i: usize) -> Option<String> {
    a.tabs.get(i).and_then(|t| t.held_text()).map(|x| x.doc.rope.to_string())
}

/// The tab's text, or (still loading) the stored one.
fn text_or_stored(a: &App, i: usize) -> Option<String> {
    text_of(a, i).or_else(|| a.store.read_backup(a.tabs[i].id).map(|r| r.to_string()))
}

fn all_texts(a: &App) -> Vec<String> {
    (0..a.tabs.len()).filter_map(|i| text_of(a, i)).collect()
}

fn type_in(a: &mut App, i: usize, s: &str) {
    a.active = i;
    let t = a.text().expect("a text tab");
    let n = t.doc.len_chars();
    t.doc.sels = vec![axross_notepad_core::doc::Sel::caret(n)];
    t.doc.insert_text(s);
    t.after_edit();
}

fn open(a: &mut App, p: &Path) -> usize {
    a.open_path(p);
    pump(a);
    a.active
}

/// The window closes by a signal or is gone after a quit: the session is written.
fn close(mut a: App) {
    a.persist_now();
}

/// The process dies: only what was written already is there.
fn crash(mut a: App) {
    a.flush();
}

/// A window with unsaved text in `a.txt`, closed; and the next one, whose tab is still loading.
fn restoring(env: &Env) -> (App, PathBuf) {
    let p = env.file("a.txt", b"on disk\n");
    let mut a = app(env, true);
    let i = open(&mut a, &p);
    type_in(&mut a, i, "typed");
    close(a);
    let a = app(env, true);
    assert!(matches!(a.tabs[0].body, Body::Loading(_)));
    assert_eq!(a.pending().unsaved, ["a.txt"], "counted while it loads");
    (a, p)
}

fn stored(env: &Env) -> Vec<String> {
    let s = env.store();
    s.orphan_backups(&[]).into_iter().filter_map(|i| s.read_backup(i)).map(|r| r.to_string()).collect()
}

#[test]
fn closing_a_tab_that_is_still_restoring_asks_first() {
    let env = Env::new("keep-close-loading");
    let (mut a, p) = restoring(&env);
    a.close_tab(0, false);
    assert!(matches!(a.modal, Some(Modal::ConfirmClose(_))), "asked");
    assert_eq!(all_texts(&a), ["on disk\ntyped"], "and the text is shown");
    assert_eq!(stored(&env), ["on disk\ntyped"]);
    // cancelled: it stays; it can be saved
    a.modal = None;
    a.save(0, None);
    pump(&mut a);
    assert_eq!(std::fs::read(&p).unwrap(), b"on disk\ntyped");
}

#[test]
fn cancelling_a_restore_shows_the_text_and_cancelling_a_load_drops_the_tab() {
    let env = Env::new("keep-cancel");
    let (mut a, p) = restoring(&env);
    a.cancel_load(0);
    assert_eq!(all_texts(&a), ["on disk\ntyped"]);
    assert!(a.tabs[0].unsaved());
    a.flush();
    assert_eq!(stored(&env), ["on disk\ntyped"]);
    // a plain load cancelled: gone
    let other = env.file("b.txt", b"b\n");
    a.open_path(&other);
    a.cancel_load(1);
    assert_eq!(a.tabs.len(), 1);
    assert!(p.exists());
}

#[test]
fn the_cancel_button_of_a_loading_tab_keeps_unsaved_text() {
    let env = Env::new("keep-cancel-button");
    let p = env.file("a.txt", b"on disk\n");
    let mut a = app(&env, true);
    let i = open(&mut a, &p);
    type_in(&mut a, i, "typed");
    close(a);
    // (a read that does not answer)
    let session = env.store().load_session().unwrap().tabs[0].clone();
    let mut h = harness(&env, true);
    let t = h.state_mut();
    let mut load = crate::tab::start_load(&t.ctx, t.fs.clone(), &p, None, Some(session), u64::MAX);
    load.job = crate::bg::Bg::spawn(&t.ctx, "never", |cancel| {
        while !cancel.load(std::sync::atomic::Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_secs(3600));
        Err(std::io::Error::other("never"))
    });
    t.tabs[0].body = Body::Loading(load);
    h.run_steps(2);
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(all_texts(h.state()), ["on disk\ntyped"]);
}

#[test]
fn an_untitled_text_of_the_run_before_is_asked_about() {
    let env = Env::new("keep-untitled");
    let mut a = app(&env, true);
    a.new_tab();
    type_in(&mut a, 0, "never saved");
    close(a);
    let mut a = app(&env, true);
    a.close_tab(0, false);
    assert!(matches!(a.modal, Some(Modal::ConfirmClose(_))));
    assert_eq!(a.tabs.len(), 1);
    assert_eq!(a.pending().unsaved.len(), 1);
}

#[test]
fn a_file_that_became_a_link_to_another_open_file_keeps_its_text() {
    #[cfg(unix)]
    {
        let env = Env::new("keep-symlink");
        let (p, q) = (env.file("a.txt", b"a\n"), env.file("b.txt", b"b\n"));
        let mut a = app(&env, true);
        open(&mut a, &p);
        let i = open(&mut a, &q);
        type_in(&mut a, i, "typed");
        close(a);
        std::fs::remove_file(&q).unwrap();
        std::os::unix::fs::symlink(&p, &q).unwrap();
        let mut a = app(&env, true);
        pump(&mut a);
        assert!(all_texts(&a).contains(&"b\ntyped".to_string()), "{:?}", all_texts(&a));
        let kept = a.tabs.iter().find(|t| t.unsaved()).unwrap();
        assert!(kept.path.is_none(), "a tab of its own: a save cannot write over the other file");
        close(a);
        let mut a = app(&env, true);
        pump(&mut a);
        assert!(all_texts(&a).contains(&"b\ntyped".to_string()));
        // the same while the window runs, at a reload
        let env = Env::new("keep-symlink-reload");
        let (p, q) = (env.file("a.txt", b"a\n"), env.file("b.txt", b"b\n"));
        let mut a = app(&env, true);
        open(&mut a, &p);
        let i = open(&mut a, &q);
        type_in(&mut a, i, "typed");
        std::fs::remove_file(&q).unwrap();
        std::os::unix::fs::symlink(&p, &q).unwrap();
        a.reload(i, None);
        pump(&mut a);
        assert!(all_texts(&a).contains(&"b\ntyped".to_string()), "{:?}", all_texts(&a));
    }
}

#[test]
fn a_reload_asks_and_a_reload_that_fails_or_is_cancelled_keeps_the_text() {
    let env = Env::new("keep-reload");
    let p = env.file("a.txt", b"one\n");
    let mut a = app(&env, true);
    let i = open(&mut a, &p);
    type_in(&mut a, i, "typed");
    a.request_reload(i, None);
    assert!(matches!(a.modal, Some(Modal::ConfirmReload(..))), "asked");
    assert_eq!(all_texts(&a), ["one\ntyped"]);
    a.modal = None;
    // cancelled
    a.reload(i, None);
    assert_eq!(a.pending().unsaved, ["a.txt"], "still unsaved while it is read");
    a.flush();
    assert_eq!(stored(&env), ["one\ntyped"]);
    a.cancel_load(i);
    assert_eq!(all_texts(&a), ["one\ntyped"]);
    // the file is gone
    std::fs::remove_file(&p).unwrap();
    a.reload(i, None);
    pump(&mut a);
    assert_eq!(all_texts(&a), ["one\ntyped"]);
    assert!(a.tabs[0].held_text().unwrap().notices.contains(&Notice::DiskGone));
    // a second reload while one is under way changes nothing
    std::fs::write(&p, "two\n").unwrap();
    a.reload(0, None);
    a.reload(0, None);
    pump(&mut a);
    assert_eq!(all_texts(&a), ["two\n"], "the reload the user chose happens");
    // the window dies while a reload is under way
    type_in(&mut a, 0, "more");
    a.reload(0, None);
    crash(a);
    let mut a = app(&env, true);
    pump(&mut a);
    assert_eq!(all_texts(&a), ["two\nmore"]);
}

#[test]
fn the_reload_question_in_the_window() {
    let env = Env::new("keep-reload-button");
    let p = env.file("a.txt", b"one\n");
    let mut h = harness(&env, false);
    h.state_mut().open_path(&p);
    pump(h.state_mut());
    type_in(h.state_mut(), 0, "typed");
    h.state_mut().request_reload(0, None);
    h.run_steps(2);
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(all_texts(h.state()), ["one\ntyped"]);
    h.state_mut().request_reload(0, None);
    h.run_steps(2);
    h.get_by_label("Reload and discard").click();
    h.run_steps(2);
    pump(h.state_mut());
    assert_eq!(all_texts(h.state()), ["one\n"]);
}

#[test]
fn with_restore_off_a_signal_or_a_crash_still_offers_the_text_and_a_discard_does_not() {
    let env = Env::new("keep-off");
    let p = env.file("a.txt", b"one\n");
    let mut a = app(&env, false);
    a.settings.restore_session = false;
    open(&mut a, &env.file("clean.txt", b"c\n"));
    let i = open(&mut a, &p);
    type_in(&mut a, i, "typed");
    a.new_tab();
    type_in(&mut a, 2, "untitled");
    close(a);
    // only the unsaved ones come back
    let mut a = app(&env, false);
    pump(&mut a);
    assert_eq!(all_texts(&a), ["one\ntyped", "untitled"]);
    // quit, told that the text is not kept: discarded
    a.request_quit();
    assert!(a.quit.asking);
    a.finish_quit();
    close(a);
    let a = app(&env, false);
    assert!(a.tabs.is_empty() && stored(&env).is_empty(), "{:?}", stored(&env));
}

#[test]
fn a_new_tab_never_writes_over_a_stored_text_and_one_the_session_does_not_name_is_offered() {
    let env = Env::new("keep-orphan");
    let mut a = app(&env, true);
    a.new_tab();
    close(a);
    // (stored just before a crash: the session does not know the tab yet)
    env.store().write_backup(1, &"orphan".into()).unwrap();
    let mut a = app(&env, true);
    assert_eq!(all_texts(&a), ["orphan"]);
    a.new_tab();
    type_in(&mut a, 1, "new");
    a.flush();
    assert_eq!(stored(&env), ["orphan", "new"]);
}

#[test]
fn a_stored_text_that_cannot_be_read_is_left_alone() {
    let env = Env::new("keep-unreadable");
    let (a, _) = restoring(&env);
    drop(a);
    let id = env.store().orphan_backups(&[])[0];
    let file = env.store().dir.join("backups").join(format!("{id}.txt"));
    std::fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
    let mut a = app(&env, true);
    pump(&mut a);
    a.flush();
    if !a.tabs.is_empty() {
        a.close_tab(0, false);
    }
    close(a);
    assert_eq!(std::fs::read(&file).unwrap(), [0xff, 0xfe, 0x00]);
}

#[test]
fn two_tabs_of_one_path_both_come_back() {
    let env = Env::new("keep-same-path");
    let (p, q) = (env.file("a.txt", b"a\n"), env.file("b.txt", b"b\n"));
    let mut a = app(&env, true);
    open(&mut a, &p);
    let i = open(&mut a, &q);
    type_in(&mut a, i, "typed");
    // "save as" onto the file of the other tab fails to be the only one of that path
    a.tabs[i].path = Some(a.tabs[0].path.clone().unwrap());
    close(a);
    let mut a = app(&env, true);
    pump(&mut a);
    assert!(all_texts(&a).contains(&"b\ntyped".to_string()), "{:?}", all_texts(&a));
}

#[test]
fn closing_a_tab_that_failed_to_load_keeps_its_stored_text() {
    let env = Env::new("keep-failed");
    let mut a = app(&env, true);
    env.store().write_backup(7, &"kept".into()).unwrap();
    a.open_path(&env.dir.join("missing"));
    pump(&mut a);
    a.tabs[0].id = 7;
    a.close_tab(0, true);
    assert_eq!(stored(&env), ["kept"]);
    env.store().release_backup(7, Release::Discarded);
    assert!(stored(&env).is_empty());
}

#[test]
fn a_backup_that_cannot_be_written_is_said_and_tried_again() {
    let env = Env::new("keep-retry");
    let mut a = app(&env, true);
    a.new_tab();
    let blocked = env.store().dir.join("backups");
    std::fs::create_dir_all(env.store().dir).unwrap();
    std::fs::write(&blocked, "in the way").unwrap();
    type_in(&mut a, 0, "typed");
    a.flush();
    assert!(a.toast.as_ref().is_some_and(|t| t.0.contains("could not be backed up")), "{:?}", a.toast);
    a.toast = None;
    a.flush();
    assert!(a.toast.is_none(), "said once");
    std::fs::remove_file(&blocked).unwrap();
    // (no further edit: it is tried again all the same)
    a.flush();
    assert_eq!(stored(&env), ["typed"]);
}

#[test]
fn a_stored_text_newer_than_the_session_counts_as_unsaved() {
    for restore in [true, false] {
        let env = Env::new(&format!("keep-newer-{restore}"));
        let p = env.file("a.txt", b"a\n");
        let mut a = app(&env, true);
        open(&mut a, &p);
        a.flush();
        let id = a.tabs[0].id;
        drop(a);
        // (written just before a crash: the session still says the tab is clean)
        env.store().write_backup(id, &"a\ntyped".into()).unwrap();
        let mut a = app(&env, restore);
        pump(&mut a);
        a.flush();
        assert_eq!(all_texts(&a), ["a\ntyped"], "restore {restore}");
        assert_eq!(stored(&env), ["a\ntyped"]);
    }
}

#[test]
fn an_undo_half_done_releases_nothing() {
    let env = Env::new("keep-half-undo");
    let p = env.file("a.txt", b"base\n");
    let mut a = app(&env, true);
    let i = open(&mut a, &p);
    let t = a.text().unwrap();
    let marker = t.doc.begin_batch();
    for n in 0..1500 {
        let at = t.doc.len_chars();
        t.doc.apply(vec![(at..at, format!("line {n}\n"))], axross_notepad_core::doc::Kind::Other, None);
    }
    t.doc.end_batch(marker);
    t.after_edit();
    a.flush();
    assert_eq!(stored(&env).len(), 1);
    assert!(!a.text().unwrap().doc.undo_sliced(Duration::ZERO), "half done");
    assert!(a.tabs[i].held_text().unwrap().doc.slicing());
    a.flush();
    assert_eq!(stored(&env).len(), 1, "kept until the undo is over");
}

#[test]
fn cancelling_the_reload_of_a_clean_file_keeps_the_tab() {
    let env = Env::new("keep-reload-clean");
    let p = env.file("a.txt", b"a\n");
    let mut a = app(&env, true);
    let i = open(&mut a, &p);
    a.reload(i, None);
    a.cancel_load(i);
    assert_eq!(all_texts(&a), ["a\n"]);
}

#[test]
fn a_session_that_cannot_be_written_in_the_background_is_tried_again() {
    let env = Env::new("keep-session-retry");
    let mut a = app(&env, true);
    let session = env.store().dir.join("session.json");
    std::fs::create_dir_all(&session).unwrap();
    a.new_tab();
    a.flush();
    std::fs::remove_dir(&session).unwrap();
    let start = Instant::now();
    while !session.is_file() {
        a.poll();
        assert!(start.elapsed() < Duration::from_secs(10), "not tried again");
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ------------------------------------------------------------------ the guards of quitting

#[test]
fn what_a_quit_would_meet() {
    let env = Env::new("keep-pending");
    let p = env.file("a.txt", b"a\n");
    let mut a = app(&env, false);
    let i = open(&mut a, &p);
    assert_eq!(a.pending(), Default::default());
    // a save, a queued save, a macro, a replace under way
    if let Body::Text(x) = &mut a.tabs[i].body {
        x.queued_save = Some(None);
    }
    assert!(a.pending().busy);
    if let Body::Text(x) = &mut a.tabs[i].body {
        x.queued_save = None;
        x.save = Some(crate::bg::Bg::spawn(&a.ctx, "t", |_| Err(std::io::Error::other("x"))));
    }
    assert!(a.pending().busy);
    if let Body::Text(x) = &mut a.tabs[i].body {
        x.save = None;
    }
    a.open_replace.push((p.clone(), 0, 0, crate::bg::Bg::spawn(&a.ctx, "t", |_| (vec![], 0))));
    assert!(a.pending().busy);
    a.open_replace.clear();
    let id = a.tabs[i].id;
    let run = axross_notepad_core::macros::Run::new(
        &a.text().unwrap().doc,
        vec![],
        axross_notepad_core::macros::Repeat::Times(1),
    );
    a.macro_run = Some(crate::app::MacroJob { tab_id: id, run, total: None });
    assert!(a.pending().busy);
    a.macro_run = None;
    a.text().unwrap().doc = axross_notepad_core::doc::Document::from_str("a\n");
    // changes in a comparison
    a.compare_with_disk();
    pump(&mut a);
    let start = Instant::now();
    while !a.tabs.iter().any(|t| matches!(t.body, Body::Diff(_))) {
        step_app(&mut a);
        assert!(start.elapsed() < Duration::from_secs(20));
    }
    assert!(!a.pending().compare);
    for t in &mut a.tabs {
        if let Body::Diff(d) = &mut t.body {
            d.left.doc.insert_text("x");
        }
    }
    assert!(a.pending().compare);
    a.request_quit();
    assert!(a.quit.asking);
}

fn step_app(a: &mut App) {
    a.poll();
    std::thread::sleep(Duration::from_millis(2));
}

#[test]
fn a_quit_under_way_is_not_disturbed() {
    let env = Env::new("keep-writing");
    let dir = env.dir.join("bin");
    let installed = Installed {
        path: dir.join("p"),
        previous: dir.join("p.previous"),
        sha256: [0; 32],
        version: Version(99, 0, 0),
    };
    let mut a = app(&env, false);
    a.new_tab();
    type_in(&mut a, 0, "typed");
    a.separate = true;
    a.request_restart(installed.clone());
    assert!(a.quit.restart.is_none() && !a.quit.allow && !a.quit.asking, "not from a separate window");
    // (a separate window's text is offered again: it counts as kept)
    a.settings.restore_session = false;
    a.request_quit();
    a.finish_quit();
    assert!(!stored(&env).is_empty() || a.quit_is_writing(), "kept, not discarded");
    a.quit = Default::default();
    a.separate = false;
    a.request_restart(installed);
    assert!(a.quit_is_writing());
    a.request_quit();
    assert!(a.quit.restart.is_some(), "a second quit does not turn a restart into a quit");
    // the close button while it is written
    let ctx = a.ctx.clone();
    let mut input = egui::RawInput::default();
    input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
    let mut out = ctx.run_ui(input, |ui| a.hold_close(ui.ctx()));
    out.textures_delta.clear();
    assert!(out.viewport_output.values().any(|v| v.commands.contains(&egui::ViewportCommand::CancelClose)));
    // held also where nothing else would hold it: nothing unsaved, the restart being written
    let env = Env::new("keep-writing-clean");
    let mut a = app(&env, false);
    a.new_tab();
    a.request_restart(Installed {
        path: env.dir.join("p"),
        previous: env.dir.join("q"),
        sha256: [0; 32],
        version: Version(99, 0, 0),
    });
    let ctx = a.ctx.clone();
    let mut input = egui::RawInput::default();
    input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
    let mut out = ctx.run_ui(input, |ui| a.hold_close(ui.ctx()));
    out.textures_delta.clear();
    assert!(out.viewport_output.values().any(|v| v.commands.contains(&egui::ViewportCommand::CancelClose)));
}

#[test]
fn the_note_of_a_restart_is_written_only_with_the_session_and_kept_for_it() {
    let env = Env::new("keep-note");
    let mut a = app(&env, false);
    a.new_tab();
    type_in(&mut a, 0, "typed");
    let backups = env.store().dir.join("backups");
    std::fs::create_dir_all(env.store().dir).unwrap();
    std::fs::write(&backups, "in the way").unwrap();
    assert!(a.session_job(vec![], true)().is_err());
    assert!(!env.store().restore_once(), "the write failed: no note");
    std::fs::remove_file(&backups).unwrap();
    a.session_job(vec![], true)().unwrap();
    assert!(env.store().restore_once());
    drop(a);
    // closed for a restart: the note stays for the next one; closed by the user: it goes
    let mut a = app(&env, false);
    *a.restart_slot.lock().unwrap() = Some(Installed {
        path: env.dir.join("p"),
        previous: env.dir.join("q"),
        sha256: [0; 32],
        version: Version(99, 0, 0),
    });
    a.persist_now();
    assert!(env.store().restore_once());
    drop(a);
    close(app(&env, false));
    assert!(!env.store().restore_once());
}

#[cfg(unix)]
#[test]
fn files_handed_over_while_the_window_closes_are_in_the_session() {
    use axross_notepad_core::instance::{self, Role, Transport};
    let env = Env::new("keep-late");
    let p = env.file("late.txt", b"late\n");
    let state = env.dir.join("instance");
    let mut a = app(&env, false);
    let Role::Primary(primary) = instance::acquire_at(&state, None, &[], &[], Transport::native()) else {
        panic!("the first is the editor")
    };
    a.instance = Some(primary);
    assert!(matches!(
        instance::acquire_at(&state, None, std::slice::from_ref(&p), &[], Transport::native()),
        Role::Forwarded
    ));
    a.persist_now();
    let s = env.store().load_session().unwrap();
    assert!(s.tabs.iter().any(|t| t.path.as_deref() == Some(p.as_path())), "{:?}", s.tabs);
}

#[test]
fn a_question_whose_reason_ends_by_itself_waits_for_the_answer() {
    let env = Env::new("keep-reason-ends");
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.state_mut().updater.pretend_downloading();
    h.state_mut().request_quit();
    h.run_steps(2);
    assert!(h.state().quit.asking);
    h.state_mut().updater.stage = crate::updater::Stage::Idle;
    h.run_steps(3);
    assert!(h.state().quit.asking && !h.state().quit.allow, "the window does not close by itself");
}

// ------------------------------------------------------------------ random runs

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

struct World {
    env: Env,
    a: Option<App>,
    files: Vec<PathBuf>,
    /// Typed, and neither saved nor discarded.
    live: BTreeSet<String>,
    /// Typed since the last write that was waited for: a process that dies may lose these.
    unwritten: BTreeSet<String>,
    restore: bool,
    count: usize,
    log: Vec<String>,
    seed: u64,
}

impl World {
    fn app(&mut self) -> &mut App {
        self.a.as_mut().unwrap()
    }

    fn tokens(&self, text: &str) -> Vec<String> {
        self.live.iter().filter(|t| text.contains(t.as_str())).cloned().collect()
    }

    fn discard_text(&mut self, text: Option<String>) {
        if let Some(text) = text {
            for t in self.tokens(&text) {
                self.live.remove(&t);
            }
        }
    }

    /// The tokens that are in a file were saved.
    fn saved(&mut self) {
        for f in &self.files.clone() {
            if let Ok(s) = std::fs::read_to_string(f) {
                self.discard_text(Some(s));
            }
        }
        for n in 0..self.count {
            if let Ok(s) = std::fs::read_to_string(self.env.dir.join(format!("u{n}.txt"))) {
                self.discard_text(Some(s));
            }
        }
    }

    fn check(&mut self, when: &str) {
        let a = self.a.as_ref().unwrap();
        let mut all = all_texts(a).join("\n");
        all.push_str(&stored(&self.env).join("\n"));
        let lost: Vec<&String> = self.live.iter().filter(|t| !all.contains(t.as_str())).collect();
        assert!(lost.is_empty(), "seed {}: lost {lost:?} {when}\n{}", self.seed, self.log.join("\n"));
    }

    fn start(&mut self) {
        self.a = Some(app(&self.env, self.restore));
        self.check("after a start");
    }

    fn some_tab(&mut self, r: &mut Rng) -> Option<usize> {
        let n = self.app().tabs.len();
        (n > 0).then(|| r.below(n))
    }

    /// Save tab `i` as the user would.
    fn save(&mut self, i: usize, force: bool) {
        self.count += 1;
        let new = self.env.dir.join(format!("u{}.txt", self.count));
        self.count += 1;
        let a = self.app();
        let to = a.tabs[i].path.is_none().then_some(new);
        if force && let Body::Text(x) = &mut a.tabs[i].body {
            x.force_overwrite = true;
        }
        a.save(i, to);
    }

    fn close_tab(&mut self, i: usize, r: &mut Rng) {
        self.app().close_tab(i, false);
        let a = self.app();
        let Some(Modal::ConfirmClose(id)) = a.modal else { return };
        a.modal = None;
        let Some(i) = a.tabs.iter().position(|t| t.id == id) else { return };
        match r.below(3) {
            0 => {
                self.save(i, false);
                self.app().pending_close.push(id);
                pump(self.app());
                self.app().poll();
                self.log.push("  ... saved".into());
            }
            1 => {
                let text = text_of(a, i);
                self.app().close_tab(i, true);
                self.discard_text(text);
                self.log.push("  ... discarded".into());
            }
            _ => self.log.push("  ... kept".into()),
        }
    }

    fn quit(&mut self, restart: bool, r: &mut Rng) {
        let seed = self.seed;
        let installed = Installed {
            path: self.env.dir.join("program"),
            previous: self.env.dir.join("program.previous"),
            sha256: [0; 32],
            version: Version(99, 0, 0),
        };
        let a = self.app();
        if restart {
            a.request_restart(installed);
        } else {
            a.request_quit();
        }
        if a.quit.asking {
            if r.below(3) == 0 {
                a.quit = Default::default();
                return;
            }
            let keeps = restart || a.settings.restore_session;
            let gone: Vec<String> =
                (0..a.tabs.len()).filter(|&i| a.tabs[i].unsaved()).filter_map(|i| text_or_stored(a, i)).collect();
            a.finish_quit();
            if !keeps {
                self.log.push("  ... discarding".into());
                for t in gone {
                    self.discard_text(Some(t));
                }
            }
        }
        let a = self.app();
        let start = Instant::now();
        while !a.quit.allow {
            a.poll_quit();
            assert!(a.quit.write_error.is_none(), "seed {seed}: {:?}", a.quit.write_error);
            assert!(start.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(1));
        }
        close(self.a.take().unwrap());
        self.unwritten.clear();
        self.start();
    }

    fn step(&mut self, r: &mut Rng) {
        let op = r.below(27);
        let k = r.below(self.files.len());
        let j = (k + 1 + r.below(self.files.len() - 1)) % self.files.len();
        let tab = self.some_tab(r);
        self.log.push(format!("op {op} file {k}/{j} tab {tab:?}"));
        match op {
            0 => {
                if self.app().tabs.len() < 6 {
                    self.app().new_tab();
                }
            }
            1 | 2 => {
                let p = self.files[k].clone();
                if self.app().tabs.len() < 6 {
                    self.app().open_path(&p);
                    if r.below(3) > 0 {
                        pump(self.app());
                    }
                }
            }
            3..=5 => {
                let Some(i) = tab else { return };
                if matches!(self.app().tabs[i].body, Body::Text(_)) {
                    self.count += 1;
                    let token = format!("<{}>", self.count);
                    type_in(self.app(), i, &token);
                    self.unwritten.insert(token.clone());
                    self.live.insert(token);
                }
            }
            6 => {
                let Some(i) = tab else { return };
                if matches!(self.app().tabs[i].body, Body::Text(_)) {
                    self.save(i, r.below(3) == 0);
                    pump(self.app());
                    self.saved();
                }
            }
            7 => {
                let Some(i) = tab else { return };
                self.close_tab(i, r);
                self.saved();
            }
            8 => {
                let Some(i) = tab else { return };
                self.app().request_reload(i, None);
                let a = self.app();
                let mut chosen = None;
                if let Some(Modal::ConfirmReload(..)) = a.modal {
                    a.modal = None;
                    if r.below(2) == 0 {
                        chosen = text_of(a, i);
                        a.reload(i, None);
                    }
                }
                if let Some(text) = chosen {
                    match r.below(3) {
                        0 => self.app().cancel_load(i),
                        _ => {
                            pump(self.app());
                            // (discarded only when the reload happened)
                            let now = all_texts(self.app()).join("\n");
                            for t in self.tokens(&text) {
                                if !now.contains(&t) {
                                    self.live.remove(&t);
                                }
                            }
                        }
                    }
                }
            }
            9 => {
                let Some(i) = tab else { return };
                self.app().cancel_load(i);
            }
            10 => {
                self.app().check_disk_now();
                self.app().poll();
                std::thread::sleep(Duration::from_millis(2));
                pump(self.app());
            }
            11 => {
                let f = self.files[k].clone();
                let _ = std::fs::remove_file(&f).or_else(|_| std::fs::remove_dir(&f));
                match r.below(4) {
                    0 => {}
                    1 => std::fs::create_dir(&f).unwrap(),
                    2 => {
                        #[cfg(unix)]
                        std::os::unix::fs::symlink(&self.files[j], &f).unwrap();
                    }
                    _ => std::fs::write(&f, format!("outside {}\n", self.log.len())).unwrap(),
                }
            }
            12 => {
                self.app().flush();
                self.unwritten.clear();
            }
            // a write under way, not waited for
            20 => self.app().start_persist(),
            // the process dies at once: what was typed since the last write may be lost, nothing else
            21 => {
                // (a write under way is waited for: its thread would outlive the "process" here)
                self.app().settle();
                drop(self.a.take());
                for t in std::mem::take(&mut self.unwritten) {
                    self.live.remove(&t);
                }
                self.restore = r.below(3) > 0;
                self.start();
            }
            // "save as" onto one of the files (perhaps one that is open in another tab)
            22 => {
                let Some(i) = tab else { return };
                if matches!(self.app().tabs[i].body, Body::Text(_)) {
                    let to = self.files[j].clone();
                    self.app().save(i, Some(to));
                    pump(self.app());
                    self.saved();
                }
            }
            // typing while a save runs
            23 => {
                let Some(i) = tab else { return };
                if matches!(self.app().tabs[i].body, Body::Text(_)) {
                    self.save(i, false);
                    self.count += 1;
                    let token = format!("<{}>", self.count);
                    type_in(self.app(), i, &token);
                    self.unwritten.insert(token.clone());
                    self.live.insert(token);
                    pump(self.app());
                    self.saved();
                }
            }
            // files open as large (read-only), or do not
            24 => {
                let a = self.app();
                a.settings.large_file_bytes = if r.below(2) == 0 { 4 } else { 1 << 30 };
                a.store.save_settings(&a.settings).unwrap();
            }
            25 => {
                let Some(i) = tab else { return };
                self.app().load_large_for_editing(i);
                if r.below(2) == 0 {
                    pump(self.app());
                }
            }
            13 => {
                crash(self.a.take().unwrap());
                self.unwritten.clear();
                self.restore = r.below(3) > 0;
                self.start();
            }
            14 => {
                close(self.a.take().unwrap());
                self.unwritten.clear();
                self.restore = r.below(3) > 0;
                self.start();
            }
            15 | 16 => self.quit(false, r),
            17 => self.quit(true, r),
            18 => {
                crash(self.a.take().unwrap());
                self.unwritten.clear();
                std::fs::write(self.env.store().dir.join("session.json"), "{ damaged").unwrap();
                self.start();
            }
            19 => {
                let a = self.app();
                a.settings.restore_session = r.below(3) > 0;
                a.store.save_settings(&a.settings).unwrap();
            }
            _ => pump(self.app()),
        }
        self.check("after a step");
    }
}

fn random_run(seed: u64) {
    let env = Env::new(&format!("keep-random-{seed}"));
    let files = (0..3).map(|i| env.file(&format!("f{i}.txt"), format!("file {i}\n").as_bytes())).collect();
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut w = World {
        env,
        a: None,
        files,
        live: BTreeSet::new(),
        unwritten: BTreeSet::new(),
        restore: true,
        count: 0,
        log: vec![],
        seed,
    };
    w.start();
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for _ in 0..60 {
            w.step(&mut r);
        }
        // at the end, everything comes back on the screen (or is in a file)
        close(w.a.take().unwrap());
        w.restore = seed.is_multiple_of(2);
        w.a = Some(app(&w.env, w.restore));
        pump(w.app());
        let mut all = all_texts(w.a.as_ref().unwrap()).join("\n");
        for f in &w.files {
            all.push_str(&std::fs::read_to_string(f).unwrap_or_default());
        }
        let lost: Vec<&String> = w.live.iter().filter(|t| !all.contains(t.as_str())).collect();
        assert!(lost.is_empty(), "lost at the end: {lost:?}");
    }));
    if let Err(e) = run {
        eprintln!("--- failed with seed {seed} (AXN_SEED_FROM={seed} AXN_SEEDS=1)\n{}", w.log.join("\n"));
        std::panic::resume_unwind(e);
    }
}

/// `AXN_SEEDS` runs of 60 random steps, from seed `AXN_SEED_FROM`.
#[test]
fn random_runs_never_lose_unsaved_text() {
    let var = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let (from, n) = (var("AXN_SEED_FROM", 1), var("AXN_SEEDS", 24));
    for seed in from..from + n {
        random_run(seed);
    }
}

impl App {
    fn quit_is_writing(&self) -> bool {
        !self.quit.allow && !self.quit.asking
    }
}
