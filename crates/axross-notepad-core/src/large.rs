//! Files too big to hold as text: read-only access by byte offset. A
//! background thread counts the lines and keeps the offset of every
//! `STEP`-th line (a sparse index: ~1 MB for a 10 GB file of 80-byte lines);
//! the window asks for the lines it shows and reads only those. Nothing here
//! ever reads more than a block at a time, so a window thread can call it.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const STEP: u64 = 256;
const SCAN_BLOCK: usize = 8 << 20;
/// Longest line shown (bytes); the rest is cut off with a marker.
pub const MAX_LINE: usize = 16 * 1024;

#[cfg(unix)]
fn read_at(f: &File, buf: &mut [u8], off: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(f, buf, off)
}
#[cfg(windows)]
fn read_at(f: &File, buf: &mut [u8], off: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(f, buf, off)
}

struct Index {
    /// `checkpoints[k]` = offset of the start of line `k * STEP`.
    checkpoints: Mutex<Vec<u64>>,
    /// Newlines counted so far.
    newlines: AtomicU64,
    scanned: AtomicU64,
    done: AtomicBool,
    cancel: AtomicBool,
    /// The file does not end with a newline: the last line is open.
    open_last_line: AtomicBool,
}

pub struct LargeFile {
    pub path: PathBuf,
    file: Arc<File>,
    pub len: u64,
    /// The file as it was when it was opened (to notice a change on disk).
    pub stamp: Option<crate::loader::Stamp>,
    index: Arc<Index>,
}

impl Drop for LargeFile {
    fn drop(&mut self) {
        self.index.cancel.store(true, Ordering::Relaxed);
    }
}

impl LargeFile {
    /// Open and start the line count on a thread of its own; returns at once.
    pub fn open(path: &Path) -> io::Result<LargeFile> {
        let file = Arc::new(File::open(path)?);
        let meta = file.metadata()?;
        let len = meta.len();
        let stamp = Some(crate::loader::Stamp::from_meta(&meta));
        let index = Arc::new(Index {
            checkpoints: Mutex::new(vec![0]),
            newlines: AtomicU64::new(0),
            scanned: AtomicU64::new(0),
            done: AtomicBool::new(len == 0),
            cancel: AtomicBool::new(false),
            open_last_line: AtomicBool::new(false),
        });
        let (f2, i2) = (file.clone(), index.clone());
        std::thread::Builder::new().name("axn-large-index".into()).spawn(move || scan(&f2, len, &i2)).ok();
        Ok(LargeFile { path: path.to_path_buf(), file, len, stamp, index })
    }

    pub fn indexed_fraction(&self) -> f32 {
        if self.len == 0 { 1.0 } else { self.index.scanned.load(Ordering::Relaxed) as f32 / self.len as f32 }
    }

    pub fn index_done(&self) -> bool {
        self.index.done.load(Ordering::Acquire)
    }

    /// Lines known so far (all of them once the index is done).
    pub fn line_count(&self) -> u64 {
        let nl = self.index.newlines.load(Ordering::Acquire);
        if self.index_done() && !self.index.open_last_line.load(Ordering::Relaxed) { nl.max(1) } else { nl + 1 }
    }

    fn checkpoint_for(&self, line: u64) -> (u64, u64) {
        let cps = self.index.checkpoints.lock().unwrap();
        let k = ((line / STEP) as usize).min(cps.len() - 1);
        (k as u64 * STEP, cps[k])
    }

    /// `count` lines from `first`: (text with a cut-off marker if it was long). Fewer at the end.
    pub fn read_lines(&self, first: u64, count: usize) -> io::Result<Vec<String>> {
        let (mut line, mut off) = self.checkpoint_for(first);
        let mut out = Vec::with_capacity(count);
        let mut buf = vec![0u8; 256 * 1024];
        let mut cur: Vec<u8> = vec![];
        let mut cut = false;
        'outer: while off < self.len && out.len() < count {
            let n = read_at(&self.file, &mut buf, off)?;
            if n == 0 {
                break;
            }
            let mut pos = 0;
            while pos < n {
                match memchr::memchr(b'\n', &buf[pos..n]) {
                    Some(i) => {
                        push_part(&mut cur, &buf[pos..pos + i], &mut cut);
                        if line >= first {
                            out.push(finish_line(&mut cur, &mut cut));
                            if out.len() >= count {
                                break 'outer;
                            }
                        } else {
                            cur.clear();
                            cut = false;
                        }
                        line += 1;
                        pos += i + 1;
                    }
                    None => {
                        if line >= first {
                            push_part(&mut cur, &buf[pos..n], &mut cut);
                        }
                        pos = n;
                    }
                }
            }
            off += n as u64;
        }
        if out.len() < count && off >= self.len && line >= first && !cur.is_empty() {
            out.push(finish_line(&mut cur, &mut cut));
        }
        Ok(out)
    }

    /// The line a byte offset is on.
    pub fn line_of_offset(&self, offset: u64) -> io::Result<u64> {
        let (k, base) = {
            let cps = self.index.checkpoints.lock().unwrap();
            let i = cps.partition_point(|&o| o <= offset).saturating_sub(1);
            (i as u64 * STEP, cps[i])
        };
        let mut line = k;
        let mut off = base;
        let mut buf = vec![0u8; 256 * 1024];
        while off < offset {
            let want = ((offset - off) as usize).min(buf.len());
            let n = read_at(&self.file, &mut buf[..want], off)?;
            if n == 0 {
                break;
            }
            line += memchr::memchr_iter(b'\n', &buf[..n]).count() as u64;
            off += n as u64;
        }
        Ok(line)
    }

    /// Byte offset of the start of `line` (clamped to what is indexed).
    pub fn offset_of_line(&self, line: u64) -> io::Result<u64> {
        let (mut l, mut off) = self.checkpoint_for(line);
        let mut buf = vec![0u8; 256 * 1024];
        while l < line && off < self.len {
            let n = read_at(&self.file, &mut buf, off)?;
            if n == 0 {
                break;
            }
            let mut pos = 0;
            while let Some(i) = memchr::memchr(b'\n', &buf[pos..n]) {
                l += 1;
                pos += i + 1;
                if l == line {
                    return Ok(off + pos as u64);
                }
            }
            off += n as u64;
        }
        Ok(off.min(self.len))
    }

    /// First match of `re` at or after byte `from`, reading block by block (a
    /// match that crosses a block edge is found only if it lies in one line).
    /// `Ok(None)`: no match; `Err(Interrupted)`: cancelled.
    pub fn find(
        &self,
        re: &regex::bytes::Regex,
        from: u64,
        cancel: &AtomicBool,
        progress: &AtomicU64,
    ) -> io::Result<Option<(u64, u64)>> {
        let mut off = from.min(self.len);
        // start on a line start: a pattern with ^ must see the whole line
        let mut carry: Vec<u8> = vec![];
        let mut carry_off = off;
        let mut block = vec![0u8; SCAN_BLOCK];
        // back up to the start of the line `from` is in
        if off > 0 {
            let back = (64u64 * 1024).min(off);
            let mut b = vec![0u8; back as usize];
            let n = read_at(&self.file, &mut b, off - back)?;
            if let Some(i) = memchr::memrchr(b'\n', &b[..n]) {
                carry_off = off - back + i as u64 + 1;
                carry = b[i + 1..n].to_vec();
            } else if off - back == 0 {
                carry_off = 0;
                carry = b[..n].to_vec();
            }
        }
        let skip_to = from;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
            }
            let n = read_at(&self.file, &mut block, off)?;
            let eof = n == 0 || off + n as u64 >= self.len;
            let mut buf = std::mem::take(&mut carry);
            buf.extend_from_slice(&block[..n]);
            off += n as u64;
            let main_end = if eof { buf.len() } else { memchr::memrchr(b'\n', &buf).map(|i| i + 1).unwrap_or(0) };
            if main_end > 0 || eof {
                let hay = &buf[..main_end];
                let mut at = (skip_to.saturating_sub(carry_off)) as usize;
                at = at.min(hay.len());
                if let Some(m) = re.find_at(hay, at)
                    && m.start() as u64 + carry_off >= skip_to
                {
                    return Ok(Some((carry_off + m.start() as u64, carry_off + m.end() as u64)));
                }
                carry_off += main_end as u64;
                carry = buf[main_end..].to_vec();
            } else {
                carry = buf;
                if carry.len() > 256 << 20 {
                    // a "line" without a break for 256 MB: search it as it is
                    carry.clear();
                    carry_off = off;
                }
            }
            progress.store(off, Ordering::Relaxed);
            if eof {
                return Ok(None);
            }
        }
    }
}

fn push_part(cur: &mut Vec<u8>, part: &[u8], cut: &mut bool) {
    if cur.len() < MAX_LINE {
        let room = MAX_LINE - cur.len();
        cur.extend_from_slice(&part[..part.len().min(room)]);
        if part.len() > room {
            *cut = true;
        }
    } else if !part.is_empty() {
        *cut = true;
    }
}

fn finish_line(cur: &mut Vec<u8>, cut: &mut bool) -> String {
    if cur.last() == Some(&b'\r') {
        cur.pop();
    }
    let mut s = String::from_utf8_lossy(cur).into_owned();
    if *cut {
        s.push_str(" \u{2026} [line cut]");
    }
    cur.clear();
    *cut = false;
    s
}

fn scan(f: &File, len: u64, ix: &Index) {
    let mut buf = vec![0u8; SCAN_BLOCK];
    let mut off = 0u64;
    let mut nl = 0u64;
    let mut last = 0u8;
    let mut cps: Vec<u64> = vec![];
    while off < len {
        if ix.cancel.load(Ordering::Relaxed) {
            return;
        }
        let n = match read_at(f, &mut buf, off) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for i in memchr::memchr_iter(b'\n', &buf[..n]) {
            nl += 1;
            if nl.is_multiple_of(STEP) {
                cps.push(off + i as u64 + 1);
            }
        }
        last = buf[n - 1];
        off += n as u64;
        if !cps.is_empty() {
            ix.checkpoints.lock().unwrap().append(&mut cps);
        }
        ix.newlines.store(nl, Ordering::Release);
        ix.scanned.store(off, Ordering::Relaxed);
    }
    ix.open_last_line.store(len > 0 && last != b'\n', Ordering::Relaxed);
    ix.scanned.store(len, Ordering::Relaxed);
    ix.done.store(true, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait(lf: &LargeFile) {
        let t = Instant::now();
        while !lf.index_done() {
            assert!(t.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn the_stamp_of_the_opened_file_notices_a_change() {
        // review D12: the read-only view must be able to say the file changed
        let (p, _) = sample(10);
        let lf = LargeFile::open(&p).unwrap();
        assert_eq!(lf.stamp, crate::loader::Stamp::of(&p).ok());
        std::fs::write(&p, "something else entirely\n").unwrap();
        assert_ne!(lf.stamp, crate::loader::Stamp::of(&p).ok());
        let _ = std::fs::remove_file(&p);
    }

    fn sample(n: usize) -> (PathBuf, Vec<String>) {
        let p = std::env::temp_dir().join(format!("axn-large-{}-{n}.txt", std::process::id()));
        let lines: Vec<String> = (0..n).map(|i| format!("line {i} {}", "x".repeat(i % 37))).collect();
        std::fs::write(&p, lines.join("\n")).unwrap();
        (p, lines)
    }

    #[test]
    fn lines_and_offsets_agree_with_the_text() {
        let (p, lines) = sample(5000);
        let lf = LargeFile::open(&p).unwrap();
        wait(&lf);
        assert_eq!(lf.line_count(), 5000);
        for first in [0usize, 1, 255, 256, 257, 1000, 4990] {
            let got = lf.read_lines(first as u64, 20).unwrap();
            let want: Vec<_> = lines[first..(first + 20).min(5000)].to_vec();
            assert_eq!(got, want, "from {first}");
        }
        let off = lf.offset_of_line(3000).unwrap();
        assert_eq!(lf.line_of_offset(off).unwrap(), 3000);
        assert_eq!(lf.line_of_offset(off + 3).unwrap(), 3000);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn find_walks_blocks_and_cancels() {
        let (p, _) = sample(20000);
        let lf = LargeFile::open(&p).unwrap();
        wait(&lf);
        let re = regex::bytes::Regex::new(r"(?m)^line 12345 ").unwrap();
        let c = AtomicBool::new(false);
        let pr = AtomicU64::new(0);
        let (s, e) = lf.find(&re, 0, &c, &pr).unwrap().unwrap();
        assert_eq!(lf.line_of_offset(s).unwrap(), 12345);
        assert_eq!(e - s, "line 12345 ".len() as u64);
        let none = regex::bytes::Regex::new("zzz-not-there").unwrap();
        assert!(lf.find(&none, 0, &c, &pr).unwrap().is_none());
        c.store(true, Ordering::Relaxed);
        assert_eq!(lf.find(&re, 0, &c, &pr).unwrap_err().kind(), io::ErrorKind::Interrupted);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_huge_single_line_is_cut_not_loaded() {
        let p = std::env::temp_dir().join(format!("axn-large-long-{}.txt", std::process::id()));
        std::fs::write(&p, vec![b'a'; 3 << 20]).unwrap();
        let lf = LargeFile::open(&p).unwrap();
        wait(&lf);
        let l = lf.read_lines(0, 1).unwrap();
        assert!(l[0].len() < MAX_LINE + 64 && l[0].ends_with("[line cut]"));
        let _ = std::fs::remove_file(&p);
    }
}
