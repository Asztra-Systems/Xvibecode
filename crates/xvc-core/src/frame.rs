//! What the system would draw around a window that has a frame of its own.

use floem::accesskit::Role;
use floem::prelude::*;
use floem::views::DragResizeWindowArea;
use floem::window::ResizeDirection;

use crate::look::{CLOSE_ICON, COPY_ICON, MINUS_ICON, SQUARE_ICON, icon};
use crate::palette::palette;

const CAPTION: f64 = 46.0;
/// How wide all of the [`caption_buttons`] are.
pub const CAPTIONS: f64 = 3.0 * CAPTION;

/// A window without the system's frame is resized by its own edges.
pub fn resize_edges(is_maximized: RwSignal<bool>) -> Vec<DragResizeWindowArea> {
    use ResizeDirection::*;
    const EDGE: f64 = 4.0;
    const CORNER: f64 = 8.0;
    // The corners come last and so lie over the ends of the edges.
    let edges = [North, South, West, East, NorthWest, NorthEast, SouthWest, SouthEast].map(|direction| {
        DragResizeWindowArea::new(direction).style(move |s| {
            let s = s.absolute().apply_if(is_maximized.get(), |s| s.hide());
            match direction {
                North => s.inset_top(0.0).inset_left(0.0).inset_right(0.0).height(EDGE),
                South => s.inset_bottom(0.0).inset_left(0.0).inset_right(0.0).height(EDGE),
                West => s.inset_left(0.0).inset_top(0.0).inset_bottom(0.0).width(EDGE),
                East => s.inset_right(0.0).inset_top(0.0).inset_bottom(0.0).width(EDGE),
                NorthWest => s.inset_left(0.0).inset_top(0.0).size(CORNER, CORNER),
                NorthEast => s.inset_right(0.0).inset_top(0.0).size(CORNER, CORNER),
                SouthWest => s.inset_left(0.0).inset_bottom(0.0).size(CORNER, CORNER),
                SouthEast => s.inset_right(0.0).inset_bottom(0.0).size(CORNER, CORNER),
            }
        })
    });
    edges.into()
}

/// The three buttons at the end of a title bar. As usual the Tab key skips them.
pub fn caption_buttons(is_maximized: RwSignal<bool>) -> impl IntoView {
    let size = move || if is_maximized.get() { (COPY_ICON, "Restore") } else { (SQUARE_ICON, "Maximize") };
    Stack::horizontal()
        .children((
            caption(|| (MINUS_ICON, "Minimize"), false, |window| window.set_minimized(true)),
            caption(size, false, |window| window.toggle_maximized()),
            caption(|| (CLOSE_ICON, "Close"), true, |window| window.request_close()),
        ))
        .style(|s| s.height_full().flex_shrink(0.0))
}

fn caption(
    face: impl Fn() -> (&'static str, &'static str) + Copy + 'static,
    closes: bool,
    action: impl Fn(Window) + 'static,
) -> impl IntoView {
    let hovered = RwSignal::new(false);
    // On its red ground the cross is white in both themes.
    let is_red = move || closes && hovered.get();
    Stack::new()
        .children(icon(move || face().0, 15.0, move |c| if is_red() { Color::WHITE } else { c.muted }))
        .on_event_stop(listener::Click, move |_, _| action(Window::current()))
        .on_event_cont(listener::PointerEnter, move |_, _| hovered.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| hovered.set(false))
        .accessible_role(Role::Button)
        .semantics(move |node| node.set_label(face().1))
        .style(move |s| {
            let s = s.width(CAPTION).height_full().items_center().justify_center();
            s.hover(|s| s.background(if closes { palette().close } else { palette().hover }))
        })
}
