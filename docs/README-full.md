**English** | [Deutsch](README-full_de.md) | [Polski](README-full_pl.md) | [Español](README-full_es.md)

# axross-notepad: the long README

Short version: [../README.md](../README.md). Design: [DESIGN.md](DESIGN.md).

## What works today

| Area | Features |
|---|---|
| Tabs | new, open, close (asks when modified), middle-click close, Ctrl+Tab, dirty dot, path tooltip |
| Editing | typing, auto-indent, Tab/Shift+Tab (also on lines), duplicate/delete/move line, toggle comment, word moves and deletes, undo/redo (typing runs merge; big composite steps undo in slices), clipboard, drag and double/triple click selection, zoom |
| Cursors | Ctrl+click, Ctrl+D (add next occurrence), Ctrl+Shift+L (all occurrences), Ctrl+Alt+Up/Down (cursor above/below), column selection with Alt+drag or Alt+Shift+arrows/Home/End; typing, paste (one line per cursor) and deletes work on all |
| Highlighting | tree-sitter, incremental, viewport first; 52 grammars; language by name, `#!` line, or the status bar |
| Folding | fold ranges from the syntax tree (indentation without a grammar), chevrons in the gutter, a chip with the hidden line count, Alt+0 fold all, Alt+Shift+0 unfold all; folds follow edits and are saved in the session |
| Minimap | a picture of the whole text from the syntax colours, built from cached chunks on a worker; click or drag to scroll; View > Minimap |
| Split view | the same text twice, or two texts, side by side or stacked; `Ctrl+\`; optional synchronised scrolling |
| Bookmarks and marks | Ctrl+F2 toggle, F2 / Shift+F2 next/previous, list in the results panel; Ctrl+M marks all matches (second highlight colour), Ctrl+Shift+M clears; all follow edits and are saved in the session |
| Find in the file | Ctrl+F / Ctrl+H, F3 / Shift+F3, regex with `$1`/`${name}`, case, whole word, live count, visible matches, Mark all, cancel |
| Find in files | Ctrl+Shift+F: folder (picker), `Files` and `Skip` globs (`*.rs, *.{c,h}`, `src/**`), hidden files, max file size, regex/case/word; results grouped by file with live counters; binary and oversized files skipped and counted; open buffers searched as you see them; click a hit to open it |
| Replace in files | the new text shown beside every hit, checkbox per file and per hit, two-click confirmation; files on disk are rewritten atomically with their own encoding and line endings (refused if they changed since the search or have mixed line endings); open files are changed in their buffer as one undo step |
| Macros | Ctrl+Shift+R record, Ctrl+Shift+P play; run N times, run to the end of the file, save by name (`macros.json`), run from the Macro menu; recorded as editor commands, replayed a few milliseconds a frame as one undo step |
| Compare | Compare menu: with the file on disk, another tab, or a file; side by side, changed lines and characters marked, change strip, Alt+Down / Alt+Up, copy a change either way, save a side |
| Encodings | UTF-8, UTF-8 BOM, UTF-16 LE/BE (BOM), Windows-1252, ISO-8859-1; detection; "Save as" and "Reopen with" in the status bar |
| Line endings | LF, CRLF, CR; mixed files are marked `LF*`; convert from the status bar |
| Huge files | read-only view from 128 MB (setting) with line index, find, go to line; "Edit" loads it in the background |
| Session | tabs, cursors, scroll, bookmarks, marks, folds, unsaved text restored; atomic writes; external changes noticed |
| Look | dark (default) and light, WCAG-AA syntax colours, flat status bar, window icon, app id; F1 shows the shortcut list |
| Languages | German, English, Polish, Spanish: in this order `--lang xx`, `AXROSS_LANG`, Preferences > Language (switches at once), the system language, else German; menus, dialogs, notices, status bar, `--help`, the READMEs and the store texts are translated, log files stay English |

## Not built (yet)

The undo **tree** (history stays linear; DESIGN.md section 5 says why), language injections, search history and "search in
selection", `.gitignore` in find in files, plugins, completion, spell check, hex view, SFTP.

## Shortcuts

The same list is in the app: **F1** or Help > Keyboard shortcuts. Notepad++'s keys are used where it has them.

| Keys | Action |
|---|---|
| Ctrl+N / O / S / Shift+S / W | new, open, save, save as, close tab |
| Ctrl+Tab / Ctrl+Shift+Tab | next, previous tab |
| Ctrl+F / H / G, F3 / Shift+F3 | find, replace, go to line (`line` or `line:col`), next / previous match |
| Ctrl+Shift+F | find (and replace) in files |
| Ctrl+Z / Y (Ctrl+Shift+Z) | undo, redo |
| Ctrl+Shift+D, Ctrl+Shift+K | duplicate line, delete line (Ctrl+D is "add next occurrence") |
| Ctrl+Shift+Up / Down, Alt+Up / Down | move line(s) |
| Ctrl+/ | toggle line comment |
| Tab / Shift+Tab | indent / outdent |
| Ctrl+click, Ctrl+D, Ctrl+Shift+L, Ctrl+Alt+Up / Down | add a cursor, add next occurrence, select all occurrences, cursor above / below |
| Alt+drag, Alt+Shift+arrows | column selection; Esc keeps one cursor |
| Ctrl+F2, F2, Shift+F2, Ctrl+Shift+F2 | toggle bookmark, next, previous, clear all |
| Ctrl+M, Ctrl+Shift+M | mark all matches, clear marks |
| Alt+0, Alt+Shift+0 | fold all, unfold all |
| `Ctrl+\` | split view on / off |
| Ctrl+Shift+R, Ctrl+Shift+P | record a macro, play it back (Esc stops a run) |
| Alt+Down / Alt+Up | next / previous change in a comparison |
| Ctrl+wheel, Ctrl +/-/0 | text size |
| Ctrl+Q | quit (asks while something is unsaved) |
| F1 | the shortcut list |

## Updates, quitting and release files

- Updates are a setting (Help › Check for updates…, also in About): off (the default: no request to GitHub), say when one is out, or download and install by themselves. They take effect at the next start; nothing restarts on its own.
- A release is taken only if `SHA256SUMS` carries a valid signature of the key built into the program, the file matches its sum, the version is newer, and the new program passes `--self-test` (which highlights a line of code with itself).
- `AXROSS_NOTEPAD_NO_UPDATE_CHECK=1` stops the background checks. `cargo install` builds, builds from a source tree and distribution packages are never replaced. The same for the Flatpak and a Scoop install: the program says how to update it there.
- With one window per user, an update leaves the running window alone: it keeps the old version until closed. Restart now saves the session first, also with "Restore the session" off, and the new window restores it. If the new program fails at its start, the old one is put back and restores the same session.
- Quitting asks while there is unsaved text, a change in a comparison, a running save, replace or download. Unsaved text is kept for the next start unless "Restore the session" is off. SIGTERM, SIGINT, the macOS Dock's Quit and a logout do not ask; the unsaved text is in the backups (written about twice a second). With it off, unsaved text left behind without that question (a signal, a logout, a crash) is offered at the next start; "Quit without saving" discards it.

## Known limits

- The macOS programs are not signed or notarised: macOS asks you to allow them on first start. Files cannot yet be opened from Finder ("Open with"): open them from the window or the terminal.
- The AppImage needs FUSE; without it run it with `--appimage-extract-and-run`.
- The update and the release packages have only been tested by automated tests: there is no published release yet.
- Clipboard: text only (no images or rich text). Copy without a selection copies the whole line, and such a line pastes above the caret's line (inside this editor only: another program just gets the text). Paste drops control characters (NUL, escape, bell...) and turns every line ending into the document's. A paste above 1 MiB goes in slices of a few milliseconds (typing waits, Escape gives it up, one Undo takes it back). The huge-file viewer (read-only) has no selection, so it cannot copy.
- PRIMARY selection (X11 and Wayland): a selection made with the mouse (drag, double or triple click, up to 1 M characters) is offered for middle-click paste in other programs; a middle *click* here pastes it at the click (a middle *drag* is still the column selection). A selection made with the keyboard is not offered, and Shift+Insert pastes the clipboard, not PRIMARY. On Wayland it needs a compositor that lets a client without focus read the selection through the usual protocols (smithay-clipboard); not run by hand here.
- Text that the built-in font cannot draw (CJK, Arabic, Hebrew, Indic scripts, emoji) is drawn with a font file of the system if one has it (DejaVu, Noto, Windows and macOS system fonts, from a fixed list of paths); otherwise it shows as a box. Colour emoji are not drawn. The text of an input method is shown in a box under the caret, not inside the line.
- Screen readers do not see the editor yet (the accessibility adapter has not passed the supply-chain gate, see [DESIGN](DESIGN.md)).
- Windows single-instance hand-over uses an inbox folder (polling, up to about 100 ms), not a named pipe. Windows and macOS are compile-, clippy- and CI-test-checked; they were not run by hand.
- "Undo replace" (replace in files) works until the window is closed. The journals stay 30 days or 2 GiB in `replace-backups/` and cannot be restored from the UI later. If a journal line cannot be written, the file is not replaced; if only the final line fails, the summary says undo will not work for that file.
- Files with several hard links are written in place (not atomic); a crash can leave a half-written file next to a `.bak` copy. Undo of such a file after a crash offers the restore again.
- A crash during a save can leave a hidden `.name.axn-*.tmp` beside the file; the next open or save in that folder removes those that are older than 10 minutes, are yours and are not in use.
- A second start does not honour `--debug` or `--new-session`; separate windows (when the first does not answer) keep their own session, and unsaved text of an ended one is offered as "recovered" tabs.
- A folder as an argument (`axross-notepad DIR`) means "start here": a new empty tab whose Open and Save As dialogs begin there; the running window takes it over, nothing is created. A window of an earlier build shows the folder as "not a regular file".
- `axross-notepad +LINE[:COL] FILE` opens the file with the caret there (from 1), also when the running window takes it over; a large file in the viewer goes to the line. `+` followed by digits is a position: a file named so goes after `--` or as `./+5`.
- Opening thousands of files at once queues them on 4 workers (more only when a share does not answer); a start forwards at most 10 000 files.
- State of pre-release builds on macOS and Windows is copied once into the new folders at the first start (`.migrated-from-prerelease` marks it); the old folders stay.

## Where things are

| What | Where |
|---|---|
| Session, backups | Linux `$XDG_STATE_HOME/axross-notepad/` (`~/.local/state/axross-notepad/`), macOS `~/Library/Application Support/axross-notepad/`, Windows `%LOCALAPPDATA%\axross-notepad\`: `session.json`, `backups/` |
| Settings, saved macros | Linux `$XDG_CONFIG_HOME/axross-notepad/`, macOS as above, Windows `%APPDATA%\axross-notepad\`: `settings.json`, `macros.json` |
| Log, crash.log, dumps | the diag folder (`logs/` below the state folder); `kill -USR1 <pid>` dumps every thread |
| A detached start's output | `detached.log` in the state folder |

## Build and test

```sh
cargo build --release
cargo test --workspace           # unit, property and GUI (egui_kittest) tests
cargo test -p axross-notepad large_file -- --ignored --nocapture   # 1 GB no-freeze test (AXN_LARGE_GB=2 for more)
cargo test -p axross-notepad find_in_files_over -- --ignored --nocapture   # 50 000 files / 2 GB (AXN_FIF_FILES, AXN_FIF_GB)
AXN_SCREENSHOTS=docs/screenshots cargo test -p axross-notepad screenshots -- --ignored       # software-rendered pictures (also screenshots_i18n: German, Polish, Spanish)
AXN_SCREENSHOTS=docs/screenshots cargo test -p axross-notepad screenshots_pro -- --ignored   # find in files, compare, minimap, cursors
python3 -I scripts/kit/check_catalogs.py --dir crates/axross-notepad/i18n --src crates/axross-notepad/src --allow crates/axross-notepad/i18n/allow.txt --strict   # all four languages are complete
```

## Supply chain and privacy

- Crates: `security/` has the gate config and one reviewed entry per crate; CI runs the gate before any build.
- Copies of shared axross code (`diag.rs`, `desktop_entry.rs`, `i18n.rs`, `scripts/kit/kit_sync.py`) are pinned by `kit.lock`.
- Nothing leaves the machine. Unsaved text lives only in the private state folder. Panic text never reaches crash.log.
