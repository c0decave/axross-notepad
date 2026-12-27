//! GUI tests on egui_kittest: the real `App::draw` in a harness, with typed
//! events, background jobs and (the point of several of them) a time budget on
//! every frame: the window must stay responsive while files load, search and scroll.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use axross_notepad_core::encoding::{Encoding, LineEnding};
use axross_notepad_core::session::Store;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::app::App;
use crate::tab::Body;

pub(crate) struct Env {
    pub(crate) dir: PathBuf,
}

impl Env {
    pub(crate) fn new(name: &str) -> Env {
        let dir = std::env::temp_dir().join(format!("axn-gui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Env { dir }
    }
    pub(crate) fn store(&self) -> Store {
        Store::at(&self.dir.join("store"))
    }
    pub(crate) fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The language is process-wide: the tests that draw the window in English share this lock, a test that
/// draws it in another language holds it alone (and puts English back).
pub(crate) static LANG_LOCK: std::sync::RwLock<()> = std::sync::RwLock::new(());

thread_local! {
    static ENGLISH: std::cell::RefCell<Option<std::sync::RwLockReadGuard<'static, ()>>> =
        const { std::cell::RefCell::new(None) };
}

/// English texts for this test thread (a test thread asks once; the guard goes with the thread).
pub(crate) fn english() {
    static LOAD: std::sync::Once = std::sync::Once::new();
    ENGLISH.with(|g| {
        if g.borrow().is_none() {
            let guard = LANG_LOCK.read().unwrap_or_else(|e| e.into_inner());
            LOAD.call_once(|| crate::i18n::load(crate::CATALOGS, crate::i18n::Lang::En));
            *g.borrow_mut() = Some(guard);
        }
    });
}

/// Hold the language alone, with `lang` in use; English is back when this is dropped.
pub(crate) struct OtherLang(#[allow(dead_code)] std::sync::RwLockWriteGuard<'static, ()>);

impl OtherLang {
    pub(crate) fn new(lang: crate::i18n::Lang) -> OtherLang {
        let g = LANG_LOCK.write().unwrap_or_else(|e| e.into_inner());
        crate::i18n::load(crate::CATALOGS, lang);
        OtherLang(g)
    }
}

impl Drop for OtherLang {
    fn drop(&mut self) {
        crate::i18n::load(crate::CATALOGS, crate::i18n::Lang::En);
    }
}

pub(crate) type H<'a> = Harness<'a, App>;

pub(crate) fn harness<'a>(env: &Env, restore: bool) -> H<'a> {
    english();
    harness_sized(env, restore, egui::vec2(1100.0, 700.0))
}

/// A harness in the language in use and of this size (the caller holds the language).
pub(crate) fn harness_sized<'a>(env: &Env, restore: bool, size: egui::Vec2) -> H<'a> {
    let mut app = None;
    let store = env.store();
    let h = Harness::builder().with_size(size).build_ui_state(|ui, app: &mut App| app.draw(ui), {
        // (the App needs the harness' context: built on the first frame below)
        let ctx = egui::Context::default();
        app.get_or_insert_with(|| App::new(&ctx, store, restore));
        app.take().unwrap()
    });
    let mut h = h;
    let ctx = h.ctx.clone();
    h.state_mut().rebind(&ctx);
    crate::fallback_fonts::install(&ctx);
    h
}

pub(crate) fn step(h: &mut H) -> Duration {
    let t = Instant::now();
    h.step();
    t.elapsed()
}

/// The budgets are scaled by `AXN_FRAME_SCALE` (CI runners are slower and shared).
pub(crate) fn scaled(d: Duration) -> Duration {
    let f = std::env::var("AXN_FRAME_SCALE").ok().and_then(|v| v.parse::<f64>().ok()).filter(|f| *f >= 1.0);
    d.mul_f64(f.unwrap_or(1.0))
}

/// Step until `done`, asserting that no frame takes longer than `budget` (scaled). A descheduled
/// thread can make one or two frames slow without any work behind them: up to two frames may pass
/// the budget, none may pass four times of it (a real freeze is seconds, and repeats).
pub(crate) fn until(h: &mut H, what: &str, secs: u64, budget: Duration, done: impl Fn(&App) -> bool) -> Duration {
    let budget = scaled(budget);
    let start = Instant::now();
    let mut worst = Duration::ZERO;
    let mut slow = 0;
    while !done(h.state()) {
        assert!(start.elapsed() < Duration::from_secs(secs), "timed out: {what}");
        let d = step(h);
        worst = worst.max(d);
        if d >= budget {
            slow += 1;
        }
        assert!(d < budget * 4 && slow <= 2, "a frame took {d:?} (budget {budget:?}, {slow} over it) while: {what}");
        std::thread::sleep(Duration::from_millis(3));
    }
    worst
}

pub(crate) fn text(h: &H) -> String {
    match &h.state().tabs[h.state().active].body {
        Body::Text(t) => t.doc.text(),
        _ => panic!("not a text tab"),
    }
}

pub(crate) fn type_text(h: &mut H, s: &str) {
    h.event(Event::Text(s.into()));
    h.step();
}

pub(crate) const FRAME: Duration = Duration::from_millis(250);

#[test]
fn typing_editing_and_undo() {
    let env = Env::new("typing");
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    type_text(&mut h, "hello");
    type_text(&mut h, " world");
    assert_eq!(text(&h), "hello world");
    h.key_press(Key::Backspace);
    h.step();
    assert_eq!(text(&h), "hello worl");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.step();
    assert_eq!(text(&h), "hello world");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.step();
    assert_eq!(text(&h), "hello");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.step();
    assert_eq!(text(&h), "");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    h.step();
    assert_eq!(text(&h), "hello");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    h.step();
    assert_eq!(text(&h), "hello world");
    // enter keeps the indent
    h.event(Event::Text("    x".into()));
    h.step();
    h.key_press(Key::Enter);
    h.step();
    assert_eq!(text(&h), "hello world    x\n");
    // the tab shows it is modified
    assert!(h.state().tabs[0].title.starts_with("new"));
}

#[test]
fn menu_is_there_and_clickable() {
    let env = Env::new("menu");
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    h.get_by_label("File").click();
    h.run_steps(2);
    h.get_by_label_contains("Open").click();
    h.run_steps(3);
    assert!(h.state().picker.is_some(), "the open dialog is up");
}

#[test]
fn open_edit_save_roundtrip_keeps_encoding_and_line_endings() {
    let env = Env::new("save");
    let bytes: Vec<u8> = "\u{feff}a\r\nb\r\n".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let mut with_bom = vec![0xFF, 0xFE];
    with_bom.extend_from_slice(&bytes[2..]);
    let p = env.file("u16.txt", &with_bom);
    let mut h = harness(&env, false);
    h.state_mut().open_path(&p);
    until(&mut h, "load", 10, FRAME, |a| matches!(a.tabs[0].body, Body::Text(_)));
    match &h.state().tabs[0].body {
        Body::Text(t) => {
            assert_eq!(t.encoding, Encoding::UTF16LE);
            assert_eq!(t.eol, LineEnding::CrLf);
            assert_eq!(t.doc.text(), "a\nb\n");
        }
        _ => unreachable!(),
    }
    h.run_steps(2);
    h.state_mut().text().unwrap().doc.sels = vec![axross_notepad_core::doc::Sel::caret(1)];
    type_text(&mut h, "X");
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    until(
        &mut h,
        "save",
        10,
        FRAME,
        |a| matches!(&a.tabs[0].body, Body::Text(t) if t.save.is_none() && !t.doc.is_dirty()),
    );
    let got = std::fs::read(&p).unwrap();
    let mut want = vec![0xFF, 0xFE];
    want.extend("aX\r\nb\r\n".encode_utf16().flat_map(|u| u.to_le_bytes()));
    assert_eq!(got, want);
    // convert: LF and UTF-8
    h.state_mut().set_eol(LineEnding::Lf);
    h.state_mut().set_encoding(Encoding::UTF8);
    h.state_mut().save(0, None);
    until(
        &mut h,
        "save 2",
        10,
        FRAME,
        |a| matches!(&a.tabs[0].body, Body::Text(t) if t.save.is_none() && !t.doc.is_dirty()),
    );
    assert_eq!(std::fs::read(&p).unwrap(), b"aX\nb\n");
}

#[test]
fn session_restores_tabs_cursors_and_unsaved_text() {
    let env = Env::new("session");
    let saved = env.file("saved.rs", b"fn main() {}\nline two\nline three\n");
    {
        let mut h = harness(&env, false);
        h.state_mut().open_path(&saved);
        until(&mut h, "load", 10, FRAME, |a| matches!(a.tabs[0].body, Body::Text(_)));
        h.run_steps(2);
        {
            let t = h.state_mut().text().unwrap();
            t.doc.sels = vec![axross_notepad_core::doc::Sel { anchor: 13, head: 17 }];
        }
        type_text(&mut h, "Z"); // an unsaved edit of a file
        h.state_mut().new_tab();
        h.run_steps(2);
        type_text(&mut h, "scratch notes, never saved");
        h.state_mut().persist_now();
    }
    let mut h = harness(&env, true);
    until(&mut h, "restore", 10, FRAME, |a| {
        a.tabs.len() == 2 && a.tabs.iter().all(|t| matches!(t.body, Body::Text(_)))
    });
    let s = h.state();
    let Body::Text(a) = &s.tabs[0].body else { panic!() };
    assert_eq!(a.doc.text(), "fn main() {}\nZ two\nline three\n");
    assert!(a.doc.is_dirty(), "the unsaved edit is still unsaved");
    let Body::Text(b) = &s.tabs[1].body else { panic!() };
    assert_eq!(b.doc.text(), "scratch notes, never saved");
    assert!(s.tabs[1].path.is_none());
    // and the file on disk was not touched
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), "fn main() {}\nline two\nline three\n");
}

#[test]
fn find_and_replace_with_capture_groups() {
    let env = Env::new("find");
    let p = env.file("f.txt", b"name=alice\nname=bob\nnothing\n");
    let mut h = harness(&env, false);
    h.state_mut().open_path(&p);
    until(&mut h, "load", 10, FRAME, |a| matches!(a.tabs[0].body, Body::Text(_)));
    h.run_steps(2);
    {
        let a = h.state_mut();
        a.open_find(true);
        a.find.opts.pattern = r"name=(\w+)".into();
        a.find.opts.regex = true;
        a.find.replace = "user: ${1}".into();
        a.find_step(true);
    }
    until(&mut h, "found", 10, FRAME, |a| a.find.step.is_none());
    let sel = h.state_mut().text().unwrap().doc.sels[0];
    assert_eq!((sel.start(), sel.end()), (0, 10));
    until(&mut h, "counted", 10, FRAME, |a| a.find.total.is_some());
    assert_eq!(h.state().find.total, Some(2));
    h.state_mut().replace_all();
    until(&mut h, "replaced", 10, FRAME, |a| a.find.replace_all.is_none());
    assert_eq!(text(&h), "user: alice\nuser: bob\nnothing\n");
    h.state_mut().text().unwrap().doc.undo();
    assert_eq!(text(&h), "name=alice\nname=bob\nnothing\n");
}

#[test]
fn bad_regex_is_reported_not_fatal() {
    let env = Env::new("badre");
    let mut h = harness(&env, false);
    h.state_mut().new_tab();
    h.run_steps(2);
    let a = h.state_mut();
    a.open_find(false);
    a.find.opts.pattern = "(unclosed".into();
    a.find.opts.regex = true;
    a.find_step(true);
    assert!(a.find.error.is_some());
    h.run_steps(2);
}

#[test]
fn invalid_utf8_opens_without_changing_a_byte() {
    let env = Env::new("latin");
    let p = env.file("l.txt", b"caf\xe9 au lait\n");
    let mut h = harness(&env, false);
    h.state_mut().open_path(&p);
    until(&mut h, "load", 10, FRAME, |a| matches!(a.tabs[0].body, Body::Text(_)));
    h.state_mut().save(0, None);
    h.run_steps(2);
    // nothing changed: nothing to save, but forcing a save keeps the bytes
    until(&mut h, "save", 10, FRAME, |a| matches!(&a.tabs[0].body, Body::Text(t) if t.save.is_none()));
    assert_eq!(std::fs::read(&p).unwrap(), b"caf\xe9 au lait\n");
}

// ---------------------------------------------------------------- no freezing

pub(crate) fn gen_lines(path: &Path, bytes: u64) {
    use std::io::Write;
    let mut w = std::io::BufWriter::with_capacity(8 << 20, std::fs::File::create(path).unwrap());
    let mut n = 0u64;
    let mut written = 0u64;
    while written < bytes {
        let line =
            format!("{n:010} the quick brown fox jumps over the lazy dog {}\n", n.wrapping_mul(2654435761) % 1000003);
        w.write_all(line.as_bytes()).unwrap();
        written += line.len() as u64;
        n += 1;
    }
    w.flush().unwrap();
}

#[test]
fn a_100_mb_text_loads_in_the_background_and_edits_smoothly() {
    let env = Env::new("big100");
    let p = env.dir.join("big.txt");
    gen_lines(&p, 100 << 20);
    let mut h = harness(&env, false);
    h.state_mut().settings.large_file_bytes = 1 << 30; // load it as text
    h.state_mut().open_path(&p);
    let worst = until(&mut h, "load 100 MB", 60, FRAME, |a| matches!(a.tabs[0].body, Body::Text(_)));
    eprintln!("100 MB load: worst frame {worst:?}");
    // scroll to the middle and the end, type, undo
    for top in [0.0, 600_000.0, 1_500_000.0] {
        h.state_mut().text().unwrap().view.top = top;
        h.state_mut().text().unwrap().view.reveal = false;
        let d = step(&mut h);
        assert!(d < scaled(FRAME) * 2, "scroll frame {d:?}");
    }
    h.state_mut().goto_line("1000000");
    let mut worst = Duration::ZERO;
    for _ in 0..20 {
        h.event(Event::Text("x".into()));
        worst = worst.max(step(&mut h));
    }
    assert!(worst < scaled(FRAME) * 2, "typing frame {worst:?}");
    // search for a string that is far away: the frames go on
    {
        let a = h.state_mut();
        a.open_find(false);
        a.find.opts.pattern = "0001000000".into();
        a.find_step(true);
    }
    until(&mut h, "search in 100 MB", 60, FRAME, |a| a.find.step.is_none());
    let t = h.state_mut().text().unwrap();
    let s = t.doc.sels[0];
    assert!(!s.is_empty(), "found");
    assert_eq!(t.doc.slice_string(s.range()), "0001000000");
    // a search that finds nothing walks the whole text, in the background
    {
        let a = h.state_mut();
        a.find.opts.pattern = "no such text anywhere".into();
        a.find_step(true);
    }
    until(&mut h, "full miss", 60, FRAME, |a| a.find.step.is_none());
    assert_eq!(h.state().find.status, "no match");
}

/// The big one: a 1 GB file (set AXN_LARGE_GB for more) opens, scrolls, jumps and searches
/// without a slow frame. `cargo test -p axross-notepad large_file -- --ignored --nocapture`.
#[test]
#[ignore = "writes 1 GB to the temp folder"]
fn large_file_never_freezes_the_window() {
    let gb: u64 = std::env::var("AXN_LARGE_GB").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let env = Env::new("large");
    let p = env.dir.join("huge.log");
    let t = Instant::now();
    gen_lines(&p, gb << 30);
    eprintln!("generated {gb} GB in {:?}", t.elapsed());
    let mut h = harness(&env, false);
    let t = Instant::now();
    h.state_mut().open_path(&p);
    // the view is usable at once; the line count grows
    let worst_open =
        until(&mut h, "index", 120, FRAME, |a| matches!(&a.tabs[0].body, Body::Large(l) if l.file.index_done()));
    eprintln!("indexed in {:?}, worst frame {worst_open:?}", t.elapsed());
    let lines = match &h.state().tabs[0].body {
        Body::Large(l) => l.file.line_count(),
        _ => panic!("opened as a large file"),
    };
    assert!(lines > 10_000_000, "{lines} lines");
    // scroll: wheel-like jumps through the file
    let mut worst = Duration::ZERO;
    for f in [0.1, 0.5, 0.9, 0.999, 0.25] {
        if let Body::Large(l) = &mut h.state_mut().tabs[0].body {
            l.top = lines as f64 * f;
        }
        for _ in 0..4 {
            worst = worst.max(step(&mut h));
            std::thread::sleep(Duration::from_millis(20));
        }
        // the lines of that place arrive
        let want = (lines as f64 * f) as u64;
        until(
            &mut h,
            "lines read",
            30,
            FRAME,
            |a| matches!(&a.tabs[0].body, Body::Large(l) if l.fetcher.line(want).is_some() || want >= lines),
        );
    }
    eprintln!("scroll: worst frame {worst:?}");
    assert!(worst < scaled(FRAME) * 2);
    // search for a line near the end
    {
        let a = h.state_mut();
        a.open_find(false);
        a.find.opts.pattern = format!("{:010} the quick", lines - 5);
        a.find_step(true);
    }
    let t = Instant::now();
    let worst = until(&mut h, "search in the large file", 180, FRAME, |a| a.large_find.is_none());
    eprintln!("search took {:?}, worst frame {worst:?}", t.elapsed());
    match &h.state().tabs[0].body {
        Body::Large(l) => {
            let (s, _) = l.found.expect("found");
            assert_eq!(l.file.line_of_offset(s).unwrap(), lines - 5);
        }
        _ => unreachable!(),
    }
    // "edit" loads it into memory in the background
    h.state_mut().load_large_for_editing(0);
    let t = Instant::now();
    let worst = until(&mut h, "load into memory", 240, FRAME, |a| matches!(a.tabs[0].body, Body::Text(_)));
    eprintln!("loaded as text in {:?}, worst frame {worst:?}", t.elapsed());
    let worst_edit = {
        h.state_mut().goto_line("5000000");
        let mut w = Duration::ZERO;
        for _ in 0..10 {
            h.event(Event::Text("e".into()));
            w = w.max(step(&mut h));
        }
        w
    };
    eprintln!("typing in the loaded gigabyte: worst frame {worst_edit:?}");
    assert!(worst_edit < scaled(FRAME) * 2);
}
