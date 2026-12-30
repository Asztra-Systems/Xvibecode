//! The foundation of a native desktop program on Floem.
//!
//! It knows how a window starts and how what is open is arranged in it. What that is, a
//! program says itself.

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

use floem::prelude::*;
use floem::settle::PendingWork;

pub use button::{Weight, press_button, pressable, weighty};
pub use dock::{Dock, Move};
pub use fonts::{CODE, INTERFACE, register_fonts};
pub use frame::{CAPTIONS, caption_buttons, resize_edges};
pub use grip::grip;
pub use layout::{Group, GroupKey, Key, Layout, Places, Rules, Side, Target};
pub use look::{
    CLOSE_ICON, COPY_ICON, GAP, MINUS_ICON, PULL, SQUARE_ICON, STRIP, focus_ring, icon, outline, pane, raised, scoped,
    semibold, shortened, tip,
};
pub use menu::{MENU_PADDING, MENU_RULE, menu, menu_rule};
pub use palette::{DARK, LIGHT, Palette, palette, rgb, rgba, set_palette};
pub use rows::Rows;
pub use start::{Begun, Graphics, begin, covering, run};
pub use text::{blink_with_keyboard, end_undo_step, undo_by_place};
pub use work_area::{Face, Mark, TabHost, drop_mark, held_label, held_tab, work_area};

/// A number that nothing else has got from here.
pub fn next_id() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Relaxed)
}

/// Run `work` on a thread of its own and `done` with the result on this one.
/// If `scope` has ended by then, the result is dropped.
pub fn background<T: Send + 'static>(
    scope: Scope,
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    let send = scope.create_sender(done);
    // A test can wait for this to end.
    let pending = PendingWork::current().guard("background work");
    std::thread::spawn(move || {
        send(work());
        drop(pending);
    });
}
