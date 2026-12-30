use floem::ViewId;
use floem::accesskit::Role;
use floem::event::EventPropagation;
use floem::kurbo::Point;
use floem::prelude::*;
use floem::style::FocusScope;
use floem::view::AnyView;

use crate::look::raised;
use crate::palette::palette;

/// Around all that is in a menu.
pub const MENU_PADDING: f64 = 5.0;
/// How much of its height a [`menu_rule`] takes.
pub const MENU_RULE: f64 = 11.0;

/// The line between two groups of rows.
pub fn menu_rule() -> impl IntoView {
    let around = (MENU_RULE - 1.0) / 2.0;
    Empty::new().style(move |s| s.width_full().height(1.0).margin_vert(around).background(palette().border))
}

/// Things to choose from, in front of everything else and with the upper left corner there. `rows` are those of the
/// `parts` that can be chosen. The keyboard starts at the one that `start` counts to, the arrow keys go round
/// them, the Tab key stays among them, and Escape means `close`. A program closes it itself when one is chosen.
pub fn menu(
    at: Point,
    width: f64,
    parts: Vec<AnyView>,
    rows: Vec<ViewId>,
    start: usize,
    close: impl Fn() + 'static,
) -> Stack {
    let first = rows.get(start).copied();
    let begin = move || {
        if let Some(first) = first {
            first.request_focus();
        }
    };
    Timer::next_frame(begin);
    Stack::vertical()
        .children(parts)
        .on_event(listener::KeyDown, move |cx, pressed| {
            let step = match pressed.event.key {
                Key::Named(NamedKey::ArrowDown) => 1,
                Key::Named(NamedKey::ArrowUp) => rows.len().saturating_sub(1),
                Key::Named(NamedKey::Escape) => {
                    close();
                    return EventPropagation::Stop;
                }
                _ => return EventPropagation::Continue,
            };
            let here = rows.iter().position(|row| Some(*row) == cx.window_state.focused_view());
            if let Some(row) = rows.get(here.map_or(0, |here| (here + step) % rows.len())) {
                row.request_focus();
            }
            EventPropagation::Stop
        })
        .on_event_stop(listener::PointerDown, move |cx, _| {
            // One between the rows would leave none of them the keyboard.
            if cx.window_state.focused_view().is_none() {
                begin();
            }
        })
        .accessible_role(Role::Menu)
        .style(move |s| {
            let s = s.apply(raised()).absolute().inset_left(at.x).inset_top(at.y).width(width).padding(MENU_PADDING);
            s.focus_scope(FocusScope::new().contain(true))
        })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    use floem::headless::HeadlessHarness;
    use floem::ui_events::keyboard::Code;

    use super::*;
    use crate::button::press_button;

    #[test]
    fn the_keys_go_round_a_menu_and_stay_in_it() {
        let closed = Rc::new(Cell::new(0));
        let count = closed.clone();
        let make = move |_| {
            let rows = [0, 1, 2].map(|_| press_button().style(|s| s.size(80.0, 28.0)));
            let ids = rows.each_ref().map(|row| row.view_id()).to_vec();
            let [one, two, three] = rows.map(IntoView::into_any);
            let parts = vec![one, menu_rule().into_any(), two, three];
            let menu = menu(Point::new(10.0, 10.0), 100.0, parts, ids, 1, move || count.set(count.get() + 1));
            Stack::new().children((press_button().style(|s| s.size(50.0, 50.0)), menu)).style(|s| s.size_full())
        };
        let mut window = HeadlessHarness::open(make, (200.0, 200.0));
        window.advance_clock(Duration::from_millis(20));
        let parts = window.root_id().children()[0].children()[1].children();
        let rows = [parts[0], parts[2], parts[3]];
        assert!(window.is_focused(rows[1]));
        use NamedKey::{ArrowDown, ArrowUp, Escape, Tab};
        for (key, to) in [(ArrowDown, 2), (ArrowDown, 0), (ArrowUp, 2), (ArrowUp, 1), (Tab, 2), (Tab, 0), (Escape, 0)] {
            let code = if key == Tab { Code::Tab } else { Code::Unidentified };
            window.key_press(Key::Named(key), code, Modifiers::empty());
            window.settle().unwrap();
            assert!(window.is_focused(rows[to]), "{key:?} to {to}");
        }
        assert_eq!(closed.get(), 1);
        let line = parts[1].visual_rect().center();
        window.click(line.x, line.y);
        window.settle().unwrap();
        assert!(window.is_focused(rows[1]), "a press on the line");
    }
}
