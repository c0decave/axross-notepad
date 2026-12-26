//! Text encodings and line endings: detection, streaming decode, encode.
//!
//! Inside the editor all text is Unicode with `\n` line breaks only. The
//! file's encoding and line-ending style are metadata kept next to the text
//! and applied again on save.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum EncKind {
    Utf8,
    Utf16Le,
    Utf16Be,
    /// ISO-8859-1: every byte is the code point of the same number.
    Latin1,
    Windows1252,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Encoding {
    pub kind: EncKind,
    /// A byte-order mark is written (and was read).
    pub bom: bool,
}

impl Encoding {
    pub const UTF8: Encoding = Encoding { kind: EncKind::Utf8, bom: false };
    pub const UTF8_BOM: Encoding = Encoding { kind: EncKind::Utf8, bom: true };
    pub const UTF16LE: Encoding = Encoding { kind: EncKind::Utf16Le, bom: true };
    pub const UTF16BE: Encoding = Encoding { kind: EncKind::Utf16Be, bom: true };
    pub const LATIN1: Encoding = Encoding { kind: EncKind::Latin1, bom: false };
    pub const WIN1252: Encoding = Encoding { kind: EncKind::Windows1252, bom: false };

    /// The encodings the status bar offers.
    pub const ALL: [Encoding; 6] =
        [Encoding::UTF8, Encoding::UTF8_BOM, Encoding::UTF16LE, Encoding::UTF16BE, Encoding::WIN1252, Encoding::LATIN1];

    pub fn label(&self) -> &'static str {
        match (self.kind, self.bom) {
            (EncKind::Utf8, false) => "UTF-8",
            (EncKind::Utf8, true) => "UTF-8 BOM",
            (EncKind::Utf16Le, true) => "UTF-16 LE BOM",
            (EncKind::Utf16Le, false) => "UTF-16 LE",
            (EncKind::Utf16Be, true) => "UTF-16 BE BOM",
            (EncKind::Utf16Be, false) => "UTF-16 BE",
            (EncKind::Latin1, _) => "ISO-8859-1",
            (EncKind::Windows1252, _) => "Windows-1252",
        }
    }

    /// The bytes written before the text.
    pub fn bom_bytes(&self) -> &'static [u8] {
        match (self.kind, self.bom) {
            (EncKind::Utf8, true) => &[0xEF, 0xBB, 0xBF],
            (EncKind::Utf16Le, true) => &[0xFF, 0xFE],
            (EncKind::Utf16Be, true) => &[0xFE, 0xFF],
            _ => &[],
        }
    }

    /// Bytes a large-file viewer can read as they are (ASCII-compatible).
    pub fn ascii_compatible(&self) -> bool {
        !matches!(self.kind, EncKind::Utf16Le | EncKind::Utf16Be)
    }
}

/// What the first bytes of a file say.
pub fn detect(sample: &[u8], at_eof: bool) -> Encoding {
    if sample.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Encoding::UTF8_BOM;
    }
    if sample.starts_with(&[0xFF, 0xFE]) {
        return Encoding::UTF16LE;
    }
    if sample.starts_with(&[0xFE, 0xFF]) {
        return Encoding::UTF16BE;
    }
    let nuls = sample.iter().filter(|&&b| b == 0).count();
    if nuls == 0 {
        return if utf8_ok(sample, at_eof) { Encoding::UTF8 } else { Encoding::WIN1252 };
    }
    // UTF-16 without a mark: ASCII-heavy text has a NUL in every other byte.
    if sample.len() >= 4 {
        let (mut even, mut odd) = (0usize, 0usize);
        for (i, &b) in sample.iter().enumerate() {
            if b == 0 {
                if i % 2 == 0 { even += 1 } else { odd += 1 }
            }
        }
        let half = sample.len() / 2;
        if odd * 10 >= half * 3 && even * 20 < half {
            return Encoding { kind: EncKind::Utf16Le, bom: false };
        }
        if even * 10 >= half * 3 && odd * 20 < half {
            return Encoding { kind: EncKind::Utf16Be, bom: false };
        }
    }
    // NULs in anything else: a binary file. Show it byte for byte.
    Encoding::LATIN1
}

/// A sample with NULs that is not UTF-16: most likely a binary file.
pub fn looks_binary(sample: &[u8], enc: Encoding) -> bool {
    enc.ascii_compatible() && sample.contains(&0)
}

fn utf8_ok(b: &[u8], at_eof: bool) -> bool {
    match std::str::from_utf8(b) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && !at_eof,
    }
}

/// Streaming decoder: bytes in, `String` out; `Err` on bytes that are not valid in the encoding.
pub struct Decoder {
    kind: EncKind,
    dec: Option<encoding_rs::Decoder>,
    first: bool,
    bom: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Malformed;

impl Decoder {
    pub fn new(enc: Encoding) -> Decoder {
        let e = match enc.kind {
            EncKind::Utf8 => Some(encoding_rs::UTF_8),
            EncKind::Utf16Le => Some(encoding_rs::UTF_16LE),
            EncKind::Utf16Be => Some(encoding_rs::UTF_16BE),
            EncKind::Windows1252 => Some(encoding_rs::WINDOWS_1252),
            EncKind::Latin1 => None,
        };
        Decoder { kind: enc.kind, dec: e.map(|e| e.new_decoder_without_bom_handling()), first: true, bom: enc.bom }
    }

    /// Decode `src` (the next piece of the file), appending to `out`.
    pub fn decode(&mut self, mut src: &[u8], last: bool, out: &mut String) -> Result<(), Malformed> {
        if self.first && !src.is_empty() {
            self.first = false;
            if self.bom {
                let n = Encoding { kind: self.kind, bom: true }.bom_bytes().len();
                if src.len() >= n && src.starts_with(Encoding { kind: self.kind, bom: true }.bom_bytes()) {
                    src = &src[n..];
                }
            }
        }
        let Some(dec) = self.dec.as_mut() else {
            out.reserve(src.len());
            out.extend(src.iter().map(|&b| b as char));
            return Ok(());
        };
        out.reserve(dec.max_utf8_buffer_length_without_replacement(src.len()).unwrap_or(src.len() * 3));
        let mut rest = src;
        loop {
            let (res, read) = dec.decode_to_string_without_replacement(rest, out, last);
            rest = &rest[read..];
            match res {
                encoding_rs::DecoderResult::InputEmpty => return Ok(()),
                encoding_rs::DecoderResult::OutputFull => out.reserve(rest.len() * 3 + 16),
                encoding_rs::DecoderResult::Malformed(..) => return Err(Malformed),
            }
        }
    }
}

/// `text` (with the line ending already applied) as bytes; `Err(c)` names the
/// first character the encoding cannot hold. `out` gets no BOM.
pub fn encode_chunk(enc: Encoding, text: &str, out: &mut Vec<u8>) -> Result<(), char> {
    match enc.kind {
        EncKind::Utf8 => out.extend_from_slice(text.as_bytes()),
        EncKind::Utf16Le => text.encode_utf16().for_each(|u| out.extend_from_slice(&u.to_le_bytes())),
        EncKind::Utf16Be => text.encode_utf16().for_each(|u| out.extend_from_slice(&u.to_be_bytes())),
        EncKind::Latin1 => {
            for c in text.chars() {
                if (c as u32) > 0xFF {
                    return Err(c);
                }
                out.push(c as u32 as u8);
            }
        }
        EncKind::Windows1252 => {
            let (bytes, _, bad) = encoding_rs::WINDOWS_1252.encode(text);
            if bad {
                // find which one, for the message
                let c = text
                    .chars()
                    .find(|c| {
                        let mut b = [0u8; 4];
                        encoding_rs::WINDOWS_1252.encode(c.encode_utf8(&mut b)).2
                    })
                    .unwrap_or('?');
                return Err(c);
            }
            out.extend_from_slice(&bytes);
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
    Cr,
}

impl LineEnding {
    pub const ALL: [LineEnding; 3] = [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr];
    pub fn label(&self) -> &'static str {
        match self {
            LineEnding::Lf => "LF",
            LineEnding::CrLf => "CRLF",
            LineEnding::Cr => "CR",
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
            LineEnding::Cr => "\r",
        }
    }
}

/// Counts of each style while text streams through [`EolNormalizer`].
#[derive(Clone, Copy, Default, Debug)]
pub struct EolCounts {
    pub lf: u64,
    pub crlf: u64,
    pub cr: u64,
}

impl EolCounts {
    pub fn dominant(&self) -> LineEnding {
        if self.crlf > self.lf && self.crlf >= self.cr {
            LineEnding::CrLf
        } else if self.cr > self.lf && self.cr > self.crlf {
            LineEnding::Cr
        } else {
            LineEnding::Lf
        }
    }
    pub fn mixed(&self) -> bool {
        [self.lf, self.crlf, self.cr].iter().filter(|&&n| n > 0).count() > 1
    }
}

/// Turns CRLF and lone CR into `\n` across pieces (a CR at the end of one piece
/// and the LF at the start of the next are one CRLF).
#[derive(Default)]
pub struct EolNormalizer {
    pending_cr: bool,
    pub counts: EolCounts,
}

impl EolNormalizer {
    pub fn push(&mut self, s: &str, out: &mut String) {
        if !self.pending_cr && !s.contains('\r') {
            self.counts.lf += s.bytes().filter(|&b| b == b'\n').count() as u64;
            out.push_str(s);
            return;
        }
        for c in s.chars() {
            if self.pending_cr {
                self.pending_cr = false;
                out.push('\n');
                if c == '\n' {
                    self.counts.crlf += 1;
                    continue;
                }
                self.counts.cr += 1;
            }
            match c {
                '\r' => self.pending_cr = true,
                '\n' => {
                    self.counts.lf += 1;
                    out.push('\n')
                }
                c => out.push(c),
            }
        }
    }
    /// Count the line endings of `s` without changing anything (the raw reading of a file).
    pub fn count_only(&mut self, s: &str) {
        for c in s.chars() {
            if self.pending_cr {
                self.pending_cr = false;
                if c == '\n' {
                    self.counts.crlf += 1;
                    continue;
                }
                self.counts.cr += 1;
            }
            match c {
                '\r' => self.pending_cr = true,
                '\n' => self.counts.lf += 1,
                _ => {}
            }
        }
    }

    pub fn finish(&mut self, out: &mut String) {
        if self.pending_cr {
            self.pending_cr = false;
            self.counts.cr += 1;
            out.push('\n');
        }
    }
}

/// `\n` text in `eol` style.
pub fn apply_eol<'a>(s: &'a str, eol: LineEnding) -> std::borrow::Cow<'a, str> {
    match eol {
        LineEnding::Lf => s.into(),
        LineEnding::CrLf => s.replace('\n', "\r\n").into(),
        LineEnding::Cr => s.replace('\n', "\r").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(enc: Encoding, text: &str) {
        let mut bytes = enc.bom_bytes().to_vec();
        encode_chunk(enc, text, &mut bytes).unwrap();
        assert!(detect(&bytes, true).kind == enc.kind || !enc.bom, "{enc:?}");
        let mut d = Decoder::new(enc);
        let mut out = String::new();
        // feed in awkward 3-byte pieces: sequences split across calls
        let n = bytes.len();
        for (i, c) in bytes.chunks(3).enumerate() {
            d.decode(c, (i + 1) * 3 >= n, &mut out).unwrap();
        }
        assert_eq!(out, text, "{enc:?}");
    }

    #[test]
    fn roundtrips() {
        roundtrip(Encoding::UTF8, "héllo wörld € 𝄞 日本語\nline2");
        roundtrip(Encoding::UTF8_BOM, "héllo € 𝄞");
        roundtrip(Encoding::UTF16LE, "héllo wörld € 𝄞 日本語\nx");
        roundtrip(Encoding::UTF16BE, "héllo wörld € 𝄞 日本語\nx");
        roundtrip(Encoding::WIN1252, "caf\u{e9} \u{20ac} \u{201c}q\u{201d} \u{2122}");
        roundtrip(Encoding::LATIN1, "caf\u{e9} \u{ff}\u{a0}");
    }

    #[test]
    fn unmappable_is_an_error() {
        let mut v = vec![];
        assert_eq!(encode_chunk(Encoding::LATIN1, "a€", &mut v), Err('€'));
        assert_eq!(encode_chunk(Encoding::WIN1252, "a日", &mut v), Err('日'));
    }

    #[test]
    fn detection() {
        assert_eq!(detect(b"plain ascii", true), Encoding::UTF8);
        assert_eq!(detect("h\u{e9}llo".as_bytes(), true), Encoding::UTF8);
        assert_eq!(detect(b"caf\xe9 au lait", true), Encoding::WIN1252);
        assert_eq!(detect(b"\xef\xbb\xbfabc", true), Encoding::UTF8_BOM);
        assert_eq!(detect(&[0xff, 0xfe, b'a', 0], true), Encoding::UTF16LE);
        let le: Vec<u8> = "hello world".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(detect(&le, true).kind, EncKind::Utf16Le);
        let be: Vec<u8> = "hello world".encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        assert_eq!(detect(&be, true).kind, EncKind::Utf16Be);
        // a UTF-8 sequence cut by the end of the sample is fine unless it is the end of the file
        let cut = &"€".as_bytes()[..2];
        assert_eq!(detect(cut, false), Encoding::UTF8);
        assert_eq!(detect(cut, true), Encoding::WIN1252);
    }

    #[test]
    fn eol_across_pieces() {
        let mut n = EolNormalizer::default();
        let mut out = String::new();
        n.push("a\r", &mut out);
        n.push("\nb\rc\nd\r", &mut out);
        n.finish(&mut out);
        assert_eq!(out, "a\nb\nc\nd\n");
        assert_eq!((n.counts.crlf, n.counts.cr, n.counts.lf), (1, 2, 1));
        assert!(n.counts.mixed());
        assert_eq!(apply_eol("a\nb", LineEnding::CrLf), "a\r\nb");
    }
}
