//! What a desktop program for other people's files needs below its window.
//!
//! Nothing here draws, and nothing here knows which program uses it.

mod files;

pub use files::{Expected, WriteError, create_file, move_without_replacing, patiently, replace_file};
