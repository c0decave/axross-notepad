//! The few calls the standard library does not have (the only `unsafe` of the core crate).
#![allow(unsafe_code)]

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

#[cfg(not(unix))]
pub fn copy_owner(_f: &File, _uid: u32, _gid: u32) {}

/// No core dumps (they would hold the text) and a bound on the address space.
pub fn limit_this_process(address_space: u64) {
    #[cfg(unix)]
    // SAFETY: setrlimit with valid structs; nothing is kept.
    unsafe {
        let zero = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        libc::setrlimit(libc::RLIMIT_CORE, &zero);
        let lim = libc::rlimit { rlim_cur: address_space as libc::rlim_t, rlim_max: address_space as libc::rlim_t };
        libc::setrlimit(libc::RLIMIT_AS, &lim);
    }
    #[cfg(not(unix))]
    let _ = address_space;
}
