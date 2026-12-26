# axross-notepad

A pretty, fast text editor in Rust: tabs, syntax highlighting, huge files, dark by default.
Own editor core (rope buffer, tree-sitter), egui for the window.

> Status: preview (core editing, search power and pro editing are built and tested). Not released yet.

![axross-notepad, dark](docs/screenshots/dark.png)

| Find (and replace) in files | Compare two files |
|---|---|
| ![find in files](docs/screenshots/find-in-files-dark.png) | ![compare](docs/screenshots/diff-dark.png) |

| Minimap, folding, bookmarks, marks | Many cursors and column selection |
|---|---|
| ![minimap](docs/screenshots/minimap-dark.png) | ![cursors](docs/screenshots/multicursor-dark.png) |

| Light | Split view | Huge file |
|---|---|---|
| ![light](docs/screenshots/light.png) | ![split](docs/screenshots/split-light.png) | ![large](docs/screenshots/large.png) |

(Every picture also exists in the other theme: `docs/screenshots/*-light.png`, `*-dark.png`.)

## Why

- **Dark by default**, plus a light theme; the same Hallmark look as the other axross tools.
- **Never freezes**: loading, saving, searching, parsing, folding, the minimap and the diff run on workers; replace-all, macro runs and their undo are applied a few milliseconds a frame. Every frame has a time-budget test (50 000 files / 2 GB, a million lines, half a million replacements).
- **Find and replace in files**: folder picker, include/exclude globs, regex/case/word, binary and size skipping, live results grouped by file, a checkbox per file and per hit with a preview of the new text, atomic writes, and open files change through their own undo step.
- **Pro editing**: Ctrl+D (next occurrence), select all occurrences, column selection (Alt+drag), cursors above/below, macros (record, replay N times or to the end of the file, save by name), split view (same file twice or two files, synced scroll), code folding, a minimap you can click and drag, bookmarks and marks that follow your edits.
- **Compare two files**: side by side, changed lines and characters marked, next/previous change, copy a change to the other side.
- **Huge files**: a 1 GB log opens at once (read-only view with a line index), scrolls and searches in milliseconds; "Edit" loads it in the background.
- **Syntax highlighting** with tree-sitter: 52 grammars (Rust, Python, JS/TS/TSX, C/C++, C#, Java, Go, Swift, Scala, Ruby, PHP, Lua, Haskell, OCaml, Elixir, Zig, Dart, Shell, PowerShell, JSON, YAML, TOML, INI, Markdown, HTML, CSS, SQL, XML and more).
- **Tabs and session restore**: open files, cursors, scroll, bookmarks, folds and *unsaved text* come back after a restart.
- **Encodings and line endings**: UTF-8 (+BOM), UTF-16 LE/BE, Windows-1252, ISO-8859-1; LF/CRLF/CR; shown, converted, never lossy.
- **Lean and audited**: every crate through the axross supply-chain gate; diagnostics (log, crash.log, `kill -USR1` dump, stall watchdog); F1 lists every shortcut.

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

Known gaps in this preview: screen readers do not see the editor yet (the platform adapter has not passed the supply-chain gate, see [DESIGN](docs/DESIGN.md)); the single-instance hand-over uses an inbox folder instead of a named pipe on Windows.

Licence: Apache-2.0. Notices of every crate, the grammars and the fonts: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
