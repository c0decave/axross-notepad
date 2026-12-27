//! What comes in from the clipboard: line endings and control characters.

use std::borrow::Cow;

/// Clipboard text as the document wants it: every line ending (`\r\n`, a lone `\r`, and the
/// Unicode ones that terminal and web sources produce are not touched) becomes `\n`, and control
/// characters other than tab and newline (NUL, escape, bell, the C1 range, DEL) are dropped, since
/// they cannot be shown or saved sensibly. Borrowed when nothing had to change.
pub fn clean_paste(s: &str) -> Cow<'_, str> {
    let clean = s.bytes().all(|b| b >= 0x20 && b != 0x7f || b == b'\t' || b == b'\n')
        && !s.chars().any(|c| ('\u{80}'..='\u{9f}').contains(&c));
    if clean {
        return Cow::Borrowed(s);
    }
    Cow::Owned(PasteCleaner::default().clean(s))
}

/// [`clean_paste`] for a text that comes in pieces (a CR at the end of one piece may be followed
/// by the LF that starts the next).
#[derive(Default)]
pub struct PasteCleaner {
    cr_last: bool,
}

impl PasteCleaner {
    pub fn clean(&mut self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            if std::mem::take(&mut self.cr_last) && c == '\n' {
                continue;
            }
            match c {
                '\r' => {
                    out.push('\n');
                    self.cr_last = true;
                }
                '\t' | '\n' => out.push(c),
                c if c.is_control() => {}
                c => out.push(c),
            }
        }
        out
    }
}

/// `\n` text written with the line ending the document keeps in its text (`\r\n` for a file that
/// was kept as it is).
pub fn with_eol(s: &str, crlf: bool) -> Cow<'_, str> {
    if crlf && s.contains('\n') { Cow::Owned(s.replace('\n', "\r\n")) } else { Cow::Borrowed(s) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_endings_and_controls() {
        assert_eq!(clean_paste("a\r\nb\rc\nd"), "a\nb\nc\nd");
        assert_eq!(clean_paste("a\0b\u{1b}[0m\u{7}\u{7f}\u{85}c"), "ab[0mc");
        assert_eq!(clean_paste("tab\there\n"), "tab\there\n");
        assert!(matches!(clean_paste("plain text \u{e9}\u{1f600}"), Cow::Borrowed(_)));
        assert_eq!(clean_paste("\r\r\n\n"), "\n\n\n");
    }

    #[test]
    fn pieces_clean_like_the_whole() {
        let text = "a\r\nb\rc\0\r\n\r\nd";
        for cut in 0..=text.len() {
            let mut c = PasteCleaner::default();
            let got = c.clean(&text[..cut]) + &c.clean(&text[cut..]);
            assert_eq!(got, clean_paste(text), "cut at {cut}");
        }
    }

    #[test]
    fn crlf_documents() {
        assert_eq!(with_eol("a\nb", true), "a\r\nb");
        assert_eq!(with_eol("a\nb", false), "a\nb");
    }
}

