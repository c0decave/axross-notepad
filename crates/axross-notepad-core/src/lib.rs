//! axross-notepad's editor core: no GUI, no globals, everything testable.
#![deny(unsafe_code)]
#![allow(clippy::collapsible_if)]
#![cfg_attr(test, allow(clippy::single_range_in_vec_init))]

pub mod clip;
pub mod cols;
pub mod diff;
pub mod doc;
pub mod encoding;
pub mod fif;
pub mod fold;
pub mod fsops;
pub mod glob;
pub mod highlight;
pub mod hlproc;
pub mod instance;
pub mod lang;
pub mod large;
pub mod loader;
pub mod macros;
pub mod minimap;
pub mod search;
pub mod session;
mod sys;
pub use regex;
pub use ropey;
pub use sys::{attach_parent_console, esc};
