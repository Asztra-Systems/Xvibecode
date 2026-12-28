//! The folders in the window as one tree.
//!
//! A folder is read when it is opened, away from the UI thread, and never what
//! is below it. Only the rows in view have views.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use floem::ViewId;
use floem::accesskit::Role;
use floem::event::EventPropagation;
use floem::kurbo::Point;
use floem::prelude::*;
use floem::ui_events::pointer::PointerButton;

use crate::app::{App, Closing, Id, Root, background};
use crate::disk::{self, Entry, Kind};
use crate::frame::Menu;
use crate::theme::{self, Weight, button, icon, icon_button, icons, semibold, shortened};

const ROW: f64 = 28.0;
/// How far a row starts to the right of the one it is in.
const INDENT: f64 = 14.0;
/// An arrow, and the space after it.
const ARROW: f64 = 18.0;
/// How many rows Page Up and Page Down go.
const PAGE: usize = 15;

enum Listing {
    Reading,
    Read(Vec<Rc<Entry>>),
    Failed(String),
}

struct Folder {
    listing: Listing,
    /// The last time it was asked for. An answer to an earlier one is dropped.
    turn: u64,
}

#[derive(Clone, Copy)]
pub struct Tree {
    /// The folders that are open. One that is closed is forgotten, with all
    /// that is open below it.
    open: RwSignal<HashMap<PathBuf, Folder>>,
    pub selected: RwSignal<Option<PathBuf>>,
    turn: RwSignal<u64>,
    pub view: RwSignal<Option<ViewId>>,
    has_keyboard: RwSignal<bool>,
}

impl Tree {
    pub fn new() -> Self {
        Self {
            open: RwSignal::new(HashMap::new()),
            selected: RwSignal::new(None),
            turn: RwSignal::new(0),
            view: RwSignal::new(None),
            has_keyboard: RwSignal::new(false),
        }
    }

    /// Read these folders of `root` and show them as open.
    pub fn read(self, root: &Root, folders: Vec<PathBuf>) {
        self.turn.update(|turn| *turn += 1);
        let turn = self.turn.get_untracked();
        self.open.update(|open| {
            for path in &folders {
                open.entry(path.clone()).or_insert(Folder { listing: Listing::Reading, turn }).turn = turn;
            }
        });
        let list = |path: PathBuf| (disk::list(&path), path);
        background(
            root.scope,
            move || folders.into_iter().map(list).collect::<Vec<_>>(),
            move |read| {
                self.open.update(|open| {
                    for (listing, path) in read {
                        let Some(folder) = open.get_mut(&path).filter(|folder| folder.turn == turn) else { continue };
                        folder.listing = match listing {
                            Ok(entries) => Listing::Read(entries.into_iter().map(Rc::new).collect()),
                            Err(problem) => Listing::Failed(problem),
                        };
                    }
                });
            },
        );
    }

    pub fn refresh(self, root: &Root) {
        let is_inside = |path: &&PathBuf| path.starts_with(&root.path);
        let folders: Vec<_> = self.open.with_untracked(|open| open.keys().filter(is_inside).cloned().collect());
        if !folders.is_empty() {
            self.read(root, folders);
        }
    }

    pub fn forget(self, folder: &Path) {
        self.open.update(|open| open.retain(|path, _| !path.starts_with(folder)));
        if self.selected.with_untracked(|selected| selected.as_ref().is_some_and(|path| path.starts_with(folder))) {
            self.selected.set(None);
        }
    }

    pub fn go_to(self, path: PathBuf) {
        self.selected.set(Some(path));
    }

    #[cfg(test)]
    pub fn open_folders(self) -> Vec<PathBuf> {
        self.open.with_untracked(|open| open.keys().cloned().collect())
    }

    pub fn focus(self) {
        if let Some(view) = self.view.get_untracked() {
            view.request_focus();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Item {
    Root {
        id: Id,
        path: PathBuf,
        hint: String,
    },
    Entry(Rc<Entry>),
    /// Something to say about the folder above it.
    Note(PathBuf, String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Row {
    item: Item,
    depth: usize,
    is_open: bool,
}

impl Row {
    /// What the row stands for. A note stands for nothing.
    fn path(&self) -> Option<&PathBuf> {
        match &self.item {
            Item::Root { path, .. } => Some(path),
            Item::Entry(entry) => Some(&entry.path),
            Item::Note(..) => None,
        }
    }
}

fn rows(app: App) -> Vec<Row> {
    let roots = app.roots.get();
    let hints = disk::hints(&roots.iter().map(|root| root.path.clone()).collect::<Vec<_>>());
    let mut rows = Vec::new();
    app.tree.open.with(|open| {
        for (root, hint) in roots.iter().zip(hints) {
            let item = Item::Root { id: root.id, path: root.path.clone(), hint };
            rows.push(Row { item, depth: 0, is_open: open.contains_key(&root.path) });
            rows_below(&root.path, open, 1, &mut rows);
        }
    });
    rows
}

fn rows_below(folder: &Path, open: &HashMap<PathBuf, Folder>, depth: usize, rows: &mut Vec<Row>) {
    let mut note = |text: &str| {
        rows.push(Row { item: Item::Note(folder.to_path_buf(), text.to_owned()), depth, is_open: false });
    };
    match open.get(folder).map(|folder| &folder.listing) {
        None => {}
        Some(Listing::Reading) => note("Reading…"),
        Some(Listing::Failed(problem)) => note(&format!("Cannot be read. {problem}")),
        Some(Listing::Read(entries)) if entries.is_empty() => note("Empty"),
        Some(Listing::Read(entries)) => {
            for entry in entries {
                let is_open = entry.kind == Kind::Folder && open.contains_key(&entry.path);
                rows.push(Row { item: Item::Entry(entry.clone()), depth, is_open });
                if is_open {
                    rows_below(&entry.path, open, depth + 1, rows);
                }
            }
        }
    }
}

struct Rows(Rc<Vec<Row>>);

impl VirtualVector<Row> for Rows {
    fn total_len(&self) -> usize {
        self.0.len()
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = Row> {
        self.0[range].iter().cloned()
    }
}

/// What Enter or a click does.
fn choose(app: App, row: &Row) {
    let Some(path) = row.path() else { return };
    app.tree.go_to(path.clone());
    let Some(root) = app.roots.with_untracked(|roots| roots.iter().find(|root| path.starts_with(&root.path)).cloned())
    else {
        return;
    };
    match &row.item {
        Item::Entry(entry) if entry.kind == Kind::File => app.open_file(&root, path.clone()),
        Item::Entry(entry) if entry.kind == Kind::Link => app
            .notice
            .set(Some(format!("{} is a link to another place. Links are shown and not followed.", entry.name))),
        _ if row.is_open => app.tree.forget_below(path),
        _ => app.tree.read(&root, vec![path.clone()]),
    }
}

impl Tree {
    /// Close a folder. It stays selected.
    fn forget_below(self, folder: &Path) {
        self.forget(folder);
        self.go_to(folder.to_path_buf());
    }
}

/// The keys of the tree. Whether this was one.
fn key(app: App, rows: &[Row], pressed: &KeyboardEvent) -> bool {
    let Key::Named(key) = pressed.key else { return false };
    if !pressed.modifiers.is_empty() {
        return false;
    }
    let selected = app.tree.selected.get_untracked();
    let at = rows.iter().position(|row| row.path().is_some_and(|path| Some(path) == selected.as_ref()));
    let forward = |from: usize| rows.iter().skip(from).find_map(Row::path);
    let backward = |to: usize| rows[..rows.len().min(to)].iter().rev().find_map(Row::path);
    let row = at.map(|at| &rows[at]);
    let to = match (key, at) {
        (NamedKey::Home, _) | (NamedKey::ArrowDown | NamedKey::PageDown, None) => forward(0),
        (NamedKey::End, _) | (NamedKey::ArrowUp | NamedKey::PageUp, None) => backward(rows.len()),
        (NamedKey::ArrowDown, Some(at)) => forward(at + 1),
        (NamedKey::ArrowUp, Some(at)) => backward(at),
        (NamedKey::PageDown, Some(at)) => forward(at + PAGE).or_else(|| backward(rows.len())),
        (NamedKey::PageUp, Some(at)) => backward((at + 1).saturating_sub(PAGE)).or_else(|| forward(0)),
        (NamedKey::ArrowRight, Some(at)) if rows[at].is_open => {
            rows.get(at + 1).filter(|next| next.depth > rows[at].depth).and_then(Row::path)
        }
        (NamedKey::ArrowLeft, Some(at)) if !rows[at].is_open => {
            rows[..at].iter().rfind(|row| row.depth < rows[at].depth).and_then(Row::path)
        }
        (NamedKey::ArrowRight, Some(_)) => {
            let is_file = row.is_some_and(|row| matches!(&row.item, Item::Entry(entry) if entry.kind != Kind::Folder));
            row.filter(|_| !is_file).inspect(|row| choose(app, row));
            None
        }
        (NamedKey::ArrowLeft | NamedKey::Enter, Some(_)) => {
            row.inspect(|row| choose(app, row));
            None
        }
        _ => return false,
    };
    if let Some(path) = to {
        app.tree.go_to(path.clone());
    }
    true
}

pub fn view(app: App) -> impl IntoView {
    let tree = app.tree;
    let rows = Memo::new(move |_| Rc::new(rows(app)));
    let list = VirtualStack::with_view(move || Rows(rows.get()), move |row| row_view(app, row))
        .item_size_fixed(|| ROW)
        .scroll_to_item(move || {
            let selected = tree.selected.get()?;
            rows.with_untracked(|rows| rows.iter().position(|row| row.path() == Some(&selected)))
        })
        .style(|s| s.width_full().min_width(0.0));
    let list = Scroll::new(list);
    let id = list.view_id();
    tree.view.set(Some(id));
    let list = list
        .on_event(listener::KeyDown, move |_, pressed| {
            // Some keys are offered to every view when nobody wanted them.
            let is_ours = tree.has_keyboard.get_untracked() && key(app, &rows.get_untracked(), &pressed.event);
            if is_ours { EventPropagation::Stop } else { EventPropagation::Continue }
        })
        .on_event_cont(listener::FocusGained, move |_, _| {
            app.keyboard.set(Some(id));
            tree.has_keyboard.set(true);
        })
        .on_event_cont(listener::FocusLost, move |_, _| tree.has_keyboard.set(false))
        .accessible_role(Role::Tree)
        .accessible_label("Folders")
        .style(|s| {
            s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).padding_horiz(6.0).keyboard_navigable()
        });
    let header = Stack::horizontal()
        .children((
            Label::new("Folders").style(|s| s.apply(semibold()).flex_grow(1.0)),
            icon_button(app, || icons::FOLDER_ADD, || "Add a folder", move || app.choose_folder()),
            icon_button(app, || icons::REFRESH, || "Read again (F5)", move || app.look_again()),
        ))
        .style(|s| {
            s.width_full().height(theme::STRIP).flex_shrink(0.0).items_center().padding_left(16.0).padding_right(6.0)
        });
    Stack::vertical().children((header, list, trust_question(app))).style(|s| s.size_full().min_width(0.0))
}

fn row_view(app: App, row: Row) -> impl IntoView {
    let name = match &row.item {
        Item::Root { path, .. } => disk::name(path),
        Item::Entry(entry) => entry.name.clone(),
        Item::Note(_, text) => text.clone(),
    };
    // The icon, and whether an arrow comes before it.
    let sign = match &row.item {
        Item::Root { .. } => Some((if row.is_open { icons::FOLDER_OPEN } else { icons::FOLDER }, true)),
        Item::Entry(entry) => Some(match entry.kind {
            Kind::Folder => (if row.is_open { icons::FOLDER_OPEN } else { icons::FOLDER }, true),
            Kind::File => (icons::FILE, false),
            Kind::Link => (icons::LINK, false),
        }),
        Item::Note(..) => None,
    };
    let mut parts: Vec<Box<dyn View>> = Vec::new();
    let has_arrow = sign.is_some_and(|(_, has_arrow)| has_arrow);
    if has_arrow {
        let arrow = if row.is_open { icons::DOWN } else { icons::RIGHT };
        parts.push(icon(app, move || arrow, 14.0, |c| c.subtle).style(|s| s.margin_right(-2.0)).into_any());
    }
    if let Some((sign, _)) = sign {
        parts.push(icon(app, move || sign, 16.0, |c| c.muted).into_any());
    }
    let is_root = matches!(row.item, Item::Root { .. });
    let is_quiet = !is_root && !matches!(&row.item, Item::Entry(entry) if entry.kind != Kind::Link);
    let label = Label::new(name.clone());
    parts.push(label.style(move |s| s.apply(shortened()).apply_if(is_root, |s| s.apply(semibold()))).into_any());
    match &row.item {
        Item::Root { id, hint, .. } => {
            parts.push(aside(app, hint.clone()).into_any());
            parts.push(trust_label(app, *id).into_any());
        }
        Item::Entry(entry) if entry.kind == Kind::Link => parts.push(aside(app, "link").into_any()),
        _ => {}
    }
    let indent = 4.0 + INDENT * row.depth as f64 + if has_arrow { 0.0 } else { ARROW };
    let tip = row.path().map(|path| disk::shown(path)).unwrap_or_else(|| name.clone());
    // The file in front is marked, and apart from it the row that the keys act on.
    let (path, at) = (row.path().cloned(), row.path().cloned());
    let is_front = Memo::new(move |_| path.is_some() && app.active_file().map(|file| file.path.clone()) == path);
    let has_keys = Memo::new(move |_| {
        app.tree.has_keyboard.get() && at.is_some() && app.tree.selected.with(|selected| *selected == at)
    });
    // A terminal starts in the folder itself, or in the one that a file is in.
    let row_menu = {
        let row = row.clone();
        move |at: Point| {
            let path = row.path()?;
            let root = app.roots.get_untracked().into_iter().find(|root| path.starts_with(&root.path))?;
            if root.path == *path {
                return Some(root_menu(app, &root, at));
            }
            let is_folder = matches!(&row.item, Item::Entry(entry) if entry.kind == Kind::Folder);
            let folder = if is_folder { path } else { path.parent()? }.to_owned();
            Some(Menu::new(at).item(TERMINAL_HERE, "", move || app.open_terminal_here(&root, folder.clone())))
        }
    };
    let line = Stack::horizontal().children(parts);
    let id = line.view_id();
    let line = line
        .on_event_stop(listener::Click, move |_, _| choose(app, &row))
        .on_event_cont(listener::PointerDown, move |_, press| {
            if press.button == Some(PointerButton::Secondary) {
                let at = id.visual_rect_no_clip().origin() + press.state.logical_point().to_vec2();
                if let Some(menu) = row_menu(at) {
                    app.open_menu(menu);
                }
            }
        })
        .accessible_role(Role::TreeItem)
        .semantics(move |node| {
            node.set_label(name.clone());
            node.set_selected(is_front.get());
        })
        .style(move |s| {
            let c = app.colors();
            s.width_full()
                .height(ROW)
                .padding_left(indent)
                .padding_right(8.0)
                .gap(6.0)
                .items_center()
                .border(1.0)
                .border_radius(7.0)
                .border_color(if has_keys.get() { c.focus } else { Color::TRANSPARENT })
                .color(if is_quiet { c.subtle } else { c.text })
                .hover(|s| s.background(c.hover))
                .apply_if(is_front.get(), |s| s.background(c.selected).hover(|s| s.background(c.selected)))
        });
    theme::tip(app, line, move || tip.clone()).style(|s| s.width_full())
}

/// A word beside a name.
fn aside(app: App, text: impl Into<String>) -> impl IntoView {
    Label::new(text.into()).style(move |s| s.apply(shortened()).font_size(12.0).color(app.colors().subtle))
}

const TERMINAL_HERE: &str = "Open Terminal Here";

fn root_menu(app: App, root: &Rc<Root>, at: Point) -> Menu {
    let (started, decided, refreshed, id) = (root.clone(), root.clone(), root.clone(), root.id);
    let is_trusted = root.trust.get_untracked() == Some(true);
    Menu::new(at)
        .item(TERMINAL_HERE, "", move || app.open_terminal_here(&started, started.path.clone()))
        .rule()
        .item(if is_trusted { "Revoke Trust" } else { "Trust Folder" }, "", move || {
            app.decide_trust(&decided, !is_trusted);
        })
        .item("Refresh", "", move || app.tree.refresh(&refreshed))
        .rule()
        .item("Remove Folder from Window", "", move || _ = app.close(Closing::Root(id)))
}

fn trust_label(app: App, id: Id) -> impl IntoView {
    let is_trusted = move || app.root(id).is_some_and(|root| root.trust.get() == Some(true));
    Label::new(move || if is_trusted() { "Trusted" } else { "Restricted" })
        .on_event_stop(listener::Click, move |_, _| app.asking.set(Some(id)))
        .style(move |s| {
            let c = app.colors();
            s.margin_left(floem::unit::Auto)
                .flex_shrink(0.0)
                .font_size(11.0)
                .color(if is_trusted() { c.good } else { c.subtle })
                .hover(|s| s.color(c.text))
        })
}

/// Asks about a folder nobody has decided on, or about the one whose label was
/// clicked. Until there is an answer the folder is restricted.
fn trust_question(app: App) -> impl IntoView {
    let asked = Memo::new(move |_| {
        let undecided = || app.roots.with(|roots| roots.iter().find(|root| root.trust.get().is_none()).map(|r| r.id));
        app.asking.get().filter(|id| app.root(*id).is_some()).or_else(undecided)
    });
    let ask = move |root: Rc<Root>| {
        let is_trusted = root.trust.get() == Some(true);
        let paths: Vec<_> = app.roots.with(|roots| roots.iter().map(|root| root.path.clone()).collect());
        let hint = paths.iter().zip(disk::hints(&paths)).find(|(path, _)| **path == root.path).map(|(_, hint)| hint);
        let hint = hint.filter(|hint| !hint.is_empty()).map(|hint| format!(" in {hint}")).unwrap_or_default();
        let state = if is_trusted { "trusted" } else { "restricted" };
        let decide = |label: &'static str, weight: Weight, trusted: bool| {
            let root = root.clone();
            // Both fit beside each other in an explorer of the usual width.
            button(app, label, weight, move || app.decide_trust(&root, trusted)).style(|s| s.padding_horiz(8.0))
        };
        let buttons = if is_trusted {
            (decide("Revoke Trust", Weight::Plain, false), decide("Keep Trusted", Weight::Quiet, true))
        } else {
            (decide("Trust Folder", Weight::Primary, true), decide("Keep Restricted", Weight::Quiet, false))
        };
        Stack::vertical()
            .children((
                Label::new(format!("{}{hint} is {state}.", disk::name(&root.path)))
                    .style(|s| s.apply(semibold()).apply(theme::wrapped())),
                Label::new("You can browse and edit it either way. Only trusted folders may start programs such as a terminal or Git.")
                    .style(move |s| s.apply(theme::wrapped()).font_size(12.0).line_height(1.4).color(app.colors().muted)),
                Stack::horizontal().children(buttons).style(|s| s.gap(6.0).flex_wrap(floem::taffy::FlexWrap::Wrap)),
            ))
            .style(move |s| {
                s.width_full()
                    .gap(8.0)
                    .padding_vert(12.0)
                    .padding_left(16.0)
                    .padding_right(8.0)
                    .border_top(1.0)
                    .border_color(app.colors().ring)
            })
    };
    Stack::new()
        .children(move || asked.get().and_then(|id| app.root(id)).map(ask).into_iter().collect::<Vec<_>>())
        .style(|s| s.width_full().flex_shrink(0.0))
}
