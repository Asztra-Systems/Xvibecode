use std::rc::Rc;

use floem::accesskit::Role;
use floem::event::EventPropagation;
use floem::kurbo::{Point, Vec2};
use floem::prelude::*;
use floem::style::CursorStyle;

use crate::look::{GAP, focus_ring};
use crate::palette::palette;

/// How far an arrow key moves a grip.
const STEP: f64 = 16.0;

/// The gap between two panes, which are beside each other in a row. All of it can be
/// dragged, and the Tab key goes to it for the arrow keys across it. `drag` is told where
/// in the window its middle was brought, and `name` is what a screen reader says. A press on it
/// takes the keyboard from where it was, so `let_go` is the moment to give that back. It is told
/// once for each press, whatever ends it: also when the window loses the focus or the grip goes.
pub fn grip(
    is_row: bool,
    name: impl Into<String>,
    drag: impl Fn(Point) + 'static,
    let_go: impl Fn() + 'static,
) -> impl IntoView {
    // How far from its middle it is held, so that it does not jump to the pointer.
    let held = RwSignal::new(None::<Vec2>);
    let hovered = RwSignal::new(false);
    let mark = Empty::new().style(move |s| {
        let c = palette();
        let is_held = held.get().is_some() || hovered.get();
        let (thick, long) = if is_held { (4.0, 44.0) } else { (3.0, 28.0) };
        let s = if is_row { s.size(thick, long) } else { s.size(long, thick) };
        s.border_radius(thick / 2.0).background(if is_held { c.accent_line } else { c.strong_border.with_alpha(0.6) })
    });
    let drag = Rc::new(drag);
    let by_key = drag.clone();
    let end = Rc::new(move || {
        // The window can be gone by then.
        if held.try_get_untracked().flatten().is_some() {
            held.set(None);
            let_go();
        }
    });
    let (lost, unfocused, gone) = (end.clone(), end.clone(), end.clone());
    let grip = Stack::new();
    let id = grip.view_id();
    grip.children(mark)
        .on_event_stop(listener::PointerDown, move |cx, press| {
            // Floem gives it the keyboard for a press as well. That is for the Tab key alone.
            id.clear_focus();
            if let Some(pointer) = press.pointer.pointer_id {
                cx.request_pointer_capture(pointer);
                let middle = id.visual_rect_no_clip().size().to_vec2() / 2.0;
                held.set(Some(press.state.logical_point().to_vec2() - middle));
            }
        })
        .on_event_stop(listener::PointerMove, move |_, moved| {
            if let Some(held) = held.get_untracked() {
                drag(id.visual_rect_no_clip().origin() + moved.current.logical_point().to_vec2() - held);
            }
        })
        .on_event_stop(listener::PointerUp, move |_, _| end())
        // The button can be down while something else takes the pointer, while another window comes
        // to the front, or while the grip goes.
        .on_event_cont(listener::LostPointerCapture, move |_, _| lost())
        .on_event_cont(listener::WindowLostFocus, move |_, _| unfocused())
        .on_cleanup(move || gone())
        .on_event_cont(listener::PointerEnter, move |_, _| hovered.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| hovered.set(false))
        .on_event(listener::KeyDown, move |_, pressed| {
            let step = match pressed.event.key {
                // Floem tells every view of a key with one of these.
                _ if !pressed.event.modifiers.is_empty() => return EventPropagation::Continue,
                Key::Named(NamedKey::ArrowLeft) if is_row => Vec2::new(-STEP, 0.0),
                Key::Named(NamedKey::ArrowRight) if is_row => Vec2::new(STEP, 0.0),
                Key::Named(NamedKey::ArrowUp) if !is_row => Vec2::new(0.0, -STEP),
                Key::Named(NamedKey::ArrowDown) if !is_row => Vec2::new(0.0, STEP),
                _ => return EventPropagation::Continue,
            };
            by_key(id.visual_rect_no_clip().center() + step);
            EventPropagation::Stop
        })
        .accessible_role(Role::Splitter)
        .accessible_label(name)
        .style(move |s| {
            let s = s.flex_shrink(0.0).items_center().justify_center();
            let s = s.keyboard_navigable().border_radius(4.0).apply(focus_ring());
            if is_row {
                s.width(GAP).height_full().cursor(CursorStyle::ColResize)
            } else {
                s.height(GAP).width_full().cursor(CursorStyle::RowResize)
            }
        })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use floem::ViewId;
    use floem::accessibility::tree_update;
    use floem::event::{Event, WindowEvent};
    use floem::headless::HeadlessHarness;
    use floem::peniko::Brush;
    use floem::style::OutlineColor;
    use floem::ui_events::keyboard::Code;
    use floem::ui_events::pointer::PointerId;

    use super::*;

    const NONE: Modifiers = Modifiers::empty();

    /// A window that has only a grip in its middle, and where that was brought.
    struct Test {
        window: HeadlessHarness,
        grip: ViewId,
        brought: Rc<RefCell<Vec<Point>>>,
        let_go: Rc<Cell<usize>>,
    }

    impl Test {
        fn new(is_row: bool) -> Self {
            let (brought, let_go) = (Rc::<RefCell<Vec<_>>>::default(), Rc::<Cell<usize>>::default());
            let (to, count) = (brought.clone(), let_go.clone());
            let make = move |_| {
                let drag = move |at| to.borrow_mut().push(at);
                let grip = grip(is_row, "Resize the list", drag, move || count.set(count.get() + 1));
                Stack::new().children(grip).style(|s| s.size_full().items_center().justify_center())
            };
            let window = HeadlessHarness::open(make, (200.0, 200.0));
            let grip = window.root_id().children()[0].children()[0];
            Self { window, grip, brought, let_go }
        }

        fn key(&mut self, key: NamedKey, modifiers: Modifiers) -> Vec<Point> {
            let code = if key == NamedKey::Tab { Code::Tab } else { Code::Unidentified };
            self.window.key_press(Key::Named(key), code, modifiers);
            self.window.settle().unwrap();
            self.brought.take()
        }

        fn has_ring(&self) -> bool {
            self.window.computed_style(self.grip).get(OutlineColor) == Brush::Solid(palette().focus)
        }
    }

    #[test]
    fn the_keyboard_reaches_a_grip_and_the_arrows_across_it_move_it() {
        use NamedKey::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp};
        for (is_row, back, on, along) in
            [(true, ArrowLeft, ArrowRight, ArrowDown), (false, ArrowUp, ArrowDown, ArrowRight)]
        {
            let mut test = Test::new(is_row);
            let (x, y) = if is_row { (16.0, 0.0) } else { (0.0, 16.0) };
            assert!(test.key(on, NONE).is_empty() && !test.has_ring(), "before it has the keyboard");
            test.key(NamedKey::Tab, NONE);
            assert!(test.window.is_focused(test.grip) && test.has_ring());
            assert_eq!(test.key(on, NONE), [Point::new(100.0 + x, 100.0 + y)]);
            assert_eq!(test.key(back, NONE), [Point::new(100.0 - x, 100.0 - y)]);
            assert_eq!(test.key(along, NONE), []);
            assert_eq!(test.key(on, Modifiers::CONTROL), [], "a key of the program");
            let nodes = tree_update(test.grip).nodes;
            assert!(nodes.iter().any(|(_, node)| node.label() == Some("Resize the list")));
        }
    }

    #[test]
    fn a_press_on_a_grip_moves_nothing_and_does_not_take_the_keyboard() {
        let mut test = Test::new(true);
        // Not quite in its middle.
        test.window.pointer_down(103.0, 30.0);
        test.window.settle().unwrap();
        assert!(!test.window.is_focused(test.grip));
        test.window.pointer_up(103.0, 30.0);
        assert!(test.brought.take().iter().all(|at| at.x == 100.0));
        test.window.pointer_down(103.0, 30.0);
        test.window.pointer_move(133.0, 40.0);
        test.window.pointer_up(133.0, 40.0);
        assert_eq!(test.brought.take().last().unwrap().x, 130.0);
        test.window.pointer_move(150.0, 40.0);
        assert_eq!(test.brought.take(), [], "it is let go");
        assert_eq!(test.let_go.get(), 2, "once for each press");
    }

    #[test]
    fn a_grip_is_let_go_of_when_something_else_takes_the_pointer() {
        let mut test = Test::new(true);
        test.window.pointer_down(100.0, 30.0);
        test.window.pointer_move(120.0, 30.0);
        assert_eq!((test.brought.take().len(), test.let_go.get()), (1, 0));
        test.grip.release_pointer_capture(PointerId::PRIMARY);
        test.window.settle().unwrap();
        test.window.pointer_move(121.0, 30.0);
        test.brought.take();
        assert_eq!(test.let_go.get(), 1);
        test.window.pointer_move(103.0, 30.0);
        assert_eq!(test.brought.take(), [], "the button is still down");
        test.window.pointer_up(103.0, 30.0);
        assert_eq!(test.let_go.get(), 1, "only once");
    }

    #[test]
    fn a_grip_is_let_go_of_when_the_window_loses_the_focus() {
        let mut test = Test::new(true);
        let leave = |test: &mut Test| _ = test.window.dispatch_event(Event::Window(WindowEvent::FocusLost));
        leave(&mut test);
        assert_eq!(test.let_go.get(), 0, "nothing is held");
        test.window.pointer_down(100.0, 30.0);
        leave(&mut test);
        assert_eq!(test.let_go.get(), 1);
        test.window.pointer_move(130.0, 30.0);
        test.window.pointer_up(130.0, 30.0);
        assert_eq!((test.brought.take(), test.let_go.get()), (vec![], 1));
    }
}
