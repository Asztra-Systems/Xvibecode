//! What the window holds, and everything that can be done to it.

use std::cell::Cell;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use floem::ViewId;
use floem::kurbo::{Point, Size};
use floem::prelude::*;
use floem::reactive::ExtSendTrigger;
use floem::settle::PendingWork;
use floem::window::Theme;
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};
use rfd::FileDialog;
pub use xvc_core::next_id;
use xvc_core::{Dock, Layout, Move, Rules, Side, Target, set_palette};

use crate::arrange::Job;
use crate::diff::Diff;
use crate::disk::{self, Trouble};
use crate::drafts::Drafts;
use crate::drag::{Drag, Visitors};
use crate::editor::OpenFile;
use crate::explorer::Tree;
use crate::frame::Menu;
use crate::prefs::{Prefs, Workspace};
use crate::quick::Quick;
use crate::recovery::{self, Protection};
use crate::repos::Repos;
use crate::search::Search;
use crate::source::Source;
use crate::store::Left;
use crate::terminal::{Shell, State, Terminal, shells};
use crate::theme::{self, Accent, Colors, Weight};
use crate::watch::Watch;

/// A group of tabs has room for a tab and a few lines below it.
const RULES: Rules = Rules { least: Size::new(180.0, 120.0), has_bottom: true };

/// Run `work` on a thread of its own and `done` with the result on this one.
/// If `scope` has ended by then, the result is dropped.
pub fn background<T: Send + 'static>(
    scope: Scope,
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    let send = scope.create_sender(done);
    // A test can wait for this to end.
    let pending = PendingWork::current().guard("background work");
    std::thread::spawn(move || {
        send(work());
        drop(pending);
    });
}

/// Names a root or a file for as long as the window has it. A folder that is
/// removed and added again gets another one.
pub type Id = u64;

/// A match in a file, as it was when it was found.
pub struct Place {
    pub line: usize,
    pub start: usize,
    pub wanted: String,
}

/// A folder the user opened.
pub struct Root {
    pub id: Id,
    /// Resolved. It is what the folder is known by, here and in the preferences.
    pub path: PathBuf,
    /// Nothing until the user decides, which is as restricted as a no.
    pub trust: RwSignal<Option<bool>>,
    /// Ends when the folder is removed from the window.
    pub scope: Scope,
}

/// What a tab shows. It only points to it, so moving a tab changes nothing else.
#[derive(Clone)]
pub enum Tab {
    File(Rc<OpenFile>),
    Terminal(Rc<Terminal>),
    Diff(Rc<Diff>),
}

impl Tab {
    pub fn id(&self) -> Id {
        match self {
            Self::File(file) => file.id,
            Self::Terminal(terminal) => terminal.id,
            Self::Diff(diff) => diff.id,
        }
    }

    fn root(&self) -> Id {
        match self {
            Self::File(file) => file.root.get_untracked(),
            Self::Terminal(terminal) => terminal.root,
            Self::Diff(diff) => diff.repo.root.id,
        }
    }

    pub fn file(self) -> Option<Rc<OpenFile>> {
        if let Self::File(file) = self { Some(file) } else { None }
    }

    pub fn diff(self) -> Option<Rc<Diff>> {
        if let Self::Diff(diff) = self { Some(diff) } else { None }
    }

    pub fn terminal(self) -> Option<Rc<Terminal>> {
        if let Self::Terminal(terminal) = self { Some(terminal) } else { None }
    }

    fn focus(&self) {
        match self {
            Self::File(file) => file.focus(),
            Self::Terminal(terminal) => terminal.focus(),
            Self::Diff(diff) => diff.focus(),
        }
    }
}

/// What is being closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closing {
    Tab(Id),
    Root(Id),
    /// Those in a folder that is not trusted any more.
    Terminals(Id),
    Window,
}

/// Where a shell starts, and which one.
#[derive(Clone)]
pub struct Launch {
    pub root: Rc<Root>,
    pub folder: PathBuf,
    pub shell: &'static Shell,
    pub shown: Shown,
}

#[derive(Clone)]
pub enum Shown {
    /// Beside the terminal that is in use, or else at the bottom.
    Nearby,
    In(Target),
    /// In the terminal that waits for it.
    Here(Rc<Terminal>),
}

#[derive(Clone)]
pub enum Question {
    /// Files that would lose their edits, and shells that would end.
    Close(Loss),
    /// A shell in a folder that is not trusted.
    Trust(Launch),
    /// Several lines for a shell that would run each of them at once.
    Paste(Rc<Terminal>, String),
    Ask(Ask),
}

/// What goes when something is closed, as it was when it was asked about. An answer counts for this and for nothing that
/// came later.
#[derive(Clone)]
pub struct Loss {
    /// Each question has another one, so that what an earlier one began cannot answer this one.
    request: Id,
    pub closing: Closing,
    pub files: Vec<Rc<OpenFile>>,
    /// Of each file.
    revisions: Vec<u64>,
    pub terminals: Vec<Rc<Terminal>>,
}

impl Loss {
    fn is_nothing(&self) -> bool {
        self.files.is_empty() && self.terminals.is_empty()
    }

    fn has_terminals_of(&self, other: &Self) -> bool {
        other.terminals.iter().all(|terminal| self.terminals.iter().any(|own| own.id == terminal.id))
    }

    /// Whether all of the other one was named here, just as it is.
    fn has_all_of(&self, other: &Self) -> bool {
        let named =
            |loss: &Self| loss.files.iter().map(|file| file.id).zip(loss.revisions.iter().copied()).collect::<Vec<_>>();
        let own = named(self);
        named(other).iter().all(|file| own.contains(file)) && self.has_terminals_of(other)
    }
}

/// Told how a copy went.
pub type OnWritten = Box<dyn FnOnce(Result<(), Trouble>)>;

/// A button of a question, and what it does.
pub type Choice = (String, Weight, Rc<dyn Fn()>);

/// A question about files. Each answer does something, and to cancel does nothing.
#[derive(Clone)]
pub struct Ask {
    pub what: String,
    pub details: String,
    /// Someone who types on must not have agreed with that.
    pub is_careful: bool,
    pub choices: Vec<Choice>,
}

/// This window, for a dialog that belongs to it.
struct Owner<'a>(WindowHandle<'a>);

impl HasWindowHandle for Owner<'_> {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(self.0)
    }
}

impl HasDisplayHandle for Owner<'_> {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

/// All of it is signals, so it is handed around by copying.
#[derive(Clone, Copy)]
pub struct App {
    window: Window,
    pub scope: Scope,
    pub prefs: RwSignal<Prefs>,
    pub theme: RwSignal<Theme>,
    pub accent: RwSignal<&'static Accent>,
    pub roots: RwSignal<Vec<Rc<Root>>>,
    pub tree: Tree,
    /// Everything that is open. Where it is shown is up to the dock.
    pub tabs: RwSignal<Vec<Tab>>,
    dock: Dock,
    /// The file that was in use last and can be seen.
    active: Memo<Option<Id>>,
    /// Files that are held.
    pub drag: RwSignal<Option<Drag>>,
    /// What another program holds over this window, as far as it is known yet.
    pub visitors: RwSignal<Visitors>,
    /// How the workspace was written down last, and whether that is about to be done.
    record: RwSignal<Option<Workspace>>,
    is_record_due: RwSignal<bool>,
    /// Counts the files asked for, so that only the last one comes to the front.
    asked: RwSignal<u64>,
    /// What was looked for last.
    pub wanted: RwSignal<String>,
    pub notice: RwSignal<Option<String>>,
    /// Keeps what is unsaved, for the case that the program ends without asking.
    pub drafts: RwSignal<Rc<Drafts>>,
    pub protection: RwSignal<Protection>,
    /// Unsaved text of windows that ended so, which nobody has decided about yet.
    pub left: RwSignal<Vec<Arc<Left>>>,
    /// What is being done to files right now.
    pub jobs: RwSignal<Vec<Rc<Job>>>,
    pub watch: RwSignal<Option<Rc<Watch>>>,
    pub quick: Quick,
    pub search: Search,
    pub repos: Repos,
    pub source: Source,
    /// A root whose trust is asked about again.
    pub asking: RwSignal<Option<Id>>,
    pub question: RwSignal<Option<Question>>,
    pub menu: RwSignal<Option<Menu>>,
    pub sidebar: RwSignal<bool>,
    pub maximized: RwSignal<bool>,
    /// What had the keyboard last, to give it back.
    pub keyboard: RwSignal<Option<ViewId>>,
}

impl Deref for App {
    type Target = Dock;

    fn deref(&self) -> &Dock {
        &self.dock
    }
}

impl App {
    pub fn new(window: Window, prefs: Prefs) -> Self {
        let scope = Scope::current();
        let theme = prefs.theme().or(window.theme()).unwrap_or(Theme::Light);
        let (tabs, dock) = (RwSignal::new(Vec::<Tab>::new()), Dock::new(scope, RULES));
        let is_file = move |id| tabs.with(|tabs| tabs.iter().any(|tab| tab.id() == id && matches!(tab, Tab::File(_))));
        let changed = ExtSendTrigger::new();
        let drafts = recovery::drafts_of(&prefs, changed);
        let app = Self {
            window,
            scope,
            accent: RwSignal::new(prefs.accent()),
            protection: RwSignal::new(Protection::of(&drafts)),
            drafts: RwSignal::new(drafts),
            left: RwSignal::new(Vec::new()),
            prefs: RwSignal::new(prefs),
            theme: RwSignal::new(theme),
            roots: RwSignal::new(Vec::new()),
            tree: Tree::new(),
            tabs,
            dock,
            active: Memo::new(move |_| dock.last_seen(is_file)),
            drag: RwSignal::new(None),
            visitors: RwSignal::new(Visitors::Unknown),
            record: RwSignal::new(None),
            is_record_due: RwSignal::new(false),
            asked: RwSignal::new(0),
            wanted: RwSignal::new(String::new()),
            notice: RwSignal::new(None),
            jobs: RwSignal::new(Vec::new()),
            watch: RwSignal::new(None),
            quick: Quick::new(),
            search: Search::new(),
            repos: Repos::new(),
            source: Source::new(),
            asking: RwSignal::new(None),
            question: RwSignal::new(None),
            menu: RwSignal::new(None),
            sidebar: RwSignal::new(true),
            maximized: RwSignal::new(false),
            keyboard: RwSignal::new(None),
        };
        app.show_colors(theme, app.accent.get_untracked());
        app.follow_workspace();
        app.follow_unsaved(changed);
        app.follow_trust();
        app
    }

    /// Give the keyboard back to what had it last. What has come up over that keeps it.
    pub fn return_keyboard(self) {
        if let Some(view) = self.keyboard.get_untracked().filter(|view| !self.is_covered() && view.is_valid()) {
            view.request_focus();
        }
    }

    /// Whether something lies over the window, which has the keyboard then.
    pub fn is_covered(self) -> bool {
        self.question.with_untracked(Option::is_some)
            || self.menu.with_untracked(Option::is_some)
            || self.quick.is_open.get_untracked()
    }

    /// Ask something. It takes the place of what is over the window, which would have no keyboard afterwards.
    pub fn bring_up(self, question: Question) {
        self.menu.set(None);
        self.quick.close();
        self.question.set(Some(question));
    }

    pub fn open_menu(self, menu: Menu) {
        self.menu.set(Some(menu));
    }

    pub fn close_menu(self) {
        self.menu.set(None);
        self.return_keyboard();
    }

    #[cfg(test)]
    pub fn window_view(self) -> ViewId {
        self.window.root_view().expect("an open window")
    }

    pub fn window_size(self) -> Size {
        self.window.root_view().map(|view| view.visual_rect().size()).unwrap_or_default()
    }

    #[cfg(windows)]
    pub fn with_window_handle(self, act: impl FnOnce(Self, WindowHandle)) {
        self.window.with_window_handle(|window| act(self, window));
    }

    /// Show one of the system's dialogs in front of this window, which waits for
    /// it. `ask` blocks its thread until there is an answer.
    fn ask_system(
        self,
        dialog: FileDialog,
        ask: impl FnOnce(FileDialog) -> Option<PathBuf> + Send + 'static,
        chosen: impl FnOnce(PathBuf) + 'static,
    ) {
        let owned = self.window.with_window_handle(|window| dialog.clone().set_parent(&Owner(window)));
        let dialog = owned.unwrap_or(dialog);
        background(
            self.scope,
            move || ask(dialog),
            |path| {
                if let Some(path) = path {
                    chosen(path);
                }
            },
        );
    }

    // Theme

    pub fn colors(self) -> &'static Colors {
        self.accent.get().colors(self.theme.get())
    }

    /// Everything that is open reads its colors anew, and stays as it is.
    pub fn show_colors(self, theme: Theme, accent: &'static Accent) {
        self.theme.set(theme);
        self.accent.set(accent);
        set_palette(&accent.colors(theme).palette);
        for terminal in self.terminals() {
            *terminal.shared.colors.lock().unwrap() = accent.colors(theme);
        }
    }

    pub fn switch_theme(self) {
        let theme = if self.theme.get_untracked() == Theme::Dark { Theme::Light } else { Theme::Dark };
        let accent = self.accent.get_untracked();
        self.show_colors(theme, accent);
        self.window.set_theme(Some(theme));
        self.remember_colors(|prefs| prefs.set_theme(theme, accent));
        self.return_keyboard();
    }

    pub fn choose_accent(self, accent: &'static Accent) {
        self.show_colors(self.theme.get_untracked(), accent);
        self.remember_colors(|prefs| prefs.set_accent(accent));
    }

    fn remember_colors(self, write: impl FnOnce(&Prefs) -> io::Result<()>) {
        if let Err(error) = self.prefs.with_untracked(write) {
            self.notice.set(Some(format!("The theme will not be remembered. {error}")));
        }
    }

    // Folders

    pub fn root(self, id: Id) -> Option<Rc<Root>> {
        self.roots.with(|roots| roots.iter().find(|root| root.id == id).cloned())
    }

    pub fn has_roots(self) -> bool {
        self.roots.with(|roots| !roots.is_empty())
    }

    pub fn choose_folder(self) {
        let dialog = FileDialog::new().set_title("Open Folder");
        self.ask_system(dialog, FileDialog::pick_folder, move |path| self.open_folders(vec![path]));
    }

    pub fn go_to_root(self, path: PathBuf) {
        self.sidebar.set(true);
        self.tree.go_to(path);
        self.tree.focus();
    }

    /// Showing the folders goes to them, and hiding them to the file.
    pub fn toggle_sidebar(self) {
        self.sidebar.update(|shown| *shown = !*shown);
        if self.sidebar.get_untracked() { self.tree.focus() } else { self.focus_work() }
    }

    /// Open folders in this order, beside those that are open.
    pub fn open_folders(self, paths: Vec<PathBuf>) {
        let prefs = self.prefs.get_untracked();
        background(self.scope, move || find_roots(&prefs, paths), move |found| self.add_roots(found));
    }

    pub fn add_roots(self, found: Vec<Found>) {
        for folder in found {
            match folder {
                Ok((path, trust)) => self.add_root(path, trust),
                Err(problem) => self.notice.set(Some(problem)),
            }
        }
    }

    fn add_root(self, path: PathBuf, trust: Option<bool>) {
        let roots = self.roots.get_untracked();
        if roots.iter().any(|root| root.path == path) {
            return self.go_to_root(path);
        }
        // A file has one root, whose trust counts for it.
        let overlapping = roots.iter().find(|root| root.path.starts_with(&path) || path.starts_with(&root.path));
        if let Some(other) = overlapping {
            let relation = if path.starts_with(&other.path) { "is inside" } else { "contains" };
            let (path, other) = (disk::shown(&path), disk::shown(&other.path));
            let problem = format!(
                "{path} was not added. It {relation} {other}, which is open, and a file can only belong to one folder."
            );
            return self.notice.set(Some(problem));
        }
        let scope = self.scope.create_child();
        let root = Rc::new(Root { id: next_id(), path, trust: scope.create_rw_signal(trust), scope });
        self.roots.update(|roots| roots.push(root.clone()));
        self.tree.read_after(&root, vec![root.path.clone()], self.begin_watch(root.path.clone()), move |watched| {
            if let Err(error) = watched {
                self.cannot_watch(&error);
            }
        });
        self.tree.go_to(root.path.clone());
        self.tree.focus();
    }

    pub fn decide_trust(self, root: &Root, trusted: bool) {
        if !trusted && self.is_git_at_work(Some(root.id)) {
            return self.return_keyboard();
        }
        self.asking.set(None);
        let kept = self.prefs.with_untracked(|prefs| prefs.set_trust(&root.path, trusted));
        // A trust that cannot be written down is not given.
        root.trust.set(Some(trusted && kept.is_ok()));
        if let Err(error) = kept {
            let name = disk::name(&root.path);
            self.notice.set(Some(format!("The decision about {name} could not be kept, so check it again. {error}")));
        }
        self.return_keyboard();
        // No new ones start from here on. Those that run are not confined by it.
        if root.trust.get_untracked() != Some(true) {
            self.close(Closing::Terminals(root.id));
        }
    }

    /// Read what is shown of every folder again, and look at the files in front.
    pub fn look_again(self) {
        self.tree.check_cut();
        self.watch_again();
        self.refresh_all();
        for root in self.roots.get_untracked() {
            self.tree.refresh(&root);
        }
        for id in self.layout.with_untracked(Layout::in_front) {
            if let Some(Tab::File(file)) = self.tab(id) {
                file.look_at_disk();
            }
        }
    }

    // Files

    pub fn active_file(self) -> Option<Rc<OpenFile>> {
        self.tab(self.active.get()?)?.file()
    }

    pub fn active_file_untracked(self) -> Option<Rc<OpenFile>> {
        self.tab(self.active.get_untracked()?)?.file()
    }

    fn opened(self, path: &Path) -> Option<Id> {
        let is_it = |tab: &&Tab| matches!(tab, Tab::File(file) if file.path.with_untracked(|own| own == path));
        self.tabs.with_untracked(|tabs| tabs.iter().find(is_it).map(Tab::id))
    }

    pub fn open_file(self, root: &Root, path: PathBuf) {
        self.open_with(root, path, true, None);
    }

    /// Open it, and go to a place in it.
    pub fn open_file_at(self, root: &Root, path: PathBuf, place: Place) {
        self.open_with(root, path, true, Some(place));
    }

    /// Open it, and leave the keyboard where it is.
    pub fn look_at_file(self, root: &Root, path: PathBuf) {
        self.open_with(root, path, false, None);
    }

    fn open_with(self, root: &Root, path: PathBuf, takes_keyboard: bool, place: Option<Place>) {
        self.asked.update(|asked| *asked += 1);
        let asked = self.asked.get_untracked();
        let show = move |id: Id| {
            if takes_keyboard {
                self.show(id)
            } else {
                self.bring_to_front(id)
            }
            // It may have got its view just now.
            if let (Some(file), Some(place)) = (self.tab(id).and_then(Tab::file), place) {
                Timer::next_frame(move || file.go_to(&place));
            }
        };
        if let Some(id) = self.opened(&path) {
            return show(id);
        }
        let (id, scope, from) = (root.id, root.scope, path.clone());
        background(
            scope,
            move || disk::load(&from),
            move |loaded| {
                // The scope of a folder that was removed just now has not ended yet.
                if self.roots.with_untracked(|roots| roots.iter().all(|root| root.id != id)) {
                    return;
                }
                let contents = match loaded {
                    Ok(contents) => contents,
                    Err(trouble) => return self.report(&path, "cannot be opened", &trouble),
                };
                let id = self.opened(&path).unwrap_or_else(|| {
                    let file = OpenFile::new(self.scope.create_child(), id, path, contents);
                    let id = file.id;
                    self.add_tab(Tab::File(file), self.place_for_file(), self.asked.get_untracked() == asked);
                    id
                });
                if self.asked.get_untracked() == asked {
                    show(id);
                }
            },
        );
    }

    /// Open all of these in one place, or move them there. The last one comes to the front.
    pub fn open_files_at(self, paths: Vec<PathBuf>, target: Target) {
        let new: Vec<_> = paths.iter().filter(|path| self.opened(path).is_none()).cloned().collect();
        let load = |path: PathBuf| (disk::load(&path), path);
        let work = move || new.into_iter().map(load).map(|(loaded, path)| (path, loaded)).collect::<HashMap<_, _>>();
        background(self.scope, work, move |mut loaded| {
            let (mut target, mut last) = (target, None);
            for path in paths {
                let id = match (self.opened(&path), loaded.remove(&path), self.root_of(&path)) {
                    (Some(id), ..) => {
                        self.dock.put(id, target);
                        id
                    }
                    (None, Some(Ok(contents)), Some(root)) => {
                        let file = OpenFile::new(self.scope.create_child(), root.id, path, contents);
                        let id = file.id;
                        self.add_tab(Tab::File(file), target, true);
                        id
                    }
                    (None, Some(Err(trouble)), _) => {
                        self.report(&path, "cannot be opened", &trouble);
                        continue;
                    }
                    _ => continue,
                };
                last = Some(id);
                // The others go where the first one went, also if that is a new group.
                if let Some(key) = self.layout.with_untracked(|layout| layout.group_of(id).map(|group| group.key)) {
                    target = Target::In(key, usize::MAX);
                }
            }
            if let Some(last) = last {
                self.show(last);
            }
        });
    }

    fn report(self, path: &std::path::Path, what: &str, trouble: &Trouble) {
        let why = match trouble {
            Trouble::Changed => "It changed on disk.",
            Trouble::Missing => "It is not there any more.",
            Trouble::Failed(why) => why,
        };
        self.notice.set(Some(format!("{} {what}. {why}", disk::name(path))));
    }

    pub fn save(self) {
        if let Some(file) = self.active_file_untracked() {
            if file.unsaved.get_untracked() { file.save(|_| ()) } else { file.look_at_disk() }
        }
    }

    pub fn save_copy(self, file: &Rc<OpenFile>) {
        let copied = file.clone();
        self.save_as(&file.path.get_untracked(), move |target, then| copied.save_copy(target, then));
    }

    /// Ask where a copy of this file goes, and have it written there.
    pub fn save_as(self, path: &Path, write: impl FnOnce(PathBuf, OnWritten) + 'static) {
        let path = PathBuf::from(disk::shown(path));
        let part = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
        let extension = path.extension().map(|_| format!(".{}", part(path.extension()))).unwrap_or_default();
        let dialog = FileDialog::new()
            .set_title("Save a Copy")
            // Otherwise it starts where it was used last, which may be in another project.
            .set_directory(path.parent().unwrap_or(&path))
            .set_file_name(format!("{} copy{extension}", part(path.file_stem())));
        self.ask_system(dialog, FileDialog::save_file, move |target| {
            let path = target.clone();
            let written = move |result| match result {
                Ok(()) => {
                    self.notice.set(Some(format!("Saved a copy as {}.", disk::shown(&path))));
                    self.look_again();
                }
                Err(trouble) => self.report(&path, "was not written", &trouble),
            };
            write(target, Box::new(written));
        });
    }

    // Tabs

    pub fn tab(self, id: Id) -> Option<Tab> {
        self.tabs.with_untracked(|tabs| tabs.iter().find(|tab| tab.id() == id).cloned())
    }

    pub fn current_tab(self) -> Option<Tab> {
        self.tab(self.current.get()?)
    }

    /// Without `in_front`, all that is shown stays.
    pub fn add_tab(self, tab: Tab, target: Target, in_front: bool) {
        let id = tab.id();
        self.tabs.update(|tabs| tabs.push(tab));
        self.dock.add(id, target, in_front);
    }

    /// Bring it to the front of its group.
    pub fn bring_to_front(self, id: Id) {
        self.dock.show(id);
        match self.tab(id) {
            Some(Tab::File(file)) => file.look_at_disk(),
            Some(Tab::Diff(diff)) => self.look_at_diff(&diff),
            _ => {}
        }
    }

    /// Bring it to the front of its group and give it the keyboard.
    pub fn show(self, id: Id) {
        let Some(tab) = self.tab(id) else { return };
        self.bring_to_front(id);
        // It may have got its view just now. A question keeps the keyboard.
        Timer::next_frame(move || {
            if self.question.with_untracked(Option::is_none) {
                tab.focus();
            }
        });
    }

    /// The keyboard came to a view of this tab.
    pub fn has_keyboard(self, id: Id, view: ViewId) {
        self.keyboard.set(Some(view));
        if self.layout.with_untracked(|layout| layout.is_in_front_elsewhere(id)) {
            self.dock.show(id);
        }
    }

    /// Go to the tab after the one in front, or before it, where the keyboard is.
    pub fn next_tab(self, forward: bool) {
        if let Some(next) = self.dock.next(forward) {
            self.show(next);
        }
    }

    /// Give the keyboard to what was used last. Without a tab this is the explorer.
    pub fn focus_work(self) {
        match self.current.get_untracked() {
            Some(id) => self.show(id),
            None => self.tree.focus(),
        }
    }

    /// Where a file is shown: with the file that was used last, or with others.
    pub fn place_for_file(self) -> Target {
        let is_file = |id: &Id| matches!(self.tab(*id), Some(Tab::File(_)));
        let active = self.active.get_untracked();
        self.layout.with_untracked(|layout| {
            let group = active.and_then(|id| layout.group_of(id));
            let group = group.or_else(|| {
                layout.used_last(|group| !layout.is_at_bottom(group.key) && group.tabs.iter().any(is_file))
            });
            Target::In(group.unwrap_or(layout.main_in_use()).key, usize::MAX)
        })
    }

    // Moving

    /// Put a tab somewhere else. What it shows does not notice.
    pub fn move_tab(self, id: Id, target: Target) {
        self.dock.put(id, target);
        self.show(id);
    }

    /// From the bottom to the others, or back.
    pub fn move_across(self, id: Id) {
        let across = self.moves(id).into_iter().find(|(to, _)| matches!(to, Move::Down | Move::Up));
        if let Some((_, target)) = across {
            self.move_tab(id, target);
        }
    }

    /// Files above and terminals at the bottom, as it was at first.
    pub fn reset_layout(self) {
        let is_terminal = |id| matches!(self.tab(id), Some(Tab::Terminal(_)));
        self.dock.reset(is_terminal);
        self.focus_work();
    }

    /// Give the keyboard to the group on this side of the one that has it.
    pub fn go_beside(self, side: Side) {
        if let Some(next) = self.beside(side) {
            self.show(next);
        }
    }

    // Terminals

    pub fn terminals(self) -> Vec<Rc<Terminal>> {
        self.tabs.get_untracked().into_iter().filter_map(Tab::terminal).collect()
    }

    /// The one that has the keyboard.
    pub fn terminal_in_use(self) -> Option<Rc<Terminal>> {
        self.terminals().into_iter().find(|terminal| terminal.has_keyboard.get_untracked())
    }

    /// The one to use unless another is chosen, which is then remembered.
    fn shell(self) -> &'static Shell {
        let chosen = self.prefs.with_untracked(Prefs::shell);
        let shells = shells();
        shells.iter().find(|shell| Some(&shell.name) == chosen.as_ref()).unwrap_or(&shells[0])
    }

    /// The folder of whatever had the keyboard last. Nothing if that is unclear.
    fn root_in_use(self) -> Option<Rc<Root>> {
        let roots = self.roots.get_untracked();
        if let [only] = &roots[..] {
            return Some(only.clone());
        }
        let last = self.keyboard.get_untracked();
        if last.is_some() && last == self.tree.view.get_untracked() {
            let selected = self.tree.selected.get_untracked()?;
            return roots.into_iter().find(|root| selected.starts_with(&root.path));
        }
        let id = self.tab(self.current.get_untracked()?)?.root();
        roots.into_iter().find(|root| root.id == id)
    }

    /// Start a shell in the folder that is in use, or ask in which one.
    pub fn new_terminal(self, at: Point, shown: Shown) {
        match self.root_in_use() {
            Some(root) => self.open_terminal(self.launch(&root, shown)),
            None if self.has_roots() => self.open_menu(self.in_each_root(Menu::new(at), &shown)),
            None => {}
        }
    }

    /// The usual shell in this folder.
    fn launch(self, root: &Rc<Root>, shown: Shown) -> Launch {
        Launch { root: root.clone(), folder: root.path.clone(), shell: self.shell(), shown }
    }

    fn in_each_root(self, menu: Menu, shown: &Shown) -> Menu {
        let roots = self.roots.get_untracked();
        let hints = disk::hints(&roots.iter().map(|root| root.path.clone()).collect::<Vec<_>>());
        roots.into_iter().zip(hints).fold(menu, |menu, (root, hint)| {
            let shown = shown.clone();
            menu.item(format!("New in {}", disk::name(&root.path)), hint, move || {
                self.open_terminal(self.launch(&root, shown.clone()));
            })
        })
    }

    /// Every folder and every shell that a terminal can have.
    pub fn terminal_choices(self, at: Point, shown: Shown) -> Menu {
        let used = self.shell();
        shells().iter().fold(self.in_each_root(Menu::new(at), &shown).rule(), |menu, shell| {
            let (note, shown) = (if shell.name == used.name { "in use" } else { "" }, shown.clone());
            menu.item(shell.name.clone(), note, move || {
                if let Err(error) = self.prefs.with_untracked(|prefs| prefs.set_shell(&shell.name)) {
                    self.notice.set(Some(format!("The shell will not be remembered. {error}")));
                }
                match self.root_in_use() {
                    Some(root) => self.open_terminal(Launch { shell, ..self.launch(&root, shown.clone()) }),
                    None => self.new_terminal(at, shown.clone()),
                }
            })
        })
    }

    pub fn open_terminal_here(self, root: &Rc<Root>, folder: PathBuf) {
        self.open_terminal(Launch { folder, ..self.launch(root, Shown::Nearby) });
    }

    /// The shell of one that waits for it.
    pub fn start_terminal(self, terminal: &Rc<Terminal>) {
        let Some(root) = self.roots.get_untracked().into_iter().find(|root| root.id == terminal.root) else { return };
        let (folder, shell) = (terminal.folder.get_untracked(), terminal.shell);
        self.open_terminal(Launch { root, folder, shell, shown: Shown::Here(terminal.clone()) });
    }

    /// Every shell starts here, and none in a folder that is not trusted.
    fn open_terminal(self, launch: Launch) {
        if launch.root.trust.get_untracked() != Some(true) {
            return self.bring_up(Question::Trust(launch));
        }
        let Launch { root, folder, shell, shown } = launch;
        let target = match shown {
            Shown::Here(terminal) => {
                terminal.begin();
                return self.show(terminal.id);
            }
            Shown::In(target) => target,
            Shown::Nearby => self.layout.with_untracked(|layout| {
                let group = layout.in_use();
                let is_terminal = group.front.and_then(|id| self.tab(id)).is_some_and(|tab| tab.terminal().is_some());
                if is_terminal { Target::In(group.key, usize::MAX) } else { layout.at_bottom() }
            }),
        };
        let terminal = self.make_terminal(&root, folder, shell);
        let id = terminal.id;
        self.add_tab(Tab::Terminal(terminal), target, true);
        self.show(id);
    }

    fn make_terminal(self, root: &Root, folder: PathBuf, shell: &'static Shell) -> Rc<Terminal> {
        let colors = self.accent.get_untracked().colors(self.theme.get_untracked());
        Terminal::new(root.scope.create_child(), root.id, folder, shell, colors)
    }

    pub fn trust_and_open(self, launch: Launch) {
        self.question.set(None);
        self.decide_trust(&launch.root, true);
        if launch.root.trust.get_untracked() == Some(true) {
            self.open_terminal(launch);
        }
    }

    // The bottom

    /// The keyboard goes to the bottom, or away from there, which hides it.
    pub fn go_to_bottom(self) {
        let (is_shown, is_there) =
            self.layout.with_untracked(|layout| (layout.shows_bottom(), layout.is_at_bottom(layout.in_use().key)));
        // What is beside the work area can have the keyboard as well.
        let keyboard = self.keyboard.get_untracked();
        let is_beside = keyboard == self.tree.view.get_untracked() || self.source.is_at(keyboard);
        let is_there = is_there && !is_beside;
        if is_shown && !is_there { self.show_bottom() } else { self.toggle_bottom() }
    }

    fn show_bottom(self) {
        let front = self.layout.with_untracked(|layout| {
            layout.used_last(|group| layout.is_at_bottom(group.key)).and_then(|group| group.front)
        });
        if let Some(front) = front {
            self.show(front);
        }
    }

    pub fn toggle_bottom(self) {
        let (is_there, is_shown) = self.layout.with_untracked(|layout| (layout.has_bottom(), layout.shows_bottom()));
        if is_shown {
            self.hide_bottom();
            self.focus_work();
        } else if is_there {
            self.show_bottom();
        } else {
            let at = Point::new(self.window_size().width / 2.0, theme::TITLE_BAR);
            self.new_terminal(at, Shown::In(Target::Around(Side::Below)));
        }
    }

    /// What can be done to a tab, after what is in the menu already.
    pub fn tab_menu(self, menu: Menu, id: Id) -> Menu {
        let at = menu.at;
        menu.item("Move…", "Ctrl+Shift+M", move || self.open_menu(self.move_menu(at, id))).item(
            "Close",
            "",
            move || _ = self.close(Closing::Tab(id)),
        )
    }

    /// Everywhere that a tab can go from where it is.
    pub fn move_menu(self, at: Point, id: Id) -> Menu {
        let part = |to| match to {
            Move::Split(_) => 0,
            Move::Into(_) | Move::Down | Move::Up => 1,
            Move::Before | Move::After => 2,
        };
        let (mut menu, mut before) = (Menu::new(at), 0);
        for (to, target) in self.moves(id) {
            let name = match to {
                Move::Split(Side::Left) => "Split Left",
                Move::Split(Side::Right) => "Split Right",
                Move::Split(Side::Above) => "Split Above",
                Move::Split(Side::Below) => "Split Below",
                Move::Into(Side::Left) => "To the Group on the Left",
                Move::Into(Side::Right) => "To the Group on the Right",
                Move::Into(Side::Above) => "To the Group Above",
                Move::Into(Side::Below) => "To the Group Below",
                Move::Down => "To the Bottom",
                Move::Up => "To the Editor",
                Move::Before => "One Place to the Left",
                Move::After => "One Place to the Right",
            };
            if part(to) != before {
                (menu, before) = (menu.rule(), part(to));
            }
            menu = menu.item(name, "", move || self.move_tab(id, target));
        }
        menu.rule().item("Reset Layout", "", move || self.reset_layout())
    }

    /// The same for the tab in use, from the keyboard.
    pub fn open_move_menu(self) {
        let used = self.layout.with_untracked(|layout| (layout.in_use().key, layout.in_use().front));
        let (Some(work), (key, Some(id))) = (self.work.get_untracked(), used) else { return };
        let place = self.places.get_untracked().group(key).unwrap_or_default();
        let at = work.visual_rect_no_clip().origin() + place.origin().to_vec2();
        self.open_menu(self.move_menu(Point::new(at.x + theme::GAP, at.y + theme::STRIP), id));
    }

    // The last workspace

    /// Write down what is open and where, soon after it has changed.
    fn follow_workspace(self) {
        Effect::new(move |_| {
            self.layout.track();
            self.roots.track();
            // A file can get another path without going anywhere else.
            self.tabs.with(|tabs| {
                for tab in tabs {
                    match tab {
                        Tab::File(file) => file.path.track(),
                        Tab::Terminal(terminal) => terminal.folder.track(),
                        Tab::Diff(_) => {}
                    }
                }
            });
            if !self.is_record_due.get_untracked() {
                self.is_record_due.set(true);
                Timer::after(Duration::from_secs(1), move || {
                    // The window can be gone by then. It wrote it down when it closed.
                    if self.is_record_due.try_get_untracked().is_some() {
                        self.write_workspace();
                    }
                });
            }
        });
    }

    fn write_workspace(self) {
        self.is_record_due.set(false);
        let roots: Vec<_> = self.roots.with_untracked(|roots| roots.iter().map(|root| root.path.clone()).collect());
        // A window without folders is not worth more than the last one with some.
        if roots.is_empty() {
            return;
        }
        let name = |id| {
            let (kind, path) = match self.tab(id)? {
                Tab::File(file) => ("file", file.path.get_untracked()),
                Tab::Terminal(terminal) => ("terminal", terminal.folder.get_untracked()),
                // It is about changes that may be gone by then.
                Tab::Diff(_) => return None,
            };
            Some(format!("{kind} {}", path.to_str().filter(|path| !path.contains(['\n', '\r']))?))
        };
        let now = Some(Workspace { roots, layout: self.write(name) });
        if self.record.with_untracked(|before| *before == now) {
            return;
        }
        let kept = self.prefs.with_untracked(|prefs| now.as_ref().map_or(Ok(()), |now| prefs.set_workspace(now)));
        if let Err(error) = kept {
            self.notice.set(Some(format!("The workspace will not be remembered. {error}")));
        }
        self.record.set(now);
    }

    /// What was open last, if that can still be read.
    pub fn last_workspace(self) -> Option<Workspace> {
        self.prefs.with_untracked(Prefs::workspace).filter(|last| self.names(&last.layout).is_some())
    }

    /// Open all of it again where it was. Trust is looked up anew, and no shell starts:
    /// where there was one, there is a place to start it from.
    pub fn reopen(self, last: Workspace) {
        let names = self.names(&last.layout).unwrap_or_default();
        let mut files: Vec<_> = names.iter().filter_map(|name| name.strip_prefix("file ")).map(PathBuf::from).collect();
        files.retain(|file| last.roots.iter().any(|root| file.starts_with(root)));
        let (prefs, roots) = (self.prefs.get_untracked(), last.roots.clone());
        let load = |path: PathBuf| {
            // It has become a link to somewhere else if this differs.
            let is_itself = fs::canonicalize(&path).is_ok_and(|resolved| resolved == path);
            let contents = if is_itself { disk::load(&path).ok() } else { None };
            contents.map(|contents| (path, contents))
        };
        let work = move || (find_roots(&prefs, roots), files.into_iter().filter_map(load).collect::<HashMap<_, _>>());
        background(self.scope, work, move |(roots, mut files)| {
            // Another folder was faster.
            if self.has_roots() {
                return;
            }
            self.add_roots(roots);
            let roots = self.roots.get_untracked();
            let mut missing = Vec::new();
            self.read(&last.layout, |name| {
                let (kind, path) = name.split_once(' ')?;
                let path = PathBuf::from(path);
                let tab = roots.iter().find(|root| path.starts_with(&root.path)).and_then(|root| match kind {
                    "terminal" => {
                        let terminal = self.make_terminal(root, path.clone(), self.shell());
                        terminal.state.set(State::Waiting);
                        Some(Tab::Terminal(terminal))
                    }
                    "file" => {
                        let contents = files.remove(&path)?;
                        Some(Tab::File(OpenFile::new(self.scope.create_child(), root.id, path.clone(), contents)))
                    }
                    _ => None,
                });
                if tab.is_none() {
                    missing.push(disk::name(&path));
                }
                let id = tab.as_ref().map(Tab::id);
                self.tabs.update(|tabs| tabs.extend(tab));
                id
            });
            if !missing.is_empty() {
                let before = self.notice.get_untracked().map(|before| format!("{before} ")).unwrap_or_default();
                self.notice.set(Some(format!("{before}Not opened again, as it is not there: {}.", missing.join(", "))));
            }
            if !roots.is_empty() {
                self.focus_work();
            }
        });
    }

    // Closing

    /// Close it, or ask first if something would be lost. Whether it was closed.
    pub fn close(self, closing: Closing) -> bool {
        if self.is_at_work(closing) {
            return false;
        }
        let loss = self.loss(closing);
        if loss.is_nothing() {
            self.finish_closing(closing);
            return true;
        }
        self.bring_up(Question::Close(loss));
        false
    }

    /// What would go with it now.
    fn loss(self, closing: Closing) -> Loss {
        let is_meant = |tab: &Tab| match closing {
            Closing::Tab(id) => tab.id() == id,
            Closing::Root(id) => tab.root() == id,
            Closing::Terminals(id) => tab.root() == id && matches!(tab, Tab::Terminal(_)),
            Closing::Window => true,
        };
        let (mut files, mut terminals) = (Vec::new(), Vec::new());
        for tab in self.tabs.get_untracked().into_iter().filter(is_meant) {
            match tab {
                Tab::File(file) if file.unsaved.get_untracked() => files.push(file),
                Tab::Terminal(terminal) if terminal.is_live() => terminals.push(terminal),
                _ => {}
            }
        }
        let revisions = files.iter().map(|file: &Rc<OpenFile>| file.revision.get_untracked()).collect();
        Loss { request: next_id(), closing, files, revisions, terminals }
    }

    /// Whether something is still being done there, which is not to be cut off. The user is told.
    fn is_at_work(self, closing: Closing) -> bool {
        if closing == Closing::Window && self.is_busy_with_files() {
            let why =
                "The window stays open until the files are where they should go. Stop that first to close it now.";
            self.notice.set(Some(why.into()));
            return true;
        }
        let of_git = match closing {
            Closing::Window => Some(None),
            Closing::Root(id) => Some(Some(id)),
            _ => None,
        };
        of_git.is_some_and(|root| self.is_git_at_work(root))
    }

    /// Whether Git still does something there, which is not to be cut off. The user is told.
    fn is_git_at_work(self, root: Option<Id>) -> bool {
        let Some(repo) = self.busy_repo(root) else { return false };
        let what = repo.work.get_untracked().map(|work| work.what.clone()).unwrap_or_default();
        let name = repo.name();
        self.notice
            .set(Some(format!("Git is still at work in {name}: {what}. Wait for it, or stop it in Source Control.")));
        true
    }

    pub fn cancel_question(self) {
        self.question.set(None);
        self.return_keyboard();
    }

    /// Close without saving anything, and end what still runs.
    pub fn close_anyway(self) {
        if let Some(Question::Close(named)) = self.question.get_untracked() {
            self.question.set(None);
            if named.has_all_of(&self.loss(named.closing)) {
                self.close_after_question(named.closing);
            } else {
                self.close(named.closing);
            }
        }
    }

    /// Close once every file is on disk. If one is not, everything stays.
    pub fn save_and_close(self) {
        let Some(Question::Close(named)) = self.question.get_untracked() else { return };
        let (left, failed) = (Rc::new(Cell::new(named.files.len())), Rc::new(Cell::new(None)));
        let named = Rc::new(named);
        for file in &named.files {
            let (id, left, failed, named) = (file.id, left.clone(), failed.clone(), named.clone());
            file.save(move |saved| {
                if !saved {
                    failed.set(Some(id));
                }
                left.set(left.get() - 1);
                // It may have been cancelled meanwhile, and asked again about something else.
                let is_asked = self
                    .question
                    .with_untracked(|now| matches!(now, Some(Question::Close(now)) if now.request == named.request));
                if left.get() > 0 || !is_asked {
                    return;
                }
                self.question.set(None);
                if let Some(id) = failed.get() {
                    return self.show(id);
                }
                // Something else may have been typed since. The terminals were part of the question.
                let now = self.loss(named.closing);
                if now.files.is_empty() && named.has_terminals_of(&now) {
                    self.close_after_question(named.closing);
                } else {
                    self.close(named.closing);
                }
            });
        }
    }

    /// Something can have begun behind the question. Then all of it stays.
    fn close_after_question(self, closing: Closing) {
        if self.is_at_work(closing) { self.return_keyboard() } else { self.finish_closing(closing) }
    }

    fn finish_closing(self, closing: Closing) {
        match closing {
            Closing::Tab(id) => self.drop_tabs(|tab| tab.id() == id),
            Closing::Terminals(id) => {
                self.drop_tabs(|tab| tab.root() == id && matches!(tab, Tab::Terminal(terminal) if terminal.is_live()));
            }
            Closing::Root(id) => {
                self.drop_tabs(|tab| tab.root() == id);
                let Some(root) = self.root(id) else { return };
                self.roots.update(|roots| roots.retain(|root| root.id != id));
                self.tree.forget(&root.path);
                // Its row and the question about it still have to go.
                Timer::next_frame(move || root.scope.dispose());
            }
            Closing::Window => {
                self.write_workspace();
                // All of it was saved or given up.
                self.drafts.with_untracked(|drafts| drafts.end());
                self.window.close();
            }
        }
    }

    pub fn drop_tabs(self, dropped: impl Fn(&Tab) -> bool) {
        let (gone, kept): (Vec<_>, Vec<_>) = self.tabs.get_untracked().into_iter().partition(dropped);
        if gone.is_empty() {
            return;
        }
        let ids: Vec<_> = gone.iter().map(Tab::id).collect();
        let were_seen = self.layout.with_untracked(|layout| layout.in_front().iter().any(|id| ids.contains(id)));
        self.remove(&ids);
        self.tabs.set(kept);
        // Something else in the group comes to the front, or the keyboard goes on.
        if were_seen {
            self.focus_work();
        }
        // Their views still have to go.
        Timer::next_frame(move || {
            for tab in gone {
                match tab {
                    Tab::File(file) => file.close(),
                    Tab::Terminal(terminal) => terminal.close(),
                    Tab::Diff(diff) => diff.close(),
                }
            }
        });
    }
}

type Found = Result<(PathBuf, Option<bool>), String>;

/// The folders as they are known here, each with what was decided about it.
pub fn find_roots(prefs: &Prefs, paths: Vec<PathBuf>) -> Vec<Found> {
    let resolve = |path: PathBuf| {
        let path = disk::resolve_folder(&path)?;
        let trust = prefs.trust(&path);
        Ok((path, trust))
    };
    paths.into_iter().map(resolve).collect()
}
