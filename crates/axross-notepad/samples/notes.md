# Notes

A few things I want to remember:

- **Search** is regex all the way: `fn (\w+)` with `${1}` in the replacement
- Big files open read-only at once; *editing* loads them in the background
- Unsaved tabs come back after a restart

> The window never waits for the disk.

```rust
let rope = Rope::from_str("hello");
```
