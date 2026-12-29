//! The repositories in the open folders: what is known of each, when Git is asked again and
//! what is done to them.
//!
//! Every repository belongs to one root and is known by its folder, never by its name.
//! Nothing here starts Git in a folder that is not trusted. The watch tells when something
//! that matters to Git has changed, and nothing asks in between.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use floem::prelude::*;
use floem::views::editor::text_document::TextDocument;
use ignore::gitignore::Gitignore;

use crate::app::{App, Ask, Choice, Id, Question, Root, Tab, background, next_id};
use crate::arrange::hold_all;
use crate::disk;
use crate::editor::OpenFile;
use crate::files;
use crate::git::{self, Change, Name, Place, Problem, Push, Remotes, Stamp, Status, Stop, Target, What};
use crate::theme::Weight;

/// So many repositories are looked at at once, however many there are.
const AT_ONCE: usize = 4;
/// While changes keep coming, Git is asked no more often than this, and is idle for four
/// times as long as it was busy.
const PAUSE: Duration = Duration::from_millis(400);
/// The first look at a folder waits until the window has shown it.
const LATER: Duration = Duration::from_millis(60);

/// Each changed file, and nothing for a folder that has one somewhere in it.
pub type Marks = HashMap<PathBuf, Option<What>>;

/// What was done last, or why it was not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    pub is_problem: bool,
    pub needs_terminal: bool,
}

/// Something that Git is doing to a repository. There is one at a time.
pub struct Work {
    pub what: String,
    stop: Arc<Stop>,
}

impl Work {
    pub fn stop(&self) {
        self.stop.stop();
    }
}

pub struct Repo {
    pub id: Id,
    pub root: Rc<Root>,
    /// Resolved. The top of its working tree.
    pub folder: PathBuf,
    program: PathBuf,
    is_allowed: Arc<AtomicBool>,
    /// Nothing before Git has said that it is one.
    place: RefCell<Option<Place>>,
    pub scope: Scope,
    /// Nothing until the first answer, and while Git cannot read it.
    pub status: RwSignal<Option<Rc<Status>>>,
    pub problem: RwSignal<Option<String>>,
    marks: RwSignal<Rc<Marks>>,
    pub remotes: RwSignal<Option<Rc<Remotes>>>,
    pub ignored: RwSignal<Arc<Gitignore>>,
    /// What that was made of.
    rules: RefCell<String>,
    pub work: RwSignal<Option<Rc<Work>>>,
    pub said: RwSignal<Option<Said>>,
    /// The commit message, kept until there is a commit.
    pub message: Rc<TextDocument>,
    pub has_message: RwSignal<bool>,
    /// What would be committed, as the user has seen it.
    seen: RefCell<Stamp>,
    /// It is something else now, and a message has been begun for what it was.
    pub is_changed: RwSignal<bool>,
    reading: RefCell<Option<(Arc<Stop>, Instant)>>,
    /// Something happened that the last answer may not know of.
    is_due: Cell<bool>,
    is_waiting: Cell<bool>,
    needs_remotes: Cell<bool>,
    /// When the last look ended, and how long it took.
    last: Cell<Option<(Instant, Duration)>>,
}

/// What Git says about a repository.
struct Look {
    place: Place,
    status: Status,
    marks: Marks,
    ignored: (String, Gitignore),
    remotes: Option<Remotes>,
}

/// What a change of the index comes from.
enum By<'a> {
    Others,
    /// From here, about these files.
    Us(&'a [Name]),
    /// From here, about all of it.
    UsAll,
}

impl Repo {
    fn new(root: Rc<Root>, folder: PathBuf, program: PathBuf, is_allowed: Arc<AtomicBool>) -> Rc<Self> {
        let scope = root.scope.create_child();
        let message = scope.enter(|| Rc::new(TextDocument::new(scope, "")));
        let repo = Rc::new(Self {
            id: next_id(),
            root,
            folder,
            program,
            is_allowed,
            place: RefCell::default(),
            scope,
            status: scope.create_rw_signal(None),
            problem: scope.create_rw_signal(None),
            marks: scope.create_rw_signal(Rc::default()),
            remotes: scope.create_rw_signal(None),
            ignored: scope.create_rw_signal(Arc::new(Gitignore::empty())),
            rules: RefCell::default(),
            work: scope.create_rw_signal(None),
            said: scope.create_rw_signal(None),
            message,
            has_message: scope.create_rw_signal(false),
            seen: RefCell::default(),
            is_changed: scope.create_rw_signal(false),
            reading: RefCell::default(),
            is_due: Cell::default(),
            is_waiting: Cell::default(),
            needs_remotes: Cell::default(),
            last: Cell::default(),
        });
        let typed = Rc::downgrade(&repo);
        repo.message.add_on_update(move |_| {
            if let Some(repo) = typed.upgrade() {
                let has_message = !repo.message_text().trim().is_empty();
                if has_message != repo.has_message.get_untracked() {
                    repo.has_message.set(has_message);
                    // A message is about what is there when it is begun.
                    repo.accept();
                }
            }
        });
        repo
    }

    pub fn name(&self) -> String {
        disk::name(&self.folder)
    }

    pub fn message_text(&self) -> String {
        use floem::views::editor::text::Document;
        String::from(&self.message.text())
    }

    fn clear_message(&self) {
        use floem::views::editor::core::cursor::CursorAffinity;
        use floem::views::editor::core::editor::EditType;
        use floem::views::editor::core::selection::Selection;
        use floem::views::editor::text::Document;
        self.message.edit_single(
            Selection::region(0, self.message.text().len(), CursorAffinity::Backward),
            "",
            EditType::Delete,
        );
    }

    fn stamp(&self) -> Stamp {
        self.status.with_untracked(|status| status.as_ref().map(|status| status.stamp()).unwrap_or_default())
    }

    /// What is staged now is what the user means.
    pub fn accept(&self) {
        self.seen.replace(self.stamp());
        self.is_changed.set(false);
    }

    fn take(&self, look: Look, by: &By) {
        self.place.replace(Some(look.place));
        self.last_problem(None);
        let new = look.status.stamp();
        if *self.rules.borrow() != look.ignored.0 {
            self.rules.replace(look.ignored.0);
            self.ignored.set(Arc::new(look.ignored.1));
        }
        if self.status.with_untracked(|old| old.as_deref() != Some(&look.status)) {
            self.status.set(Some(Rc::new(look.status)));
            self.marks.set(Rc::new(look.marks));
        }
        if let Some(remotes) = look.remotes {
            self.needs_remotes.set(false);
            if self.remotes.with_untracked(|old| old.as_deref() != Some(&remotes)) {
                self.remotes.set(Some(Rc::new(remotes)));
            }
        }
        let is_ours = match by {
            By::Others => false,
            By::Us(names) => !self.is_changed.get_untracked() && new.differs_only_in(&self.seen.borrow(), names),
            By::UsAll => true,
        };
        if is_ours || !self.has_message.get_untracked() || *self.seen.borrow() == new {
            self.seen.replace(new);
            self.is_changed.set(false);
        } else {
            self.is_changed.set(true);
        }
    }

    fn last_problem(&self, problem: Option<String>) {
        if self.problem.with_untracked(|old| *old != problem) {
            self.problem.set(problem);
        }
    }

    fn fail(&self, problem: &Problem) {
        if *problem == Problem::Stopped {
            return;
        }
        self.place.replace(None);
        self.last_problem(Some(problem.text()));
        if self.status.with_untracked(Option::is_some) {
            self.status.set(None);
            self.marks.set(Rc::default());
        }
    }

    /// Where to ask Git about it, once that is known to work.
    pub fn place(&self) -> Option<Place> {
        self.place.borrow().clone()
    }

    /// When Git was last asked how it is.
    #[cfg(test)]
    pub fn looked(&self) -> Option<Instant> {
        self.last.get().map(|(end, _)| end)
    }

    pub fn is_busy(&self) -> bool {
        self.work.with_untracked(Option::is_some)
    }

    /// Everything about it that Git needs away from this thread.
    fn looker(&self) -> impl FnOnce(&Stop) -> Result<Look, Problem> + Send + 'static {
        let (known, program, folder) = (self.place.borrow().clone(), self.program.clone(), self.folder.clone());
        let (is_allowed, needs_remotes) = (self.is_allowed.clone(), self.needs_remotes.get());
        move |stop| {
            let place = match known {
                Some(place) => place,
                None => Place::open(program, folder, is_allowed, stop)?,
            };
            let status = place.status(stop)?;
            let remotes = if needs_remotes { Some(place.remotes(stop)?) } else { None };
            Ok(Look { marks: marks(&place.folder, &status), ignored: place.ignored(), place, status, remotes })
        }
    }
}

/// Where the changed files are, and what is around them.
fn marks(folder: &Path, status: &Status) -> Marks {
    let mut marks = Marks::new();
    for change in &status.changes {
        let Some(path) = change.name.path().map(|path| folder.join(path)) else { continue };
        for around in path.ancestors().skip(1).take_while(|around| around.starts_with(folder)) {
            // What is around this one is known already.
            if marks.insert(around.to_owned(), None).is_some() {
                break;
            }
        }
        marks.insert(path, change.unstaged.or(change.staged));
    }
    marks
}

/// What is known of the repositories in one root.
#[derive(Clone)]
pub enum Found {
    Looking,
    /// Git is not installed.
    NoGit,
    /// There is none, or only one around the root, which is not touched.
    Nothing {
        around: Option<PathBuf>,
    },
    Repositories(Vec<Rc<Repo>>),
}

/// A line of the list to choose from: a repository, or a root without one.
#[derive(Clone)]
pub struct Entry {
    pub id: Id,
    pub root: Rc<Root>,
    pub folder: PathBuf,
    /// As much of the path as tells it from the others.
    pub hint: String,
    pub repo: Option<Rc<Repo>>,
}

#[derive(Clone, Copy)]
pub struct Repos {
    found: RwSignal<HashMap<Id, Found>>,
    /// Ends with the trust of each root.
    allowed: RwSignal<HashMap<Id, Arc<AtomicBool>>>,
}

impl Repos {
    pub fn new() -> Self {
        Self { found: RwSignal::new(HashMap::new()), allowed: RwSignal::new(HashMap::new()) }
    }

    pub fn of_root(self, root: Id) -> Option<Found> {
        self.found.with(|found| found.get(&root).cloned())
    }

    pub fn all(self) -> Vec<Rc<Repo>> {
        self.found.with(|found| {
            let of = |found: &Found| if let Found::Repositories(all) = found { all.clone() } else { Vec::new() };
            found.values().flat_map(of).collect()
        })
    }

    fn all_untracked(self) -> Vec<Rc<Repo>> {
        Effect::untrack(|| self.all())
    }

    /// The one that this file or folder is in.
    pub fn of_path(self, path: &Path) -> Option<Rc<Repo>> {
        // One can be in another.
        let around = self.all().into_iter().filter(|repo| path.starts_with(&repo.folder));
        around.max_by_key(|repo| repo.folder.components().count())
    }

    /// What the tree shows beside a name. A folder with a change somewhere in it has a mark
    /// without a kind.
    pub fn mark(self, path: &Path) -> Option<Option<What>> {
        self.of_path(path)?.marks.with(|marks| marks.get(path).copied())
    }
}

/// How many look right now.
static LOOKING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// Do this when it is its turn.
fn in_turn<T>(work: impl FnOnce() -> T) -> T {
    let mut looking = LOOKING.1.wait_while(LOOKING.0.lock().unwrap(), |looking| *looking >= AT_ONCE).unwrap();
    *looking += 1;
    drop(looking);
    let done = work();
    *LOOKING.0.lock().unwrap() -= 1;
    LOOKING.1.notify_one();
    done
}

/// The repositories in a root: the root itself, or else those right in it. Only looks at
/// names, and nothing above the root is ever taken.
fn discover(root: &Path) -> (Vec<PathBuf>, Option<PathBuf>) {
    let has_one = |folder: &Path| folder.join(".git").exists();
    if has_one(root) {
        return (vec![root.to_owned()], None);
    }
    let folders = std::fs::read_dir(root).into_iter().flatten().filter_map(Result::ok);
    let folders = folders.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())).map(|entry| entry.path());
    let mut found: Vec<_> = folders.filter(|folder| has_one(folder)).collect();
    found.sort();
    let around = root.ancestors().skip(1).find(|folder| has_one(folder)).map(Path::to_owned);
    (found, around)
}

impl App {
    /// Look for repositories in each root that is trusted, and forget them with the trust.
    pub fn follow_trust(self) {
        Effect::new(move |_| {
            let trusted: Vec<_> =
                self.roots.with(|roots| roots.iter().filter(|root| root.trust.get() == Some(true)).cloned().collect());
            let ids: Vec<_> = trusted.iter().map(|root: &Rc<Root>| root.id).collect();
            let known: Vec<_> = self.repos.allowed.with_untracked(|allowed| allowed.keys().copied().collect());
            known.into_iter().filter(|id| !ids.contains(id)).for_each(|id| self.forget_repositories(id));
            for root in trusted {
                if self.repos.allowed.with_untracked(|allowed| allowed.contains_key(&root.id)) {
                    continue;
                }
                self.repos.allowed.update(|allowed| _ = allowed.insert(root.id, Arc::new(AtomicBool::new(true))));
                self.repos.found.update(|found| _ = found.insert(root.id, Found::Looking));
                Timer::after(LATER, move || self.discover(root.id));
            }
        });
    }

    /// No Git starts there from here on, and what only looks ends.
    fn forget_repositories(self, root: Id) {
        self.repos.allowed.update(|allowed| {
            if let Some(allowed) = allowed.remove(&root) {
                allowed.store(false, SeqCst);
            }
        });
        let gone = self.repos.found.try_update(|found| found.remove(&root)).flatten();
        if let Some(Found::Repositories(gone)) = gone {
            self.drop_repositories(gone);
        }
    }

    fn drop_repositories(self, gone: Vec<Rc<Repo>>) {
        for repo in &gone {
            if let Some((stop, _)) = repo.reading.take() {
                stop.stop();
            }
        }
        self.drop_tabs(|tab| matches!(tab, Tab::Diff(diff) if gone.iter().any(|repo| repo.id == diff.repo.id)));
        // Their views still have to go.
        Timer::next_frame(move || gone.iter().for_each(|repo| repo.scope.dispose()));
    }

    /// Look which repositories are in a root. Those that are known already stay as they are.
    pub fn discover(self, root: Id) {
        // Either can be gone by now, and the window as well.
        let allowed = self.repos.allowed.try_get_untracked().and_then(|allowed| allowed.get(&root).cloned());
        let (Some(is_allowed), Some(root)) = (allowed.clone(), allowed.and_then(|_| self.root(root))) else { return };
        let path = root.path.clone();
        background(
            root.scope,
            move || (git::find(), discover(&path)),
            move |(program, (folders, around))| {
                let old = match self.repos.found.with_untracked(|found| found.get(&root.id).cloned()) {
                    Some(Found::Repositories(old)) => old,
                    Some(_) => Vec::new(),
                    // The trust has ended meanwhile.
                    None => return,
                };
                let Some(program) = program else {
                    self.repos.found.update(|found| _ = found.insert(root.id, Found::NoGit));
                    return self.drop_repositories(old);
                };
                let known = |folder: &PathBuf| old.iter().find(|repo| repo.folder == *folder).cloned();
                let make = |folder: PathBuf| Repo::new(root.clone(), folder, program.clone(), is_allowed.clone());
                let now: Vec<_> =
                    folders.into_iter().map(|folder| known(&folder).unwrap_or_else(|| make(folder))).collect();
                let is_gone = |repo: &&Rc<Repo>| now.iter().all(|other| other.id != repo.id);
                let gone: Vec<_> = old.iter().filter(is_gone).cloned().collect();
                if gone.iter().any(|repo| repo.is_busy()) {
                    // Git is still at work in it, and ends by itself soon.
                    Timer::after(Duration::from_secs(1), move || self.discover(root.id));
                    return;
                }
                let found = if now.is_empty() { Found::Nothing { around } } else { Found::Repositories(now.clone()) };
                let is_same = old.len() == now.len() && old.iter().zip(&now).all(|(old, new)| old.id == new.id);
                if !is_same || now.is_empty() {
                    self.repos.found.update(|all| _ = all.insert(root.id, found));
                }
                self.drop_repositories(gone);
                now.iter().for_each(|repo| self.refresh(repo));
            },
        );
    }

    /// Everything there is to choose from, in the order of the roots.
    pub fn entries(self) -> Vec<Entry> {
        let mut entries = Vec::new();
        for root in self.roots.get() {
            match self.repos.of_root(root.id) {
                Some(Found::Repositories(all)) => entries.extend(all.into_iter().map(|repo| Entry {
                    id: repo.id,
                    root: root.clone(),
                    folder: repo.folder.clone(),
                    hint: String::new(),
                    repo: Some(repo),
                })),
                _ => {
                    let (id, folder, hint) = (root.id, root.path.clone(), String::new());
                    entries.push(Entry { id, root, folder, hint, repo: None });
                }
            }
        }
        let hints = disk::hints(&entries.iter().map(|entry| entry.folder.clone()).collect::<Vec<_>>());
        entries.iter_mut().zip(hints).for_each(|(entry, hint)| entry.hint = hint);
        entries
    }

    /// The repository of what is in front, or the only one there is.
    pub fn repo_in_use(self) -> Option<Rc<Repo>> {
        let path = match self.current_tab() {
            Some(Tab::File(file)) => Some(file.path.get()),
            Some(Tab::Terminal(terminal)) => Some(terminal.folder.get()),
            Some(Tab::Diff(diff)) => return Some(diff.repo.clone()),
            None => None,
        };
        let all = self.repos.all();
        match path.and_then(|path| self.repos.of_path(&path)) {
            None if all.len() == 1 => all.into_iter().next(),
            None if self.source.is_open.get() => self.source.repo(self),
            found => found,
        }
    }

    // Looking again

    /// Ask Git now. If it is answering already, it is asked once more after that.
    pub fn refresh(self, repo: &Rc<Repo>) {
        repo.is_due.set(true);
        // What was started tells of the end by itself.
        if repo.is_busy() || repo.reading.borrow().is_some() {
            return;
        }
        repo.is_due.set(false);
        let (stop, since) = (Arc::new(Stop::default()), Instant::now());
        repo.reading.replace(Some((stop.clone(), since)));
        let (look, repo) = (repo.looker(), repo.clone());
        let own = stop.clone();
        background(
            repo.scope,
            move || in_turn(|| look(&stop)),
            move |found| {
                // Something else was more important, and it has looked by itself.
                if !repo.reading.borrow().as_ref().is_some_and(|(stop, _)| Arc::ptr_eq(stop, &own)) {
                    return;
                }
                repo.reading.take();
                repo.last.set(Some((Instant::now(), since.elapsed())));
                match found {
                    Ok(look) => {
                        repo.take(look, &By::Others);
                        self.look_at_diffs(&repo);
                    }
                    Err(problem) => repo.fail(&problem),
                }
                if repo.is_due.get() {
                    self.refresh_soon(&repo);
                }
            },
        );
    }

    /// Ask Git once things have calmed down, or at least now and then if they do not.
    fn refresh_soon(self, repo: &Rc<Repo>) {
        repo.is_due.set(true);
        if repo.is_waiting.get() || repo.is_busy() || repo.reading.borrow().is_some() {
            return;
        }
        let wait = repo.last.get().map_or(Duration::ZERO, |(end, took)| {
            (end + PAUSE.max(took * 4)).saturating_duration_since(Instant::now())
        });
        repo.is_waiting.set(true);
        let repo = repo.clone();
        Timer::after(wait, move || {
            repo.is_waiting.set(false);
            if repo.status.try_get_untracked().is_some() && repo.is_due.get() {
                self.refresh(&repo);
            }
        });
    }

    /// The user wants to know how it is, or has been somewhere else.
    pub fn refresh_all(self) {
        for repo in self.repos.all_untracked() {
            // One that got stuck is not waited for.
            if let Some((stop, since)) = &*repo.reading.borrow()
                && since.elapsed() > Duration::from_secs(10)
            {
                stop.stop();
            }
            self.refresh(&repo);
        }
        // Git may be there by now, or a repository.
        let without = self.repos.found.with_untracked(|found| {
            let is_empty = |found: &Found| matches!(found, Found::NoGit | Found::Nothing { .. });
            found.iter().filter(|(_, found)| is_empty(found)).map(|(id, _)| *id).collect::<Vec<_>>()
        });
        without.into_iter().for_each(|root| self.discover(root));
    }

    /// The watch has seen something that matters to Git in these repositories, and whether
    /// that was in their settings. What is right in these roots may be another repository now,
    /// or none.
    pub fn repositories_changed(self, changed: &HashMap<PathBuf, bool>, are_all: bool, roots: &HashSet<PathBuf>) {
        for repo in self.repos.all_untracked() {
            let settings = changed.get(&repo.folder);
            if settings.is_some() || are_all {
                if repo.remotes.with_untracked(Option::is_some) && settings != Some(&false) {
                    repo.needs_remotes.set(true);
                }
                self.refresh_soon(&repo);
            }
        }
        for root in self.roots.get_untracked() {
            if roots.contains(&root.path) || are_all {
                self.discover(root.id);
            }
        }
    }

    /// The remotes are read once someone wants to see them.
    pub fn need_remotes(self, repo: &Rc<Repo>) {
        if repo.remotes.with_untracked(Option::is_none) && !repo.needs_remotes.replace(true) {
            self.refresh(repo);
        }
    }

    // Doing something

    /// Let Git do this to one repository, and look at it again after that. One thing at a
    /// time. `then` hears of it if it worked, and otherwise the reason is shown.
    fn operate<T: Send + 'static>(
        self,
        repo: &Rc<Repo>,
        what: impl Into<String>,
        names: Option<Vec<Name>>,
        work: impl FnOnce(&Place, &Stop) -> Result<T, Problem> + Send + 'static,
        then: impl FnOnce(Result<T, Problem>) + 'static,
    ) {
        let place = repo.place.borrow().clone();
        let Some(place) = place.filter(|_| !repo.is_busy() && repo.root.trust.get_untracked() == Some(true)) else {
            return then(Err(Problem::Stopped));
        };
        // Its answer would be out of date.
        if let Some((stop, _)) = repo.reading.take() {
            stop.stop();
        }
        let stop = Arc::new(Stop::default());
        repo.work.set(Some(Rc::new(Work { what: what.into(), stop: stop.clone() })));
        repo.said.set(None);
        repo.needs_remotes.set(repo.needs_remotes.get() || repo.remotes.with_untracked(Option::is_some));
        let (look, repo) = (repo.looker(), repo.clone());
        let work = move || {
            let done = work(&place, &stop);
            (done, look(&Stop::default()))
        };
        background(repo.scope, work, move |(done, look)| {
            repo.work.set(None);
            repo.is_due.set(false);
            let by = names.as_deref().map_or(By::UsAll, By::Us);
            // What failed was not done, so whatever is different was done by someone else.
            let by = if done.is_ok() { by } else { By::Others };
            match look {
                Ok(look) => repo.take(look, &by),
                Err(problem) => repo.fail(&problem),
            }
            if let Err(problem) = &done {
                let needs_terminal = matches!(problem, Problem::Failed { needs_terminal: true, .. });
                repo.said.set(Some(Said { text: problem.text(), is_problem: true, needs_terminal }));
            }
            then(done);
            self.look_at_diffs(&repo);
        });
    }

    fn say(self, repo: &Repo, text: impl Into<String>) {
        repo.said.set(Some(Said { text: text.into(), is_problem: false, needs_terminal: false }));
    }

    pub fn ask_git(self, what: String, details: String, choices: Vec<Choice>) {
        self.question.set(Some(Question::Ask(Ask { what, details, is_careful: true, choices })));
    }

    /// Stage these as they are on disk now. For one in conflict that says that it is solved,
    /// so there is a question before it.
    pub fn stage(self, repo: &Rc<Repo>, changes: &[Change]) {
        // Git would add another repository as a link that nobody else can follow.
        let changes: Vec<_> = changes.iter().filter(|change| !change.is_repository).cloned().collect();
        let names = names_of(&changes);
        if names.is_empty() {
            return;
        }
        let (own, app) = (repo.clone(), self);
        let stage = move || {
            let (what, given) = (format!("Staging {}", count(names.len())), names.clone());
            app.operate(&own, what, Some(names.clone()), move |place, stop| place.stage(&given, stop), |_| ());
        };
        let conflicts: Vec<_> = changes.iter().filter(|change| change.unstaged == Some(What::Conflict)).collect();
        if conflicts.is_empty() {
            return stage();
        }
        let what = format!("Mark {} as resolved in {}?", count(conflicts.len()), repo.name());
        let files = conflicts.iter().map(|change| change.name.text()).collect::<Vec<_>>().join("\n");
        let details = format!(
            "{files}\n\nWhat is on disk now is staged. Git no longer keeps both versions apart after that, so look that no marks of the conflict are left."
        );
        self.ask_git(what, details, vec![("Mark as Resolved".into(), Weight::Primary, Rc::new(stage))]);
    }

    pub fn unstage(self, repo: &Rc<Repo>, changes: &[Change]) {
        let names = names_of(changes);
        if names.is_empty() {
            return;
        }
        let (what, given) = (format!("Unstaging {}", count(names.len())), names.clone());
        self.operate(repo, what, Some(names), move |place, stop| place.unstage(&given, stop), |_| ());
    }

    /// Why there can be no commit right now.
    pub fn problem_with_commit(self, repo: &Repo) -> Option<String> {
        let status = repo.status.get()?;
        let is_any = |is_it: fn(&Change) -> bool| status.changes.iter().any(is_it);
        if is_any(|change| change.unstaged == Some(What::Conflict)) {
            Some("Resolve the conflicts first".into())
        } else if !is_any(|change| change.staged.is_some()) {
            Some("Stage something first".into())
        } else if repo.is_changed.get() {
            Some("What is staged has changed. Look at it again first".into())
        } else if !repo.has_message.get() {
            Some("Write a message first".into())
        } else if repo.work.with(Option::is_some) {
            Some("Git is busy".into())
        } else {
            None
        }
    }

    /// Commit what is staged, exactly as it was seen. Nothing else is staged for it.
    pub fn commit(self, repo: &Rc<Repo>) {
        if Effect::untrack(|| self.problem_with_commit(repo)).is_some() {
            return;
        }
        let (message, seen) = (repo.message_text(), repo.seen.borrow().clone());
        let (own, given) = (repo.clone(), message.clone());
        self.operate(
            repo,
            "Committing",
            None,
            move |place, stop| place.commit(&message, &seen, stop),
            move |done| {
                match done {
                    Ok(()) => {
                        // Someone may have gone on typing for the next one.
                        if own.message_text() == given {
                            own.clear_message();
                        }
                        own.accept();
                        let status = own.status.get_untracked().unwrap_or_default();
                        let commit = status.head.as_ref().and_then(|head| head.get(..7)).unwrap_or_default().to_owned();
                        let onto = status.branch.as_ref().map(|branch| format!(" to {branch}")).unwrap_or_default();
                        self.say(&own, format!("Committed {commit}{onto}."));
                    }
                    Err(Problem::Changed(_)) => {
                        own.is_changed.set(true);
                        own.said.set(None);
                    }
                    Err(_) => {}
                }
            },
        );
    }

    pub fn fetch(self, repo: &Rc<Repo>, remote: String) {
        let (own, given) = (repo.clone(), remote.clone());
        self.operate(
            repo,
            format!("Fetching from {remote}"),
            None,
            move |place, stop| place.fetch(&given, stop),
            move |done| {
                if done.is_ok() {
                    self.say(&own, format!("Fetched from {remote}."));
                }
            },
        );
    }

    /// Files with edits are saved first, if the user wants that. While Git writes, nothing
    /// that is open is written or read here.
    pub fn pull(self, repo: &Rc<Repo>) {
        let Some(branch) = repo.status.get_untracked().and_then(|status| status.branch.clone()) else { return };
        let is_in = |file: &Rc<OpenFile>| file.path.with_untracked(|path| path.starts_with(&repo.folder));
        let files: Vec<_> = self.open_files().into_iter().filter(is_in).collect();
        let unsaved: Vec<_> = files.iter().filter(|file| file.unsaved.get_untracked()).cloned().collect();
        let own = repo.clone();
        let pull = move || {
            let (own, files, branch) = (own.clone(), files.clone(), branch.clone());
            let held = files.clone();
            hold_all(&files, move || {
                let (given, told) = (branch.clone(), own.clone());
                let before = own.status.with_untracked(|status| status.as_ref().map(|status| status.head.clone()));
                self.operate(
                    &own,
                    format!("Pulling into {branch}"),
                    None,
                    move |place, stop| place.pull(&given, stop),
                    move |done| {
                        held.iter().for_each(|file| file.release(None));
                        if done.is_ok() {
                            let is_new =
                                told.status.with_untracked(|status| status.as_ref().map(|status| status.head.clone()))
                                    != before;
                            self.say(
                                &told,
                                if is_new {
                                    format!("Pulled into {branch}.")
                                } else {
                                    format!("There was nothing new for {branch}.")
                                },
                            );
                        }
                    },
                );
            });
        };
        if unsaved.is_empty() {
            return pull();
        }
        let what = format!("Save {} before the pull?", count(unsaved.len()));
        let names: Vec<_> = unsaved.iter().map(|file| disk::shown(&file.path.get_untracked())).collect();
        let details = format!(
            "{}\n\nA pull into {} writes files. With these saved, Git refuses the pull instead of writing over them.",
            names.join("\n"),
            repo.name()
        );
        let save = move || {
            let left = Rc::new(Cell::new(unsaved.len()));
            for file in &unsaved {
                let (left, all, pull) = (left.clone(), unsaved.clone(), pull.clone());
                file.save(move |_| {
                    left.set(left.get() - 1);
                    // One that was not saved says so itself.
                    if left.get() == 0 && all.iter().all(|file| !file.unsaved.get_untracked()) {
                        pull();
                    }
                });
            }
        };
        self.ask_git(what, details, vec![("Save and Pull".into(), Weight::Primary, Rc::new(save))]);
    }

    /// Push the current branch to where it belongs, or ask where that is.
    pub fn push(self, repo: &Rc<Repo>) {
        let Some(branch) = repo.status.get_untracked().and_then(|status| status.branch.clone()) else { return };
        let (own, of) = (repo.clone(), branch.clone());
        // Both can have been changed in a terminal.
        self.operate(
            repo,
            "Looking at the remotes",
            None,
            |place, stop| place.remotes(stop),
            move |remotes| {
                let Ok(remotes) = remotes else { return };
                match remotes.push(&of) {
                    Push::To(target) => self.push_to(&own, branch.clone(), target),
                    Push::NoRemote => {
                        let text = "This repository has no remote. In a terminal, add one with git remote add.";
                        own.said.set(Some(Said { text: text.into(), is_problem: true, needs_terminal: true }));
                    }
                    Push::Ask(targets) => self.ask_where(&own, &branch, &remotes, targets),
                }
            },
        );
    }

    fn ask_where(self, repo: &Rc<Repo>, branch: &str, remotes: &Remotes, targets: Vec<Target>) {
        let follows = remotes.follows(branch).map(|(remote, theirs)| format!("{remote}/{theirs}"));
        let mut details = match follows {
            Some(follows) => format!("{branch} follows {follows}, which has another name."),
            None => format!("{branch} is not on a remote yet."),
        };
        let mut known: Vec<&str> = targets.iter().map(|target| target.remote.as_str()).collect();
        known.dedup();
        for remote in known {
            details += &format!("\n\n{remote} is\n{}", remotes.address(remote));
        }
        if targets.iter().any(|target| target.is_new) {
            details += &format!(
                "\n\nA push to a new branch makes it there for all who can see that repository. {branch} follows it from then on, so that later pushes and pulls need no question."
            );
        }
        let what = format!("Where should {branch} of {} be pushed?", repo.name());
        let choice = |target: Target| -> Choice {
            let (repo, branch) = (repo.clone(), branch.to_owned());
            let weight = if target.is_new { Weight::Primary } else { Weight::Plain };
            let label = format!("Push to {}/{}", target.remote, target.branch);
            (label, weight, Rc::new(move || self.push_to(&repo, branch.clone(), target.clone())))
        };
        self.ask_git(what, details, targets.into_iter().rev().map(choice).collect());
    }

    fn push_to(self, repo: &Rc<Repo>, branch: String, target: Target) {
        let to = format!("{}/{}", target.remote, target.branch);
        let (own, said) = (repo.clone(), format!("Pushed {branch} to {to}."));
        let push = move |place: &Place, stop: &Stop| place.push(&branch, &target, stop);
        self.operate(repo, format!("Pushing to {to}"), None, push, move |done| {
            if done.is_ok() {
                self.say(&own, said);
            }
        });
    }

    /// Show a page of GitHub in the browser of the user.
    pub fn browse(self, address: String) {
        background(
            self.scope,
            move || files::browse(&address),
            move |result| {
                if let Err(why) = result {
                    self.notice.set(Some(format!("The browser did not open. {why}")));
                }
            },
        );
    }

    /// The first repository of a root, or of all, in which Git is still doing something.
    pub fn busy_repo(self, root: Option<Id>) -> Option<Rc<Repo>> {
        let is_meant = |repo: &Rc<Repo>| root.is_none_or(|root| repo.root.id == root) && repo.is_busy();
        self.repos.all_untracked().into_iter().find(is_meant)
    }
}

/// Both names of one that was renamed, as both are in the index.
fn names_of(changes: &[Change]) -> Vec<Name> {
    changes.iter().flat_map(|change| [Some(change.name.clone()), change.from.clone()]).flatten().collect()
}

pub fn count(files: usize) -> String {
    if files == 1 { "1 file".into() } else { format!("{files} files") }
}
