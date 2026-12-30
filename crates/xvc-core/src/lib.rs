//! The foundation of a native desktop program on Floem.
//!
//! It knows how a window starts, how it looks, what can be pressed in it and how what is open is arranged. What that
//! is, a program says itself.

mod button;
mod dock;
mod fonts;
mod frame;
#[cfg(windows)]
mod graphics;
mod grip;
mod layout;
mod look;
mod menu;
mod palette;
mod rows;
mod start;
mod text;
mod work_area;

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub use button::{Weight, press_button, pressable, weighty};
pub use dock::{Dock, Move};
pub use fonts::{INTERFACE, register_fonts};
pub use frame::{CAPTIONS, caption_buttons, resize_edges};
pub use grip::grip;
pub use layout::{Group, GroupKey, Key, Layout, Places, Rules, Side, Target};
pub use look::{
    CHECK_ICON, CHEVRON_DOWN_ICON, CHEVRON_RIGHT_ICON, CHEVRON_UP_ICON, CLOSE_ICON, COPY_ICON, FILE_PLUS_ICON,
    FOLDER_ICON, FOLDER_OPEN_ICON, FOLDER_PLUS_ICON, GAP, HISTORY_ICON, MINUS_ICON, PANEL_BOTTOM_ICON, PANEL_LEFT_ICON,
    PLUS_ICON, PULL, REFRESH_CW_ICON, SQUARE_ICON, STRIP, TRIANGLE_ALERT_ICON, focus_ring, icon, outline, pane, raised,
    scoped, semibold, shortened, tip,
};
pub use menu::{MENU_PADDING, MENU_RULE, menu, menu_rule};
pub use palette::{DARK, LIGHT, Palette, palette, rgb, rgba, set_palette};
pub use rows::Rows;
pub use start::{Begun, begin, run};
pub use text::{blink_with_keyboard, end_undo_step, undo_by_place};
pub use work_area::{Face, Mark, TabHost, drop_mark, held_label, held_tab, work_area};

/// A number that nothing else has got from here.
pub fn next_id() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Relaxed)
}
