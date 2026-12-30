//! A tab that is held with the pointer. Where it would go is worked out from the place of the
//! pointer alone, and is what a drop does.

use std::time::Duration;

use floem::ViewId;
use floem::kurbo::{Point, Rect, Size};
use floem::prelude::*;
use floem::style::Style;
use xvc_core::{palette, raised, semibold, shortened};

use crate::app::{App, Id};
use crate::layout::{Key, Target};
use crate::theme::STRIP;
use crate::window;

/// Stands for something that has no tab yet.
const NO_TAB: Id = Id::MAX;
/// The line between two tabs that something goes to.
const LINE: f64 = 2.0;
/// How long the tabs at the pointer are looked at before the next ones come into view.
const PAUSE: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, PartialEq)]
pub struct Held {
    pub tab: Id,
    /// The pointer, in the window.
    at: Point,
    /// Where a drop would put it, and what shows that in the window.
    aim: Option<(Target, Rect)>,
}

impl App {
    /// The tab that is held, if one is.
    pub fn held_tab(self) -> Option<Id> {
        self.held.with(|held| held.map(|held| held.tab))
    }

    /// It is held at this point of the window.
    pub fn hold(self, tab: Id, at: Point) {
        let before = self.held.get_untracked().and_then(|held| held.aim);
        let aim = self.aim(Some(tab), at);
        self.held.set(Some(Held { tab, at, aim }));
        let target = aim.map(|(target, _)| target);
        if matches!(target, Some(Target::In(_, index)) if index != usize::MAX)
            && target != before.map(|(target, _)| target)
        {
            // Other tabs can be at the pointer by then.
            Timer::after(PAUSE, move || {
                if let Some(now) = self.held.try_get_untracked().flatten() {
                    self.hold(now.tab, now.at);
                }
            });
        }
    }

    /// Where a tab goes that is dropped at this point of the window, and what shows that there.
    /// Without a tab this is about something that has none yet. If there are more tabs than fit,
    /// those at the point come into view, so asking again leads on to the next ones.
    pub fn aim(self, tab: Option<Id>, at: Point) -> Option<(Target, Rect)> {
        let origin = self.work.get_untracked()?.visual_rect_no_clip().origin().to_vec2();
        let (tab, size) = (tab.unwrap_or(NO_TAB), self.area.get_untracked());
        let row = |group: Key| -> Vec<ViewId> {
            self.rows.with_untracked(|rows| rows.get(&group).map(ViewId::children)).unwrap_or_default()
        };
        let tabs = |group| row(group).iter().map(|tab| tab.visual_rect_no_clip() - origin).collect::<Vec<_>>();
        let (target, place) = self.layout.with_untracked(|layout| {
            let target = layout.target(tab, at - origin, size, tabs)?;
            let place = match target {
                Target::In(group, index) if index != usize::MAX => {
                    let (row, tabs) = (layout.places(size).group(group)?, tabs(group));
                    let after = tabs.last().map_or(row.x0, |tab| tab.x1);
                    let x = tabs.get(index).map_or(after, |tab| tab.x0).clamp(row.x0 + 6.0, row.x1 - 6.0);
                    Rect::new(x - LINE / 2.0, row.y0 + 6.0, x + LINE / 2.0, row.y0 + STRIP - 6.0)
                }
                _ => layout.preview(tab, target, size)?,
            };
            Some((target, place + origin))
        })?;
        if let Target::In(group, index) = target
            && index != usize::MAX
        {
            let row = row(group);
            [index.saturating_sub(1), index].iter().filter_map(|at| row.get(*at)).for_each(|tab| tab.scroll_to(None));
        }
        Some((target, place))
    }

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
        let is_held = self.held.with_untracked(Option::is_some);
        if is_held {
            self.held.set(None);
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
    let tab = Memo::new(move |_| app.held_tab());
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
