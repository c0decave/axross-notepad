//! axross-notepad's editor core: no GUI, no globals, everything testable.
#![forbid(unsafe_code)]
#![allow(clippy::collapsible_if)]

pub mod doc;
pub mod encoding;
pub mod highlight;
pub mod lang;
pub mod large;
pub mod loader;
pub mod search;
pub mod session;
pub use regex;
pub use ropey;
