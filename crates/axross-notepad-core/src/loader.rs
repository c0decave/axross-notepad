//! Reading a file into a rope (chunk by chunk, with progress and cancel, so a
//! caller can run it on a thread while the window stays alive) and writing
//! it back atomically.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use ropey::{Rope, RopeBuilder};

use crate::encoding::{self, Decoder, Encoding, EolNormalizer, LineEnding, apply_eol};

/// What a file looked like when it was read or written: a change means someone else touched it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Stamp {
    pub mtime_ns: u128,
    pub len: u64,
}

impl Stamp {
    pub fn of(path: &Path) -> io::Result<Stamp> {
        let m = fs::metadata(path)?;
        Ok(Stamp::from_meta(&m))
    }
    pub fn from_meta(m: &fs::Metadata) -> Stamp {
        let t = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Stamp { mtime_ns: t, len: m.len() }
    }
}

/// Shared with the thread that works; read by the window.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        let t = self.total.load(Ordering::Relaxed).max(1);
        (self.done.load(Ordering::Relaxed) as f32 / t as f32).clamp(0.0, 1.0)
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

pub struct Loaded {
    pub rope: Rope,
    pub encoding: Encoding,
    pub eol: LineEnding,
    pub mixed_eol: bool,
    pub stamp: Stamp,
    pub binary: bool,
    /// The file was not valid UTF-8 after all: read as Windows-1252.
    pub fell_back: bool,
}

const SAMPLE: usize = 64 * 1024;
const BLOCK: usize = 4 << 20;

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "cancelled")
}

pub fn load(path: &Path, force: Option<Encoding>, progress: &Progress) -> io::Result<Loaded> {
    let mut f = File::open(path)?;
    let meta = f.metadata()?;
    if meta.is_dir() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "is a folder"));
    }
    progress.total.store(meta.len(), Ordering::Relaxed);
    let mut sample = vec![0u8; SAMPLE.min(meta.len() as usize)];
    f.read_exact(&mut sample)?;
    let at_eof = meta.len() as usize <= SAMPLE;
    let detected = encoding::detect(&sample, at_eof);
    let binary = encoding::looks_binary(&sample, detected);
    drop(f);
    let (enc, fell_back_start) = match force {
        Some(e) => (e, false),
        None => (detected, false),
    };
    let _ = fell_back_start;
    match read_all(path, enc, progress) {
        Ok(mut l) => {
            l.binary = binary;
            l.stamp = Stamp::from_meta(&meta);
            Ok(l)
        }
        Err(e)
            if e.kind() == io::ErrorKind::InvalidData
                && force.is_none()
                && enc.kind != encoding::EncKind::Windows1252 =>
        {
            // not what the start of the file promised: bytes that are no text in it
            progress.done.store(0, Ordering::Relaxed);
            let mut l = read_all(path, Encoding::WIN1252, progress)?;
            l.fell_back = true;
            l.binary = binary;
            l.stamp = Stamp::from_meta(&meta);
            Ok(l)
        }
        Err(e) => Err(e),
    }
}

fn read_all(path: &Path, enc: Encoding, progress: &Progress) -> io::Result<Loaded> {
    let mut f = File::open(path)?;
    let mut dec = Decoder::new(enc);
    let mut norm = EolNormalizer::default();
    let mut builder = RopeBuilder::new();
    let mut buf = vec![0u8; BLOCK];
    let mut text = String::new();
    let mut out = String::new();
    loop {
        if progress.cancelled() {
            return Err(cancelled());
        }
        // fill the block (a short read is not the end)
        let mut n = 0;
        while n < buf.len() {
            let r = f.read(&mut buf[n..])?;
            if r == 0 {
                break;
            }
            n += r;
        }
        let last = n < buf.len();
        text.clear();
        dec.decode(&buf[..n], last, &mut text)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, format!("not valid {}", enc.label())))?;
        out.clear();
        norm.push(&text, &mut out);
        if last {
            norm.finish(&mut out);
        }
        builder.append(&out);
        progress.done.fetch_add(n as u64, Ordering::Relaxed);
        if last {
            break;
        }
    }
    Ok(Loaded {
        rope: builder.finish(),
        encoding: enc,
        eol: norm.counts.dominant(),
        mixed_eol: norm.counts.mixed(),
        stamp: Stamp::default(),
        binary: false,
        fell_back: false,
    })
}

/// Write `rope` to `path`: to a temporary file beside it, synced, then renamed over it
/// (a crash or a full disk never leaves a half-written file). A symlink is written through.
pub fn save(rope: &Rope, path: &Path, enc: Encoding, eol: LineEnding, progress: &Progress) -> io::Result<Stamp> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = target.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let tmp = dir.join(format!(".{name}.axn-{}.tmp", std::process::id()));
    progress.total.store(rope.len_bytes() as u64, Ordering::Relaxed);
    progress.done.store(0, Ordering::Relaxed);
    let write = |w: &mut dyn Write| -> io::Result<()> {
        w.write_all(enc.bom_bytes())?;
        let mut bytes = Vec::with_capacity(1 << 16);
        for chunk in rope.chunks() {
            if progress.cancelled() {
                return Err(cancelled());
            }
            bytes.clear();
            encoding::encode_chunk(enc, &apply_eol(chunk, eol), &mut bytes).map_err(|c| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("the character {c:?} cannot be saved as {}", enc.label()),
                )
            })?;
            w.write_all(&bytes)?;
            progress.done.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        }
        Ok(())
    };
    let existing = fs::metadata(&target).ok();
    let res = (|| -> io::Result<()> {
        let f = File::create(&tmp)?;
        if let Some(m) = &existing {
            let _ = fs::set_permissions(&tmp, m.permissions());
        }
        let mut w = io::BufWriter::with_capacity(1 << 20, f);
        write(&mut w)?;
        w.flush()?;
        w.get_ref().sync_all()?;
        drop(w);
        fs::rename(&tmp, &target)
    })();
    match res {
        Ok(()) => {}
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            // a folder we may not write into, a file we may: write in place
            if e.kind() == io::ErrorKind::PermissionDenied && existing.is_some() {
                let f = fs::OpenOptions::new().write(true).truncate(true).open(&target)?;
                let mut w = io::BufWriter::new(f);
                write(&mut w)?;
                w.flush()?;
                w.get_ref().sync_all()?;
            } else {
                return Err(e);
            }
        }
    }
    Stamp::of(&target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("axn-test-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn load_save_roundtrip_every_encoding_and_eol() {
        let d = tmpdir("rt");
        let text = "héllo\nwörld €\n\nlast line";
        for enc in [Encoding::UTF8, Encoding::UTF8_BOM, Encoding::UTF16LE, Encoding::UTF16BE] {
            for eol in LineEnding::ALL {
                let p = d.join("f.txt");
                let pr = Progress::default();
                save(&Rope::from_str(text), &p, enc, eol, &pr).unwrap();
                let l = load(&p, None, &pr).unwrap();
                assert_eq!(l.rope.to_string(), text, "{enc:?} {eol:?}");
                assert_eq!(l.eol, eol);
                assert!(!l.mixed_eol);
                assert_eq!(l.encoding.kind, enc.kind);
                // saving what was loaded changes no byte
                let before = fs::read(&p).unwrap();
                save(&l.rope, &p, l.encoding, l.eol, &pr).unwrap();
                assert_eq!(fs::read(&p).unwrap(), before);
            }
        }
        for enc in [Encoding::WIN1252, Encoding::LATIN1] {
            let p = d.join("l.txt");
            let pr = Progress::default();
            save(&Rope::from_str("caf\u{e9}\nna\u{ef}ve"), &p, enc, LineEnding::CrLf, &pr).unwrap();
            let forced = load(&p, Some(enc), &pr).unwrap();
            assert_eq!(forced.rope.to_string(), "caf\u{e9}\nna\u{ef}ve");
            // detected: not valid UTF-8, so Windows-1252
            assert_eq!(load(&p, None, &pr).unwrap().encoding.kind, encoding::EncKind::Windows1252);
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn save_refuses_unmappable_and_keeps_the_old_file() {
        let d = tmpdir("unmap");
        let p = d.join("f.txt");
        fs::write(&p, "old").unwrap();
        let e = save(&Rope::from_str("日本"), &p, Encoding::LATIN1, LineEnding::Lf, &Progress::default()).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&p).unwrap(), "old");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "no temp file left");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn invalid_utf8_late_in_the_file_falls_back() {
        let d = tmpdir("late");
        let p = d.join("f.txt");
        let mut b = vec![b'a'; SAMPLE + 100];
        b.push(0xE9);
        b.extend_from_slice(b"tail");
        fs::write(&p, &b).unwrap();
        let l = load(&p, None, &Progress::default()).unwrap();
        assert!(l.fell_back);
        assert_eq!(l.encoding.kind, encoding::EncKind::Windows1252);
        assert!(l.rope.to_string().ends_with("\u{e9}tail"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn mixed_line_endings_are_reported() {
        let d = tmpdir("mixed");
        let p = d.join("f.txt");
        fs::write(&p, b"a\r\nb\r\nc\nd").unwrap();
        let l = load(&p, None, &Progress::default()).unwrap();
        assert!(l.mixed_eol);
        assert_eq!(l.eol, LineEnding::CrLf);
        assert_eq!(l.rope.to_string(), "a\nb\nc\nd");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn cancel_stops_a_load() {
        let d = tmpdir("cancel");
        let p = d.join("f.txt");
        fs::write(&p, vec![b'x'; 10 << 20]).unwrap();
        let pr = Progress::default();
        pr.cancel.store(true, Ordering::Relaxed);
        assert_eq!(load(&p, None, &pr).err().map(|e| e.kind()), Some(io::ErrorKind::Interrupted));
        let _ = fs::remove_dir_all(&d);
    }
}
