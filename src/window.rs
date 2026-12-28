//! The window: the explorer and the editor as two panes, the tabs, and what
//! comes up between them.

use std::path::PathBuf;
use std::rc::Rc;

use floem::accesskit::Role;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::prelude::*;
use floem::style::{CursorStyle, FocusScope};
use floem::text::FontWeight;
use floem::ui_events::pointer::PointerButton;

use crate::app::{App, Closing, Question};
use crate::disk::{self, Trouble};
use crate::editor::{self, OpenFile};
use crate::theme::{self, Weight, button, icon, icon_button, icons, row_button, semibold, shortened};
use crate::{explorer, find, frame};

/// How wide the explorer is at first, at least and at most.
const EXPLORER: (f64, f64, f64) = (228.0, 180.0, 420.0);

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
    let work =
        Stack::vertical().children((tabs(app), trouble_bar(app), find::view(app), editors(app))).style(move |s| {
            let c = app.colors();
            s.apply(theme::pane(c, c.editor)).flex_grow(1.0).flex_basis(0.0).height_full()
        });
    let panes = Stack::horizontal()
        .children((sidebar, grip(app, width).style(move |s| s.apply_if(!shows_folders(), |s| s.hide())), work))
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).padding_horiz(theme::GAP));
    let whole = Stack::vertical()
        .children((frame::title_bar(app), panes, notice_bar(app), frame::status(app), frame::menu(app), question(app)))
        .children(frame::edges(app));
    let id = whole.view_id();
    whole
        .window_title(move || {
            let file = app.active_file();
            file.map_or_else(|| "Xvibecode".into(), |file| format!("{} - Xvibecode", disk::shown(&file.path)))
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
        .on_event_cont(listener::ThemeChanged, move |_, theme| app.theme.set(*theme))
        .style(move |s| s.size_full().apply(theme::window(app.colors())))
}

/// The keys that work wherever the keyboard is. Whether this was one.
fn shortcut(app: App, pressed: &KeyboardEvent) -> bool {
    let (control, shift) = (Modifiers::CONTROL, Modifiers::SHIFT);
    if app.question.with_untracked(Option::is_some) {
        let is_escape = pressed.key == Key::Named(NamedKey::Escape);
        if is_escape {
            app.cancel_closing();
        }
        // The buttons of the question get the others.
        return is_escape;
    }
    if app.menu.with_untracked(Option::is_some) {
        return false;
    }
    match &pressed.key {
        Key::Named(NamedKey::Tab) if pressed.modifiers == control => app.next_file(true),
        Key::Named(NamedKey::Tab) if pressed.modifiers == control | shift => app.next_file(false),
        Key::Named(NamedKey::F5) if pressed.modifiers.is_empty() => app.look_again(),
        Key::Character(key) if pressed.modifiers == control => match key.to_ascii_lowercase().as_str() {
            "s" => app.save(),
            "f" => app.find.open(app),
            "b" if app.roots.with_untracked(|roots| !roots.is_empty()) => app.toggle_sidebar(),
            "w" => {
                if let Some(file) = app.active_file_untracked() {
                    app.close(Closing::File(file.id));
                }
            }
            _ => return false,
        },
        _ => return false,
    }
    true
}

/// The gap between the two panes, all of which can be dragged.
fn grip(app: App, width: RwSignal<f64>) -> impl IntoView {
    let (dragging, hovered) = (RwSignal::new(false), RwSignal::new(false));
    let mark = Empty::new().style(move |s| {
        let c = app.colors();
        match dragging.get() || hovered.get() {
            true => s.size(4.0, 44.0).background(c.accent).border_radius(2.0),
            false => s.size(3.0, 28.0).background(c.strong_border.with_alpha(0.6)).border_radius(1.5),
        }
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
                let by = moved.current.logical_point().x - theme::GAP / 2.0;
                width.update(|width| *width = (*width + by).clamp(EXPLORER.1, EXPLORER.2));
            }
        })
        .on_event_stop(listener::PointerUp, move |_, _| dragging.set(false))
        .on_event_cont(listener::PointerEnter, move |_, _| hovered.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| hovered.set(false))
        .style(|s| {
            s.width(theme::GAP)
                .height_full()
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .cursor(CursorStyle::ColResize)
        })
}

fn tabs(app: App) -> impl IntoView {
    let hints = Memo::new(move |_| {
        app.files.with(|files| disk::hints(&files.iter().map(|file| file.path.clone()).collect::<Vec<PathBuf>>()))
    });
    let width = RwSignal::new(0.0);
    let tabs = Stack::horizontal()
        .keyed_children(move || app.files.get(), |file| file.id, move |file| tab(app, file, hints, width))
        .style(|s| s.height_full());
    Scroll::new(tabs)
        .on_event_cont(listener::LayoutChanged, move |_, layout| {
            if width.get_untracked() != layout.new_box.width() {
                width.set(layout.new_box.width());
            }
        })
        .scroll_style(|s| s.hide_bars(true).vertical_scroll_as_horizontal(true))
        .style(move |s| {
            s.width_full()
                .height(theme::STRIP)
                .flex_shrink(0.0)
                .padding_horiz(6.0)
                .border_bottom(1.0)
                .border_color(app.colors().rule)
                .apply_if(app.files.with(Vec::is_empty), |s| s.hide())
        })
}

fn tab(app: App, file: Rc<OpenFile>, hints: Memo<Vec<String>>, strip: RwSignal<f64>) -> impl IntoView {
    let (id, unsaved, name) = (file.id, file.unsaved, disk::name(&file.path));
    let hint = move || {
        let at = app.files.with(|files| files.iter().position(|file| file.id == id));
        at.and_then(|at| hints.with(|hints| hints.get(at).cloned())).unwrap_or_default()
    };
    let is_active = move || app.active.get() == Some(id);
    let (is_near, has_keys) = (RwSignal::new(false), RwSignal::new(false));
    let label = Button::new()
        .children((
            icon(app, || icons::FILE, 15.0, |c| c.muted),
            Label::new(name.clone()).style(|s| s.apply(semibold()).apply(shortened()).max_width(220.0)),
            Label::new(hint).style(move |s| {
                let s = s.apply(shortened()).max_width(154.0).font_size(12.0).color(app.colors().subtle);
                s.apply_if(hint().is_empty(), |s| s.hide())
            }),
            // It keeps its place, so that the first edit moves nothing.
            Empty::new().style(move |s| {
                let color = if unsaved.get() { app.colors().subtle } else { Color::TRANSPARENT };
                s.size(8.0, 8.0).border_radius(4.0).flex_shrink(0.0).background(color)
            }),
        ))
        .accessible_role(Role::Tab)
        .semantics({
            let name = name.clone();
            move |node| {
                node.set_label(if unsaved.get() { format!("{name}, unsaved") } else { name.clone() });
                node.set_selected(is_active());
            }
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
    let path = disk::shown(&file.path);
    let label = theme::tip(app, label, move || path.clone());
    let shows_close = move || is_active() || is_near.get() || has_keys.get();
    let close = Button::new()
        .children(icon(app, || icons::CLOSE, 13.0, move |c| if shows_close() { c.subtle } else { Color::TRANSPARENT }))
        .on_click(move |_| _ = app.close(Closing::File(id)))
        .on_event_cont(listener::FocusGained, move |_, _| has_keys.set(true))
        .on_event_cont(listener::FocusLost, move |_, _| has_keys.set(false))
        .accessible_label(format!("Close {name}"))
        .style(move |s| {
            let c = app.colors();
            s.size(20.0, 20.0)
                .items_center()
                .justify_center()
                .border_radius(5.0)
                .hover(|s| s.background(c.hover))
                .apply(theme::focus_ring(c))
        });
    let tab = Stack::horizontal()
        .children((label, close))
        // Also what Enter does on the name.
        .on_event_stop(listener::Click, move |_, _| app.show_file(id))
        .on_event_cont(listener::PointerDown, move |_, press| {
            if press.button == Some(PointerButton::Auxiliary) {
                app.close(Closing::File(id));
            }
        })
        .on_event_cont(listener::PointerEnter, move |_, _| is_near.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| is_near.set(false));
    let view = tab.view_id();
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

/// The editors stay as they are while another one is in front.
fn editors(app: App) -> impl IntoView {
    let in_front = move || {
        let active = app.active.get()?;
        app.files.with(|files| files.iter().position(|file| file.id == active))
    };
    let files = Tab::new(
        in_front,
        move || app.files.get(),
        |file| file.id,
        move |file| editor::view(app, &file).style(|s| s.size_full()),
    )
    .style(move |s| s.size_full().apply_if(app.active.get().is_none(), |s| s.hide()));
    let hint = Label::new("Choose a file on the left.").style(move |s| {
        let is_needed = app.active.get().is_none() && app.has_roots();
        s.color(app.colors().subtle).apply_if(!is_needed, |s| s.hide())
    });
    Stack::new()
        .children((files, hint, start(app)))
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
                Label::new(message).style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).text_wrap()),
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
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).text_wrap());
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

/// Save, discard or cancel. Nothing behind it can be used meanwhile.
fn question(app: App) -> impl IntoView {
    let ask = move |Question { closing, files }: Question| {
        let names: Vec<_> = files.iter().map(|file| disk::shown(&file.path)).collect();
        let what = match (closing, &files[..]) {
            (_, [file]) => format!("Save the changes to {}?", disk::name(&file.path)),
            (_, files) => format!("Save the changes to {} files?", files.len()),
        };
        let save = button(app, "Save", Weight::Primary, move || app.save_and_close());
        let first = save.view_id();
        Timer::next_frame(move || first.request_focus());
        let panel = Stack::vertical()
            .children((
                Label::new(what).style(|s| s.apply(semibold()).font_size(15.0).text_wrap()),
                Label::new(names.join("\n")).style(move |s| s.text_wrap().line_height(1.4).color(app.colors().muted)),
                Stack::horizontal()
                    .children((
                        button(app, "Cancel", Weight::Quiet, move || app.cancel_closing()),
                        button(app, "Discard", Weight::Plain, move || app.discard_and_close()),
                        save,
                    ))
                    .style(|s| s.gap(8.0).justify_end()),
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
