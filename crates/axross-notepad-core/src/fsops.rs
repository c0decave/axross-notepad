//! The file-system calls the window needs before it can show a file, behind a trait so that a
//! test can put a mount that never answers (a dead NFS/SMB/sshfs share) in their place. Every
//! call of this trait is made from a worker thread, never from the window's.

use std::io;
use std::path::{Path, PathBuf};

use crate::encoding::Encoding;
use crate::loader::{self, Loaded, Progress, Stamp};

pub trait FsOps: Send + Sync {
    fn canonicalize(&self, p: &Path) -> io::Result<PathBuf>;
    fn len(&self, p: &Path) -> io::Result<u64>;
    /// Can the file be shown byte for byte (not UTF-16)?
    fn ascii_compatible(&self, p: &Path) -> bool;
    fn load(&self, p: &Path, force: Option<Encoding>, progress: &Progress) -> io::Result<Loaded>;
    fn stamp(&self, p: &Path) -> io::Result<Stamp>;

    /// `None`: not a folder. `Some`: a folder, and whether it can be listed (`Err`: why not).
    /// Only reads.
    fn folder(&self, p: &Path) -> Option<io::Result<()>> {
        std::fs::metadata(p).is_ok_and(|m| m.is_dir()).then(|| std::fs::read_dir(p).map(drop))
    }
}

pub struct RealFs;

impl FsOps for RealFs {
    fn canonicalize(&self, p: &Path) -> io::Result<PathBuf> {
        std::fs::canonicalize(p)
    }
    fn len(&self, p: &Path) -> io::Result<u64> {
        std::fs::metadata(p).map(|m| m.len())
    }
    fn ascii_compatible(&self, p: &Path) -> bool {
        use std::io::Read;
        let mut b = [0u8; 4];
        let n = loader::open_regular(p).and_then(|(mut f, _)| f.read(&mut b)).unwrap_or(0);
        !(b[..n].starts_with(&[0xFF, 0xFE]) || b[..n].starts_with(&[0xFE, 0xFF]))
    }
    fn load(&self, p: &Path, force: Option<Encoding>, progress: &Progress) -> io::Result<Loaded> {
        loader::load(p, force, progress)
    }
    fn stamp(&self, p: &Path) -> io::Result<Stamp> {
        Stamp::of(p)
    }
}
