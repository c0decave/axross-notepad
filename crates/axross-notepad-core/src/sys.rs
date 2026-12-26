//! The few calls the standard library does not have (the only `unsafe` of the core crate).
#![allow(unsafe_code)]

#[cfg(unix)]
use std::fs::File;

/// Give `f` the owner and group of the file it replaces (best effort: only root may change the
/// owner; a group is only taken if the user is in it).
#[cfg(unix)]
pub fn copy_owner(f: &File, uid: u32, gid: u32) {
    use std::os::fd::AsRawFd;
    // SAFETY: fchown on a file descriptor we own; the result is only advisory.
    unsafe {
        let _ = libc::fchown(f.as_raw_fd(), uid, gid);
    }
}

/// The user id this process runs as.
#[cfg(unix)]
pub fn effective_uid() -> u32 {
    // SAFETY: geteuid has no arguments and cannot fail.
    unsafe { libc::geteuid() }
}

/// No core dumps (they would hold the text) and a bound on the memory of the process.
///
/// Linux and the BSDs: `RLIMIT_AS`. macOS ignores `RLIMIT_AS` (and mostly `RLIMIT_DATA`), so a
/// watchdog thread ends the process when its peak resident size passes the limit. Windows: a job
/// object with a per-process memory limit.
pub fn limit_this_process(address_space: u64) {
    #[cfg(unix)]
    // SAFETY: setrlimit with valid structs; nothing is kept.
    unsafe {
        let zero = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        libc::setrlimit(libc::RLIMIT_CORE, &zero);
        let lim = libc::rlimit { rlim_cur: address_space as libc::rlim_t, rlim_max: address_space as libc::rlim_t };
        #[cfg(not(target_os = "macos"))]
        libc::setrlimit(libc::RLIMIT_AS, &lim);
        #[cfg(target_os = "macos")]
        libc::setrlimit(libc::RLIMIT_DATA, &lim);
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    start_rss_watchdog(address_space);
    #[cfg(windows)]
    windows_job_limit(address_space);
    #[cfg(not(any(unix, windows)))]
    let _ = address_space;
}

/// The most resident memory this process has used, in bytes (None where it cannot be told).
#[cfg(unix)]
#[cfg_attr(not(any(target_os = "macos", target_os = "ios", test)), allow(dead_code))]
pub fn peak_rss_bytes() -> Option<u64> {
    // SAFETY: getrusage fills a zeroed struct we own.
    let ru = unsafe {
        let mut ru: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut ru) != 0 {
            return None;
        }
        ru
    };
    let n = ru.ru_maxrss.max(0) as u64;
    // (macOS counts bytes, the others kilobytes)
    Some(if cfg!(any(target_os = "macos", target_os = "ios")) { n } else { n * 1024 })
}

/// True when `peak` is over the limit (the watchdog's rule).
#[cfg_attr(not(any(target_os = "macos", target_os = "ios", test)), allow(dead_code))]
pub fn over_limit(peak: Option<u64>, limit: u64) -> bool {
    peak.is_some_and(|p| p > limit)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn start_rss_watchdog(limit: u64) {
    let _ = std::thread::Builder::new().name("axn-rss-watchdog".into()).spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if over_limit(peak_rss_bytes(), limit) {
                // (the editor sees the helper stop and says so; a new one starts on demand)
                std::process::exit(137);
            }
        }
    });
}

/// A helper that is still alive when its parent dies is killed by the kernel (Linux).
pub fn die_with_parent() {
    #[cfg(target_os = "linux")]
    // SAFETY: prctl with a valid option and a signal number; nothing is kept.
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong, 0, 0, 0);
    }
}

#[cfg(windows)]
fn windows_job_limit(limit: u64) {
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: plain Win32 calls with a zeroed, correctly sized struct; the job handle is kept open
    // on purpose (closing the last handle of a job would end the limit's meaning only with kill-on-close).
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        info.ProcessMemoryLimit = limit as usize;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok != 0 {
            AssignProcessToJobObject(job, GetCurrentProcess());
        }
    }
}

/// A Windows GUI program has no console: when it is started from a terminal with a command line
/// option (`--help`, `--version`, `--debug`), attach to the terminal's console and point the
/// standard handles at it, so the text appears there.
#[cfg(windows)]
pub fn attach_parent_console() {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
    };
    // SAFETY: Win32 console calls; the handles opened here live for the rest of the process.
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        for std_handle in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let h = GetStdHandle(std_handle);
            if h.is_null() || h as isize == -1 {
                if let Ok(f) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
                    SetStdHandle(std_handle, f.into_raw_handle());
                }
            }
        }
    }
}

#[cfg(not(windows))]
pub fn attach_parent_console() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_watchdog_rule() {
        assert!(over_limit(Some(5), 4));
        assert!(!over_limit(Some(4), 4));
        assert!(!over_limit(None, 0));
    }

    #[cfg(unix)]
    #[test]
    fn peak_resident_size_is_in_bytes() {
        let v = vec![1u8; 32 << 20];
        let peak = peak_rss_bytes().unwrap();
        assert!((32 << 20..64u64 << 30).contains(&peak), "{peak}");
        drop(v);
    }
}

/// `x` as text with every control character (ESC, newline, ...) written out as an escape, for log
/// lines: a file name or an error that carries one must not forge a line or drive a terminal.
pub fn esc(x: impl std::fmt::Display) -> String {
    x.to_string().chars().map(|c| if c.is_control() { c.escape_default().to_string() } else { c.to_string() }).collect()
}

#[cfg(test)]
mod esc_tests {
    #[test]
    fn control_characters_are_written_out() {
        assert_eq!(super::esc("a\nb\x1b[31m\u{85}c\td"), "a\\nb\\u{1b}[31m\\u{85}c\\td");
        assert_eq!(super::esc(std::path::Path::new("ok é.txt").display()), "ok é.txt");
    }
}
