//! The syntax highlighting helper process on its own (the editor itself also runs as one with
//! `--highlight-helper`); used by the tests and the grammar fuzz run.
fn main() {
    axross_notepad_core::hlproc::helper_main()
}
