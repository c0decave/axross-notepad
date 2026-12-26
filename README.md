# axross-notepad

A pretty, fast text editor in Rust: tabs, syntax highlighting, huge files, dark by default.
Own editor core (rope buffer, tree-sitter), egui for the window.

> Status: first preview (phase 1: core editing + find/replace). Not released yet.

![axross-notepad, dark](docs/screenshots/dark.png)

| Light | Huge file |
|---|---|
| ![light](docs/screenshots/light.png) | ![large](docs/screenshots/large.png) |

## Why

- **Dark by default**, plus a light theme; the same Hallmark look as the other axross tools.
- **Never freezes**: loading, saving, searching and parsing run on workers; every frame has a time-budget test.
- **Huge files**: a 1 GB log opens at once (read-only view with a line index), scrolls and searches in milliseconds; "Edit" loads it in the background.
- **Syntax highlighting** with tree-sitter: 18 grammars today (Rust, Python, JS/TS/TSX, C/C++, Java, Go, Shell, JSON, YAML, TOML, Markdown, HTML, CSS, SQL, XML), about 50 planned.
- **Tabs and session restore**: open files, cursors, scroll and *unsaved text* come back after a restart.
- **Encodings and line endings**: UTF-8 (+BOM), UTF-16 LE/BE, Windows-1252, ISO-8859-1; LF/CRLF/CR; shown, converted, never lossy.
- **Find and replace** with regex and capture groups (`${1}`), whole word, case; one undo step for replace-all.
- **Multi-cursor core**: every edit works on N cursors (Ctrl+click adds one); full undo/redo history.
- **Safe saves**: temp file, fsync, rename; unsaved buffers kept in a private folder (0600).
- **Lean and audited**: every crate through the axross supply-chain gate; diagnostics (log, crash.log, `kill -USR1` dump, stall watchdog).

## Quickstart

```sh
cargo build --release                 # the binary: target/release/axross-notepad
axross-notepad notes.txt src/main.rs  # open files (the window goes to the background)
axross-notepad -F                     # stay in the terminal (--foreground); --debug logs there too
axross-notepad --new-session          # do not restore the last session
axross-notepad --install-desktop-entry   # add the application menu entry and icon (opt-in)
```

More: [docs/README-full.md](docs/README-full.md) (features, shortcuts, files, tests) and
[docs/DESIGN.md](docs/DESIGN.md) (architecture, dependencies, risks).

Licence: Apache-2.0.
