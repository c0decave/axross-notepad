//! GUI tests of the data-safety fixes: a save never writes half an operation, a changed file
//! is not overwritten unasked, unsaved text survives a failed restore, and a file system that
//! does not answer cannot freeze the window.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use axross_notepad_core::doc::Kind;
use egui_kittest::kittest::Queryable;
use axross_notepad_core::encoding::Encoding;
use axross_notepad_core::fsops::{FsOps, RealFs};
use axross_notepad_core::loader::{Loaded, Progress, Stamp};

use crate::gui_tests::{Env, FRAME, H, harness, step, text, until};
use crate::app::App;
use crate::tab::{Body, Notice};

fn tt<'a>(h: &'a mut H<'_>) -> &'a mut crate::tab::TextTab {
    h.state_mut().text().unwrap()
}

/// A file system whose calls wait at a gate until it is opened: a mount that does not answer.
struct Stall {
    open: Arc<(Mutex<bool>, Condvar)>,
    stalled_calls: Arc<AtomicBool>,
}

impl Stall {
    fn wait(&self) {
        self.stalled_calls.store(true, Ordering::Relaxed);
        let (m, cv) = &*self.open;
        let mut g = m.lock().unwrap();
        while !*g {
            g = cv.wait(g).unwrap();
        }
    }
}

impl FsOps for Stall {
    fn canonicalize(&self, p: &Path) -> io::Result<PathBuf> {
        self.wait();
        RealFs.canonicalize(p)
    }
    fn len(&self, p: &Path) -> io::Result<u64> {
        self.wait();
        RealFs.len(p)
    }
    fn ascii_compatible(&self, p: &Path) -> bool {
        self.wait();
        RealFs.ascii_compatible(p)
    }
    fn load(&self, p: &Path, f: Option<Encoding>, pr: &Progress) -> io::Result<Loaded> {
        self.wait();
        RealFs.load(p, f, pr)
    }
    fn stamp(&self, p: &Path) -> io::Result<Stamp> {
        self.wait();
        RealFs.stamp(p)
    }
}

#[test]
fn a_file_system_that_does_not_answer_never_freezes_the_window() {
    let env = Env::new("stall");
    let f = env.file("a.txt", b"hello\n");
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let called = Arc::new(AtomicBool::new(false));
    h.state_mut().fs = Arc::new(Stall { open: gate.clone(), stalled_calls: called.clone() });
    h.state_mut().open_path(&f);
    // a second of frames while the mount hangs: every one is quick, the tab says "Opening"
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(1200) {
        let d = step(&mut h);
        assert!(d < Duration::from_millis(100), "a frame took {d:?} while the file system hung");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(called.load(Ordering::Relaxed), "the worker did reach the file system");
    assert!(matches!(h.state().tabs.last().unwrap().body, Body::Loading(_)));
    // the mount answers: the file opens
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    until(&mut h, "load after the stall", 20, FRAME, |a| matches!(a.tabs.last().unwrap().body, Body::Text(_)));
    assert_eq!(text(&h), "hello\n");
}

#[test]
fn saving_during_a_sliced_undo_waits_and_writes_the_final_text() {
    let env = Env::new("slicesave");
    let f = env.file("a.txt", b"base\n");
    let mut h = harness(&env, false);
    h.state_mut().open_path(&f);
    until(&mut h, "load", 20, FRAME, |a| matches!(a.tabs[0].body, Body::Text(_)));
    {
        let t = tt(&mut h);
        let marker = t.doc.begin_batch();
        for i in 0..1500 {
            let n = t.doc.len_chars();
            t.doc.apply(vec![(n..n, format!("line {i}\n"))], Kind::Other, None);
        }
        t.doc.end_batch(marker);
        t.after_edit();
    }
    // save the full text first, then undo the whole batch in slices
    h.state_mut().save(0, None);
    until(
        &mut h,
        "first save",
        20,
        FRAME,
        |a| matches!(&a.tabs[0].body, Body::Text(t) if t.save.is_none() && !t.doc.is_dirty()),
    );
    {
        let t = tt(&mut h);
        assert!(!t.doc.undo_sliced(Duration::ZERO), "the undo is half done");
        assert!(t.doc.slicing());
        t.after_edit();
    }
    let before = std::fs::read(&f).unwrap();
    h.state_mut().save(0, None);
    // not written now: queued
    assert_eq!(std::fs::read(&f).unwrap(), before);
    assert!(tt(&mut h).queued_save.is_some());
    until(
        &mut h,
        "the undo and the save finish",
        30,
        FRAME,
        |a| matches!(&a.tabs[0].body, Body::Text(t) if !t.doc.slicing() && t.queued_save.is_none() && t.save.is_none() && !t.doc.is_dirty()),
    );
    // the file holds the text after the undo (the original), and it is what the window shows
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "base\n");
    assert_eq!(text(&h), "base\n");
}

#[test]
fn a_file_changed_on_disk_is_not_overwritten_unasked() {
    let env = Env::new("extchange");
    let f = env.file("a.txt", b"one\n");
    let mut h = harness(&env, false);
    h.state_mut().open_path(&f);
    until(&mut h, "load", 20, FRAME, |a| matches!(a.tabs[0].body, Body::Text(_)));
    {
        let t = tt(&mut h);
        t.doc.insert_text("mine ");
        t.after_edit();
    }
    std::fs::write(&f, b"theirs, longer\n").unwrap();
    h.state_mut().save(0, None);
    until(
        &mut h,
        "save refused",
        20,
        FRAME,
        |a| matches!(&a.tabs[0].body, Body::Text(t) if t.save.is_none() && t.notices.contains(&Notice::SaveChanged)),
    );
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "theirs, longer\n");
    assert!(tt(&mut h).doc.is_dirty());
    // the user says overwrite
    tt(&mut h).force_overwrite = true;
    h.state_mut().save(0, None);
    until(
        &mut h,
        "overwritten",
        20,
        FRAME,
        |a| matches!(&a.tabs[0].body, Body::Text(t) if t.save.is_none() && !t.doc.is_dirty()),
    );
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "mine one\n");
}

#[test]
fn unsaved_text_survives_when_its_file_cannot_be_read_on_restore() {
    let env = Env::new("restorefail");
    let f = env.file("a.txt", "h\u{e9}llo\n".as_bytes());
    {
        let mut h = harness(&env, false);
        h.state_mut().open_path(&f);
        until(&mut h, "load", 20, FRAME, |a| matches!(a.tabs[0].body, Body::Text(_)));
        let t = tt(&mut h);
        t.doc.insert_text("unsaved words ");
        t.after_edit();
        h.state_mut().persist_now();
    }
    // meanwhile the file is replaced by one that is not UTF-8 (the restore forces UTF-8)
    std::fs::write(&f, b"h\xe9llo caf\xe9\n").unwrap();
    let mut h = harness(&env, true);
    until(&mut h, "restore", 20, FRAME, |a| !a.tabs.is_empty() && !matches!(a.tabs[0].body, Body::Loading(_)));
    assert!(matches!(h.state().tabs[0].body, Body::Text(_)), "not an error page");
    assert!(text(&h).starts_with("unsaved words "), "the typed text is there: {:?}", text(&h));
    assert!(tt(&mut h).doc.is_dirty());
    // and it stays backed up: a persist round does not delete it
    h.state_mut().persist_now();
    let mut h2 = harness(&env, true);
    until(&mut h2, "restore again", 20, FRAME, |a| !a.tabs.is_empty() && !matches!(a.tabs[0].body, Body::Loading(_)));
    assert!(text(&h2).starts_with("unsaved words "));
}

#[test]
fn a_session_that_does_not_parse_brings_the_unsaved_texts_back() {
    let env = Env::new("badsession");
    {
        let mut h = harness(&env, false);
        h.state_mut().new_tab();
        h.run_steps(2);
        let t = tt(&mut h);
        t.doc.insert_text("precious");
        t.after_edit();
        h.state_mut().persist_now();
    }
    let store = env.dir.join("store").join("state");
    std::fs::write(store.join("session.json"), r#"{"version":9,"tabs":"new format"}"#).unwrap();
    let mut h = harness(&env, true);
    h.run_steps(3);
    assert_eq!(h.state().tabs.len(), 1);
    assert_eq!(text(&h), "precious");
    h.state_mut().persist_now();
    assert!(std::fs::read_dir(store.join("backups")).unwrap().count() >= 1, "the backup is still there");
}

#[test]
fn a_single_line_of_millions_of_characters_keeps_every_frame_short() {
    let env = Env::new("longline");
    let line = "key\t= \"value\", ".repeat(1_200_000);
    let f = env.file("long.json", line.as_bytes());
    let mut h = harness(&env, false);
    h.state_mut().open_path(&f);
    until(&mut h, "load", 60, FRAME, |a| matches!(a.tabs[0].body, Body::Text(_)));
    h.run_steps(3);
    // to the end, type, select to the start, a click far to the right: all of it per frame
    for (m, k) in [
        (egui::Modifiers::COMMAND, egui::Key::End),
        (egui::Modifiers::NONE, egui::Key::ArrowLeft),
        (egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::Home),
        (egui::Modifiers::NONE, egui::Key::Home),
    ] {
        h.key_press_modifiers(m, k);
        let d = step(&mut h);
        assert!(d < Duration::from_millis(300), "{k:?} took {d:?}");
        let d = step(&mut h);
        assert!(d < Duration::from_millis(300), "the frame after {k:?} took {d:?}");
    }
    h.event(egui::Event::Text("x".into()));
    let d = step(&mut h);
    assert!(d < Duration::from_millis(300), "typing took {d:?}");
    until(
        &mut h,
        "the helper answers",
        30,
        FRAME,
        |a| matches!(&a.tabs[0].body, Body::Text(t) if t.hl.has_tree() || t.hl.failed().is_some()),
    );
}

#[test]
fn a_heavy_regex_compiles_on_a_worker_not_in_the_frame() {
    let env = Env::new("regexworker");
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    type_text_(&mut h, "some text to search through\n");
    h.state_mut().open_find(false);
    h.state_mut().find.opts.regex = true;
    h.state_mut().find.opts.pattern = r"(\w{50}){10}|[\p{L}\p{N}]{500}".into();
    h.state_mut().find.on_changed();
    let t0 = Instant::now();
    while h.state().find.compiled_for.as_ref() != Some(&h.state().find.opts) {
        assert!(t0.elapsed() < Duration::from_secs(30), "never compiled");
        let d = step(&mut h);
        assert!(d < Duration::from_millis(100), "a frame took {d:?} while the pattern compiled");
        std::thread::sleep(Duration::from_millis(3));
    }
}

fn type_text_(h: &mut H, s: &str) {
    h.event(egui::Event::Text(s.into()));
    h.step();
}

#[test]
fn more_cursors_without_the_keys_a_window_manager_takes() {
    let env = Env::new("wmkeys");
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    for (i, l) in ["aa", "bb", "cc"].iter().enumerate() {
        if i > 0 {
            h.key_press(egui::Key::Enter);
            h.step();
        }
        type_text_(&mut h, l);
    }
    tt(&mut h).doc.sels = vec![axross_notepad_core::doc::Sel::caret(1)];
    tt(&mut h).view.want_focus = true;
    h.run_steps(8);
    let m = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT | egui::Modifiers::ALT;
    h.key_press_modifiers(m, egui::Key::ArrowDown);
    h.step();
    h.step();
    assert_eq!(tt(&mut h).doc.sels.len(), 2, "Ctrl+Shift+Alt+Down adds a cursor");
    // with the setting on, plain Ctrl+Alt+Down is left alone
    h.state_mut().settings.wm_safe_keys = true;
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::ALT, egui::Key::ArrowDown);
    h.step();
    assert_eq!(tt(&mut h).doc.sels.len(), 2);
    h.key_press_modifiers(m, egui::Key::ArrowDown);
    h.step();
    assert_eq!(tt(&mut h).doc.sels.len(), 3);
    type_text_(&mut h, "X");
    assert_eq!(text(&h), "aXa\nbXb\ncXc");
}

#[test]
fn the_editor_canvas_is_a_text_input_with_the_current_line_and_position() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let env = Env::new("a11y");
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    tt(&mut h).view.want_focus = true;
    h.run_steps(2);
    type_text_(&mut h, "first line");
    h.key_press(egui::Key::Enter);
    h.step();
    type_text_(&mut h, "second line here");
    h.run_steps(3);
    let node = h.get_by_role(egui::accesskit::Role::MultilineTextInput);
    let n = node.accesskit_node();
    assert!(n.label().is_some_and(|l| l.starts_with("Text editor")));
    assert_eq!(n.value().as_deref(), Some("second line here"));
    assert!(n.description().is_some_and(|d| d.contains("Line 2 of 2, column 17")), "{:?}", n.description());
}

/// Unsaved text whose file was changed, or deleted and made again: Ctrl+S asks - also after a
/// reload that failed, and after a restart.
#[test]
fn a_file_made_again_or_changed_before_a_restart_is_not_overwritten_unasked() {
    let refused = |h: &mut H, f: &std::path::Path| {
        h.state_mut().save(0, None);
        until(
            h,
            "save refused",
            20,
            FRAME,
            |a| matches!(&a.tabs[0].body, Body::Text(t) if t.save.is_none() && t.notices.contains(&Notice::SaveChanged)),
        );
        assert_eq!(std::fs::read_to_string(f).unwrap(), "theirs, longer\n");
    };
    let loaded = |a: &App| !a.tabs.is_empty() && matches!(a.tabs[0].body, Body::Text(_));
    for restart in [false, true] {
        let env = Env::new(if restart { "changedrestart" } else { "madeagain" });
        let f = env.file("a.txt", b"one\n");
        let mut h = harness(&env, false);
        h.state_mut().open_path(&f);
        until(&mut h, "load", 20, FRAME, loaded);
        {
            let t = tt(&mut h);
            t.doc.insert_text("mine ");
            t.after_edit();
        }
        if restart {
            h.state_mut().persist_now();
            drop(h);
            std::fs::write(&f, b"theirs, longer\n").unwrap();
            let mut h = harness(&env, true);
            until(&mut h, "restore", 20, FRAME, loaded);
            refused(&mut h, &f);
        } else {
            std::fs::remove_file(&f).unwrap();
            h.state_mut().reload(0, None);
            until(&mut h, "reload fails", 20, FRAME, loaded);
            std::fs::write(&f, b"theirs, longer\n").unwrap();
            refused(&mut h, &f);
        }
    }
}

/// Saving a side of a compare is a save like any other: a file changed outside is not written over
/// unasked, and what is typed while the save runs stays unsaved.
#[test]
fn a_compare_side_does_not_overwrite_a_changed_file_unasked() {
    let env = Env::new("diffchanged");
    let f = env.file("a.txt", b"one\n");
    let other = env.file("b.txt", b"two\n");
    let mut h = harness(&env, false);
    h.state_mut().open_path(&f);
    until(&mut h, "load", 20, FRAME, |a| matches!(a.tabs[0].body, Body::Text(_)));
    h.state_mut().compare_with_file(&other, false);
    until(&mut h, "compare", 20, FRAME, |a| matches!(a.tabs[a.active].body, Body::Diff(_)));
    fn left(a: &mut App) -> &mut crate::diff_view::Side {
        let Body::Diff(d) = &mut a.tabs[1].body else { panic!("a compare tab") };
        &mut d.left
    }
    let saved = |a: &App| matches!(&a.tabs[1].body, Body::Diff(d) if d.left.save.is_none());
    let asked = |a: &App| matches!(a.modal, Some(crate::app::Modal::ConfirmOverwriteSide(_, false, _)));
    left(h.state_mut()).doc.insert_text("mine ");
    std::fs::write(&f, b"theirs, longer\n").unwrap();
    h.state_mut().save_diff_side(1, false, false);
    until(&mut h, "save over", 20, FRAME, saved);
    h.run_steps(2);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "theirs, longer\n");
    assert!(asked(h.state()), "not asked");
    assert!(left(h.state_mut()).doc.is_dirty());
    h.get_by_label("Overwrite").click();
    h.run_steps(2);
    // (typed while the save runs)
    left(h.state_mut()).doc.insert_text("more ");
    until(&mut h, "overwritten", 20, FRAME, saved);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "mine one\n");
    assert!(left(h.state_mut()).doc.is_dirty(), "the later text counts as saved");
    // the next save knows the file as it was just written
    h.state_mut().save_diff_side(1, false, false);
    until(&mut h, "again", 20, FRAME, saved);
    assert!(h.state().modal.is_none() && !left(h.state_mut()).doc.is_dirty());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "mine more one\n");
}
