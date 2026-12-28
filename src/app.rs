//! What the window holds, and everything that can be done to it.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use floem::ViewId;
use floem::kurbo::Size;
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
use crate::theme::{self, Colors};

/// Names a root or a file for as long as the window has it. A folder that is
/// removed and added again gets another one.
pub type Id = u64;

pub fn next_id() -> Id {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed)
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

/// What is being closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closing {
    File(Id),
    Root(Id),
    Window,
}

/// Files that would lose their edits.
#[derive(Clone)]
pub struct Question {
    pub closing: Closing,
    pub files: Vec<Rc<OpenFile>>,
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
    pub roots: RwSignal<Vec<Rc<Root>>>,
    pub tree: Tree,
    pub files: RwSignal<Vec<Rc<OpenFile>>>,
    pub active: RwSignal<Option<Id>>,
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
            prefs: RwSignal::new(prefs),
            theme: RwSignal::new(theme),
            roots: RwSignal::new(Vec::new()),
            tree: Tree::new(),
            files: RwSignal::new(Vec::new()),
            active: RwSignal::new(None),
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
        theme::colors(self.theme.get())
    }

    pub fn switch_theme(self) {
        let theme = if self.theme.get_untracked() == Theme::Dark { Theme::Light } else { Theme::Dark };
        self.theme.set(theme);
        self.window.set_theme(Some(theme));
        if let Err(error) = self.prefs.with_untracked(|prefs| prefs.set_theme(theme)) {
            self.notice.set(Some(format!("The theme will not be remembered. {error}")));
        }
        self.return_keyboard();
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
        match self.active_file_untracked() {
            Some(file) if !self.sidebar.get_untracked() => file.focus(),
            _ => self.tree.focus(),
        }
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

    fn file(self, id: Id) -> Option<Rc<OpenFile>> {
        self.files.with_untracked(|files| files.iter().find(|file| file.id == id).cloned())
    }

    pub fn active_file(self) -> Option<Rc<OpenFile>> {
        let active = self.active.get()?;
        self.files.with(|files| files.iter().find(|file| file.id == active).cloned())
    }

    pub fn active_file_untracked(self) -> Option<Rc<OpenFile>> {
        self.file(self.active.get_untracked()?)
    }

    pub fn open_file(self, root: &Root, path: PathBuf) {
        self.asked.update(|asked| *asked += 1);
        let asked = self.asked.get_untracked();
        let opened = move |path: &PathBuf| {
            self.files.with_untracked(|files| files.iter().find(|file| file.path == *path).map(|file| file.id))
        };
        if let Some(id) = opened(&path) {
            return self.show_file(id);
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
                let id = opened(&path).unwrap_or_else(|| {
                    let file = OpenFile::new(scope.create_child(), id, path, contents);
                    let id = file.id;
                    self.files.update(|files| files.push(file));
                    id
                });
                if self.asked.get_untracked() == asked {
                    self.show_file(id);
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

    pub fn show_file(self, id: Id) {
        let is_hidden = self.active.get_untracked() != Some(id);
        if let Some(file) = self.active_file_untracked().filter(|_| is_hidden) {
            file.keep_scroll();
        }
        self.active.set(Some(id));
        if let Some(file) = self.file(id) {
            if is_hidden {
                file.restore_scroll();
            }
            file.look_at_disk();
            // It may have got its editor just now.
            Timer::next_frame(move || file.focus());
        }
    }

    /// Go to the tab after the one in front, or before it.
    pub fn next_file(self, forward: bool) {
        let files = self.files.get_untracked();
        let Some(at) = files.iter().position(|file| Some(file.id) == self.active.get_untracked()) else { return };
        let step = if forward { 1 } else { files.len() - 1 };
        self.show_file(files[(at + step) % files.len()].id);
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

    // Closing

    /// Close it, or ask first if edits would be lost. Whether it was closed.
    pub fn close(self, closing: Closing) -> bool {
        let files = self.files.get_untracked();
        let concerned = files.into_iter().filter(|file| match closing {
            Closing::File(id) => file.id == id,
            Closing::Root(id) => file.root == id,
            Closing::Window => true,
        });
        let unsaved: Vec<_> = concerned.filter(|file| file.unsaved.get_untracked()).collect();
        if unsaved.is_empty() {
            self.finish_closing(closing);
            return true;
        }
        self.question.set(Some(Question { closing, files: unsaved }));
        false
    }

    pub fn cancel_closing(self) {
        self.question.set(None);
        self.return_keyboard();
    }

    pub fn discard_and_close(self) {
        if let Some(question) = self.question.get_untracked() {
            self.question.set(None);
            self.finish_closing(question.closing);
        }
    }

    /// Close once every file is on disk. If one is not, everything stays.
    pub fn save_and_close(self) {
        let Some(Question { closing, files }) = self.question.get_untracked() else { return };
        let (left, failed) = (Rc::new(Cell::new(files.len())), Rc::new(Cell::new(None)));
        for file in &files {
            let (id, left, failed) = (file.id, left.clone(), failed.clone());
            file.save(move |saved| {
                if !saved {
                    failed.set(Some(id));
                }
                left.set(left.get() - 1);
                // It may have been cancelled meanwhile.
                let is_asked =
                    self.question.with_untracked(|now| now.as_ref().is_some_and(|now| now.closing == closing));
                if left.get() > 0 || !is_asked {
                    return;
                }
                self.question.set(None);
                match failed.get() {
                    Some(id) => self.show_file(id),
                    None => _ = self.close(closing),
                }
            });
        }
    }

    fn finish_closing(self, closing: Closing) {
        match closing {
            Closing::File(id) => self.drop_files(|file| file.id == id),
            Closing::Root(id) => {
                self.drop_files(|file| file.root == id);
                let Some(root) = self.root(id) else { return };
                self.roots.update(|roots| roots.retain(|root| root.id != id));
                self.tree.forget(&root.path);
                // Its row and the question about it still have to go.
                Timer::next_frame(move || root.scope.dispose());
            }
            Closing::Window => self.window.close(),
        }
    }

    fn drop_files(self, dropped: impl Fn(&OpenFile) -> bool) {
        let files = self.files.get_untracked();
        let at = files.iter().position(|file| Some(file.id) == self.active.get_untracked()).unwrap_or(0);
        let (gone, kept): (Vec<_>, Vec<_>) = files.into_iter().partition(|file| dropped(file));
        let is_active_gone = gone.iter().any(|file| Some(file.id) == self.active.get_untracked());
        let next = kept.get(at.min(kept.len().saturating_sub(1))).map(|file| file.id);
        self.files.set(kept);
        if is_active_gone {
            self.active.set(None);
            match next {
                Some(next) => self.show_file(next),
                None => self.tree.focus(),
            }
        }
        // Their views still have to go.
        Timer::next_frame(move || gone.iter().for_each(|file| file.close()));
    }
}
