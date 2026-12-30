//! Holding files of the tree, or files from another program. Where they would go is worked
//! out from the place of the pointer alone, and is what a drop does.

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use floem::kurbo::{Point, Rect};
use floem::prelude::*;

use crate::app::{App, background};
use crate::disk::{self, Kind};
use crate::explorer::{ROW, Spot};
use crate::files::How;
use crate::layout::Target;

/// How often the tree is moved on while something is held at its edge.
const TICK: Duration = Duration::from_millis(40);
/// A folder opens after the pointer has been on it for so many of these.
const PATIENCE: u32 = 17;

#[derive(Clone, PartialEq)]
pub enum Held {
    Files(Rc<[PathBuf]>),
    /// They belong to another program, such as File Explorer.
    Visitors(Rc<[PathBuf]>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum To {
    /// Into a group of tabs, or beside one.
    Work(Target),
    Folder(PathBuf, How),
    /// Into the window, as folders of their own.
    Window,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Aim {
    pub to: To,
    /// What shows that in the window.
    pub place: Rect,
}

#[derive(Clone, PartialEq)]
pub struct Drag {
    pub held: Held,
    /// The pointer, in the window.
    pub at: Point,
    keys: Modifiers,
    pub aim: Option<Aim>,
}

/// What files from another program are. The disk is asked for it while they are held.
#[derive(Clone, PartialEq)]
pub enum Visitors {
    Unknown,
    Folders,
    /// Files that are in the open folders, by their resolved paths.
    Ours(Rc<[PathBuf]>),
    Others,
}

impl App {
    /// They are held at this point of the window.
    pub fn drag_to(self, held: Held, at: Point, keys: Modifiers) {
        let is_first = self.drag.with_untracked(Option::is_none);
        let aim = match &held {
            Held::Files(paths) => self.aim_at_tree(paths, false, at, keys).or_else(|| {
                let is_file = |path: &PathBuf| self.tree.entry(path).is_some_and(|entry| entry.kind == Kind::File);
                if paths.iter().all(is_file) { self.aim_at_work(at) } else { None }
            }),
            Held::Visitors(paths) => {
                self.aim_at_tree(paths, true, at, keys).or_else(|| match self.visitors.get_untracked() {
                    Visitors::Folders if self.is_over_work(at) => {
                        Some(Aim { to: To::Window, place: self.work.get_untracked()?.visual_rect_no_clip() })
                    }
                    Visitors::Ours(_) => self.aim_at_work(at),
                    _ => None,
                })
            }
        };
        self.drag.set(Some(Drag { held, at, keys, aim }));
        if is_first {
            self.drag_on(None);
        }
    }

    /// The keys that are down have changed, and with them what a drop would do.
    pub fn drag_with(self, keys: Modifiers) {
        if let Some(drag) = self.drag.get_untracked().filter(|drag| drag.keys != keys) {
            self.drag_to(drag.held, drag.at, keys);
        }
    }

    fn is_over_work(self, at: Point) -> bool {
        self.work.get_untracked().is_some_and(|work| work.visual_rect_no_clip().contains(at))
    }

    fn aim_at_tree(self, paths: &[PathBuf], are_visitors: bool, at: Point, keys: Modifiers) -> Option<Aim> {
        let (folder, place) = match self.tree.spot(at)? {
            Spot::Folder { path, place, .. } => (path, place),
            Spot::Below => {
                let place = self.tree.place()?.inset(-2.0);
                if are_visitors && self.visitors.get_untracked() == Visitors::Folders {
                    return Some(Aim { to: To::Window, place });
                }
                // With several roots it is not clear which one is meant.
                let roots = self.roots.get_untracked();
                if let [only] = &roots[..] { (only.path.clone(), place) } else { return None }
            }
        };
        let how = if are_visitors {
            How::Copy
        } else {
            let root = self.root_of(&folder)?;
            let stays = paths.iter().all(|path| path.starts_with(&root.path));
            match (stays, keys.ctrl(), keys.shift()) {
                (_, true, _) => How::Copy,
                (_, _, true) | (true, ..) => How::Move,
                _ => How::Copy,
            }
        };
        let is_inside = paths.iter().any(|path| folder.starts_with(path));
        let is_there = how == How::Move && paths.iter().all(|path| path.parent() == Some(&folder));
        (!is_inside && !is_there).then_some(Aim { to: To::Folder(folder, how), place })
    }

    fn aim_at_work(self, at: Point) -> Option<Aim> {
        self.aim(None, at).map(|(target, place)| Aim { to: To::Work(target), place })
    }

    /// As long as files are held: at the edge of the tree it goes on, and a closed folder
    /// opens when the pointer stays on it. `waited` is on which one it is, and for how long.
    fn drag_on(self, waited: Option<(PathBuf, u32)>) {
        Timer::after(TICK, move || {
            // The window can be gone by then.
            let Some(drag) = self.drag.try_get_untracked().flatten() else { return };
            if let Some(place) = self.tree.place().filter(|place| place.contains(drag.at)) {
                let near = ROW.min(place.height() / 4.0);
                let down = match drag.at.y {
                    y if y < place.y0 + near => -8.0,
                    y if y > place.y1 - near => 8.0,
                    _ => 0.0,
                };
                if down != 0.0 {
                    self.tree.scroll_by(down);
                    // The rows are at their new places only after this turn of the loop.
                    Timer::after(Duration::ZERO, move || self.look_under(waited));
                    return;
                }
            }
            self.look_under(waited);
        });
    }

    /// Open a closed folder that the pointer waits over, and go on from there.
    fn look_under(self, waited: Option<(PathBuf, u32)>) {
        let Some(drag) = self.drag.try_get_untracked().flatten() else { return };
        let closed = match self.tree.spot(drag.at) {
            Some(Spot::Folder { path, is_closed: true, .. }) => Some(path),
            _ => None,
        };
        let waited = match (closed, waited) {
            (Some(path), Some((same, count))) if path == same => {
                if count == PATIENCE
                    && let Some(root) = self.root_of(&path)
                {
                    self.tree.read(&root, vec![path.clone()]);
                }
                Some((path, count + 1))
            }
            (closed, _) => closed.map(|path| (path, 0)),
        };
        // Other rows can be at the pointer now.
        self.drag_to(drag.held, drag.at, drag.keys);
        self.drag_on(waited);
    }

    pub fn drop_held(self) {
        let Some(drag) = self.drag.get_untracked() else { return };
        self.drag.set(None);
        let visitors = self.visitors.get_untracked();
        match (drag.aim.map(|aim| aim.to), drag.held) {
            (Some(To::Work(target)), Held::Files(paths)) => self.open_files_at(paths.to_vec(), target),
            (Some(To::Work(target)), Held::Visitors(_)) => {
                if let Visitors::Ours(paths) = visitors {
                    self.open_files_at(paths.to_vec(), target);
                }
            }
            (Some(To::Folder(folder, how)), Held::Files(paths) | Held::Visitors(paths)) => {
                if let Some(root) = self.root_of(&folder) {
                    self.bring(paths.to_vec(), &root, folder, how, || ());
                }
            }
            (Some(To::Window), Held::Files(paths) | Held::Visitors(paths)) => self.open_folders(paths.to_vec()),
            (None, Held::Visitors(_)) if self.is_over_work(drag.at) && visitors == Visitors::Others => {
                let why = "A file opens here if it is in one of the folders of this window. Drop its folder here to add that.";
                self.notice.set(Some(why.into()));
            }
            _ => self.return_keyboard(),
        }
    }

    pub fn cancel_drag(self) {
        if self.drag.get_untracked().is_some() {
            self.drag.set(None);
            self.return_keyboard();
        }
    }

    /// What another program held is not over this window any more.
    pub fn cancel_visit(self) {
        if self.drag.with_untracked(|drag| drag.as_ref().is_some_and(|drag| matches!(drag.held, Held::Visitors(_)))) {
            self.drag.set(None);
        }
    }

    /// Another program brings files over this window.
    pub fn receive(self, paths: Rc<[PathBuf]>, at: Point) {
        let is_covered = self.question.with_untracked(Option::is_some) || self.menu.with_untracked(Option::is_some);
        if is_covered || paths.is_empty() {
            return;
        }
        self.visitors.set(Visitors::Unknown);
        let (asked, roots) = (
            paths.to_vec(),
            self.roots.with_untracked(|roots| roots.iter().map(|root| root.path.clone()).collect::<Vec<_>>()),
        );
        let work = move || {
            if asked.iter().all(|path| path.is_dir()) {
                return None;
            }
            let own = |path: &PathBuf| {
                let path = fs::canonicalize(path).ok().filter(|path| path.is_file())?;
                roots.iter().any(|root| path.starts_with(root)).then_some(path)
            };
            Some(asked.iter().map(own).collect::<Option<Vec<_>>>())
        };
        let held = Held::Visitors(paths);
        self.drag_to(held.clone(), at, Modifiers::empty());
        background(self.scope, work, move |found| {
            let Some(drag) = self.drag.get_untracked().filter(|drag| drag.held == held) else { return };
            self.visitors.set(match found {
                None => Visitors::Folders,
                Some(Some(ours)) => Visitors::Ours(ours.into()),
                Some(None) => Visitors::Others,
            });
            self.drag_to(drag.held, drag.at, drag.keys);
        });
    }

    /// What a drop would do, in words.
    pub fn drag_says(self, drag: &Drag) -> String {
        let (Held::Files(paths) | Held::Visitors(paths)) = &drag.held;
        match drag.aim.as_ref().map(|aim| &aim.to) {
            None => String::new(),
            Some(To::Work(_)) => "Open here".into(),
            Some(To::Window) => "Add to this window".into(),
            Some(To::Folder(folder, how)) => {
                let what = if *how == How::Copy { "Copy" } else { "Move" };
                let from = paths.first().and_then(|path| self.root_of(path));
                let other = from.filter(|from| self.root_of(folder).is_some_and(|to| to.id != from.id));
                let from = other.map(|from| format!(" from {}", self.root_name(&from))).unwrap_or_default();
                format!("{what}{from} to {}", self.place_name(folder))
            }
        }
    }
}

/// What is held, in a few words.
pub fn name_of(paths: &[PathBuf]) -> String {
    match paths {
        [path] => disk::name(path),
        _ => format!("{} items", paths.len()),
    }
}
