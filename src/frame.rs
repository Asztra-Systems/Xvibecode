//! What is around the panes: the title bar, the edges, the status line and the
//! menus. The system draws none of it, but still moves and sizes the window.

use std::cell::Cell;
use std::rc::Rc;

use base64::prelude::{BASE64_STANDARD, Engine};
use floem::ViewId;
use floem::accesskit::Role;
use floem::event::EventPropagation;
use floem::kurbo::{Point, Size};
use floem::prelude::*;
use floem::style::FocusScope;
use floem::views::{DragResizeWindowArea, DragWindowArea};
use floem::window::ResizeDirection;

use crate::app::{App, Tab};
use crate::theme::{self, ACCENTS, Accent, icon, icon_button, icons, quiet_button, row_button, semibold, shortened};
use crate::{diff, disk, source};

pub fn title_bar(app: App) -> impl IntoView {
    let is_dark = move || app.theme.get() == floem::window::Theme::Dark;
    let sidebar = move || if app.sidebar.get() { "Hide the folders (Ctrl+B)" } else { "Show the folders (Ctrl+B)" };
    let sidebar = icon_button(app, || icons::SIDEBAR, sidebar, move || app.toggle_sidebar());
    let bottom = move || match app.layout.with(|layout| (layout.has_bottom(), layout.shows_bottom())) {
        (false, _) => "New terminal (Ctrl+J)",
        (true, true) => "Hide the bottom (Ctrl+J)",
        (true, false) => "Show the bottom (Ctrl+J)",
    };
    let bottom = icon_button(app, || icons::PANEL, bottom, move || app.toggle_bottom());
    let controls = Stack::horizontal();
    let id = controls.view_id();
    // Below the title bar, and not further right than these.
    let accents = move || app.open_menu(Menu::accents(app, Point::new(id.visual_rect().x1, theme::TITLE_BAR)));
    let accent = move || app.accent.get();
    let controls = controls
        .children((
            Stack::horizontal()
                .children((sidebar, bottom))
                .style(move |s| s.gap(4.0).apply_if(!app.has_roots(), |s| s.hide())),
            quiet_button(app, theme::swatch(app, accent), move || format!("Accent: {}", accent().name), accents),
            icon_button(
                app,
                move || if is_dark() { icons::SUN } else { icons::MOON },
                move || if is_dark() { "Switch to light" } else { "Switch to dark" },
                move || app.switch_theme(),
            ),
        ))
        .style(|s| s.gap(4.0).margin_right(8.0).flex_shrink(0.0));
    let is_large = app.maximized;
    let captions = Stack::horizontal()
        .children((
            caption(app, || icons::MINIMIZE, || "Minimize", |window| window.set_minimized(true)),
            caption(
                app,
                move || if is_large.get() { icons::RESTORE } else { icons::MAXIMIZE },
                move || if is_large.get() { "Restore" } else { "Maximize" },
                |window| window.toggle_maximized(),
            ),
            caption(app, || icons::CLOSE, || CLOSE, |window| window.request_close()),
        ))
        .style(|s| s.height_full().flex_shrink(0.0));
    let mark = Svg::new(move || mark(app.colors().window)).style(|s| s.size(23.0, 21.0));
    let mark = DragWindowArea::new()
        .children(mark)
        .style(|s| s.height_full().flex_shrink(0.0).items_center().padding_left(15.0).padding_right(5.0));
    // Empty, so that a press on a control never starts to move the window.
    let handle = DragWindowArea::new().style(|s| s.height_full().flex_grow(1.0).flex_basis(0.0).min_width(24.0));
    Stack::horizontal()
        .children((mark, workspace(app), handle, controls, captions))
        .style(|s| s.width_full().height(theme::TITLE_BAR).flex_shrink(0.0).items_center())
}

/// The mark of the application, as it was drawn. It is much smaller here than its
/// picture, and one pass would leave out some of that: these are four, each a quarter
/// of a pixel to a side, that count the same in the end. The ground is part of it, as
/// what is half transparent would come out too dark otherwise.
fn mark(ground: Color) -> String {
    let picture = BASE64_STANDARD.encode(include_bytes!("../assets/brand/xvibecode-64.png"));
    let ground = ground.to_rgba8();
    let ground = format!("rgb({},{},{})", ground.r, ground.g, ground.b);
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 23 21">
        <defs><g id="mark">
            <rect x="-1" y="-1" width="25" height="23" fill="{ground}"/>
            <image width="23" height="21" href="data:image/png;base64,{picture}"/>
        </g></defs>
        <use href="#mark" x="-.25" y="-.25"/>
        <use href="#mark" x=".25" y="-.25" opacity="0.5"/>
        <use href="#mark" x="-.25" y=".25" opacity="0.33333"/>
        <use href="#mark" x=".25" y=".25" opacity="0.25"/>
        </svg>"##
    )
}

const CLOSE: &str = "Close";

/// One of the three buttons every window has. As usual the Tab key skips them.
fn caption(
    app: App,
    svg: impl Fn() -> &'static str + 'static,
    name: impl Fn() -> &'static str + Copy + 'static,
    action: impl Fn(Window) + 'static,
) -> impl IntoView {
    let hovered = RwSignal::new(false);
    let is_red = move || hovered.get() && name() == CLOSE;
    Stack::new()
        .children(icon(app, svg, 15.0, move |c| if is_red() { Color::WHITE } else { c.muted }))
        .on_event_stop(listener::Click, move |_, _| action(Window::current()))
        .on_event_cont(listener::PointerEnter, move |_, _| hovered.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| hovered.set(false))
        .accessible_role(Role::Button)
        .semantics(move |node| node.set_label(name()))
        .style(move |s| {
            let c = app.colors();
            let s = s.width(46.0).height_full().items_center().justify_center();
            s.hover(|s| s.background(if is_red() { c.close } else { c.hover }))
        })
}

/// The folders in the window, with a menu to go to one or to add another.
fn workspace(app: App) -> impl IntoView {
    let name = move || {
        app.roots.with(|roots| match &roots[..] {
            [] => "Xvibecode".into(),
            [root] => disk::name(&root.path),
            [first, others @ ..] => format!("{} + {} more", disk::name(&first.path), others.len()),
        })
    };
    let paths =
        move || app.roots.with(|roots| roots.iter().map(|root| disk::shown(&root.path)).collect::<Vec<_>>().join("\n"));
    let choose = Button::new().children((
        icon(app, || icons::FOLDER_OPEN, 15.0, |c| c.muted),
        Label::new(name).style(|s| s.apply(semibold()).apply(shortened())),
        icon(app, || icons::DOWN, 13.0, |c| c.subtle),
    ));
    let id = choose.view_id();
    let choose = choose
        .on_click(move |_| {
            let below = id.visual_rect();
            app.open_menu(folders_menu(app, Point::new(below.x0, below.y1 + 4.0)));
        })
        .accessible_label("Folders in this window")
        .style(move |s| {
            let c = app.colors();
            s.height(30.0)
                .min_width(0.0)
                .gap(7.0)
                .padding_horiz(8.0)
                .items_center()
                .border_radius(7.0)
                .hover(|s| s.background(c.hover))
                .apply(theme::focus_ring(c))
        });
    let choose =
        theme::tip(app, choose, paths).style(move |s| s.min_width(0.0).apply_if(!app.has_roots(), |s| s.hide()));
    let title = Label::new("Xvibecode")
        .style(move |s| s.apply(semibold()).margin_left(8.0).apply_if(app.has_roots(), |s| s.hide()));
    Stack::horizontal().children((choose, title)).style(|s| s.min_width(0.0).items_center())
}

fn folders_menu(app: App, at: Point) -> Menu {
    let roots = app.roots.get_untracked();
    let hints = disk::hints(&roots.iter().map(|root| root.path.clone()).collect::<Vec<_>>());
    let menu = roots.into_iter().zip(hints).fold(Menu::new(at), |menu, (root, hint)| {
        menu.item(disk::name(&root.path), hint, move || app.go_to_root(root.path.clone()))
    });
    menu.rule().item("Add Folder…", "", move || app.choose_folder())
}

/// The system leaves the sizing of a window without its frame to the window.
pub fn edges(app: App) -> Vec<DragResizeWindowArea> {
    use ResizeDirection::*;
    let edge = |direction: ResizeDirection| {
        let (north, south) =
            (matches!(direction, North | NorthWest | NorthEast), matches!(direction, South | SouthWest | SouthEast));
        let (west, east) =
            (matches!(direction, West | NorthWest | SouthWest), matches!(direction, East | NorthEast | SouthEast));
        let is_corner = (north || south) && (west || east);
        let thick = if is_corner { 8.0 } else { 4.0 };
        DragResizeWindowArea::new(direction).style(move |s| {
            // An edge reaches from side to side, unless it is held to one.
            s.absolute()
                .apply_if(!south, |s| s.inset_top(0.0))
                .apply_if(!north, |s| s.inset_bottom(0.0))
                .apply_if(!east, |s| s.inset_left(0.0))
                .apply_if(!west, |s| s.inset_right(0.0))
                .apply_if(north || south, |s| s.height(thick))
                .apply_if(west || east, |s| s.width(thick))
                .apply_if(app.maximized.get(), |s| s.hide())
        })
    };
    // The later ones are in front, so the corners come last.
    [North, South, West, East, NorthWest, NorthEast, SouthWest, SouthEast].map(edge).into()
}

/// How the file in use is doing, and how it is written to disk. Of a terminal it says
/// where it was started.
pub fn status(app: App) -> impl IntoView {
    let state = move || match app.current_tab() {
        None => String::new(),
        Some(Tab::Terminal(terminal)) => disk::shown(&terminal.folder.get()),
        Some(Tab::File(file)) if file.trouble.with(Option::is_some) => "Not saved".into(),
        Some(Tab::File(file)) if file.unsaved.get() => "Unsaved".into(),
        Some(Tab::File(_)) => "Saved".into(),
        Some(Tab::Diff(diff)) => diff::path(&diff),
    };
    let format = move || app.current_tab().and_then(Tab::file).map(|file| file.format()).unwrap_or_default();
    Stack::horizontal()
        .children((
            Label::new(state).style(move |s| s.apply(shortened()).color(app.colors().subtle)),
            Empty::new().style(|s| s.flex_grow(1.0)),
            source::status(app),
            Label::new(format),
            Label::new(concat!("Xvibecode ", env!("CARGO_PKG_VERSION"))),
        ))
        .style(move |s| {
            s.width_full()
                .height(theme::FOOTER)
                .flex_shrink(0.0)
                .gap(12.0)
                .padding_horiz(14.0)
                .items_center()
                .font_size(12.0)
                .color(app.colors().muted)
        })
}

#[derive(Clone)]
enum Line {
    Item { label: String, note: String, accent: Option<&'static Accent>, action: Rc<dyn Fn()> },
    Rule,
}

/// Things to choose from, in front of everything else.
#[derive(Clone)]
pub struct Menu {
    pub at: Point,
    width: f64,
    lines: Vec<Line>,
}

impl Menu {
    const ROW: f64 = 28.0;
    const RULE: f64 = 11.0;
    const PADDING: f64 = 5.0;

    pub fn new(at: Point) -> Self {
        Self { at, width: 248.0, lines: Vec::new() }
    }

    pub fn wide(self, width: f64) -> Self {
        Self { width, ..self }
    }

    /// The accents to choose from, with their colors. `at` is the right corner.
    fn accents(app: App, at: Point) -> Self {
        let width = 172.0;
        let line = |accent: &'static Accent| Line::Item {
            label: accent.name.into(),
            note: String::new(),
            accent: Some(accent),
            action: Rc::new(move || app.choose_accent(accent)),
        };
        Self { at: Point::new(at.x - width, at.y), width, lines: ACCENTS.iter().map(line).collect() }
    }

    pub fn item(mut self, label: impl Into<String>, note: impl Into<String>, action: impl Fn() + 'static) -> Self {
        let (label, note) = (label.into(), note.into());
        self.lines.push(Line::Item { label, note, accent: None, action: Rc::new(action) });
        self
    }

    /// Between two items, so not where there is none before it.
    pub fn rule(mut self) -> Self {
        if matches!(self.lines.last(), Some(Line::Item { .. })) {
            self.lines.push(Line::Rule);
        }
        self
    }

    #[cfg(test)]
    pub fn labels(&self) -> Vec<String> {
        let label = |line: &Line| if let Line::Item { label, .. } = line { Some(label.clone()) } else { None };
        self.lines.iter().filter_map(label).collect()
    }

    /// Where it is all in view.
    fn place(&self, window: Size) -> Point {
        let height = |line: &Line| if matches!(line, Line::Rule) { Self::RULE } else { Self::ROW };
        let height = self.lines.iter().map(height).sum::<f64>() + 2.0 * Self::PADDING;
        let fit = |at: f64, size: f64, room: f64| at.min(room - size - theme::GAP).max(theme::GAP);
        Point::new(fit(self.at.x, self.width, window.width), fit(self.at.y, height, window.height))
    }
}

pub fn menu(app: App) -> impl IntoView {
    Stack::new()
        .children(move || app.menu.get().map(|menu| menu_panel(app, menu)).into_iter().collect::<Vec<_>>())
        .on_event_stop(listener::PointerDown, move |_, _| app.close_menu())
        .style(move |s| s.absolute().inset(0.0).z_index(5).apply_if(app.menu.with(Option::is_none), |s| s.hide()))
}

fn menu_panel(app: App, menu: Menu) -> impl IntoView {
    let at = menu.place(app.window_size());
    let (mut views, mut rows) = (Vec::new(), Vec::<ViewId>::new());
    let current = Rc::new(Cell::new(0));
    // The keyboard starts at the first one, or at the accent there is now.
    let mut start = 0;
    for line in menu.lines {
        let Line::Item { label, note, accent, action } = line else {
            let rule = Empty::new().style(move |s| {
                s.width_full().height(1.0).margin_vert((Menu::RULE - 1.0) / 2.0).background(app.colors().border)
            });
            views.push(rule.into_any());
            continue;
        };
        let (index, focused) = (rows.len(), current.clone());
        let choose = move || {
            app.close_menu();
            action();
        };
        let is_chosen = accent.is_some_and(|accent| std::ptr::eq(accent, app.accent.get_untracked()));
        if is_chosen {
            start = index;
        }
        // Only where it is shown. A view that never gets into the window is never freed.
        let check = is_chosen
            .then(|| icon(app, || icons::CHECK, 14.0, |c| c.accent_text).style(|s| s.margin_left(floem::unit::Auto)));
        let row = row_button(app, Menu::ROW, choose)
            .children(accent.map(|accent| theme::swatch(app, move || accent)).into_iter().collect::<Vec<_>>())
            .children((
                Label::new(label).style(|s| s.apply(shortened())),
                // This gives way first.
                Label::new(note)
                    .style(move |s| s.apply(shortened()).flex_shrink(50.0).font_size(12.0).color(app.colors().subtle)),
            ))
            .children(check.into_iter().collect::<Vec<_>>())
            .semantics(move |node| {
                if accent.is_some() {
                    node.set_role(Role::MenuItemRadio);
                    node.set_toggled(is_chosen.into());
                }
            })
            .on_event_cont(listener::FocusGained, move |_, _| focused.set(index))
            .style(move |s| s.font_size(12.5).focus(|s| s.background(app.colors().selected)));
        rows.push(row.view_id());
        views.push(row.into_any());
    }
    let start = rows[start];
    Timer::next_frame(move || start.request_focus());
    let key = move |pressed: &KeyboardEvent| {
        let to = match pressed.key {
            Key::Named(NamedKey::Escape) => {
                app.close_menu();
                return EventPropagation::Stop;
            }
            Key::Named(NamedKey::ArrowDown) => current.get() + 1,
            Key::Named(NamedKey::ArrowUp) => current.get() + rows.len() - 1,
            _ => return EventPropagation::Continue,
        };
        rows[to % rows.len()].request_focus();
        EventPropagation::Stop
    };
    Stack::vertical()
        .children(views)
        .on_event(listener::KeyDown, move |_, pressed| key(&pressed.event))
        .on_event_stop(listener::PointerDown, |_, _| ())
        .accessible_role(Role::Menu)
        .style(move |s| {
            s.apply(theme::raised(app.colors()))
                .absolute()
                .inset_left(at.x)
                .inset_top(at.y)
                .width(menu.width)
                .padding(Menu::PADDING)
                .focus_scope(FocusScope::new().contain(true))
        })
}
