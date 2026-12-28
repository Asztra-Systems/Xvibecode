//! What the window holds, and everything that can be done to it.

use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use floem::ViewId;
use floem::kurbo::{Point, Size};
use floem::prelude::*;
use floem::settle::PendingWork;
use floem::window::Theme;
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};
use rfd::FileDialog;

use crate::disk::{self, Trouble};
use crate::editor::OpenFile;
use crate::explorer::Tree;
use crate::find::Find;
use crate::frame::Menu;
use crate::prefs::Prefs;
use crate::terminal::{Shell, Terminal, shells};
use crate::theme::{self, Accent, Colors};

/// Names a root or a file for as long as the window has it. A folder that is
/// removed and added again gets another one.
pub type Id = u64;

pub fn next_id() -> Id {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Relaxed)
}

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
}

impl Tab {
    pub fn id(&self) -> Id {
        match self {
            Self::File(file) => file.id,
            Self::Terminal(terminal) => terminal.id,
        }
    }

    fn root(&self) -> Id {
        match self {
            Self::File(file) => file.root,
            Self::Terminal(terminal) => terminal.root,
        }
    }

    pub fn file(self) -> Option<Rc<OpenFile>> {
        if let Self::File(file) = self { Some(file) } else { None }
    }

    pub fn terminal(self) -> Option<Rc<Terminal>> {
        if let Self::Terminal(terminal) = self { Some(terminal) } else { None }
    }

    fn focus(&self) {
        match self {
            Self::File(file) => file.focus(),
            Self::Terminal(terminal) => terminal.focus(),
        }
    }
}

/// A row of tabs and the one in front.
#[derive(Clone, Copy)]
pub struct Group {
    pub tabs: RwSignal<Vec<Tab>>,
    pub front: RwSignal<Option<Id>>,
}

impl Group {
    fn new() -> Self {
        Self { tabs: RwSignal::new(Vec::new()), front: RwSignal::new(None) }
    }

    fn tab(self, id: Id) -> Option<Tab> {
        self.tabs.with_untracked(|tabs| tabs.iter().find(|tab| tab.id() == id).cloned())
    }

    pub fn front(self) -> Option<Tab> {
        let front = self.front.get()?;
        self.tabs.with(|tabs| tabs.iter().find(|tab| tab.id() == front).cloned())
    }

    fn front_untracked(self) -> Option<Tab> {
        self.tab(self.front.get_untracked()?)
    }

    /// Take tabs out. If the one in front was among them, nothing is in front, and
    /// the answer says which is next to it.
    fn take(self, taken: impl Fn(&Tab) -> bool) -> (Vec<Tab>, Option<Tab>) {
        let (tabs, front) = (self.tabs.get_untracked(), self.front.get_untracked());
        let at = tabs.iter().position(|tab| Some(tab.id()) == front).unwrap_or(0);
        let (gone, kept): (Vec<_>, Vec<_>) = tabs.into_iter().partition(taken);
        if gone.is_empty() {
            return (gone, None);
        }
        let is_front_gone = gone.iter().any(|tab| Some(tab.id()) == front);
        let next = kept.get(at.min(kept.len().saturating_sub(1))).filter(|_| is_front_gone).cloned();
        if is_front_gone {
            self.front.set(None);
        }
        self.tabs.set(kept);
        (gone, next)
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
}

#[derive(Clone)]
pub enum Question {
    /// Files that would lose their edits, and shells that would end.
    Close { closing: Closing, files: Vec<Rc<OpenFile>>, terminals: Vec<Rc<Terminal>> },
    /// A shell in a folder that is not trusted.
    Trust(Launch),
    /// Several lines for a shell that would run each of them at once.
    Paste(Rc<Terminal>, String),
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
    prefs: RwSignal<Prefs>,
    pub theme: RwSignal<Theme>,
    pub accent: RwSignal<&'static Accent>,
    pub roots: RwSignal<Vec<Rc<Root>>>,
    pub tree: Tree,
    /// The tabs beside the explorer, and the terminals below them.
    pub main: Group,
    pub bottom: Group,
    /// Whether the terminals below are shown.
    pub panel: RwSignal<bool>,
    /// Counts the files asked for, so that only the last one comes to the front.
    asked: RwSignal<u64>,
    pub find: Find,
    pub notice: RwSignal<Option<String>>,
    /// A root whose trust is asked about again.
    pub asking: RwSignal<Option<Id>>,
    pub question: RwSignal<Option<Question>>,
    pub menu: RwSignal<Option<Menu>>,
    pub sidebar: RwSignal<bool>,
    pub maximized: RwSignal<bool>,
    /// What had the keyboard last, to give it back.
    pub keyboard: RwSignal<Option<ViewId>>,
}

impl App {
    pub fn new(window: Window, prefs: Prefs) -> Self {
        let scope = Scope::current();
        let theme = prefs.theme().or(window.theme()).unwrap_or(Theme::Light);
        let app = Self {
            window,
            scope,
            accent: RwSignal::new(prefs.accent()),
            prefs: RwSignal::new(prefs),
            theme: RwSignal::new(theme),
            roots: RwSignal::new(Vec::new()),
            tree: Tree::new(),
            main: Group::new(),
            bottom: Group::new(),
            panel: RwSignal::new(false),
            asked: RwSignal::new(0),
            find: Find::new(),
            notice: RwSignal::new(None),
            asking: RwSignal::new(None),
            question: RwSignal::new(None),
            menu: RwSignal::new(None),
            sidebar: RwSignal::new(true),
            maximized: RwSignal::new(false),
            keyboard: RwSignal::new(None),
        };
        app.find.follow(app);
        app
    }

    pub fn return_keyboard(self) {
        if let Some(view) = self.keyboard.get_untracked().filter(ViewId::is_valid) {
            view.request_focus();
        }
    }

    pub fn open_menu(self, menu: Menu) {
        self.menu.set(Some(menu));
    }

    pub fn close_menu(self) {
        self.menu.set(None);
        self.return_keyboard();
    }

    pub fn window_size(self) -> Size {
        self.window.root_view().map(|view| view.visual_rect().size()).unwrap_or_default()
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
        if self.sidebar.get_untracked() { self.tree.focus() } else { self.focus_main() }
    }

    /// Open folders in this order, beside those that are open.
    pub fn open_folders(self, paths: Vec<PathBuf>) {
        let prefs = self.prefs.get_untracked();
        let resolve = move |path: PathBuf| {
            let path = disk::resolve_folder(&path)?;
            let trust = prefs.trust(&path);
            Ok((path, trust))
        };
        background(
            self.scope,
            move || paths.into_iter().map(resolve).collect::<Vec<_>>(),
            move |found: Vec<Result<_, String>>| {
                for folder in found {
                    match folder {
                        Ok((path, trust)) => self.add_root(path, trust),
                        Err(problem) => self.notice.set(Some(problem)),
                    }
                }
            },
        );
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
        self.tree.read(&root, vec![root.path.clone()]);
        self.tree.go_to(root.path.clone());
        self.tree.focus();
    }

    pub fn decide_trust(self, root: &Root, trusted: bool) {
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

    /// Read what is shown of every folder again, and look at the file in front.
    pub fn look_again(self) {
        for root in self.roots.get_untracked() {
            self.tree.refresh(&root);
        }
        if let Some(file) = self.active_file_untracked() {
            file.look_at_disk();
        }
    }

    // Files

    pub fn active_file(self) -> Option<Rc<OpenFile>> {
        self.main.front()?.file()
    }

    pub fn active_file_untracked(self) -> Option<Rc<OpenFile>> {
        self.main.front_untracked()?.file()
    }

    fn opened(self, path: &Path) -> Option<Id> {
        let is_it = |tab: &&Tab| matches!(tab, Tab::File(file) if file.path == path);
        self.main.tabs.with_untracked(|tabs| tabs.iter().find(is_it).map(Tab::id))
    }

    pub fn open_file(self, root: &Root, path: PathBuf) {
        self.asked.update(|asked| *asked += 1);
        let asked = self.asked.get_untracked();
        if let Some(id) = self.opened(&path) {
            return self.show(id);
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
                    let file = OpenFile::new(scope.create_child(), id, path, contents);
                    let id = file.id;
                    self.main.tabs.update(|tabs| tabs.push(Tab::File(file)));
                    id
                });
                if self.asked.get_untracked() == asked {
                    self.show(id);
                }
            },
        );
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
        let (file, path) = (file.clone(), PathBuf::from(disk::shown(&file.path)));
        let part = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
        let extension = path.extension().map(|_| format!(".{}", part(path.extension()))).unwrap_or_default();
        let dialog = FileDialog::new()
            .set_title("Save a Copy")
            // Otherwise it starts where it was used last, which may be in another project.
            .set_directory(path.parent().unwrap_or(&path))
            .set_file_name(format!("{} copy{extension}", part(path.file_stem())));
        self.ask_system(dialog, FileDialog::save_file, move |target| {
            let path = target.clone();
            file.save_copy(target, move |result| match result {
                Ok(()) => {
                    self.notice.set(Some(format!("Saved a copy as {}.", disk::shown(&path))));
                    self.look_again();
                }
                Err(trouble) => self.report(&path, "was not written", &trouble),
            });
        });
    }

    // Tabs

    fn groups(self) -> [Group; 2] {
        [self.main, self.bottom]
    }

    fn group_of(self, id: Id) -> Option<Group> {
        self.groups().into_iter().find(|group| group.tab(id).is_some())
    }

    /// Bring it to the front of its group and give it the keyboard.
    pub fn show(self, id: Id) {
        let Some(group) = self.group_of(id) else { return };
        let Some(tab) = group.tab(id) else { return };
        let is_hidden = group.front.get_untracked() != Some(id);
        if let Some(Tab::File(before)) = group.front_untracked().filter(|_| is_hidden) {
            before.keep_scroll();
        }
        group.front.set(Some(id));
        match &tab {
            Tab::File(file) => {
                if is_hidden {
                    file.restore_scroll();
                }
                file.look_at_disk();
            }
            Tab::Terminal(_) if group.front == self.bottom.front => self.panel.set(true),
            Tab::Terminal(_) => {}
        }
        // It may have got its view just now.
        Timer::next_frame(move || tab.focus());
    }

    /// Go to the tab after the one in front, or before it, where the keyboard is.
    pub fn next_tab(self, forward: bool) {
        let group = self.terminal_in_use().and_then(|terminal| self.group_of(terminal.id)).unwrap_or(self.main);
        let tabs = group.tabs.get_untracked();
        let Some(at) = tabs.iter().position(|tab| Some(tab.id()) == group.front.get_untracked()) else { return };
        let step = if forward { 1 } else { tabs.len() - 1 };
        self.show(tabs[(at + step) % tabs.len()].id());
    }

    /// Without a tab this is the explorer.
    fn focus_main(self) {
        match self.main.front_untracked() {
            Some(tab) => tab.focus(),
            None => self.tree.focus(),
        }
    }

    /// Something else in the group comes to the front, or the keyboard goes on.
    fn show_next(self, group: Group, next: Option<Tab>) {
        match next {
            Some(next) => self.show(next.id()),
            None if group.front == self.bottom.front => {
                self.panel.set(false);
                self.focus_main();
            }
            None => self.tree.focus(),
        }
    }

    // Terminals

    pub fn terminals(self) -> Vec<Rc<Terminal>> {
        self.groups().iter().flat_map(|group| group.tabs.get_untracked()).filter_map(Tab::terminal).collect()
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
        let terminal = self.terminals().into_iter().find(|terminal| last.is_some() && terminal.view.get() == last);
        let id = terminal.map(Tab::Terminal).or(self.main.front_untracked())?.root();
        roots.into_iter().find(|root| root.id == id)
    }

    /// Start a shell in the folder that is in use, or ask in which one.
    pub fn new_terminal(self, at: Point) {
        match self.root_in_use() {
            Some(root) => self.open_terminal(root.clone(), root.path.clone(), self.shell()),
            None if self.has_roots() => self.open_menu(self.in_each_root(Menu::new(at))),
            None => {}
        }
    }

    fn in_each_root(self, menu: Menu) -> Menu {
        let roots = self.roots.get_untracked();
        let hints = disk::hints(&roots.iter().map(|root| root.path.clone()).collect::<Vec<_>>());
        roots.into_iter().zip(hints).fold(menu, |menu, (root, hint)| {
            menu.item(format!("New in {}", disk::name(&root.path)), hint, move || {
                self.open_terminal(root.clone(), root.path.clone(), self.shell());
            })
        })
    }

    /// Every folder and every shell that a terminal can have.
    pub fn terminal_choices(self, at: Point) -> Menu {
        let used = self.shell();
        shells().iter().fold(self.in_each_root(Menu::new(at)).rule(), |menu, shell| {
            let note = if shell.name == used.name { "in use" } else { "" };
            menu.item(shell.name.clone(), note, move || {
                if let Err(error) = self.prefs.with_untracked(|prefs| prefs.set_shell(&shell.name)) {
                    self.notice.set(Some(format!("The shell will not be remembered. {error}")));
                }
                match self.root_in_use() {
                    Some(root) => self.open_terminal(root.clone(), root.path.clone(), shell),
                    None => self.new_terminal(at),
                }
            })
        })
    }

    pub fn open_terminal_here(self, root: &Rc<Root>, folder: PathBuf) {
        self.open_terminal(root.clone(), folder, self.shell());
    }

    /// Every shell starts here, and none in a folder that is not trusted.
    fn open_terminal(self, root: Rc<Root>, folder: PathBuf, shell: &'static Shell) {
        if root.trust.get_untracked() != Some(true) {
            return self.question.set(Some(Question::Trust(Launch { root, folder, shell })));
        }
        let colors = self.accent.get_untracked().colors(self.theme.get_untracked());
        let terminal = Terminal::new(root.scope.create_child(), root.id, folder, shell, colors);
        let id = terminal.id;
        self.bottom.tabs.update(|tabs| tabs.push(Tab::Terminal(terminal)));
        self.show(id);
    }

    pub fn trust_and_open(self, launch: Launch) {
        self.question.set(None);
        self.decide_trust(&launch.root, true);
        if launch.root.trust.get_untracked() == Some(true) {
            self.open_terminal(launch.root, launch.folder, launch.shell);
        }
    }

    pub fn is_below(self, id: Id) -> bool {
        self.bottom.tab(id).is_some()
    }

    /// From below the tabs into them, or back. The shell does not notice.
    pub fn move_terminal(self, id: Id) {
        let (from, to) = if self.is_below(id) { (self.bottom, self.main) } else { (self.main, self.bottom) };
        let (moved, next) = from.take(|tab| tab.id() == id);
        self.show_next(from, next);
        if let Some(Tab::File(before)) = to.front_untracked() {
            before.keep_scroll();
        }
        to.tabs.update(|tabs| tabs.extend(moved));
        self.show(id);
    }

    /// The keyboard goes to the terminals below, or away from them, which hides them.
    pub fn go_to_panel(self) {
        let front = self.bottom.front.get_untracked();
        let is_there = self.terminal_in_use().is_some_and(|terminal| Some(terminal.id) == front);
        match front.filter(|_| self.panel.get_untracked() && !is_there) {
            Some(id) => self.show(id),
            None => self.toggle_panel(),
        }
    }

    pub fn toggle_panel(self) {
        let is_shown = self.panel.get_untracked();
        match self.bottom.front.get_untracked() {
            None => self.new_terminal(Point::new(self.window_size().width / 2.0, theme::TITLE_BAR)),
            Some(id) if !is_shown => self.show(id),
            Some(_) => {
                self.panel.set(false);
                self.focus_main();
            }
        }
    }

    /// What can be done to a tab, after what is in the menu already.
    pub fn tab_menu(self, menu: Menu, id: Id) -> Menu {
        let is_terminal = self.group_of(id).and_then(|group| group.tab(id)).is_some_and(|tab| tab.terminal().is_some());
        let way = if self.is_below(id) { "Move to Editor" } else { "Move to Bottom" };
        let menu = if is_terminal { menu.item(way, "", move || self.move_terminal(id)) } else { menu };
        menu.item("Close", "", move || _ = self.close(Closing::Tab(id)))
    }

    // Closing

    /// Close it, or ask first if something would be lost. Whether it was closed.
    pub fn close(self, closing: Closing) -> bool {
        let is_meant = |tab: &Tab| match closing {
            Closing::Tab(id) => tab.id() == id,
            Closing::Root(id) => tab.root() == id,
            Closing::Terminals(id) => tab.root() == id && matches!(tab, Tab::Terminal(_)),
            Closing::Window => true,
        };
        let (mut files, mut terminals) = (Vec::new(), Vec::new());
        for tab in self.groups().iter().flat_map(|group| group.tabs.get_untracked()).filter(is_meant) {
            match tab {
                Tab::File(file) if file.unsaved.get_untracked() => files.push(file),
                Tab::Terminal(terminal) if terminal.is_live() => terminals.push(terminal),
                _ => {}
            }
        }
        if files.is_empty() && terminals.is_empty() {
            self.finish_closing(closing);
            return true;
        }
        self.question.set(Some(Question::Close { closing, files, terminals }));
        false
    }

    pub fn cancel_question(self) {
        self.question.set(None);
        self.return_keyboard();
    }

    /// Close without saving anything, and end what still runs.
    pub fn close_anyway(self) {
        if let Some(Question::Close { closing, .. }) = self.question.get_untracked() {
            self.question.set(None);
            self.finish_closing(closing);
        }
    }

    /// Close once every file is on disk. If one is not, everything stays.
    pub fn save_and_close(self) {
        let Some(Question::Close { closing, files, .. }) = self.question.get_untracked() else { return };
        let (left, failed) = (Rc::new(Cell::new(files.len())), Rc::new(Cell::new(None)));
        // The terminals were part of the question.
        let is_all_saved = {
            let files = files.clone();
            move || files.iter().all(|file| !file.unsaved.get_untracked())
        };
        let is_all_saved = Rc::new(is_all_saved);
        for file in &files {
            let (id, left, failed, is_all_saved) = (file.id, left.clone(), failed.clone(), is_all_saved.clone());
            file.save(move |saved| {
                if !saved {
                    failed.set(Some(id));
                }
                left.set(left.get() - 1);
                // It may have been cancelled meanwhile.
                let is_asked = self
                    .question
                    .with_untracked(|now| matches!(now, Some(Question::Close { closing: now, .. }) if *now == closing));
                if left.get() > 0 || !is_asked {
                    return;
                }
                self.question.set(None);
                match failed.get() {
                    Some(id) => self.show(id),
                    None if is_all_saved() => self.finish_closing(closing),
                    None => _ = self.close(closing),
                }
            });
        }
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
            Closing::Window => self.window.close(),
        }
    }

    fn drop_tabs(self, dropped: impl Fn(&Tab) -> bool) {
        let mut all_gone = Vec::new();
        for group in self.groups() {
            let had_front = group.front.get_untracked().is_some();
            let (gone, next) = group.take(&dropped);
            if had_front && group.front.get_untracked().is_none() {
                self.show_next(group, next);
            }
            all_gone.extend(gone);
        }
        // Their views still have to go.
        Timer::next_frame(move || {
            for tab in all_gone {
                match tab {
                    Tab::File(file) => file.close(),
                    Tab::Terminal(terminal) => terminal.close(),
                }
            }
        });
    }
}
