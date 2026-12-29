# Development history of 0.1.0

The detailed record of the work before the first release. Release notes: [CHANGELOG.md](../CHANGELOG.md).

## 0.1.0 - unreleased

- A file name that is not valid UTF-8, given on the command line, opens (the program ended with a panic).

### Start here (a folder argument)
- `axross-notepad FOLDER` opens (or raises) the window with a new empty tab whose Open and Save As dialogs begin in that folder; it works when handed to the running window and mixes with files. Nothing is created or written. A missing or unreadable folder is a message in a tab. A window of an earlier build shows the folder as "not a regular file".
- `axross-notepad +LINE[:COL] FILE` opens the file at that line and column (from 1), on a fresh start and when handed to the running window; a window of an earlier build opens the file without the position.
- A file that turns into a folder while it is open, or between two runs, is reported as before ("not a regular file"); only a folder named when opening starts a tab there.
- Fixed with it: File > Open, File > Save As and the welcome button start in the current tab's folder, as Ctrl+O does.

### Languages
- Languages: German, English, Polish, Spanish. The language is the system's if it is one of the four, else German; `--lang xx`, `AXROSS_LANG` and Preferences > Language (switches at once, no restart) override it. Everything is translated: menus, dialogs, banners, tooltips, the status bar, settings, the F1 list, error and notice texts, `--help` and the command line messages, the README (`README_de.md`, `README_pl.md`, `README_es.md`, and the long one in `docs/`), the `.desktop` entry and the AppStream metainfo. Log files stay English.
- The texts come from `crates/axross-notepad/i18n/{de,en,pl,es}.tsv` through the shared i18n kit (`src/i18n.rs`, `scripts/kit/check_catalogs.py`; CI checks that all four are complete, with the same placeholders and every plural form, Polish with its four forms). Text that comes from a file or the system (file names, system error texts) is shown as it is.
- Tests: a scan fails when a text of the window is written in the code instead of the catalog, the catalogs' characters are checked against the bundled fonts, and the window is checked at its default size in every language (menus, find bar, find in files, every dialog). Pictures: `docs/screenshots/*-de.png`, `*-pl.png`, `*-es.png`.
- Fixed with it: the find in files form clipped its last fields in German and Polish (the rows wrap now); the shortcut list was taller than a small window (it scrolls); the scrollbar of a text area squeezed to nothing by banners and panels could panic.
- Replace in files: the outcome of a file is a typed value (no more text compared by its words); the core reports why a file was skipped as a value too, so the window can say it in any language.
- Menu items show their keys at the right edge (they were padded with blanks into the text).

### Basics review (clipboard and the plain features)
- Fixed: copy/cut/paste had no system clipboard (the eframe `clipboard` feature was off): Ctrl+C/X wrote nothing and Ctrl+V pasted nothing. Now also Shift+Insert, Ctrl+Insert, Shift+Delete, Cut/Copy/Paste in the Edit menu and a context menu. Checked end to end on a virtual X11 display with another program reading and writing the clipboard.
- Clipboard: copy without a selection copies the line (and pastes it above the caret's line); one piece per caret and as many lines as carets paste one line each (whole lines too); a column selection copies an empty line for a short line; paste turns CR LF and CR into the document's line ending (CR LF in files kept as they are), drops control characters, and a paste of 100 MB goes in slices (no frozen window, one undo step, Escape gives up).
- PRIMARY selection (X11/Wayland): a selection made with the mouse is offered, a middle click (not a drag) pastes it.
- Fixed: double and triple click did not select a word or a line (egui counts them on release).
- Fixed: Ctrl+wheel did not zoom (egui turns it into a zoom factor); the whole-UI zoom of egui is off, the text size is the app's own.
- Fixed: the caret and Delete/Backspace work on whole characters (accents, emoji sequences, flags, CR LF) instead of code points.
- Fixed: Enter in the Go to line box did nothing.
- Added: files dropped on the window open in tabs; the window title shows the file and `*` for unsaved changes; input methods work (the window is told the caret position, the composing text is shown); AltGr on Windows does not trigger Ctrl shortcuts; text with CJK, Arabic, emoji and the like is drawn with a system font when there is one; control characters are drawn by name (CR, NUL) and no longer as boxes.
- New dependencies (all through the gate): calloop 0.14.5, calloop-wayland-source 0.4.1, smithay-client-toolkit 0.20.0, smithay-clipboard 0.7.3, wayland-protocols-experimental 20250721.0.1, wayland-protocols-misc 0.3.12; unicode-segmentation (already in the lock) is a direct dependency of the core.

### Fix round 4 (confirmation review)
- Orphaned `.name.axn-*.tmp` / `.axn-undo*` files of crashed saves are removed on the next open or save in that folder (exact names, plain files of this user, older than 10 minutes, a day when their process still lives; once per folder and run).
- Replace in files: the undo journal is written before a file is touched (a failing journal means the file is not replaced); a failed final line says "no undo for this file" in the outcome and the summary; no partial safety copy is left; the previous undo stays offered until the new replace has written an entry; an undo of a restore that was cut short by a crash restores it instead of "edited since".
- Opening many files uses 4 queued workers (up to 16 when one waits for 2 seconds); a thread that cannot start or a worker that fails shows an error on the tab, never "Loading" for ever.
- macOS and Windows: state and settings of pre-release builds are copied once into the new folders (marker `.migrated-from-prerelease`).
- Log lines: control characters of file names and errors are written out as escapes. Stranded-session recovery skips lock files younger than a minute.
- CI: `cargo package --workspace --locked` (also offline) on Linux. README: Known limits.

### Fix round 3 (independent review 3)
- Windows and macOS: clippy clean with `-D warnings`; instance tests use real absolute paths; state, backups and the inbox live in `%LOCALAPPDATA%\axross-notepad` (settings in `%APPDATA%`), on macOS in `~/Library/Application Support/axross-notepad`, on Linux in the XDG folders.
- The crates package on their own (`packaging/` and the screenshot samples moved into the binary crate, LICENSE and README in each crate, `include` lists).
- Single instance: a closing editor refuses later starts, which then become the editor (what it had accepted is saved as tabs); names that are not UTF-8 are forwarded; a request has one deadline for the whole connection, a size cap, at most 10 000 paths (the rest is counted and said); a socket that cannot be bound (or a path too long for one) no longer costs the session restore; a socket folder open to others is tightened or refused; the Windows inbox is written atomically, answered with a second file, never wiped at start, and unreadable entries are moved aside, not deleted; unsaved text of ended separate windows comes back as "recovered" tabs.
- Macros: the growth limit is checked before each command (one command with 20 000 carets cannot overshoot).
- Replace in files has an undo (Undo replace button): a journal of the old bytes with hashes, a file is restored only if it is still what the replace wrote, edited ones are listed and restored only on a second click; journals older than 30 days or beyond 2 GiB are removed; a relative folder text no longer switches off the link check.
- Highlighting: a batch with two edits at one start is dropped, not guessed. `.desktop`: SingleMainWindow=true.

### Fix round 2 (independent review 2)
- Save: typing while a save runs is never marked clean (a version check, not the undo depth); the file is looked at again just before it is replaced; the safety copy of a private file is private; a failed "save, then close" does not close the tab at the next save.
- One editor per user: a second start hands its files to the running one (unix socket in `$XDG_RUNTIME_DIR`, mode 0700; an inbox folder on Windows) and ends; if that fails it runs with a session of its own. Backup clean-up deletes only backups its process wrote or read back; the session writer is joined at exit.
- Highlighting: a multi-cursor edit or replace-all remaps the spans in one pass (20 000 edits on 3 000 lines: milliseconds, was 2.4 s); the helper ends at once when the editor goes away, refuses a build with another protocol or language order (hello frame), starts from the old copy when the binary was replaced, and has a memory cap on macOS (resident-size watchdog) and Windows (job object).
- Windows: GUI subsystem (no console window; a start with options from a terminal attaches to it); CI builds, tests, lints and formats on Ubuntu, Windows and macOS; the frame-budget tests scale with `AXN_FRAME_SCALE` and tolerate two slow frames.
- Macros: the text may not grow past 4 times its size plus 1 M characters (256 M at most); the run stops with a notice.
- Replace with captures is linear in the match; replace in files keeps a copy of every changed file (`<state>/replace-backups/`), skips read-only files and links that lead out of the searched folder.
- The large-file view says when the file changed on disk (with a Reload button); setting "Blinking cursor"; helper crashes are logged.
- THIRD_PARTY_LICENSES.md lists every crate of Cargo.lock with its licence texts (generated by scripts/third_party_licenses.py, checked in CI).
- Known gaps: no screen-reader adapter (see DESIGN), content hash above 64 MB (N8), worker threads are one per open (N11).

### Fix round 1 (independent review)
- Multi-cursor: selections are always sorted and disjoint, overlapping edits (multi-cursor Backspace, Ctrl+Backspace) are merged, Ctrl+D with wrap no longer corrupts text; ropey access is clipped; a randomized test runs every command against a reference.
- Save safety: Ctrl+S asks when the file changed on disk (stamp, then content hash) or is read-only; a save waits for a running undo, replace-all, macro or save; failed saves stay as a banner; the temp file is created with the target's mode; owner kept; hard links written in place after a backup that is put back on failure; dangling symlinks written through; the folder is synced.
- Line endings: mixed endings, stray CRs, binary files and files that are not valid in their own encoding are kept byte for byte (CR shows as a symbol); choosing a line ending converts them.
- Restore: a restored tab whose file cannot be read keeps its unsaved text; a session that does not parse (or has another version) keeps all backups and offers them as tabs; backups are written about twice a second.
- Syntax highlighting runs in a helper process (the grammars are C scanners; one segfaulted on a 540-byte YAML file): parse deadline, watchdog kill, restart, plain-text fallback with a notice, bounded memory, per-tab cancel and forget. Hostile fuzz over all 52 grammars in the tests.
- No freezes: lines over 20 000 characters lay out in O(1); the first spans, the regex compile and every file-system call at open, restore and watch run on workers (a mount that never answers only leaves the tab on "Opening"); FIFOs and devices are never opened as files.
- Keys: Ctrl+Shift+Alt+Up/Down, Alt+Shift+drag and middle-button drag as alternatives to the window-manager-owned Ctrl+Alt+Up/Down and Alt+drag (setting "Keep Alt+drag and Ctrl+Alt+arrows free"); selection contrast 4.5:1; the editor builds a text-input node for screen readers (the platform adapter is not enabled in v1, see README) (label, current line, position); THIRD_PARTY_LICENSES.md.

### Phase 3: pro editing
- Column (block) selection (Alt+drag, Alt+Shift+arrows), add next occurrence (Ctrl+D), select all occurrences, cursors above/below.
- Macros: record, replay N times or to the end of the file, saved by name; one undo step, replayed in slices.
- Split view (same text twice or two texts, synced scrolling), code folding (tree-sitter, indentation fallback), minimap, compare two files (`similar`), sliced undo/redo of big steps.
- 34 more tree-sitter grammars (52 in all), shortcuts reference (F1), Duplicate line is now Ctrl+Shift+D.

### Phase 2: search power
- Find in files (walker, thread pool, globs, binary/size skipping, cancel, progress), replace in files with preview and checkboxes (atomic writes, undo per open file), time-sliced replace-all.
- Bookmarks and marks that follow edits, saved in the session.

### Phase 1 preview

- Editor core: rope buffer, multi-cursor edits, undo history, encodings and line endings, large-file reader, regex search, tree-sitter highlighting, session store.
- Window: tabs, find/replace bar, status bar, file dialog, session restore, large-file view, dark and light themes.
- Tests: unit and property tests, GUI tests on egui_kittest, no-freeze budget tests (100 MB and 1 GB).
