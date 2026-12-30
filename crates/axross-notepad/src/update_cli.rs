//! `axross-notepad --check-update` and `--update`: the command line's way to the same update the
//! window has - never by itself, never in the background. `--check-update` only says whether a newer
//! release is out. `--update` fetches it, checks its signature (the pinned release key over
//! SHA256SUMS), its SHA-256 and a run of the new program (`--self-test`), and puts it in place of
//! this program, the old one kept as `<name>.previous`. An open window keeps running the old version
//! and its unsaved text; the new one runs from the next start.

use axross_notepad_update as update;
use axross_notepad_update::{Fetch, Install, Version};
use std::path::Path;
use std::sync::atomic::AtomicBool;

/// Where releases come from and how they are checked (tests: a fake GitHub and a key of their own).
pub struct Source<'a> {
    pub web: &'a dyn Fetch,
    pub keys: &'a [[u8; 32]],
    pub cache: &'a Path,
    pub self_test: fn(&Path, Version) -> std::result::Result<(), String>,
    pub current: Version,
}

/// The command, against the real GitHub; the process's exit status.
pub fn run(check: bool) -> i32 {
    let web = update::Web::default();
    let cache = update::cache_dir();
    let source = Source {
        web: &web,
        keys: update::TRUSTED_KEYS,
        cache: &cache,
        self_test: update::self_test,
        current: Version::current(),
    };
    match update_with(&Install::current(), &source, check, &mut std::io::stdout().lock()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// What is said where the program is not updated from here (None: it is).
pub(crate) fn how_to_update(install: &Install) -> Option<String> {
    match install.kind {
        update::Kind::Flatpak => Some(t!("cli.update.flatpak", url = update::FLATPAK_PAGE)),
        update::Kind::Scoop => Some(t!("cli.update.scoop")),
        _ => install.why_not().map(|why| t!("cli.update.not_here", why = why.as_str())),
    }
}

/// The command against `source`; what it says goes to `out`.
pub fn update_with(
    install: &Install,
    source: &Source<'_>,
    check_only: bool,
    out: &mut dyn std::io::Write,
) -> Result<i32, String> {
    let mut say = |text: String| writeln!(out, "{text}").map_err(|e| e.to_string());
    say(t!("cli.update.this", version = source.current.to_string()))?;
    // (a distribution's package, or a build without the updater: the package manager updates it - GitHub is not asked)
    if install.externally_managed() {
        say(how_to_update(install).unwrap_or_default())?;
        return Ok(0);
    }
    if !update::usable_key(source.keys) {
        say(t!("cli.update.no_key", url = update::RELEASES_PAGE))?;
        return Ok(1);
    }
    let failed = |e: String| format!("{} {}", t!("cli.update.failed", reason = e.as_str()), t!("cli.update.as_it_was"));
    let release = update::latest(source.web).map_err(failed)?;
    if release.version <= source.current {
        say(t!("cli.update.latest", version = release.version.to_string()))?;
        return Ok(0);
    }
    say(t!(
        "cli.update.is_out",
        version = release.version.to_string(),
        current = source.current.to_string(),
        page = release.page().as_str()
    ))?;
    if check_only {
        return Ok(0);
    }
    if let Some(text) = how_to_update(install) {
        say(text)?;
        return Ok(1);
    }
    if update::refused(&install.target).contains(&release.version) {
        return Err(t!(
            "cli.update.refused",
            version = release.version.to_string(),
            path = update::refused_of(&install.target).display().to_string()
        ));
    }
    say(t!("cli.update.downloading", version = release.version.to_string()))?;
    let got = update::download(
        &release,
        install,
        source.current,
        source.web,
        source.keys,
        source.cache,
        &mut |_, _| {},
        &AtomicBool::new(false),
    )
    .map_err(failed)?;
    if !got.in_place {
        say(t!("cli.update.saved", version = got.version.to_string(), path = got.path.display().to_string()))?;
        return Ok(1);
    }
    let installed = update::install(&got, source.self_test).map_err(failed)?;
    // (the window's first start of it is watched as after an update from the window)
    update::mark_first_start(&installed);
    say(t!(
        "cli.update.in_place",
        version = installed.version.to_string(),
        previous = installed.previous.display().to_string()
    ))?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axross_notepad_update::testing::{FakeGitHub, Scratch, keypair, linux, public, release};
    use axross_notepad_update::{Kind, LATEST_URL};

    const OLD: &[u8] = b"the old axross-notepad";

    fn source<'a>(
        web: &'a FakeGitHub,
        keys: &'a [[u8; 32]],
        cache: &'a Path,
        self_test: fn(&Path, Version) -> std::result::Result<(), String>,
    ) -> Source<'a> {
        Source { web, keys, cache, self_test, current: Version(0, 1, 0) }
    }

    fn say(install: &Install, s: &Source<'_>, check: bool) -> (Result<i32, String>, String) {
        let mut out = Vec::new();
        let r = update_with(install, s, check, &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    #[test]
    fn check_says_what_is_out_and_changes_nothing() {
        crate::gui_tests::english();
        let dir = Scratch::new("cli-update-check");
        let (github, key) = (FakeGitHub::default(), keypair());
        release(&github, &key);
        let keys = [public(&key)];
        let cache = dir.join("cache");
        let (r, said) = say(&linux(&dir), &source(&github, &keys, &cache, |_, _| Ok(())), true);
        assert_eq!(r.unwrap(), 0);
        assert!(said.contains("99.0.0 is out") && said.contains("0.1.0"), "{said}");
        assert_eq!(std::fs::read(dir.join("axross-notepad")).unwrap(), OLD);
        assert!(github.asked().iter().all(|u| u == LATEST_URL), "{:?}", github.asked());
    }

    #[test]
    fn update_puts_the_new_program_in_place_and_keeps_the_old_one() {
        crate::gui_tests::english();
        let dir = Scratch::new("cli-update-install");
        let (github, key) = (FakeGitHub::default(), keypair());
        release(&github, &key);
        let keys = [public(&key)];
        let cache = dir.join("cache");
        let (r, said) = say(&linux(&dir), &source(&github, &keys, &cache, |_, _| Ok(())), false);
        assert_eq!(r.unwrap(), 0, "{said}");
        assert!(said.contains("is in place"), "{said}");
        assert_eq!(std::fs::read(dir.join("axross-notepad")).unwrap(), axross_notepad_update::testing::PROGRAM);
        assert_eq!(std::fs::read(dir.join("axross-notepad.previous")).unwrap(), OLD);
        assert!(dir.join("axross-notepad.first-start").exists());
    }

    #[test]
    fn a_bad_signature_a_new_program_that_does_not_start_and_no_key_change_nothing() {
        crate::gui_tests::english();
        let dir = Scratch::new("cli-update-badsig");
        let (github, theirs, ours) = (FakeGitHub::default(), keypair(), keypair());
        release(&github, &theirs);
        let keys = [public(&ours)];
        let cache = dir.join("cache");
        let (r, _) = say(&linux(&dir), &source(&github, &keys, &cache, |_, _| Ok(())), false);
        assert!(r.unwrap_err().contains("not signed"));
        assert_eq!(std::fs::read(dir.join("axross-notepad")).unwrap(), OLD);
        let dir = Scratch::new("cli-update-selftest");
        let github = FakeGitHub::default();
        release(&github, &ours);
        let install = linux(&dir);
        let cache = dir.join("cache");
        let (r, _) = say(&install, &source(&github, &keys, &cache, |_, _| Err("it does not start here".into())), false);
        assert!(r.unwrap_err().contains("was not installed"));
        assert_eq!(std::fs::read(dir.join("axross-notepad")).unwrap(), OLD);
        assert!(!dir.join("axross-notepad.previous").exists());
        let (r, _) = say(&install, &source(&github, &keys, &cache, |_, _| Ok(())), false);
        assert!(r.is_err(), "a refused version was put in place");
        let github = FakeGitHub::default();
        let zero = [[0u8; 32]];
        let (r, said) = say(&install, &source(&github, &zero, &cache, |_, _| Ok(())), true);
        assert_eq!(r.unwrap(), 1);
        assert!(said.contains("no release-signing key"), "{said}");
        assert!(github.asked().is_empty());
    }

    #[test]
    fn up_to_date_a_packaged_build_and_a_source_build() {
        crate::gui_tests::english();
        let dir = Scratch::new("cli-update-misc");
        let (github, key) = (FakeGitHub::default(), keypair());
        release(&github, &key);
        let keys = [public(&key)];
        let cache = dir.join("cache");
        let mut install = linux(&dir);
        let mut s = source(&github, &keys, &cache, |_, _| Ok(()));
        s.current = Version(99, 0, 0);
        let (r, said) = say(&install, &s, false);
        assert_eq!(r.unwrap(), 0);
        assert!(said.contains("nothing to update"), "{said}");
        s.current = Version(0, 1, 0);
        install.kind = Kind::Source;
        let (r, said) = say(&install, &s, false);
        assert_eq!(r.unwrap(), 1);
        assert!(said.contains("Not updated here"), "{said}");
        assert_eq!(std::fs::read(dir.join("axross-notepad")).unwrap(), OLD);
        install.kind = Kind::Packaged;
        let quiet = FakeGitHub::default();
        let (r, said) = say(&install, &source(&quiet, &keys, &cache, |_, _| Ok(())), false);
        assert_eq!(r.unwrap(), 0);
        assert!(said.contains("package manager"), "{said}");
        assert!(quiet.asked().is_empty());
    }

    #[test]
    fn flatpak_and_scoop_are_told_how_to_update() {
        crate::gui_tests::english();
        let dir = Scratch::new("cli-update-managed");
        let (github, key) = (FakeGitHub::default(), keypair());
        let keys = [public(&key)];
        let cache = dir.join("cache");
        for (kind, how) in [(Kind::Flatpak, "flatpak update"), (Kind::Scoop, "scoop update axross-notepad")] {
            let mut install = linux(&dir);
            install.kind = kind;
            for check_only in [true, false] {
                let (r, said) = say(&install, &source(&github, &keys, &cache, |_, _| Ok(())), check_only);
                assert_eq!(r.unwrap(), 0);
                assert!(said.contains(how), "{said}");
            }
        }
        assert!(github.asked().is_empty());
        assert_eq!(std::fs::read(dir.join("axross-notepad")).unwrap(), OLD);
    }
}
