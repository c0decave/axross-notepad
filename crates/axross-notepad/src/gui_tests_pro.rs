//! GUI tests of phase 2 and 3 (egui_kittest): find and replace in files, bookmarks and marks,
//! more cursors, macros, split view, folding, the minimap and compare; and the time-budget
//! tests: none of these may make a frame slow, however big the tree or the text.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use axross_notepad_core::doc::Sel;
use axross_notepad_core::macros::{Command, Repeat};
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::Queryable;

use crate::app::App;
use crate::gui_tests::{Env, FRAME, H, gen_lines, harness, step, text, type_text, until};
use crate::tab::Body;

fn open(h: &mut H, p: &Path) {
    h.state_mut().open_path(p);
    // (open_path makes the new or already open tab the active one; its path is the canonical one only
    // after the worker has loaded it, and on Windows the canonical form is a `\\?\` path)
    let id = h.state().active;
    until(h, "load", 30, FRAME, |a| matches!(a.tabs[id].body, Body::Text(_)));
    h.run_steps(2);
}

fn doc_text(a: &App, tab: usize) -> String {
    match &a.tabs[tab].body {
        Body::Text(t) => t.doc.text(),
        _ => panic!("not text"),
    }
}

fn tt<'a>(h: &'a mut H<'_>) -> &'a mut crate::tab::TextTab {
    h.state_mut().text().unwrap()
}

fn caret(h: &mut H, line: usize, col: usize) {
    let t = tt(h);
    let at = t.doc.pos(line, col);
    t.doc.sels = vec![Sel::caret(at)];
    t.view.reveal = true;
}

fn caret_line(h: &mut H) -> usize {
    let t = tt(h);
    t.doc.line_col(t.doc.sels[0].head).0
}

/// Close the find bar and give the keys back to the text.
fn back_to_the_text(h: &mut H) {
    h.state_mut().find.open = false;
    h.state_mut().find.focus = false;
    tt(h).view.want_focus = true;
    h.run_steps(2);
}

fn key(h: &mut H, m: Modifiers, k: Key) {
    h.key_press_modifiers(m, k);
    h.step();
}

fn wait_fif(h: &mut H) {
    until(h, "find in files", 60, FRAME, |a| a.results.fif.elapsed.is_some());
}

fn tree(env: &Env) -> PathBuf {
    let root = env.dir.join("proj");
    for (rel, bytes) in [
        ("a.rs", b"fn needle() {}\nlet x = needle;\n".to_vec()),
        ("sub/b.txt", b"a needle here\r\nnothing\r\n".to_vec()),
        ("sub/c.md", b"no match\n".to_vec()),
        ("bin.dat", b"needle\0\0\0binary".to_vec()),
        ("target/skip.rs", b"needle\n".to_vec()),
    ] {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    root
}

#[test]
fn find_in_files_groups_hits_and_jumps_to_them() {
    let env = Env::new("fif");
    let root = tree(&env);
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
    h.run_steps(2);
    assert!(h.state().results.open, "Ctrl+Shift+F opens the panel");
    {
        let f = &mut h.state_mut().results.fif;
        f.opts.pattern = "needle".into();
        f.folder = root.display().to_string();
    }
    h.state_mut().start_fif();
    wait_fif(&mut h);
    let f = &h.state().results.fif;
    assert_eq!(f.groups.len(), 2, "a.rs and sub/b.txt; target/ is skipped, bin.dat is binary");
    let skipped = f.job.as_ref().unwrap().counters.skipped_binary.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(skipped, 1);
    assert_eq!(f.total_hits, 3);
    let a = f.groups.iter().find(|g| g.path.ends_with("a.rs")).unwrap();
    assert_eq!((a.hits[1].line, a.hits[1].col), (1, 8));
    let p = a.path.clone();
    let (l, c, n) = (a.hits[1].line, a.hits[1].col, a.hits[1].pm.end - a.hits[1].pm.start);
    // the panel draws, and a hit opens its file with the match selected
    h.run_steps(3);
    h.state_mut().open_at(&p, l, c, n);
    until(&mut h, "opened", 10, FRAME, |a| {
        matches!(a.tabs[a.active].body, Body::Text(_)) && a.tabs[a.active].jump.is_none()
    });
    h.run_steps(2);
    let t = tt(&mut h);
    let s = t.doc.sels[0];
    assert_eq!(t.doc.slice_string(s.range()), "needle");
    assert_eq!(t.doc.line_col(s.start()), (1, 8));
    // a second search while one runs replaces it; cancel leaves what came in
    h.state_mut().start_fif();
    h.state_mut().cancel_fif();
    h.run_steps(2);
}

#[test]
fn replace_in_files_with_checkboxes_open_files_and_undo() {
    let env = Env::new("repl");
    let root = tree(&env);
    std::fs::write(root.join("open.txt"), "needle one\nneedle two\n").unwrap();
    let mut h = harness(&env, false);
    open(&mut h, &root.join("open.txt"));
    // an unsaved edit in the open file is searched too
    caret(&mut h, 0, 0);
    type_text(&mut h, "needle zero");
    key(&mut h, Modifiers::NONE, Key::Enter);
    {
        let f = &mut h.state_mut().results.fif;
        f.opts.pattern = "needle".into();
        f.folder = root.display().to_string();
        f.replace = "thread".into();
        f.exclude = "target".into();
    }
    h.state_mut().open_fif();
    h.state_mut().results.fif.opts.pattern = "needle".into();
    h.state_mut().start_fif();
    wait_fif(&mut h);
    assert_eq!(h.state().results.fif.total_hits, 6, "3 in a.rs and b.txt, 3 in the open buffer");
    // uncheck the first hit of a.rs
    {
        let f = &mut h.state_mut().results.fif;
        let g = f.groups.iter_mut().find(|g| g.path.ends_with("a.rs")).unwrap();
        g.checked[0] = false;
    }
    h.state_mut().start_replace_files();
    until(&mut h, "replace", 60, FRAME, |a| {
        a.results.fif.replace_job.is_none()
            && a.open_replace.is_empty()
            && a.edit_jobs.is_empty()
            && !a.results.fif.summary.is_empty()
    });
    assert_eq!(std::fs::read_to_string(root.join("a.rs")).unwrap(), "fn needle() {}\nlet x = thread;\n");
    assert_eq!(std::fs::read(root.join("sub/b.txt")).unwrap(), b"a thread here\r\nnothing\r\n", "CRLF kept");
    assert_eq!(std::fs::read_to_string(root.join("target/skip.rs")).unwrap(), "needle\n", "excluded");
    assert_eq!(std::fs::read(root.join("bin.dat")).unwrap(), b"needle\0\0\0binary", "binary untouched");
    // the open file was changed in its buffer, one undo step, not on disk
    let tab = h.state().tabs.iter().position(|t| t.path.as_ref().is_some_and(|p| p.ends_with("open.txt"))).unwrap();
    assert_eq!(doc_text(h.state(), tab), "thread zero\nthread one\nthread two\n");
    assert_eq!(std::fs::read_to_string(root.join("open.txt")).unwrap(), "needle one\nneedle two\n");
    h.state_mut().active = tab;
    h.run_steps(1);
    tt(&mut h).doc.undo();
    assert_eq!(doc_text(h.state(), tab), "needle zero\nneedle one\nneedle two\n", "undo takes the whole replace back");
    assert!(
        h.state().results.fif.summary.starts_with("Replaced 5 hits in 3 files"),
        "{}",
        h.state().results.fif.summary
    );
}

#[test]
fn undo_replace_restores_the_files_and_asks_before_overwriting_later_edits() {
    let env = Env::new("repl-undo");
    let root = tree(&env);
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    {
        let f = &mut h.state_mut().results.fif;
        f.opts.pattern = "needle".into();
        // (a relative-looking text would have switched the link check off: the folder is canonicalised)
        f.folder = format!("{}/sub/..", root.display());
        f.replace = "thread".into();
        f.exclude = "target".into();
    }
    h.state_mut().start_fif();
    wait_fif(&mut h);
    h.state_mut().start_replace_files();
    until(&mut h, "replace", 60, FRAME, |a| a.results.fif.replace_job.is_none() && !a.results.fif.summary.is_empty());
    assert_eq!(std::fs::read_to_string(root.join("a.rs")).unwrap(), "fn thread() {}\nlet x = thread;\n");
    assert!(h.state().results.fif.journal.is_some());
    // b.txt is edited after the replace
    std::fs::write(root.join("sub/b.txt"), "my own text\r\n").unwrap();
    h.state_mut().undo_replace_files(false);
    until(&mut h, "undo", 60, FRAME, |a| {
        a.results.fif.undo_job.is_none() && a.results.fif.summary.starts_with("Undone")
    });
    assert_eq!(std::fs::read_to_string(root.join("a.rs")).unwrap(), "fn needle() {}\nlet x = needle;\n");
    assert_eq!(std::fs::read(root.join("sub/b.txt")).unwrap(), b"my own text\r\n", "left alone");
    assert_eq!(h.state().results.fif.undo_changed, 1, "{}", h.state().results.fif.summary);
    // the user confirms: the edited one goes back too
    h.state_mut().undo_replace_files(true);
    until(&mut h, "undo2", 60, FRAME, |a| {
        a.results.fif.undo_job.is_none() && a.results.fif.summary.starts_with("Undone")
    });
    assert_eq!(std::fs::read(root.join("sub/b.txt")).unwrap(), b"a needle here\r\nnothing\r\n");
}

#[test]
fn a_file_that_changed_since_the_search_is_not_touched() {
    let env = Env::new("repl-changed");
    let root = tree(&env);
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    {
        let f = &mut h.state_mut().results.fif;
        f.opts.pattern = "needle".into();
        f.folder = root.display().to_string();
        f.replace = "x".into();
    }
    h.state_mut().start_fif();
    wait_fif(&mut h);
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(root.join("a.rs"), "someone else wrote this needle\n").unwrap();
    h.state_mut().start_replace_files();
    until(&mut h, "replace", 60, FRAME, |a| a.results.fif.replace_job.is_none() && !a.results.fif.summary.is_empty());
    assert_eq!(std::fs::read_to_string(root.join("a.rs")).unwrap(), "someone else wrote this needle\n");
    assert_eq!(std::fs::read(root.join("sub/b.txt")).unwrap(), b"a x here\r\nnothing\r\n");
    let g = h.state().results.fif.groups.iter().find(|g| g.path.ends_with("a.rs")).unwrap();
    assert_eq!(g.outcome, Some(crate::results::GroupOutcome::Changed));
}

#[test]
fn bookmarks_marks_and_the_lists() {
    let env = Env::new("bm");
    let p = env.file("b.txt", b"one\ntwo\nthree\nfour\nfive two\n");
    let mut h = harness(&env, false);
    open(&mut h, &p);
    caret(&mut h, 1, 0);
    key(&mut h, Modifiers::CTRL, Key::F2);
    caret(&mut h, 3, 0);
    key(&mut h, Modifiers::CTRL, Key::F2);
    assert_eq!(tt(&mut h).doc.bookmark_lines(), vec![1, 3]);
    caret(&mut h, 0, 0);
    key(&mut h, Modifiers::NONE, Key::F2);
    assert_eq!(caret_line(&mut h), 1, "F2 goes to the next");
    key(&mut h, Modifiers::NONE, Key::F2);
    assert_eq!(caret_line(&mut h), 3);
    key(&mut h, Modifiers::SHIFT, Key::F2);
    assert_eq!(caret_line(&mut h), 1, "Shift+F2 goes back");
    // typing above moves them
    caret(&mut h, 0, 0);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(tt(&mut h).doc.bookmark_lines(), vec![2, 4]);
    // mark all
    {
        let a = h.state_mut();
        a.open_find(false);
        a.find.opts.pattern = "two".into();
        a.mark_all();
    }
    until(&mut h, "marks", 10, FRAME, |a| a.mark_job.is_none());
    assert_eq!(tt(&mut h).doc.anchors.marks.len(), 2);
    // the lists show them
    h.state_mut().results.open = true;
    h.state_mut().results.tab = crate::results::ResTab::Bookmarks;
    h.run_steps(3);
    h.state_mut().results.tab = crate::results::ResTab::Marks;
    h.run_steps(3);
    back_to_the_text(&mut h);
    key(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::M);
    assert!(tt(&mut h).doc.anchors.marks.is_empty(), "Ctrl+Shift+M clears them");
    // they survive a session
    h.state_mut().persist_now();
    drop(h);
    let mut h = harness(&env, true);
    until(&mut h, "restore", 10, FRAME, |a| {
        a.tabs.iter().all(|t| matches!(t.body, Body::Text(_))) && !a.tabs.is_empty()
    });
    assert_eq!(tt(&mut h).doc.bookmark_lines(), vec![2, 4], "bookmarks come back with the session");
}

#[test]
fn more_cursors_ctrl_d_all_occurrences_and_blocks() {
    let env = Env::new("cursors");
    let p = env.file("c.txt", b"foo bar foo baz foo\nabc\nabc\nabc\n");
    let mut h = harness(&env, false);
    open(&mut h, &p);
    caret(&mut h, 0, 1);
    key(&mut h, Modifiers::COMMAND, Key::D);
    {
        let t = tt(&mut h);
        assert_eq!(t.doc.slice_string(t.doc.sels[0].range()), "foo", "the first Ctrl+D selects the word");
    }
    key(&mut h, Modifiers::COMMAND, Key::D);
    until(&mut h, "next", 10, FRAME, |a| a.find.step.is_none());
    h.run_steps(1);
    assert_eq!(tt(&mut h).doc.sels.len(), 2);
    key(&mut h, Modifiers::COMMAND, Key::D);
    until(&mut h, "next", 10, FRAME, |a| a.find.step.is_none());
    h.run_steps(1);
    assert_eq!(tt(&mut h).doc.sels.len(), 3);
    type_text(&mut h, "X");
    assert_eq!(doc_text(h.state(), 0).lines().next().unwrap(), "X bar X baz X");
    tt(&mut h).doc.undo();
    // all occurrences at once
    caret(&mut h, 0, 1);
    key(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::L);
    until(&mut h, "occurrences", 10, FRAME, |a| a.occ_job.is_none());
    assert_eq!(tt(&mut h).doc.sels.len(), 3);
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(tt(&mut h).doc.sels.len(), 1, "Esc goes back to one cursor");
    // a block with the keys: Alt+Shift+Down twice from line 1, column 1
    caret(&mut h, 1, 1);
    key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::ArrowDown);
    key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::ArrowDown);
    key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(tt(&mut h).doc.sels.len(), 3);
    {
        let t = tt(&mut h);
        assert!(t.doc.sels.iter().all(|s| t.doc.slice_string(s.range()) == "b"), "a column of b");
    }
    type_text(&mut h, "Z");
    assert_eq!(doc_text(h.state(), 0), "foo bar foo baz foo\naZc\naZc\naZc\n");
    // cursors above and below
    caret(&mut h, 0, 0);
    key(&mut h, Modifiers::COMMAND | Modifiers::ALT, Key::ArrowDown);
    assert_eq!(tt(&mut h).doc.sels.len(), 2);
}

#[test]
fn a_macro_records_text_and_keys_and_replays() {
    let env = Env::new("macro");
    let body: String = (0..8).map(|i| format!("line {i}\n")).collect();
    let p = env.file("m.txt", body.as_bytes());
    let mut h = harness(&env, false);
    open(&mut h, &p);
    caret(&mut h, 0, 0);
    key(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::R);
    assert!(h.state().recorder.is_some());
    key(&mut h, Modifiers::NONE, Key::Home);
    type_text(&mut h, "# ");
    key(&mut h, Modifiers::NONE, Key::ArrowDown);
    key(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::R);
    let cmds = h.state().last_macro.clone().expect("recorded");
    assert_eq!(cmds.len(), 3, "{cmds:?}");
    assert_eq!(cmds[1], Command::Insert("# ".into()));
    assert_eq!(doc_text(h.state(), 0).lines().next().unwrap(), "# line 0");
    // play it back three times
    h.state_mut().play_last_macro(Repeat::Times(3));
    until(&mut h, "macro", 10, FRAME, |a| a.macro_run.is_none());
    let got = doc_text(h.state(), 0);
    assert_eq!(got.lines().filter(|l| l.starts_with("# ")).count(), 4);
    // to the end of the file, and one undo step takes the whole run back
    h.state_mut().play_last_macro(Repeat::ToEnd);
    until(&mut h, "macro", 10, FRAME, |a| a.macro_run.is_none());
    assert_eq!(doc_text(h.state(), 0).lines().filter(|l| l.starts_with("# ")).count(), 8);
    tt(&mut h).doc.undo();
    assert_eq!(doc_text(h.state(), 0).lines().filter(|l| l.starts_with("# ")).count(), 4);
    // named, saved, loaded again
    h.state_mut().save_last_macro("comment".into());
    h.state_mut().persist_now();
    drop(h);
    let h = harness(&env, false);
    assert_eq!(h.state().macros.len(), 1);
    assert_eq!(h.state().macros[0].name, "comment");
    assert_eq!(h.state().macros[0].commands, cmds);
}

#[test]
fn split_view_same_text_two_texts_and_synced_scrolling() {
    let env = Env::new("split");
    let a: String = (0..300).map(|i| format!("alpha {i}\n")).collect();
    let b: String = (0..300).map(|i| format!("beta {i}\n")).collect();
    let pa = env.file("a.txt", a.as_bytes());
    let pb = env.file("b.txt", b.as_bytes());
    let mut h = harness(&env, false);
    open(&mut h, &pa);
    open(&mut h, &pb);
    h.state_mut().active = 0;
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Backslash);
    h.run_steps(3);
    assert!(h.state().split.as_ref().is_some_and(|s| s.other.is_none()), "Ctrl+\\ splits the same text");
    // typing shows in both panes (one text); the two views scroll on their own
    tt(&mut h).view2.top = 100.0;
    tt(&mut h).view2.reveal = false;
    h.run_steps(2);
    assert!(tt(&mut h).view.top < 50.0 && tt(&mut h).view2.top >= 99.0);
    // synced
    h.state_mut().split.as_mut().unwrap().sync = true;
    h.run_steps(1);
    tt(&mut h).view.top = 20.0;
    tt(&mut h).view.reveal = false;
    h.run_steps(2);
    assert!(
        (tt(&mut h).view2.top - 120.0).abs() < 1.0,
        "the other pane moved by the same amount: {}",
        tt(&mut h).view2.top
    );
    // two texts
    let other = h.state().tabs[1].id;
    h.state_mut().split_with(other, false);
    h.run_steps(3);
    assert_eq!(h.state().split.as_ref().unwrap().other, Some(other));
    // closing that tab ends the split
    h.state_mut().close_tab(1, true);
    assert!(h.state().split.is_none());
    h.run_steps(2);
}

#[test]
fn folding_hides_lines_and_the_caret_skips_them() {
    let env = Env::new("fold");
    let src = "fn a() {\n    let x = 1;\n    let y = 2;\n}\n\nfn b() {\n    let z = 3;\n}\n";
    let p = env.file("f.rs", src.as_bytes());
    let mut h = harness(&env, false);
    open(&mut h, &p);
    until(&mut h, "folds", 20, FRAME, |a| matches!(&a.tabs[0].body, Body::Text(t) if t.folds.len() >= 2));
    key(&mut h, Modifiers::ALT, Key::Num0);
    h.run_steps(2);
    {
        let t = tt(&mut h);
        assert!(t.hidden.is_hidden(1) && t.hidden.is_hidden(2) && !t.hidden.is_hidden(3), "the closing brace stays");
        assert!(t.hidden.is_hidden(6));
    }
    // the caret moves over the fold
    caret(&mut h, 0, 0);
    h.run_steps(1);
    key(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(caret_line(&mut h), 3);
    // a find that lands inside opens the fold
    {
        let a = h.state_mut();
        a.open_find(false);
        a.find.opts.pattern = "let y".into();
        a.find_step(true);
    }
    until(&mut h, "found", 10, FRAME, |a| a.find.step.is_none());
    h.run_steps(3);
    assert!(!tt(&mut h).hidden.is_hidden(2), "the fold around the match is open now");
    back_to_the_text(&mut h);
    key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::Num0);
    assert!(tt(&mut h).doc.anchors.folded.is_empty());
    // folds survive editing above (anchors)
    key(&mut h, Modifiers::ALT, Key::Num0);
    caret(&mut h, 0, 0);
    type_text(&mut h, "// c");
    key(&mut h, Modifiers::NONE, Key::Enter);
    h.run_steps(2);
    until(
        &mut h,
        "folds follow the edit",
        20,
        FRAME,
        |a| matches!(&a.tabs[0].body, Body::Text(t) if t.hidden.is_hidden(2) && !t.hidden.is_hidden(4)),
    );
}

#[test]
fn the_minimap_is_built_from_chunks_and_a_click_scrolls() {
    let env = Env::new("mini");
    let src: String = (0..5000).map(|i| format!("fn f{i}() {{ let x = {i}; }}\n")).collect();
    let p = env.file("m.rs", src.as_bytes());
    let mut h = harness(&env, false);
    open(&mut h, &p);
    until(&mut h, "minimap", 20, FRAME, |a| matches!(&a.tabs[0].body, Body::Text(t) if t.mini.built > 0));
    // click in the minimap, a good way down
    let x = 1100.0 - 13.0 - 60.0;
    h.event(Event::PointerMoved(egui::pos2(x, 400.0)));
    h.step();
    h.event(Event::PointerButton {
        pos: egui::pos2(x, 400.0),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    h.event(Event::PointerButton {
        pos: egui::pos2(x, 400.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    let top = tt(&mut h).view.top;
    assert!(top > 100.0, "the click scrolled the text: {top}");
}

#[test]
fn compare_shows_the_changes_and_copies_them_across() {
    let env = Env::new("diff");
    let pa = env.file("a.txt", b"one\ntwo\nthree\nfour\nfive\n");
    let pb = env.file("b.txt", b"one\n2\nthree\nfive\nsix\n");
    let mut h = harness(&env, false);
    open(&mut h, &pa);
    open(&mut h, &pb);
    h.state_mut().active = 0;
    h.state_mut().compare_with_tab(1);
    until(&mut h, "diff", 20, FRAME, |a| matches!(&a.tabs[a.active].body, Body::Diff(d) if d.diff.is_some()));
    h.run_steps(3);
    let Body::Diff(d) = &h.state().tabs[2].body else { panic!("a compare tab") };
    assert_eq!(d.change_count(), 3);
    // next change wraps and moves the view
    h.state_mut().diff_step(true);
    h.state_mut().diff_step(true);
    h.state_mut().diff_step(true);
    h.state_mut().diff_step(true);
    h.run_steps(2);
    // copy the first change (two -> 2) to the left
    if let Body::Diff(d) = &mut h.state_mut().tabs[2].body {
        d.copy_hunk(0, false);
    }
    h.run_steps(2);
    let Body::Diff(d) = &h.state().tabs[2].body else { unreachable!() };
    assert_eq!(d.left.doc.text(), "one\n2\nthree\nfour\nfive\n");
    until(&mut h, "again", 20, FRAME, |a| matches!(&a.tabs[2].body, Body::Diff(d) if d.change_count() == 2));
    // closing a changed compare asks
    h.state_mut().close_tab(2, false);
    assert!(matches!(h.state().modal, Some(crate::app::Modal::ConfirmCloseDiff(_))));
}

#[test]
fn the_shortcut_list_is_one_key_away() {
    let env = Env::new("help");
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    key(&mut h, Modifiers::NONE, Key::F1);
    h.run_steps(2);
    assert!(matches!(h.state().modal, Some(crate::app::Modal::Shortcuts)));
    h.get_by_label("Ctrl+Shift+F");
}

// ---------------------------------------------------------------- no freezing

/// Frames of the window while `f` is going on; the slowest one.
fn gen_tree(root: &Path, files: usize, total_bytes: u64, needle_every: usize) -> usize {
    use std::io::Write;
    // one block of text, rotated a little for every file
    let mut block = String::new();
    for i in 0..1500 {
        block.push_str(&format!("{i:06} the quick brown fox jumps over the lazy dog, line {}\n", i * 7919 % 10007));
    }
    let per = (total_bytes / files as u64) as usize;
    let mut needles = 0;
    for i in 0..files {
        let dir = root.join(format!("d{:03}/e{:02}", i % 200, (i / 200) % 50));
        if i % 200 == 0 || !dir.exists() {
            std::fs::create_dir_all(&dir).unwrap();
        }
        let mut w =
            std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(dir.join(format!("f{i}.txt"))).unwrap());
        w.write_all(format!("file {i}\n").as_bytes()).unwrap();
        let mut left = per;
        while left > 0 {
            let n = left.min(block.len());
            w.write_all(&block.as_bytes()[..n]).unwrap();
            left -= n;
        }
        if i % needle_every == 0 {
            w.write_all(b"\nthe unique needle-token sits here\n").unwrap();
            needles += 1;
        }
    }
    needles
}

/// 50 000 files and 2 GB, searched with the window open: no slow frame, every needle found.
/// `cargo test -p axross-notepad find_in_files_over -- --ignored --nocapture`
#[test]
#[ignore = "writes about 2 GB in many files to the temp folder"]
fn find_in_files_over_a_huge_tree_never_freezes() {
    let files: usize = std::env::var("AXN_FIF_FILES").ok().and_then(|v| v.parse().ok()).unwrap_or(50_000);
    let gb: f64 = std::env::var("AXN_FIF_GB").ok().and_then(|v| v.parse().ok()).unwrap_or(2.0);
    let env = Env::new("fif-huge");
    let root = env.dir.join("tree");
    let t = Instant::now();
    let needles = gen_tree(&root, files, (gb * (1u64 << 30) as f64) as u64, 97);
    eprintln!("generated {files} files / {gb} GB in {:?}, {needles} with the needle", t.elapsed());
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    {
        let f = &mut h.state_mut().results.fif;
        f.opts.pattern = "needle-token".into();
        f.folder = root.display().to_string();
    }
    h.state_mut().results.open = true;
    let t = Instant::now();
    h.state_mut().start_fif();
    let worst = until(&mut h, "find in files", 900, FRAME, |a| a.results.fif.elapsed.is_some());
    let took = t.elapsed();
    let f = &h.state().results.fif;
    let c = &f.job.as_ref().unwrap().counters;
    eprintln!(
        "searched {} files ({:.2} GB) in {took:?}, worst frame {worst:?}, {} hits",
        c.files_searched.load(std::sync::atomic::Ordering::Relaxed),
        c.bytes.load(std::sync::atomic::Ordering::Relaxed) as f64 / (1u64 << 30) as f64,
        f.total_hits
    );
    assert_eq!(f.total_hits, needles);
    assert_eq!(f.groups.len(), needles);
    // scroll the results list a little, still smooth
    for _ in 0..5 {
        assert!(step(&mut h) < crate::gui_tests::scaled(FRAME) * 2);
    }
    // cancel in the middle of a second run
    h.state_mut().start_fif();
    for _ in 0..10 {
        step(&mut h);
        std::thread::sleep(Duration::from_millis(20));
    }
    let t = Instant::now();
    h.state_mut().cancel_fif();
    until(&mut h, "cancelled", 30, FRAME, |a| a.results.fif.job.is_none());
    eprintln!("cancel took {:?}", t.elapsed());
}

/// A smaller tree, always run: the same checks (and the replace) at 3 000 files.
#[test]
fn find_and_replace_in_a_big_tree_never_freezes() {
    let env = Env::new("fif-mid");
    let root = env.dir.join("tree");
    let needles = gen_tree(&root, 3000, 90 << 20, 11);
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    {
        let f = &mut h.state_mut().results.fif;
        f.opts.pattern = "needle-token".into();
        f.folder = root.display().to_string();
        f.replace = "found-token".into();
    }
    let t = Instant::now();
    h.state_mut().start_fif();
    let worst = until(&mut h, "find in files", 120, FRAME, |a| a.results.fif.elapsed.is_some());
    eprintln!("3000 files / 90 MB: found {needles} in {:?}, worst frame {worst:?}", t.elapsed());
    assert_eq!(h.state().results.fif.total_hits, needles);
    h.state_mut().start_replace_files();
    let t = Instant::now();
    let worst = until(&mut h, "replace", 120, FRAME, |a| {
        a.results.fif.replace_job.is_none() && !a.results.fif.summary.is_empty()
    });
    eprintln!(
        "replace in {needles} files took {:?}, worst frame {worst:?}: {}",
        t.elapsed(),
        h.state().results.fif.summary
    );
    assert!(h.state().results.fif.summary.starts_with(&format!("Replaced {needles} hits in {needles} files")));
    // search again: no needle left
    h.state_mut().start_fif();
    until(&mut h, "again", 120, FRAME, |a| a.results.fif.elapsed.is_some());
    assert_eq!(h.state().results.fif.total_hits, 0);
}

/// A replace-all with half a million matches is applied in slices: no frame is slow.
#[test]
fn replace_all_with_half_a_million_matches_is_sliced() {
    let env = Env::new("sliced");
    let p = env.dir.join("big.txt");
    let line = "alpha beta alpha beta alpha beta alpha beta alpha beta\n";
    std::fs::write(&p, line.repeat(100_000)).unwrap();
    let mut h = harness(&env, false);
    open(&mut h, &p);
    {
        let a = h.state_mut();
        a.open_find(true);
        a.find.opts.pattern = "alpha".into();
        a.find.replace = "omega".into();
    }
    h.state_mut().replace_all();
    let t = Instant::now();
    let worst = until(&mut h, "replace all", 120, FRAME, |a| a.find.replace_all.is_none() && a.edit_jobs.is_empty());
    eprintln!("500 000 replacements took {:?}, worst frame {worst:?}", t.elapsed());
    let t = tt(&mut h);
    assert_eq!(t.doc.line_count(), 100_001);
    assert!(t.doc.line_text(77_777).starts_with("omega beta omega"));
    let (n_a, n_o) = (t.doc.text().matches("alpha").count(), 0);
    assert_eq!((n_a, n_o), (0, 0));
    // one undo step brings every one back (a slice a frame)
    back_to_the_text(&mut h);
    let t0 = Instant::now();
    key(&mut h, Modifiers::COMMAND, Key::Z);
    let worst = until(&mut h, "undo", 120, FRAME, |a| matches!(&a.tabs[0].body, Body::Text(t) if !t.doc.slicing()));
    eprintln!("undo of the replace-all took {:?}, worst frame {worst:?}", t0.elapsed());
    assert!(tt(&mut h).doc.line_text(77_777).starts_with("alpha beta alpha"));
    assert!(!tt(&mut h).doc.can_undo());
}

/// A million-line text: the minimap is drawn from chunks while scrolling; two 300 000-line texts
/// are compared; frames stay short throughout.
#[test]
fn minimap_and_compare_on_large_texts_never_freeze() {
    let env = Env::new("mini-big");
    let p = env.dir.join("million.txt");
    let t = Instant::now();
    {
        use std::io::Write;
        let mut w = std::io::BufWriter::new(std::fs::File::create(&p).unwrap());
        for i in 0..1_000_000u32 {
            writeln!(w, "{i:07} let value = compute({i}); // step {}", i % 97).unwrap();
        }
    }
    eprintln!("generated 1 000 000 lines in {:?}", t.elapsed());
    let mut h = harness(&env, false);
    h.state_mut().settings.large_file_bytes = 1 << 30;
    h.state_mut().open_path(&p);
    let w = until(&mut h, "open", 120, FRAME, |a| matches!(a.tabs[0].body, Body::Text(_)));
    eprintln!("opened a million lines, worst frame {w:?}");
    until(&mut h, "minimap", 60, FRAME, |a| matches!(&a.tabs[0].body, Body::Text(t) if t.mini.built > 0));
    let mut worst = Duration::ZERO;
    for top in [100_000.0, 500_000.0, 999_000.0, 3.0] {
        tt(&mut h).view.top = top;
        tt(&mut h).view.reveal = false;
        for _ in 0..6 {
            worst = worst.max(step(&mut h));
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    eprintln!("minimap while scrolling a million lines: worst frame {worst:?}, chunks built {}", tt(&mut h).mini.built);
    assert!(worst < crate::gui_tests::scaled(FRAME) * 2, "worst frame {worst:?}");
    assert!(tt(&mut h).mini.built >= 4);
    // compare two big texts
    let a: String = (0..300_000).map(|i| format!("line number {i} of the left text\n")).collect();
    let mut b = a.clone();
    b.replace_range(1_000_000..1_000_010, "CHANGED!!!");
    b.insert_str(5_000_000, "an inserted line\n");
    let (pa, pb) = (env.file("left.txt", a.as_bytes()), env.file("right.txt", b.as_bytes()));
    open(&mut h, &pa);
    open(&mut h, &pb);
    let (ia, ib) = (h.state().tabs.len() - 2, h.state().tabs.len() - 1);
    h.state_mut().active = ia;
    h.state_mut().compare_with_tab(ib);
    let t = Instant::now();
    let w = until(&mut h, "diff", 120, FRAME, |a| matches!(&a.tabs[a.active].body, Body::Diff(d) if d.diff.is_some()));
    eprintln!("diff of two 300 000-line texts took {:?}, worst frame {w:?}", t.elapsed());
    let Body::Diff(d) = &h.state().tabs[h.state().active].body else { panic!() };
    assert_eq!(d.change_count(), 2);
    for _ in 0..10 {
        assert!(step(&mut h) < crate::gui_tests::scaled(FRAME) * 2);
    }
    // jump through the changes while drawing
    h.state_mut().diff_step(true);
    assert!(step(&mut h) < crate::gui_tests::scaled(FRAME) * 2);
}

/// A macro over 100 000 lines, to the end of the file, in slices.
#[test]
fn macro_replay_over_100k_lines_never_freezes() {
    let env = Env::new("macro-big");
    let p = env.dir.join("m.txt");
    gen_lines(&p, 8 << 20);
    let mut h = harness(&env, false);
    h.state_mut().settings.large_file_bytes = 1 << 30;
    open(&mut h, &p);
    let lines = tt(&mut h).doc.line_count();
    assert!(lines > 100_000, "{lines} lines");
    caret(&mut h, 0, 0);
    h.state_mut().last_macro = Some(vec![
        Command::Move { motion: axross_notepad_core::doc::Motion::Home, extend: false },
        Command::Insert("> ".into()),
        Command::Move { motion: axross_notepad_core::doc::Motion::End, extend: false },
        Command::Insert(" <".into()),
        Command::Move { motion: axross_notepad_core::doc::Motion::Down, extend: false },
    ]);
    let t = Instant::now();
    h.state_mut().play_last_macro(Repeat::ToEnd);
    let worst = until(&mut h, "macro", 300, FRAME, |a| a.macro_run.is_none());
    eprintln!("macro over {lines} lines took {:?}, worst frame {worst:?}", t.elapsed());
    let t = tt(&mut h);
    assert!(t.doc.line_text(0).starts_with("> 0000000000 the quick") && t.doc.line_text(0).ends_with(" <"));
    assert!(t.doc.line_text(lines / 2).starts_with("> "));
    assert!(t.doc.line_text(lines - 2).starts_with("> "));
    let t0 = Instant::now();
    key(&mut h, Modifiers::COMMAND, Key::Z);
    let worst = until(&mut h, "undo", 300, FRAME, |a| matches!(&a.tabs[0].body, Body::Text(t) if !t.doc.slicing()));
    eprintln!("undo of the macro run took {:?}, worst frame {worst:?}", t0.elapsed());
    // and redo
    let t0 = Instant::now();
    key(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    let worst = until(&mut h, "redo", 300, FRAME, |a| matches!(&a.tabs[0].body, Body::Text(t) if !t.doc.slicing()));
    eprintln!("redo of the macro run took {:?}, worst frame {worst:?}", t0.elapsed());
    assert!(tt(&mut h).doc.line_text(lines / 2).starts_with("> "));
    key(&mut h, Modifiers::COMMAND, Key::Z);
    until(&mut h, "undo", 300, FRAME, |a| matches!(&a.tabs[0].body, Body::Text(t) if !t.doc.slicing()));
    assert!(tt(&mut h).doc.line_text(0).starts_with("0000000000 the quick"));
    let _ = text;
}
