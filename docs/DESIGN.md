# axross-notepad: design

A text editor at Notepad++ level: pretty, dark by default, never freezes. Rust, egui (eframe) for the
window, our own editor core, tree-sitter for syntax.

Status: phases 1 (core editing, find/replace in the file), 2 (search power: find and replace in files,
bookmarks, marks) and 3 (pro editing: column selection, add-next-occurrence, macros, split view, folding,
minimap, compare, 52 grammars) are built and tested. Sections 11 to 15 say how each was built and where it
differs from the first design; section 17 has the time-budget tests with their measured timings.

## 1. Goals and rules

| Rule | What it means here |
|---|---|
| The window never freezes | Nothing on the GUI thread scales with file size, the disk or the machine. Every file read, write, search, parse and directory listing runs on a worker. Every such path has a time-budget test (section 17). |
| Supply chain | Every crate goes through the axross gate (section 18). Lean set: no file-dialog crate, no async runtime, no regex-on-ropes crate. |
| Dark by default | Hallmark "Console" look shared with axross-wifi-manager and files-matrix: graphite dark (default) and paper light. |
| Own core | Text, edits, undo, search windows, session, large files are our code, with plain-Rust unit tests and no GUI types. The GUI crate only draws and routes input. |
| Privacy | Unsaved text is written only to a private folder (mode 0600). Panic messages never reach crash.log (they could carry file text). Nothing is sent anywhere. |

Out of scope for v1 (listed in the task): plugins, completion, spell check, hex view, SFTP.

## 2. Crates and threads

```text
axross-notepad-core   (no GUI)   doc, cols, encoding, loader, large, search, glob, fif (find/replace in files),
                                 fold, macros, minimap (strips), diff, lang, highlight, session
axross-notepad        (egui)     app (+ app_ext), tab, editor (the text widget), chrome, find, results (panel),
                                 minimap_view, diff_view, picker, theme, diag, detach
```

Threads:

| Thread | Job | Talks to the GUI by |
|---|---|---|
| GUI | draw, input, small edits | - |
| `axn-load` (per open) | read a file into a rope, 4 MB blocks, progress, cancel | `Bg<T>` result + `request_repaint` |
| `axn-save` | write a rope snapshot to a temp file, fsync, rename | same |
| `axn-find`, `axn-count`, `axn-replace` | regex over a rope snapshot, cancel flag | same |
| `axn-highlight` (one, global) | incremental tree-sitter parse, newest text wins | channel per document |
| `axn-large-index` (per huge file) | counts lines, sparse index | atomics |
| `axn-large-lines` (per huge file) | reads the lines the window shows | mutex slot + repaint |
| `axn-persist` | session and unsaved-buffer files | same |
| `axn-stat` | looks whether open files changed on disk (3 s) | same |
| `axn-fif-walk`, `axn-fif-N` (up to 4), `axn-fif-end` | find in files: lists the files; reads and searches them; marks the job done | `mpsc` channel of one `FileHits` per file + repaint |
| `axn-replace-files`, `axn-replace-open` | replace in files on disk; the edits for a file that is open | channel / `Bg<T>` |
| `axn-folds`, `axn-minimap`, `axn-diff` | fold ranges from the tree, minimap strips, the line diff | `Bg<T>` |
| `axn-occurrences`, `axn-mark-all`, `axn-compare-load` | select all occurrences, mark all matches, read the second file of a compare | `Bg<T>` |
| `axn-list` | directory listing for the file dialog | same |
| diag | log, crash.log, `kill -USR1` dump, stall watchdog (axross-shared kit) | - |

`Bg<T>` (src/bg.rs) is the only way the GUI starts work: a thread, a cancel flag, a result polled once per
frame; dropping the handle cancels. A snapshot of the text is `Rope::clone()`, O(1), so a job never locks the
document.

## 3. The buffer

`ropey` 1.6 (MIT, no dependencies besides `smallvec`/`str_indices`), with `default-features = false`: only
`\n` is a line break (no CR, no Unicode line separators). That is deliberate:

- Inside the editor the text is always Unicode with `\n` breaks. The file's **encoding** and **line-ending
  style** are metadata on the tab (`Encoding`, `LineEnding`), applied again on save.
- Loading normalises CRLF and lone CR to `\n` while streaming (a CR at the end of one 4 MB block and the LF
  at the start of the next are one CRLF) and counts each style. The dominant style is kept; if more than one
  occurred the tab is marked **mixed** (status bar `LF*`, a notice) and the file is saved in the dominant
  style. This is the one place where a no-edit open-and-save may change bytes, and it is shown. Everything
  else round-trips byte for byte (tests).
- Positions are **char indices** (what ropey is fast at). Highlighting needs bytes and rows: each change
  records a `TsEdit` (byte offsets and row/byte-column points) as it is applied.
- Lines: `line_len` is without the `\n`; a final line without a break is a line.

A `Document` = rope + selections + history + `version` (counts every change; cache key for highlight spans,
search matches and backups).

## 4. Multi-cursor model

`sels: Vec<Sel{anchor, head}>`, kept sorted and non-overlapping (`normalize` merges touching carets). Every
editing command is written for N selections from the start (typing, Enter with auto-indent, backspace with
indent stops, delete, word delete, Tab, indent/outdent lines, duplicate/delete/move line, comment toggle,
paste: one line per cursor when the counts match). One path applies them all, `Document::apply(edits)`:
edits are given ascending in the old coordinates, applied back to front, and each selection's new caret is
computed with a running shift. Built on it in phase 3: Ctrl+click and Ctrl+Alt+Up/Down add carets, **Ctrl+D** adds the next occurrence of the
selected text (the first press selects the word; the search is a background step, wrapping, and says "no other
occurrence"), **Ctrl+Shift+L** selects all occurrences (capped at 100 000), and **column (block) selection** is
"one selection per line over the same visual columns" (`cols::column_sels`; columns are visual and tab-aware):
Alt+drag, or Alt+Shift+arrows/Home/End. The block is live only while the document's selections are the ones it
made, so any other selection change ends it. A line shorter than the block gets a caret at its end (it still takes
typing). Note: Notepad++ has Ctrl+D = duplicate line; as asked, Ctrl+D is add-next-occurrence here and duplicate
line is Ctrl+Shift+D.

## 5. Undo

Phase 1: a linear history of **groups**. A group = the changes of one command (all cursors), the selections
before and after, a kind (`Typing`, `Deleting`, `Other`) and a time. Runs of single-character typing (or of
backspaces) within 1.2 s that continue each other, with one cursor, merge into one group. History memory is
budgeted (256 MB of removed/inserted text, oldest dropped). The save point is `clean_at = undo.len()`:
`is_dirty` is exact through undo and redo, and a new edit after undoing past the save point can never look
clean. Saving is async, so the save point is recorded as `history_depth()` when the snapshot is taken.

**Not built: the undo tree** (branches kept when you edit after undo, a history panel). It is not cheap here: undo,
redo, the save point, the typing merge and the memory budget all assume one line of groups, and the sliced
composites below would need a node id scheme too. The history stays linear (an edit after undo drops the redo
side); `Group` is still the node type, so the upgrade stays local to `doc.rs`.

**Composite groups.** A macro run and a sliced replace-all are many small steps that must undo as one:
`begin_batch` / `end_batch(marker)` merge the groups made since the marker into one `Group` whose later steps are
kept in `tail` (each step's coordinates follow the one before; undo walks them backwards, redo forwards). A big
composite is also **undone and redone in slices** (`undo_sliced` / `redo_sliced` / `continue_slice`, 8 ms a frame,
the text is locked meanwhile), so taking back half a million replacements never stalls a frame.

**Anchors.** `Document::anchors` holds bookmarks (a line's start), marks (ranges) and folded lines (a line's
start); every change passes through `apply_change`, which shifts them, so they follow edits, undo and redo.

Random-edit property test: any sequence of edits undoes back to the start text and redoes to the end text.

## 6. The view

`editor.rs` paints the text itself instead of using egui's `TextEdit` (which lays out the whole text, has no
multi-cursor, no gutter and no huge-file path):

- A **monospace grid**: `cw` (glyph width of `M`) and `lh` (row height x 1.38). Visual column = running sum
  of cell widths (tab to the next stop, East-Asian wide = 2, combining = 0). Runs of one colour are drawn as
  one text string; exotic glyphs one by one at their own cell, so positions never drift.
- Only the **visible lines** are touched per frame, and only the visible columns of a line. A 10 MB single
  line costs the same as a short one (selection/caret maths scans the line only up to the needed column).
- **Own scrolling**: `top: f64` in lines, `left_px: f32`, own scrollbars. egui's `ScrollArea` would need a
  content height of lines x lh, which f32 cannot hold for a billion lines. The same widget code path shows a
  huge file.
- Layers: ground, current line, search matches, selections, text, gutter, carets (blink, 250 ms repaint only
  while focused), scrollbars.
- Input: `Event::Text/Ime/Paste/Copy/Cut/Key`, mouse press/drag/double/triple click, wheel, Ctrl+wheel zoom.
  Shortcuts that belong to the app (Ctrl+S, O, N, W, F, H, G, F3, Ctrl+Tab) are consumed before the editor
  sees them. Clipboard copy is refused above 64 M chars (a message, not a stall).
- The minimap (phase 3, section 14) and split view (section 13) reuse this widget with a second `View`.

## 7. Highlighting

tree-sitter 0.27 (MIT) plus one MIT grammar crate per language; the highlight queries come from the grammar
crates (`HIGHLIGHTS_QUERY`; TypeScript = JavaScript + TypeScript, C++ = C + C++). Pipeline:

1. After each edit the GUI feeds the document's `TsEdit`s to its `Highlighter` and calls `sync(rope.clone())`.
   `sync` puts one pending job per document into a map (a newer job replaces an older one that was not taken
   yet, and carries its edits).
2. The single worker thread keeps, per document, a `Parser` and the last `Tree`. It applies the job's edits
   (`Tree::edit`) and re-parses **incrementally** from the rope's chunks (`Parser::parse_with_options`, text
   callback = `rope.chunk_at_byte`). The progress callback aborts the parse as soon as a newer job exists;
   the half-edited tree stays the base of the next job.
3. The finished tree is sent back (`Tree` is a cheap copy). The GUI applies the edits made after that job
   to its copy, so spans stay at the right place between parses.
4. **Viewport first**: spans come from a `QueryCursor` limited to the byte range of the visible lines
   (`set_byte_range`), with the rope as `TextProvider` (so `#match?`/`#eq?` predicates work). Captures are
   mapped to 19 classes (`lang::Class`) and painted per cell; later captures win. Cached per (generation,
   version, first/last line).
5. Before the first tree arrives (well under a second for normal files) the text is plain, never blocked.

Limits: no parse above 48 MB; the huge-file viewer is plain text; no language injections yet (HTML script/style,
Markdown fenced code), later via `injections.scm` and included ranges. Unknown or missing grammar: plain text.
The language comes from the file name/extension, then a `#!` or `<?xml`/doctype first line; the status bar
overrides it.

Languages in phase 1 (the 15 asked for, 18 grammars because TypeScript has TS and TSX and C/C++ are two): Rust, Python,
JavaScript, TypeScript, TSX, C, C++, Java, Go, Shell/Bash, JSON, YAML, TOML, Markdown, HTML, CSS, SQL, XML.
Every one is covered by a test that its query compiles against the grammar and produces spans.

### Languages added in phase 3 (52 in all)

34 more grammars, each licence read on crates.io (all MIT except Elixir 0.3.5 and INI 1.4.0, Apache-2.0; none
younger than 14 days: PHP 0.25.2, not 0.25.3, and Scala 0.26.14, not 0.26.15, were pinned back). Added: C#, CMake,
Dart, Diff, Elixir, ERB/EJS, Erlang, Fortran, Haskell, INI, Lua, Makefile, Nix, Objective-C, OCaml, PHP,
PowerShell, Protocol Buffers, R, Ruby, Scala, Swift, Zig, Julia, D, GLSL, Nginx, Gleam, Odin, Elm, Jsonnet, Typst,
VHDL, Pascal. Five of them (Julia, D, GLSL, Nginx and Pascal) do not export their highlight query as a constant;
`queries/*.scm` holds a verbatim copy of the crate's `queries/highlights.scm` with a NOTICE (source, version,
licence). Every one is covered by `the_other_languages_highlight_something_too` (parse + spans) and by the
query-compiles test. Left out on purpose: **GraphQL** (the published crate has no query), **Solidity** (its query
does not compile against the runtime), **Perl** and **Clojure** (they pull a second tree-sitter runtime),
**Kotlin, HCL, Groovy, LaTeX, Common Lisp, reStructuredText** (no highlight query in the crate), **Dockerfile,
BibTeX, Vim, SCSS, Fish** (old runtime API), **asm** (a build dependency that downloads tools), **jq**
(GPL-3.0-or-later).

### Roadmap to ~50 languages (the first list)

Adding a language = a dependency line, one `Lang` variant, an extension list, a test sample; each crate goes
through the gate first. Candidates, all MIT unless noted, licence read from crates.io on 2026-12-26 (re-checked
at the gate): C#, Ruby, PHP, Lua, Swift, Kotlin (`-kotlin-ng`), Scala, Haskell, OCaml, Elixir (Apache-2.0),
Erlang, Zig, R, Julia, Perl, PowerShell, Dockerfile, Makefile, CMake, Nix, Diff, INI (Apache-2.0), LaTeX,
Vim script, GraphQL, Protobuf, HCL/Terraform (Apache-2.0), SCSS, Objective-C, Assembly, D, Regex, Groovy,
Dart, Clojure, Fortran, GLSL, Common Lisp, Nginx, Fish, BibTeX, reStructuredText, JSDoc, Embedded
template. Two of them need a look first: `tree-sitter-svelte`/`-vue` on crates.io are old (2022); skipped
unless a maintained crate exists. Only licences MIT, Apache-2.0, BSD and ISC are accepted; anything GPL-ish
is out. Very young releases (under 14 days, e.g. c-sharp 0.25.1 and php 0.26.0 today) wait for the age rule
or take the previous version.

### 7a. The highlight helper process (fix round 1)

No grammar runs in the editor process. `hlproc.rs` starts the helper (the same executable with `--highlight-helper`; development
builds also take an `axn-highlight-helper` binary next to it, which the tests use; no helper means plain text) and talks to it over pipes: a job is the text of one document, its
edits and the byte ranges the window shows; the answer is spans for those ranges and the fold ranges. One request is in flight at a
time, so a watchdog (parse deadline 4 s inside the helper, kill after 12 s more) knows what the helper is busy with; a newer text of the
same document cancels the running parse. A crash (SIGSEGV in a C scanner), a timeout or an out-of-memory only turns that one document
into plain text with a notice (`Highlighter::failed`), the helper restarts for the next one. The helper has no core dump, an address
space limit of 3 GiB and an LRU budget for the trees it keeps; closing a tab tells it to forget the document. The window never waits:
`Highlighter::spans` answers from the spans it has (moved along with every edit since) and asks for a range it lacks.
Limits: the helper is not sandboxed beyond that (no seccomp), it runs with the user's rights; a hostile file can at most make its own
document plain text.

## 8. Large files

Three tiers by size, so the common case stays simple and the extreme case stays safe:

| Size | Tier | How |
|---|---|---|
| up to 128 MB (setting) | **Text tab**: rope in memory | `loader::load` on a thread, 4 MB blocks, streaming decode + EOL normalise into a `RopeBuilder`, progress bar and Cancel in the tab. Highlighting up to 48 MB. |
| above, ASCII-compatible | **Large view**: read-only, nothing loaded | `large::LargeFile`: an index thread reads 8 MB blocks with `memchr` and keeps the offset of every 256th line (about 1 MB per 10 GB of 80-byte lines); the window asks a reader thread for just the visible lines (`pread` from the nearest checkpoint, at most one screenful plus padding); lines longer than 16 KB are cut with a marker so a 3 GB single line is harmless. The view is usable at once, the line count and scrollbar grow while indexing. Find streams the file in blocks (regex on bytes) with cancel and progress. Go to line and "match -> line" use the index. |
| any (below 2 GB), on request | **Edit**: "Edit (load into memory)" button | The same loader as the first tier, in the background; the tab turns into a text tab when done. |

UTF-16 files are never opened in the large view (not ASCII-compatible): they take the loader. Decisions and limits:

- Memory-mapping is not used: it needs `unsafe` or a crate, and a page fault on a network share would block the
  GUI thread invisibly. Positional reads on worker threads give the same speed with a time bound.
- True lazy editing of a huge file (a **piece table** over the original file: original pieces point at file
  ranges, edits live in an append-only add buffer, save streams pieces) is the planned upgrade of tier 2;
  `LargeFile::read_lines` is already the "read a range of the original" primitive it needs. Not in v1.
- A regex match that crosses an 8 MB search block boundary is found only when it lies within one line.
- Rope search windows (section 11) have the same limit, 64 lines of overlap.

## 9. Encodings and line endings

`encoding.rs`, with `encoding_rs` (Mozilla; (Apache-2.0 OR MIT) AND BSD-3-Clause) for UTF-8/UTF-16/Windows-1252
decoding and Windows-1252 encoding; ISO-8859-1 is a trivial own mapping; UTF-16 encoding is own code (`encoding_rs`
does not encode UTF-16).

- **Detection** (first 64 KB): BOM (UTF-8, UTF-16 LE/BE) -> valid UTF-8 (a sequence cut by the end of the sample
  is allowed) -> UTF-16 without BOM (NUL in every other byte of at least 30% and none in the other
  parity) -> a sample with other NULs is a binary file, shown byte for byte as ISO-8859-1 with a notice ->
  otherwise Windows-1252.
- **No lossy decode, ever.** If bytes after the sample turn out not to be valid in the detected encoding, the
  whole file is read again as Windows-1252 (notice: "opened as Windows-1252, so no byte is changed on save").
- **Save refuses what the encoding cannot hold** (`the character '€' cannot be saved as ISO-8859-1`), the old
  file stays, no temp file is left.
- Status bar menus: **Save as** (change the encoding of the tab; marks it modified) and **Reopen with**
  (decode the disk file again with another encoding; only when there are no edits). Same for line endings.
- A BOM is part of the `Encoding` value (`UTF-8` vs `UTF-8 BOM`) and is preserved.

## 10. Session persistence

`session.rs`, in `$XDG_STATE_HOME/axross-notepad/` (settings in `$XDG_CONFIG_HOME/axross-notepad/`):

- `session.json`: per tab id, path or untitled title, selections, scroll line/column, language, encoding, EOL,
  dirty flag, the file stamp (mtime ns + length), pinned; the active tab; id counters.
- `backups/<id>.txt`: the full text of every tab that is dirty or an untitled tab with content, UTF-8 with LF,
  mode 0600. Written from a rope snapshot on a worker (every 2 s while typing, and 0.5 s after a tab change),
  and synchronously on exit.
- All writes are temp file + fsync + rename. A damaged `session.json` is moved to `session.json.bad`, never
  fatal. Backups of closed tabs are garbage-collected.
- Restore: files that still exist are opened (in the background) and, if the tab was dirty, the backup text is
  applied **as one undoable edit on top of the disk text** (undo goes back to the file; the tab is dirty; if the
  file changed meanwhile a notice says so). Files gone from disk keep their text with a notice. Untitled
  buffers come back as they were. Closing a dirty tab asks (Save / Don't save / Cancel); quitting does not ask,
  because nothing is lost.
- External change: a stat poll (3 s, worker). A clean tab reloads silently (cursor kept); a dirty tab shows a
  notice with "Reload from disk".

## 11. Search engine

Phase 1 (built): regex find/replace in the current document. `regex` crate (MIT/Apache-2.0) with the options
case, whole word (`\b(?:...)\b`), literal (escaped) or regex, always multi-line anchors.

- **No copy of the whole text.** The rope is searched in windows of 2048 lines (bounded to 4 MB of chars) plus
  64 lines of overlap: a window's text is copied once, `find_at` runs on it, only matches that start in the
  main part count, the next window starts where the main part ended. Cost is proportional to what is searched.
  Backward search walks windows backward and takes the last match.
- Everything runs on a thread over `rope.clone()`, with a cancel flag; the bar shows a spinner and Cancel. The
  match count is a separate cancellable job restarted when the text or options change; the highlighted matches
  in the viewport come from `matches_in` (one copy of just the visible lines).
- **Replace** expands `$1`/`${name}` through `Captures::expand` (regex mode); replace-all computes all edits on a
  thread against the version it started from, then applies them as **one undo step** on the GUI thread only if
  the version is unchanged (else it says so and does nothing).

Phase 2 (built):

- **Find in files** (`fif.rs`, no GUI types). `walk` is one thread (std only): a stack of folders, each folder's
  entries filtered by the include and exclude globs (`glob.rs`: `*`, `**`, `?`, `[a-z]`, `{a,b}`, case-insensitive;
  a pattern without `/` is tested against the name, one with `/` against the path below the folder), hidden names
  skipped unless asked, **symlinked folders never followed** (no loops), symlinked files read. Paths go through a
  bounded channel (512, backpressure) to `min(4, cores - 1)` searcher threads. A searcher first reads 8 KB: a NUL in
  a file that is not UTF-16 means binary, counted and skipped; above the size cap (default 32 MB, a field in the
  panel) the file is counted as large and skipped (a 4 GB log belongs in the large-file view). Then it reads the
  file whole. Plain UTF-8 with LF breaks and no BOM (the common case) is searched in the buffer it was read into,
  with no copy; anything else goes through the loader's decoder (detection, BOM, UTF-16, Windows-1252 fallback,
  CRLF/CR normalised), so line numbers and offsets are those of the editor. One `FileHits` (up to 5000 hits, with
  line, column, byte range and a preview cut around the match) is sent per file that has a hit; the panel takes at
  most 200 a frame. Counters (files seen/searched, binary, large, hits, bytes) are atomics. Cancel is one flag
  checked per folder and per file; dropping the job cancels it. **Open buffers are searched from their rope**, not
  from the disk, and carry the document version they were searched at.
- **Replace in files**: the panel shows the replacement beside every hit (old text struck through, new text in
  green; for a regex the captures are expanded on the preview line), a checkbox per file and per hit, and a button
  that needs two clicks ("Click again: replace 6 in 3 files"). Files that are **not open** go to a worker
  (`start_replace`): each file's stamp (mtime, length) must be the one searched, each chosen hit is matched again
  at its offset (`replacement_edits`), a file with mixed line endings is refused (it would change bytes), and the
  text is written back with its own encoding and EOL through the loader's temp-file-fsync-rename. A changed file
  is "not touched". Files that **are open** get their edits through the document: computed on a worker against
  the rope snapshot, then applied by the sliced edit job below as one undo step; if the buffer changed since the
  search the file is skipped. Per-file outcomes show in the list; a summary line closes the run.
- **Sliced apply** (`EditJob`): edits are applied from the end of the text to the start (so the coordinates of the
  ones still waiting stay valid) in chunks of 2000, for at most 8 ms a frame, then merged into one undo step. Used
  by replace-all (500 000 matches take a few seconds and no frame above 65 ms) and by replace in open files. The
  status bar shows the progress; the text is locked while it runs.
- `search::find_all` is one pass over the windows (each copied once); before, it searched once per match, which was
  quadratic for many matches. `find_next_limited` stops after a number of windows, so a macro's search keeps its
  time slice.
- **Marks and bookmarks**: anchors in `Document::anchors` (section 5). Ctrl+F2 toggles, F2 / Shift+F2 move (wrapping),
  Ctrl+Shift+F2 clears, a dot in the gutter (click the gutter's left column to toggle), the Bookmarks tab lists all
  bookmarks of all open files. "Mark all" (Ctrl+M, the find bar's button, or the selected text) paints every match in a
  second colour (cap 200 000) and keeps the ranges as anchors; Ctrl+Shift+M clears; the Marks tab lists them.
  Bookmarks, marks and folded lines are saved in the session.
- **Results panel** (`results.rs`): one bottom panel, resizable, with three tabs. A hit row is
  `line:col  text`; a click or double click opens the file (or switches to its tab) and selects the match; the list is
  virtualised (`show_rows`), so 100 000 hits cost the same as ten.

## 12. Macros (built)

A macro is a recorded list of **editor commands**, not key codes: `enum Command { Insert(String), Newline,
Backspace, DeleteForward, DeleteWord(back/fwd), Tab(outdent), Move(Motion, extend), SelectAll, DuplicateLine,
DeleteLine, MoveLines(dir), ToggleComment, Undo, Redo, Find(next/prev), ReplaceCurrent, ... }`. Today the editor
already routes input to these `Document` methods; phase 3 makes the router go through `Command` so a recorder can
tap it. Replay = run the list N times (or until the end of file) as ONE undo step, on the GUI thread but in
slices of at most 8 ms per frame so a macro run 10 000 times never stalls a frame. Macros are saved as JSON
(`macros.json`, named, optional shortcut), listed in a Macro menu; the current recording shows a red dot in the
status bar. Recording stores `Insert` text, not scancodes, so keyboard layouts do not matter.

As built: `macros.rs` (core) has `Command`, `exec`, `Recorder` (typed text in a row becomes one `Insert`), `Run` and
`Macro`. The editor's key handler builds a `Command` for every key and runs it through `exec`, so what is recorded is
what ran. Ctrl+Shift+R records, Ctrl+Shift+P plays once; "Run multiple times..." and "Run to the end of the file" are
in the Macro menu; "Save the recorded macro..." names it (`macros.json` in the config folder), saved macros run from
the menu. `Run::step(budget)` runs commands for 8 ms a frame; the whole run is one undo step (`begin_batch`).
**To the end of the file** means: repeat until a pass leaves the caret on the same line (the macro does not move
down) or on the last line, ignoring the empty line after a final line break; a failing search ends any run. Search
commands (find next/previous, replace, add next occurrence) need the window's search state, so `Run` hands them
back and the application does them with `find_next_limited` (a few windows a slice). Esc or the status bar's Stop
cancels a run (what ran stays, as one undo step).

## 13. Split view (built)

One `Document` per tab (in the tab), any number of `View`s (scroll, `left_px`, `max_vcols`, focus, span cache).
Today a `TextTab` has one `View`; the split adds `views: [View; 2]` and `split: None | Vertical | Horizontal`,
the editor widget draws a view given the document, selections stay in the document (shared by both views of
the same text, which is what "same file in two panes" means; the second pane may keep its own caret later by
moving `sels` into the `View`). Two different files = two tabs shown side by side: the split holds
`(tab_a, tab_b)`. Drag the divider, Ctrl+K Ctrl+... style shortcuts, "close split". Highlighting is per document,
so both panes share one parse.

As built: `App::split` (other tab or the same text, side by side or stacked, ratio, sync). The second pane of the
same text swaps `view` and `view2` of the tab around the ordinary `text_editor` call (so the widget has one code
path), another text is taken out of its tab for the frame and put back. View > Split right (Ctrl+\), Split down,
"Show another file beside", Synchronised scrolling (whichever pane moved drags the other by the same number of
rows). The divider drags. Closing the other tab ends the split.

## 14. Folding and minimap (built)

- **Folding source**: tree-sitter. For each language a small set of node kinds that fold (`block`,
  `function_item`, `class_body`, `object`, `array`, `element`, ... in a per-language table next to the query);
  a fold = (start line, end line) of such a node when it spans at least 2 lines. Computed from the tree on the
  GUI thread only for the visible range plus a cheap walk limited by a time budget, cached per tree generation.
  Fallback without grammar or with a failed parse: **indent folding** (a line folds the following more indented
  lines). Folded ranges are `Vec<(line_start, line_end)>` kept through edits like bookmarks; drawing skips the
  folded lines (the view maps visible row -> line), gutter triangles, "fold all / unfold all / fold level N",
  and the fold state is part of the session.
- **Minimap**: a 90 px column on the right. Each document line is drawn as 1 px tall, 1 px per 2 chars wide
  coloured blocks from the same `Class` spans (not glyphs). Rendering is incremental: a texture strip is built
  per 256-line chunk on a worker from the rope and the span query, cached by (chunk, version), so 1 M lines are
  never drawn at once; the visible chunks only are uploaded. The viewport rectangle is drag-able; click jumps.
  Above 200 k lines it switches to sampling (every n-th line). Off in the huge-file view.

As built, folding: `fold.rs`. One generic rule instead of a table per language: every named tree node that begins on
one line and ends on a later one is a fold; for each start line the outermost wins; when the node's last line holds
only closers (`}`, `)`, `]`, `end`, `fi`, ...) that line stays visible (`Fold { start, hide_to }` hides
`start+1..=hide_to`). Without a tree (plain text) or with a tree that gives nothing: indentation folds, one pass with
a stack. The worker (`axn-folds`) recomputes the ranges whenever the text or the tree is newer. The folded state is
`anchors.folded` (line starts), turned into a `Hidden` map (sorted ranges with `next`/`prev`/`rows_between`) each
frame, so the view, the scroll arithmetic, mouse hit tests and the caret all work in visible rows. A caret that lands
in a fold opens it (once the ranges are current, so an edit cannot lose the fold); Fold all moves carets out of the
folds. Gutter: a bookmark column, the numbers, a chevron on every fold start (click toggles); a folded line shows a
chip with the number of hidden lines (click opens). Alt+0 folds all, Alt+Shift+0 unfolds all.

As built, minimap: strips of 128 lines x 100 px (one pixel per character cell, 2 px per line, the upper pixel row
full, the lower softer) rendered by `minimap::render` on a worker from the rope and the tree's spans, uploaded as
textures, cached by (chunk, text version, parse generation); only the chunks in and around the window are kept; the
stale texture is shown until the new one arrives. The box shows the window's part of the text; click or drag
scrolls. Setting `minimap` (View menu). For a text taller than the panel the strip scrolls proportionally.

## 15. Diff (compare two files) (built)

`similar` (Apache-2.0, by Armin Ronacher; gate first, 3.2.1 or newer than 14 days): line diff with the Myers
algorithm and a deadline (`DiffOptions::deadline`), then inline (word/char) diff only inside changed hunks. Both
inputs are rope snapshots turned into `Vec<&str>`-like line lists on a worker (cap: 2 million lines, a message
beyond). The result is a list of hunks (`Equal/Delete/Insert/Replace` with line ranges). The diff tab shows two
aligned panes (the same editor widget, filler rows where the other side has lines), synchronous scrolling,
changed-line backgrounds (green/red from the palette's `ok_soft`/`bad_soft`), inline highlights, a thin overview
strip with the hunks, Next/Previous change, and "copy this change to the other side". Comparing an open tab with
its file on disk and with a saved backup uses the same view. A worker recomputes the diff after edits (debounced).

As built: `diff.rs` (core) on `similar` 3.2.1 (Myers, 8 s limit; the crate has no cancel hook, so a dropped job runs
to its limit and is discarded). The compare tab **owns copies** of both texts (snapshots of the tabs, or a file read
by the loader on a worker), so the diff is stable while the tabs go on; "Save left / Save right" write a side to its
file (atomic, with its encoding and EOL; an open tab then reloads through the external-change poll). Rows: Equal,
Left only, Right only, Changed (the two lines are paired; the characters that differ are marked with a char diff
capped at 1500 chars). Hunks are the runs of non-equal rows. The arrows between the panes copy a hunk to the other
side (`copy_lines_edit`, one undo step, Ctrl+Z in the compare tab undoes the last one); Alt+Down / Alt+Up (and the
toolbar) step through the changes, wrapping; the strip at the right shows every change and scrolls. Compare menu:
with the file on disk, with another tab, with a file. Text of both sides is syntax coloured. More than 2 million
lines is refused with a message.

## 16. Theming

`theme.rs` = axross-wifi-manager's Hallmark "Console" tokens (paper/ink/accent amber/cool blue, sRGB from the OKLCH
spec) plus a **syntax palette** per mode. Dark (graphite `#0d1013`, the default) and light (paper `#f7f5f1`, editor
ground `#fdfcf9`). Amber is "you" (caret, selection ring, primary buttons, active tab), cool blue is data. No
shadows, no gradients. Fonts are egui's bundled Hack (code) and Ubuntu-Light (UI). The tests check WCAG AA
(4.5:1) for every syntax colour on the editor ground in both modes and 7:1 for text on selection and on the active
match. The mode is a setting (`settings.json`), switchable with the Dark/Light control in the menu bar; the window
icon, `app_id` and `.desktop` follow the dock-icon rules (`io.github.c0decave.axross-notepad`).

## 17. No-freeze policy and tests

| Path | Budget | Test |
|---|---|---|
| frame (draw + input) in any state | 250 ms hard limit in tests on a debug build (typical: a few ms) | `until()` asserts it on every frame of the tests below |
| open a 100 MB text | frames stay under budget while loading | `a_100_mb_text_loads_in_the_background_and_edits_smoothly` |
| scroll, jump, type in a 100 MB rope | each frame under budget | same |
| search in 100 MB (hit far away; no hit) | frames under budget, result correct, cancellable | same |
| open 1 GB (ignored by default, generated in a temp folder, removed after) | usable at once; index; scroll to 5 positions; search near the end; load into memory; type | `large_file_never_freezes_the_window` |
| save | on a worker; progress; temp file + rename | `open_edit_save_roundtrip...` |
| file dialog listing | worker | by construction (`Picker` only polls) |
| diag watchdog | the axross diag kit reports a GUI thread stuck for seconds (log, crash.log, USR1 dump) | kit tests |
| find in files, 50 000 files / 2 GB | frames under 250 ms | `find_in_files_over_a_huge_tree_never_freezes` (ignored; generated under the temp folder, removed) |
| find and replace in 3 000 files / 90 MB | frames under 250 ms | `find_and_replace_in_a_big_tree_never_freezes` |
| replace-all with 500 000 matches, then undo | frames under 250 ms (sliced apply, sliced undo) | `replace_all_with_half_a_million_matches_is_sliced` |
| minimap while scrolling a million lines; compare of two 300 000-line texts | frames under 250 ms | `minimap_and_compare_on_large_texts_never_freeze` |
| macro to the end of a 135 000-line file; undo and redo of the run | frames under 250 ms | `macro_replay_over_100k_lines_never_freezes` |

Measured on the build machine (4 cores shared with other jobs, debug profile, page cache warm; timings vary by a
factor of two with the load and will be better in release): find in 50 000 files / 2.0 GB took 5.7 s with a worst
frame of 30 ms (516 hits, cancel in microseconds; before the copy-free path for plain UTF-8 it took 44 s); 3 000 files /
90 MB: 0.2 s, worst frame under 1 ms, replace in 273 files 0.6 to 0.7 s; 500 000 replacements 5 to 10 s with a worst
frame of 65 to 145 ms, their undo 3 to 9 s with a worst frame of 30 to 85 ms; a million lines opened with a worst frame
of 5 to 25 ms, minimap scrolling 16 to 25 ms; diff of 2 x 300 000 lines 0.5 to 0.9 s, worst frame 80 to 105 ms; macro over
135 544 lines 12 s, worst frame 146 to 159 ms, undo 2.5 s and redo 1.4 to 2.7 s with worst frames of 38 to 46 ms. The
1 GB file: indexed in 0.3 s (worst frame 3 ms), scrolling 2 ms, search near the end 0.16 s, "Edit" loads it in 14.5 s
(worst frame 11 ms), typing in it 2 ms.

Known edges (documented, not hidden): Select-all + copy of a gigabyte is refused above 64 M chars; replacing a
huge selection copies it into the undo group once; a single huge replacement (one edit
that removes or inserts hundreds of megabytes) is still one step. Replace-all, a macro run and their undo are sliced.

## 18. Dependencies and licences

Direct, as of phase 1. All passed the gate (below).

| Crate | Version | Licence | Why |
|---|---|---|---|
| ropey | 1.6.1 | MIT | rope text buffer |
| regex (+ regex-automata, regex-syntax, aho-corasick) | 1.13.2 | MIT OR Apache-2.0 | search |
| encoding_rs | 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause | decoding, Windows-1252 |
| memchr | 2.8.3 | Unlicense OR MIT | newline scan of huge files |
| tree-sitter | 0.27.2 | MIT | incremental parser |
| tree-sitter-{rust 0.24.2, python 0.25.0, javascript 0.25.0, typescript 0.23.2, c 0.24.2, cpp 0.23.4, java 0.23.5, go 0.25.0, bash 0.25.1, json 0.24.8, yaml 0.7.2, toml-ng 0.7.0, md 0.5.4, html 0.23.2, css 0.25.0, sequel 0.3.13, xml 0.7.0} | as listed | all MIT | grammars (C sources compiled by `cc`) |
| eframe, egui | 0.37.0 | MIT OR Apache-2.0 | window and drawing (glow backend, X11 + Wayland) |
| serde, serde_json | 1.0.228 / 1.0.157 | MIT OR Apache-2.0 | session and settings |
| png | 0.18.1 | MIT OR Apache-2.0 | window icon decode, screenshots |
| log, libc | 0.4.35 / 0.2.191 | MIT OR Apache-2.0 | diag kit, detach |
| egui_kittest (dev) | 0.37.0 | MIT OR Apache-2.0 | GUI tests |

Added in phase 3: `similar` 3.2.1 (Apache-2.0, Armin Ronacher, GitHub trusted publishing; 3.3.0 was 14 days old
on the day, so the lock stays on 3.2.1; its optional `bstr` is in the lock, not compiled) and the 34 grammar crates of
section 7 (all through the gate: `build.rs` read, C sources and Rust sources grepped for process, network,
environment and file-system use, YARA/GuardDog results read; the only YARA hits were a thread spawn in `similar`'s
test helper and a text match in a `grammar.js`). The gate now reads `363 crates, 0 problems - PASSED`. Not used on purpose: a native
file-dialog crate (own `picker.rs`), `memmap2`, `chardetng` (own detection, section 9), `ignore`/`globset` (own
small glob matcher for find in files, to keep the set lean; reconsider if `.gitignore` semantics prove hard).

The system clipboard (eframe's `clipboard` feature, enabled after a bug report: without it Ctrl+C/X/V did nothing) adds six
crates, reviewed by reading their sources against the version already in the lock where there is one: `calloop` 0.14.5
(0.13.0 stays for winit; event loop, `unsafe` only for fd borrowing, signalfd and epoll), `calloop-wayland-source` 0.4.1,
`smithay-client-toolkit` 0.20.0 (its `build.rs` only runs pkg-config for the optional `xkbcommon` feature),
`smithay-clipboard` 0.7.3 (the Wayland data-offer pipes; `unsafe` for the foreign display pointer and `O_NONBLOCK`) and the
generated protocol crates `wayland-protocols-experimental` and `wayland-protocols-misc`. None has a proc-macro of its own, network, process or
file-system access beyond its pipes, or a binary; all are older than 14 days. The gate reads `369 crates, 0 problems - PASSED`.
`arboard` (already in the lock through egui-winit) is also a dev-dependency, for the end-to-end check
(`scripts/e2e_clipboard_x11.py`: Xvfb, XTEST keys, a second client reads and writes the clipboard).

Gate (`security/`): `supply-chain-cargo.toml` + one reviewed JSON per crate in `cargo_baseline/`. Entries for
crates already reviewed by another axross project were copied (same name, same version, same SHA-256 of the
`.crate`). 28 packages were new and reviewed by hand: for each the `.crate` was fetched, the `build.rs` read
(all grammars only call `cc::Build` on `parser.c`/`scanner.c`; tree-sitter itself compiles `lib.c`;
`encoding_rs` prints a cfg), the sources grepped for process, network, environment and file-system use (none), the
YARA/GuardDog scan results read (ropey, regex-automata, regex-syntax: `capability_process_spawn` is a text hit
without any `std::process`; tree-sitter-sequel: `lolbas_net` is a substring of SQL keywords in the grammar
tables), publisher and licence checked (tree-sitter and tree-sitter-language publish with GitHub trusted
publishing). Result: `327 crates, 0 problems - PASSED` with `--require-osv` and the scanners. Two lock decisions:
serde 1.0.229 is **yanked** on crates.io, so the lock uses 1.0.228; tree-sitter 0.27.3 is 12 days old, so the lock
uses 0.27.2. Before every release: the full lock diff and audit (feedback rule), and the gate in CI before any
build.

## 19. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| Own text widget: IME, bidi, complex scripts, accessibility | wrong caret with combining/RTL text; screen readers see nothing | cell grid handles wide/combining; IME commit supported (pre-edit not yet); the editor builds an AccessKit text-input node (label, line, position; tested in the harness), but the platform adapter (eframe's `accesskit` feature: about 66 more crates, among them zbus, atspi and windows) has not passed the supply-chain gate, so **no screen reader sees it in v1** (known gap, the biggest UX debt versus a native widget; enable the feature once those crates are reviewed) |
| tree-sitter grammar quality and query drift (a crate update breaks a query) | colours missing for a language | `every_language_has_a_grammar_and_a_working_query` and a spans test per language in CI; pinned versions via the lock |
| C compilation of ~50 grammars | build time, binary size (about 1-2 MB per grammar), disk | opt-in cargo features per language group if the binary grows past a budget; release uses thin LTO and strip |
| Huge-file view is read-only | users expect to edit a 3 GB log | "Edit (load into memory)" up to 2 GB; piece table is the planned answer |
| Clipboard on gigantic selections touches the GUI thread | a stall in extreme cases | caps and messages (64 M chars); replace-all, macro runs and their undo are sliced now |
| Save through temp+rename changes inode, ownership, hard links, ACLs | surprises on special files | permission bits copied; symlinks written through; in-place write fallback when the folder is not writable; hard links and ownership documented as not kept |
| Mixed line endings are normalised on save | silent byte changes | shown in the status bar and a notice; the user can pick the style |
| Unsaved text on disk | privacy | private folder, mode 0600, removed with the tab, never logged |
| eframe/egui API churn (0.37 now) | upgrade cost | all egui calls in two crates; version pinned; same version as the other axross tools |
| Search windows miss multi-line matches longer than the overlap | false negatives | documented; overlap is a constant; the count job uses the same code so counts agree with navigation |
| Diag kit copies | drift | `kit.lock` + `kit_sync check` in CI |

## 20. Roadmap

1. **Phase 1 (done):** core editing, find/replace in the file, tests, screenshots.
2. **Phase 2 (done):** find in files with the results panel, bookmarks and marks, replace in files, time-sliced
   replace-all. Left: search history, "search in selection", `.gitignore` support in find in files.
3. **Phase 3 (done):** column selection and add-next-occurrence, macros, split view, folding, minimap, diff, 34 more
   grammars. Left: the undo tree (section 5), language injections, minimap click-and-hold preview, per-pane carets.
4. **Before any release:** the complete independent review, the full dependency audit, binaries and every release
   channel, README and long README, packaging (.desktop, icons, AppImage/deb/rpm), `ci.yml` pushed (needs the
   host's approval).
5. **Later:** plugins, completion, spell check, hex view, SFTP through axross.
