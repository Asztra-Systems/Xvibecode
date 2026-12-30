//! The folders in the window as one tree.
//!
//! A folder is read when it is opened, away from the UI thread, and never what
//! is below it. Only the rows in view have views.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use floem::ViewId;
use floem::accesskit::Role;
use floem::event::{DragConfig, Event, EventCallbackConfig, EventPropagation, Phases, RouteKind};
use floem::kurbo::{Point, Rect, Vec2};
use floem::prelude::*;
use floem::ui_events::pointer::PointerButton;
use xvc_core::PULL;

use crate::app::{App, Closing, Id, Root, background, next_id};
use crate::clip;
use crate::disk::{self, Entry, Kind};
use crate::drag::Held;
use crate::files::{self, How};
use crate::frame::Menu;
use crate::theme::{self, Weight, button, icon, icon_button, icons, semibold, shortened};

pub const ROW: f64 = 28.0;
/// How far a row starts to the right of the one it is in.
const INDENT: f64 = 14.0;
/// An arrow, and the space after it.
const ARROW: f64 = 18.0;
/// How many rows Page Up and Page Down go.
const PAGE: usize = 15;

#[derive(PartialEq)]
enum Listing {
    Reading,
    Read(Vec<Rc<Entry>>),
    Failed(String),
}

/// A name that is being typed, for something new or something that has one.
pub struct Naming {
    pub id: Id,
    pub root: Rc<Root>,
    pub folder: PathBuf,
    /// What gets another name.
    pub of: Option<Rc<Entry>>,
    pub kind: Kind,
    pub text: RwSignal<String>,
    pub problem: RwSignal<Option<String>>,
    /// The disk is being asked about it.
    pub is_busy: Cell<bool>,
    /// The part before the extension has been selected.
    is_begun: Cell<bool>,
    scope: Scope,
}

impl Naming {
    pub fn new(scope: Scope, root: Rc<Root>, folder: PathBuf, of: Option<Rc<Entry>>, kind: Kind) -> Rc<Self> {
        let scope = scope.create_child();
        let text = of.as_ref().map(|entry| entry.name.clone()).unwrap_or_default();
        Rc::new(Self {
            id: next_id(),
            root,
            folder,
            of,
            kind,
            text: scope.create_rw_signal(text),
            problem: scope.create_rw_signal(None),
            is_busy: Cell::new(false),
            is_begun: Cell::new(false),
            scope,
        })
    }

    /// Its row still has to go.
    pub fn end(&self) {
        let scope = self.scope;
        Timer::next_frame(move || scope.dispose());
    }
}

/// What is at a point of the tree.
pub enum Spot {
    /// A row in this folder, or its own.
    Folder {
        path: PathBuf,
        /// It is the row of the folder itself, which is closed.
        is_closed: bool,
        /// Where the folder and what is shown of it are, in the window.
        place: Rect,
    },
    Below,
}

#[derive(Clone, Copy)]
pub struct Tree {
    /// The folders that are open. One that is closed is forgotten, with all
    /// that is open below it.
    open: RwSignal<HashMap<PathBuf, Listing>>,
    /// The last read of each that is under way. An answer to an earlier one is dropped.
    /// Nothing is shown of this.
    asked: RwSignal<HashMap<PathBuf, u64>>,
    turn: RwSignal<u64>,
    /// The row that the keys act on.
    pub selected: RwSignal<Option<PathBuf>>,
    /// All that a menu or a key acts on, which includes that row.
    chosen: RwSignal<HashSet<PathBuf>>,
    /// Where a range starts.
    anchor: RwSignal<Option<PathBuf>>,
    /// What was cut, and what the clipboard was then.
    cut: RwSignal<(HashSet<PathBuf>, u32)>,
    pub naming: RwSignal<Option<Rc<Naming>>>,
    /// Something to go to once its folder has been read, and how often that came true.
    awaited: RwSignal<Option<PathBuf>>,
    arrived: RwSignal<u64>,
    rows: RwSignal<Option<Memo<Rc<Vec<Row>>>>>,
    pub view: RwSignal<Option<ViewId>>,
    /// The part of the rows that shows.
    shown: RwSignal<Rect>,
    nudge: RwSignal<Vec2>,
    has_keyboard: RwSignal<bool>,
}

impl Tree {
    pub fn new() -> Self {
        Self {
            open: RwSignal::new(HashMap::new()),
            asked: RwSignal::new(HashMap::new()),
            turn: RwSignal::new(0),
            selected: RwSignal::new(None),
            chosen: RwSignal::new(HashSet::new()),
            anchor: RwSignal::new(None),
            cut: RwSignal::new((HashSet::new(), 0)),
            naming: RwSignal::new(None),
            awaited: RwSignal::new(None),
            arrived: RwSignal::new(0),
            rows: RwSignal::new(None),
            view: RwSignal::new(None),
            shown: RwSignal::new(Rect::ZERO),
            nudge: RwSignal::new(Vec2::ZERO),
            has_keyboard: RwSignal::new(false),
        }
    }

    /// Read these folders of `root` and show them as open.
    pub fn read(self, root: &Root, folders: Vec<PathBuf>) {
        self.read_after(root, folders, || (), |()| ());
    }

    /// Do something else before that, away from this thread as well.
    pub fn read_after<T: Send + 'static>(
        self,
        root: &Root,
        folders: Vec<PathBuf>,
        first: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(T) + 'static,
    ) {
        self.turn.update(|turn| *turn += 1);
        let turn = self.turn.get_untracked();
        self.asked.update(|asked| asked.extend(folders.iter().map(|path| (path.clone(), turn))));
        let new: Vec<_> =
            self.open.with_untracked(|open| folders.iter().filter(|path| !open.contains_key(*path)).cloned().collect());
        if !new.is_empty() {
            self.open.update(|open| open.extend(new.into_iter().map(|path| (path, Listing::Reading))));
        }
        let list = |path: PathBuf| (disk::list(&path), path);
        background(
            root.scope,
            move || {
                let first = first();
                let read = folders.into_iter().map(list).map(|(listing, path)| (path, listing));
                (first, read.collect::<Vec<_>>())
            },
            move |(first, mut read)| {
                then(first);
                self.asked.update(|asked| {
                    read.retain(|(path, _)| asked.get(path) == Some(&turn));
                    asked.retain(|_, last| *last != turn);
                });
                self.show(read);
            },
        );
    }

    /// Take over what was read, as far as it differs from what is shown.
    fn show(self, mut read: Vec<(PathBuf, Result<Vec<Entry>, String>)>) {
        let is_same = |old: &Listing, new: &Result<Vec<Entry>, String>| match (old, new) {
            (Listing::Read(old), Ok(new)) => {
                old.len() == new.len() && old.iter().zip(new).all(|(old, new)| **old == *new)
            }
            (Listing::Failed(old), Err(new)) => old == new,
            _ => false,
        };
        let awaited = self.awaited.get_untracked();
        let has_arrived = awaited.is_some_and(|path| read.iter().any(|(folder, _)| path.parent() == Some(folder)));
        self.open
            .with_untracked(|open| read.retain(|(path, new)| open.get(path).is_some_and(|old| !is_same(old, new))));
        for (path, new) in read {
            let new = match new {
                Ok(entries) => Listing::Read(entries.into_iter().map(Rc::new).collect()),
                Err(problem) => Listing::Failed(problem),
            };
            let old = self.open.try_update(|open| {
                let old = open.insert(path.clone(), new);
                // What is closed for good is not to come back open.
                let folders: HashSet<_> = entries_of(open.get(&path))
                    .iter()
                    .filter(|entry| entry.kind == Kind::Folder)
                    .map(|entry| entry.path.clone())
                    .collect();
                let lost: Vec<_> =
                    open.keys().filter(|key| key.parent() == Some(&path) && !folders.contains(*key)).cloned().collect();
                open.retain(|key, _| !lost.iter().any(|lost| key.starts_with(lost)));
                old
            });
            self.look_after(&path, old.flatten().as_ref());
        }
        if has_arrived {
            self.awaited.set(None);
            self.arrived.update(|arrived| *arrived += 1);
        }
    }

    /// Some of what this folder had may be gone. What was chosen of that is not any more,
    /// and the keys go on with what is in its place.
    fn look_after(self, folder: &Path, old: Option<&Listing>) {
        // The direct child of the folder that a path is or is in.
        let child = |path: &Path| Some(folder.join(path.strip_prefix(folder).ok()?.components().next()?));
        let now: Vec<PathBuf> = self
            .open
            .with_untracked(|open| entries_of(open.get(folder)).iter().map(|entry| entry.path.clone()).collect());
        let known: HashSet<_> = now.iter().collect();
        let is_gone = |path: &PathBuf| child(path).is_some_and(|child| !known.contains(&child));
        if self.chosen.with_untracked(|chosen| chosen.iter().any(is_gone)) {
            self.chosen.update(|chosen| chosen.retain(|path| !is_gone(path)));
        }
        if let Some(lost) = self.selected.get_untracked().filter(is_gone) {
            let (lost, old) = (child(&lost), entries_of(old));
            let at = old.iter().position(|entry| Some(&entry.path) == lost.as_ref()).unwrap_or(0);
            let (before, after) = old.split_at(at);
            let next =
                after.iter().chain(before.iter().rev()).map(|entry| &entry.path).find(|path| known.contains(path));
            let next = next.cloned().unwrap_or_else(|| folder.to_owned());
            self.anchor.set(Some(next.clone()));
            self.selected.set(Some(next));
            if self.chosen.with_untracked(HashSet::is_empty) {
                self.chosen.set(self.selected.get_untracked().into_iter().collect());
            }
        }
        let is_lost = |naming: &Rc<Naming>| naming.of.as_ref().is_some_and(|entry| is_gone(&entry.path));
        if let Some(naming) = self.naming.get_untracked().filter(|naming| !naming.is_busy.get() && is_lost(naming)) {
            self.naming.set(None);
            naming.end();
        }
    }

    /// Show what was read after something was done here. `opened` is shown as open even if
    /// it was not. A read that began before is asked for again, as it can have seen less.
    pub fn put(self, app: App, listings: Vec<(PathBuf, Result<Vec<Entry>, String>)>, opened: Option<PathBuf>) {
        let roots = app.roots.get_untracked();
        let is_known = |path: &PathBuf| roots.iter().any(|root| path.starts_with(&root.path));
        let again: Vec<_> = self.asked.with_untracked(|asked| {
            listings.iter().map(|(path, _)| path).filter(|path| asked.contains_key(*path)).cloned().collect()
        });
        if let Some(opened) = opened.filter(|path| is_known(path) && !self.is_open(path)) {
            self.open.update(|open| _ = open.insert(opened, Listing::Reading));
        }
        self.show(listings);
        for path in again {
            if let Some(root) = roots.iter().find(|root| path.starts_with(&root.path)) {
                self.read(root, vec![path]);
            }
        }
    }

    /// What was at `from` is at `to` now, and stays as open and as chosen as it was.
    pub fn follow(self, from: &Path, to: &Path) {
        let is_in = |path: &Path| path.starts_with(from);
        if self.open.with_untracked(|open| open.keys().any(|path| is_in(path))) {
            self.open.update(|open| {
                let inside: Vec<_> = open.keys().filter(|path| is_in(path)).cloned().collect();
                for path in inside {
                    let listing = match open.remove(&path) {
                        Some(Listing::Read(entries)) => {
                            let entry = |entry: &Rc<Entry>| {
                                let path = disk::moved(&entry.path, from, to).unwrap_or_else(|| entry.path.clone());
                                Rc::new(Entry { path, ..(**entry).clone() })
                            };
                            Listing::Read(entries.iter().map(entry).collect())
                        }
                        Some(listing) => listing,
                        None => continue,
                    };
                    open.extend(disk::moved(&path, from, to).map(|path| (path, listing)));
                }
            });
        }
        let follow = |path: PathBuf| disk::moved(&path, from, to).unwrap_or(path);
        if self.chosen.with_untracked(|chosen| chosen.iter().any(|path| is_in(path))) {
            self.chosen.update(|chosen| *chosen = chosen.drain().map(follow).collect());
        }
        for place in [self.selected, self.anchor] {
            if place.with_untracked(|path| path.as_ref().is_some_and(|path| is_in(path))) {
                place.update(|path| *path = path.take().map(follow));
            }
        }
    }

    pub fn refresh(self, root: &Root) {
        let is_inside = |path: &&PathBuf| path.starts_with(&root.path);
        let folders: Vec<_> = self.open.with_untracked(|open| open.keys().filter(is_inside).cloned().collect());
        if !folders.is_empty() {
            self.read(root, folders);
        }
    }

    /// Close everything in a folder that fits.
    fn close(self, is_meant: impl Fn(&Path) -> bool) {
        self.open.update(|open| open.retain(|path, _| !is_meant(path)));
        self.asked.update(|asked| asked.retain(|path, _| !is_meant(path)));
        if let Some(naming) = self.naming.get_untracked().filter(|naming| is_meant(&naming.folder)) {
            self.naming.set(None);
            naming.end();
        }
    }

    /// The folder is not in the window any more.
    pub fn forget(self, folder: &Path) {
        self.close(|path| path.starts_with(folder));
        let is_in = |path: &PathBuf| path.starts_with(folder);
        self.chosen.update(|chosen| chosen.retain(|path| !is_in(path)));
        for place in [self.selected, self.anchor, self.awaited] {
            if place.with_untracked(|path| path.as_ref().is_some_and(is_in)) {
                place.set(None);
            }
        }
    }

    /// Close folders, and choose the last one of them that can still be seen instead of
    /// what is hidden now.
    fn fold(self, is_meant: impl Fn(&Path) -> bool) {
        self.close(&is_meant);
        let seen = |path: &Path| path.ancestors().filter(|path| is_meant(path)).last().map(Path::to_owned);
        let hidden = |path: &PathBuf| path.parent().is_some_and(&is_meant);
        if let Some(path) = self.selected.get_untracked().filter(hidden).and_then(|path| seen(&path)) {
            self.go_to(path);
        } else {
            self.chosen.update(|chosen| chosen.retain(|path| !hidden(path)));
        }
    }

    pub fn collapse_all(self, app: App) {
        let roots: HashSet<_> = app.roots.with_untracked(|roots| roots.iter().map(|root| root.path.clone()).collect());
        self.fold(|path| !roots.contains(path) && roots.iter().any(|root| path.starts_with(root)));
    }

    pub fn is_open(self, folder: &Path) -> bool {
        self.open.with_untracked(|open| open.contains_key(folder))
    }

    /// The folders that are open, followed as they change.
    pub fn open_now(self) -> HashSet<PathBuf> {
        self.open.with(|open| open.keys().cloned().collect())
    }

    pub fn open_now_untracked(self) -> HashSet<PathBuf> {
        self.open.with_untracked(|open| open.keys().cloned().collect())
    }

    #[cfg(test)]
    pub fn open_folders(self) -> Vec<PathBuf> {
        self.open_now_untracked().into_iter().collect()
    }

    #[cfg(test)]
    pub fn names(self) -> Vec<String> {
        let rows = self.rows_now();
        rows.iter().map(|row| row.path().map_or_else(|| "-".into(), |path| disk::name(path))).collect()
    }

    /// The middle of its row.
    #[cfg(test)]
    pub fn point_of(self, path: &Path) -> Point {
        let at = self.rows_now().iter().position(|row| row.path().is_some_and(|own| own == path)).expect("a row");
        let place = self.place().unwrap();
        Point::new(place.x0 + 90.0, place.y0 - self.shown.get_untracked().y0 + ROW * (at as f64 + 0.5))
    }

    /// What is known of something from the folder it is in.
    pub fn entry(self, path: &Path) -> Option<Rc<Entry>> {
        let is_it = |entry: &&Rc<Entry>| entry.path == path;
        self.open.with_untracked(|open| entries_of(open.get(path.parent()?)).iter().find(is_it).cloned())
    }

    /// Whether a name can be given, as far as that is known without asking the disk.
    pub fn problem_with(self, naming: &Naming, name: &str) -> Option<String> {
        let own = naming.of.as_ref().map(|entry| &entry.name);
        if own.is_some_and(|own| own == name) {
            return None;
        }
        if let Some(problem) = files::problem_with(name) {
            return Some(problem.into());
        }
        let lowered = name.to_lowercase();
        let is_taken = |entry: &Rc<Entry>| Some(&entry.name) != own && entry.name.to_lowercase() == lowered;
        let is_taken = self.open.with_untracked(|open| entries_of(open.get(&naming.folder)).iter().any(is_taken));
        is_taken.then(|| "This name is taken.".into())
    }

    // What is chosen

    pub fn go_to(self, path: PathBuf) {
        self.anchor.set(Some(path.clone()));
        self.chosen.set(HashSet::from([path.clone()]));
        self.selected.set(Some(path));
    }

    /// Choose all of these, which are there now.
    pub fn choose_all(self, paths: &[PathBuf]) {
        let Some(last) = paths.last() else { return };
        self.go_to(last.clone());
        self.chosen.set(paths.iter().cloned().collect());
    }

    /// Let the keys get to the first of these that is still chosen, beside all else that is. Which one that is.
    pub fn go_to_chosen(self, paths: &[PathBuf]) -> Option<PathBuf> {
        let first = self.chosen.with_untracked(|chosen| paths.iter().find(|path| chosen.contains(*path)).cloned());
        if first.is_some() {
            self.selected.set(first.clone());
        }
        first
    }

    /// Choose it as well, or not any more.
    fn toggle(self, path: &Path) {
        self.chosen.update(|chosen| {
            if !chosen.remove(path) {
                chosen.insert(path.to_owned());
            }
        });
        self.anchor.set(Some(path.to_owned()));
        self.selected.set(Some(path.to_owned()));
    }

    /// Choose everything from where the range starts to here.
    fn choose_to(self, path: &Path) {
        let rows = self.rows_now();
        let at = |path: &Path| rows.iter().position(|row| row.path().is_some_and(|own| own == path));
        let from = self.anchor.get_untracked().and_then(|anchor| at(&anchor));
        let (Some(from), Some(to)) = (from, at(path)) else { return self.go_to(path.to_owned()) };
        let range = &rows[from.min(to)..=from.max(to)];
        self.chosen.set(range.iter().filter_map(Row::path).cloned().collect());
        self.selected.set(Some(path.to_owned()));
    }

    /// The files and folders that are chosen, as they come in the tree. A root is not one of
    /// them: it can only be removed from the window.
    pub fn chosen_entries(self, app: App) -> Vec<PathBuf> {
        let roots = app.roots.get_untracked();
        let is_entry = |path: &&PathBuf| {
            self.chosen.with_untracked(|chosen| chosen.contains(*path)) && roots.iter().all(|root| root.path != **path)
        };
        self.rows_now().iter().filter_map(Row::path).filter(is_entry).cloned().collect()
    }

    pub fn show_cut(self, paths: Vec<PathBuf>, turn: u32) {
        self.cut.set((paths.into_iter().collect(), turn));
    }

    /// What the clipboard was when something was cut, if something was.
    pub fn forget_cut(self) -> Option<u32> {
        let (was_cut, turn) = self.cut.with_untracked(|(cut, turn)| (!cut.is_empty(), *turn));
        if was_cut {
            self.cut.set((HashSet::new(), 0));
        }
        was_cut.then_some(turn)
    }

    /// Something else is on the clipboard since.
    pub fn check_cut(self) {
        if self.cut.with_untracked(|(cut, turn)| !cut.is_empty() && *turn != clip::turn()) {
            self.forget_cut();
        }
    }

    /// Open what it is in, and go to it.
    pub fn reveal(self, root: &Root, path: PathBuf) {
        let above = path.ancestors().skip(1).take_while(|folder| folder.starts_with(&root.path));
        let closed: Vec<_> = above.filter(|folder| !self.is_open(folder)).map(Path::to_owned).collect();
        if !closed.is_empty() {
            self.awaited.set(Some(path.clone()));
            self.read(root, closed);
        }
        self.go_to(path);
    }

    // Where things are

    fn rows_now(self) -> Rc<Vec<Row>> {
        self.rows.get_untracked().map(|rows| rows.get_untracked()).unwrap_or_default()
    }

    /// Where the list is in the window.
    pub fn place(self) -> Option<Rect> {
        self.view.get_untracked().map(|view| view.visual_rect_no_clip()).filter(|place| place.area() > 0.0)
    }

    /// The row at this point, and not beside it.
    fn row_at(self, at: Point) -> Option<Row> {
        let place = self.place().filter(|place| place.inset((-6.0, 0.0)).contains(at))?;
        let top = place.y0 - self.shown.get_untracked().y0;
        self.rows_now().get(((at.y - top) / ROW) as usize).cloned()
    }

    pub fn spot(self, at: Point) -> Option<Spot> {
        let place = self.place().filter(|place| place.contains(at))?;
        let (rows, top) = (self.rows_now(), place.y0 - self.shown.get_untracked().y0);
        let Some(row) = rows.get(((at.y - top) / ROW) as usize) else { return Some(Spot::Below) };
        let folder = row.folder()?;
        let first = rows.iter().position(|row| row.path() == Some(&folder))?;
        let depth = rows[first].depth;
        let inside = rows[first + 1..].iter().take_while(|row| row.depth > depth).count();
        let edge = |row: usize| (top + ROW * row as f64).clamp(place.y0, place.y1);
        let is_closed = row.path() == Some(&folder) && !row.is_open;
        let place = Rect::new(place.x0 + 6.0, edge(first), place.x1 - 6.0, edge(first + 1 + inside));
        Some(Spot::Folder { path: folder, is_closed, place })
    }

    pub fn scroll_by(self, down: f64) {
        self.nudge.set(Vec2::new(0.0, down));
    }

    /// Below the row that the keys act on, for a menu.
    fn menu_place(self) -> Option<Point> {
        let (place, selected) = (self.place()?, self.selected.get_untracked()?);
        let at = self.rows_now().iter().position(|row| row.path() == Some(&selected))?;
        let y = place.y0 - self.shown.get_untracked().y0 + ROW * (at + 1) as f64;
        Some(Point::new(place.x0 + 24.0, y.clamp(place.y0, place.y1)))
    }

    pub fn focus(self) {
        if let Some(view) = self.view.get_untracked() {
            view.request_focus();
        }
    }
}

fn entries_of(listing: Option<&Listing>) -> &[Rc<Entry>] {
    if let Some(Listing::Read(entries)) = listing { entries } else { &[] }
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
    /// Where a name is typed.
    Naming(Id),
    /// What is wrong with that name.
    Problem(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Row {
    item: Item,
    depth: usize,
    is_open: bool,
}

impl Row {
    fn new(item: Item, depth: usize) -> Self {
        Self { item, depth, is_open: false }
    }

    /// What the row stands for. A note stands for nothing.
    fn path(&self) -> Option<&PathBuf> {
        match &self.item {
            Item::Root { path, .. } => Some(path),
            Item::Entry(entry) => Some(&entry.path),
            _ => None,
        }
    }

    fn is_file(&self) -> bool {
        matches!(&self.item, Item::Entry(entry) if entry.kind == Kind::File)
    }

    /// The folder that something goes to which is dropped or pasted here.
    fn folder(&self) -> Option<PathBuf> {
        match &self.item {
            Item::Root { path, .. } | Item::Note(path, _) => Some(path.clone()),
            Item::Entry(entry) if entry.kind == Kind::Folder => Some(entry.path.clone()),
            Item::Entry(entry) => entry.path.parent().map(Path::to_owned),
            Item::Naming(_) | Item::Problem(_) => None,
        }
    }
}

fn rows(app: App) -> Vec<Row> {
    let roots = app.roots.get();
    let hints = disk::hints(&roots.iter().map(|root| root.path.clone()).collect::<Vec<_>>());
    let naming = app.tree.naming.get();
    let named = naming.as_deref().map(|naming| (naming, naming.problem.get()));
    let mut rows = Vec::new();
    app.tree.open.with(|open| {
        for (root, hint) in roots.iter().zip(hints) {
            let item = Item::Root { id: root.id, path: root.path.clone(), hint };
            rows.push(Row { is_open: open.contains_key(&root.path), ..Row::new(item, 0) });
            rows_below(&root.path, open, named.as_ref(), 1, &mut rows);
        }
    });
    rows
}

fn rows_below(
    folder: &Path,
    open: &HashMap<PathBuf, Listing>,
    named: Option<&(&Naming, Option<String>)>,
    depth: usize,
    rows: &mut Vec<Row>,
) {
    let Some(listing) = open.get(folder) else { return };
    let here = named.filter(|(naming, _)| naming.folder == folder);
    let name = |(naming, problem): &(&Naming, Option<String>), rows: &mut Vec<Row>| {
        rows.push(Row::new(Item::Naming(naming.id), depth));
        rows.extend(problem.clone().map(|problem| Row::new(Item::Problem(problem), depth)));
    };
    let new = here.filter(|(naming, _)| naming.of.is_none());
    if let Some(new) = new {
        name(new, rows);
    }
    let note = |text: String| Row::new(Item::Note(folder.to_path_buf(), text), depth);
    match listing {
        Listing::Reading => rows.push(note("Reading…".into())),
        Listing::Failed(problem) => rows.push(note(format!("Cannot be read. {problem}"))),
        Listing::Read(entries) if entries.is_empty() && new.is_none() => rows.push(note("Empty".into())),
        Listing::Read(entries) => {
            for entry in entries {
                let is_open = entry.kind == Kind::Folder && open.contains_key(&entry.path);
                match here.filter(|(naming, _)| naming.of.as_ref().is_some_and(|of| of.path == entry.path)) {
                    Some(renamed) => name(renamed, rows),
                    None => rows.push(Row { is_open, ..Row::new(Item::Entry(entry.clone()), depth) }),
                }
                if is_open {
                    rows_below(&entry.path, open, named, depth + 1, rows);
                }
            }
        }
    }
}

/// What a list shows, a few at a time.
pub struct Rows<T>(pub Rc<Vec<T>>);

impl<T: Clone> VirtualVector<T> for Rows<T> {
    fn total_len(&self) -> usize {
        self.0.len()
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = T> {
        self.0[range].iter().cloned()
    }
}

/// What Enter or two clicks do, and one on a folder.
fn choose(app: App, row: &Row) {
    let Some(path) = row.path() else { return };
    app.tree.go_to(path.clone());
    let Some(root) = app.root_of(path) else { return };
    match &row.item {
        Item::Entry(entry) if entry.kind == Kind::File => app.open_file(&root, path.clone()),
        Item::Entry(entry) if entry.kind == Kind::Link => app
            .notice
            .set(Some(format!("{} is a link to another place. Links are shown and not followed.", entry.name))),
        _ if row.is_open => app.tree.fold(|open| open.starts_with(path)),
        _ => app.tree.read(&root, vec![path.clone()]),
    }
}

/// The keys that do something to what is chosen. Whether this was one.
fn action(app: App, pressed: &KeyboardEvent) -> bool {
    let (tree, control, alt_shift) = (app.tree, Modifiers::CONTROL, Modifiers::ALT | Modifiers::SHIFT);
    let is = |letter: &str| matches!(&pressed.key, Key::Character(key) if key.eq_ignore_ascii_case(letter));
    match &pressed.key {
        Key::Named(NamedKey::F2) if pressed.modifiers.is_empty() => {
            if let Some(path) = tree.selected.get_untracked() {
                app.begin_rename(&path);
            }
        }
        Key::Named(NamedKey::Delete) if pressed.modifiers.is_empty() => app.delete_chosen(),
        Key::Named(NamedKey::Escape) if pressed.modifiers.is_empty() => {
            let has_many = tree.chosen.with_untracked(|chosen| chosen.len() > 1);
            if !app.cancel_cut()
                && has_many
                && let Some(path) = tree.selected.get_untracked()
            {
                tree.go_to(path);
            }
        }
        Key::Named(NamedKey::ContextMenu) => open_menu_here(app),
        Key::Named(NamedKey::F10) if pressed.modifiers == Modifiers::SHIFT => open_menu_here(app),
        _ if pressed.modifiers == control && is("a") => {
            let rows = tree.rows_now();
            let entries = rows.iter().filter(|row| matches!(row.item, Item::Entry(_))).filter_map(Row::path);
            tree.chosen.set(entries.cloned().collect());
        }
        _ if pressed.modifiers == control && is("c") => app.take(How::Copy),
        _ if pressed.modifiers == control && is("x") => app.take(How::Move),
        _ if pressed.modifiers == control && is("v") => {
            if let Some((root, folder)) = app.folder_in_use() {
                app.paste(&root, folder);
            }
        }
        _ if pressed.modifiers == alt_shift && is("c") => app.copy_paths(&chosen_rows(app), false),
        _ if pressed.modifiers == alt_shift && is("r") => {
            if let Some(path) = tree.selected.get_untracked() {
                app.reveal_in_system(path);
            }
        }
        _ => return false,
    }
    true
}

/// Everything that is chosen, with the roots.
fn chosen_rows(app: App) -> Vec<PathBuf> {
    let is_chosen = |path: &&PathBuf| app.tree.chosen.with_untracked(|chosen| chosen.contains(*path));
    app.tree.rows_now().iter().filter_map(Row::path).filter(is_chosen).cloned().collect()
}

fn open_menu_here(app: App) {
    let rows = app.tree.rows_now();
    let selected = app.tree.selected.get_untracked();
    let row = rows.iter().find(|row| row.path().is_some() && row.path() == selected.as_ref());
    if let (Some(row), Some(at)) = (row, app.tree.menu_place())
        && let Some(menu) = row_menu(app, row, at)
    {
        app.open_menu(menu);
    }
}

/// The keys of the tree. Whether this was one.
fn key(app: App, rows: &[Row], pressed: &KeyboardEvent) -> bool {
    if action(app, pressed) {
        return true;
    }
    let Key::Named(key) = pressed.key else { return false };
    let is_range = pressed.modifiers == Modifiers::SHIFT;
    if !pressed.modifiers.is_empty() && !is_range {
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
        _ if is_range => return false,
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
    match to {
        Some(path) if is_range => app.tree.choose_to(path),
        Some(path) => app.tree.go_to(path.clone()),
        None => {}
    }
    true
}

impl App {
    /// Where something new goes: the folder that the keys act on, or else the first one.
    pub fn folder_in_use(self) -> Option<(Rc<Root>, PathBuf)> {
        let selected = self.tree.selected.get_untracked();
        let rows = self.tree.rows_now();
        let row = rows.iter().find(|row| row.path().is_some() && row.path() == selected.as_ref());
        let folder = row.and_then(Row::folder);
        let folder =
            folder.or_else(|| self.roots.with_untracked(|roots| roots.first().map(|root| root.path.clone())))?;
        Some((self.root_of(&folder)?, folder))
    }

    /// Go to the file in front, in the tree.
    pub fn reveal_active(self) {
        let Some(path) = self.active_file_untracked().map(|file| file.path.get_untracked()) else { return };
        if let Some(root) = self.root_of(&path) {
            self.sidebar.set(true);
            self.search.close(self);
            self.source.close(self);
            self.tree.reveal(&root, path);
            self.tree.focus();
        }
    }
}

pub fn view(app: App) -> impl IntoView {
    let tree = app.tree;
    let rows = Memo::new(move |_| Rc::new(rows(app)));
    tree.rows.set(Some(rows));
    let list = VirtualStack::with_view(move || Rows(rows.get()), move |row| row_view(app, row))
        .item_size_fixed(|| ROW)
        .scroll_to_item(move || {
            tree.arrived.track();
            // Whoever types a name wants to see it.
            let named = tree.naming.get().map(|naming| naming.id);
            let selected = tree.selected.get();
            let is_it = |row: &Row| match (&row.item, named) {
                (Item::Naming(id), Some(named)) => *id == named,
                _ => named.is_none() && row.path().is_some() && row.path() == selected.as_ref(),
            };
            rows.with_untracked(|rows| rows.iter().position(is_it))
        })
        .style(|s| s.width_full().min_width(0.0));
    let list = Scroll::new(list).on_scroll(move |part| tree.shown.set(part)).scroll_delta(move || tree.nudge.get());
    let id = list.view_id();
    tree.view.set(Some(id));
    let pressed: Rc<Cell<Option<(Row, Modifiers, u8)>>> = Rc::default();
    let (clicked, pulled) = (pressed.clone(), pressed.clone());
    let in_window = move |at: Point| id.visual_rect_no_clip().origin() + at.to_vec2();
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
        .on_event_cont(listener::PointerDown, move |cx, press| {
            let at = in_window(press.state.logical_point());
            pressed.set(None);
            match press.button {
                Some(PointerButton::Secondary) if matches!(tree.spot(at), Some(Spot::Below)) => {
                    app.open_menu(tree_menu(app, at));
                }
                // The row can go out of view while it is held, and this stays.
                Some(PointerButton::Primary) => {
                    let entry = tree.row_at(at).filter(|row| matches!(row.item, Item::Entry(_)));
                    if let (Some(row), Some(pointer)) = (entry, press.pointer.pointer_id) {
                        pressed.set(Some((row, press.state.modifiers, press.state.count)));
                        cx.request_pointer_capture(pointer);
                    }
                }
                _ => {}
            }
        })
        // Floem sends this for Enter as well, and after something was pulled.
        .on_event_cont(listener::Click, move |_, _| {
            let Some((row, keys, count)) = clicked.take() else { return };
            match row.path() {
                Some(path) if keys == Modifiers::CONTROL => tree.toggle(path),
                Some(path) if keys == Modifiers::SHIFT => tree.choose_to(path),
                // The keys are for the tree after a click, and for the editor after two.
                Some(path) if row.is_file() && count < 2 => {
                    tree.go_to(path.clone());
                    if let Some(root) = app.root_of(path) {
                        app.look_at_file(&root, path.clone());
                    }
                }
                _ => choose(app, &row),
            }
        })
        .on_event_cont(listener::GainedPointerCapture, move |cx, token| {
            cx.start_drag(*token, DragConfig::default().threshold(PULL).track_targets(false), false);
        })
        .on_event_cont(listener::DragStart, move |_, drag| {
            let Some((row, ..)) = pulled.take() else { return };
            let Some(path) = row.path() else { return };
            let chosen = tree.chosen_entries(app);
            let paths = if chosen.contains(path) { chosen } else { vec![path.clone()] };
            let state = &drag.current_state;
            app.drag_to(Held::Files(paths.into()), in_window(state.logical_point()), state.modifiers);
        })
        .on_event_cont(listener::DragMove, move |_, drag| {
            // It can have been cancelled since.
            if let Some(held) = app.drag.get_untracked().map(|drag| drag.held) {
                let state = &drag.current_state;
                app.drag_to(held, in_window(state.logical_point()), state.modifiers);
            }
        })
        .on_event_cont(listener::DragEnd, move |_, _| app.drop_held())
        .on_event_cont(listener::DragCancel, move |_, _| app.cancel_drag())
        .accessible_role(Role::Tree)
        .accessible_label("Folders")
        .style(|s| {
            s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).padding_horiz(6.0).keyboard_navigable()
        });
    let new_file = move || {
        if let Some((root, folder)) = app.folder_in_use() {
            app.begin_new(&root, folder, Kind::File);
        }
    };
    let header = Stack::horizontal();
    let header_id = header.view_id();
    let more = move || {
        let place = header_id.visual_rect();
        app.open_menu(tree_menu(app, Point::new(place.x1 - 36.0, place.y1)));
    };
    let header = header
        .children((
            Label::new("Folders").style(|s| s.apply(semibold()).flex_grow(1.0)),
            icon_button(app, || icons::SEARCH, || "Search in all folders (Ctrl+Shift+F)", move || app.search.open(app)),
            icon_button(app, || icons::BRANCH, || "Source Control (Ctrl+Shift+G)", move || app.source.open(app, None)),
            icon_button(app, || icons::FILE_ADD, || "New file", new_file),
            icon_button(app, || icons::FOLDER_ADD, || "Add a folder", move || app.choose_folder()),
            icon_button(app, || icons::MORE, || "More", more),
        ))
        .style(|s| {
            s.width_full().height(theme::STRIP).flex_shrink(0.0).items_center().padding_left(16.0).padding_right(6.0)
        });
    Stack::vertical().children((header, list, trust_question(app))).style(move |s| {
        s.size_full().min_width(0.0).apply_if(app.search.is_open.get() || app.source.is_open.get(), |s| s.hide())
    })
}

/// Where a name is typed. Enter gives it, and so does going on with something else.
fn naming_view(app: App, naming: Rc<Naming>) -> impl IntoView {
    let (kind, text) = (naming.kind, naming.text);
    let input = TextInput::new(text);
    let view = input.view_id();
    let (typed, pressed_in, left) = (naming.clone(), naming.clone(), naming.clone());
    Effect::new(move |before: Option<String>| {
        let now = text.get();
        if before.is_some_and(|before| before != now) {
            let problem = if now.is_empty() { None } else { app.tree.problem_with(&typed, &now) };
            if typed.problem.with_untracked(|shown| *shown != problem) {
                typed.problem.set(problem);
            }
        }
        now
    });
    // It has its place in the window only then.
    Timer::next_frame(move || {
        if view.is_valid() {
            view.request_focus();
        }
    });
    // Everything up to the extension is selected, as that is what is changed mostly.
    let select = move || {
        if naming.is_begun.replace(true) {
            return;
        }
        let name = naming.text.get_untracked();
        let extension = match Path::new(&name).extension() {
            Some(extension) if kind != Kind::Folder => extension.to_string_lossy().chars().count() + 1,
            _ => 0,
        };
        let press = |key: NamedKey| {
            let event = KeyboardEvent { key: Key::Named(key), modifiers: Modifiers::SHIFT, ..KeyboardEvent::default() };
            let target = RouteKind::Directed { target: view.element_id(), phases: Phases::TARGET };
            view.route_event(Event::Key(event.into()), target);
        };
        press(NamedKey::End);
        (0..extension).for_each(|_| press(NamedKey::ArrowLeft));
    };
    let input = input
        .on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, pressed| {
                match pressed.event.key {
                    Key::Named(NamedKey::Enter) => app.finish_naming(&pressed_in, false),
                    Key::Named(NamedKey::Escape) => app.end_naming(true),
                    _ => return EventPropagation::Continue,
                }
                EventPropagation::Stop
            },
        )
        .on_event_cont(listener::FocusGained, move |_, _| select())
        .on_event_cont(listener::FocusLost, move |_, _| app.finish_naming(&left, true))
        .accessible_label("Name")
        .style(move |s| {
            let c = app.colors();
            s.apply(theme::input(c)).height(24.0).padding_horiz(5.0).border_radius(5.0).flex_grow(1.0).min_width(40.0)
        });
    let sign = match kind {
        Kind::Folder => icon(app, || icons::FOLDER, 16.0, |c| c.muted).into_any(),
        Kind::Link => icon(app, || icons::LINK, 16.0, |c| c.muted).into_any(),
        Kind::File => theme::file_icon(app, move || text.get()).into_any(),
    };
    Stack::horizontal().children((sign, input)).style(|s| s.width_full().gap(6.0).items_center())
}

fn indent(depth: usize, has_arrow: bool) -> f64 {
    4.0 + INDENT * depth as f64 + if has_arrow { 0.0 } else { ARROW }
}

fn row_view(app: App, row: Row) -> Box<dyn View> {
    if let Item::Naming(id) = row.item {
        let naming = app.tree.naming.get_untracked().filter(|naming| naming.id == id);
        let input = naming.map(|naming| naming_view(app, naming));
        let indent = indent(row.depth, false);
        return Stack::horizontal()
            .children(input.into_iter().collect::<Vec<_>>())
            .style(move |s| s.width_full().height(ROW).padding_left(indent).padding_right(4.0).items_center())
            .into_any();
    }
    if let Item::Problem(problem) = &row.item {
        let indent = indent(row.depth, false) + 22.0;
        let told = problem.clone();
        let label = Label::new(problem.clone())
            .style(move |s| s.apply(shortened()).font_size(12.0).color(app.colors().warning));
        let line = Stack::horizontal()
            .children(label)
            .style(move |s| s.width_full().height(ROW).padding_left(indent).padding_right(4.0).items_center());
        return theme::tip(line, move || told.clone()).style(|s| s.width_full()).into_any();
    }
    entry_view(app, row).into_any()
}

fn entry_view(app: App, row: Row) -> impl IntoView {
    let name = match &row.item {
        Item::Root { path, .. } => disk::name(path),
        Item::Entry(entry) => entry.name.clone(),
        Item::Note(_, text) | Item::Problem(text) => text.clone(),
        Item::Naming(_) => String::new(),
    };
    let kind = match &row.item {
        Item::Root { .. } => Some(Kind::Folder),
        Item::Entry(entry) => Some(entry.kind),
        _ => None,
    };
    let mut parts: Vec<Box<dyn View>> = Vec::new();
    let has_arrow = kind == Some(Kind::Folder);
    if has_arrow {
        let arrow = if row.is_open { icons::DOWN } else { icons::RIGHT };
        parts.push(icon(app, move || arrow, 14.0, |c| c.subtle).style(|s| s.margin_right(-2.0)).into_any());
    }
    let of_folder = if row.is_open { icons::FOLDER_OPEN } else { icons::FOLDER };
    match kind {
        Some(Kind::File) => {
            let name = name.clone();
            parts.push(theme::file_icon(app, move || name.clone()).into_any());
        }
        Some(Kind::Folder) => parts.push(icon(app, move || of_folder, 16.0, |c| c.muted).into_any()),
        Some(Kind::Link) => parts.push(icon(app, || icons::LINK, 16.0, |c| c.muted).into_any()),
        None => {}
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
    if let Some(path) = row.path().filter(|_| !is_root) {
        parts.push(mark(app, path.clone()).into_any());
    }
    let indent = indent(row.depth, has_arrow);
    let tip = row.path().map(|path| disk::shown(path)).unwrap_or_else(|| name.clone());
    // The file in front is marked, and apart from it the row that the keys act on. Several
    // that are chosen are all marked.
    let (path, at, own, taken) = (row.path().cloned(), row.path().cloned(), row.path().cloned(), row.path().cloned());
    let is_front = Memo::new(move |_| path.is_some() && app.active_file().map(|file| file.path.get()) == path);
    let has_keys = Memo::new(move |_| {
        app.tree.has_keyboard.get() && at.is_some() && app.tree.selected.with(|selected| *selected == at)
    });
    let is_one_of_many = Memo::new(move |_| {
        own.as_ref().is_some_and(|own| app.tree.chosen.with(|chosen| chosen.len() > 1 && chosen.contains(own)))
    });
    let is_cut = Memo::new(move |_| taken.as_ref().is_some_and(|own| app.tree.cut.with(|(cut, _)| cut.contains(own))));
    let line = Stack::horizontal().children(parts);
    let id = line.view_id();
    let clicked = row.clone();
    let line = line
        // The list takes the clicks on everything that can be pulled.
        .on_event_cont(listener::Click, move |_, _| {
            if is_root {
                choose(app, &clicked);
            }
        })
        .on_event_cont(listener::PointerDown, move |_, press| {
            if press.button == Some(PointerButton::Secondary) {
                let at = id.visual_rect_no_clip().origin() + press.state.logical_point().to_vec2();
                if let Some(path) = row.path()
                    && !app.tree.chosen.with_untracked(|chosen| chosen.contains(path))
                {
                    app.tree.go_to(path.clone());
                }
                if let Some(menu) = row_menu(app, &row, at) {
                    app.open_menu(menu);
                }
            }
        })
        .accessible_role(Role::TreeItem)
        .semantics(move |node| {
            node.set_label(name.clone());
            node.set_selected(is_front.get() || is_one_of_many.get());
        })
        .style(move |s| {
            let c = app.colors();
            let fill = match (is_one_of_many.get(), is_front.get()) {
                (true, _) => Some(c.selection),
                (_, true) => Some(c.selected),
                _ => None,
            };
            s.width_full()
                .height(ROW)
                .padding_left(indent)
                .padding_right(8.0)
                .gap(6.0)
                .items_center()
                .border(1.0)
                .border_radius(7.0)
                .border_color(if has_keys.get() { c.focus } else { Color::TRANSPARENT })
                .color(if is_quiet || is_cut.get() { c.subtle } else { c.text })
                .hover(|s| s.background(c.hover))
                .apply_opt(fill, |s, fill| s.background(fill).hover(|s| s.background(fill)))
        });
    theme::tip(line, move || tip.clone()).style(|s| s.width_full())
}

/// What Git says about a file, at the end of its row. A folder only tells that there is
/// something in it.
fn mark(app: App, path: PathBuf) -> impl IntoView {
    let mark = Memo::new(move |_| app.repos.mark(&path));
    let letter = move || match mark.get() {
        Some(Some(what)) => what.letter(),
        Some(None) => "•",
        None => "",
    };
    Label::new(letter).style(move |s| {
        let c = app.colors();
        let color = mark.get().flatten().map_or(c.subtle, |what| c.change(what));
        let s = s.margin_left(floem::unit::Auto).flex_shrink(0.0).font_size(12.0).apply(semibold()).color(color);
        s.apply_if(mark.with(Option::is_none), |s| s.hide())
    })
}

/// A word beside a name.
fn aside(app: App, text: impl Into<String>) -> impl IntoView {
    Label::new(text.into()).style(move |s| s.apply(shortened()).font_size(12.0).color(app.colors().subtle))
}

const TERMINAL_HERE: &str = "Open Terminal Here";
const REVEAL: &str = "Reveal in File Explorer";

/// What can be done with what a row stands for, or with all that is chosen if that is more.
fn row_menu(app: App, row: &Row, at: Point) -> Option<Menu> {
    let path = row.path()?.clone();
    let root = app.root_of(&path)?;
    if root.path == path {
        return Some(root_menu(app, &root, at));
    }
    let chosen = chosen_rows(app);
    if chosen.len() > 1 && chosen.contains(&path) {
        let (whole, relative) = (chosen.clone(), chosen);
        return Some(
            Menu::new(at)
                .item("Cut", "Ctrl+X", move || app.take(How::Move))
                .item("Copy", "Ctrl+C", move || app.take(How::Copy))
                .rule()
                .item("Copy Paths", "Shift+Alt+C", move || app.copy_paths(&whole, false))
                .item("Copy Relative Paths", "", move || app.copy_paths(&relative, true))
                .rule()
                .item("Delete", "Del", move || app.delete_chosen()),
        );
    }
    let is_folder = matches!(&row.item, Item::Entry(entry) if entry.kind == Kind::Folder);
    // A terminal starts in the folder itself, or in the one that a file is in.
    let folder = row.folder()?;
    let mut menu = Menu::new(at);
    if is_folder {
        menu = new_items(app, menu, &root, &folder).rule();
    }
    let (started, shown, whole, relative) = (root.clone(), path.clone(), path.clone(), path.clone());
    let inside = folder.clone();
    menu = menu
        .item(TERMINAL_HERE, "", move || app.open_terminal_here(&started, inside.clone()))
        .item(REVEAL, "Shift+Alt+R", move || app.reveal_in_system(shown.clone()))
        .rule()
        .item("Cut", "Ctrl+X", move || app.take(How::Move))
        .item("Copy", "Ctrl+C", move || app.take(How::Copy));
    if is_folder {
        menu = paste_item(app, menu, &root, &folder);
    }
    if let Some((repo, name, between)) = Effect::untrack(|| app.change_of(&path)) {
        menu = menu.rule().item("Show Changes", "", move || app.show_change(&repo, name.clone(), between, true, false));
    }
    Some(
        menu.rule()
            .item("Copy Path", "Shift+Alt+C", move || app.copy_paths(std::slice::from_ref(&whole), false))
            .item("Copy Relative Path", "", move || app.copy_paths(std::slice::from_ref(&relative), true))
            .rule()
            .item("Rename", "F2", move || app.begin_rename(&path))
            .item("Delete", "Del", move || app.delete_chosen()),
    )
}

fn new_items(app: App, menu: Menu, root: &Rc<Root>, folder: &Path) -> Menu {
    let new = |kind: Kind| {
        let (root, folder) = (root.clone(), folder.to_owned());
        move || app.begin_new(&root, folder.clone(), kind)
    };
    menu.item("New File", "", new(Kind::File)).item("New Folder", "", new(Kind::Folder))
}

/// Only while there is something to paste.
fn paste_item(app: App, menu: Menu, root: &Rc<Root>, folder: &Path) -> Menu {
    if !clip::has_files() {
        return menu;
    }
    let (root, folder) = (root.clone(), folder.to_owned());
    menu.item("Paste", "Ctrl+V", move || app.paste(&root, folder.clone()))
}

/// What concerns all of the tree, and what is new in the folder that is in use.
fn tree_menu(app: App, at: Point) -> Menu {
    let mut menu = Menu::new(at);
    if let Some((root, folder)) = app.folder_in_use() {
        menu = paste_item(app, new_items(app, menu, &root, &folder), &root, &folder).rule();
    }
    if app.active_file_untracked().is_some() {
        menu = menu.item("Reveal Active File", "", move || app.reveal_active());
    }
    menu.item("Go to File…", "Ctrl+P", move || app.quick.open(app))
        .item("Search…", "Ctrl+Shift+F", move || app.search.open(app))
        .rule()
        .item("Collapse All", "", move || app.tree.collapse_all(app))
        .item("Refresh", "F5", move || app.look_again())
        .rule()
        .item("Add Folder…", "", move || app.choose_folder())
}

fn root_menu(app: App, root: &Rc<Root>, at: Point) -> Menu {
    let (started, decided, refreshed, id) = (root.clone(), root.clone(), root.clone(), root.id);
    let (shown, whole) = (root.path.clone(), root.path.clone());
    let is_trusted = root.trust.get_untracked() == Some(true);
    let menu = new_items(app, Menu::new(at), root, &root.path)
        .rule()
        .item(TERMINAL_HERE, "", move || app.open_terminal_here(&started, started.path.clone()))
        .item(REVEAL, "Shift+Alt+R", move || app.reveal_in_system(shown.clone()))
        .rule();
    paste_item(app, menu, root, &root.path)
        .item("Copy Path", "Shift+Alt+C", move || app.copy_paths(std::slice::from_ref(&whole), false))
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
