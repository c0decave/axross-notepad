//! The real program's command line around the update: the self-test (highlighting included, this
//! program as its own helper), the version, and no request to GitHub without a release key.

use std::process::{Command, Output, Stdio};

fn run(args: &[&str]) -> Output {
    let home = std::env::temp_dir().join(format!("axn-cli-{}-{}", args.join("_"), std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_axross-notepad"))
        .args(args)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join("c"))
        .env("XDG_STATE_HOME", home.join("s"))
        .env("XDG_CACHE_HOME", home.join("x"))
        // (a helper named by the environment is not what is tested)
        .env("AXN_HIGHLIGHT_HELPER", "/nonexistent")
        .env("AXROSS_LANG", "en")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&home);
    out
}

#[test]
fn the_self_test_highlights_and_says_the_version() {
    let out = run(&["--self-test"]);
    let want = format!("axross-notepad {} ok", env!("CARGO_PKG_VERSION"));
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), want);
}

#[test]
fn version_and_help_name_the_update_options() {
    let out = run(&["--version"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), format!("axross-notepad {}", env!("CARGO_PKG_VERSION")));
    let help = String::from_utf8_lossy(&run(&["--help"]).stdout).into_owned();
    for option in ["--check-update", "--update", "--version"] {
        assert!(help.contains(option), "{option}: {help}");
    }
}

/// While the release key is the placeholder, nothing is asked of GitHub and nothing changes.
#[test]
fn without_a_release_key_the_command_line_says_so() {
    if axross_notepad_update::usable_key(axross_notepad_update::TRUSTED_KEYS) {
        return;
    }
    let out = run(&["--check-update"]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(said.contains("no release-signing key"), "{said}");
}
