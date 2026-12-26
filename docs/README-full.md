# axross-notepad: the long README

Short version: [../README.md](../README.md). Design: [DESIGN.md](DESIGN.md).

## What works today (phase 1)

| Area | Features |
|---|---|
| Tabs | new, open, close (asks when modified), middle-click close, Ctrl+Tab, dirty dot, path tooltip |
| Editing | typing, auto-indent, Tab/Shift+Tab (also on lines), duplicate/delete/move line, toggle comment, word moves and deletes, undo/redo (typing runs merge), Ctrl+click for more cursors, clipboard, drag and double/triple click selection, zoom (Ctrl+wheel, Ctrl +/-/0) |
| Highlighting | tree-sitter, incremental, viewport first; 18 grammars; language by name, `#!` line, or the status bar |
| Encodings | UTF-8, UTF-8 BOM, UTF-16 LE/BE (BOM), Windows-1252, ISO-8859-1; detection; "Save as" and "Reopen with" in the status bar |
| Line endings | LF, CRLF, CR; mixed files are marked `LF*`; convert from the status bar |
| Find/replace | Ctrl+F / Ctrl+H, F3 / Shift+F3, regex with `$1`/`${name}`, case, whole word, live count, visible matches, cancel |
| Huge files | read-only view from 128 MB (setting) with line index, find, go to line; "Edit" loads it in the background |
| Session | tabs, cursors, scroll, unsaved text restored; atomic writes; external changes noticed |
| Look | dark (default) and light, WCAG-AA syntax colours, flat status bar, window icon, app id |

## Planned

Phase 2: find in files with a results panel, bookmarks and marks, replace in files.
Phase 3: column selection, macros, split view, code folding, minimap, compare two files, undo tree, more grammars.
Later: plugins, completion, spell check, hex view, SFTP. Details: [DESIGN.md](DESIGN.md) sections 11-15 and 20.

## Shortcuts

| Keys | Action |
|---|---|
| Ctrl+N / O / S / Shift+S / W | new, open, save, save as, close tab |
| Ctrl+F / H / G, F3 | find, replace, go to line (`line` or `line:col`), next match |
| Ctrl+Z / Y (Ctrl+Shift+Z) | undo, redo |
| Ctrl+D, Ctrl+Shift+K | duplicate line, delete line |
| Alt+Up / Down | move line(s) |
| Ctrl+/ | toggle line comment |
| Tab / Shift+Tab | indent / outdent |
| Ctrl+click | add a cursor; Esc keeps one |
| Ctrl+wheel, Ctrl +/-/0 | text size |

## Where things are

| What | Where |
|---|---|
| Session, backups | `$XDG_STATE_HOME/axross-notepad/` (`~/.local/state/axross-notepad/`): `session.json`, `backups/` |
| Settings | `$XDG_CONFIG_HOME/axross-notepad/settings.json` |
| Log, crash.log, dumps | the diag folder (`logs/` below the state folder); `kill -USR1 <pid>` dumps every thread |
| A detached start's output | `detached.log` in the state folder |

## Build and test

```sh
cargo build --release
cargo test --workspace           # unit, property and GUI (egui_kittest) tests
cargo test -p axross-notepad large_file -- --ignored --nocapture   # 1 GB no-freeze test (AXN_LARGE_GB=2 for more)
AXN_SCREENSHOTS=docs/screenshots cargo test -p axross-notepad screenshots -- --ignored   # software-rendered pictures
```

## Supply chain and privacy

- Crates: `security/` has the gate config and one reviewed entry per crate; CI runs the gate before any build.
- Copies of shared axross code (`diag.rs`, `desktop_entry.rs`, `scripts/kit/kit_sync.py`) are pinned by `kit.lock`.
- Nothing leaves the machine. Unsaved text lives only in the private state folder. Panic text never reaches crash.log.
