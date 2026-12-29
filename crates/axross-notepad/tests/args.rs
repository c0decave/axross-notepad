//! The command line of the real program: file names that are not UTF-8 (a debug build's stand-in
//! window writes down the files it was given).
#![cfg(all(unix, debug_assertions))]

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::process::{Command, Stdio};

#[test]
fn a_file_name_that_is_not_utf8_is_opened_not_a_panic() {
    let home = std::env::temp_dir().join(format!("axn-args-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let list = home.join("files");
    let run = |args: &[&[u8]]| {
        let _ = std::fs::remove_file(&list);
        let out = Command::new(env!("CARGO_BIN_EXE_axross-notepad"))
            .args(args.iter().map(|a| OsStr::from_bytes(a)))
            .current_dir(&home)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join("c"))
            .env("XDG_STATE_HOME", home.join("s"))
            .env("AXROSS_NOTEPAD_FAKE_WINDOW", "0")
            .env("AXROSS_NOTEPAD_FAKE_FILES", &list)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (out, std::fs::read(&list).unwrap_or_default())
    };
    let (out, files) = run(&[b"--foreground", b"/x/caf\xe9.txt", b"+3:2", b"/x/b.txt", b"--", b"/x/-\xff"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(files, b"/x/caf\xe9.txt\0/x/b.txt\0/x/-\xff\0", "every name byte for byte: {files:?}");
    // an unknown option is still refused, whatever bytes it has
    let (out, _) = run(&[b"--n\xf6"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let _ = std::fs::remove_dir_all(&home);
}
