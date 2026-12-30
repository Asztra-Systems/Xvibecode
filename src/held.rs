//! What happens to a tab that is let go of, and what is shown as long as something is held.

use floem::kurbo::{Point, Rect, Size};
use floem::prelude::*;
use floem::style::Style;
use xvc_core::{palette, raised, semibold, shortened};

use crate::app::{App, Id};
use crate::dock::{Held, LINE};
use crate::window;

impl App {
    pub fn drop_tab(self) {
        match self.held.get_untracked() {
            Some(Held { tab, aim: Some((target, _)), .. }) => {
                self.held.set(None);
                self.move_tab(tab, target);
            }
            _ => _ = self.cancel_held(),
        }
    }

    /// Let go of a tab and leave it where it is. Whether one was held.
    pub fn cancel_held(self) -> bool {
        let is_held = self.cancel();
        if is_held {
            self.return_keyboard();
        }
        is_held
    }
}

/// What shows where something would go: a line between two tabs, or else all the room it gets.
pub fn mark(place: Rect) -> Style {
    let (line, s) = (palette().accent_line, window::at(place));
    if place.width() <= LINE {
        return s.background(line).border_radius(1.0);
    }
    s.background(line.with_alpha(0.16)).border(2.0).border_color(line.with_alpha(0.75)).border_radius(12.0)
}

/// What is held, so far below the pointer and no wider than this. All of it stays in the window.
pub fn label(at: Point, below: f64, wide: f64, window: Size) -> Style {
    raised()
        .absolute()
        .inset_left((at.x + 12.0).min(window.width - wide).max(0.0))
        .inset_top((at.y + below).min(window.height - 32.0).max(0.0))
        .max_width(wide)
        .height(30.0)
        .gap(8.0)
        .padding_horiz(10.0)
        .items_center()
}

/// The tab that is held, and where it would go.
pub fn view(app: App) -> impl IntoView {
    let tab = Memo::new(move |_| app.held());
    let aim = Memo::new(move |_| app.held.with(|held| held.and_then(|held| held.aim)));
    let mark = Empty::new().style(move |s| match aim.get() {
        Some((_, place)) => s.apply(mark(place)),
        None => s.hide(),
    });
    let label = move |tab: Id| {
        let (sign, name) = window::face(app, tab)?;
        let name = Label::new(name).style(|s| s.apply(semibold()).apply(shortened()).max_width(200.0));
        Some(Stack::horizontal().children((sign, name)).style(move |s| {
            let at = app.held.with(|held| held.map_or(Point::ZERO, |held| held.at));
            s.apply(self::label(at, 14.0, 200.0, app.window_size()))
        }))
    };
    let label = Stack::new()
        .children(move || tab.get().and_then(label).into_iter().collect::<Vec<_>>())
        .style(|s| s.absolute().inset(0.0));
    Stack::new().children((mark, label)).style(move |s| {
        s.absolute().inset(0.0).z_index(4).pointer_events_none().apply_if(tab.get().is_none(), |s| s.hide())
    })
}
