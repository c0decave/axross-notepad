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
    CSharp,
    Cmake,
    Dart,
    Diff,
    Elixir,
    Erb,
    Erlang,
    Fortran,
    Haskell,
    Ini,
    Lua,
    Make,
    Nix,
    ObjC,
    OCaml,
    Php,
    PowerShell,
    Proto,
    R,
    Ruby,
    Scala,
    Swift,
    Zig,
    Julia,
    D,
    Glsl,
    Nginx,
    Gleam,
    Odin,
    Elm,
    Jsonnet,
    Typst,
    Vhdl,
    Pascal,
}

use Lang::*;

impl Lang {
    pub const ALL: [Lang; 52] = [
        Rust, Python, JavaScript, TypeScript, Tsx, C, Cpp, Java, Go, Bash, Json, Yaml, Toml, Markdown, Html, Css, Sql,
        Xml, CSharp, Cmake, Dart, Diff, Elixir, Erb, Erlang, Fortran, Haskell, Ini, Lua, Make, Nix, ObjC, OCaml, Php,
        PowerShell, Proto, R, Ruby, Scala, Swift, Zig, Julia, D, Glsl, Nginx, Gleam, Odin, Elm, Jsonnet, Typst, Vhdl,
        Pascal,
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
            CSharp => "C#",
            Cmake => "CMake",
            Dart => "Dart",
            Diff => "Diff",
            Elixir => "Elixir",
            Erb => "ERB / EJS",
            Erlang => "Erlang",
            Fortran => "Fortran",
            Haskell => "Haskell",
            Ini => "INI",
            Lua => "Lua",
            Make => "Makefile",
            Nix => "Nix",
            ObjC => "Objective-C",
            OCaml => "OCaml",
            Php => "PHP",
            PowerShell => "PowerShell",
            Proto => "Protocol Buffers",
            R => "R",
            Ruby => "Ruby",
            Scala => "Scala",
            Swift => "Swift",
            Zig => "Zig",
            Julia => "Julia",
            D => "D",
            Glsl => "GLSL",
            Nginx => "Nginx config",
            Gleam => "Gleam",
            Odin => "Odin",
            Elm => "Elm",
            Jsonnet => "Jsonnet",
            Typst => "Typst",
            Vhdl => "VHDL",
            Pascal => "Pascal",
        }
    }

    /// The language of a file, by name or extension.
    pub fn from_path(p: &Path) -> Option<Lang> {
        let name = p.file_name()?.to_str()?.to_ascii_lowercase();
        match name.as_str() {
            ".bashrc" | ".bash_profile" | ".profile" | ".zshrc" | "pkgbuild" | ".bash_aliases" => return Some(Bash),
            "cargo.lock" => return Some(Toml),
            ".babelrc" | ".eslintrc" | "composer.lock" => return Some(Json),
            "cmakelists.txt" => return Some(Cmake),
            ".gitconfig" => return Some(Ini),
            "makefile" => return Some(Make),
            "gnumakefile" => return Some(Make),
            "rakefile" => return Some(Ruby),
            "gemfile" => return Some(Ruby),
            "nginx.conf" => return Some(Nginx),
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
            "cs" | "csx" => CSharp,
            "cmake" => Cmake,
            "dart" => Dart,
            "diff" | "patch" => Diff,
            "ex" | "exs" => Elixir,
            "erb" | "ejs" => Erb,
            "erl" | "hrl" => Erlang,
            "f90" | "f95" | "f03" | "f08" | "f" | "for" => Fortran,
            "hs" | "lhs" => Haskell,
            "ini" | "cfg" | "properties" | "desktop" | "editorconfig" => Ini,
            "lua" => Lua,
            "mk" | "mak" => Make,
            "nix" => Nix,
            "m" | "mm" => ObjC,
            "ml" | "mli" => OCaml,
            "php" | "phtml" | "php5" | "php7" => Php,
            "ps1" | "psm1" | "psd1" => PowerShell,
            "proto" => Proto,
            "r" => R,
            "rb" | "rake" | "gemspec" | "ru" => Ruby,
            "scala" | "sc" | "sbt" => Scala,
            "swift" => Swift,
            "zig" => Zig,
            "jl" => Julia,
            "d" => D,
            "glsl" | "vert" | "frag" | "geom" | "comp" => Glsl,
            "gleam" => Gleam,
            "odin" => Odin,
            "elm" => Elm,
            "jsonnet" | "libsonnet" => Jsonnet,
            "typ" => Typst,
            "vhd" | "vhdl" => Vhdl,
            "pas" | "pp" | "dpr" => Pascal,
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
            CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
            Cmake => tree_sitter_cmake::LANGUAGE.into(),
            Dart => tree_sitter_dart::LANGUAGE.into(),
            Diff => tree_sitter_diff::LANGUAGE.into(),
            Elixir => tree_sitter_elixir::LANGUAGE.into(),
            Erb => tree_sitter_embedded_template::LANGUAGE.into(),
            Erlang => tree_sitter_erlang::LANGUAGE.into(),
            Fortran => tree_sitter_fortran::LANGUAGE.into(),
            Haskell => tree_sitter_haskell::LANGUAGE.into(),
            Ini => tree_sitter_ini::LANGUAGE.into(),
            Lua => tree_sitter_lua::LANGUAGE.into(),
            Make => tree_sitter_make::LANGUAGE.into(),
            Nix => tree_sitter_nix::LANGUAGE.into(),
            ObjC => tree_sitter_objc::LANGUAGE.into(),
            OCaml => tree_sitter_ocaml::LANGUAGE_OCAML.into(),
            Php => tree_sitter_php::LANGUAGE_PHP.into(),
            PowerShell => tree_sitter_powershell::LANGUAGE.into(),
            Proto => tree_sitter_proto::LANGUAGE.into(),
            R => tree_sitter_r::LANGUAGE.into(),
            Ruby => tree_sitter_ruby::LANGUAGE.into(),
            Scala => tree_sitter_scala::LANGUAGE.into(),
            Swift => tree_sitter_swift::LANGUAGE.into(),
            Zig => tree_sitter_zig::LANGUAGE.into(),
            Julia => tree_sitter_julia::LANGUAGE.into(),
            D => tree_sitter_d::LANGUAGE.into(),
            Glsl => tree_sitter_glsl::LANGUAGE_GLSL.into(),
            Nginx => tree_sitter_nginx::LANGUAGE.into(),
            Gleam => tree_sitter_gleam::LANGUAGE.into(),
            Odin => tree_sitter_odin::LANGUAGE.into(),
            Elm => tree_sitter_elm::LANGUAGE.into(),
            Jsonnet => tree_sitter_jsonnet::LANGUAGE.into(),
            Typst => tree_sitter_typst::LANGUAGE.into(),
            Vhdl => tree_sitter_vhdl::LANGUAGE.into(),
            Pascal => tree_sitter_pascal::LANGUAGE.into(),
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
            CSharp => tree_sitter_c_sharp::HIGHLIGHTS_QUERY.into(),
            Cmake => tree_sitter_cmake::HIGHLIGHTS_QUERY.into(),
            Dart => tree_sitter_dart::HIGHLIGHTS_QUERY.into(),
            Diff => tree_sitter_diff::HIGHLIGHTS_QUERY.into(),
            Elixir => tree_sitter_elixir::HIGHLIGHTS_QUERY.into(),
            Erb => tree_sitter_embedded_template::HIGHLIGHTS_QUERY.into(),
            Erlang => tree_sitter_erlang::HIGHLIGHTS_QUERY.into(),
            Fortran => tree_sitter_fortran::HIGHLIGHTS_QUERY.into(),
            Haskell => tree_sitter_haskell::HIGHLIGHTS_QUERY.into(),
            Ini => tree_sitter_ini::HIGHLIGHTS_QUERY.into(),
            Lua => tree_sitter_lua::HIGHLIGHTS_QUERY.into(),
            Make => tree_sitter_make::HIGHLIGHTS_QUERY.into(),
            Nix => tree_sitter_nix::HIGHLIGHTS_QUERY.into(),
            ObjC => tree_sitter_objc::HIGHLIGHTS_QUERY.into(),
            OCaml => tree_sitter_ocaml::HIGHLIGHTS_QUERY.into(),
            Php => tree_sitter_php::HIGHLIGHTS_QUERY.into(),
            PowerShell => tree_sitter_powershell::HIGHLIGHTS_QUERY.into(),
            Proto => tree_sitter_proto::HIGHLIGHTS_QUERY.into(),
            R => tree_sitter_r::HIGHLIGHTS_QUERY.into(),
            Ruby => tree_sitter_ruby::HIGHLIGHTS_QUERY.into(),
            Scala => tree_sitter_scala::HIGHLIGHTS_QUERY.into(),
            Swift => tree_sitter_swift::HIGHLIGHTS_QUERY.into(),
            Zig => tree_sitter_zig::HIGHLIGHTS_QUERY.into(),
            Julia => include_str!("../queries/julia.scm").into(),
            D => include_str!("../queries/d.scm").into(),
            Glsl => include_str!("../queries/glsl.scm").into(),
            Nginx => include_str!("../queries/nginx.scm").into(),
            Gleam => tree_sitter_gleam::HIGHLIGHT_QUERY.into(),
            Odin => tree_sitter_odin::HIGHLIGHTS_QUERY.into(),
            Elm => tree_sitter_elm::HIGHLIGHTS_QUERY.into(),
            Jsonnet => tree_sitter_jsonnet::HIGHLIGHTS_QUERY.into(),
            Typst => tree_sitter_typst::HIGHLIGHTS_QUERY.into(),
            Vhdl => tree_sitter_vhdl::HIGHLIGHTS_QUERY.into(),
            Pascal => include_str!("../queries/pascal.scm").into(),
        }
    }

    /// Characters that start a line comment (for toggle-comment).
    pub fn line_comment(&self) -> Option<&'static str> {
        match self {
            Rust | JavaScript | TypeScript | Tsx | C | Cpp | Java | Go => Some("//"),
            Python | Bash | Yaml | Toml => Some("#"),
            Sql => Some("--"),
            Gleam | Odin | Jsonnet | Typst | Pascal => Some("//"),
            Elm | Vhdl => Some("--"),
            CSharp | Dart | ObjC | Php | Proto | Scala | Swift | Zig | D | Glsl => Some("//"),
            Cmake | Elixir | Make | Nix | PowerShell | R | Ruby | Julia | Nginx => Some("#"),
            Erlang => Some("%"),
            Fortran => Some("!"),
            Haskell | Lua => Some("--"),
            Ini => Some(";"),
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
    pub const ALL: [Class; 19] = [
        Class::Plain,
        Class::Keyword,
        Class::Function,
        Class::Type,
        Class::String,
        Class::Number,
        Class::Comment,
        Class::Constant,
        Class::Operator,
        Class::Property,
        Class::Variable,
        Class::Punctuation,
        Class::Tag,
        Class::Attribute,
        Class::Escape,
        Class::Title,
        Class::Emphasis,
        Class::Strong,
        Class::Link,
    ];

    pub fn from_u8(v: u8) -> Option<Class> {
        Class::ALL.get(v as usize).copied()
    }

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
    /// Why the highlight query did not compile (it is then plain text).
    pub query_error: Option<String>,
    pub classes: Vec<Option<Class>>,
}

static DATA: [OnceLock<LangData>; Lang::ALL.len()] = [const { OnceLock::new() }; Lang::ALL.len()];

pub fn data(l: Lang) -> &'static LangData {
    let i = Lang::ALL.iter().position(|x| *x == l).unwrap();
    DATA[i].get_or_init(|| {
        let language = l.language();
        let mut query_error = None;
        let query = match Query::new(&language, &l.query_text()) {
            Ok(q) => Some(q),
            Err(e) => {
                log::warn!("highlight query of {} does not compile: {e}", l.name());
                query_error = Some(e.to_string());
                None
            }
        };
        let classes = query
            .as_ref()
            .map(|q| q.capture_names().iter().map(|n| Class::from_capture(n)).collect())
            .unwrap_or_default();
        LangData { language, query, query_error, classes }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_a_grammar_and_a_working_query() {
        let mut bad = vec![];
        for l in Lang::ALL {
            let d = data(l);
            if d.query.is_none() {
                bad.push(format!("{} query: {:?}", l.name(), d.query_error));
                continue;
            }
            let mut p = tree_sitter::Parser::new();
            p.set_language(&d.language).unwrap_or_else(|e| panic!("{}: {e}", l.name()));
            if !d.classes.iter().any(|c| c.is_some()) {
                bad.push(format!("{} maps no capture", l.name()));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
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
