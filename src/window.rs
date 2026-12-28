//! The window: the explorer, the tabs and the terminals below them as panes, and
//! what comes up between them.

use std::path::PathBuf;
use std::rc::Rc;

use floem::accesskit::Role;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::kurbo::{Point, Vec2};
use floem::prelude::*;
use floem::style::{CursorStyle, FocusScope};
use floem::text::FontWeight;
use floem::ui_events::pointer::PointerButton;

use crate::app::{App, Closing, Group, Launch, Question, Tab as Open};
use crate::disk::{self, Trouble};
use crate::editor::{self, OpenFile};
use crate::frame::Menu;
use crate::terminal::{State, Terminal};
use crate::theme::{self, Weight, button, icon, icon_button, icons, row_button, semibold, shortened};
use crate::{explorer, find, frame, keys, screen};

/// How wide the explorer is at first, at least and at most.
const EXPLORER: (f64, f64, f64) = (228.0, 180.0, 420.0);
/// How high the terminals are at first and at least, and what is left above them.
const PANEL: (f64, f64, f64) = (260.0, 96.0, 200.0);

pub fn view(app: App) -> impl IntoView {
    let width = RwSignal::new(EXPLORER.0);
    let shows_folders = move || app.sidebar.get() && app.has_roots();
    let sidebar = Stack::new().children(explorer::view(app)).style(move |s| {
        let c = app.colors();
        s.apply(theme::pane(c, c.explorer))
            .width(width.get())
            .max_width(50.pct())
            .height_full()
            .flex_shrink(0.0)
            .apply_if(!shows_folders(), |s| s.hide())
    });
    let drag = move |by: Vec2| width.update(|width| *width = (*width + by.x).clamp(EXPLORER.1, EXPLORER.2));
    let grip = grip(app, false, drag).style(move |s| s.apply_if(!shows_folders(), |s| s.hide()));
    let panes = Stack::horizontal()
        .children((sidebar, grip, work(app)))
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).padding_horiz(theme::GAP));
    let whole = Stack::vertical()
        .children((frame::title_bar(app), panes, notice_bar(app), frame::status(app), frame::menu(app), question(app)))
        .children(frame::edges(app));
    let id = whole.view_id();
    whole
        .window_title(move || match app.main.front() {
            None => "Xvibecode".into(),
            Some(Open::File(file)) => format!("{} - Xvibecode", disk::shown(&file.path)),
            Some(Open::Terminal(terminal)) => {
                format!("{} - {} - Xvibecode", terminal.title.get(), disk::shown(&terminal.folder))
            }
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
                let is_covered =
                    app.question.with_untracked(Option::is_some) || app.menu.with_untracked(Option::is_some);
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
        .on_event_cont(listener::WindowMaximizeChanged, move |_, is_maximized| app.maximized.set(*is_maximized))
        .on_event_cont(listener::ThemeChanged, move |_, theme| app.show_colors(*theme, app.accent.get_untracked()))
        .style(move |s| s.size_full().apply(theme::window(app.colors())))
}

/// The keys that work wherever the keyboard is. Whether this was one.
fn shortcut(app: App, pressed: &KeyboardEvent) -> bool {
    let (control, shift) = (Modifiers::CONTROL, Modifiers::SHIFT);
    if app.question.with_untracked(Option::is_some) {
        let is_escape = pressed.key == Key::Named(NamedKey::Escape);
        if is_escape {
            app.cancel_question();
        }
        // The buttons of the question get the others.
        return is_escape;
    }
    if app.menu.with_untracked(Option::is_some) {
        return false;
    }
    match &pressed.key {
        Key::Named(NamedKey::Tab) if pressed.modifiers == control => app.next_tab(true),
        Key::Named(NamedKey::Tab) if pressed.modifiers == control | shift => app.next_tab(false),
        _ if pressed.code == Code::Backquote && pressed.modifiers == control => app.go_to_panel(),
        _ if pressed.code == Code::Backquote && pressed.modifiers == control | shift => {
            app.new_terminal(Point::new(app.window_size().width / 2.0, theme::TITLE_BAR));
        }
        // The rest is for the shell.
        _ if app.terminal_in_use().is_some() => return false,
        Key::Named(NamedKey::F5) if pressed.modifiers.is_empty() => app.look_again(),
        Key::Character(key) if pressed.modifiers == control => match key.to_ascii_lowercase().as_str() {
            "s" => app.save(),
            "f" => app.find.open(app),
            "b" if app.roots.with_untracked(|roots| !roots.is_empty()) => app.toggle_sidebar(),
            "w" => {
                if let Some(id) = app.main.front.get_untracked() {
                    app.close(Closing::Tab(id));
                }
            }
            _ => return false,
        },
        _ => return false,
    }
    true
}

/// The tabs, and below them the terminals.
fn work(app: App) -> impl IntoView {
    let height = RwSignal::new(PANEL.0);
    let shows_panel = move || app.panel.get() && app.bottom.front.get().is_some();
    let main = Stack::vertical()
        .children((tabs(app, app.main), trouble_bar(app), find::view(app), contents(app)))
        .style(move |s| {
            let c = app.colors();
            s.apply(theme::pane(c, c.editor)).width_full().flex_grow(1.0).flex_basis(0.0)
        });
    let drag = move |by: Vec2| {
        let most = (app.window_size().height - PANEL.2).max(PANEL.1);
        height.update(|height| *height = (*height - by.y).clamp(PANEL.1, most));
    };
    let bottom = Stack::vertical().children((tabs(app, app.bottom), views(app, app.bottom))).style(move |s| {
        let c = app.colors();
        s.apply(theme::pane(c, c.editor))
            .width_full()
            .height(height.get())
            .max_height(70.pct())
            .flex_shrink(0.0)
            .apply_if(!shows_panel(), |s| s.hide())
    });
    let grip = grip(app, true, drag).style(move |s| s.apply_if(!shows_panel(), |s| s.hide()));
    Stack::vertical()
        .children((main, grip, bottom))
        .style(|s| s.height_full().flex_grow(1.0).flex_basis(0.0).min_width(0.0))
}

/// The gap between two panes, all of which can be dragged. `drag` is told how far.
fn grip(app: App, is_row: bool, drag: impl Fn(Vec2) + 'static) -> impl IntoView {
    let (dragging, hovered) = (RwSignal::new(false), RwSignal::new(false));
    let mark = Empty::new().style(move |s| {
        let c = app.colors();
        let is_held = dragging.get() || hovered.get();
        let (thick, long) = if is_held { (4.0, 44.0) } else { (3.0, 28.0) };
        let s = if is_row { s.size(long, thick) } else { s.size(thick, long) };
        s.border_radius(thick / 2.0).background(if is_held { c.accent } else { c.strong_border.with_alpha(0.6) })
    });
    Stack::new()
        .children(mark)
        .on_event_stop(listener::PointerDown, move |cx, press| {
            if let Some(pointer) = press.pointer.pointer_id {
                cx.request_pointer_capture(pointer);
                dragging.set(true);
            }
        })
        .on_event_stop(listener::PointerMove, move |_, moved| {
            if dragging.get_untracked() {
                let middle = theme::GAP / 2.0;
                drag(moved.current.logical_point() - Point::new(middle, middle));
            }
        })
        .on_event_stop(listener::PointerUp, move |_, _| dragging.set(false))
        .on_event_cont(listener::PointerEnter, move |_, _| hovered.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| hovered.set(false))
        .style(move |s| {
            let s = s.flex_shrink(0.0).items_center().justify_center();
            if is_row {
                s.height(theme::GAP).width_full().cursor(CursorStyle::RowResize)
            } else {
                s.width(theme::GAP).height_full().cursor(CursorStyle::ColResize)
            }
        })
}

/// A row of tabs, and what can be done with the terminal in front.
fn tabs(app: App, group: Group) -> impl IntoView {
    let width = RwSignal::new(0.0);
    let tabs = Stack::horizontal()
        .keyed_children(move || group.tabs.get(), Open::id, move |open| tab(app, group, open, width))
        .style(|s| s.height_full());
    let tabs = Scroll::new(tabs)
        .on_event_cont(listener::LayoutChanged, move |_, layout| {
            if width.get_untracked() != layout.new_box.width() {
                width.set(layout.new_box.width());
            }
        })
        .scroll_style(|s| s.hide_bars(true).vertical_scroll_as_horizontal(true))
        .style(|s| s.height_full().flex_grow(1.0).flex_basis(0.0).min_width(0.0));
    Stack::horizontal().children((tabs, controls(app, group))).style(move |s| {
        s.width_full()
            .height(theme::STRIP)
            .flex_shrink(0.0)
            .padding_horiz(6.0)
            .border_bottom(1.0)
            .border_color(app.colors().rule)
            .apply_if(group.tabs.with(Vec::is_empty), |s| s.hide())
    })
}

fn controls(app: App, group: Group) -> impl IntoView {
    let is_bottom = group.front == app.bottom.front;
    let move_front = move || {
        if let Some(id) = group.front.get_untracked() {
            app.move_terminal(id);
        }
    };
    let (sign, way) =
        if is_bottom { (icons::UP_TO, "Move to the editor") } else { (icons::DOWN_TO, "Move to the bottom") };
    let mut buttons = vec![icon_button(app, move || sign, move || way, move_front).into_any()];
    let row = Stack::horizontal();
    let id = row.view_id();
    if is_bottom {
        let below = move || {
            let row = id.visual_rect();
            Point::new(row.x0, row.y1 + 4.0)
        };
        let choose = move || app.open_menu(app.terminal_choices(below()));
        let more = icon_button(app, || icons::DOWN, || "Choose the folder or the shell", choose);
        let new = icon_button(app, || icons::PLUS, || "New terminal (Ctrl+Shift+`)", move || app.new_terminal(below()));
        buttons.insert(0, more.into_any());
        buttons.insert(0, new.into_any());
        let hide = icon_button(app, || icons::CLOSE, || "Hide the terminals (Ctrl+`)", move || app.toggle_panel());
        buttons.push(hide.into_any());
    }
    let is_needed = move || group.front().is_some_and(|open| open.terminal().is_some());
    row.children(buttons).style(move |s| {
        s.flex_shrink(0.0).gap(2.0).padding_left(6.0).items_center().apply_if(!is_needed(), |s| s.hide())
    })
}

/// Where a terminal was started: the name of the folder, with as much before it as
/// tells it from the others.
fn place(app: App, terminal: &Terminal) -> String {
    app.roots.with(|roots| {
        let paths: Vec<_> = roots.iter().map(|root| root.path.clone()).collect();
        let Some(at) = roots.iter().position(|root| root.id == terminal.root) else { return String::new() };
        let root = PathBuf::from(&disk::hints(&paths)[at]).join(disk::name(&paths[at]));
        let within = terminal.folder.strip_prefix(&paths[at]).unwrap_or(&terminal.folder);
        disk::shown(&root.join(within).components().collect::<PathBuf>())
    })
}

/// As much of the path of a file as tells it from the others that are open.
fn hint(app: App, file: &OpenFile) -> String {
    let files: Vec<_> = app.main.tabs.get().into_iter().filter_map(Open::file).collect();
    let paths: Vec<_> = files.iter().map(|file| file.path.clone()).collect();
    let at = files.iter().position(|other| other.id == file.id);
    at.map(|at| disk::hints(&paths).swap_remove(at)).unwrap_or_default()
}

fn tab(app: App, group: Group, open: Open, strip: RwSignal<f64>) -> impl IntoView {
    let id = open.id();
    let (named, hinted, marked, told) = (open.clone(), open.clone(), open.clone(), open.clone());
    let name = Memo::new(move |_| match &named {
        Open::File(file) => disk::name(&file.path),
        Open::Terminal(terminal) => terminal.title.get(),
    });
    let hint = Memo::new(move |_| match &hinted {
        Open::File(file) => hint(app, file),
        Open::Terminal(terminal) if matches!(terminal.state.get(), State::Ended(_)) => {
            format!("{}, ended", place(app, terminal))
        }
        Open::Terminal(terminal) => place(app, terminal),
    });
    let is_unsaved = Memo::new(move |_| matches!(&marked, Open::File(file) if file.unsaved.get()));
    let path = move || match &told {
        Open::File(file) => disk::shown(&file.path),
        Open::Terminal(terminal) => format!("{}\n{}", terminal.title.get(), disk::shown(&terminal.folder)),
    };
    let sign = match &open {
        Open::File(file) => theme::file_icon(app, &disk::name(&file.path)).into_any(),
        Open::Terminal(_) => icon(app, || icons::TERMINAL, 15.0, |c| c.muted).into_any(),
    };
    let is_active = move || group.front.get() == Some(id);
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
    let tab = Stack::horizontal().children((label, close));
    let view = tab.view_id();
    let tab = tab
        // Also what Enter does on the name.
        .on_event_stop(listener::Click, move |_, _| app.show(id))
        .on_event_cont(listener::PointerDown, move |_, press| match press.button {
            Some(PointerButton::Auxiliary) => _ = app.close(Closing::Tab(id)),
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
        let line = if is_active() { app.colors().accent.with_alpha(0.75) } else { Color::TRANSPARENT };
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

/// What the tabs show. The others stay as they are while one is in front.
fn views(app: App, group: Group) -> impl IntoView {
    let in_front = move || {
        let front = group.front.get()?;
        group.tabs.with(|tabs| tabs.iter().position(|tab| tab.id() == front))
    };
    let view = move |open: Open| match open {
        Open::File(file) => editor::view(app, &file).style(|s| s.size_full()).into_any(),
        Open::Terminal(terminal) => screen::view(app, &terminal).into_any(),
    };
    Tab::new(in_front, move || group.tabs.get(), Open::id, view).style(move |s| {
        let s = s.size_full().min_height(0.0);
        s.apply_if(group.front.get().is_none(), |s| s.hide())
    })
}

fn contents(app: App) -> impl IntoView {
    let hint = Label::new("Choose a file on the left.").style(move |s| {
        let is_needed = app.main.front.get().is_none() && app.has_roots();
        s.color(app.colors().subtle).apply_if(!is_needed, |s| s.hide())
    });
    Stack::new()
        .children((views(app, app.main), hint, start(app)))
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).items_center().justify_center())
}

/// How to begin, while there is no folder.
fn start(app: App) -> impl IntoView {
    let open = row_button(app, 42.0, move || app.choose_folder())
        .children((
            icon(app, || icons::FOLDER_OPEN, 17.0, |c| c.accent_text),
            Label::new("Open folder")
                .style(|s| s.font_size(13.5).font_weight(FontWeight::MEDIUM).width(96.0).flex_shrink(0.0)),
            Label::new("Browse it and edit its files. Nothing in it is run.")
                .style(move |s| s.apply(shortened()).color(app.colors().muted)),
        ))
        .style(|s| s.gap(12.0).padding_horiz(10.0).border_radius(8.0));
    Stack::vertical()
        .children((Label::new("Open a folder to begin").style(|s| s.apply(semibold()).font_size(19.0)), open))
        .style(move |s| {
            let s = s.width(540.0).max_width(92.pct()).gap(20.0).padding_bottom(40.0);
            s.apply_if(app.has_roots(), |s| s.hide())
        })
}

/// What went wrong with the file in front. Its edits are safe in the editor.
fn trouble_bar(app: App) -> impl IntoView {
    let bar = move |(file, trouble): (Rc<OpenFile>, Trouble)| {
        let name = disk::name(&file.path);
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
    let shown = move || app.active_file().and_then(|file| file.trouble.get().map(|trouble| (file, trouble)));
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
        let is_careful = matches!(question, Question::Trust(_));
        let (what, details, buttons) = match question {
            Question::Close { closing, files, terminals } => about_closing(app, closing, &files, &terminals),
            Question::Trust(launch) => {
                let what = format!("Trust {} to open a terminal?", disk::name(&launch.root.path));
                let Launch { root, folder, shell } = &launch;
                let mut details = format!("{} starts in\n{}\n\n", shell.name, disk::shown(folder));
                if *folder != root.path {
                    details += &format!("The trust is for everything in\n{}\n\n", disk::shown(&root.path));
                }
                details += "Whatever runs in it can do all that you can, also outside of this folder. Without trust nothing starts.";
                let open = button(app, "Trust and Open", Weight::Primary, move || app.trust_and_open(launch.clone()));
                (what, details, vec![cancel("Cancel"), open])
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
                Label::new(what).style(|s| s.apply(semibold()).apply(theme::wrapped()).font_size(15.0)),
                Label::new(details)
                    .style(move |s| s.apply(theme::wrapped()).line_height(1.4).color(app.colors().muted)),
                Stack::horizontal().children(buttons).style(|s| s.gap(8.0).justify_end()),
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
        [file] => format!("the changes to {}", disk::name(&file.path)),
        _ => format!("the changes to {} files", files.len()),
    };
    let what = match (files, terminals, closing) {
        (_, _, Closing::Terminals(_)) => format!("End {running} as well?"),
        ([], ..) => format!("End {running}?"),
        (_, [], _) => format!("Save {changes}?"),
        _ => format!("Save {changes} and end {running}?"),
    };
    let mut details: Vec<_> = files.iter().map(|file| disk::shown(&file.path)).collect();
    details.extend(
        terminals
            .iter()
            .map(|terminal| format!("{} in {}", terminal.title.get_untracked(), disk::shown(&terminal.folder))),
    );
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
