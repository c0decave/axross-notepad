# Changelog

Release notes for users. How it was built: [docs/HISTORY.md](docs/HISTORY.md).

## Unreleased (0.1.0)

The first release of axross-notepad, a fast text editor in Rust.

- Tabs, session restore (unsaved text included), one window per user.
- Syntax highlighting for 52 languages, folding, minimap, split view, comparing two files.
- Find and replace in files with preview and undo; many cursors, column selection, macros.
- Huge files open at once; loading, saving and searching never freeze the window.
- German, English, Polish and Spanish.
- Quit asks while there is unsaved text. Unsaved text is only deleted when you discard it or once it was saved and
  read back: closing a tab that is still loading asks, reloading an edited file asks, and with "Restore the session"
  off a logout or crash still offers the text at the next start.
- Updates from the signed GitHub releases, off until you turn them on; unsaved text survives an update and a rollback.
- Downloads for Linux (AppImage, tar.gz), macOS (universal, DMG; not signed by Apple) and Windows x64.
