//! axross-notepad: a pretty, fast text editor.
//!
//! ```text
//! axross-notepad [FILE...]        open the files (and the last session)
//! axross-notepad +LINE[:COL] FILE open FILE with the caret there (from 1)
//! axross-notepad --new-session    do not restore the last session
//! axross-notepad --foreground     stay in the terminal (src/detach.rs)
//! axross-notepad --debug          log to the terminal, stay in it
//! axross-notepad --lang xx        the language of the texts: de, en, pl, es (also AXROSS_LANG)
//! axross-notepad --check-update   ask GitHub whether a newer release is out
//! axross-notepad --update         fetch, check and put the newer release in place
//! ```
// (a Windows build is a GUI program: no console window; a start with options from a terminal attaches to it)
#![cfg_attr(windows, windows_subsystem = "windows")]
#![deny(unsafe_code)]
// (the let-chain form of nested `if let` reads worse in the polling code)
#![allow(clippy::collapsible_if, clippy::collapsible_match, clippy::too_many_arguments, clippy::type_complexity)]

#[macro_use]
#[allow(clippy::manual_range_contains, unsafe_code)] // (kit file, kept as it is; its Windows locale calls are unsafe)
#[rustfmt::skip]
mod i18n;
mod app;
mod bg;
mod chrome;
#[allow(dead_code)]
#[rustfmt::skip]
mod desktop_entry;
#[allow(unsafe_code)]
mod detach;
#[allow(dead_code, unsafe_code)]
#[rustfmt::skip]
mod diag;
mod diff_view;
mod editor;
mod fallback_fonts;
mod find;
#[cfg(test)]
mod gui_tests;
#[cfg(test)]
mod gui_tests_basics;
#[cfg(test)]
mod gui_tests_keep;
#[cfg(test)]
mod gui_tests_pro;
#[cfg(test)]
mod gui_tests_safety;
#[cfg(test)]
mod i18n_tests;
#[allow(unsafe_code)]
mod macos_menu;
mod minimap_view;
mod picker;
mod quit;
mod restart;
mod results;
#[cfg(test)]
mod shot;
#[allow(unsafe_code)]
mod signals;
mod tab;
mod theme;
mod update_cli;
#[cfg(test)]
mod update_tests;
mod updater;

use std::path::PathBuf;
use std::sync::Arc;

/// The texts of the four languages (`i18n/*.tsv`), compiled in.
pub(crate) const CATALOGS: i18n::Catalogs = i18n_catalogs!("../i18n");

use axross_notepad_core::instance;
use axross_notepad_core::session::Store;

pub static ENTRY: desktop_entry::Entry = desktop_entry::Entry {
    id: "io.github.c0decave.axross-notepad",
    desktop: include_str!("../packaging/io.github.c0decave.axross-notepad.desktop"),
    pngs: &[
        (16, include_bytes!("../packaging/icons/hicolor/16x16/apps/io.github.c0decave.axross-notepad.png")),
        (24, include_bytes!("../packaging/icons/hicolor/24x24/apps/io.github.c0decave.axross-notepad.png")),
        (32, include_bytes!("../packaging/icons/hicolor/32x32/apps/io.github.c0decave.axross-notepad.png")),
        (48, include_bytes!("../packaging/icons/hicolor/48x48/apps/io.github.c0decave.axross-notepad.png")),
        (64, include_bytes!("../packaging/icons/hicolor/64x64/apps/io.github.c0decave.axross-notepad.png")),
        (128, include_bytes!("../packaging/icons/hicolor/128x128/apps/io.github.c0decave.axross-notepad.png")),
        (256, include_bytes!("../packaging/icons/hicolor/256x256/apps/io.github.c0decave.axross-notepad.png")),
        (512, include_bytes!("../packaging/icons/hicolor/512x512/apps/io.github.c0decave.axross-notepad.png")),
    ],
    svg: include_bytes!("../packaging/icons/hicolor/scalable/apps/io.github.c0decave.axross-notepad.svg"),
    legacy_ids: &[],
};

/// The `--help` text, in the language in use.
fn help() -> String {
    // (the option column is the same in every language: only the descriptions are translated)
    let rows: [(&str, String); 9] = [
        (&t!("cli.help.file_arg"), t!("cli.help.files")),
        (&t!("cli.help.position_arg"), t!("cli.help.position")),
        ("--new-session", t!("cli.help.new_session")),
        ("-F, --foreground", t!("cli.help.foreground")),
        ("--debug", t!("cli.help.debug")),
        ("--lang de|en|pl|es", t!("cli.help.lang")),
        ("--check-update", t!("cli.help.check_update")),
        ("--update", t!("cli.help.update")),
        ("--install-desktop-entry / --remove-desktop-entry", t!("cli.help.desktop")),
    ];
    let mut out = format!("{}\n\n", t!("cli.help.usage"));
    for (opt, text) in rows {
        // (a long option name takes a line of its own)
        if opt.chars().count() > 19 {
            out.push_str(&format!("  {opt}\n{:22}{text}\n", ""));
        } else {
            out.push_str(&format!("  {opt:<20}{text}\n"));
        }
    }
    out.push_str(&format!("  {}\n\n", t!("cli.help.misc")));
    out.push_str(&t!("cli.help.detach"));
    out.push_str("\n\n");
    out.push_str(&t!("cli.help.single"));
    out
}

/// The language the user asked for: `--lang`, then `AXROSS_LANG`, then the setting, then the
/// system's (`i18n::start`). An invalid `--lang` prints the message and ends.
fn start_language(args: &[String]) -> i18n::Lang {
    // (what follows `--` are file names)
    let args = args.split(|a| a == "--").next().unwrap_or(args);
    let cli = match i18n::lang_from_args(args) {
        Ok(l) => l,
        Err(_) => {
            // (the language of the message is the one the system has)
            i18n::init(CATALOGS, None);
            let value = args
                .iter()
                .enumerate()
                .find_map(|(i, a)| match a.strip_prefix("--lang=") {
                    Some(v) => Some(v.to_string()),
                    None => (a == "--lang").then(|| args.get(i + 1).cloned().unwrap_or_default()),
                })
                .unwrap_or_default();
            eprintln!("{}", t!("cli.msg.lang_invalid", value = value));
            std::process::exit(2);
        }
    };
    let setting = axross_notepad_core::session::saved_language();
    i18n::start(CATALOGS, cli, setting.as_deref())
}

/// A language chosen in the settings (`auto`: the system's, else German) takes effect at once - every
/// text is looked up per frame - unless `--lang` or `AXROSS_LANG` decide this run.
pub(crate) fn apply_language(setting: &str) {
    i18n::choose(Some(setting));
}

/// `--install-desktop-entry` and `--remove-desktop-entry`: the same work as the shared kit's own
/// command line, with the sentences in the language in use.
fn desktop_entry_cli(flag: &str) -> i32 {
    let env = desktop_entry::Env::from_process();
    let install = flag == desktop_entry::INSTALL_FLAG;
    let r = if install { ENTRY.install(&env) } else { ENTRY.remove(&env) };
    match r {
        Ok(r) => {
            for f in &r.files {
                println!("{}", f.display());
            }
            for n in &r.notes {
                println!("{}", t!("cli.msg.desktop_note", note = n.as_str()));
            }
            let count = r.files.len();
            println!(
                "{}",
                if install {
                    t!("cli.msg.desktop_wrote", count = count)
                } else {
                    t!("cli.msg.desktop_removed", count = count)
                }
            );
            if !r.kept.is_empty() {
                println!("{}", t!("cli.msg.desktop_kept", count = r.kept.len()));
                for k in &r.kept {
                    println!("  {}", k.display());
                }
            }
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// `+LINE` or `+LINE:COLUMN` (from 1), as editors take it. `None`: not one, but a file name;
/// `Some(None)`: meant as one and not usable.
fn position(arg: &str) -> Option<Option<(usize, usize)>> {
    let rest = arg.strip_prefix('+')?;
    if !rest.starts_with(|c: char| c.is_ascii_digit()) || !rest.bytes().all(|b| b.is_ascii_digit() || b == b':') {
        return None;
    }
    let (line, col) = rest.split_once(':').unwrap_or((rest, "1"));
    let number = |s: &str| s.parse::<usize>().ok().filter(|&n| n > 0);
    Some(number(line).zip(number(col)))
}

/// The end for a position that cannot be used.
fn bad_position(arg: &str) -> ! {
    eprintln!("{}\n\n{}", t!("cli.msg.bad_position", arg = arg), help());
    std::process::exit(2);
}

fn window_icon() -> Option<Arc<egui::IconData>> {
    let mut r = png::Decoder::new(std::io::Cursor::new(ENTRY.window_icon_png())).read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    Some(Arc::new(egui::IconData { rgba: buf[..info.buffer_size()].to_vec(), width: info.width, height: info.height }))
}

fn main() -> eframe::Result<()> {
    // the syntax highlighting helper process (core/src/hlproc.rs): this same program, no window
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--highlight-helper")) {
        axross_notepad_core::hlproc::helper_main();
    }
    if std::env::args_os().skip(1).any(|a| a.to_string_lossy().starts_with('-')) {
        axross_notepad_core::attach_parent_console();
    }
    // (what the updater runs on a new program before it replaces this one, and the release pipeline on
    // every package: it starts here and its highlighting - this program as its own helper - works)
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--self-test")) {
        std::process::exit(self_test());
    }
    diag::early();
    let marker = detach::take_marker();
    // (a file name need not be UTF-8, and `args()` panics on one: options are matched on a lossy copy,
    // files are taken from the argument itself)
    let given: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let args: Vec<String> = given.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    start_language(&args);
    let mut files: Vec<PathBuf> = vec![];
    let mut restore = true;
    let mut debug = false;
    let mut after_update = false;
    let mut rolled_back = false;
    let mut update_check = None;
    let mut only_files = false;
    let mut skip_value = false;
    // (the position waiting for its file, and those that have one: (index into `files`, line, column))
    let mut next: Option<(&String, (usize, usize))> = None;
    let mut at: Vec<(usize, usize, usize)> = vec![];
    for (a, raw) in args.iter().zip(&given) {
        if only_files {
            if let Some((_, (line, col))) = next.take() {
                at.push((files.len(), line, col));
            }
            files.push(raw.into());
            continue;
        }
        if std::mem::take(&mut skip_value) {
            // (the value of `--lang`, checked by `start_language`)
            continue;
        }
        match a.as_str() {
            "--lang" => skip_value = true,
            o if o.starts_with("--lang=") => {}
            "--" => only_files = true,
            "--foreground" | "-F" => {}
            "--debug" => debug = true,
            "--new-session" => restore = false,
            "--after-update" => after_update = true,
            restart::ROLLED_BACK => rolled_back = true,
            "--check-update" => update_check = Some(true),
            "--update" => update_check = Some(false),
            "--version" => {
                println!("axross-notepad {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--help" | "-h" => {
                println!("{}", help());
                return Ok(());
            }
            o if o == desktop_entry::INSTALL_FLAG || o == desktop_entry::REMOVE_FLAG => {
                std::process::exit(desktop_entry_cli(o));
            }
            o if o.starts_with("--") => {
                eprintln!("{}\n\n{}", t!("cli.msg.unknown_option", option = o), help());
                std::process::exit(2);
            }
            f => match position(f) {
                Some(Some(p)) => next = Some((a, p)),
                Some(None) => bad_position(a),
                None => {
                    if let Some((_, (line, col))) = next.take() {
                        at.push((files.len(), line, col));
                    }
                    files.push(raw.into());
                }
            },
        }
    }
    if let Some((arg, _)) = next {
        bad_position(arg);
    }
    if let Some(check) = update_check {
        std::process::exit(update_cli::run(check));
    }
    if detach::decide(&args, &detach::facts(&marker)) {
        match detach::spawn(&given) {
            detach::Start::Exit(code) => std::process::exit(code),
            detach::Start::Run => {}
        }
    }
    #[cfg(debug_assertions)]
    fake_window(&marker, &files);
    // (macOS: the window's event loop looked at - no menu item takes Cmd+Q; tests/macos_menu.rs)
    #[cfg(target_os = "macos")]
    if std::env::var_os(macos_menu::CHECK_ENV).is_some() {
        match macos_menu::items_with_cmd_q() {
            Ok(n) => {
                println!("menu items with cmd-Q: {n}");
                std::process::exit(if n == 0 { 0 } else { 1 });
            }
            Err(e) => {
                println!("the menu could not be looked at: {e}");
                std::process::exit(2);
            }
        }
    }
    let mut cfg = diag::Config::new("axross-notepad", env!("CARGO_PKG_VERSION"));
    cfg.debug = debug;
    cfg.targets = vec!["axross_notepad", "axross_notepad_core"];
    // (a panic's text could carry text of the file being edited)
    cfg.panic_text = false;
    diag::init(cfg);
    drop_after_update(after_update, &mut files, &mut at);
    let files: Vec<PathBuf> = files
        .into_iter()
        .map(|f| if f.is_absolute() { f } else { std::env::current_dir().map(|d| d.join(&f)).unwrap_or(f) })
        .collect();
    // one editor per user: a later start hands its files to the running one and ends
    let mut store = Store::user();
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let mut instance = None;
    let mut separate = false;
    match instance::acquire_at(&store.dir, runtime.as_deref(), &files, &at, instance::Transport::native()) {
        instance::Role::Primary(p) => instance = Some(p),
        instance::Role::Forwarded => {
            if debug || !restore {
                eprintln!("{}", t!("cli.msg.forwarded_ignored"));
            }
            detach::signal_ready(&marker);
            return Ok(());
        }
        instance::Role::Separate => {
            log::warn!("another editor holds the session: this one runs with a session of its own");
            store = store.separate();
            restore = false;
            separate = true;
        }
    }
    // (the first start of a program the updater put in place, watched - only by the window that holds
    // the session: a start that hands its files over says nothing about the new one. Where the start
    // before never drew its window, the old program is put back and runs instead)
    if watches_first_start(instance.is_some(), &|k| std::env::var_os(k)) {
        use axross_notepad_update::{FirstStart, Install, Version, first_start};
        let install = Install::current();
        if install.can_update()
            && let FirstStart::RolledBack(old) = first_start(&install.target, Version::current())
        {
            eprintln!("{}", t!("update.start_rolled_back", version = Version::current().to_string()));
            drop(instance.take());
            // (the terminal that started this is told the start went well: the old program
            // replaces this process and cannot say it)
            detach::signal_ready(&marker);
            restart::run_previous_instead(&old, &given);
        }
    }
    let restart_slot = quit::RestartSlot::default();
    let slot = restart_slot.clone();
    // (the options the program after a restart gets too)
    let mut keep_options: Vec<std::ffi::OsString> = vec![];
    if let Ok(Some(l)) = i18n::lang_from_args(args.split(|a| a == "--").next().unwrap_or(&args)) {
        keep_options.push(format!("--lang={}", l.code()).into());
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("axross-notepad")
        .with_app_id(ENTRY.id)
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([520.0, 320.0]);
    if let Some(i) = window_icon() {
        viewport = viewport.with_icon(i);
    }
    let options = macos_menu::window_options(viewport);
    let result = eframe::run_native(
        "axross-notepad",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            diag::set_waker(move || ctx.request_repaint());
            signals::close_on_signals(&cc.egui_ctx);
            // (the window draws what the built-in font cannot with a font of the system; the screenshots and
            // tests that compare pictures do not, so that they are the same on every machine)
            fallback_fonts::install(&cc.egui_ctx);
            let mut a = app::App::new(&cc.egui_ctx, store, restore);
            a.restart_slot = slot;
            a.separate = separate;
            if rolled_back {
                let version = env!("CARGO_PKG_VERSION");
                a.say(t!("update.restart_rolled_back", version = version));
            }
            if let Some(p) = instance {
                // (the editor of this user: offer what separate windows of earlier runs left)
                a.recover_stranded();
                let ctx = cc.egui_ctx.clone();
                p.set_waker(move || ctx.request_repaint());
                a.instance = Some(p);
            }
            for (i, f) in files.iter().enumerate() {
                a.open_position(f, at.iter().find(|p| p.0 == i).map(|p| (p.1, p.2)));
            }
            if a.tabs.is_empty() {
                a.new_tab();
            }
            detach::signal_ready(&marker);
            Ok(Box::new(Shell(a)))
        }),
    );
    // (the window is gone and the session written: now the new program may take over)
    let pending = restart_slot.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(installed) = pending {
        restart::after_close(&installed, &keep_options, restart::WATCH);
    }
    result
}

/// After *Restart now* the session holds what was open: the files of this run's command line are
/// not opened again.
fn drop_after_update<F, P>(after_update: bool, files: &mut Vec<F>, at: &mut Vec<P>) {
    if after_update {
        files.clear();
        at.clear();
    }
}

/// The first start of an updated program is watched only by the window that holds the session
/// (`primary`), where a window can be shown.
fn watches_first_start(primary: bool, env: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> bool {
    primary && can_show_window(env)
}

/// Whether a window can be shown at all here. Without a display (a start over ssh) the watched
/// first start says nothing about the new program: it stays to be watched.
fn can_show_window(env: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> bool {
    cfg!(any(windows, target_os = "macos"))
        || ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().any(|k| env(k).is_some_and(|v| !v.is_empty()))
}

/// `--self-test`: the answer the updater and the release pipeline look for, only when highlighting -
/// this program as its own helper - works.
fn self_test() -> i32 {
    let Ok(exe) = std::env::current_exe() else { return 1 };
    axross_notepad_core::hlproc::configure_helper(exe, vec!["--highlight-helper".into()]);
    match axross_notepad_core::highlight::self_check(std::time::Duration::from_secs(10)) {
        Ok(()) => {
            let version = axross_notepad_update::Version::current();
            println!("{}", axross_notepad_update::self_test_answer(version));
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

struct Shell(app::App);

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.draw(ui);
    }
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        diag::gui_closed();
        self.0.persist_now();
        // (the lock goes with it: a program started after this window can take over)
        self.0.instance = None;
    }
}

/// The tests' stand-in for the window (debug builds only): `AXROSS_NOTEPAD_FAKE_WINDOW=N`
/// says it is up, writes its pid to `AXROSS_NOTEPAD_FAKE_PIDFILE` and ends after N seconds.
#[cfg(debug_assertions)]
fn fake_window(marker: &detach::Marker, files: &[PathBuf]) {
    let Some(secs) = std::env::var("AXROSS_NOTEPAD_FAKE_WINDOW").ok().and_then(|v| v.parse::<u64>().ok()) else {
        return;
    };
    if let Some(path) = std::env::var_os("AXROSS_NOTEPAD_FAKE_PIDFILE") {
        let _ = std::fs::write(path, std::process::id().to_string());
    }
    // (the files it was given, one after another, each ended by a NUL)
    #[cfg(unix)]
    if let Some(path) = std::env::var_os("AXROSS_NOTEPAD_FAKE_FILES") {
        use std::os::unix::ffi::OsStrExt;
        let all: Vec<u8> = files.iter().flat_map(|f| f.as_os_str().as_bytes().iter().copied().chain([0])).collect();
        let _ = std::fs::write(path, all);
    }
    #[cfg(not(unix))]
    let _ = files;
    detach::signal_ready(marker);
    std::thread::sleep(std::time::Duration::from_secs(secs));
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::{can_show_window, drop_after_update, position, watches_first_start};

    #[test]
    fn the_first_start_is_only_watched_where_a_window_can_be_shown() {
        let none = |_: &str| None;
        assert_eq!(can_show_window(&none), cfg!(any(windows, target_os = "macos")));
        for name in ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"] {
            assert!(can_show_window(&|k| (k == name).then(|| "1".into())), "{name}");
        }
        let display = |k: &str| (k == "DISPLAY").then(|| ":0".into());
        assert!(watches_first_start(true, &display));
        // (a separate window, or a start that handed over, says nothing about the new program)
        assert!(!watches_first_start(false, &display));
    }

    #[test]
    fn after_an_update_the_command_lines_files_are_not_opened_again() {
        let (mut files, mut at) = (vec!["a"], vec![1]);
        drop_after_update(false, &mut files, &mut at);
        assert_eq!((files.len(), at.len()), (1, 1));
        drop_after_update(true, &mut files, &mut at);
        assert!(files.is_empty() && at.is_empty());
    }

    #[test]
    fn a_position_is_a_plus_and_numbers_from_one_and_anything_else_is_a_file() {
        assert_eq!(position("+12"), Some(Some((12, 1))));
        assert_eq!(position("+12:7"), Some(Some((12, 7))));
        for bad in ["+0", "+3:0", "+3:", "+3:4:5", "+99999999999999999999999"] {
            assert_eq!(position(bad), Some(None), "{bad}");
        }
        for name in ["+", "+:3", "+a", "+12.txt", "+-3", "12", "a+1", "/tmp/+3"] {
            assert_eq!(position(name), None, "{name}");
        }
    }
}
