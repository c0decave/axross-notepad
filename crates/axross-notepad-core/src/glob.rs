//! A small glob matcher for the include/exclude fields of "find in files":
//! `*` (not across `/`), `**` (across), `?`, `[abc]`, `[a-z]`, `[!x]` and
//! `{a,b}` alternatives. Case-insensitive, as file names are on most desktops.

fn expand_braces(p: &str) -> Vec<String> {
    let b: Vec<char> = p.chars().collect();
    let Some(open) = b.iter().position(|c| *c == '{') else { return vec![p.to_string()] };
    let mut depth = 0;
    let mut close = None;
    let mut commas = vec![];
    for (i, c) in b.iter().enumerate().skip(open) {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            ',' if depth == 1 => commas.push(i),
            _ => {}
        }
    }
    let Some(close) = close else { return vec![p.to_string()] };
    let head: String = b[..open].iter().collect();
    let tail: String = b[close + 1..].iter().collect();
    let mut bounds = vec![open];
    bounds.extend(commas);
    bounds.push(close);
    let mut out = vec![];
    for w in bounds.windows(2) {
        let mid: String = b[w[0] + 1..w[1]].iter().collect();
        for e in expand_braces(&format!("{head}{mid}{tail}")) {
            out.push(e);
        }
    }
    out
}

fn eq(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

fn class_match(set: &[char], c: char) -> bool {
    let (neg, set) = match set.first() {
        Some('!') | Some('^') => (true, &set[1..]),
        _ => (false, set),
    };
    let mut i = 0;
    let mut hit = false;
    while i < set.len() {
        if i + 2 < set.len() && set[i + 1] == '-' {
            let (lo, hi) = (set[i], set[i + 2]);
            let cl = c.to_ascii_lowercase();
            if (lo <= c && c <= hi) || (lo.to_ascii_lowercase() <= cl && cl <= hi.to_ascii_lowercase()) {
                hit = true;
            }
            i += 3;
        } else {
            if eq(set[i], c) {
                hit = true;
            }
            i += 1;
        }
    }
    hit != neg
}

fn m(p: &[char], t: &[char]) -> bool {
    let Some(&c) = p.first() else { return t.is_empty() };
    match c {
        '*' => {
            let n = p.iter().take_while(|c| **c == '*').count();
            let rest = &p[n..];
            if n >= 2 {
                // "**/" may match no folder at all
                if rest.first() == Some(&'/') && m(&rest[1..], t) {
                    return true;
                }
                (0..=t.len()).any(|i| m(rest, &t[i..]))
            } else {
                for i in 0..=t.len() {
                    if m(rest, &t[i..]) {
                        return true;
                    }
                    if i < t.len() && t[i] == '/' {
                        break;
                    }
                }
                false
            }
        }
        '?' => !t.is_empty() && t[0] != '/' && m(&p[1..], &t[1..]),
        '[' => match p[1..].iter().position(|c| *c == ']') {
            Some(e) => !t.is_empty() && class_match(&p[1..=e], t[0]) && m(&p[e + 2..], &t[1..]),
            None => !t.is_empty() && t[0] == '[' && m(&p[1..], &t[1..]),
        },
        c => !t.is_empty() && eq(c, t[0]) && m(&p[1..], &t[1..]),
    }
}

/// Does `pattern` match all of `text`?
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    expand_braces(pattern).iter().any(|p| {
        let pc: Vec<char> = p.chars().collect();
        m(&pc, &t)
    })
}

/// A list of patterns separated by comma, semicolon or whitespace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GlobList {
    pats: Vec<String>,
}

impl GlobList {
    pub fn parse(s: &str) -> GlobList {
        // (a comma inside braces belongs to the alternative list)
        let mut pats = vec![];
        let mut cur = String::new();
        let mut depth = 0;
        for c in s.chars() {
            match c {
                '{' => {
                    depth += 1;
                    cur.push(c);
                }
                '}' => {
                    depth -= 1;
                    cur.push(c);
                }
                ',' | ';' | ' ' | '\t' | '\n' if depth <= 0 => {
                    if !cur.is_empty() {
                        pats.push(std::mem::take(&mut cur));
                    }
                }
                _ => cur.push(c),
            }
        }
        if !cur.is_empty() {
            pats.push(cur);
        }
        GlobList { pats }
    }

    pub fn is_empty(&self) -> bool {
        self.pats.is_empty()
    }

    /// Does any pattern match this entry? `name` is the file or folder name, `rel` its
    /// path below the search folder with `/` separators. A pattern without `/` is
    /// tested against the name; one with `/` against the path.
    pub fn matches(&self, name: &str, rel: &str) -> bool {
        self.pats.iter().any(|p| {
            let p = p.trim_end_matches('/');
            if p.contains('/') { glob_match(p.trim_start_matches("./"), rel) } else { glob_match(p, name) }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_classes_and_braces() {
        assert!(glob_match("*.rs", "main.rs"));
        assert!(glob_match("*.RS", "main.rs"));
        assert!(!glob_match("*.rs", "src/main.rs"));
        assert!(glob_match("**/*.rs", "src/a/main.rs"));
        assert!(glob_match("**/*.rs", "main.rs"));
        assert!(glob_match("src/**", "src/a/b.txt"));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match("a?c", "a/c"));
        assert!(glob_match("[a-c]x", "bx"));
        assert!(glob_match("[!a-c]x", "dx"));
        assert!(!glob_match("[!a-c]x", "ax"));
        assert!(glob_match("*.{rs,toml}", "Cargo.toml"));
        assert!(!glob_match("*.{rs,toml}", "Cargo.lock"));
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(!glob_match("a*b*c", "aXXbYY"));
    }

    #[test]
    fn lists_split_on_separators_but_not_inside_braces() {
        let g = GlobList::parse("*.rs, *.{c,h}; Makefile");
        assert!(g.matches("main.rs", "src/main.rs"));
        assert!(g.matches("x.h", "x.h"));
        assert!(g.matches("Makefile", "Makefile"));
        assert!(!g.matches("x.py", "x.py"));
        let d = GlobList::parse("target/ node_modules src/gen/**");
        assert!(d.matches("target", "target"));
        assert!(d.matches("x", "src/gen/a/b"));
        assert!(!d.matches("src", "src"));
        assert!(GlobList::parse("").is_empty());
    }
}
