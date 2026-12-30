//! The four languages: the catalogs are complete, every character has a glyph, no key is unused, no text of
//! the window is written in the code, and the window fits at its default size in every language.

use std::path::Path;

use egui_kittest::kittest::{NodeT, Queryable};

use crate::CATALOGS;
use crate::gui_tests::{Env, OtherLang, harness_sized};
use crate::i18n::Lang;
use crate::i18n::testing::{check, missing_glyphs, parse_allow, unused_keys};

const ALLOW: &str = include_str!("../i18n/allow.txt");

fn pairs() -> Vec<(Lang, &'static str)> {
    CATALOGS.to_vec()
}

#[test]
fn the_catalogs_are_complete_in_all_four_languages() {
    let allow = parse_allow(ALLOW);
    let rep = check(&pairs(), &allow);
    assert!(rep.errors.is_empty(), "{:#?}", rep.errors);
    assert!(rep.warnings.is_empty(), "{:#?}", rep.warnings);
    // (all four are there: a missing file would be a compile error, an empty one is caught here)
    for l in Lang::ALL {
        assert!(CATALOGS.iter().any(|(c, t)| *c == l && t.lines().count() > 400), "{}", l.code());
    }
}

/// The start of a call of the translation macro (written in two pieces: the catalog check scans this file too).
const CALL: &str = concat!("t", "!(");

/// The keys of the calls of the macro in the code (the call may break after its bracket, as rustfmt does).
fn keys_in_code(dir: &Path) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "rs") || p.file_name().is_some_and(|n| n == "i18n.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&p).unwrap();
        let mut rest = text.as_str();
        while let Some(i) = rest.find(CALL) {
            let before = rest[..i].chars().next_back();
            rest = &rest[i + CALL.len()..];
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let after = rest.trim_start();
            if let Some(q) = after.strip_prefix('"') {
                if let Some(end) = q.find('"') {
                    out.insert(q[..end].to_string());
                }
            }
        }
    }
    out
}

#[test]
fn every_key_is_used_and_every_used_key_exists() {
    let allow = parse_allow(ALLOW);
    let used = keys_in_code(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
    let unused = unused_keys(&pairs(), &used, &allow);
    assert!(unused.is_empty(), "keys no code uses: {unused:?}");
}

/// The window's own fonts (no system fonts: a gap would be hidden on the machine that has them) draw every
/// character of every catalog.
#[test]
fn the_bundled_fonts_have_every_glyph_of_the_catalogs() {
    let ctx = egui::Context::default();
    ctx.set_fonts(egui::FontDefinitions::default());
    let mut out = ctx.run_ui(Default::default(), |_| {});
    out.textures_delta.clear();
    let has = |c: char| ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(14.0), c));
    let missing = missing_glyphs(&pairs(), &has);
    assert!(missing.is_empty(), "no glyph for: {missing:?}");
    // the monospace family shows file names and key names: the characters of the key lists
    let mono = |c: char| ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::monospace(14.0), c));
    for c in "Ctrl+Shift+Alt/ąęł".chars() {
        assert!(mono(c), "monospace: {c:?}");
    }
}

// ----------------------------------------------------------------------------------------------- the scan

/// Calls that put a text on the screen: a string literal as one of their arguments is a text of the window
/// that no catalog translates.
const UI_CALLS: &[&str] = &[
    ".label(",
    ".button(",
    ".small_button(",
    ".menu_button(",
    "Button::new(",
    ".on_hover_text(",
    ".on_disabled_hover_text(",
    ".hint_text(",
    ".checkbox(",
    "Window::new(",
    "RichText::new(",
    ".selectable_label(",
    ".radio_value(",
    ".colored_label(",
    ".heading(",
    ".say(",
    ".suffix(",
    ".text(",
    "toggle(",
    "pill(",
    "ComboBox::from_label(",
    "Label::new(",
    "Hyperlink::new(",
    "selected_text(",
    ".prefix(",
];

/// Literals that are not words of a language: names, key names, a sample pattern.
const NOT_TEXT: &[&str] = &["axross-notepad", "axross notepad", "Apache-2.0", "*.rs, *.toml", "Aa", " MB"];

/// A literal of key names only (`Alt+Up`, `Ctrl+Shift+F`): the names are those on the keys.
fn only_key_names(lit: &str) -> bool {
    const KEYS: &[&str] = &[
        "Ctrl", "Shift", "Alt", "Up", "Down", "Left", "Right", "Esc", "Tab", "Enter", "Home", "End", "Del", "F1", "F2",
        "F3",
    ];
    lit.split(['+', '/', ' ']).filter(|w| !w.is_empty()).all(|w| KEYS.contains(&w))
}

/// The code of the window (not the tests, not the shared kit files, not the log texts).
const SCANNED: &[&str] = &[
    "app.rs",
    "app_ext.rs",
    "chrome.rs",
    "diff_view.rs",
    "editor.rs",
    "find.rs",
    "main.rs",
    "picker.rs",
    "results.rs",
    "tab.rs",
    "minimap_view.rs",
    "theme.rs",
    "detach.rs",
];

/// The string literals among the arguments of one call (the text after its opening bracket).
fn literal_args(after_open: &str) -> Vec<String> {
    let b = after_open.as_bytes();
    let (mut depth, mut i, mut start) = (1usize, 0usize, 0usize);
    let mut args = vec![];
    while i < b.len() {
        match b[i] {
            b'"' => {
                // a literal: to its end
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    args.push(after_open[start..i].trim().to_string());
                    break;
                }
            }
            b',' if depth == 1 => {
                args.push(after_open[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    args.into_iter()
        .filter(|a| a.len() >= 2 && a.starts_with('"') && a.ends_with('"') && !a[1..a.len() - 1].contains('"'))
        .map(|a| a[1..a.len() - 1].to_string())
        .collect()
}

/// A literal that reads as words: two letters in a row.
fn has_words(lit: &str) -> bool {
    let mut prev = false;
    for c in lit.chars() {
        let l = c.is_alphabetic();
        if l && prev {
            return true;
        }
        prev = l;
    }
    false
}

/// The code of a source file before its test module (a `#[cfg(test)]` at the start of a line).
fn production_code(src: &str) -> &str {
    match src.find("\n#[cfg(test)]") {
        Some(i) => &src[..i],
        None => src,
    }
}

fn hard_coded(src: &str) -> Vec<String> {
    let code = production_code(src);
    let mut found = vec![];
    for call in UI_CALLS {
        let mut from = 0;
        while let Some(i) = code[from..].find(call) {
            let at = from + i + call.len();
            from = at;
            // (a comment line is not code)
            let line_start = code[..at].rfind('\n').map_or(0, |n| n + 1);
            if code[line_start..at].trim_start().starts_with("//") {
                continue;
            }
            for lit in literal_args(&code[at..]) {
                if has_words(&lit) && !NOT_TEXT.contains(&lit.as_str()) && !only_key_names(&lit) {
                    found.push(format!("{call}\"{lit}\""));
                }
            }
        }
    }
    found
}

#[test]
fn no_text_of_the_window_is_written_in_the_code() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut all = vec![];
    for f in SCANNED {
        let src = std::fs::read_to_string(dir.join(f)).unwrap();
        for h in hard_coded(&src) {
            all.push(format!("{f}: {h}"));
        }
    }
    assert!(all.is_empty(), "texts of the window that no catalog has (use t!): {all:#?}");
}

#[test]
fn the_scan_finds_a_literal_and_leaves_keys_alone() {
    assert_eq!(hard_coded(r#"fn f(ui: &mut Ui) { ui.label("Hello there"); }"#), vec![r#".label("Hello there""#]);
    assert_eq!(
        hard_coded(r#"fn f(ui: &mut Ui) { ui.checkbox(&mut x, "Show it"); ui.button(t!("menu.file.open")); }"#),
        vec![r#".checkbox("Show it""#]
    );
    let keys =
        format!(r#"fn f(ui: &mut Ui) {{ ui.label({CALL}"a.b")); ui.label(""); ui.label("x"); ui.label("Aa"); }}"#);
    assert!(hard_coded(&keys).is_empty());
    assert!(hard_coded("fn f() {}\n#[cfg(test)]\nmod t { fn g(ui: &mut Ui) { ui.label(\"in a test\"); } }").is_empty());
}

// ----------------------------------------------------------------------------------------------- the layout

/// The default size of the window (main.rs).
const WINDOW: egui::Vec2 = egui::vec2(1180.0, 760.0);

/// Every widget that reaches past the right edge of the window (the accessibility tree has every widget, clipped
/// or not). The bottom edge is not checked: lists and the text scroll.
fn overflow(h: &egui_kittest::Harness<'_, crate::app::App>, size: egui::Vec2) -> Vec<String> {
    let mut out = vec![];
    for n in h.root().children_recursive() {
        let Some(r) = n.accesskit_node().bounding_box() else { continue };
        if r.x1 > size.x as f64 + 0.5 {
            out.push(format!(
                "{:?} {:?} reaches ({:.0}, {:.0})",
                n.accesskit_node().role(),
                n.accesskit_node().label(),
                r.x1,
                r.y1
            ));
        }
    }
    out
}

fn settle(h: &mut egui_kittest::Harness<'_, crate::app::App>) {
    for _ in 0..4 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
}

#[test]
fn the_window_fits_at_its_default_size_in_every_language() {
    use crate::app::Modal;
    use crate::tab::Notice;
    let mut bad = vec![];
    for lang in Lang::ALL {
        let _lang = OtherLang::new(lang);
        let env = Env::new(&format!("i18n-{}", lang.code()));
        let mut h = harness_sized(&env, false, WINDOW);
        let code = lang.code();
        h.state_mut().new_tab();
        settle(&mut h);
        // text, a selection with several cursors, the find bar with the replace row
        {
            let app = h.state_mut();
            if let Some(t) = app.text() {
                t.doc.insert_text("alpha beta\ngamma delta\nalpha beta\n");
                let (a, b) = (t.doc.pos(0, 0), t.doc.pos(2, 0));
                t.doc.sels = vec![
                    axross_notepad_core::doc::Sel { anchor: a, head: a + 5 },
                    axross_notepad_core::doc::Sel { anchor: b, head: b + 5 },
                ];
                t.notices = vec![
                    Notice::DiskChangedDirty,
                    Notice::MixedEol,
                    Notice::SaveChanged,
                    Notice::SaveReadOnly,
                    Notice::SaveFailed("x".into()),
                ];
            }
            app.open_find(false);
            app.find.opts.pattern = "alpha".into();
            app.find.replace_mode = true;
            app.find.status = "a status".into();
        }
        settle(&mut h);
        for o in overflow(&h, WINDOW) {
            bad.push(format!("{code}, main window: {o}"));
        }
        // the panel for find in files, all rows
        {
            let app = h.state_mut();
            app.results.open = true;
            app.results.fif.opts.pattern = "alpha".into();
            app.results.fif.folder = "/tmp".into();
            app.results.fif.replace = "x".into();
        }
        settle(&mut h);
        for o in overflow(&h, WINDOW) {
            bad.push(format!("{code}, find in files: {o}"));
        }
        h.state_mut().results.open = false;
        let modals: Vec<(&str, Modal)> = vec![
            ("settings", Modal::Prefs),
            ("about", Modal::About),
            ("shortcuts", Modal::Shortcuts),
            ("go to line", Modal::Goto(String::new())),
            ("macro run", Modal::MacroRepeat { times: "10".into(), to_end: false }),
            ("macro name", Modal::MacroName(String::new())),
        ];
        for (name, m) in modals {
            h.state_mut().modal = Some(m);
            settle(&mut h);
            for o in overflow(&h, WINDOW) {
                bad.push(format!("{code}, {name}: {o}"));
            }
            h.state_mut().modal = None;
            settle(&mut h);
        }
        let id = h.state().tabs[h.state().active].id;
        h.state_mut().modal = Some(Modal::ConfirmClose(id));
        settle(&mut h);
        for o in overflow(&h, WINDOW) {
            bad.push(format!("{code}, unsaved changes: {o}"));
        }
        h.state_mut().modal = None;
        // every menu opens and its entries fit in the window
        for menu in [
            t!("menu.file"),
            t!("menu.edit"),
            t!("menu.search"),
            t!("menu.view"),
            t!("menu.macro"),
            t!("menu.compare"),
            t!("menu.help"),
        ] {
            h.get_by_label(&menu).click();
            settle(&mut h);
            for o in overflow(&h, WINDOW) {
                bad.push(format!("{code}, menu {menu}: {o}"));
            }
            h.key_press(egui::Key::Escape);
            settle(&mut h);
        }
    }
    assert!(bad.is_empty(), "drawn beyond the window: {bad:#?}");
}

#[test]
fn polish_counts_use_the_four_forms() {
    let _lang = OtherLang::new(Lang::Pl);
    let n = |c: usize| t!("count.lines", count = c);
    assert_eq!(n(1), "1 wiersz");
    assert_eq!(n(2), "2 wiersze");
    assert_eq!(n(5), "5 wierszy");
    assert_eq!(n(12), "12 wierszy");
    assert_eq!(n(22), "22 wiersze");
    assert_eq!(n(0), "0 wierszy");
    assert_eq!(t!("count.lines", count = 1.5f64), "1.5 wiersza");
    assert_eq!(t!("find.matches", count = 24usize), "24 trafienia");
}

#[test]
fn the_language_switches_live_and_back() {
    let _lang = OtherLang::new(Lang::De);
    assert_eq!(t!("menu.file"), "Datei");
    crate::i18n::set_lang(Lang::Pl);
    assert_eq!(t!("menu.file"), "Plik");
    crate::apply_language("es");
    assert_eq!(t!("menu.file"), "Archivo");
    crate::apply_language("en");
    assert_eq!(t!("menu.file"), "File");
}

/// A language chosen in the menu does not go over the one of this run's `--lang` (it is saved for the
/// next start).
#[test]
fn the_menu_choice_leaves_the_command_line_language() {
    let _lang = OtherLang::new(Lang::En);
    crate::i18n::start(CATALOGS, Some(Lang::De), Some("pl"));
    crate::apply_language("es");
    let menu = t!("menu.file");
    crate::apply_language("auto");
    let system = t!("menu.file");
    // (forgotten again before anything can fail: other tests choose languages too)
    crate::i18n::start(CATALOGS, None, None);
    assert_eq!((menu.as_str(), system.as_str()), ("Datei", "Datei"));
}

/// With `--lang` deciding the run, Preferences says why a language picked there changes nothing yet.
#[test]
fn preferences_say_when_the_command_line_decides_the_language() {
    use crate::app::Modal;
    let _lang = OtherLang::new(Lang::En);
    let env = Env::new("i18n-forced");
    crate::i18n::start(CATALOGS, Some(Lang::En), None);
    let mut h = harness_sized(&env, false, WINDOW);
    h.state_mut().modal = Some(Modal::Prefs);
    settle(&mut h);
    let said = h.query_all_by_label_contains("--lang decides").count();
    // (forgotten again before anything can fail: other tests choose languages too)
    crate::i18n::start(CATALOGS, None, None);
    assert_eq!(said, 1);
}
