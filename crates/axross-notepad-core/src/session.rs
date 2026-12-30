//! Session restore and settings: where the open tabs, their cursors and the
//! text of unsaved buffers live on disk. Everything is written to a temporary
//! file and renamed, so a crash leaves the old state intact; backups of
//! unsaved text are readable by the user only.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ropey::Rope;
use serde::{Deserialize, Serialize};

use crate::encoding::{Encoding, LineEnding};
use crate::lang::Lang;
use crate::loader::Stamp;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TabState {
    pub id: u64,
    pub path: Option<PathBuf>,
    /// Name of an untitled buffer ("new 3").
    pub title: String,
    /// Selections as (anchor, head) char indices.
    pub sels: Vec<(usize, usize)>,
    pub scroll_line: f64,
    pub scroll_col: f64,
    pub lang: Option<Lang>,
    pub encoding: Option<Encoding>,
    pub eol: Option<LineEnding>,
    /// The text differs from the file (or the buffer was never saved): `backup` holds it.
    pub dirty: bool,
    pub stamp: Option<Stamp>,
    /// Hash of the bytes the file had when the text was made from it (with `stamp`: a save knows
    /// whether the file is still that one).
    #[serde(default)]
    pub hash: u64,
    pub pinned: bool,
    /// Bookmarked lines (0-based).
    #[serde(default)]
    pub bookmarks: Vec<usize>,
    /// Marked ranges (char indices).
    #[serde(default)]
    pub marks: Vec<(usize, usize)>,
    /// Folded lines (the line that stays visible).
    #[serde(default)]
    pub folded: Vec<usize>,
    /// The folder an untitled buffer was started in (see the window's folder argument).
    #[serde(default)]
    pub start_dir: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct SessionData {
    pub version: u32,
    pub tabs: Vec<TabState>,
    pub active: usize,
    pub next_id: u64,
    pub next_untitled: u32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    pub font_size: f32,
    pub tab_width: u8,
    pub use_tabs: bool,
    pub auto_indent: bool,
    pub show_whitespace: bool,
    pub line_numbers: bool,
    pub highlight_current_line: bool,
    pub restore_session: bool,
    /// Files above this many bytes open in the large-file viewer.
    pub large_file_bytes: u64,
    /// The minimap at the right of the text.
    pub minimap: bool,
    /// Do not use Alt+drag and Ctrl+Alt+Up/Down (many window managers take them): column
    /// selection is Alt+Shift+drag or the middle button, more cursors Ctrl+Shift+Alt+Up/Down.
    pub wm_safe_keys: bool,
    /// The text cursor blinks (off: it stays visible; for people who dislike or cannot use blinking).
    pub caret_blink: bool,
    /// The language of the texts: `de`, `en`, `pl`, `es`, or `auto` (the system's, else German).
    pub language: String,
    /// How updates are looked for: `off` (the default: nothing is asked of GitHub), `notify` or
    /// `install`; anything else counts as `off`.
    pub update_mode: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: Theme::Dark,
            font_size: 14.0,
            tab_width: 4,
            use_tabs: false,
            auto_indent: true,
            show_whitespace: false,
            line_numbers: true,
            highlight_current_line: true,
            restore_session: true,
            large_file_bytes: 128 << 20,
            minimap: true,
            wm_safe_keys: false,
            caret_blink: true,
            language: "auto".into(),
            update_mode: "off".into(),
        }
    }
}

/// The language saved in the settings (`de`, `en`, `pl`, `es`), if one is chosen: read before
/// the window starts, so that `--help` and the first messages already use it.
pub fn saved_language() -> Option<String> {
    let env = |k: &str| std::env::var_os(k);
    let (_, config) = user_dirs(Os::current(), &env);
    let s: Settings =
        fs::read(config.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    Some(s.language).filter(|l| l != "auto" && !l.is_empty())
}

/// Why a stored unsaved text may go - **the rule for all of them**: stored unsaved text (`backups/`)
/// is deleted only after the user chose to discard it, or after it was written to the file and read
/// back. Nothing else deletes it: not a tab that is closed while it still loads, not a load that
/// failed or was cancelled, not a session that no longer names it (the next start offers it again),
/// not a clean-up. [`Store::release_backup`] is the only way a backup goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    /// The user chose to discard the text (it is not written again either).
    Discarded,
    /// The text is in the file (read from it, or written and read back).
    InFile,
}

pub struct Store {
    pub dir: PathBuf,
    pub config: PathBuf,
    /// Ids whose text the user discarded: a write still under way does not bring it back.
    discarded: std::sync::Mutex<std::collections::HashSet<u64>>,
    /// Held while this is a separate session's folder: tells the others it is alive.
    _alive: Option<fs::File>,
}

/// The platform whose folder rules [`user_dirs`] follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Os {
    Linux,
    Mac,
    Windows,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }
}

/// Where state (session, backups, inbox) and config (settings, macros) live:
/// Linux `$XDG_STATE_HOME` / `$XDG_CONFIG_HOME` (else `~/.local/state`, `~/.config`),
/// macOS `~/Library/Application Support/axross-notepad`,
/// Windows `%LOCALAPPDATA%\axross-notepad` and `%APPDATA%\axross-notepad` (else under
/// `%USERPROFILE%\AppData`). `env` reads one variable.
pub fn user_dirs(os: Os, env: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> (PathBuf, PathBuf) {
    let abs = |v: &str| env(v).map(PathBuf::from).filter(|p| p.is_absolute());
    let tool = "axross-notepad";
    match os {
        Os::Windows => {
            let profile = abs("USERPROFILE").or_else(|| abs("HOME")).unwrap_or_else(std::env::temp_dir);
            (
                abs("LOCALAPPDATA").unwrap_or_else(|| profile.join("AppData").join("Local")).join(tool),
                abs("APPDATA").unwrap_or_else(|| profile.join("AppData").join("Roaming")).join(tool),
            )
        }
        Os::Mac => {
            let home = abs("HOME").unwrap_or_else(std::env::temp_dir);
            let d = home.join("Library").join("Application Support").join(tool);
            (d.clone(), d)
        }
        Os::Linux => {
            let home = abs("HOME").unwrap_or_else(std::env::temp_dir);
            (
                abs("XDG_STATE_HOME").unwrap_or_else(|| home.join(".local/state")).join(tool),
                abs("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")).join(tool),
            )
        }
    }
}

/// The marker the migration leaves in the new state folder.
pub const MIGRATED: &str = ".migrated-from-prerelease";

/// Copy the state and settings of a pre-release build into the new places, once: only when the old
/// folders exist and the new state folder has not been used yet (no marker, no files); nothing
/// that exists is overwritten, links are skipped, the old folders stay as they are. Returns whether
/// anything was copied.
pub fn migrate_old_dirs(old: &(PathBuf, PathBuf), new: &(PathBuf, PathBuf)) -> io::Result<bool> {
    if new.0.join(MIGRATED).exists() {
        return Ok(false);
    }
    let used = fs::read_dir(&new.0).map(|mut r| r.next().is_some()).unwrap_or(false);
    if used || (!old.0.is_dir() && !old.1.is_dir()) {
        return Ok(false);
    }
    fs::create_dir_all(&new.0)?;
    copy_tree(&old.0, &new.0, 0)?;
    fs::create_dir_all(&new.1)?;
    copy_tree(&old.1, &new.1, 0)?;
    fs::write(new.0.join(MIGRATED), "copied once from the folders of a pre-release build\n")?;
    Ok(true)
}

fn copy_tree(from: &Path, to: &Path, depth: u32) -> io::Result<()> {
    if depth > 8 || !from.is_dir() {
        return Ok(());
    }
    for e in fs::read_dir(from)?.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            fs::create_dir_all(&dst)?;
            copy_tree(&src, &dst, depth + 1)?;
        } else if t.is_file() && !dst.exists() {
            fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

const RESTORE_ONCE: &str = "restore-once";

static TMP_N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Store {
    pub fn at(dir: &Path) -> Store {
        Store::with_dirs(dir.join("state"), dir.join("config"))
    }

    /// The folders of this user on this platform (see [`user_dirs`]).
    pub fn user() -> Store {
        let env = |k: &str| std::env::var_os(k);
        let (state, config) = user_dirs(Os::current(), &env);
        if Os::current() != Os::Linux {
            // (pre-release builds used the Linux places everywhere: found once, copied once)
            let old = user_dirs(Os::Linux, &env);
            if old.0 != state {
                if let Err(e) = migrate_old_dirs(&old, &(state.clone(), config.clone())) {
                    log::warn!("old state folders not migrated: {}", crate::sys::esc(e));
                }
            }
        }
        Store::with_dirs(state, config)
    }

    pub fn with_dirs(dir: PathBuf, config: PathBuf) -> Store {
        Store { dir, config, discarded: Default::default(), _alive: None }
    }

    /// The store of a process that runs beside another editor (see `instance`): its own folder for the
    /// session and the backups, the same settings.
    pub fn separate(&self) -> Store {
        let dir = crate::instance::separate_state(&self.dir);
        let mut s = Store::with_dirs(dir.clone(), self.config.clone());
        // (a lock held as long as this process lives: a later start sees whether the folder is abandoned)
        if fs::create_dir_all(&dir).is_ok() {
            let mut o = fs::OpenOptions::new();
            o.read(true).write(true).create(true).truncate(false);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            if let Ok(f) = o.open(dir.join(crate::instance::SEPARATE_LOCK)) {
                let _ = f.try_lock();
                s._alive = Some(f);
            }
        }
        s
    }

    /// The folders of separate sessions whose process is gone (crashed or closed): their
    /// unsaved texts were never offered. Each comes back locked, so nobody else takes it; call
    /// [`Store::discard`] once its texts are safe somewhere else.
    pub fn stranded(&self) -> Vec<Store> {
        let Ok(rd) = fs::read_dir(crate::instance::separate_root(&self.dir)) else { return vec![] };
        let mut v = vec![];
        for e in rd.flatten() {
            let d = e.path();
            if !d.is_dir() {
                continue;
            }
            let lock = d.join(crate::instance::SEPARATE_LOCK);
            // (a lock file made a moment ago: its owner may not have taken the lock yet; a dead one is found by a later start)
            let young = |p: &Path| {
                fs::metadata(p)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|a| a < Duration::from_secs(60))
            };
            if young(&lock) {
                continue;
            }
            let f = match fs::OpenOptions::new().read(true).write(true).open(&lock) {
                Ok(f) => f,
                // (no lock file: a folder that is just being made, unless it is old)
                Err(_) => {
                    let old = fs::metadata(&d)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|a| a > Duration::from_secs(60));
                    if !old {
                        continue;
                    }
                    match fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&lock) {
                        Ok(f) => f,
                        Err(_) => continue,
                    }
                }
            };
            if f.try_lock().is_err() {
                continue;
            }
            let mut s = Store::with_dirs(d, self.config.clone());
            s._alive = Some(f);
            v.push(s);
        }
        v.sort_by(|a, b| a.dir.cmp(&b.dir));
        v
    }

    /// Remove this (separate session's) folder with everything in it: only once every text in it has
    /// been written to the backups of the session that took them over.
    pub fn discard(self) {
        let _ = fs::remove_dir_all(&self.dir);
    }

    fn backups(&self) -> PathBuf {
        self.dir.join("backups")
    }

    fn write_atomic(path: &Path, f: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
        if let Some(d) = path.parent() {
            let mut b = fs::DirBuilder::new();
            b.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            b.create(d)?;
        }
        let tmp = path.with_extension(format!(
            "tmp{}-{}",
            std::process::id(),
            TMP_N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        // (a leftover or planted name is removed, never written through)
        let _ = fs::remove_file(&tmp);
        let r = (|| {
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
            let file = opts.open(&tmp)?;
            let mut w = io::BufWriter::new(file);
            f(&mut w)?;
            w.flush()?;
            w.get_ref().sync_all()?;
            drop(w);
            fs::rename(&tmp, path)
        })();
        if r.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        r
    }

    pub fn save_session(&self, s: &SessionData) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(s).map_err(io::Error::other)?;
        Self::write_atomic(&self.dir.join("session.json"), |w| w.write_all(&json))
    }

    /// The saved session; a damaged file or one of another version is moved aside
    /// (`session.json.bad`, never over an earlier one) and `None` returned. Nothing is deleted:
    /// the unsaved text of the tabs it described is still in `backups/` (see [`Store::orphan_backups`]).
    pub fn load_session(&self) -> Option<SessionData> {
        let p = self.dir.join("session.json");
        let bytes = fs::read(&p).ok()?;
        match serde_json::from_slice::<SessionData>(&bytes) {
            Ok(s) if s.version == 1 => Some(s),
            _ => {
                let mut bad = self.dir.join("session.json.bad");
                let mut n = 1;
                while bad.exists() {
                    bad = self.dir.join(format!("session.json.bad.{n}"));
                    n += 1;
                }
                let _ = fs::rename(&p, bad);
                None
            }
        }
    }

    /// Ids of the unsaved texts in `backups/` that no loaded session describes: what is left
    /// when the session file was lost, damaged, or written by another version.
    pub fn orphan_backups(&self, known: &[u64]) -> Vec<u64> {
        let Ok(rd) = fs::read_dir(self.backups()) else { return vec![] };
        let mut v: Vec<u64> = rd
            .flatten()
            .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".txt").and_then(|n| n.parse::<u64>().ok()))
            .filter(|i| !known.contains(i))
            .collect();
        v.sort_unstable();
        v
    }

    /// The next window restores the session whatever the setting and the command line say: written
    /// before the program closes to start an updated one, removed once that window is drawn. So
    /// unsaved text comes back also with "restore the session" off, and after a rollback.
    pub fn mark_restore_once(&self) -> io::Result<()> {
        Self::write_atomic(&self.dir.join(RESTORE_ONCE), |w| w.write_all(b"1\n"))
    }

    pub fn restore_once(&self) -> bool {
        fs::symlink_metadata(self.dir.join(RESTORE_ONCE)).is_ok()
    }

    pub fn clear_restore_once(&self) {
        let _ = fs::remove_file(self.dir.join(RESTORE_ONCE));
    }

    pub fn save_settings(&self, s: &Settings) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(s).map_err(io::Error::other)?;
        Self::write_atomic(&self.config.join("settings.json"), |w| w.write_all(&json))
    }

    pub fn load_settings(&self) -> Settings {
        fs::read(self.config.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// The saved macros (`macros.json` in the config folder).
    pub fn load_macros(&self) -> Vec<crate::macros::Macro> {
        fs::read(self.config.join("macros.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save_macros(&self, m: &[crate::macros::Macro]) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(m).map_err(io::Error::other)?;
        Self::write_atomic(&self.config.join("macros.json"), |w| w.write_all(&json))
    }

    fn backup(&self, id: u64) -> PathBuf {
        self.backups().join(format!("{id}.txt"))
    }

    fn is_discarded(&self, id: u64) -> bool {
        self.discarded.lock().unwrap_or_else(|e| e.into_inner()).contains(&id)
    }

    pub fn write_backup(&self, id: u64, rope: &Rope) -> io::Result<()> {
        if self.is_discarded(id) {
            return Ok(());
        }
        Self::write_atomic(&self.backup(id), |w| {
            for c in rope.chunks() {
                w.write_all(c.as_bytes())?;
            }
            Ok(())
        })?;
        // (discarded while it was written)
        if self.is_discarded(id) {
            let _ = fs::remove_file(self.backup(id));
        }
        Ok(())
    }

    pub fn read_backup(&self, id: u64) -> Option<Rope> {
        let f = fs::File::open(self.backup(id)).ok()?;
        Rope::from_reader(io::BufReader::new(f)).ok()
    }

    /// Whether there is a stored text for `id` (readable or not).
    pub fn has_backup(&self, id: u64) -> bool {
        fs::symlink_metadata(self.backup(id)).is_ok()
    }

    /// The only deletion of a stored unsaved text: see [`Release`] for the rule.
    pub fn release_backup(&self, id: u64, why: Release) {
        if why == Release::Discarded {
            self.discarded.lock().unwrap_or_else(|e| e.into_inner()).insert(id);
        }
        let _ = fs::remove_file(self.backup(id));
    }

    /// Temporary files left by a crash, once they are a day old (never a stored text).
    pub fn sweep_temporaries(&self) {
        let Ok(rd) = fs::read_dir(self.backups()) else { return };
        for e in rd.flatten() {
            if !e.file_name().to_string_lossy().contains(".tmp") {
                continue;
            }
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(24 * 3600));
            if old {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(n: &str) -> Store {
        let d = std::env::temp_dir().join(format!("axn-sess-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        Store::at(&d)
    }

    #[test]
    fn session_and_backup_roundtrip() {
        let st = store("rt");
        let s = SessionData {
            version: 1,
            tabs: vec![TabState {
                id: 7,
                path: Some("/tmp/a.rs".into()),
                title: String::new(),
                sels: vec![(3, 5)],
                scroll_line: 12.5,
                scroll_col: 0.0,
                lang: Some(Lang::Rust),
                encoding: Some(Encoding::UTF8_BOM),
                eol: Some(LineEnding::CrLf),
                dirty: true,
                stamp: Some(Stamp { mtime_ns: 5, len: 9 }),
                hash: 3,
                pinned: false,
                bookmarks: vec![2, 40],
                marks: vec![(1, 4)],
                folded: vec![0],
                start_dir: None,
            }],
            active: 0,
            next_id: 8,
            next_untitled: 2,
        };
        st.save_session(&s).unwrap();
        assert_eq!(st.load_session().unwrap(), s);
        st.write_backup(7, &Rope::from_str("unsaved \u{20ac}\ntext")).unwrap();
        assert_eq!(st.read_backup(7).unwrap().to_string(), "unsaved \u{20ac}\ntext");
        // macros
        let m = crate::macros::Macro {
            name: "m".into(),
            commands: vec![crate::macros::Command::Insert("x".into()), crate::macros::Command::Newline],
            shortcut: None,
        };
        st.save_macros(std::slice::from_ref(&m)).unwrap();
        assert_eq!(st.load_macros(), vec![m]);
        st.write_backup(9, &Rope::from_str("old")).unwrap();
        st.release_backup(9, Release::InFile);
        assert!(!st.has_backup(9) && st.read_backup(7).is_some());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = fs::metadata(st.dir.join("backups/7.txt")).unwrap().permissions().mode();
            assert_eq!(m & 0o077, 0, "backups are private");
        }
        let _ = fs::remove_dir_all(st.dir.parent().unwrap());
    }

    #[test]
    fn a_session_that_does_not_load_keeps_every_backup_and_offers_them() {
        let st = store("orphans");
        fs::create_dir_all(&st.dir).unwrap();
        st.write_backup(3, &Rope::from_str("three")).unwrap();
        st.write_backup(5, &Rope::from_str("five")).unwrap();
        fs::write(st.dir.join("session.json"), r#"{"version":2,"tabs":[]}"#).unwrap();
        fs::write(st.dir.join("session.json.bad"), "older").unwrap();
        assert!(st.load_session().is_none());
        assert!(
            st.dir.join("session.json.bad.1").exists()
                && fs::read(st.dir.join("session.json.bad")).unwrap() == b"older"
        );
        assert_eq!(st.orphan_backups(&[]), vec![3, 5]);
        assert_eq!(st.orphan_backups(&[3]), vec![5]);
        assert_eq!(st.read_backup(5).unwrap().to_string(), "five");
        let _ = fs::remove_dir_all(st.dir.parent().unwrap());
    }

    #[test]
    fn a_stored_text_goes_only_by_release_and_a_discarded_one_is_not_written_again() {
        let a = store("release");
        a.write_backup(1, &Rope::from_str("one")).unwrap();
        a.write_backup(2, &Rope::from_str("two")).unwrap();
        a.sweep_temporaries();
        assert!(a.has_backup(1) && a.has_backup(2));
        // in the file: it goes, and a later edit is stored again
        a.release_backup(1, Release::InFile);
        assert!(!a.has_backup(1));
        a.write_backup(1, &Rope::from_str("edited")).unwrap();
        assert_eq!(a.read_backup(1).unwrap().to_string(), "edited");
        // discarded: a write that was still under way does not bring it back
        a.release_backup(2, Release::Discarded);
        a.write_backup(2, &Rope::from_str("two")).unwrap();
        assert!(!a.has_backup(2));
        // the separate store has a folder of its own
        let s = a.separate();
        assert_ne!(s.dir, a.dir);
        s.write_backup(1, &Rope::from_str("y")).unwrap();
        s.release_backup(1, Release::InFile);
        assert_eq!(a.read_backup(1).unwrap().to_string(), "edited");
        let _ = fs::remove_dir_all(a.dir.parent().unwrap());
    }

    #[test]
    fn a_damaged_session_is_set_aside() {
        let st = store("bad");
        fs::create_dir_all(&st.dir).unwrap();
        fs::write(st.dir.join("session.json"), "{ nope").unwrap();
        assert!(st.load_session().is_none());
        assert!(st.dir.join("session.json.bad").exists());
        let _ = fs::remove_dir_all(st.dir.parent().unwrap());
    }

    #[test]
    fn settings_default_to_dark_and_survive_missing_fields() {
        let st = store("set");
        assert_eq!(st.load_settings().theme, Theme::Dark);
        fs::create_dir_all(&st.config).unwrap();
        fs::write(st.config.join("settings.json"), r#"{"theme":"Light"}"#).unwrap();
        let s = st.load_settings();
        assert_eq!(s.theme, Theme::Light);
        assert_eq!(s.tab_width, 4);
        assert!(s.caret_blink, "the cursor blinks unless the user turned it off");
        fs::write(st.config.join("settings.json"), r#"{"caret_blink":false}"#).unwrap();
        assert!(!st.load_settings().caret_blink);
        let _ = fs::remove_dir_all(st.dir.parent().unwrap());
    }

    fn env_of(v: &[(&str, &str)]) -> impl Fn(&str) -> Option<std::ffi::OsString> + use<> {
        let m: Vec<(String, String)> = v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        move |k| m.iter().find(|(a, _)| a == k).map(|(_, b)| b.into())
    }

    #[test]
    fn old_state_is_copied_once_and_never_over_new_state() {
        let d = std::env::temp_dir().join(format!("axn-sess-migrate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let old = (d.join("old/state"), d.join("old/config"));
        fs::create_dir_all(old.0.join("backups")).unwrap();
        fs::create_dir_all(&old.1).unwrap();
        fs::write(old.0.join("session.json"), "S").unwrap();
        fs::write(old.0.join("backups/1"), "B").unwrap();
        fs::write(old.1.join("settings.json"), "C").unwrap();
        // macOS: one folder for both
        let new = (d.join("new/app"), d.join("new/app"));
        assert!(migrate_old_dirs(&old, &new).unwrap());
        assert_eq!(fs::read_to_string(new.0.join("session.json")).unwrap(), "S");
        assert_eq!(fs::read_to_string(new.0.join("backups/1")).unwrap(), "B");
        assert_eq!(fs::read_to_string(new.0.join("settings.json")).unwrap(), "C");
        assert!(new.0.join(MIGRATED).exists());
        assert!(old.0.join("session.json").exists(), "the old folder stays");
        // once: a later change of the new state is not overwritten, nothing is copied again
        fs::write(new.0.join("session.json"), "NEW").unwrap();
        fs::write(old.0.join("late.json"), "L").unwrap();
        assert!(!migrate_old_dirs(&old, &new).unwrap());
        assert_eq!(fs::read_to_string(new.0.join("session.json")).unwrap(), "NEW");
        assert!(!new.0.join("late.json").exists());
        // a new folder that is already in use is left alone
        let used = (d.join("used/state"), d.join("used/config"));
        fs::create_dir_all(&used.0).unwrap();
        fs::write(used.0.join("session.json"), "MINE").unwrap();
        assert!(!migrate_old_dirs(&old, &used).unwrap());
        assert_eq!(fs::read_to_string(used.0.join("session.json")).unwrap(), "MINE");
        // nothing old: nothing happens
        assert!(!migrate_old_dirs(&(d.join("none/a"), d.join("none/b")), &(d.join("n2/a"), d.join("n2/b"))).unwrap());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn each_platform_keeps_its_state_where_it_belongs() {
        let base = std::env::temp_dir();
        let (h, l, a) = (base.join("h"), base.join("l"), base.join("a"));
        let s = |p: &Path| p.to_str().unwrap().to_owned();
        let w = env_of(&[("USERPROFILE", &s(&h)), ("LOCALAPPDATA", &s(&l)), ("APPDATA", &s(&a))]);
        assert_eq!(user_dirs(Os::Windows, &w), (l.join("axross-notepad"), a.join("axross-notepad")));
        // without LOCALAPPDATA: under the profile, never the temporary folder
        let w = env_of(&[("USERPROFILE", &s(&h))]);
        let (st, cf) = user_dirs(Os::Windows, &w);
        assert_eq!(st, h.join("AppData").join("Local").join("axross-notepad"));
        assert_eq!(cf, h.join("AppData").join("Roaming").join("axross-notepad"));
        let m = env_of(&[("HOME", &s(&h)), ("XDG_STATE_HOME", &s(&l))]);
        let want = h.join("Library").join("Application Support").join("axross-notepad");
        assert_eq!(user_dirs(Os::Mac, &m), (want.clone(), want));
        let x = env_of(&[("HOME", &s(&h)), ("XDG_STATE_HOME", &s(&l))]);
        assert_eq!(user_dirs(Os::Linux, &x), (l.join("axross-notepad"), h.join(".config").join("axross-notepad")));
        // a relative XDG value is ignored
        let x = env_of(&[("HOME", &s(&h)), ("XDG_STATE_HOME", "rel")]);
        assert_eq!(user_dirs(Os::Linux, &x).0, h.join(".local/state").join("axross-notepad"));
    }

    #[test]
    fn a_separate_session_is_offered_again_once_its_process_is_gone() {
        let main = store("stranded");
        let alive = main.separate();
        alive.write_backup(1, &Rope::from_str("alive text")).unwrap();
        // a dead session: a folder nobody holds (a crashed process)
        let dead = main.dir.join("separate").join("424242");
        fs::create_dir_all(dead.join("backups")).unwrap();
        fs::write(dead.join("instance.lock"), "").unwrap();
        fs::write(dead.join("backups").join("5.txt"), "lost text").unwrap();
        // (a lock file made a moment ago is not taken over: its owner may be starting)
        assert!(main.stranded().is_empty());
        let aged = std::time::SystemTime::now() - Duration::from_secs(3600);
        fs::OpenOptions::new().write(true).open(dead.join("instance.lock")).unwrap().set_modified(aged).unwrap();
        let found = main.stranded();
        assert_eq!(found.len(), 1, "only the dead one");
        assert_eq!(found[0].dir, dead);
        assert_eq!(found[0].orphan_backups(&[]), vec![5]);
        assert_eq!(found[0].read_backup(5).unwrap().to_string(), "lost text");
        // (held by the one that found it: a second look does not hand it out twice)
        assert!(main.stranded().is_empty());
        for s in found {
            s.discard();
        }
        assert!(!dead.exists());
        assert!(main.dir.join("separate").join(std::process::id().to_string()).exists());
        drop(alive);
        let _ = fs::remove_dir_all(&main.dir);
    }
}
