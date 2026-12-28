//! The window: the explorer, the tabs, and what comes up between them.

use std::path::PathBuf;
use std::rc::Rc;

use floem::accesskit::Role;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::prelude::*;
use floem::style::{ContextValue, CursorStyle, FocusScope, ThemeExpr};
use floem::ui_events::pointer::PointerButton;

use crate::app::{App, Closing, Question};
use crate::disk::{self, Trouble};
use crate::editor::{self, OpenFile};
use crate::{explorer, find};

/// For text that matters less. Floem's own muted text is hard to read.
pub fn quiet(theme: ThemeExpr) -> ContextValue<Color> {
    theme.map(|theme| theme.text().with_alpha(0.65))
}

pub fn view(app: App) -> impl IntoView {
    let width = RwSignal::new(240.0);
    let sidebar = Stack::new().children(explorer::view(app)).style(move |s| {
        s.width(width.get())
            .height_full()
            .flex_shrink(0.0)
            .with_theme(|s, t| s.background(t.bg_base()))
            .apply_if(!app.sidebar.get(), |s| s.hide())
    });
    let work = Stack::vertical()
        .children((top_row(app), trouble_bar(app), find::view(app), editors(app)))
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).height_full());
    Stack::vertical()
        .children((
            Stack::horizontal()
                .children((sidebar, divider(app, width), work))
                .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0)),
            notice_bar(app),
            question(app),
        ))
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
        .on_event_cont(listener::WindowCloseRequested, move |cx, _| {
            if !app.close(Closing::Window) {
                cx.prevent_default();
            }
        })
        .on_event_cont(listener::WindowGainedFocus, move |_, _| app.look_again())
        .on_event_cont(listener::ThemeChanged, move |_, theme| app.theme.set(*theme))
        .style(|s| s.size_full().with_theme(|s, t| s.background(t.bg_base()).color(t.text())))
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
    match &pressed.key {
        Key::Named(NamedKey::Tab) if pressed.modifiers == control => app.next_file(true),
        Key::Named(NamedKey::Tab) if pressed.modifiers == control | shift => app.next_file(false),
        Key::Named(NamedKey::F5) if pressed.modifiers.is_empty() => app.look_again(),
        Key::Character(key) if pressed.modifiers == control => match key.to_ascii_lowercase().as_str() {
            "s" => app.save(),
            "f" => app.find.open(app),
            "b" => {
                app.sidebar.update(|shown| *shown = !*shown);
                match app.active_file_untracked() {
                    Some(file) if !app.sidebar.get_untracked() => file.focus(),
                    _ => app.tree.focus(),
                }
            }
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

fn divider(app: App, width: RwSignal<f64>) -> impl IntoView {
    let dragging = RwSignal::new(false);
    Empty::new()
        .on_event_stop(listener::PointerDown, move |cx, press| {
            if let Some(pointer) = press.pointer.pointer_id {
                cx.request_pointer_capture(pointer);
                dragging.set(true);
            }
        })
        .on_event_stop(listener::PointerMove, move |_, moved| {
            if dragging.get_untracked() {
                width.update(|width| *width = (*width + moved.current.logical_point().x).clamp(140.0, 600.0));
            }
        })
        .on_event_stop(listener::PointerUp, move |_, _| dragging.set(false))
        .style(move |s| {
            s.width(4.0)
                .height_full()
                .flex_shrink(0.0)
                .cursor(CursorStyle::ColResize)
                .with_theme(|s, t| s.background(t.bg_elevated()).hover(|s| s.background(t.primary())))
                .apply_if(!app.sidebar.get(), |s| s.hide())
        })
}

fn top_row(app: App) -> impl IntoView {
    let hints = Memo::new(move |_| {
        app.files.with(|files| disk::hints(&files.iter().map(|file| file.path.clone()).collect::<Vec<PathBuf>>()))
    });
    let tabs = Stack::horizontal()
        .keyed_children(move || app.files.get(), |file| file.id, move |file| tab(app, file, hints))
        .style(|s| s.height_full());
    let theme = Label::new("◐")
        .on_event_stop(listener::Click, move |_, _| app.switch_theme())
        .accessible_role(Role::Button)
        .accessible_label("Switch theme")
        .style(|s| s.padding_horiz(10.0).height_full().items_center().selectable(false).theme_hover());
    let theme = Tooltip::new(theme, || "Switch between light and dark").style(|s| s.height_full().flex_shrink(0.0));
    let tabs = Scroll::new(tabs)
        .scroll_style(|s| s.hide_bars(true).vertical_scroll_as_horizontal(true))
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).height_full());
    Stack::horizontal().children((tabs, theme)).style(|s| {
        s.height(32.0).width_full().flex_shrink(0.0).items_center().with_theme(|s, t| s.background(t.bg_elevated()))
    })
}

fn tab(app: App, file: Rc<OpenFile>, hints: Memo<Vec<String>>) -> impl IntoView {
    let (id, unsaved, name) = (file.id, file.unsaved, disk::name(&file.path));
    let hint = move || {
        let at = app.files.with(|files| files.iter().position(|file| file.id == id));
        at.and_then(|at| hints.with(|hints| hints.get(at).cloned())).unwrap_or_default()
    };
    let is_active = move || app.active.get() == Some(id);
    let close = Label::new("×")
        .on_event_stop(listener::Click, move |_, _| _ = app.close(Closing::File(id)))
        .accessible_role(Role::Button)
        .accessible_label(format!("Close {name}"))
        .style(|s| s.padding_horiz(5.0).border_radius(4.0).focus_none().theme_hover());
    let line = Stack::horizontal()
        .children((
            Label::new("●").style(move |s| {
                s.font_size(10.0).with_theme(|s, t| s.color(t.warning())).apply_if(!unsaved.get(), |s| s.hide())
            }),
            Label::new(name.clone()).style(|s| s.focus_none()),
            Label::new(hint).style(|s| s.font_size(12.0).focus_none().with_theme(|s, t| s.color(quiet(t)))),
            close,
        ))
        .on_event_stop(listener::Click, move |_, _| app.show_file(id))
        .on_event_cont(listener::PointerDown, move |_, press| {
            if press.button == Some(PointerButton::Auxiliary) {
                app.close(Closing::File(id));
            }
        })
        .accessible_role(Role::Tab)
        .semantics(move |node| {
            node.set_label(if unsaved.get() { format!("{name}, unsaved") } else { name.clone() });
            node.set_selected(is_active());
        })
        .style(move |s| {
            let active = is_active();
            s.height_full()
                .padding_left(12.0)
                .padding_right(6.0)
                .gap(6.0)
                .items_center()
                .selectable(false)
                .border_right(1.0)
                .border_top(2.0)
                .with_theme(move |s, t| {
                    let s = s.border_right_color(t.border_muted());
                    if active {
                        s.background(t.bg_base()).border_top_color(t.primary())
                    } else {
                        s.border_top_color(t.bg_elevated()).hover(|s| s.background(t.bg_overlay()))
                    }
                })
        });
    let path = disk::shown(&file.path);
    Tooltip::new(line, move || path.clone()).style(|s| s.height_full().flex_shrink(0.0))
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
    let welcome = Label::new(move || match app.roots.with(Vec::is_empty) {
        true => "Open a folder to begin.",
        false => "Choose a file on the left.",
    })
    .style(move |s| {
        s.size_full()
            .items_center()
            .justify_center()
            .with_theme(|s, t| s.color(quiet(t)))
            .apply_if(app.active.get().is_some(), |s| s.hide())
    });
    Stack::new().children((files, welcome)).style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0))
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
        let button =
            |label: &'static str| Button::new().children(label).style(|s| s.padding_vert(2.0).flex_shrink(0.0));
        let reload = button("Reload").on_click(move |_| {
            reloaded.reload();
            reloaded.focus();
        });
        Stack::horizontal()
            .children(Label::new(message).style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).text_wrap()))
            .children(is_changed.then_some(reload).into_iter().collect::<Vec<_>>())
            .children(button("Save a Copy…").on_click(move |_| app.save_copy(&copied)))
            .style(|s| bar_style(s).border_left(4.0).with_theme(|s, t| s.border_left_color(t.warning())))
    };
    let shown = move || app.active_file().and_then(|file| file.trouble.get().map(|trouble| (file, trouble)));
    Stack::new()
        .children(move || shown().map(bar).into_iter().collect::<Vec<_>>())
        .style(|s| s.width_full().flex_shrink(0.0))
}

fn bar_style(s: floem::style::Style) -> floem::style::Style {
    s.width_full()
        .gap(8.0)
        .padding_vert(5.0)
        .padding_horiz(12.0)
        .items_center()
        .with_theme(|s, t| s.background(t.bg_overlay()))
}

fn notice_bar(app: App) -> impl IntoView {
    let dismiss = Button::new()
        .children("×")
        .accessible_label("Dismiss")
        .on_click(move |_| {
            app.notice.set(None);
            app.return_keyboard();
        })
        .style(|s| s.padding_vert(1.0).padding_horiz(7.0).flex_shrink(0.0));
    let message = Label::new(move || app.notice.get().unwrap_or_default())
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).text_wrap());
    Stack::horizontal()
        .children((message, dismiss))
        .style(move |s| bar_style(s).flex_shrink(0.0).apply_if(app.notice.with(Option::is_none), |s| s.hide()))
}

/// Save, discard or cancel. Nothing behind it can be used meanwhile.
fn question(app: App) -> impl IntoView {
    let ask = move |Question { closing, files }: Question| {
        let names: Vec<_> = files.iter().map(|file| disk::shown(&file.path)).collect();
        let what = match (closing, &files[..]) {
            (_, [file]) => format!("Save the changes to {}?", disk::name(&file.path)),
            (_, files) => format!("Save the changes to {} files?", files.len()),
        };
        let button = |label: &'static str| Button::new().children(label).style(|s| s.padding_horiz(14.0));
        let save = button("Save")
            .on_click(move |_| app.save_and_close())
            .style(|s| s.with_theme(|s, t| s.border_color(t.primary())));
        let first = save.view_id();
        Timer::next_frame(move || first.request_focus());
        let panel = Stack::vertical()
            .children((
                Label::new(what).style(|s| s.font_size(16.0).font_bold()),
                Label::new(names.join("\n")).style(|s| s.text_wrap().with_theme(|s, t| s.color(quiet(t)))),
                Stack::horizontal()
                    .children((
                        save,
                        button("Discard").on_click(move |_| app.discard_and_close()),
                        button("Cancel").on_click(move |_| app.cancel_closing()),
                    ))
                    .style(|s| s.gap(8.0).justify_end()),
            ))
            .accessible_role(Role::Dialog)
            .style(|s| s.theme_overlay().width(460.0).gap(14.0).padding(18.0));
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
