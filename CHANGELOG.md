# Changelog

## Unreleased

### Fix round 1 (independent review)
- Multi-cursor: selections are always sorted and disjoint, overlapping edits (multi-cursor Backspace, Ctrl+Backspace) are merged, Ctrl+D with wrap no longer corrupts text; ropey access is clipped; a randomized test runs every command against a reference.
- Save safety: Ctrl+S asks when the file changed on disk (stamp, then content hash) or is read-only; a save waits for a running undo, replace-all, macro or save; failed saves stay as a banner; the temp file is created with the target's mode; owner kept; hard links written in place after a backup that is put back on failure; dangling symlinks written through; the folder is synced.
- Line endings: mixed endings, stray CRs, binary files and files that are not valid in their own encoding are kept byte for byte (CR shows as a symbol); choosing a line ending converts them.
- Restore: a restored tab whose file cannot be read keeps its unsaved text; a session that does not parse (or has another version) keeps all backups and offers them as tabs; backups are written about twice a second.
- Syntax highlighting runs in a helper process (the grammars are C scanners; one segfaulted on a 540-byte YAML file): parse deadline, watchdog kill, restart, plain-text fallback with a notice, bounded memory, per-tab cancel and forget. Hostile fuzz over all 52 grammars in the tests.
- No freezes: lines over 20 000 characters lay out in O(1); the first spans, the regex compile and every file-system call at open, restore and watch run on workers (a mount that never answers only leaves the tab on "Opening"); FIFOs and devices are never opened as files.
- Keys: Ctrl+Shift+Alt+Up/Down, Alt+Shift+drag and middle-button drag as alternatives to the window-manager-owned Ctrl+Alt+Up/Down and Alt+drag (setting "Keep Alt+drag and Ctrl+Alt+arrows free"); selection contrast 4.5:1; the editor is a text input for screen readers (label, current line, position); THIRD_PARTY_LICENSES.md.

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
