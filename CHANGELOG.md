# Changelog

## Unreleased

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
