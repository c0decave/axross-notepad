//! A helper for the end-to-end clipboard check (`scripts/e2e_clipboard_x11.py`): reads and writes
//! the system clipboard (and the PRIMARY selection on X11) the way another program would.
//!
//!   clipboard_probe get | get-primary
//!   clipboard_probe set TEXT [SECONDS]   (owns the clipboard for SECONDS, default 20)

#[cfg(all(unix, not(target_os = "macos")))]
use arboard::{Clipboard, GetExtLinux, LinuxClipboardKind, SetExtLinux};

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn main() {
    eprintln!("the end-to-end clipboard check runs on X11 only");
}

#[cfg(all(unix, not(target_os = "macos")))]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut cb = Clipboard::new().expect("no clipboard");
    match args.get(1).map(String::as_str) {
        Some("get") => print!("{}", cb.get_text().unwrap_or_default()),
        Some("get-primary") => {
            print!("{}", cb.get().clipboard(LinuxClipboardKind::Primary).text().unwrap_or_default())
        }
        Some("set") => {
            let text = args.get(2).cloned().unwrap_or_default();
            let secs: u64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(20);
            cb.set().wait_until(std::time::Instant::now() + std::time::Duration::from_secs(secs)).text(text).unwrap();
        }
        _ => {
            eprintln!("usage: clipboard_probe get | get-primary | set TEXT [SECONDS]");
            std::process::exit(2);
        }
    }
}
