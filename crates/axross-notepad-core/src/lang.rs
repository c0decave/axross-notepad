//! The languages: how a file is recognised and which tree-sitter grammar and
//! highlight query it gets. Grammars are MIT-licensed crates (see docs/DESIGN.md).

use std::path::Path;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use tree_sitter::{Language, Query};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Lang {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    C,
    Cpp,
    Java,
    Go,
    Bash,
    Json,
    Yaml,
    Toml,
    Markdown,
    Html,
    Css,
    Sql,
    Xml,
}

use Lang::*;

impl Lang {
    pub const ALL: [Lang; 18] = [
        Rust, Python, JavaScript, TypeScript, Tsx, C, Cpp, Java, Go, Bash, Json, Yaml, Toml, Markdown, Html, Css, Sql,
        Xml,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Rust => "Rust",
            Python => "Python",
            JavaScript => "JavaScript",
            TypeScript => "TypeScript",
            Tsx => "TSX",
            C => "C",
            Cpp => "C++",
            Java => "Java",
            Go => "Go",
            Bash => "Shell",
            Json => "JSON",
            Yaml => "YAML",
            Toml => "TOML",
            Markdown => "Markdown",
            Html => "HTML",
            Css => "CSS",
            Sql => "SQL",
            Xml => "XML",
        }
    }

    /// The language of a file, by name or extension.
    pub fn from_path(p: &Path) -> Option<Lang> {
        let name = p.file_name()?.to_str()?.to_ascii_lowercase();
        match name.as_str() {
            ".bashrc" | ".bash_profile" | ".profile" | ".zshrc" | "pkgbuild" | ".bash_aliases" => return Some(Bash),
            "cargo.lock" => return Some(Toml),
            ".babelrc" | ".eslintrc" | "composer.lock" => return Some(Json),
            _ => {}
        }
        let ext = p.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "rs" => Rust,
            "py" | "pyw" | "pyi" | "pyx" => Python,
            "js" | "mjs" | "cjs" | "jsx" => JavaScript,
            "ts" | "mts" | "cts" => TypeScript,
            "tsx" => Tsx,
            "c" | "h" => C,
            "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "ino" | "ipp" => Cpp,
            "java" => Java,
            "go" => Go,
            "sh" | "bash" | "zsh" | "ksh" | "ebuild" | "env" => Bash,
            "json" | "jsonc" | "geojson" | "webmanifest" | "ipynb" => Json,
            "yml" | "yaml" => Yaml,
            "toml" => Toml,
            "md" | "markdown" | "mkd" => Markdown,
            "html" | "htm" | "xhtml" => Html,
            "css" => Css,
            "sql" => Sql,
            "xml" | "xsd" | "xsl" | "xslt" | "svg" | "rss" | "plist" | "xaml" | "csproj" | "gpx" | "kml" => Xml,
            _ => return None,
        })
    }

    /// From a `#!` line or an XML/HTML opening, for files without a telling name.
    pub fn from_first_line(line: &str) -> Option<Lang> {
        let l = line.trim_start_matches('\u{feff}');
        if let Some(rest) = l.strip_prefix("#!") {
            let rest = rest.trim();
            let prog = rest
                .split_whitespace()
                .last()
                .filter(|_| rest.contains("env"))
                .unwrap_or(rest.split_whitespace().next()?);
            let prog = prog.rsplit('/').next()?;
            return match prog {
                p if p.starts_with("python") => Some(Python),
                "sh" | "bash" | "zsh" | "ksh" | "dash" | "ash" => Some(Bash),
                "node" | "nodejs" | "deno" | "bun" => Some(JavaScript),
                _ => None,
            };
        }
        let t = l.trim_start();
        if t.starts_with("<?xml") {
            return Some(Xml);
        }
        if t.to_ascii_lowercase().starts_with("<!doctype html") || t.starts_with("<html") {
            return Some(Html);
        }
        None
    }

    pub fn language(&self) -> Language {
        match self {
            Rust => tree_sitter_rust::LANGUAGE.into(),
            Python => tree_sitter_python::LANGUAGE.into(),
            JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            C => tree_sitter_c::LANGUAGE.into(),
            Cpp => tree_sitter_cpp::LANGUAGE.into(),
            Java => tree_sitter_java::LANGUAGE.into(),
            Go => tree_sitter_go::LANGUAGE.into(),
            Bash => tree_sitter_bash::LANGUAGE.into(),
            Json => tree_sitter_json::LANGUAGE.into(),
            Yaml => tree_sitter_yaml::LANGUAGE.into(),
            Toml => tree_sitter_toml_ng::LANGUAGE.into(),
            Markdown => tree_sitter_md::LANGUAGE.into(),
            Html => tree_sitter_html::LANGUAGE.into(),
            Css => tree_sitter_css::LANGUAGE.into(),
            Sql => tree_sitter_sequel::LANGUAGE.into(),
            Xml => tree_sitter_xml::LANGUAGE_XML.into(),
        }
    }

    /// The highlight query text (a grammar that builds on another gets its base first).
    fn query_text(&self) -> String {
        match self {
            Rust => tree_sitter_rust::HIGHLIGHTS_QUERY.into(),
            Python => tree_sitter_python::HIGHLIGHTS_QUERY.into(),
            JavaScript => tree_sitter_javascript::HIGHLIGHT_QUERY.into(),
            TypeScript | Tsx => {
                format!("{}\n{}", tree_sitter_javascript::HIGHLIGHT_QUERY, tree_sitter_typescript::HIGHLIGHTS_QUERY)
            }
            C => tree_sitter_c::HIGHLIGHT_QUERY.into(),
            Cpp => format!("{}\n{}", tree_sitter_c::HIGHLIGHT_QUERY, tree_sitter_cpp::HIGHLIGHT_QUERY),
            Java => tree_sitter_java::HIGHLIGHTS_QUERY.into(),
            Go => tree_sitter_go::HIGHLIGHTS_QUERY.into(),
            Bash => tree_sitter_bash::HIGHLIGHT_QUERY.into(),
            Json => tree_sitter_json::HIGHLIGHTS_QUERY.into(),
            Yaml => tree_sitter_yaml::HIGHLIGHTS_QUERY.into(),
            Toml => tree_sitter_toml_ng::HIGHLIGHTS_QUERY.into(),
            Markdown => tree_sitter_md::HIGHLIGHT_QUERY_BLOCK.into(),
            Html => tree_sitter_html::HIGHLIGHTS_QUERY.into(),
            Css => tree_sitter_css::HIGHLIGHTS_QUERY.into(),
            Sql => tree_sitter_sequel::HIGHLIGHTS_QUERY.into(),
            Xml => tree_sitter_xml::XML_HIGHLIGHT_QUERY.into(),
        }
    }

    /// Characters that start a line comment (for toggle-comment).
    pub fn line_comment(&self) -> Option<&'static str> {
        match self {
            Rust | JavaScript | TypeScript | Tsx | C | Cpp | Java | Go => Some("//"),
            Python | Bash | Yaml | Toml => Some("#"),
            Sql => Some("--"),
            _ => None,
        }
    }
}

/// What a capture is painted as.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
#[repr(u8)]
pub enum Class {
    #[default]
    Plain = 0,
    Keyword,
    Function,
    Type,
    String,
    Number,
    Comment,
    Constant,
    Operator,
    Property,
    Variable,
    Punctuation,
    Tag,
    Attribute,
    Escape,
    Title,
    Emphasis,
    Strong,
    Link,
}

impl Class {
    pub fn from_capture(name: &str) -> Option<Class> {
        if name.starts_with('_')
            || name.starts_with("local")
            || name.starts_with("spell")
            || name == "none"
            || name == "embedded"
            || name == "conceal"
            || name.starts_with("injection")
        {
            return None;
        }
        let head = name.split('.').next().unwrap_or(name);
        Some(match name {
            "string.escape" | "escape" | "string.special.escape" => Class::Escape,
            "markup.heading" | "text.title" | "markup.heading.1" => Class::Title,
            "markup.italic" | "text.emphasis" => Class::Emphasis,
            "markup.strong" | "text.strong" => Class::Strong,
            "markup.link" | "markup.link.url" | "text.uri" | "text.reference" | "markup.link.label"
            | "string.special.url" => Class::Link,
            "markup.raw" | "text.literal" | "markup.raw.block" => Class::String,
            "variable.builtin" | "variable.parameter.builtin" => Class::Constant,
            "function.builtin" | "function.macro" | "function.special" => Class::Function,
            "constant.builtin" => Class::Constant,
            "punctuation.special" => Class::Operator,
            _ => match head {
                "keyword" | "conditional" | "repeat" | "include" | "exception" | "storageclass" | "preproc"
                | "define" => Class::Keyword,
                "function" | "method" | "constructor" => {
                    if name == "constructor" {
                        Class::Type
                    } else {
                        Class::Function
                    }
                }
                "type" | "module" | "namespace" => Class::Type,
                "string" | "character" => Class::String,
                "number" | "float" | "boolean" => Class::Number,
                "comment" => Class::Comment,
                "constant" => Class::Constant,
                "operator" => Class::Operator,
                "property" | "field" => Class::Property,
                "variable" => {
                    if name == "variable" {
                        return None;
                    } else {
                        Class::Variable
                    }
                }
                "parameter" => Class::Variable,
                "punctuation" | "delimiter" => Class::Punctuation,
                "tag" => Class::Tag,
                "attribute" | "label" => Class::Attribute,
                "escape" => Class::Escape,
                "title" => Class::Title,
                "markup" | "text" => return None,
                _ => return None,
            },
        })
    }
}

/// A language ready to highlight: grammar, compiled query, class per capture.
pub struct LangData {
    pub language: Language,
    pub query: Option<Query>,
    pub classes: Vec<Option<Class>>,
}

static DATA: [OnceLock<LangData>; 18] = [const { OnceLock::new() }; 18];

pub fn data(l: Lang) -> &'static LangData {
    let i = Lang::ALL.iter().position(|x| *x == l).unwrap();
    DATA[i].get_or_init(|| {
        let language = l.language();
        let query = match Query::new(&language, &l.query_text()) {
            Ok(q) => Some(q),
            Err(e) => {
                log::warn!("highlight query of {} does not compile: {e}", l.name());
                None
            }
        };
        let classes = query
            .as_ref()
            .map(|q| q.capture_names().iter().map(|n| Class::from_capture(n)).collect())
            .unwrap_or_default();
        LangData { language, query, classes }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_a_grammar_and_a_working_query() {
        for l in Lang::ALL {
            let d = data(l);
            assert!(d.query.is_some(), "{} query", l.name());
            let mut p = tree_sitter::Parser::new();
            p.set_language(&d.language).unwrap_or_else(|e| panic!("{}: {e}", l.name()));
            assert!(d.classes.iter().any(|c| c.is_some()), "{} maps no capture", l.name());
        }
    }

    #[test]
    fn recognition() {
        assert_eq!(Lang::from_path(Path::new("/x/Main.RS")), Some(Rust));
        assert_eq!(Lang::from_path(Path::new("a.tsx")), Some(Tsx));
        assert_eq!(Lang::from_path(Path::new("Cargo.lock")), Some(Toml));
        assert_eq!(Lang::from_path(Path::new("README")), None);
        assert_eq!(Lang::from_first_line("#!/usr/bin/env python3"), Some(Python));
        assert_eq!(Lang::from_first_line("#!/bin/bash"), Some(Bash));
        assert_eq!(Lang::from_first_line("<?xml version=\"1.0\"?>"), Some(Xml));
        assert_eq!(Lang::from_first_line("plain"), None);
    }
}
