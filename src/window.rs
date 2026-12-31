//! The window: the explorer and the work area, what comes up over them, and what the
//! tabs show.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use floem::ViewId;
use floem::accesskit::Role;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::kurbo::{Point, Rect};
use floem::prelude::*;
use floem::style::FocusScope;
use floem::text::FontWeight;
use floem::view::AnyView;
use xvc_core::{Dock, Face, GroupKey, Mark, Side, TabHost, Target, drop_mark, grip, held_label, held_tab, work_area};

use crate::app::{App, Ask, Choice, Closing, Id, Launch, Loss, Question, Shown, Tab as Open};
use crate::disk::{self, Kind, Trouble};
use crate::drag::{self, Aim, Held, To};
use crate::editor::{self, OpenFile};
use crate::frame::Menu;
use crate::terminal::{State, Terminal};
use crate::theme::{self, Weight, button, icon, icon_button, icons, row_button, semibold, shortened};
use crate::{arrange, diff, explorer, find, frame, keys, quick, recovery, screen, search, source};

/// How wide the explorer is at first, at least and at most.
const EXPLORER: (f64, f64, f64) = (228.0, 180.0, 420.0);
/// A group that is narrower than this needs its row for the tabs.
const NARROW: f64 = 300.0;

pub fn view(app: App) -> impl IntoView {
    let width = RwSignal::new(EXPLORER.0);
    let shows_folders = move || app.sidebar.get() && app.has_roots();
    let parts = (theme::outline(move || app.colors().ring), explorer::view(app), search::view(app), source::view(app));
    let sidebar = Stack::new().children(parts).style(move |s| {
        s.apply(theme::pane(app.colors().side_pane))
            .width(width.get())
            .max_width(50.pct())
            .height_full()
            .flex_shrink(0.0)
            .apply_if(!shows_folders(), |s| s.hide())
    });
    let drag = move |at: Point| width.set((at.x - 1.5 * theme::GAP).clamp(EXPLORER.1, EXPLORER.2));
    let grip = grip(true, "Resize the explorer", drag, move || app.return_keyboard())
        .style(move |s| s.apply_if(!shows_folders(), |s| s.hide()));
    let panes = Stack::horizontal()
        .children((sidebar, grip, work_area(app)))
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).padding_horiz(theme::GAP));
    let whole = Stack::vertical()
        .children((
            frame::title_bar(app),
            panes,
            arrange::jobs_view(app),
            recovery::view(app),
            recovery::trouble_bar(app),
            notice_bar(app),
            frame::status(app),
        ))
        .children((
            held_tab(app).style(|s| s.z_index(4)),
            dragged(app),
            quick::view(app),
            frame::menu(app),
            question(app),
            landing(app),
        ))
        .children(xvc_core::resize_edges(app.maximized));
    let id = whole.view_id();
    let presses = Rc::<Presses>::default();
    let left = presses.clone();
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
                let holder = (cx.window_state.focused_view(), app.is_covered());
                if !presses.is_left_over(&pressed.event, holder) && !shortcut(app, &pressed.event) {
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
                if !cx.window_state.is_focus_within(id) {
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
        .on_event_cont(listener::WindowGainedFocus, move |_, _| {
            app.look_again();
            // Another window may have been told.
            app.drafts.with_untracked(|drafts| drafts.look_soon_whether_on());
        })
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
            left.0.borrow_mut().clear();
            // Files from another program come while that one is in use.
            if app.drag.with_untracked(|drag| drag.as_ref().is_some_and(|drag| matches!(drag.held, Held::Files(_)))) {
                app.cancel_drag();
            }
        })
        .on_event_cont(listener::WindowMaximizeChanged, move |_, is_maximized| app.maximized.set(*is_maximized))
        .on_event_cont(listener::ThemeChanged, move |_, theme| app.show_colors(*theme, app.accent.get_untracked()))
        .style(move |s| s.size_full().apply(theme::window(app.colors())))
}

/// Where the keyboard was when each Enter, or Escape, went down last: the view that had it, and whether something lay
/// over the window. That gets the keys as soon as it is there, and the keyboard a moment later.
#[derive(Default)]
struct Presses(RefCell<HashMap<Code, (Option<ViewId>, bool)>>);

impl Presses {
    /// Whether this is the repeat of an Enter, or an Escape, that went down somewhere else. That one has chosen
    /// something or put it away, and is not for the text or the shell that has the keyboard since. The next press counts
    /// by itself, also when nothing was heard of the release. Every other key goes on for as long as it is held.
    fn is_left_over(&self, pressed: &KeyboardEvent, holder: (Option<ViewId>, bool)) -> bool {
        let mut presses = self.0.borrow_mut();
        // While text is composed, the same key has another name, and that press is for nothing here.
        if !pressed.repeat {
            presses.remove(&pressed.code);
        }
        if !matches!(pressed.key, Key::Named(NamedKey::Enter | NamedKey::Escape)) {
            return false;
        }
        if pressed.repeat {
            return presses.get(&pressed.code) != Some(&holder);
        }
        presses.insert(pressed.code, holder);
        false
    }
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
    if app.held().is_some() || app.drag.with_untracked(Option::is_some) {
        // No other key means anything while something is held.
        if pressed.key == Key::Named(NamedKey::Escape) && !app.cancel() {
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

/// Files that are held, and where they would go.
fn dragged(app: App) -> impl IntoView {
    let held = Memo::new(move |_| app.drag.with(|drag| drag.as_ref().map(|drag| drag.held.clone())));
    let aim = Memo::new(move |_| app.drag.with(|drag| drag.as_ref().and_then(|drag| drag.aim.clone())));
    let mark = Empty::new().style(move |s| match aim.get() {
        Some(Aim { to: To::Folder(..), place }) => s.apply(drop_mark(place)).border_radius(7.0),
        Some(Aim { place, .. }) => s.apply(drop_mark(place)),
        None => s.hide(),
    });
    let label = move |held: Held| {
        let (Held::Files(paths) | Held::Visitors(paths)) = &held;
        let name = drag::name_of(paths);
        let is_file = paths.len() == 1
            && app.tree.entry(&paths[0]).map_or(paths[0].extension().is_some(), |entry| entry.kind == Kind::File);
        let of_file = name.clone();
        let sign = match is_file {
            true => theme::file_icon(app, move || of_file.clone()).into_any(),
            false => icon(app, || icons::FOLDER, 16.0, |c| c.muted).into_any(),
        };
        // Windows draws a sign of its own right below the pointer.
        let below = if matches!(held, Held::Visitors(_)) { 40.0 } else { 14.0 };
        let name = Label::new(name).style(|s| s.apply(semibold()).apply(shortened()).max_width(200.0));
        let says =
            Memo::new(move |_| app.drag.with(|drag| drag.as_ref().map(|drag| app.drag_says(drag)).unwrap_or_default()));
        let what = Label::new(move || says.get()).style(move |s| {
            s.apply(shortened()).color(app.colors().muted).apply_if(says.with(String::is_empty), |s| s.hide())
        });
        Stack::horizontal().children((sign, name, what)).style(move |s| {
            let at = app.drag.with(|drag| drag.as_ref().map_or(Point::ZERO, |drag| drag.at));
            s.apply(held_label(at, below, 420.0, app.window_size()))
        })
    };
    let label = Stack::new()
        .children(move || held.get().map(label).into_iter().collect::<Vec<_>>())
        .style(|s| s.absolute().inset(0.0));
    Stack::new().children((mark, label)).style(move |s| {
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

impl TabHost for App {
    fn dock(self) -> Dock {
        *self
    }

    fn face(self, tab: Id) -> Face {
        let open = self.tab(tab).expect("a tab that is open");
        let sign = sign(self, &open);
        let (named, hinted, told, marked) = (open.clone(), open.clone(), open.clone(), open);
        Face {
            sign,
            name: Memo::new(move |_| match &named {
                Open::File(file) => disk::name(&file.path.get()),
                Open::Terminal(terminal) => terminal.title.get(),
                Open::Diff(diff) => diff.file_name(),
            }),
            hint: Memo::new(move |_| match &hinted {
                Open::File(file) => hint(self, file),
                Open::Terminal(terminal) => match terminal.state.get() {
                    State::Ended(_) => format!("{}, ended", place(self, terminal)),
                    State::Waiting => format!("{}, not running", place(self, terminal)),
                    _ => place(self, terminal),
                },
                Open::Diff(diff) => diff::hint(self, diff),
            }),
            tip: Memo::new(move |_| match &told {
                Open::File(file) => disk::shown(&file.path.get()),
                Open::Terminal(terminal) => {
                    format!("{}\n{}", terminal.title.get(), disk::shown(&terminal.folder.get()))
                }
                Open::Diff(diff) => format!("Changes in\n{}", diff::path(diff)),
            }),
            mark: Memo::new(move |_| match &marked {
                Open::File(file) if file.unsaved.get() => Some(Mark { color: self.colors().subtle, says: "unsaved" }),
                _ => None,
            }),
            can_close: Memo::new(|_| true),
        }
    }

    fn body(self, tab: Id, is_shown: Memo<bool>) -> AnyView {
        match self.tab(tab).expect("a tab that is open") {
            Open::File(file) => {
                let editor =
                    editor::view(self, &file).style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0));
                Stack::vertical()
                    .children((trouble_bar(self, &file), find::view(self, &file), editor))
                    .style(|s| s.size_full())
                    .into_any()
            }
            Open::Terminal(terminal) => screen::view(self, &terminal).into_any(),
            Open::Diff(diff) => {
                let view = diff::view(self, &diff);
                Effect::new(move |_| {
                    if is_shown.get() && diff.is_stale() {
                        self.look_at_diff(&diff);
                    }
                });
                view.into_any()
            }
        }
    }

    fn bar(self, group: GroupKey) -> Option<AnyView> {
        Some(controls(self, group).into_any())
    }

    fn nothing(self) -> AnyView {
        nothing_open(self).into_any()
    }

    fn outline(self, _: GroupKey) -> Option<Color> {
        None
    }

    fn choose(self, tab: Id) {
        self.show(tab);
    }

    fn focus(self, tab: Id) {
        self.show(tab);
    }

    fn return_keyboard(self) {
        self.return_keyboard();
    }

    fn came_up(self, tab: Id) {
        if let Some(Open::File(file)) = self.tab(tab) {
            file.restore_scroll();
        }
    }

    fn close(self, tab: Id) {
        self.close(Closing::Tab(tab));
    }

    fn menu(self, at: Point, tab: Id) {
        self.open_menu(self.tab_menu(Menu::new(at), tab));
    }
}

/// What can be done with the terminal in front, after the tabs.
fn controls(app: App, key: GroupKey) -> impl IntoView {
    let front = Memo::new(move |_| app.layout.with(|layout| layout.group(key)?.front));
    let is_bottom = app.layout.with_untracked(|layout| layout.is_at_bottom(key));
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
        row_button(42.0, action)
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
        let reload = is_changed.then(|| button("Reload", Weight::Quiet, reload));
        Stack::horizontal()
            .children((
                icon(app, || icons::WARNING, 16.0, |c| c.warning),
                Label::new(message).style(|s| s.apply(theme::wrapped()).flex_grow(1.0).flex_basis(0.0)),
            ))
            .children(reload.into_iter().collect::<Vec<_>>())
            .children(button("Save a Copy…", Weight::Quiet, copy))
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
        s.apply(theme::raised())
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
        let cancel = move |label| button(label, Weight::Quiet, move || app.cancel_question());
        // Someone who types on for a terminal must not have given trust with that.
        let is_careful = matches!(question, Question::Trust(_) | Question::Ask(Ask { is_careful: true, .. }));
        let (what, details, buttons) = match question {
            Question::Close(loss) => about_closing(app, &loss),
            Question::Trust(launch) => {
                let what = format!("Trust {} to open a terminal?", disk::name(&launch.root.path));
                let Launch { root, folder, shell, .. } = &launch;
                let mut details = format!("{} starts in\n{}\n\n", shell.name, disk::shown(folder));
                if *folder != root.path {
                    details += &format!("The trust is for everything in\n{}\n\n", disk::shown(&root.path));
                }
                details += "Whatever runs in it can do all that you can, also outside of this folder. Without trust nothing starts.";
                let open = button("Trust and Open", Weight::Primary, move || app.trust_and_open(launch.clone()));
                (what, details, vec![cancel("Cancel"), open])
            }
            Question::Ask(Ask { what, details, choices, .. }) => {
                let choice = |(label, weight, action): Choice| {
                    button(label, weight, move || {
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
                (what, details.into(), vec![cancel("Cancel"), button("Paste", Weight::Primary, paste)])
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
            .style(move |s| s.apply(theme::raised()).width(460.0).max_width(92.pct()).gap(14.0).padding(18.0));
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
fn about_closing(app: App, loss: &Loss) -> (String, String, Vec<Button>) {
    let (closing, files, terminals) = (loss.closing, &loss.files[..], &loss.terminals[..]);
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
    let mut buttons = vec![button(cancel, Weight::Quiet, move || app.cancel_question())];
    if files.is_empty() {
        buttons.push(button("End", Weight::Primary, move || app.close_anyway()));
    } else {
        buttons.push(button("Discard", Weight::Plain, move || app.close_anyway()));
        buttons.push(button("Save", Weight::Primary, move || app.save_and_close()));
    }
    (what, details.join("\n"), buttons)
}
