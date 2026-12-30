//! The update and the quit question against the window: unsaved text and the session survive an
//! update and a rollback; nothing is asked of GitHub before the user says so; nothing is lost by
//! quitting.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axross_notepad_update::testing::{FakeGitHub, Scratch, keypair, linux, public, release};
use axross_notepad_update::{self as update, Fetch, FirstStart, Installed, Reply, Version};
use egui_kittest::kittest::Queryable;

use crate::app::App;
use crate::gui_tests::{Env, H, harness, step, until};
use crate::tab::Body;
use crate::updater::{Source, Stage, Updater};

struct Shared(Arc<FakeGitHub>);
impl Fetch for Shared {
    fn get(&self, url: &str) -> Result<Reply, String> {
        self.0.get(url)
    }
}

fn texts(h: &H) -> Vec<(String, String)> {
    h.state()
        .tabs
        .iter()
        .filter_map(|t| match &t.body {
            Body::Text(x) => Some((t.title.clone(), x.doc.rope.to_string())),
            _ => None,
        })
        .collect()
}

fn loaded(h: &mut H) {
    until(h, "loading", 20, Duration::from_millis(500), |a| a.tabs.iter().all(|t| !matches!(t.body, Body::Loading(_))));
}

fn closed(h: &H) -> bool {
    h.output().viewport_output.values().any(|v| v.commands.iter().any(|c| matches!(c, egui::ViewportCommand::Close)))
}

fn close_held(h: &H) -> bool {
    h.output()
        .viewport_output
        .values()
        .any(|v| v.commands.iter().any(|c| matches!(c, egui::ViewportCommand::CancelClose)))
}

fn close_button(h: &mut H) {
    h.input_mut().viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
}

/// An editor with an untitled text and a changed file, both unsaved.
fn with_unsaved_text<'a>(env: &Env) -> (H<'a>, PathBuf) {
    let file = env.file("notes.txt", b"on disk\n");
    let mut h = harness(env, false);
    h.state_mut().new_tab();
    h.state_mut().text().unwrap().doc.insert_text("never saved");
    h.state_mut().open_path(&file);
    loaded(&mut h);
    h.state_mut().text().unwrap().doc.insert_text("changed ");
    h.run_steps(3);
    (h, file)
}

fn expect_both(h: &mut H, file: &Path) {
    loaded(h);
    let all = texts(h);
    assert!(all.iter().any(|(_, t)| t == "never saved"), "the untitled text: {all:?}");
    assert!(all.iter().any(|(_, t)| t == "changed on disk\n"), "the changed file: {all:?}");
    assert_eq!(std::fs::read(file).unwrap(), b"on disk\n", "the file itself is untouched");
}

#[test]
fn nothing_is_asked_of_github_until_the_user_says_so() {
    let env = Env::new("update-consent");
    let dir = Scratch::new("app-consent");
    let github = Arc::new(FakeGitHub::default());
    let key = keypair();
    release(&github, &key);
    let asked_before = github.asked().len();
    let mut h = harness(&env, false);
    let source = Source { web: Arc::new(Shared(github.clone())), keys: vec![public(&key)], ..test_source(&dir) };
    h.state_mut().updater = Updater::with_source(linux(&dir), source);
    assert_eq!(h.state().settings.update_mode, "off");
    h.run_steps(20);
    h.state_mut().settings.update_mode = "something else".into();
    h.run_steps(5);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(github.asked().len(), asked_before, "{:?}", github.asked());
    // the user turns it on: asked
    h.state_mut().settings.update_mode = "notify".into();
    until(&mut h, "the check", 20, Duration::from_millis(500), |a| matches!(a.updater.stage, Stage::Available(_)));
    assert!(github.asked().len() > asked_before);
}

fn test_source(dir: &Path) -> Source {
    Source {
        web: Arc::new(FakeGitHub::default()),
        keys: vec![],
        cache: dir.join("cache"),
        self_test: |_, _| Ok(()),
        current: Version(0, 1, 0),
        installed: |_| {},
    }
}

/// The update is put in place while the window has unsaved text; *Restart now* writes it and
/// closes; the next window restores it; then the new version fails to draw, the old one is put
/// back, and the text is still there.
fn update_restart_and_rollback(restore_session: bool) {
    let env = Env::new(&format!("update-keeps-{restore_session}"));
    let dir = Scratch::new(&format!("app-keeps-{restore_session}"));
    let github = Arc::new(FakeGitHub::default());
    let key = keypair();
    release(&github, &key);
    let (mut h, file) = with_unsaved_text(&env);
    h.state_mut().settings.restore_session = restore_session;
    let install = linux(&dir);
    let target = install.target.clone();
    let source = Source { web: Arc::new(Shared(github.clone())), keys: vec![public(&key)], ..test_source(&dir) };
    h.state_mut().updater = Updater::with_source(install, source);
    h.state_mut().settings.update_mode = "install".into();
    until(&mut h, "the install", 20, Duration::from_millis(500), |a| matches!(a.updater.stage, Stage::Ready(_)));
    let Stage::Ready(installed) = h.state().updater.stage.clone() else { unreachable!() };
    assert_eq!(std::fs::read(&target).unwrap(), update::testing::PROGRAM);
    // the running window is untouched
    expect_both(&mut h, &file);
    let slot = h.state().restart_slot.clone();
    h.state_mut().updater.want_restart(installed.clone());
    step(&mut h);
    assert!(!h.state().quit.asking, "nothing would be lost: no question");
    until(&mut h, "written and closing", 20, Duration::from_millis(500), |a| a.quit.allow);
    assert_eq!(slot.lock().unwrap().as_ref().unwrap().path, target);
    h.state_mut().persist_now();
    drop(h);
    // the new version's window: it draws, and then ends badly (no clean exit)
    assert_eq!(update::first_start(&target, installed.version), FirstStart::Watched);
    let mut new = harness(&env, false);
    expect_both(&mut new, &file);
    new.run_steps(3);
    drop(new);
    // it never drew its window: the next start puts the old one back
    assert_eq!(update::first_start(&target, installed.version), FirstStart::RolledBack(target.clone()));
    assert_eq!(std::fs::read(&target).unwrap(), b"the old axross-notepad");
    let mut old = harness(&env, false);
    expect_both(&mut old, &file);
    // ... and once it has run a while, the note that forced the restore is gone
    let store = env.store();
    assert!(store.restore_once());
    old.state_mut().restore_note_for = Duration::ZERO;
    let start = std::time::Instant::now();
    while store.restore_once() {
        step(&mut old);
        assert!(start.elapsed() < Duration::from_secs(10), "the note stays");
    }
}

#[test]
fn unsaved_text_survives_an_update_and_a_rollback() {
    update_restart_and_rollback(true);
}

#[test]
fn unsaved_text_survives_an_update_and_a_rollback_with_session_restore_off() {
    update_restart_and_rollback(false);
}

/// A session a newer version wrote (with things this one does not know) is read: a rollback loses
/// nothing.
#[test]
fn a_session_with_unknown_fields_still_loads() {
    let env = Env::new("update-newer-session");
    let (mut h, file) = with_unsaved_text(&env);
    h.state_mut().persist_now();
    drop(h);
    let path = env.store().dir.join("session.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v["from_the_future"] = serde_json::json!({ "a": 1 });
    v["tabs"][0]["new_field"] = serde_json::json!(true);
    std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    let mut old = harness(&env, true);
    expect_both(&mut old, &file);
}

#[test]
fn quitting_with_unsaved_text_asks_and_keeps_it() {
    let env = Env::new("quit-asks");
    let (mut h, file) = with_unsaved_text(&env);
    close_button(&mut h);
    step(&mut h);
    assert!(close_held(&h) && h.state().quit.asking, "the close button asks");
    h.run_steps(2);
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(!h.state().quit.asking && !closed(&h));
    h.state_mut().request_quit();
    h.run_steps(2);
    h.get_by_label("Quit, keep for next start").click();
    until(&mut h, "written and closing", 20, Duration::from_millis(500), |a| a.quit.allow);
    drop(h);
    let mut again = harness(&env, true);
    expect_both(&mut again, &file);
}

#[test]
fn ctrl_q_asks_and_nothing_unsaved_quits_at_once() {
    let env = Env::new("quit-ctrl-q");
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Q);
    h.run_steps(3);
    assert!(!h.state().quit.asking && h.state().quit.allow, "an empty tab is nothing to ask about");
    let env = Env::new("quit-ctrl-q-2");
    let (mut h, _) = with_unsaved_text(&env);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Q);
    h.run_steps(2);
    assert!(h.state().quit.asking && !closed(&h));
}

#[test]
fn with_restore_off_the_question_says_the_text_goes_and_save_all_saves() {
    let env = Env::new("quit-restore-off");
    let file = env.file("a.txt", b"x\n");
    let mut h = harness(&env, false);
    h.state_mut().settings.restore_session = false;
    h.state_mut().open_path(&file);
    loaded(&mut h);
    h.state_mut().text().unwrap().doc.insert_text("y");
    h.state_mut().request_quit();
    h.run_steps(2);
    assert!(h.query_by_label("Quit without saving").is_some());
    h.get_by_label("Save all").click();
    // saved: nothing is at stake, the quit asked for goes on
    until(&mut h, "saved and closing", 20, Duration::from_millis(500), |a: &App| a.quit.allow);
    assert_eq!(std::fs::read(&file).unwrap(), b"yx\n");
}

#[test]
fn a_session_that_cannot_be_written_is_said_and_the_window_stays() {
    let env = Env::new("quit-unwritable");
    let (mut h, _) = with_unsaved_text(&env);
    h.state_mut().persist_now();
    let backups = env.store().dir.join("backups");
    let _ = std::fs::remove_dir_all(&backups);
    std::fs::write(&backups, b"a file where the folder belongs").unwrap();
    h.state_mut().request_quit();
    h.run_steps(2);
    h.get_by_label("Quit, keep for next start").click();
    until(&mut h, "the failure", 20, Duration::from_millis(500), |a| a.quit.write_error.is_some());
    h.run_steps(2);
    assert!(h.state().quit.asking && !h.state().quit.allow, "not closed");
    assert!(h.state().quit.write_error.is_some());
    assert!(h.query_by_label("Quit without saving").is_some());
}

/// Changes in a comparison are not part of the session: *Restart now* asks, and Cancel keeps the
/// window and its update.
#[test]
fn restart_now_asks_when_something_would_be_lost() {
    let env = Env::new("restart-asks");
    let dir = Scratch::new("app-restart-asks");
    let (mut h, _) = with_unsaved_text(&env);
    h.state_mut().updater = Updater::with_source(linux(&dir), test_source(&dir));
    h.state_mut().updater.pretend_downloading();
    h.state_mut().request_restart(Installed {
        path: dir.join("axross-notepad"),
        previous: dir.join("axross-notepad.previous"),
        sha256: [0; 32],
        version: Version(99, 0, 0),
    });
    h.run_steps(2);
    assert!(h.state().quit.asking && !closed(&h));
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(h.state().restart_slot.lock().unwrap().is_none() && !h.state().quit.asking);
}

/// Unsaved changes to a file big enough for the large-file view come back as text, not as that view
/// of the file (which dropped them).
#[test]
fn unsaved_changes_to_a_large_file_come_back() {
    let env = Env::new("large-restore");
    let file = env.file("big.log", "line\n".repeat(1000).as_bytes());
    let mut h = harness(&env, false);
    h.state_mut().open_path(&file);
    loaded(&mut h);
    h.state_mut().text().unwrap().doc.insert_text("edited ");
    h.state_mut().settings.large_file_bytes = 16;
    h.state_mut().persist_now();
    drop(h);
    let mut again = harness(&env, true);
    loaded(&mut again);
    let all = texts(&again);
    assert!(
        all.iter().any(|(_, t)| t.starts_with("edited line")),
        "{:?}",
        all.iter().map(|(n, _)| n).collect::<Vec<_>>()
    );
}

/// A new version that fails at its start is put back, and the old one is started to restore the
/// session, with the options of this run.
#[cfg(unix)]
#[test]
fn a_new_version_that_fails_at_its_start_is_replaced_by_the_old_one() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Scratch::new("app-restart-fails");
    let script = |name: &str, body: &str| {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    };
    let said = dir.join("said");
    let target = script("axross-notepad", "exit 3");
    let previous = script("axross-notepad.previous", &format!("echo \"$@\" > {}", said.display()));
    let sha = ring_sha(&target);
    let installed = Installed { path: target.clone(), previous, sha256: sha, version: Version(99, 0, 0) };
    crate::restart::after_close(&installed, &["--lang=de".into()], Duration::from_secs(20));
    let start = std::time::Instant::now();
    while std::fs::read_to_string(&said).unwrap_or_default().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(20), "the old program was not started");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(&said).unwrap().trim(), "--after-update --rolled-back --lang=de");
    assert!(std::fs::read_to_string(&target).unwrap().contains("echo"), "the old program is back");
    assert_eq!(update::refused(&target), [Version(99, 0, 0)]);
}

#[cfg(unix)]
fn ring_sha(path: &Path) -> [u8; 32] {
    // (SHA-256 of a small script, through the updater's own hex text)
    let data = std::fs::read(path).unwrap();
    let hex = update::testing::sha(&data);
    std::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
}

/// An updater on a fake GitHub with a release out.
fn updater_on(dir: &Path) -> (Updater, Arc<FakeGitHub>) {
    let github = Arc::new(FakeGitHub::default());
    let key = keypair();
    release(&github, &key);
    let source = Source { web: Arc::new(Shared(github.clone())), keys: vec![public(&key)], ..test_source(dir) };
    (Updater::with_source(linux(dir), source), github)
}

fn drive(u: &mut Updater, mode: update::UpdateMode, done: impl Fn(&Updater) -> bool) {
    let ctx = egui::Context::default();
    let start = std::time::Instant::now();
    while !done(u) {
        u.background(&ctx, mode);
        assert!(start.elapsed() < Duration::from_secs(20), "{:?}", u.stage);
        std::thread::sleep(Duration::from_millis(3));
    }
}

#[test]
fn asking_again_keeps_restart_now_and_the_saved_file() {
    let dir = Scratch::new("app-ask-ready");
    let (mut u, _) = updater_on(&dir);
    drive(&mut u, update::UpdateMode::Install, |u| matches!(u.stage, Stage::Ready(_)));
    let ctx = egui::Context::default();
    u.ask(&ctx);
    assert!(u.open && matches!(u.stage, Stage::Ready(_)), "{:?}", u.stage);
    u.check(&ctx);
    assert!(matches!(u.stage, Stage::Ready(_)));
    u.stage = Stage::Saved(dir.join("x"), Version(99, 0, 0));
    u.ask(&ctx);
    assert!(matches!(u.stage, Stage::Saved(..)));
}

#[test]
fn an_answer_after_off_does_nothing_and_a_refused_version_is_not_installed_by_itself() {
    let dir = Scratch::new("app-off");
    let (mut u, _) = updater_on(&dir);
    let ctx = egui::Context::default();
    u.tick(&ctx, update::UpdateMode::Install);
    assert!(matches!(u.stage, Stage::Checking));
    drive(&mut u, update::UpdateMode::Off, |u| !matches!(u.stage, Stage::Checking));
    assert!(matches!(u.stage, Stage::Idle), "{:?}", u.stage);
    let dir = Scratch::new("app-refused");
    let (mut u, _) = updater_on(&dir);
    update::refuse(&dir.join("axross-notepad"), Version(99, 0, 0));
    drive(&mut u, update::UpdateMode::Install, |u| !matches!(u.stage, Stage::Idle | Stage::Checking));
    assert!(matches!(u.stage, Stage::Available(_)), "{:?}", u.stage);
    assert_eq!(std::fs::read(dir.join("axross-notepad")).unwrap(), b"the old axross-notepad");
}

/// The old program left by the run before is swept after a while - but not the one an update made of
/// this program meanwhile.
#[test]
fn the_sweep_leaves_the_program_an_update_just_replaced() {
    let dir = Scratch::new("app-sweep");
    let (mut u, _) = updater_on(&dir);
    let previous = dir.join("axross-notepad.previous");
    std::fs::write(&previous, b"older").unwrap();
    u.keep_for = Duration::from_secs(3);
    drive(&mut u, update::UpdateMode::Install, |u| matches!(u.stage, Stage::Ready(_)));
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(std::fs::read(&previous).unwrap(), b"the old axross-notepad");
}

/// Restart now after another update put a different program in place: that one is started, nothing
/// is rolled back or refused.
#[cfg(unix)]
#[test]
fn restart_now_after_another_update_starts_that_one() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Scratch::new("app-restart-changed");
    let script = |name: &str, body: &str| {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    };
    let said = dir.join("said");
    let v3 = format!("echo \"$@\" > {}", said.display());
    let target = script("axross-notepad", "exit 0");
    let sha = ring_sha(&target);
    let previous = script("axross-notepad.previous", "exit 0");
    let installed =
        Installed { path: script("axross-notepad", &v3), previous, sha256: sha, version: Version(99, 0, 0) };
    crate::restart::after_close(&installed, &["--lang=de".into()], Duration::from_secs(20));
    let start = std::time::Instant::now();
    while std::fs::read_to_string(&said).unwrap_or_default().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(20), "the program in place was not started");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(&said).unwrap().trim(), "--after-update --lang=de");
    assert!(std::fs::read_to_string(&target).unwrap().contains("echo"), "not rolled back");
    assert!(update::refused(&target).is_empty());
}
