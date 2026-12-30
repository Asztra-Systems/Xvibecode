//! The foundation of a native desktop program on Floem.
//!
//! It knows how a window starts and how what is open is arranged in it. What that is, a
//! program says itself.

mod fonts;
mod palette;

pub use fonts::{CODE, INTERFACE, register_fonts};
pub use palette::{DARK, LIGHT, Palette, palette, rgb, rgba, set_palette};
