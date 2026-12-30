//! Starting the other program of an update: the new one after *Restart now* (this window has closed
//! and written the session), and the old one when the new one does not start.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use axross_notepad_update::{self as update, Installed};

/// Said to the old program put back: it tells the user why it is the old one.
pub const ROLLED_BACK: &str = "--rolled-back";

/// How long the new program is watched.
pub const WATCH: Duration = Duration::from_secs(8);

/// Start the new program and watch its start; if it fails, put the old one back and start that.
/// Either way the session on disk is restored by the program that runs next. `keep`: options of
/// this run that the next one gets too.
pub fn after_close(installed: &Installed, keep: &[OsString], watch: Duration) {
    let why = match update::restart(&installed.path, &installed.sha256, watch, keep) {
        Ok(()) => return,
        Err(update::RestartError::Failed(why)) => why,
        // (another update put a different program there meanwhile: that one runs, nothing is
        // rolled back or refused)
        Err(update::RestartError::Changed(why)) => {
            log::warn!("{}", axross_notepad_core::esc(&why));
            if start(&installed.path, &update::RESTART_ARGS, keep).is_err()
                && let Err(e) = start(&installed.previous, &update::RESTART_ARGS, keep)
            {
                eprintln!("{}: {e}", installed.previous.display());
            }
            return;
        }
    };
    log::error!("the new version did not start: {}", axross_notepad_core::esc(&why));
    let program = match update::roll_back(installed) {
        Ok(()) => &installed.path,
        Err(e) => {
            log::error!("the old program could not be put back: {}", axross_notepad_core::esc(&e));
            eprintln!(
                "{}",
                t!(
                    "update.not_rolled_back",
                    why = why.as_str(),
                    reason = e.as_str(),
                    path = installed.previous.display().to_string()
                )
            );
            &installed.previous
        }
    };
    if let Err(e) = start_old(program, keep) {
        eprintln!("{}: {e}", program.display());
    }
}

fn start_old(program: &Path, keep: &[OsString]) -> std::io::Result<()> {
    let [waits] = update::RESTART_ARGS;
    start(program, &[waits, ROLLED_BACK], keep)
}

fn start(program: &Path, args: &[&str], keep: &[OsString]) -> std::io::Result<()> {
    Command::new(program)
        .args(args)
        .args(keep)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

/// A start that found the one before never drew its window: the old program (back in place) runs
/// instead of this one, with what this one was given.
pub fn run_previous_instead(old: &Path, given: &[OsString]) -> ! {
    let mut command = Command::new(old);
    command.args(given).arg(ROLLED_BACK);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let e = command.exec();
        eprintln!("{}: {e}", old.display());
        std::process::exit(1);
    }
    #[cfg(not(unix))]
    std::process::exit(command.status().ok().and_then(|s| s.code()).unwrap_or(1));
}
