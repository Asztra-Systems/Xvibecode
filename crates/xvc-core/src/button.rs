use std::cell::Cell;
use std::rc::Rc;

use floem::event::{Event, EventCallbackConfig, EventPropagation, Phases};
use floem::prelude::*;
use floem::ui_events::keyboard::{Code, KeyState};

/// A button that Enter and the space bar press once, when they come up, and only where they went down.
/// Floem clicks whatever has the keyboard by then, and again and again while the key is held. That can be
/// a question that the same key has just brought up, which would have its answer before it was read.
/// What is added to the button hears of no other click.
pub fn press_button() -> Button {
    let is_pressed = Rc::new(Cell::new(false));
    let (pressed, left) = (is_pressed.clone(), is_pressed.clone());
    Button::new()
        .on_event_with_config(listener::KeyDown, EventCallbackConfig { phases: Phases::TARGET }, move |_, key| {
            if matches!(key.event.code, Code::Enter | Code::NumpadEnter | Code::Space) && !key.event.repeat {
                pressed.set(true);
            }
            EventPropagation::Continue
        })
        .on_event_cont(listener::FocusLost, move |_, _| left.set(false))
        .on_event_cont(listener::Click, move |cx, _| {
            let is_meant = match cx.triggered_by {
                Some(Event::Key(key)) => key.event.state == KeyState::Up && is_pressed.take(),
                _ => true,
            };
            if !is_meant {
                cx.stop_immediate_propagation();
            }
        })
}

#[cfg(test)]
mod tests {
    use floem::ViewId;
    use floem::headless::HeadlessHarness;

    use super::*;

    #[test]
    fn a_key_presses_a_button_once_and_only_where_it_went_down() {
        let count = Rc::new(Cell::new(0));
        let counted = count.clone();
        let make = move |_| {
            let field = Empty::new().style(|s| s.size(100.0, 50.0).keyboard_navigable());
            let button = press_button().on_click(move |_| counted.set(counted.get() + 1));
            Stack::vertical().children((field, button.style(|s| s.size(100.0, 50.0))))
        };
        let mut window = HeadlessHarness::open(make, (100.0, 100.0));
        let [field, button]: [ViewId; 2] = window.root_id().children()[0].children().try_into().unwrap();
        let go = |window: &mut HeadlessHarness, to: ViewId| {
            to.request_focus();
            window.settle().unwrap();
            assert!(window.is_focused(to));
        };
        let key = |window: &mut HeadlessHarness, state: KeyState, repeat: bool| {
            let (key, code) = (Key::Named(NamedKey::Enter), Code::Enter);
            window.dispatch_event(Event::Key(KeyboardEvent { state, key, code, repeat, ..Default::default() }.into()));
            count.take()
        };
        use KeyState::{Down, Up};
        go(&mut window, field);
        key(&mut window, Down, false);
        go(&mut window, button);
        assert_eq!([key(&mut window, Down, true), key(&mut window, Up, false)], [0, 0], "it went down elsewhere");
        let held = [(Down, false), (Down, true), (Down, true), (Up, false)];
        assert_eq!(
            held.map(|(state, repeat)| key(&mut window, state, repeat)),
            [0, 0, 0, 1],
            "however long it is held"
        );
        key(&mut window, Down, false);
        go(&mut window, field);
        go(&mut window, button);
        assert_eq!(key(&mut window, Up, false), 0, "the keyboard was elsewhere since");
        window.click(50.0, 75.0);
        assert_eq!(count.take(), 1);
    }
}
