//! The basics, driven with real events (egui_kittest): the clipboard (the events egui-winit
//! emits for Ctrl+C, Ctrl+X, Ctrl+V and the middle button, and the commands the window gets
//! back), typing, caret movement, selection, deleting, indenting, zoom, drops and the title.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use axross_notepad_core::doc::{Document, Sel};
use axross_notepad_core::encoding::Encoding;
use axross_notepad_core::fsops::{FsOps, RealFs};
use axross_notepad_core::loader::{Loaded, Progress, Stamp};
use egui::{Event, Key, Modifiers, OutputCommand, PointerButton, Pos2};

use crate::gui_tests::{Env, FRAME, H, harness, until};
use crate::tab::{Body, TextTab};

fn start<'a>(env: &Env, text: &str) -> H<'a> {
    let mut h = harness(env, false);
    // (what the window does: a character no font has is drawn as a box, it is not a panic)
    h.ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
    h.state_mut().new_tab();
    h.run_steps(2);
    if !text.is_empty() {
        doc(&mut h).insert_text(text);
        doc(&mut h).set_sels(vec![Sel::caret(0)]);
    }
    h.run_steps(2);
    h
}

fn tab<'a>(h: &'a mut H<'_>) -> &'a mut TextTab {
    h.state_mut().text().unwrap()
}

fn doc<'a>(h: &'a mut H<'_>) -> &'a mut Document {
    &mut tab(h).doc
}

fn txt(h: &mut H) -> String {
    doc(h).text()
}

fn sels(h: &mut H) -> Vec<(usize, usize)> {
    doc(h).sels.iter().map(|s| (s.anchor, s.head)).collect()
}

/// One event in one frame, 20 ms after the last (so that two clicks are a double click).
fn ev(h: &mut H, e: Event) {
    evm(h, e, Modifiers::NONE);
}

fn evm(h: &mut H, e: Event, m: Modifiers) {
    let now = h.ctx.input(|i| i.time);
    h.input_mut().time = Some(now + 0.02);
    h.input_mut().events.push(Event::ModifiersChanged(m));
    h.input_mut().events.push(e);
    h.step();
}

fn key_down(h: &mut H, m: Modifiers, key: Key) {
    evm(h, Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: m }, m);
}

fn press(h: &mut H, m: Modifiers, k: Key) {
    h.key_press_modifiers(m, k);
    h.step();
}

fn plain(h: &mut H, k: Key) {
    press(h, Modifiers::NONE, k);
}

fn typed(h: &mut H, s: &str) {
    ev(h, Event::Text(s.into()));
}

/// What the last frame asked the window to copy.
fn copied(h: &H) -> Option<String> {
    h.output().platform_output.commands.iter().find_map(|c| match c {
        OutputCommand::CopyText(s) => Some(s.clone()),
        _ => None,
    })
}

fn selection_offered(h: &H) -> Option<String> {
    h.output().platform_output.commands.iter().find_map(|c| match c {
        OutputCommand::TextSelectionSettled(s) => Some(s.clone()),
        _ => None,
    })
}

fn viewport_cmds(h: &H) -> Vec<egui::ViewportCommand> {
    h.output().viewport_output.values().flat_map(|v| v.commands.clone()).collect()
}

/// The screen position of a character cell of the text area.
fn at(h: &mut H, line: usize, col: usize) -> Pos2 {
    let (r, cw, lh, _) = tab(h).view.last_geo.expect("drawn");
    let top = tab(h).view.top;
    Pos2::new(r.left() + (col as f32 + 0.4) * cw, r.top() + ((line as f64 - top) as f32 + 0.5) * lh)
}

/// Let a second go by (the next click is a first click again).
fn idle(h: &mut H) {
    let now = h.ctx.input(|i| i.time);
    h.input_mut().time = Some(now + 1.0);
    h.step();
}

fn click(h: &mut H, p: Pos2, m: Modifiers, button: PointerButton) {
    idle(h);
    evm(h, Event::PointerMoved(p), m);
    evm(h, Event::PointerButton { pos: p, button, pressed: true, modifiers: m }, m);
    evm(h, Event::PointerButton { pos: p, button, pressed: false, modifiers: m }, m);
}

/// A click right after the last one.
fn quick_click(h: &mut H, p: Pos2) {
    ev(h, Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    ev(h, Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
}

fn left_click(h: &mut H, line: usize, col: usize) {
    let p = at(h, line, col);
    click(h, p, Modifiers::NONE, PointerButton::Primary);
}

fn drag(h: &mut H, a: Pos2, b: Pos2, m: Modifiers, button: PointerButton) {
    idle(h);
    ev(h, Event::PointerMoved(a));
    ev(h, Event::PointerButton { pos: a, button, pressed: true, modifiers: m });
    ev(h, Event::PointerMoved((a + b.to_vec2()) / 2.0));
    ev(h, Event::PointerMoved(b));
    ev(h, Event::PointerButton { pos: b, button, pressed: false, modifiers: m });
}

const CMD: Modifiers = Modifiers::COMMAND;

// ------------------------------------------------------------------------------ the clipboard

#[test]
fn copy_sends_the_selection_to_the_clipboard() {
    let env = Env::new("b-copy");
    let mut h = start(&env, "hello world");
    press(&mut h, CMD, Key::A);
    ev(&mut h, Event::Copy);
    assert_eq!(copied(&h).as_deref(), Some("hello world"));
    assert_eq!(txt(&mut h), "hello world");
}

#[test]
fn cut_copies_and_deletes_and_undoes_in_one_step() {
    let env = Env::new("b-cut");
    let mut h = start(&env, "hello world");
    doc(&mut h).set_sels(vec![Sel { anchor: 0, head: 5 }]);
    ev(&mut h, Event::Cut);
    assert_eq!(copied(&h).as_deref(), Some("hello"));
    assert_eq!(txt(&mut h), " world");
    press(&mut h, CMD, Key::Z);
    assert_eq!(txt(&mut h), "hello world");
}

#[test]
fn paste_inserts_replaces_the_selection_and_is_one_undo_step() {
    let env = Env::new("b-paste");
    let mut h = start(&env, "hello world");
    doc(&mut h).set_sels(vec![Sel { anchor: 6, head: 11 }]);
    ev(&mut h, Event::Paste("there\nfriend".into()));
    assert_eq!(txt(&mut h), "hello there\nfriend");
    press(&mut h, CMD, Key::Z);
    assert_eq!(txt(&mut h), "hello world");
}

#[test]
fn paste_normalises_line_endings_and_drops_control_characters() {
    let env = Env::new("b-paste-clean");
    let mut h = start(&env, "");
    ev(&mut h, Event::Paste("a\r\nb\rc\0d\u{1b}[31me\u{7}\tf".into()));
    assert_eq!(txt(&mut h), "a\nb\ncd[31me\tf");
}

#[test]
fn paste_into_a_crlf_document_that_keeps_its_cr_uses_crlf() {
    let env = Env::new("b-paste-crlf");
    let mut h = start(&env, "one\r\ntwo\r\n");
    tab(&mut h).raw_eol = true;
    doc(&mut h).set_sels(vec![Sel::caret(0)]);
    ev(&mut h, Event::Paste("x\ny\n".into()));
    assert_eq!(txt(&mut h), "x\r\ny\r\none\r\ntwo\r\n");
}

#[test]
fn copy_without_a_selection_copies_the_line_and_pastes_as_a_line() {
    let env = Env::new("b-copy-line");
    let mut h = start(&env, "alpha\nbeta\ngamma");
    doc(&mut h).set_sels(vec![Sel::caret(8)]); // in "beta"
    ev(&mut h, Event::Copy);
    assert_eq!(copied(&h).as_deref(), Some("beta\n"));
    assert_eq!(txt(&mut h), "alpha\nbeta\ngamma");
    assert_eq!(sels(&mut h), vec![(8, 8)]);
    // pasted on another line it lands above it, whatever the column
    doc(&mut h).set_sels(vec![Sel::caret(13)]); // in "gamma"
    ev(&mut h, Event::Paste("beta\n".into()));
    assert_eq!(txt(&mut h), "alpha\nbeta\nbeta\ngamma");
    assert_eq!(sels(&mut h), vec![(18, 18)]);
    // the last line has no newline: the copy still ends in one
    let n = doc(&mut h).len_chars();
    doc(&mut h).set_sels(vec![Sel::caret(n)]);
    ev(&mut h, Event::Copy);
    assert_eq!(copied(&h).as_deref(), Some("gamma\n"));
}

#[test]
fn cut_without_a_selection_cuts_the_line() {
    let env = Env::new("b-cut-line");
    let mut h = start(&env, "alpha\nbeta\ngamma");
    doc(&mut h).set_sels(vec![Sel::caret(7)]);
    ev(&mut h, Event::Cut);
    assert_eq!(copied(&h).as_deref(), Some("beta\n"));
    assert_eq!(txt(&mut h), "alpha\ngamma");
}

#[test]
fn several_carets_copy_one_piece_each_and_paste_one_line_each() {
    let env = Env::new("b-multi");
    let mut h = start(&env, "aa bb cc\naa bb cc\naa bb cc");
    doc(&mut h).set_sels(vec![Sel { anchor: 0, head: 2 }, Sel { anchor: 9, head: 11 }, Sel { anchor: 18, head: 20 }]);
    ev(&mut h, Event::Copy);
    assert_eq!(copied(&h).as_deref(), Some("aa\naa\naa"));
    // three lines, three carets
    doc(&mut h).set_sels(vec![Sel::caret(3), Sel::caret(12), Sel::caret(21)]);
    ev(&mut h, Event::Paste("1\n2\n3".into()));
    assert_eq!(txt(&mut h), "aa 1bb cc\naa 2bb cc\naa 3bb cc");
    // another number of lines: the whole text at every caret
    doc(&mut h).set_sels(vec![Sel::caret(0), Sel::caret(10)]);
    ev(&mut h, Event::Paste("x\ny\nz".into()));
    assert!(txt(&mut h).starts_with("x\ny\nzaa 1bb cc\nx\ny\nzaa 2"));
}

#[test]
fn several_carets_paste_whole_lines_one_each() {
    let env = Env::new("b-multi-lines");
    let mut h = start(&env, "a\nb\nc");
    doc(&mut h).set_sels(vec![Sel::caret(0), Sel::caret(2)]);
    ev(&mut h, Event::Paste("X\nY\n".into()));
    assert_eq!(txt(&mut h), "X\na\nY\nb\nc");
}

#[test]
fn a_column_selection_copies_and_pastes_line_for_line() {
    let env = Env::new("b-column");
    let mut h = start(&env, "abcdef\nab\nabcdef\n");
    // the columns 3..5 of three lines; the second line is too short
    tab(&mut h).view.block = Some(((0, 3), (2, 5)));
    let bs = vec![Sel { anchor: 3, head: 5 }, Sel::caret(9), Sel { anchor: 13, head: 15 }];
    doc(&mut h).set_sels(bs.clone());
    tab(&mut h).view.block_sels = bs;
    ev(&mut h, Event::Copy);
    assert_eq!(copied(&h).as_deref(), Some("de\n\nde"));
    // pasted into a column of three carets it goes back where it came from
    doc(&mut h).set_sels(vec![Sel::caret(0), Sel::caret(7), Sel::caret(10)]);
    ev(&mut h, Event::Paste("de\n\nde".into()));
    assert_eq!(txt(&mut h), "deabcdef\nab\ndeabcdef\n");
}

#[test]
fn a_big_paste_does_not_freeze_the_window() {
    let env = Env::new("b-big-paste");
    let mut h = start(&env, "x");
    let line = "The quick brown fox jumps over the lazy dog 0123456789\r\n";
    let big = line.repeat(100 * 1024 * 1024 / line.len());
    let t = Instant::now();
    h.event(Event::Paste(big));
    let mut worst = Duration::ZERO;
    for i in 0..4000 {
        let s = Instant::now();
        h.step();
        if s.elapsed() > Duration::from_millis(100) {
            eprintln!("slow frame {i}: {:?}", s.elapsed());
        }
        worst = worst.max(s.elapsed());
        if tab(&mut h).paste_job.is_none() {
            break;
        }
    }
    eprintln!("100 MB paste: total {:?}, worst frame {:?}", t.elapsed(), worst);
    assert!(doc(&mut h).len_chars() > 90_000_000);
    assert!(!txt_head(&mut h).contains('\r'));
    assert!(worst < crate::gui_tests::scaled(Duration::from_millis(250)), "a frame took {worst:?}");
}

#[test]
fn a_sliced_paste_is_one_undo_step_and_replaces_the_selection() {
    let env = Env::new("b-sliced-paste");
    let mut h = start(&env, "head TAIL");
    doc(&mut h).set_sels(vec![Sel { anchor: 5, head: 9 }]);
    let big = "0123456789abcdef\r\n".repeat(200_000);
    ev(&mut h, Event::Paste(big.clone()));
    for _ in 0..2000 {
        h.step();
        if tab(&mut h).paste_job.is_none() {
            break;
        }
    }
    assert_eq!(txt(&mut h), format!("head {}", big.replace("\r\n", "\n")));
    press(&mut h, CMD, Key::Z);
    h.run_steps(5);
    assert_eq!(txt(&mut h), "head TAIL");
}

fn txt_head(h: &mut H) -> String {
    let d = doc(h);
    d.slice_string(0..200)
}

#[test]
fn a_read_only_tab_copies_but_does_not_cut_or_paste() {
    let env = Env::new("b-readonly");
    let mut h = start(&env, "keep this");
    tab(&mut h).read_only = true;
    press(&mut h, CMD, Key::A);
    ev(&mut h, Event::Copy);
    assert_eq!(copied(&h).as_deref(), Some("keep this"));
    ev(&mut h, Event::Cut);
    assert_eq!(copied(&h).as_deref(), Some("keep this"));
    ev(&mut h, Event::Paste("gone".into()));
    assert_eq!(txt(&mut h), "keep this");
}

#[test]
fn the_old_clipboard_keys_ask_the_window() {
    if cfg!(target_os = "windows") {
        return; // egui-winit turns them into the events there
    }
    let env = Env::new("b-oldkeys");
    let mut h = start(&env, "abc");
    key_down(&mut h, Modifiers::SHIFT, Key::Insert);
    assert!(viewport_cmds(&h).contains(&egui::ViewportCommand::RequestPaste));
    key_down(&mut h, Modifiers::CTRL, Key::Insert);
    assert!(viewport_cmds(&h).contains(&egui::ViewportCommand::RequestCopy));
    key_down(&mut h, Modifiers::SHIFT, Key::Delete);
    assert!(viewport_cmds(&h).contains(&egui::ViewportCommand::RequestCut));
    // Shift+Delete is not a delete, and the text is untouched
    assert_eq!(txt(&mut h), "abc");
}

#[test]
fn the_edit_menu_has_cut_copy_and_paste() {
    use egui_kittest::kittest::Queryable;
    let env = Env::new("b-menu");
    let mut h = start(&env, "abc");
    h.get_by_label("Edit").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Cut").is_some());
    assert!(h.query_by_label_contains("Copy").is_some());
    h.get_by_label_contains("Paste").click();
    let mut asked = false;
    for _ in 0..4 {
        h.step();
        asked |= viewport_cmds(&h).contains(&egui::ViewportCommand::RequestPaste);
    }
    assert!(asked, "the Paste entry asks the window for the clipboard");
}

#[test]
fn a_selection_made_with_the_mouse_is_offered_as_primary() {
    let env = Env::new("b-primary");
    let mut h = start(&env, "one two three");
    let (a, b) = (at(&mut h, 0, 4), at(&mut h, 0, 7));
    drag(&mut h, a, b, Modifiers::NONE, PointerButton::Primary);
    assert_eq!(selection_offered(&h).as_deref(), Some("two"));
    // a double click on a word too
    let p = at(&mut h, 0, 9);
    click(&mut h, p, Modifiers::NONE, PointerButton::Primary);
    click(&mut h, p, Modifiers::NONE, PointerButton::Primary);
}

#[test]
fn a_middle_click_pastes_primary_where_it_was_made_and_a_drag_does_not() {
    let env = Env::new("b-middle");
    let mut h = start(&env, "abcdef\nabcdef");
    let p = at(&mut h, 1, 3);
    ev(&mut h, Event::PointerMoved(p));
    // (the window sends both in one frame)
    h.input_mut().events.push(Event::PointerButton {
        pos: p,
        button: PointerButton::Middle,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.input_mut().events.push(Event::MiddleClickPaste { pos: p, text: "XY".into() });
    h.step();
    ev(
        &mut h,
        Event::PointerButton { pos: p, button: PointerButton::Middle, pressed: false, modifiers: Modifiers::NONE },
    );
    assert_eq!(txt(&mut h), "abcdef\nabcXYdef");
    // a drag with the middle button is a column selection: nothing is pasted
    let (a, b) = (at(&mut h, 0, 1), at(&mut h, 0, 3));
    ev(&mut h, Event::PointerMoved(a));
    h.input_mut().events.push(Event::PointerButton {
        pos: a,
        button: PointerButton::Middle,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.input_mut().events.push(Event::MiddleClickPaste { pos: a, text: "QQ".into() });
    h.step();
    ev(&mut h, Event::PointerMoved(b));
    ev(
        &mut h,
        Event::PointerButton { pos: b, button: PointerButton::Middle, pressed: false, modifiers: Modifiers::NONE },
    );
    assert_eq!(txt(&mut h), "abcdef\nabcXYdef");
}

#[test]
fn the_find_field_copies_and_pastes_too() {
    let env = Env::new("b-findfield");
    let mut h = start(&env, "abc");
    press(&mut h, CMD, Key::F);
    h.run_steps(3);
    typed(&mut h, "needle");
    press(&mut h, CMD, Key::A);
    ev(&mut h, Event::Copy);
    assert_eq!(copied(&h).as_deref(), Some("needle"));
    ev(&mut h, Event::Paste("hay".into()));
    assert_eq!(h.state().find.opts.pattern, "hay");
    assert_eq!(txt(&mut h), "abc");
}

// ------------------------------------------------------------------------------ typing

#[test]
fn typing_accepts_non_latin_text_emoji_and_composed_input() {
    let env = Env::new("b-typing");
    let mut h = start(&env, "");
    typed(&mut h, "grüße ");
    typed(&mut h, "日本語 ");
    typed(&mut h, "مرحبا ");
    typed(&mut h, "😀👨\u{200d}👩\u{200d}👧 ");
    // AltGr gives a plain text event (Ctrl+Alt are down, the character arrives as text)
    h.event_modifiers(Event::Text("@".into()), Modifiers::ALT | Modifiers::CTRL);
    h.step();
    // a dead key plus a letter arrives as one composed character, or as base + combining mark
    typed(&mut h, "e\u{301}");
    // an input method: the commit event
    ev(&mut h, Event::Ime(egui::ImeEvent::Commit("漢字".into())));
    ev(&mut h, Event::Ime(egui::ImeEvent::Preedit { text: "ka".into(), active_range_chars: None }));
    assert_eq!(txt(&mut h), "grüße 日本語 مرحبا 😀👨\u{200d}👩\u{200d}👧 @e\u{301}漢字");
}

#[test]
fn control_characters_are_not_typed() {
    let env = Env::new("b-typing-ctl");
    let mut h = start(&env, "");
    typed(&mut h, "a\u{0}b\u{7f}c\u{1b}d");
    assert_eq!(txt(&mut h), "abcd");
}

#[test]
fn tab_key_inserts_the_indent_and_enter_keeps_it() {
    let env = Env::new("b-tab");
    let mut h = start(&env, "");
    plain(&mut h, Key::Tab);
    typed(&mut h, "x");
    plain(&mut h, Key::Enter);
    typed(&mut h, "y");
    let t = txt(&mut h);
    assert!(t.starts_with("    x\n    y") || t.starts_with("\tx\n\ty"), "{t:?}");
}

// ------------------------------------------------------------------------------ moving

#[test]
fn arrows_move_by_user_perceived_characters() {
    let env = Env::new("b-graphemes");
    // e + acute accent, a family emoji (a ZWJ sequence), a flag, and CR LF kept as it is
    let mut h = start(&env, "e\u{301}\u{1F468}\u{200d}\u{1F469}\u{200d}\u{1F467}\u{1F1E9}\u{1F1EA}z");
    plain(&mut h, Key::ArrowRight);
    assert_eq!(sels(&mut h), vec![(2, 2)]);
    plain(&mut h, Key::ArrowRight);
    assert_eq!(sels(&mut h), vec![(7, 7)]);
    plain(&mut h, Key::ArrowRight);
    assert_eq!(sels(&mut h), vec![(9, 9)]);
    plain(&mut h, Key::ArrowLeft);
    assert_eq!(sels(&mut h), vec![(7, 7)]);
    plain(&mut h, Key::ArrowLeft);
    plain(&mut h, Key::ArrowLeft);
    assert_eq!(sels(&mut h), vec![(0, 0)]);
}

#[test]
fn delete_and_backspace_take_a_whole_character() {
    let env = Env::new("b-graphemes-del");
    let mut h = start(&env, "e\u{301}x\u{1F468}\u{200d}\u{1F469}y");
    plain(&mut h, Key::Delete);
    assert_eq!(txt(&mut h), "x\u{1F468}\u{200d}\u{1F469}y");
    press(&mut h, CMD, Key::End);
    plain(&mut h, Key::ArrowLeft);
    plain(&mut h, Key::Backspace);
    assert_eq!(txt(&mut h), "xy");
}

#[test]
fn delete_in_front_of_and_backspace_behind_crlf_take_both_characters() {
    let env = Env::new("b-crlf");
    let mut h = start(&env, "ab\r\ncd");
    tab(&mut h).raw_eol = true;
    doc(&mut h).set_sels(vec![Sel::caret(2)]);
    plain(&mut h, Key::Delete);
    assert_eq!(txt(&mut h), "abcd");
    doc(&mut h).set_sels(vec![Sel::caret(0)]);
    doc(&mut h).insert_text("\r\n");
    plain(&mut h, Key::Backspace);
    assert_eq!(txt(&mut h), "abcd");
}

#[test]
fn backspace_and_delete_at_the_line_borders_join_lines() {
    let env = Env::new("b-borders");
    let mut h = start(&env, "ab\ncd\nef");
    doc(&mut h).set_sels(vec![Sel::caret(3)]);
    plain(&mut h, Key::Backspace);
    assert_eq!(txt(&mut h), "abcd\nef");
    doc(&mut h).set_sels(vec![Sel::caret(4)]);
    plain(&mut h, Key::Delete);
    assert_eq!(txt(&mut h), "abcdef");
    // at the very start and the very end nothing happens
    doc(&mut h).set_sels(vec![Sel::caret(0)]);
    plain(&mut h, Key::Backspace);
    press(&mut h, CMD, Key::End);
    plain(&mut h, Key::Delete);
    assert_eq!(txt(&mut h), "abcdef");
}

#[test]
fn home_is_smart_and_end_goes_to_the_end() {
    let env = Env::new("b-home");
    let mut h = start(&env, "    hello world\nx");
    doc(&mut h).set_sels(vec![Sel::caret(10)]);
    plain(&mut h, Key::Home);
    assert_eq!(sels(&mut h), vec![(4, 4)]);
    plain(&mut h, Key::Home);
    assert_eq!(sels(&mut h), vec![(0, 0)]);
    plain(&mut h, Key::Home);
    assert_eq!(sels(&mut h), vec![(4, 4)]);
    plain(&mut h, Key::End);
    assert_eq!(sels(&mut h), vec![(15, 15)]);
    press(&mut h, Modifiers::SHIFT, Key::Home);
    assert_eq!(sels(&mut h), vec![(15, 4)]);
}

#[test]
fn ctrl_arrows_move_by_word_and_ctrl_home_end_by_document() {
    let env = Env::new("b-words");
    let mut h = start(&env, "foo bar_baz, qux\nnext");
    press(&mut h, CMD, Key::ArrowRight);
    let first = sels(&mut h)[0].1;
    assert!(first == 3 || first == 4, "first word end/start {first}");
    press(&mut h, CMD, Key::ArrowRight);
    let second = sels(&mut h)[0].1;
    assert!(second > first && second <= 12, "second stop {second}");
    press(&mut h, CMD, Key::ArrowLeft);
    assert_eq!(sels(&mut h)[0].1, first);
    press(&mut h, CMD, Key::End);
    assert_eq!(sels(&mut h), vec![(21, 21)]);
    press(&mut h, CMD, Key::Home);
    assert_eq!(sels(&mut h), vec![(0, 0)]);
    press(&mut h, CMD | Modifiers::SHIFT, Key::End);
    assert_eq!(sels(&mut h), vec![(0, 21)]);
}

#[test]
fn up_and_down_keep_the_column_and_page_keys_move_a_page() {
    let env = Env::new("b-updown");
    let text: String = (0..200).map(|i| format!("line {i} {}\n", "x".repeat(i % 7 * 5))).collect();
    let mut h = start(&env, &text);
    let p8 = doc(&mut h).pos(1, 8);
    doc(&mut h).set_sels(vec![Sel::caret(p8)]);
    plain(&mut h, Key::ArrowDown);
    plain(&mut h, Key::ArrowDown);
    let hd = doc(&mut h).sels[0].head;
    let (l, c) = doc(&mut h).line_col(hd);
    assert_eq!((l, c), (3, 8));
    plain(&mut h, Key::PageDown);
    let hd = doc(&mut h).sels[0].head;
    let (l2, _) = doc(&mut h).line_col(hd);
    assert!(l2 > 10 && l2 < 80, "page down went to {l2}");
    plain(&mut h, Key::PageUp);
    let hd = doc(&mut h).sels[0].head;
    let (l3, _) = doc(&mut h).line_col(hd);
    assert!(l3 <= 3, "page up went to {l3}");
}

// ------------------------------------------------------------------------------ selecting

#[test]
fn shift_movement_selects_and_a_plain_arrow_collapses() {
    let env = Env::new("b-shiftsel");
    let mut h = start(&env, "hello world");
    press(&mut h, Modifiers::SHIFT, Key::ArrowRight);
    press(&mut h, Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(sels(&mut h), vec![(0, 2)]);
    plain(&mut h, Key::ArrowRight);
    assert_eq!(sels(&mut h), vec![(2, 2)]);
    press(&mut h, Modifiers::SHIFT, Key::ArrowRight);
    plain(&mut h, Key::ArrowLeft);
    assert_eq!(sels(&mut h), vec![(2, 2)]);
    press(&mut h, CMD, Key::A);
    assert_eq!(sels(&mut h), vec![(0, 11)]);
}

#[test]
fn mouse_click_drag_double_triple_and_shift_click() {
    let env = Env::new("b-mouse");
    let mut h = start(&env, "one two three\nsecond line\nthird");
    left_click(&mut h, 0, 5);
    assert_eq!(sels(&mut h), vec![(5, 5)]);
    // drag
    let (a, b) = (at(&mut h, 0, 2), at(&mut h, 1, 3));
    drag(&mut h, a, b, Modifiers::NONE, PointerButton::Primary);
    assert_eq!(sels(&mut h), vec![(2, 17)]);
    // double click: the word
    let p = at(&mut h, 0, 5);
    click(&mut h, p, Modifiers::NONE, PointerButton::Primary);
    quick_click(&mut h, p);
    assert_eq!(sels(&mut h), vec![(4, 7)]);
    // triple click: the line with its newline
    quick_click(&mut h, p);
    assert_eq!(sels(&mut h), vec![(0, 14)]);
    // shift+click extends from the anchor
    left_click(&mut h, 0, 2);
    let p = at(&mut h, 1, 4);
    click(&mut h, p, Modifiers::SHIFT, PointerButton::Primary);
    assert_eq!(sels(&mut h), vec![(2, 18)]);
}

// ------------------------------------------------------------------------------ editing

#[test]
fn tab_and_shift_tab_indent_and_outdent_the_selected_lines() {
    let env = Env::new("b-indent");
    let mut h = start(&env, "a\nb\nc");
    doc(&mut h).set_sels(vec![Sel { anchor: 0, head: 3 }]);
    plain(&mut h, Key::Tab);
    let t = txt(&mut h);
    let unit = if t.starts_with('\t') { "\t" } else { "    " };
    assert_eq!(t, format!("{unit}a\n{unit}b\nc"));
    press(&mut h, Modifiers::SHIFT, Key::Tab);
    assert_eq!(txt(&mut h), "a\nb\nc");
    // outdent works without a selection too
    doc(&mut h).set_sels(vec![Sel::caret(0)]);
    plain(&mut h, Key::Tab);
    press(&mut h, Modifiers::SHIFT, Key::Tab);
    assert_eq!(txt(&mut h), "a\nb\nc");
}

#[test]
fn undo_redo_with_ctrl_z_ctrl_y_and_ctrl_shift_z() {
    let env = Env::new("b-undo");
    let mut h = start(&env, "");
    typed(&mut h, "one");
    plain(&mut h, Key::Enter);
    typed(&mut h, "two");
    press(&mut h, CMD, Key::Z);
    assert_eq!(txt(&mut h), "one\n");
    press(&mut h, CMD, Key::Z);
    press(&mut h, CMD, Key::Z);
    assert_eq!(txt(&mut h), "");
    press(&mut h, CMD, Key::Y);
    assert_eq!(txt(&mut h), "one");
    press(&mut h, CMD | Modifiers::SHIFT, Key::Z);
    assert_eq!(txt(&mut h), "one\n");
}

// ------------------------------------------------------------------------------ the window

#[test]
fn zoom_with_ctrl_wheel_and_ctrl_plus_minus_zero() {
    let env = Env::new("b-zoom");
    let mut h = start(&env, "hello");
    let f0 = h.state().settings.font_size;
    press(&mut h, CMD, Key::Equals);
    assert!(h.state().settings.font_size > f0);
    press(&mut h, CMD, Key::Minus);
    press(&mut h, CMD, Key::Minus);
    assert!(h.state().settings.font_size < f0);
    press(&mut h, CMD, Key::Num0);
    assert_eq!(h.state().settings.font_size, 14.0);
    let p = at(&mut h, 0, 2);
    ev(&mut h, Event::PointerMoved(p));
    evm(
        &mut h,
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 2.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: CMD,
        },
        CMD,
    );
    assert!(h.state().settings.font_size > 14.0, "ctrl+wheel up zooms in: {}", h.state().settings.font_size);
}

#[test]
fn the_wheel_scrolls_the_text() {
    let env = Env::new("b-wheel");
    let text: String = (0..500).map(|i| format!("line {i}\n")).collect();
    let mut h = start(&env, &text);
    let p = at(&mut h, 2, 2);
    ev(&mut h, Event::PointerMoved(p));
    ev(
        &mut h,
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -5.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        },
    );
    h.run_steps(3);
    let top = tab(&mut h).view.top;
    assert!(top > 2.0, "scrolled to {top}");
    ev(
        &mut h,
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 50.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        },
    );
    h.run_steps(3);
    assert_eq!(tab(&mut h).view.top, 0.0);
}

#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn dropped(p: std::path::PathBuf) -> egui::DroppedFileHandle {
    std::sync::Arc::new(Dropped(p))
}

#[test]
fn files_dropped_on_the_window_open_in_tabs() {
    let env = Env::new("b-drop");
    let a = env.file("dropped_a.txt", b"alpha");
    let b = env.file("dropped_b.txt", b"beta");
    let mut h = start(&env, "");
    let n = h.state().tabs.len();
    h.input_mut().dropped_files = vec![dropped(a), dropped(b)];
    h.step();
    crate::gui_tests::until(&mut h, "drop load", 20, Duration::from_millis(250), |a| {
        a.tabs.len() == n + 2 && a.tabs.iter().all(|t| !matches!(t.body, crate::tab::Body::Loading(_)))
    });
    let titles: Vec<String> = h.state().tabs.iter().map(|t| t.title.clone()).collect();
    assert!(titles.contains(&"dropped_a.txt".to_string()) && titles.contains(&"dropped_b.txt".to_string()));
}

#[test]
fn the_window_title_shows_the_file_and_the_unsaved_state() {
    let env = Env::new("b-title");
    let p = env.file("titled.txt", b"abc");
    let mut h = start(&env, "");
    h.state_mut().open_path(&p);
    crate::gui_tests::until(&mut h, "load", 20, Duration::from_millis(250), |a| {
        a.tabs.iter().any(|t| t.path.is_some() && matches!(t.body, crate::tab::Body::Text(_)))
    });
    h.run_steps(3);
    let t = h.state().window_title.clone();
    assert!(t.ends_with("titled.txt - axross-notepad") && !t.starts_with('*'), "{t}");
    typed(&mut h, "x");
    h.run_steps(2);
    let t = h.state().window_title.clone();
    assert!(t.starts_with('*') && t.contains("titled.txt"), "{t}");
    press(&mut h, CMD, Key::S);
    crate::gui_tests::until(&mut h, "saved", 20, Duration::from_millis(250), |a| !a.window_title.starts_with('*'));
}

// ------------------------------------------------------------------------------ more basics

#[test]
fn typing_and_enter_replace_the_selection() {
    let env = Env::new("b-replace-sel");
    let mut h = start(&env, "hello world");
    doc(&mut h).set_sels(vec![Sel { anchor: 0, head: 5 }]);
    typed(&mut h, "J");
    assert_eq!(txt(&mut h), "J world");
    doc(&mut h).set_sels(vec![Sel { anchor: 1, head: 2 }]);
    plain(&mut h, Key::Enter);
    assert_eq!(txt(&mut h), "J\nworld");
    doc(&mut h).set_sels(vec![Sel { anchor: 0, head: 2 }]);
    plain(&mut h, Key::Backspace);
    assert_eq!(txt(&mut h), "world");
}

#[test]
fn ctrl_backspace_and_ctrl_delete_take_a_word() {
    let env = Env::new("b-wordkill");
    let mut h = start(&env, "alpha beta gamma");
    doc(&mut h).set_sels(vec![Sel::caret(10)]);
    press(&mut h, CMD, Key::Backspace);
    assert_eq!(txt(&mut h), "alpha  gamma");
    press(&mut h, CMD, Key::Delete);
    assert_eq!(txt(&mut h), "alpha gamma");
}

#[test]
fn ctrl_shift_arrows_select_by_word_and_escape_collapses() {
    let env = Env::new("b-wordsel");
    let mut h = start(&env, "alpha beta gamma");
    press(&mut h, CMD | Modifiers::SHIFT, Key::ArrowRight);
    let (a, h1) = sels(&mut h)[0];
    assert_eq!(a, 0);
    assert!(h1 >= 5, "{h1}");
    plain(&mut h, Key::Escape);
    let (a, hd) = sels(&mut h)[0];
    assert_eq!(a, hd);
}

#[test]
fn go_to_line_jumps_and_a_dirty_tab_asks_before_it_closes() {
    let env = Env::new("b-goto");
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let mut h = start(&env, &text);
    press(&mut h, CMD, Key::G);
    h.run_steps(2);
    assert!(matches!(h.state().modal, Some(crate::app::Modal::Goto(_))));
    typed(&mut h, "42");
    plain(&mut h, Key::Enter);
    h.run_steps(2);
    let hd = doc(&mut h).sels[0].head;
    assert_eq!(doc(&mut h).line_col(hd).0, 41);
    // the tab holds text that is not saved: closing asks
    press(&mut h, CMD, Key::W);
    h.run_steps(2);
    assert!(matches!(h.state().modal, Some(crate::app::Modal::ConfirmClose(_))), "{:?}", h.state().modal.is_some());
}

#[test]
fn the_scrollbar_drags_the_view() {
    let env = Env::new("b-scrollbar");
    let text: String = (0..1000).map(|i| format!("line {i}\n")).collect();
    let mut h = start(&env, &text);
    let (_, _, _, vbar) = tab(&mut h).view.last_geo.unwrap();
    let a = Pos2::new(vbar.center().x, vbar.top() + 10.0);
    let b = Pos2::new(vbar.center().x, vbar.center().y);
    drag(&mut h, a, b, Modifiers::NONE, PointerButton::Primary);
    h.run_steps(2);
    let top = tab(&mut h).view.top;
    assert!(top > 300.0 && top < 700.0, "dragged to the middle: {top}");
}

#[test]
fn an_input_method_shows_what_it_composes_and_commits_it() {
    let env = Env::new("b-ime");
    let mut h = start(&env, "");
    ev(&mut h, Event::Ime(egui::ImeEvent::Preedit { text: "にほん".into(), active_range_chars: None }));
    assert_eq!(tab(&mut h).view.preedit, "にほん");
    assert_eq!(txt(&mut h), "");
    // the window is told where the caret is, or it never turns the input method on
    assert!(h.output().platform_output.ime.is_some());
    ev(&mut h, Event::Ime(egui::ImeEvent::Commit("日本".into())));
    assert_eq!(txt(&mut h), "日本");
    assert_eq!(tab(&mut h).view.preedit, "");
}

#[test]
fn a_tab_that_is_not_modified_closes_without_asking() {
    let env = Env::new("b-close-clean");
    let p = env.file("clean.txt", b"abc");
    let mut h = start(&env, "");
    h.state_mut().open_path(&p);
    crate::gui_tests::until(&mut h, "load", 20, Duration::from_millis(250), |a| {
        a.tabs.iter().any(|t| t.path.is_some() && matches!(t.body, crate::tab::Body::Text(_)))
    });
    h.run_steps(2);
    let n = h.state().tabs.len();
    press(&mut h, CMD, Key::W);
    h.run_steps(2);
    assert!(h.state().modal.is_none());
    assert_eq!(h.state().tabs.len(), n - 1);
}

#[test]
fn the_context_menu_has_cut_copy_paste_and_select_all() {
    use egui_kittest::kittest::Queryable;
    let env = Env::new("b-context");
    let mut h = start(&env, "some text");
    let p = at(&mut h, 0, 3);
    click(&mut h, p, Modifiers::NONE, PointerButton::Secondary);
    h.run_steps(3);
    assert!(h.query_by_label_contains("Cut").is_some());
    assert!(h.query_by_label_contains("Copy").is_some());
    assert!(h.query_by_label_contains("Paste").is_some());
    h.get_by_label_contains("Select all").click();
    h.run_steps(3);
    assert_eq!(sels(&mut h), vec![(0, 9)]);
}

// ---------------------------------------------------------------------------- start here (a folder argument)

/// Everything below `dir`, to see that nothing was created there.
fn listing(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    v.sort();
    v
}

#[test]
fn a_folder_gives_a_new_empty_tab_whose_dialogs_start_there_and_writes_nothing() {
    let env = Env::new("here");
    let work = env.dir.join("work é here");
    std::fs::create_dir_all(&work).unwrap();
    let file = env.file("a.txt", b"a\n");
    let mut h = harness(&env, false);
    h.state_mut().open_path(&work);
    h.state_mut().open_path(&file);
    until(&mut h, "start here", 10, FRAME, |a| {
        a.tabs.len() == 2 && a.tabs.iter().all(|t| matches!(t.body, Body::Text(_)))
    });
    let dir = std::fs::canonicalize(&work).unwrap();
    let i = h.state().tabs.iter().position(|t| t.path.is_none()).expect("an untitled tab");
    assert_eq!(h.state().tabs[i].start_dir.as_ref(), Some(&dir));
    h.state_mut().active = i;
    assert_eq!(h.state().current_folder(), dir);
    for key in [Key::O, Key::S] {
        let m = if key == Key::S { Modifiers::COMMAND | Modifiers::SHIFT } else { Modifiers::COMMAND };
        h.key_press_modifiers(m, key);
        h.run_steps(3);
        assert_eq!(h.state().picker.as_ref().expect("a dialog").dir, dir);
        h.state_mut().picker = None;
    }
    assert!(listing(&work).is_empty(), "nothing is created in the folder");
    // the folder survives a restart once there is text to keep
    h.state_mut().text().unwrap().doc.insert_text("kept");
    assert_eq!(h.state().session_snapshot().tabs.iter().find(|t| t.path.is_none()).unwrap().start_dir, Some(dir));
    assert!(listing(&work).is_empty());
}

#[test]
fn a_missing_start_folder_says_so_and_nothing_is_created() {
    let env = Env::new("here-missing");
    let mut gone = env.dir.join("gone").into_os_string();
    gone.push(std::path::MAIN_SEPARATOR_STR);
    let mut h = harness(&env, false);
    h.state_mut().open_path(Path::new(&gone));
    until(&mut h, "start here", 10, FRAME, |a| a.tabs.iter().all(|t| !matches!(t.body, Body::Loading(_))));
    let Body::Failed(msg) = &h.state().tabs.last().unwrap().body else { panic!("a message") };
    assert!(msg.contains("cannot start in this folder"), "{msg}");
    assert!(!env.dir.join("gone").exists());
}

#[cfg(unix)]
#[test]
fn an_unreadable_start_folder_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new("here-locked");
    let locked = env.dir.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    // (root reads any folder: nothing to see then)
    let readable = std::fs::read_dir(&locked).is_ok();
    let mut h = harness(&env, false);
    h.state_mut().open_path(&locked);
    until(&mut h, "start here", 10, FRAME, |a| a.tabs.iter().all(|t| !matches!(t.body, Body::Loading(_))));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(matches!(h.state().tabs.last().unwrap().body, Body::Failed(_)), !readable);
}

struct Unlistable;

impl FsOps for Unlistable {
    fn canonicalize(&self, p: &Path) -> io::Result<PathBuf> {
        Ok(p.to_path_buf())
    }
    fn len(&self, _: &Path) -> io::Result<u64> {
        Ok(0)
    }
    fn ascii_compatible(&self, _: &Path) -> bool {
        true
    }
    fn load(&self, _: &Path, _: Option<Encoding>, _: &Progress) -> io::Result<Loaded> {
        unreachable!("a folder is never read as a file")
    }
    fn stamp(&self, p: &Path) -> io::Result<Stamp> {
        RealFs.stamp(p)
    }
    fn folder(&self, _: &Path) -> Option<io::Result<()>> {
        Some(Err(io::ErrorKind::PermissionDenied.into()))
    }
}

#[test]
fn a_start_folder_that_cannot_be_listed_is_a_message_not_a_tab_there() {
    let env = Env::new("here-denied");
    let mut h = harness(&env, false);
    h.state_mut().fs = std::sync::Arc::new(Unlistable);
    h.state_mut().open_path(&env.dir);
    until(&mut h, "start here", 10, FRAME, |a| a.tabs.iter().all(|t| !matches!(t.body, Body::Loading(_))));
    let t = h.state().tabs.last().unwrap();
    assert!(matches!(t.body, Body::Failed(_)) && t.start_dir.is_none());
}

#[test]
fn a_folder_handed_to_the_running_window_starts_there_beside_files() {
    use axross_notepad_core::instance::{Role, Transport, acquire};
    let env = Env::new("here-handover");
    let work = env.dir.join("-dash dir");
    std::fs::create_dir_all(&work).unwrap();
    let file = env.file("b.txt", b"b\n");
    let mut h = harness(&env, false);
    let state = env.dir.join("inst");
    let Role::Primary(p) = acquire(&state, None, &[], Transport::native()) else { panic!("the editor") };
    h.state_mut().instance = Some(p);
    let sent = [work.clone(), file.clone(), env.dir.join("nowhere.txt")];
    assert!(matches!(acquire(&state, None, &sent, Transport::native()), Role::Forwarded));
    until(&mut h, "the hand-over", 10, FRAME, |a| {
        a.tabs.len() == 3 && a.tabs.iter().all(|t| !matches!(t.body, Body::Loading(_)))
    });
    let tabs = &h.state().tabs;
    let dir = std::fs::canonicalize(&work).unwrap();
    assert!(tabs.iter().any(|t| t.path.is_none() && t.start_dir.as_ref() == Some(&dir)));
    assert!(tabs.iter().any(|t| t.path.is_some() && matches!(t.body, Body::Text(_))));
    assert!(tabs.iter().any(|t| matches!(t.body, Body::Failed(_))));
    assert!(listing(&work).is_empty());
}

#[test]
fn a_file_of_the_session_that_is_a_folder_now_keeps_its_unsaved_text() {
    let env = Env::new("here-dirty");
    let dirty = env.file("dirty.txt", b"old\n");
    let clean = env.file("clean.txt", b"c\n");
    let id = {
        let mut h = harness(&env, false);
        h.state_mut().open_path(&clean);
        h.state_mut().open_path(&dirty);
        until(&mut h, "both", 10, FRAME, |a| a.tabs.iter().all(|t| matches!(t.body, Body::Text(_))));
        h.state_mut().active = 1;
        h.state_mut().text().unwrap().doc.insert_text("unsaved ");
        h.state_mut().persist_now();
        h.state().tabs[1].id
    };
    for p in [&dirty, &clean] {
        std::fs::remove_file(p).unwrap();
        std::fs::create_dir(p).unwrap();
    }
    let mut h = harness(&env, true);
    until(&mut h, "restore", 10, FRAME, |a| a.tabs.iter().all(|t| !matches!(t.body, Body::Loading(_))));
    let tabs = &h.state().tabs;
    assert_eq!(tabs.len(), 2);
    assert!(tabs.iter().all(|t| t.start_dir.is_none() && t.path.is_some()), "no tab became a start-here tab");
    assert!(matches!(tabs[0].body, Body::Failed(_)), "the clean one says so");
    let Body::Text(t) = &tabs[1].body else { panic!("the unsaved text is shown") };
    assert!(t.doc.is_dirty() && t.doc.text() == "unsaved old\n", "{}", t.doc.text());
    h.state_mut().persist_now();
    assert_eq!(h.state().store.read_backup(id).map(|r| r.to_string()).as_deref(), Some("unsaved old\n"));
}

#[test]
fn a_reload_of_a_file_that_became_a_folder_says_so() {
    let env = Env::new("here-reload");
    let p = env.file("a.txt", b"a\n");
    let mut h = harness(&env, false);
    h.state_mut().open_path(&p);
    until(&mut h, "open", 10, FRAME, |a| a.tabs.iter().all(|t| matches!(t.body, Body::Text(_))));
    std::fs::remove_file(&p).unwrap();
    std::fs::create_dir(&p).unwrap();
    let i = h.state().active;
    for large in [false, true] {
        if large {
            h.state_mut().load_large_for_editing(i);
        } else {
            h.state_mut().reload(i, None);
        }
        until(&mut h, "reload", 10, FRAME, |a| a.tabs.iter().all(|t| !matches!(t.body, Body::Loading(_))));
        let t = &h.state().tabs[i];
        assert!(matches!(&t.body, Body::Failed(m) if m.contains("a.txt")), "large: {large}");
        assert!(t.start_dir.is_none());
    }
}

#[test]
fn the_start_folder_of_a_tab_with_text_survives_a_restart() {
    let env = Env::new("here-restart");
    let work = env.dir.join("w");
    std::fs::create_dir_all(&work).unwrap();
    {
        let mut h = harness(&env, false);
        h.state_mut().open_path(&work);
        until(&mut h, "start here", 10, FRAME, |a| a.tabs.iter().all(|t| matches!(t.body, Body::Text(_))));
        h.state_mut().text().unwrap().doc.insert_text("kept");
        h.state_mut().persist_now();
    }
    let h = harness(&env, true);
    let t = h.state().tabs.iter().find(|t| t.path.is_none()).expect("the tab");
    assert_eq!(t.start_dir, Some(std::fs::canonicalize(&work).unwrap()));
}

fn caret_line_col(t: &TextTab) -> (usize, usize) {
    let at = t.doc.sels[0].head;
    let line = t.doc.rope.char_to_line(at);
    (line + 1, at - t.doc.rope.line_to_char(line) + 1)
}

#[test]
fn a_position_places_the_caret_in_a_new_and_in_an_open_file() {
    let env = Env::new("position");
    let p = env.file("a.txt", "one\ntwo ü three\nx\n".as_bytes());
    let mut h = harness(&env, false);
    h.state_mut().open_position(&p, Some((2, 6)));
    until(&mut h, "open", 10, FRAME, |a| a.tabs.iter().all(|t| matches!(t.body, Body::Text(_))));
    h.run_steps(3);
    assert_eq!(caret_line_col(h.state_mut().text().unwrap()), (2, 6));
    // past the end: the last place there is
    h.state_mut().open_position(&p, Some((99, 99)));
    // (a temporary folder with a second name, as on macOS and Windows: loaded first, then one tab again)
    until(&mut h, "still one tab", 10, FRAME, |a| {
        a.tabs.len() == 1 && a.tabs.iter().all(|t| matches!(t.body, Body::Text(_)))
    });
    let t = h.state_mut().text().unwrap();
    assert_eq!(t.doc.sels[0].head, t.doc.len_chars());
    // the same file by another name: the tab there is takes the position
    #[cfg(unix)]
    {
        let link = env.dir.join("link.txt");
        std::os::unix::fs::symlink(&p, &link).unwrap();
        h.state_mut().open_position(&link, Some((2, 3)));
        until(&mut h, "one tab", 10, FRAME, |a| a.tabs.len() == 1);
        assert_eq!(caret_line_col(h.state_mut().text().unwrap()), (2, 3));
    }
}

#[test]
fn a_position_is_handed_to_the_running_window() {
    use axross_notepad_core::instance::{Role, Transport, acquire, acquire_at};
    let env = Env::new("position-handover");
    let a = env.file("a.txt", b"a\n");
    let b = env.file("b.txt", b"1\n2\n3456\n");
    let mut h = harness(&env, false);
    let state = env.dir.join("inst");
    let Role::Primary(p) = acquire(&state, None, &[], Transport::native()) else { panic!("the editor") };
    h.state_mut().instance = Some(p);
    let sent = [a, b.clone()];
    assert!(matches!(acquire_at(&state, None, &sent, &[(1, 3, 2)], Transport::native()), Role::Forwarded));
    until(&mut h, "the hand-over", 10, FRAME, |a| {
        a.tabs.len() == 2 && a.tabs.iter().all(|t| matches!(t.body, Body::Text(_)))
    });
    let i = h.state().tabs.iter().position(|t| t.title == "b.txt").unwrap();
    h.state_mut().active = i;
    assert_eq!(caret_line_col(h.state_mut().text().unwrap()), (3, 2));
}
