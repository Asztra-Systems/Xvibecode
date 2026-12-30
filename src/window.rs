//! The window: the explorer and the groups of tabs as panes, and what comes up
//! between them.
//!
//! What a tab shows is one view for as long as it is open. It lies over the group it
//! is in, and only its place changes when it is moved.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use floem::accesskit::Role;
use floem::event::{DragConfig, EventCallbackConfig, EventPropagation, Phases};
use floem::kurbo::{Point, Rect};
use floem::prelude::*;
use floem::style::{CursorStyle, FocusScope};
use floem::text::FontWeight;
use floem::ui_events::pointer::PointerButton;

use crate::app::{App, Ask, Choice, Closing, Id, Launch, Question, Shown, Tab as Open};
use crate::disk::{self, Kind, Trouble};
use crate::drag::{self, Aim, Held, To};
use crate::editor::{self, OpenFile};
use crate::frame::Menu;
use crate::layout::{Key as Part, Side, Target};
use crate::terminal::{State, Terminal};
use crate::theme::{self, Weight, button, icon, icon_button, icons, row_button, semibold, shortened};
use crate::{arrange, diff, explorer, find, frame, keys, quick, screen, search, source};

/// How wide the explorer is at first, at least and at most.
const EXPLORER: (f64, f64, f64) = (228.0, 180.0, 420.0);
/// How far something is pulled before it comes along. A press is seldom quite still.
pub const PULL: f64 = 6.0;
/// A group that is narrower than this needs its row for the tabs.
const NARROW: f64 = 300.0;

pub fn view(app: App) -> impl IntoView {
    let width = RwSignal::new(EXPLORER.0);
    let shows_folders = move || app.sidebar.get() && app.has_roots();
    let parts = (theme::outline(app), explorer::view(app), search::view(app), source::view(app));
    let sidebar = Stack::new().children(parts).style(move |s| {
        s.apply(theme::pane(app.colors().side_pane))
            .width(width.get())
            .max_width(50.pct())
            .height_full()
            .flex_shrink(0.0)
            .apply_if(!shows_folders(), |s| s.hide())
    });
    let drag = move |at: Point| width.set((at.x - 1.5 * theme::GAP).clamp(EXPLORER.1, EXPLORER.2));
    let grip = grip(app, true, drag).style(move |s| s.apply_if(!shows_folders(), |s| s.hide()));
    let panes = Stack::horizontal()
        .children((sidebar, grip, work(app)))
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).padding_horiz(theme::GAP));
    let whole = Stack::vertical()
        .children((frame::title_bar(app), panes, arrange::jobs_view(app), notice_bar(app), frame::status(app)))
        .children((dragged(app), quick::view(app), frame::menu(app), question(app), landing(app)))
        .children(frame::edges(app));
    let id = whole.view_id();
    whole
        .window_title(move || match app.current_tab() {
            None => "Xvibecode".into(),
            Some(Open::File(file)) => format!("{} - Xvibecode", disk::shown(&file.path.get())),
            Some(Open::Terminal(terminal)) => {
                format!("{} - {} - Xvibecode", terminal.title.get(), disk::shown(&terminal.folder.get()))
            }
            Some(Open::Diff(diff)) => format!("Changes in {} - Xvibecode", diff::path(&diff)),
        })
        // The editor keeps every key it gets, so these are taken before it.
        .on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |cx, pressed| {
                if !shortcut(app, &pressed.event) {
                    return EventPropagation::Continue;
                }
                cx.prevent_default();
                EventPropagation::Stop
            },
        )
        // A press takes the keyboard away, also on what has no use for it, such
        // as the title bar.
        .on_event_with_config(
            listener::PointerUp,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |cx, _| {
                let is_covered = app.question.with_untracked(Option::is_some)
                    || app.menu.with_untracked(Option::is_some)
                    || app.quick.is_open.get_untracked();
                if !is_covered && !cx.window_state.is_focus_within(id) {
                    app.return_keyboard();
                }
                EventPropagation::Continue
            },
        )
        .on_event_cont(listener::WindowCloseRequested, move |cx, _| {
            if !app.close(Closing::Window) {
                cx.prevent_default();
            }
        })
        .on_event_cont(listener::WindowGainedFocus, move |_, _| app.look_again())
        .on_event_with_config(
            listener::KeyUp,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, released| {
                app.drag_with(keys_down(&released.event, false));
                EventPropagation::Continue
            },
        )
        .on_event_cont(listener::FileDragEnter, move |_, entered| {
            if app.drag.with_untracked(Option::is_none) {
                app.receive(entered.paths.clone(), entered.position);
            }
        })
        .on_event_cont(listener::FileDragLeave, move |_, _| app.cancel_visit())
        .on_event_cont(listener::FileDragDrop, move |_, dropped| {
            if let Some(drag) = app.drag.get_untracked().filter(|drag| matches!(drag.held, Held::Visitors(_))) {
                app.drag_to(drag.held, dropped.position, Modifiers::empty());
                app.drop_held();
            }
        })
        .on_event_cont(listener::WindowLostFocus, move |_, _| {
            // Files from another program come while that one is in use.
            if app.drag.with_untracked(|drag| drag.as_ref().is_some_and(|drag| !matches!(drag.held, Held::Visitors(_))))
            {
                app.cancel_drag();
            }
        })
        .on_event_cont(listener::WindowMaximizeChanged, move |_, is_maximized| app.maximized.set(*is_maximized))
        .on_event_cont(listener::ThemeChanged, move |_, theme| app.show_colors(*theme, app.accent.get_untracked()))
        .style(move |s| s.size_full().apply(theme::window(app.colors())))
}

/// Control and Shift as they are after this key.
fn keys_down(key: &KeyboardEvent, is_down: bool) -> Modifiers {
    let mut keys = key.modifiers & (Modifiers::CONTROL | Modifiers::SHIFT);
    match key.key {
        Key::Named(NamedKey::Control) => keys.set(Modifiers::CONTROL, is_down),
        Key::Named(NamedKey::Shift) => keys.set(Modifiers::SHIFT, is_down),
        _ => {}
    }
    keys
}

/// The keys that work wherever the keyboard is. Whether this was one.
fn shortcut(app: App, pressed: &KeyboardEvent) -> bool {
    let (control, shift) = (Modifiers::CONTROL, Modifiers::SHIFT);
    if app.drag.with_untracked(Option::is_some) {
        // No other key means anything while something is held.
        if pressed.key == Key::Named(NamedKey::Escape) {
            app.cancel_drag();
        }
        app.drag_with(keys_down(pressed, true));
        return true;
    }
    if app.question.with_untracked(Option::is_some) {
        let is_escape = pressed.key == Key::Named(NamedKey::Escape);
        if is_escape {
            app.cancel_question();
        }
        // The buttons of the question get the others.
        return is_escape;
    }
    if app.menu.with_untracked(Option::is_some) || app.quick.is_open.get_untracked() {
        return false;
    }
    match &pressed.key {
        Key::Named(NamedKey::Tab) if pressed.modifiers == control => app.next_tab(true),
        Key::Named(NamedKey::Tab) if pressed.modifiers == control | shift => app.next_tab(false),
        _ if pressed.code == Code::Backquote && pressed.modifiers == control => app.go_to_bottom(),
        _ if pressed.code == Code::Backquote && pressed.modifiers == control | shift => {
            app.new_terminal(Point::new(app.window_size().width / 2.0, theme::TITLE_BAR), Shown::Nearby);
        }
        Key::Named(arrow) if pressed.modifiers == control | Modifiers::ALT => match arrow {
            NamedKey::ArrowLeft => app.go_beside(Side::Left),
            NamedKey::ArrowRight => app.go_beside(Side::Right),
            NamedKey::ArrowUp => app.go_beside(Side::Above),
            NamedKey::ArrowDown => app.go_beside(Side::Below),
            _ => return false,
        },
        Key::Character(key) if pressed.modifiers == control && key.eq_ignore_ascii_case("j") => app.toggle_bottom(),
        Key::Character(key) if pressed.modifiers == control | shift && key.eq_ignore_ascii_case("m") => {
            app.open_move_menu();
        }
        // What a program in a terminal has done is looked at from there.
        Key::Character(key) if pressed.modifiers == control | shift && key.eq_ignore_ascii_case("g") => {
            app.source.open(app, None);
        }
        // The rest is for the shell.
        _ if app.terminal_in_use().is_some() => return false,
        Key::Named(NamedKey::F5) if pressed.modifiers.is_empty() => app.look_again(),
        Key::Character(key) if pressed.modifiers == control | shift && key.eq_ignore_ascii_case("f") => {
            app.search.open(app);
        }
        Key::Named(NamedKey::F7) if pressed.modifiers.difference(shift).is_empty() => {
            let Some(diff) = app.current.get_untracked().and_then(|id| app.tab(id)).and_then(Open::diff) else {
                return false;
            };
            diff.step(pressed.modifiers != shift);
        }
        Key::Character(key) if pressed.modifiers == control => match key.to_ascii_lowercase().as_str() {
            "p" => app.quick.open(app),
            "s" => app.save(),
            "f" => {
                if let Some(file) = app.active_file_untracked() {
                    file.find.open(app);
                }
            }
            "b" if app.roots.with_untracked(|roots| !roots.is_empty()) => app.toggle_sidebar(),
            "w" => {
                if let Some(id) = app.current.get_untracked() {
                    app.close(Closing::Tab(id));
                }
            }
            _ => return false,
        },
        _ => return false,
    }
    true
}

/// The groups, what their tabs show, and what divides them. All of it is in one layer
/// each, so that nothing has to be made anew when a group or a split comes or goes.
fn work(app: App) -> impl IntoView {
    let parts =
        Memo::new(move |_| app.layout.with(|layout| layout.groups().iter().map(|group| group.key).collect::<Vec<_>>()));
    let dividers = Memo::new(move |_| {
        app.places.with(|places| places.dividers.iter().map(|divider| divider.key).collect::<Vec<_>>())
    });
    let layer = || Stack::new().style(|s| s.absolute().inset(0.0).pointer_events_none());
    let work = Stack::new().children((
        layer().keyed_children(move || parts.get(), |key| *key, move |key| group(app, key)),
        scoped(layer()).keyed_children(move || app.tabs.get(), Open::id, move |open| contents(app, open)),
        layer().keyed_children(move || dividers.get(), |key| *key, move |key| divider(app, key)),
    ));
    app.work.set(Some(work.view_id()));
    work.on_event_cont(listener::LayoutChanged, move |_, layout| {
        let size = layout.new_box.size();
        if app.area.get_untracked() != size {
            app.area.set(size);
        }
    })
    .style(|s| s.height_full().flex_grow(1.0).flex_basis(0.0).min_width(0.0))
}

fn at(place: Rect) -> floem::style::Style {
    floem::style::Style::new()
        .absolute()
        .inset_left(place.x0)
        .inset_top(place.y0)
        .size(place.width(), place.height())
        .pointer_events_auto()
}

/// Children that come and go end with what they depend on here, and not after it.
pub fn scoped(stack: Stack) -> Stack {
    stack.view_id().set_scope(Scope::current());
    stack
}

fn group(app: App, key: Part) -> impl IntoView {
    let place = Memo::new(move |_| app.places.with(|places| places.group(key)));
    let is_empty =
        Memo::new(move |_| app.layout.with(|layout| layout.group(key).is_none_or(|group| group.tabs.is_empty())));
    // Only the last one there is can be empty.
    let empty = move || is_empty.get().then(|| nothing_open(app)).into_iter().collect::<Vec<_>>();
    let empty = scoped(Stack::new()).children(empty).style(move |s| {
        s.width_full()
            .flex_grow(1.0)
            .min_height(0.0)
            .items_center()
            .justify_center()
            .apply_if(!is_empty.get(), |s| s.hide())
    });
    Stack::vertical().children((theme::outline(app), tabs(app, key), empty)).style(move |s| match place.get() {
        Some(place) => s.apply(theme::pane(app.colors().pane)).apply(at(place)),
        None => s.hide(),
    })
}

/// What a tab shows, below the tabs of the group it is in.
fn contents(app: App, open: Open) -> impl IntoView {
    let id = open.id();
    let place = Memo::new(move |_| {
        let key = app
            .layout
            .with(|layout| layout.group_of(id).filter(|group| group.front == Some(id)).map(|group| group.key))?;
        let place = app.places.with(|places| places.group(key))?;
        // Inside of the line around the pane.
        Some(Rect::new(place.x0 + 1.0, place.y0 + theme::STRIP + 1.0, place.x1 - 1.0, place.y1 - 1.0))
    });
    let shown = match open {
        Open::File(file) => {
            let (kept, view) = (
                file.clone(),
                editor::view(app, &file).style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0)),
            );
            Effect::new(move |before: Option<bool>| {
                let is_shown = place.with(Option::is_some);
                if is_shown && before == Some(false) {
                    kept.restore_scroll();
                }
                is_shown
            });
            Stack::vertical()
                .children((trouble_bar(app, &file), find::view(app, &file), view))
                .style(|s| s.size_full())
                .into_any()
        }
        Open::Terminal(terminal) => screen::view(app, &terminal).into_any(),
        Open::Diff(diff) => {
            let view = diff::view(app, &diff);
            Effect::new(move |_| {
                if place.with(Option::is_some) && diff.is_stale() {
                    app.look_at_diff(&diff);
                }
            });
            view.into_any()
        }
    };
    Stack::new().children(shown).style(move |s| match place.get() {
        Some(place) => s.apply(at(place)),
        None => s.hide(),
    })
}

fn divider(app: App, key: Part) -> impl IntoView {
    let place = Memo::new(move |_| app.places.with(|places| places.divider(key)));
    let is_row = place.with_untracked(|divider| divider.is_some_and(|divider| divider.is_row));
    let drag = move |to: Point| {
        let (Some(work), Some(divider)) = (app.work.get_untracked(), place.get_untracked()) else { return };
        let to = to - work.visual_rect_no_clip().origin().to_vec2();
        app.layout.update(|layout| layout.resize(&divider, to));
    };
    grip(app, is_row, drag).style(move |s| match place.get() {
        Some(divider) => s.apply(at(divider.place)),
        None => s.hide(),
    })
}

/// What is held, and where it would go.
fn dragged(app: App) -> impl IntoView {
    let held = Memo::new(move |_| app.drag.with(|drag| drag.as_ref().map(|drag| drag.held.clone())));
    let aim = Memo::new(move |_| app.drag.with(|drag| drag.as_ref().and_then(|drag| drag.aim.clone())));
    let mark = Empty::new().style(move |s| {
        let Some(Aim { to, place }) = aim.get() else { return s.hide() };
        let (c, s) = (app.colors(), s.apply(at(place)));
        if matches!(to, To::Work(Target::In(_, index)) if index != usize::MAX) {
            return s.background(c.accent_line).border_radius(1.0);
        }
        let round = if matches!(to, To::Folder(..)) { 7.0 } else { 12.0 };
        s.background(c.accent_line.with_alpha(0.16))
            .border(2.0)
            .border_color(c.accent_line.with_alpha(0.75))
            .border_radius(round)
    });
    let name = move |held: Held| {
        let (sign, name) = match &held {
            Held::Tab(id) => {
                let open = app.tab(*id)?;
                let name = match &open {
                    Open::File(file) => disk::name(&file.path.get_untracked()),
                    Open::Terminal(terminal) => terminal.title.get_untracked(),
                    Open::Diff(diff) => Effect::untrack(|| diff.file_name()),
                };
                (sign(app, &open), name)
            }
            Held::Files(paths) | Held::Visitors(paths) => {
                let name = drag::name_of(paths);
                let is_file = paths.len() == 1
                    && app
                        .tree
                        .entry(&paths[0])
                        .map_or(paths[0].extension().is_some(), |entry| entry.kind == Kind::File);
                let of_file = name.clone();
                let sign = match is_file {
                    true => theme::file_icon(app, move || of_file.clone()).into_any(),
                    false => icon(app, || icons::FOLDER, 16.0, |c| c.muted).into_any(),
                };
                (sign, name)
            }
        };
        let wide = if matches!(held, Held::Tab(_)) { 200.0 } else { 420.0 };
        // Windows draws a sign of its own right below the pointer.
        let below = if matches!(held, Held::Visitors(_)) { 40.0 } else { 14.0 };
        let label = Label::new(name).style(|s| s.apply(semibold()).apply(shortened()).max_width(200.0));
        let says =
            Memo::new(move |_| app.drag.with(|drag| drag.as_ref().map(|drag| app.drag_says(drag)).unwrap_or_default()));
        let what = Label::new(move || says.get()).style(move |s| {
            s.apply(shortened()).color(app.colors().muted).apply_if(says.with(String::is_empty), |s| s.hide())
        });
        Some(Stack::horizontal().children((sign, label, what)).style(move |s| {
            let at = app.drag.with(|drag| drag.as_ref().map_or(Point::ZERO, |drag| drag.at));
            // Beside the pointer, and all of it in the window.
            let window = app.window_size();
            s.apply(theme::raised(app.colors()))
                .absolute()
                .inset_left((at.x + 12.0).min(window.width - wide).max(0.0))
                .inset_top((at.y + below).min(window.height - 32.0).max(0.0))
                .max_width(wide)
                .height(30.0)
                .gap(8.0)
                .padding_horiz(10.0)
                .items_center()
        }))
    };
    let name = Stack::new()
        .children(move || held.get().and_then(name).into_iter().collect::<Vec<_>>())
        .style(|s| s.absolute().inset(0.0));
    Stack::new().children((mark, name)).style(move |s| {
        s.absolute().inset(0.0).z_index(4).pointer_events_none().apply_if(held.get().is_none(), |s| s.hide())
    })
}

/// Over everything while another program holds files here. Only what is right below them
/// hears how they are moved, so this is.
fn landing(app: App) -> impl IntoView {
    let is_over = Memo::new(move |_| {
        app.drag.with(|drag| drag.as_ref().is_some_and(|drag| matches!(drag.held, Held::Visitors(_))))
    });
    Empty::new()
        .on_event_cont(listener::FileDragMove, move |_, moved| {
            if let Some(drag) = app.drag.get_untracked() {
                app.drag_to(drag.held, moved.position, Modifiers::empty());
            }
        })
        .style(move |s| s.absolute().inset(0.0).z_index(20).apply_if(!is_over.get(), |s| s.hide()))
}

/// The gap between two panes, which are beside each other in a row. All of it can be
/// dragged, and `drag` is told where in the window it was brought.
fn grip(app: App, is_row: bool, drag: impl Fn(Point) + 'static) -> impl IntoView {
    let (dragging, hovered) = (RwSignal::new(false), RwSignal::new(false));
    let mark = Empty::new().style(move |s| {
        let c = app.colors();
        let is_held = dragging.get() || hovered.get();
        let (thick, long) = if is_held { (4.0, 44.0) } else { (3.0, 28.0) };
        let s = if is_row { s.size(thick, long) } else { s.size(long, thick) };
        s.border_radius(thick / 2.0).background(if is_held { c.accent_line } else { c.strong_border.with_alpha(0.6) })
    });
    let grip = Stack::new();
    let id = grip.view_id();
    grip.children(mark)
        .on_event_stop(listener::PointerDown, move |cx, press| {
            if let Some(pointer) = press.pointer.pointer_id {
                cx.request_pointer_capture(pointer);
                dragging.set(true);
            }
        })
        .on_event_stop(listener::PointerMove, move |_, moved| {
            if dragging.get_untracked() {
                drag(id.visual_rect_no_clip().origin() + moved.current.logical_point().to_vec2());
            }
        })
        .on_event_stop(listener::PointerUp, move |_, _| dragging.set(false))
        .on_event_cont(listener::PointerEnter, move |_, _| hovered.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| hovered.set(false))
        .style(move |s| {
            let s = s.flex_shrink(0.0).items_center().justify_center();
            if is_row {
                s.width(theme::GAP).height_full().cursor(CursorStyle::ColResize)
            } else {
                s.height(theme::GAP).width_full().cursor(CursorStyle::RowResize)
            }
        })
}

/// A row of tabs, and what can be done with the terminal in front.
fn tabs(app: App, key: Part) -> impl IntoView {
    let width = RwSignal::new(0.0);
    let open = Memo::new(move |_| app.layout.with(|layout| layout.group(key).map(|group| group.tabs.clone())));
    let open = move || open.get().unwrap_or_default().into_iter().filter_map(|id| app.tab(id)).collect::<Vec<_>>();
    let row = scoped(Stack::horizontal())
        .keyed_children(open, Open::id, move |open| tab(app, key, open, width))
        .style(|s| s.height_full());
    let id = row.view_id();
    app.rows.update(|rows| {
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
    let is_empty =
        Memo::new(move |_| app.layout.with(|layout| layout.group(key).is_none_or(|group| group.tabs.is_empty())));
    Stack::horizontal().children((tabs, controls(app, key))).style(move |s| {
        s.width_full()
            .height(theme::STRIP)
            .flex_shrink(0.0)
            .padding_horiz(6.0)
            .border_bottom(1.0)
            .border_color(app.colors().rule)
            .apply_if(is_empty.get(), |s| s.hide())
    })
}

fn front_of(app: App, key: Part) -> Memo<Option<Id>> {
    Memo::new(move |_| app.layout.with(|layout| layout.group(key)?.front))
}

fn controls(app: App, key: Part) -> impl IntoView {
    let (front, is_bottom) = (front_of(app, key), app.layout.with_untracked(|layout| layout.is_at_bottom(key)));
    let move_front = move || {
        if let Some(id) = front.get_untracked() {
            app.move_across(id);
        }
    };
    let (sign, way) =
        if is_bottom { (icons::UP_TO, "Move to the editor") } else { (icons::DOWN_TO, "Move to the bottom") };
    let row = Stack::horizontal();
    let id = row.view_id();
    let below = move || {
        let row = id.visual_rect();
        Point::new(row.x0, row.y1 + 4.0)
    };
    let here = Shown::In(Target::In(key, usize::MAX));
    let (new, chosen) = (here.clone(), here);
    let new = icon_button(
        app,
        || icons::PLUS,
        || "New terminal (Ctrl+Shift+`)",
        move || app.new_terminal(below(), new.clone()),
    );
    let choose = move || app.open_menu(app.terminal_choices(below(), chosen.clone()));
    let choose = icon_button(app, || icons::DOWN, || "Choose the folder or the shell", choose);
    let across = icon_button(app, move || sign, move || way, move_front);
    let hide = icon_button(app, || icons::CLOSE, || "Hide the bottom (Ctrl+J)", move || app.toggle_bottom());
    let is_wide =
        Memo::new(move |_| app.places.with(|places| places.group(key).is_some_and(|place| place.width() >= NARROW)));
    // The bottom has one of these, at its top right.
    let is_corner = Memo::new(move |_| {
        app.places.with(|places| {
            let ends = |place: Rect| places.groups.iter().all(|(_, other)| other.y0 < place.y0 || other.x1 <= place.x1);
            let is_first = |place: Rect| {
                !places.groups.iter().any(|(other, at)| {
                    *other != key
                        && at.x1 == place.x1
                        && at.y0 < place.y0
                        && app.layout.with_untracked(|layout| layout.is_at_bottom(*other))
                })
            };
            is_bottom && places.group(key).is_some_and(|place| ends(place) && is_first(place))
        })
    });
    let is_terminal =
        Memo::new(move |_| front.get().and_then(|id| app.tab(id)).is_some_and(|open| open.terminal().is_some()));
    let shown_if = |view: Box<dyn View>, is_shown: Box<dyn Fn() -> bool>| {
        Stack::new().children(view).style(move |s| s.flex_shrink(0.0).apply_if(!is_shown(), |s| s.hide()))
    };
    row.children((
        shown_if(new.into_any(), Box::new(move || is_terminal.get())),
        shown_if(choose.into_any(), Box::new(move || is_terminal.get() && is_wide.get())),
        shown_if(across.into_any(), Box::new(move || is_terminal.get() && is_wide.get())),
        shown_if(hide.into_any(), Box::new(move || is_corner.get())),
    ))
    .style(move |s| {
        s.flex_shrink(0.0)
            .gap(2.0)
            .padding_left(6.0)
            .items_center()
            .apply_if(!is_terminal.get() && !is_corner.get(), |s| s.hide())
    })
}

/// Where a terminal was started: the name of the folder, with as much before it as
/// tells it from the others.
fn place(app: App, terminal: &Terminal) -> String {
    app.roots.with(|roots| {
        let paths: Vec<_> = roots.iter().map(|root| root.path.clone()).collect();
        let Some(at) = roots.iter().position(|root| root.id == terminal.root) else { return String::new() };
        let root = PathBuf::from(&disk::hints(&paths)[at]).join(disk::name(&paths[at]));
        let folder = terminal.folder.get();
        let within = folder.strip_prefix(&paths[at]).unwrap_or(&folder);
        disk::shown(&root.join(within).components().collect::<PathBuf>())
    })
}

/// As much of the path of a file as tells it from the others that are open.
fn hint(app: App, file: &OpenFile) -> String {
    let files: Vec<_> = app.tabs.get().into_iter().filter_map(Open::file).collect();
    let paths: Vec<_> = files.iter().map(|file| file.path.get()).collect();
    let at = files.iter().position(|other| other.id == file.id);
    at.map(|at| disk::hints(&paths).swap_remove(at)).unwrap_or_default()
}

/// The icon of what is in a tab.
fn sign(app: App, open: &Open) -> Box<dyn View> {
    match open {
        Open::File(file) => {
            let path = file.path;
            theme::file_icon(app, move || disk::name(&path.get())).into_any()
        }
        Open::Terminal(_) => icon(app, || icons::TERMINAL, 15.0, |c| c.muted).into_any(),
        Open::Diff(_) => icon(app, || icons::BRANCH, 15.0, |c| c.muted).into_any(),
    }
}

fn tab(app: App, key: Part, open: Open, strip: RwSignal<f64>) -> impl IntoView {
    let id = open.id();
    let (named, hinted, marked, told) = (open.clone(), open.clone(), open.clone(), open.clone());
    let name = Memo::new(move |_| match &named {
        Open::File(file) => disk::name(&file.path.get()),
        Open::Terminal(terminal) => terminal.title.get(),
        Open::Diff(diff) => diff.file_name(),
    });
    let hint = Memo::new(move |_| match &hinted {
        Open::File(file) => hint(app, file),
        Open::Terminal(terminal) if matches!(terminal.state.get(), State::Ended(_)) => {
            format!("{}, ended", place(app, terminal))
        }
        Open::Terminal(terminal) if terminal.state.get() == State::Waiting => {
            format!("{}, not running", place(app, terminal))
        }
        Open::Terminal(terminal) => place(app, terminal),
        Open::Diff(diff) => diff::hint(app, diff),
    });
    let is_unsaved = Memo::new(move |_| matches!(&marked, Open::File(file) if file.unsaved.get()));
    let path = move || match &told {
        Open::File(file) => disk::shown(&file.path.get()),
        Open::Terminal(terminal) => format!("{}\n{}", terminal.title.get(), disk::shown(&terminal.folder.get())),
        Open::Diff(diff) => format!("Changes in\n{}", diff::path(diff)),
    };
    let sign = sign(app, &open);
    let front = front_of(app, key);
    let is_active = move || front.get() == Some(id);
    let (is_near, has_keys) = (RwSignal::new(false), RwSignal::new(false));
    let label = Button::new()
        .children((
            sign,
            Label::new(move || name.get()).style(|s| s.apply(semibold()).apply(shortened()).max_width(220.0)),
            Label::new(move || hint.get()).style(move |s| {
                let s = s.apply(shortened()).max_width(154.0).font_size(12.0).color(app.colors().subtle);
                s.apply_if(hint.with(String::is_empty), |s| s.hide())
            }),
            // It keeps its place, so that the first edit moves nothing.
            Empty::new().style(move |s| {
                let color = if is_unsaved.get() { app.colors().subtle } else { Color::TRANSPARENT };
                s.size(8.0, 8.0).border_radius(4.0).flex_shrink(0.0).background(color)
            }),
        ))
        .accessible_role(Role::Tab)
        .semantics(move |node| {
            let state = if is_unsaved.get() { ", unsaved" } else { "" };
            node.set_label(format!("{}{state}", name.get()));
            node.set_selected(is_active());
        })
        .style(move |s| {
            let c = app.colors();
            s.height(28.0)
                .gap(8.0)
                .items_center()
                .border_radius(5.0)
                .color(if is_active() { c.text } else { c.muted })
                .hover(|s| s.color(c.text))
                .apply(theme::focus_ring(c))
        });
    let label = theme::tip(app, label, path);
    let shows_close = move || is_active() || is_near.get() || has_keys.get();
    let close = Button::new()
        .children(icon(app, || icons::CLOSE, 13.0, move |c| if shows_close() { c.subtle } else { Color::TRANSPARENT }))
        .on_click(move |_| _ = app.close(Closing::Tab(id)))
        .on_event_cont(listener::FocusGained, move |_, _| has_keys.set(true))
        .on_event_cont(listener::FocusLost, move |_, _| has_keys.set(false))
        .semantics(move |node| node.set_label(format!("Close {}", name.get())))
        .style(move |s| {
            let c = app.colors();
            s.size(20.0, 20.0)
                .items_center()
                .justify_center()
                .border_radius(5.0)
                .hover(|s| s.background(c.hover))
                .apply(theme::focus_ring(c))
        });
    let close_view = close.view_id();
    let tab = Stack::horizontal().children((label, close));
    let view = tab.view_id();
    let is_no_click = Rc::new(Cell::new(false));
    let (pressed, pulled) = (is_no_click.clone(), is_no_click.clone());
    let in_window = move |at: Point| view.visual_rect_no_clip().origin() + at.to_vec2();
    let tab = tab
        // Also what Enter does on the name. Floem sends one too after a tab was pulled, and
        // for the middle button.
        .on_event_stop(listener::Click, move |_, _| {
            if !is_no_click.take() {
                app.show(id);
            }
        })
        .on_event_cont(listener::GainedPointerCapture, move |cx, token| {
            cx.start_drag(*token, DragConfig::default().threshold(PULL).track_targets(false), false);
        })
        .on_event_cont(listener::DragStart, move |_, drag| {
            pulled.set(true);
            app.drag_to(Held::Tab(id), in_window(drag.current_state.logical_point()), Modifiers::empty());
        })
        .on_event_cont(listener::DragMove, move |_, drag| {
            // It can have been cancelled since.
            if app.drag.with_untracked(Option::is_some) {
                app.drag_to(Held::Tab(id), in_window(drag.current_state.logical_point()), Modifiers::empty());
            }
        })
        .on_event_cont(listener::DragEnd, move |_, _| app.drop_held())
        .on_event_cont(listener::DragCancel, move |_, _| app.cancel_drag())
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
                app.close(Closing::Tab(id));
            }
            Some(PointerButton::Secondary) => {
                let at = view.visual_rect_no_clip().origin() + press.state.logical_point().to_vec2();
                app.open_menu(app.tab_menu(Menu::new(at), id));
            }
            _ => {}
        })
        .on_event_cont(listener::PointerEnter, move |_, _| is_near.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| is_near.set(false));
    Effect::new(move |_| {
        // Also in view after the strip became narrower.
        strip.track();
        if is_active() {
            Timer::next_frame(move || view.scroll_to(None));
        }
    });
    tab.style(move |s| {
        let c = app.colors();
        let line = match is_active() {
            true if app.current.get() == Some(id) => c.accent_line.with_alpha(0.75),
            true => c.strong_border.with_alpha(0.6),
            false => Color::TRANSPARENT,
        };
        s.height_full()
            .flex_shrink(0.0)
            .gap(2.0)
            .padding_left(12.0)
            .padding_right(4.0)
            .items_center()
            .border_bottom(2.0)
            .border_color(line)
    })
}

/// What to do next, in a group without a tab.
fn nothing_open(app: App) -> impl IntoView {
    let hint = Label::new("Choose a file on the left.")
        .style(move |s| s.color(app.colors().subtle).apply_if(!app.has_roots(), |s| s.hide()));
    let begin = move || if app.has_roots() { Vec::new() } else { vec![start(app)] };
    Stack::new()
        .children((hint, Stack::new().children(begin).style(|s| s.max_width_full().justify_center())))
        .style(|s| s.width_full().items_center().justify_center())
}

/// How to begin, while there is no folder.
fn start(app: App) -> impl IntoView {
    let action = move |sign: &'static str, name: &'static str, about: String, action: Box<dyn Fn()>| {
        row_button(app, 42.0, action)
            .children((
                icon(app, move || sign, 17.0, |c| c.accent_text),
                Label::new(name)
                    .style(|s| s.font_size(13.5).font_weight(FontWeight::MEDIUM).width(148.0).flex_shrink(0.0)),
                Label::new(about).style(move |s| s.apply(shortened()).color(app.colors().muted)),
            ))
            .style(|s| s.gap(12.0).padding_horiz(10.0).border_radius(8.0))
    };
    let about = "Browse it and edit its files. Nothing in it is run.".into();
    let mut actions = vec![action(icons::FOLDER_OPEN, "Open folder", about, Box::new(move || app.choose_folder()))];
    if let Some(last) = app.last_workspace() {
        let names: Vec<_> = last.roots.iter().map(|root| disk::name(root)).collect();
        actions.push(action(
            icons::REOPEN,
            "Reopen last workspace",
            names.join(", "),
            Box::new(move || app.reopen(last.clone())),
        ));
    }
    Stack::vertical()
        .children((
            Label::new("Open a folder to begin").style(|s| s.apply(semibold()).font_size(19.0)),
            Stack::vertical().children(actions).style(|s| s.width_full().gap(2.0)),
        ))
        .style(|s| s.width(540.0).max_width(92.pct()).gap(20.0).padding_bottom(40.0))
}

/// What went wrong with a file. Its edits are safe in the editor.
fn trouble_bar(app: App, file: &Rc<OpenFile>) -> impl IntoView + use<> {
    let bar = move |(file, trouble): (Rc<OpenFile>, Trouble)| {
        let name = disk::name(&file.path.get());
        let is_changed = trouble == Trouble::Changed;
        let message = match trouble {
            Trouble::Changed => format!("{name} changed on disk. Your version is kept here and was not saved."),
            Trouble::Missing => format!("{name} is no longer on disk. Its text is kept here."),
            Trouble::Failed(why) => format!("{name} was not saved. {why}"),
        };
        let (reloaded, copied) = (file.clone(), file);
        let reload = move || {
            reloaded.reload();
            reloaded.focus();
        };
        let copy = move || {
            app.return_keyboard();
            app.save_copy(&copied);
        };
        let reload = is_changed.then(|| button(app, "Reload", Weight::Quiet, reload));
        Stack::horizontal()
            .children((
                icon(app, || icons::WARNING, 16.0, |c| c.warning),
                Label::new(message).style(|s| s.apply(theme::wrapped()).flex_grow(1.0).flex_basis(0.0)),
            ))
            .children(reload.into_iter().collect::<Vec<_>>())
            .children(button(app, "Save a Copy…", Weight::Quiet, copy))
            .style(move |s| {
                let c = app.colors();
                s.width_full()
                    .gap(8.0)
                    .padding_vert(6.0)
                    .padding_left(14.0)
                    .padding_right(8.0)
                    .items_center()
                    .background(c.warning_back)
                    .border_bottom(1.0)
                    .border_color(c.warning_border)
            })
    };
    let file = file.clone();
    let shown = move || file.trouble.get().map(|trouble| (file.clone(), trouble));
    Stack::new()
        .children(move || shown().map(bar).into_iter().collect::<Vec<_>>())
        .style(|s| s.width_full().flex_shrink(0.0))
}

fn notice_bar(app: App) -> impl IntoView {
    let dismiss = icon_button(app, || icons::CLOSE, || "Dismiss", move || app.notice.set(None));
    let message = Label::new(move || app.notice.get().unwrap_or_default())
        .style(|s| s.apply(theme::wrapped()).flex_grow(1.0).flex_basis(0.0));
    Stack::horizontal().children((message, dismiss)).style(move |s| {
        s.apply(theme::raised(app.colors()))
            .margin_horiz(theme::GAP)
            .margin_top(theme::GAP)
            .padding_vert(4.0)
            .padding_left(14.0)
            .padding_right(4.0)
            .gap(8.0)
            .items_center()
            .flex_shrink(0.0)
            .apply_if(app.notice.with(Option::is_none), |s| s.hide())
    })
}

/// Asks before something is lost or started. Nothing behind it can be used meanwhile.
fn question(app: App) -> impl IntoView {
    let ask = move |question: Question| {
        let cancel = move |label| button(app, label, Weight::Quiet, move || app.cancel_question());
        // Someone who types on for a terminal must not have given trust with that.
        let is_careful = matches!(question, Question::Trust(_) | Question::Ask(Ask { is_careful: true, .. }));
        let (what, details, buttons) = match question {
            Question::Close { closing, files, terminals } => about_closing(app, closing, &files, &terminals),
            Question::Trust(launch) => {
                let what = format!("Trust {} to open a terminal?", disk::name(&launch.root.path));
                let Launch { root, folder, shell, .. } = &launch;
                let mut details = format!("{} starts in\n{}\n\n", shell.name, disk::shown(folder));
                if *folder != root.path {
                    details += &format!("The trust is for everything in\n{}\n\n", disk::shown(&root.path));
                }
                details += "Whatever runs in it can do all that you can, also outside of this folder. Without trust nothing starts.";
                let open = button(app, "Trust and Open", Weight::Primary, move || app.trust_and_open(launch.clone()));
                (what, details, vec![cancel("Cancel"), open])
            }
            Question::Ask(Ask { what, details, choices, .. }) => {
                let choice = |(label, weight, action): Choice| {
                    button(app, label, weight, move || {
                        app.cancel_question();
                        action();
                    })
                };
                (what, details, [cancel("Cancel")].into_iter().chain(choices.into_iter().map(choice)).collect())
            }
            Question::Paste(terminal, text) => {
                let what = format!("Paste {} lines?", text.trim_end().lines().count());
                let paste = move || {
                    app.cancel_question();
                    let mode = *terminal.grid.lock().mode();
                    terminal.type_in(keys::paste(&text, mode));
                };
                let details = "The program in this terminal takes each line as if you had pressed Enter after it.";
                (what, details.into(), vec![cancel("Cancel"), button(app, "Paste", Weight::Primary, paste)])
            }
        };
        let first = if is_careful { buttons.first() } else { buttons.last() };
        let first = first.map(View::id).expect("a button");
        Timer::next_frame(move || first.request_focus());
        let panel = Stack::vertical()
            .children((
                Label::new(what)
                    .style(|s| s.apply(semibold()).apply(theme::wrapped()).font_size(15.0).line_height(1.25)),
                Label::new(details)
                    .style(move |s| s.apply(theme::wrapped()).line_height(1.4).color(app.colors().muted)),
                Stack::horizontal()
                    .children(buttons)
                    .style(|s| s.width_full().gap(8.0).justify_end().flex_wrap(floem::taffy::FlexWrap::Wrap)),
            ))
            .accessible_role(Role::Dialog)
            .style(move |s| {
                s.apply(theme::raised(app.colors())).width(460.0).max_width(92.pct()).gap(14.0).padding(18.0)
            });
        Stack::new()
            .children(panel)
            // A press beside the buttons takes the keyboard from them. Give it back after that.
            .on_event_stop(listener::PointerDown, move |_, _| {
                Timer::next_frame(move || first.request_focus());
            })
            .style(|s| {
                s.size_full()
                    .focus_scope(FocusScope::new().contain(true))
                    .items_center()
                    .justify_center()
                    .background(Color::BLACK.with_alpha(0.4))
            })
    };
    Stack::new()
        .children(move || app.question.get().map(ask).into_iter().collect::<Vec<_>>())
        .style(move |s| s.absolute().inset(0.0).z_index(10).apply_if(app.question.with(Option::is_none), |s| s.hide()))
}

/// Save, discard or cancel, and what still runs in the terminals.
fn about_closing(
    app: App,
    closing: Closing,
    files: &[Rc<OpenFile>],
    terminals: &[Rc<Terminal>],
) -> (String, String, Vec<Button>) {
    let running = match terminals {
        [] => String::new(),
        [terminal] => terminal.title.get_untracked(),
        _ => format!("{} terminals", terminals.len()),
    };
    let changes = match files {
        [] => String::new(),
        [file] => format!("the changes to {}", disk::name(&file.path.get_untracked())),
        _ => format!("the changes to {} files", files.len()),
    };
    let what = match (files, terminals, closing) {
        (_, _, Closing::Terminals(_)) => format!("End {running} as well?"),
        ([], ..) => format!("End {running}?"),
        (_, [], _) => format!("Save {changes}?"),
        _ => format!("Save {changes} and end {running}?"),
    };
    let mut details: Vec<_> = files.iter().map(|file| disk::shown(&file.path.get_untracked())).collect();
    details.extend(terminals.iter().map(|terminal| {
        format!("{} in {}", terminal.title.get_untracked(), disk::shown(&terminal.folder.get_untracked()))
    }));
    if let Closing::Terminals(_) = closing {
        details.push(
            "\nNo more terminals can start in this folder. Restricting it does not confine what already runs.".into(),
        );
    } else if !terminals.is_empty() {
        details.push("\nWhatever still runs in a terminal ends with it.".into());
    }
    let cancel = if let Closing::Terminals(_) = closing { "Keep Running" } else { "Cancel" };
    let mut buttons = vec![button(app, cancel, Weight::Quiet, move || app.cancel_question())];
    if files.is_empty() {
        buttons.push(button(app, "End", Weight::Primary, move || app.close_anyway()));
    } else {
        buttons.push(button(app, "Discard", Weight::Plain, move || app.close_anyway()));
        buttons.push(button(app, "Save", Weight::Primary, move || app.save_and_close()));
    }
    (what, details.join("\n"), buttons)
}
