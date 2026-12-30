//! The foundation of a native desktop program on Floem.
//!
//! It knows how a window starts and how what is open is arranged in it. What that is, a
//! program says itself.

mod fonts;
mod grip;
mod look;
mod palette;

pub use fonts::{CODE, INTERFACE, register_fonts};
pub use grip::grip;
pub use look::{
    CLOSE_ICON, GAP, PULL, STRIP, focus_ring, icon, outline, pane, raised, scoped, semibold, shortened, tip,
};
pub use palette::{DARK, LIGHT, Palette, palette, rgb, rgba, set_palette};
