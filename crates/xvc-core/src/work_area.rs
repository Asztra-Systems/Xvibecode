//! The work area in the window: groups of tabs as panes, what their tabs show, and what divides
//! them. What a tab is, only the program knows.
//!
//! What a tab shows is one view for as long as the tab is there. It lies over the group it is in,
//! and only its place changes when it is moved.

use std::cell::Cell;
use std::rc::Rc;

use floem::accesskit::Role;
use floem::event::DragConfig;
use floem::kurbo::{Point, Rect, Size};
use floem::prelude::*;
use floem::style::Style;
use floem::ui_events::pointer::PointerButton;
use floem::view::AnyView;

use crate::button::press_button;
use crate::dock::{Dock, Held, LINE};
use crate::grip::grip;
use crate::layout::{GroupKey, Key, Layout};
use crate::look::{CLOSE_ICON, PULL, STRIP, focus_ring, icon, outline, pane, raised, scoped, semibold, shortened, tip};
use crate::palette::palette;

/// The program, as its work area sees it. It is asked what a tab is, and told what someone wants
/// done to it. Every tab in the dock has to be one that it knows.
///
/// What the program reads in one of these is not followed, so nothing is asked or told again when
/// that changes. Two are followed on purpose: [`outline`](Self::outline), and the memos that
/// [`face`](Self::face) returns.
pub trait TabHost: Copy + 'static {
    fn dock(self) -> Dock;

    /// What a tab looks like in its row. Asked again when it comes into another row, and when it
    /// is held.
    fn face(self, tab: Key) -> Face;

    /// What a tab shows. Asked once for each, for as long as it is in the dock. `is_shown` is
    /// false while it is behind another one or hidden with its group.
    fn body(self, tab: Key, is_shown: Memo<bool>) -> AnyView;

    /// What is at the end of the row of a group, for as long as there is that group.
    fn bar(self, group: GroupKey) -> Option<AnyView>;

    /// What is there instead of a tab while there is none.
    fn nothing(self) -> AnyView;

    /// A color for the line around a group that is to stand out. The line follows the signals
    /// that this reads.
    fn outline(self, group: GroupKey) -> Option<Color>;

    /// Someone clicked on a tab. Nothing has happened yet: [`Dock::show`] brings it to the front.
    fn choose(self, tab: Key);

    /// A tab was dropped and is about to come to the front somewhere. Nothing has happened yet, so
    /// a program that leads back to where one was can remember that now.
    fn leave_for(self, _tab: Key) {}

    /// A tab was dropped somewhere and is in front there. It gets the keyboard now.
    fn focus(self, tab: Key);

    /// Give the keyboard back to what had it last, as a press has taken it for something that is
    /// over. A question can have come up since, and keeps it.
    fn return_keyboard(self);

    /// What a tab shows can be seen after it could not.
    fn came_up(self, _tab: Key) {}

    /// Someone wants to close a tab. It stays until [`Dock::remove`].
    fn close(self, tab: Key);

    /// Someone wants to know what can be done to a tab, at this point of the window.
    fn menu(self, at: Point, tab: Key);
}

/// What a tab looks like in its row.
pub struct Face {
    /// The picture before the name.
    pub sign: AnyView,
    pub name: Memo<String>,
    /// What tells it from others of that name.
    pub hint: Memo<String>,
    /// What comes up when the pointer rests on it.
    pub tip: Memo<String>,
    pub mark: Memo<Option<Mark>>,
    pub can_close: Memo<bool>,
}

/// A dot after the name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub color: Color,
    /// The same for someone who does not see it, after the name.
    pub says: &'static str,
}

/// Goes where the work area is in the window. All of it is in one layer each, so that nothing has
/// to be made anew when a group or a split comes or goes.
pub fn work_area<H: TabHost>(host: H) -> impl IntoView {
    let dock = host.dock();
    let groups = Memo::new(move |_| {
        dock.layout.with(|layout| layout.groups().iter().map(|group| group.key).collect::<Vec<_>>())
    });
    // The order in their groups would change when one is moved.
    let tabs = Memo::new(move |_| {
        let mut tabs = dock.layout.with(Layout::tabs);
        tabs.sort_unstable();
        tabs
    });
    let dividers = Memo::new(move |_| {
        dock.places.with(|places| places.dividers.iter().map(|divider| divider.key).collect::<Vec<_>>())
    });
    Effect::new(move |is_later: Option<bool>| {
        dock.let_go.track();
        if is_later.is_some() {
            Effect::untrack(|| host.return_keyboard());
        }
        true
    });
    let layer = || Stack::new().style(|s| s.absolute().inset(0.0).pointer_events_none());
    let work = Stack::new().children((
        layer().keyed_children(move || groups.get(), |key| *key, move |key| Effect::untrack(|| group(host, key))),
        scoped(layer()).keyed_children(move || tabs.get(), |tab| *tab, move |tab| Effect::untrack(|| body(host, tab))),
        layer().keyed_children(move || dividers.get(), |key| *key, move |key| divider(dock, key)),
    ));
    dock.work.set(Some(work.view_id()));
    work.on_event_cont(listener::LayoutChanged, move |_, layout| {
        let size = layout.new_box.size();
        if dock.area.get_untracked() != size {
            dock.area.set(size);
        }
    })
    .on_event_cont(listener::WindowLostFocus, move |_, _| _ = dock.cancel())
    .style(|s| s.height_full().flex_grow(1.0).flex_basis(0.0).min_width(0.0))
}

fn at(place: Rect) -> Style {
    Style::new()
        .absolute()
        .inset_left(place.x0)
        .inset_top(place.y0)
        .size(place.width(), place.height())
        .pointer_events_auto()
}

fn group<H: TabHost>(host: H, key: GroupKey) -> impl IntoView {
    let dock = host.dock();
    let place = Memo::new(move |_| dock.places.with(|places| places.group(key)));
    let is_empty =
        Memo::new(move |_| dock.layout.with(|layout| layout.group(key).is_none_or(|group| group.tabs.is_empty())));
    // Only the last one there is can be empty.
    let nothing = move || Effect::untrack(|| host.nothing());
    let empty = move || is_empty.get().then(nothing).into_iter().collect::<Vec<_>>();
    let empty = scoped(Stack::new()).children(empty).style(move |s| {
        s.width_full()
            .flex_grow(1.0)
            .min_height(0.0)
            .items_center()
            .justify_center()
            .apply_if(!is_empty.get(), |s| s.hide())
    });
    let line = outline(move || host.outline(key).unwrap_or(palette().ring));
    Stack::vertical().children((line, row(host, key, is_empty), empty)).style(move |s| match place.get() {
        Some(place) => s.apply(pane(palette().pane)).apply(at(place)),
        None => s.hide(),
    })
}

/// What a tab shows, below the tabs of the group it is in.
fn body<H: TabHost>(host: H, tab: Key) -> impl IntoView {
    let dock = host.dock();
    let place = Memo::new(move |_| {
        let is_front =
            |layout: &Layout| layout.group_of(tab).filter(|group| group.front == Some(tab)).map(|own| own.key);
        let key = dock.layout.with(is_front)?;
        let place = dock.places.with(|places| places.group(key))?;
        // Inside of the line around the pane.
        Some(Rect::new(place.x0 + 1.0, place.y0 + STRIP + 1.0, place.x1 - 1.0, place.y1 - 1.0))
    });
    let is_shown = Memo::new(move |_| place.with(Option::is_some));
    let body = host.body(tab, is_shown);
    Effect::new(move |before: Option<bool>| {
        let is_shown = is_shown.get();
        if is_shown && before == Some(false) {
            Effect::untrack(|| host.came_up(tab));
        }
        is_shown
    });
    Stack::new().children(body).style(move |s| match place.get() {
        Some(place) => s.apply(at(place)),
        None => s.hide(),
    })
}

fn divider(dock: Dock, key: u64) -> impl IntoView {
    let place = Memo::new(move |_| dock.places.with(|places| places.divider(key)));
    let is_row = place.with_untracked(|divider| divider.is_some_and(|divider| divider.is_row));
    let drag = move |to: Point| {
        let (Some(work), Some(divider)) = (dock.work.get_untracked(), place.get_untracked()) else { return };
        let to = to - work.visual_rect_no_clip().origin().to_vec2();
        dock.layout.update(|layout| layout.resize(&divider, to));
    };
    grip(is_row, "Resize the groups", drag, move || dock.let_go.notify()).style(move |s| match place.get() {
        Some(divider) => s.apply(at(divider.place)),
        None => s.hide(),
    })
}

/// The tabs of a group, and what the program has after them.
fn row<H: TabHost>(host: H, key: GroupKey, is_empty: Memo<bool>) -> impl IntoView {
    let dock = host.dock();
    let width = RwSignal::new(0.0);
    let tabs = Memo::new(move |_| dock.layout.with(|layout| layout.group(key).map(|group| group.tabs.clone())));
    let view = move |id| Effect::untrack(|| tab(host, key, id, width));
    let row = scoped(Stack::horizontal())
        .keyed_children(move || tabs.get().unwrap_or_default(), |tab| *tab, view)
        .style(|s| s.height_full());
    let id = row.view_id();
    dock.rows.update(|rows| {
        rows.retain(|_, row| row.is_valid());
        rows.insert(key, id);
    });
    let tabs = Scroll::new(row)
        .on_event_cont(listener::LayoutChanged, move |_, layout| {
            if width.get_untracked() != layout.new_box.width() {
                width.set(layout.new_box.width());
            }
        })
        .scroll_style(|s| s.hide_bars(true).vertical_scroll_as_horizontal(true))
        .style(|s| s.height_full().flex_grow(1.0).flex_basis(0.0).min_width(0.0));
    Stack::horizontal().children(tabs).children(host.bar(key).into_iter().collect::<Vec<_>>()).style(move |s| {
        s.width_full()
            .height(STRIP)
            .flex_shrink(0.0)
            .padding_horiz(6.0)
            .border_bottom(1.0)
            .border_color(palette().rule)
            .apply_if(is_empty.get(), |s| s.hide())
    })
}

/// A tab in the row of this group, which is `width` wide.
fn tab<H: TabHost>(host: H, key: GroupKey, id: Key, width: RwSignal<f64>) -> impl IntoView {
    let dock = host.dock();
    let Face { sign, name, hint, tip: told, mark, can_close } = host.face(id);
    let front = Memo::new(move |_| dock.layout.with(|layout| layout.group(key)?.front));
    // What a screen reader says tells it from others of that name too.
    let said = Memo::new(move |_| match hint.get() {
        hint if hint.is_empty() => name.get(),
        hint => format!("{}, {hint}", name.get()),
    });
    let is_active = move || front.get() == Some(id);
    let (is_near, has_keys) = (RwSignal::new(false), RwSignal::new(false));
    let label = press_button()
        .children((
            sign,
            Label::new(move || name.get()).style(|s| s.apply(semibold()).apply(shortened()).max_width(220.0)),
            Label::new(move || hint.get()).style(move |s| {
                let s = s.apply(shortened()).max_width(154.0).font_size(12.0).color(palette().subtle);
                s.apply_if(hint.with(String::is_empty), |s| s.hide())
            }),
            // It keeps its place, so that a mark moves nothing.
            Empty::new().style(move |s| {
                let color = mark.get().map_or(Color::TRANSPARENT, |mark| mark.color);
                s.size(8.0, 8.0).border_radius(4.0).flex_shrink(0.0).background(color)
            }),
        ))
        .accessible_role(Role::Tab)
        .semantics(move |node| {
            node.set_label(match mark.get() {
                Some(mark) => format!("{}, {}", said.get(), mark.says),
                None => said.get(),
            });
            node.set_selected(is_active());
        })
        .style(move |s| {
            let c = palette();
            s.height(28.0)
                .min_width(0.0)
                .gap(8.0)
                .items_center()
                .border_radius(5.0)
                .color(if is_active() { c.text } else { c.muted })
                .hover(|s| s.color(c.text))
                .apply(focus_ring())
        });
    let label = tip(label, move || told.get());
    let shows_close = move || is_active() || is_near.get() || has_keys.get();
    let close = press_button()
        .children(icon(|| CLOSE_ICON, 13.0, move |c| if shows_close() { c.subtle } else { Color::TRANSPARENT }))
        .on_click(move |_| host.close(id))
        .on_event_cont(listener::FocusGained, move |_, _| has_keys.set(true))
        .on_event_cont(listener::FocusLost, move |_, _| has_keys.set(false))
        .semantics(move |node| node.set_label(format!("Close {}", said.get())))
        .style(move |s| {
            s.size(20.0, 20.0)
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .border_radius(5.0)
                .hover(|s| s.background(palette().hover))
                .apply(focus_ring())
                .apply_if(!can_close.get(), |s| s.hide())
        });
    let close_view = close.view_id();
    let tab = Stack::horizontal().children((label, close));
    let view = tab.view_id();
    let is_no_click = Rc::new(Cell::new(false));
    let (pressed, pulled) = (is_no_click.clone(), is_no_click.clone());
    let in_window = move |at: Point| view.visual_rect_no_clip().origin() + at.to_vec2();
    let let_go = move || {
        // The window can be gone by then.
        if dock.held.try_get_untracked().flatten().is_some_and(|held| held.tab == id) {
            dock.cancel();
        }
    };
    let tab = tab
        // Also what Enter does on the name. Floem sends one too after a tab was pulled, and
        // for the middle button.
        .on_event_stop(listener::Click, move |_, _| {
            if !is_no_click.take() {
                host.choose(id);
            }
        })
        .on_event_cont(listener::GainedPointerCapture, move |cx, token| {
            cx.start_drag(*token, DragConfig::default().threshold(PULL).track_targets(false), false);
        })
        .on_event_cont(listener::DragStart, move |_, drag| {
            pulled.set(true);
            dock.hold(id, in_window(drag.current_state.logical_point()));
        })
        .on_event_cont(listener::DragMove, move |_, drag| {
            // It can have been cancelled since.
            if dock.held() == Some(id) {
                dock.hold(id, in_window(drag.current_state.logical_point()));
            }
        })
        .on_event_cont(listener::DragEnd, move |_, _| drop_held(host))
        .on_event_cont(listener::DragCancel, move |_, _| let_go())
        // The button can be down while something else takes the pointer, or while the tab goes.
        .on_event_cont(listener::LostPointerCapture, move |_, _| let_go())
        .on_cleanup(let_go)
        .on_event_cont(listener::PointerDown, move |cx, press| match press.button {
            Some(PointerButton::Primary) => {
                pressed.set(false);
                let is_close = close_view.visual_rect().contains(in_window(press.state.logical_point()));
                if let Some(pointer) = press.pointer.pointer_id.filter(|_| !is_close) {
                    cx.request_pointer_capture(pointer);
                }
            }
            Some(PointerButton::Auxiliary) => {
                pressed.set(true);
                if can_close.get_untracked() {
                    host.close(id);
                }
            }
            Some(PointerButton::Secondary) => host.menu(in_window(press.state.logical_point()), id),
            _ => {}
        })
        .on_event_cont(listener::PointerEnter, move |_, _| is_near.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| is_near.set(false));
    Effect::new(move |_| {
        // Also in view after the row became narrower.
        width.track();
        if is_active() {
            Timer::next_frame(move || view.scroll_to(None));
        }
    });
    tab.style(move |s| {
        let c = palette();
        let line = match is_active() {
            true if dock.current.get() == Some(id) => c.accent_line.with_alpha(0.75),
            true => c.strong_border.with_alpha(0.6),
            false => Color::TRANSPARENT,
        };
        // In a narrower row its name gives way, and it can still be closed.
        let row = width.get();
        s.height_full()
            .flex_shrink(0.0)
            .apply_if(row > 0.0, |s| s.max_width(row))
            .gap(2.0)
            .padding_left(12.0)
            .padding_right(4.0)
            .items_center()
            .border_bottom(2.0)
            .border_color(line)
    })
}

fn drop_held<H: TabHost>(host: H) {
    let dock = host.dock();
    match dock.held.get_untracked() {
        Some(Held { tab, aim: Some((target, _)), .. }) => {
            dock.held.set(None);
            host.leave_for(tab);
            dock.put(tab, target);
            host.focus(tab);
        }
        _ => _ = dock.cancel(),
    }
}

/// The tab that is held, and where it would go. Goes over everything in the window, as large as
/// that.
pub fn held_tab<H: TabHost>(host: H) -> impl IntoView {
    let dock = host.dock();
    let tab = Memo::new(move |_| dock.held());
    let aim = Memo::new(move |_| dock.held.with(|held| held.and_then(|held| held.aim)));
    let mark = Empty::new().style(move |s| match aim.get() {
        Some((_, place)) => s.apply(drop_mark(place)),
        None => s.hide(),
    });
    let all = Stack::new();
    let id = all.view_id();
    let label = move |tab: Key| {
        let Face { sign, name, .. } = Effect::untrack(|| host.face(tab));
        let name = Label::new(move || name.get()).style(|s| s.apply(semibold()).apply(shortened()).max_width(200.0));
        Stack::horizontal().children((sign, name)).style(move |s| {
            let at = dock.held.with(|held| held.map_or(Point::ZERO, |held| held.at));
            let window = id.window().root_view().map(|view| view.visual_rect().size()).unwrap_or_default();
            s.apply(held_label(at, 14.0, 200.0, window))
        })
    };
    let label = scoped(Stack::new())
        .children(move || tab.get().map(label).into_iter().collect::<Vec<_>>())
        .style(|s| s.absolute().inset(0.0));
    all.children((mark, label))
        .style(move |s| s.absolute().inset(0.0).pointer_events_none().apply_if(tab.get().is_none(), |s| s.hide()))
}

/// Where something would go that is dropped now: a line between two tabs, or else all of the room
/// it gets.
pub fn drop_mark(place: Rect) -> Style {
    let (line, s) = (palette().accent_line, at(place));
    if place.width() <= LINE {
        return s.background(line).border_radius(1.0);
    }
    s.background(line.with_alpha(0.16)).border(2.0).border_color(line.with_alpha(0.75)).border_radius(12.0)
}

/// What is held, so far below the pointer and no wider than this. All of it stays in the window.
pub fn held_label(at: Point, below: f64, wide: f64, window: Size) -> Style {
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

#[cfg(test)]
mod tests;
