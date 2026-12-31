//! Search in all the open folders. It takes the place of the tree for as long as it is open.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use floem::ViewId;
use floem::accesskit::Role;
use floem::event::{Event, EventCallbackConfig, EventPropagation, Phases, RouteKind};
use floem::prelude::*;
use floem::text::{Attrs, AttrsList, FamilyOwned, FontWeight};
use xvc_core::Rows;

use crate::app::{App, Id, Place};
use crate::disk;
use crate::explorer::ROW;
use crate::theme::{self, icon_button, icons, semibold, shortened};
use crate::walk::{End, Found, Line, MOST_LINES, Walk, inside};

/// So long nothing more was typed before a search begins.
const PAUSE: Duration = Duration::from_millis(150);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Row {
    Root(Id, String),
    File { root: Id, path: Rc<Path>, count: usize },
    Line { root: Id, path: Rc<Path>, line: Rc<Line> },
}

/// A file and its lines.
type Matches = (Id, Rc<Path>, Vec<Rc<Line>>);

#[derive(Clone, Copy)]
pub struct Search {
    pub is_open: RwSignal<bool>,
    query: RwSignal<String>,
    walk: RwSignal<Option<Rc<Walk>>>,
    /// The roots it goes through, and the files with matches, in their order.
    roots: RwSignal<Vec<(Id, PathBuf)>>,
    found: RwSignal<Vec<Matches>>,
    /// Those are still from the search before.
    is_old: RwSignal<bool>,
    /// Nothing while it still goes on.
    end: RwSignal<Option<End>>,
    /// Counts what was asked for. A pause only ends in a search if nothing came after it.
    turn: RwSignal<u64>,
    rows: RwSignal<Rc<Vec<Row>>>,
    chosen: RwSignal<Option<Row>>,
    input: RwSignal<Option<ViewId>>,
    /// Who had the keyboard before.
    before: RwSignal<Option<ViewId>>,
}

impl Search {
    pub fn new() -> Self {
        Self {
            is_open: RwSignal::new(false),
            query: RwSignal::new(String::new()),
            walk: RwSignal::new(None),
            roots: RwSignal::new(Vec::new()),
            found: RwSignal::new(Vec::new()),
            is_old: RwSignal::new(false),
            end: RwSignal::new(None),
            turn: RwSignal::new(0),
            rows: RwSignal::new(Rc::default()),
            chosen: RwSignal::new(None),
            input: RwSignal::new(None),
            before: RwSignal::new(None),
        }
    }

    /// Open it, or go back to it, with what is selected if that is part of a line.
    pub fn open(self, app: App) {
        if !app.has_roots() {
            return;
        }
        app.source.close(app);
        app.sidebar.set(true);
        let keyboard = app.keyboard.get_untracked().filter(|view| Some(*view) != self.input.get_untracked());
        self.before.set(keyboard.or(self.before.get_untracked()));
        if let Some(selected) = app.active_file_untracked().and_then(|file| file.selected_words())
            && self.query.with_untracked(|query| *query != selected)
        {
            self.query.set(selected);
        }
        if !self.is_open.get_untracked() {
            self.is_open.set(true);
            self.begin(app);
        }
        let input = self.input;
        let has_keyboard = |input: &ViewId| app.keyboard.get_untracked() == Some(*input) && input.is_valid();
        if let Some(input) = input.get_untracked().filter(has_keyboard) {
            return select_all(input);
        }
        Timer::next_frame(move || {
            if let Some(input) = input.get_untracked().filter(ViewId::is_valid) {
                input.request_focus();
            }
        });
    }

    /// Back to the tree. Nothing goes on, and only the words are kept.
    pub fn close(self, app: App) {
        if !self.is_open.get_untracked() {
            return;
        }
        self.is_open.set(false);
        self.stop();
        self.clear(app);
        if let Some(before) = self.before.get_untracked() {
            app.keyboard.set(Some(before));
        }
        self.before.set(None);
        app.return_keyboard();
    }

    fn stop(self) {
        self.turn.update(|turn| *turn += 1);
        if let Some(walk) = self.walk.get_untracked() {
            walk.end();
        }
        self.walk.set(None);
        self.end.set(None);
    }

    /// The words are different ones, or the folders. What was going on ends at once.
    fn ask(self, app: App) {
        self.stop();
        if self.query.with_untracked(String::is_empty) {
            return self.clear(app);
        }
        self.is_old.set(true);
        let turn = self.turn.get_untracked();
        Timer::after(PAUSE, move || {
            if self.turn.try_get_untracked() == Some(turn) {
                self.begin(app);
            }
        });
    }

    fn begin(self, app: App) {
        self.stop();
        let query = self.query.get_untracked();
        if query.is_empty() {
            return self.clear(app);
        }
        let roots =
            app.roots.with_untracked(|roots| roots.iter().map(|root| (root.id, root.path.clone())).collect::<Vec<_>>());
        let paths = roots.iter().map(|(_, path)| path.clone()).collect();
        self.roots.set(roots);
        self.is_old.set(true);
        // What is only in an editor yet is looked through as well, and not what is on disk.
        let edited = app.open_files().into_iter().filter(|file| file.unsaved.get_untracked());
        let edited = edited.map(|file| (file.path.get_untracked(), file.text())).collect();
        let take = move |found: Vec<Found>| {
            if !found.is_empty() {
                self.add(app, found);
            }
        };
        let end = move |end| {
            if self.is_old.get_untracked() {
                self.clear(app);
            }
            self.end.set(Some(end));
        };
        self.walk.set(Some(Rc::new(Walk::lines(app.scope, paths, query, edited, take, end))));
    }

    fn add(self, app: App, new: Vec<Found>) {
        let roots = self.roots.get_untracked();
        let order = |root: Id| roots.iter().position(|(id, _)| *id == root);
        let is_old = self.is_old.get_untracked();
        self.found.update(|all| {
            if is_old {
                all.clear();
            }
            for Found { root, path, lines } in new {
                let at = all.partition_point(|(other, before, _)| (order(*other), &**before) < (Some(root), &*path));
                all.insert(at, (roots[root].0, path.into(), lines.into_iter().map(Rc::new).collect()));
            }
        });
        self.show(app);
    }

    fn clear(self, app: App) {
        self.found.set(Vec::new());
        self.show(app);
    }

    fn show(self, app: App) {
        let mut rows = Vec::new();
        self.found.with_untracked(|found| {
            for (root, path, lines) in found {
                if !matches!(rows.last(), Some(Row::Line { root: last, .. }) if last == root) {
                    rows.push(Row::Root(*root, app.root(*root).map(|root| app.root_name(&root)).unwrap_or_default()));
                }
                rows.push(Row::File { root: *root, path: path.clone(), count: lines.len() });
                rows.extend(lines.iter().map(|line| Row::Line { root: *root, path: path.clone(), line: line.clone() }));
            }
        });
        self.is_old.set(false);
        if self.chosen.with_untracked(|chosen| chosen.as_ref().is_some_and(|chosen| !rows.contains(chosen))) {
            self.chosen.set(None);
        }
        self.rows.set(Rc::new(rows));
    }

    /// Go to another line. The names of files are passed over.
    fn step(self, by: isize) {
        let rows = self.rows.get_untracked();
        let lines: Vec<_> = rows.iter().filter(|row| matches!(row, Row::Line { .. })).collect();
        if lines.is_empty() {
            return;
        }
        let at = self.chosen.with_untracked(|chosen| lines.iter().position(|row| Some(*row) == chosen.as_ref()));
        let last = lines.len() as isize - 1;
        let to = match at {
            Some(at) if by.abs() == 1 => (at as isize + by).rem_euclid(last + 1),
            Some(at) => (at as isize + by).clamp(0, last),
            None if by > 0 => 0,
            None => last,
        };
        self.chosen.set(Some(lines[to as usize].clone()));
    }

    /// Open the file of the chosen line, or of the first one there is.
    fn go(self, app: App) {
        if self.chosen.with_untracked(Option::is_none) {
            self.step(1);
        }
        let Some(Row::Line { root, path, line }) = self.chosen.get_untracked() else { return };
        if let Some(root) = app.root(root) {
            let place = Place { line: line.number, start: line.start, wanted: self.query.get_untracked() };
            app.open_file_at(&root, root.path.join(path), place);
        }
    }

    fn status(self) -> (String, bool) {
        let (files, lines) =
            self.found.with(|found| (found.len(), found.iter().map(|(_, _, lines)| lines.len()).sum::<usize>()));
        if self.query.with(String::is_empty) {
            return (String::new(), false);
        }
        let of = |count: usize, one: &str, more: &str| format!("{count} {}", if count == 1 { one } else { more });
        let found = format!("{} in {}", of(lines, "line", "lines"), of(files, "file", "files"));
        match self.end.get() {
            None if self.is_old.get() || lines == 0 => ("Searching".into(), false),
            None => (format!("Searching, {} so far", of(lines, "line", "lines")), false),
            Some(End { is_cut: true, .. }) => {
                (format!("Only the first {MOST_LINES} lines are shown. There are more."), true)
            }
            Some(End { skipped, .. }) if skipped > 0 => (
                format!("{found}. {} left out: too large or not readable.", of(skipped, "item was", "items were")),
                true,
            ),
            Some(_) if lines == 0 => ("Nothing found".into(), false),
            Some(_) => (found, false),
        }
    }

    #[cfg(test)]
    pub fn shown(self) -> Vec<String> {
        let row = |row: &Row| match row {
            Row::Root(_, name) => name.clone(),
            Row::File { path, .. } => format!("  {}", path.display()),
            Row::Line { line, .. } => format!("    {}: {}", line.number, line.text),
        };
        self.rows.with_untracked(|rows| rows.iter().map(row).collect())
    }

    #[cfg(test)]
    pub fn says(self) -> String {
        self.status().0
    }
}

pub fn view(app: App) -> impl IntoView {
    let search = app.search;
    // Other folders are open, or none.
    Effect::new(move |before: Option<Vec<Id>>| {
        let now: Vec<_> = app.roots.with(|roots| roots.iter().map(|root| root.id).collect());
        if before.is_some_and(|before| before != now) && search.is_open.get_untracked() {
            if now.is_empty() { search.close(app) } else { search.ask(app) }
        }
        now
    });
    Stack::new()
        .children(move || search.is_open.get().then(|| panel(app)).into_iter().collect::<Vec<_>>())
        .style(move |s| s.size_full().min_width(0.0).apply_if(!search.is_open.get(), |s| s.hide()))
}

/// Select what is in an input, so that typing replaces it.
fn select_all(input: ViewId) {
    let press = |key: NamedKey, modifiers: Modifiers| {
        let event = KeyboardEvent { key: Key::Named(key), modifiers, ..KeyboardEvent::default() };
        let target = RouteKind::Directed { target: input.element_id(), phases: Phases::TARGET };
        input.route_event(Event::Key(event.into()), target);
    };
    press(NamedKey::End, Modifiers::empty());
    press(NamedKey::Home, Modifiers::SHIFT);
}

fn panel(app: App) -> impl IntoView {
    let search = app.search;
    let input = TextInput::new_rw(search.query).placeholder("Search in all folders");
    let view = input.view_id();
    search.input.set(Some(view));
    Effect::new(move |before: Option<String>| {
        let now = search.query.get();
        if before.is_some_and(|before| before != now) {
            search.ask(app);
        }
        now
    });
    // What is there already is replaced by typing.
    let is_new = Rc::new(Cell::new(true));
    let pressed_here = is_new.clone();
    let input = input
        .on_event_cont(listener::PointerDown, move |_, _| pressed_here.set(false))
        .on_event_cont(listener::FocusGained, move |_, _| {
            app.keyboard.set(Some(view));
            if is_new.replace(true) {
                select_all(view);
            }
        })
        .on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, pressed| {
                match pressed.event.key {
                    Key::Named(NamedKey::Enter) => search.go(app),
                    Key::Named(NamedKey::Escape) => search.close(app),
                    Key::Named(NamedKey::ArrowDown) => search.step(1),
                    Key::Named(NamedKey::ArrowUp) => search.step(-1),
                    Key::Named(NamedKey::PageDown) => search.step(15),
                    Key::Named(NamedKey::PageUp) => search.step(-15),
                    _ => return EventPropagation::Continue,
                }
                EventPropagation::Stop
            },
        )
        .accessible_label("Search in all folders")
        .style(move |s| s.apply(theme::input(app.colors())).flex_grow(1.0).flex_basis(0.0).min_width(40.0));
    let header = Stack::horizontal()
        .children((input, icon_button(app, || icons::CLOSE, || "Back to the folders (Esc)", move || search.close(app))))
        .style(|s| {
            s.width_full()
                .height(theme::STRIP)
                .flex_shrink(0.0)
                .gap(4.0)
                .items_center()
                .padding_left(10.0)
                .padding_right(6.0)
        });
    let status = Label::new(move || search.status().0).style(move |s| {
        let (text, is_partial) = search.status();
        let c = app.colors();
        s.apply(theme::wrapped())
            .width_full()
            .flex_shrink(0.0)
            .padding_horiz(16.0)
            .padding_bottom(6.0)
            .font_size(12.0)
            .color(if is_partial { c.warning } else { c.subtle })
            .apply_if(text.is_empty(), |s| s.hide())
    });
    let list = VirtualStack::with_view(move || Rows(search.rows.get()), move |row| row_view(app, row))
        .item_size_fixed(|| ROW)
        .scroll_to_item(move || {
            let chosen = search.chosen.get()?;
            search.rows.with_untracked(|rows| rows.iter().position(|row| *row == chosen))
        })
        .style(|s| s.width_full().min_width(0.0));
    let list = Scroll::new(list)
        .accessible_role(Role::List)
        .accessible_label("Found lines")
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).padding_horiz(6.0));
    Stack::vertical().children((header, status, list)).style(|s| s.size_full().min_width(0.0))
}

fn row_view(app: App, row: Row) -> impl IntoView {
    let search = app.search;
    let quiet = move |s: floem::style::Style| s.apply(shortened()).font_size(12.0).color(app.colors().subtle);
    let (parts, indent): (Vec<Box<dyn View>>, f64) = match &row {
        Row::Root(_, name) => {
            let sign = theme::icon(app, || icons::FOLDER, 16.0, |c| c.muted);
            let name = Label::new(name.clone()).style(|s| s.apply(shortened()).apply(semibold()));
            (vec![sign.into_any(), name.into_any()], 8.0)
        }
        Row::File { path, count, .. } => {
            let (name, folder, count) = (disk::name(path), inside(path), count.to_string());
            let of_file = name.clone();
            let parts = vec![
                theme::file_icon(app, move || of_file.clone()).into_any(),
                Label::new(name).style(|s| s.apply(shortened()).flex_shrink(0.3)).into_any(),
                Label::new(folder).style(move |s| quiet(s).flex_grow(1.0).flex_basis(0.0)).into_any(),
                Label::new(count).style(move |s| quiet(s).flex_shrink(0.0)).into_any(),
            ];
            (parts, 14.0)
        }
        Row::Line { line, .. } => {
            let number = Label::new(line.number.to_string());
            let number = number.style(move |s| quiet(s).flex_shrink(0.0).min_width(26.0));
            (vec![number.into_any(), marked(app, line).into_any()], 20.0)
        }
    };
    let (own, chosen) = (row.clone(), row.clone());
    let is_chosen = Memo::new(move |_| search.chosen.with(|chosen| chosen.as_ref() == Some(&own)));
    let (is_line, tip) = match &row {
        Row::Line { line, .. } => (true, line.text.clone()),
        Row::File { path, .. } => (false, path.display().to_string()),
        Row::Root(_, name) => (false, name.clone()),
    };
    let said = tip.clone();
    let line = Stack::horizontal()
        .children(parts)
        .on_event_cont(listener::Click, move |_, _| {
            if is_line {
                search.chosen.set(Some(chosen.clone()));
                search.go(app);
            }
        })
        .accessible_role(Role::ListItem)
        .semantics(move |node| {
            node.set_label(said.clone());
            node.set_selected(is_chosen.get());
        })
        .style(move |s| {
            let c = app.colors();
            s.width_full()
                .height(ROW)
                .padding_left(indent)
                .padding_right(8.0)
                .gap(6.0)
                .items_center()
                .border_radius(7.0)
                .apply_if(is_line, |s| s.hover(|s| s.background(c.hover)))
                .apply_if(is_chosen.get(), |s| s.background(c.selected).hover(|s| s.background(c.selected)))
        });
    theme::tip(line, move || tip.clone()).style(|s| s.width_full())
}

/// A line with its matches marked. What does not fit is cut off at its end.
fn marked(app: App, line: &Rc<Line>) -> impl IntoView {
    let (line, family) = (line.clone(), FamilyOwned::parse_list(theme::INTERFACE).collect::<Vec<_>>());
    let text = RichText::new(move || {
        let c = app.colors();
        let plain = || Attrs::new().font_size(12.5).family(&family);
        let mut attrs = AttrsList::new(plain().color(c.muted));
        for mark in &line.marks {
            attrs.add_span(mark.clone(), plain().color(c.accent_text).weight(FontWeight::BOLD));
        }
        (line.text.clone(), attrs)
    });
    Clip::new().children(text.style(|s| s.flex_shrink(0.0))).style(|s| s.min_width(0.0).flex_grow(1.0).flex_basis(0.0))
}
