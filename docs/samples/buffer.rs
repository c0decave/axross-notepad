//! A tiny gap-free text buffer: lines in a Vec, edits as replacements.

use std::ops::Range;

/// One replacement: `removed` went away at `at`, `inserted` took its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub at: usize,
    pub removed: String,
    pub inserted: String,
}

#[derive(Default)]
pub struct Buffer {
    lines: Vec<String>,
    history: Vec<Change>,
}

impl Buffer {
    pub fn new(text: &str) -> Buffer {
        let lines = text.split('\n').map(str::to_owned).collect();
        Buffer { lines, history: Vec::new() }
    }

    /// The number of lines (an empty buffer has one empty line).
    pub fn len_lines(&self) -> usize {
        self.lines.len()
    }

    pub fn line(&self, i: usize) -> Option<&str> {
        self.lines.get(i).map(String::as_str)
    }

    pub fn replace(&mut self, range: Range<usize>, with: &str) -> Result<(), String> {
        let text = self.text();
        if range.end > text.len() || !text.is_char_boundary(range.start) {
            return Err(format!("range {range:?} is outside the text"));
        }
        let removed = text[range.clone()].to_string();
        let mut next = String::with_capacity(text.len() + with.len());
        next.push_str(&text[..range.start]);
        next.push_str(with);
        next.push_str(&text[range.end..]);
        self.lines = next.split('\n').map(str::to_owned).collect();
        self.history.push(Change { at: range.start, removed, inserted: with.into() });
        Ok(())
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn undo(&mut self) -> bool {
        let Some(c) = self.history.pop() else { return false };
        let end = c.at + c.inserted.len();
        let mut text = self.text();
        text.replace_range(c.at..end, &c.removed);
        self.lines = text.split('\n').map(str::to_owned).collect();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_and_undo() {
        let mut b = Buffer::new("hello\nworld");
        b.replace(0..5, "goodbye").unwrap();
        assert_eq!(b.text(), "goodbye\nworld");
        assert!(b.undo());
        assert_eq!(b.line(0), Some("hello"));
        assert_eq!(b.len_lines(), 2);
    }
}
