//! Making, renaming, moving, copying and recycling, as the window sees it. A menu, a key,
//! the clipboard and a drop all come through here, so they ask the same questions, and
//! what is open follows a file in the same way.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use floem::Clipboard;
use floem::prelude::*;

use crate::app::{App, Ask, Choice, Id, Question, Root, Tab, background, next_id};
use crate::clip;
use crate::disk::{self, Entry, Kind};
use crate::editor::OpenFile;
use crate::explorer::Naming;
use crate::files::{self, How, Outcome, Plan, Problem, Progress, Step};
use crate::theme::{Weight, button, icon, icons, raised, shortened};

/// What takes longer than this is shown while it goes on.
const SOON: Duration = Duration::from_millis(400);
/// How many names a message has at most.
const NAMES: usize = 6;

/// Something that is being done to files.
pub struct Job {
    id: Id,
    what: String,
    progress: Arc<Progress>,
    is_slow: Cell<bool>,
}

/// What came of it.
#[derive(Default)]
struct Done {
    /// What is somewhere else now, and from where.
    moved: Vec<Step>,
    /// What there is to see: the new names of all of it.
    made: Vec<PathBuf>,
    gone: Vec<PathBuf>,
    failed: Vec<Problem>,
    /// What stays because of the Recycle Bin.
    refused: Vec<PathBuf>,
    links: usize,
    is_stopped: bool,
    files: u64,
}

type Listings = Vec<(PathBuf, Result<Vec<Entry>, String>)>;

fn past(how: How) -> &'static str {
    if how == How::Copy { "copied" } else { "moved" }
}

fn count(paths: &[PathBuf]) -> String {
    match paths {
        [path] => disk::name(path),
        _ => format!("{} items", paths.len()),
    }
}

fn names(paths: &[PathBuf]) -> String {
    let mut names: Vec<_> = paths.iter().take(NAMES).map(|path| disk::name(path)).collect();
    if paths.len() > NAMES {
        names.push(format!("and {} more", paths.len() - NAMES));
    }
    names.join("\n")
}

impl App {
    /// The root that a resolved path is in.
    pub fn root_of(self, path: &Path) -> Option<Rc<Root>> {
        self.roots.with_untracked(|roots| roots.iter().find(|root| path.starts_with(&root.path)).cloned())
    }

    /// A folder with its root in front, as far as that tells more.
    pub fn place_name(self, folder: &Path) -> String {
        let Some(root) = self.root_of(folder) else { return disk::shown(folder) };
        let name = PathBuf::from(self.root_name(&root));
        disk::moved(folder, &root.path, &name).map(|path| path.display().to_string()).unwrap_or_default()
    }

    /// The name of a root, with as much before it as tells it from the others.
    pub fn root_name(self, root: &Root) -> String {
        let paths: Vec<_> = self.roots.with_untracked(|roots| roots.iter().map(|root| root.path.clone()).collect());
        let hint = paths.iter().zip(disk::hints(&paths)).find(|(path, _)| **path == root.path).map(|(_, hint)| hint);
        PathBuf::from(hint.unwrap_or_default()).join(disk::name(&root.path)).display().to_string()
    }

    fn ask(self, ask: Ask) {
        // One question at a time. Nothing has been done yet, so it can be asked for again.
        if self.question.with_untracked(Option::is_some) {
            return self.notice.set(Some("Nothing was done to the files, as there was another question.".into()));
        }
        self.question.set(Some(Question::Ask(ask)));
    }

    // Names

    /// Ask for the name of something new in this folder.
    pub fn begin_new(self, root: &Rc<Root>, folder: PathBuf, kind: Kind) {
        self.sidebar.set(true);
        self.search.close(self);
        self.source.close(self);
        if !self.tree.is_open(&folder) {
            self.tree.read(root, vec![folder.clone()]);
        }
        self.tree.go_to(folder.clone());
        self.tree.naming.set(Some(Naming::new(self.scope, root.clone(), folder, None, kind)));
    }

    pub fn begin_rename(self, path: &Path) {
        let (Some(root), Some(folder)) = (self.root_of(path), path.parent()) else { return };
        if root.path == path {
            return;
        }
        if let Some(entry) = self.tree.entry(path) {
            let naming = Naming::new(self.scope, root, folder.to_owned(), Some(entry.clone()), entry.kind);
            self.tree.naming.set(Some(naming));
        }
    }

    /// Take the name that was typed. Someone who left it for something else does not want
    /// to hear about a name that cannot be.
    pub fn finish_naming(self, naming: &Rc<Naming>, has_left: bool) {
        let is_current = self.tree.naming.with_untracked(|now| now.as_ref().is_some_and(|now| now.id == naming.id));
        if !is_current || naming.is_busy.get() {
            return;
        }
        let name = naming.text.get_untracked();
        let is_same = naming.of.as_ref().is_some_and(|entry| entry.name == name);
        if is_same || name.is_empty() || (has_left && self.tree.problem_with(naming, &name).is_some()) {
            return self.end_naming(!has_left);
        }
        if let Some(problem) = self.tree.problem_with(naming, &name) {
            return naming.problem.set(Some(problem));
        }
        naming.is_busy.set(true);
        let (root, folder, kind, asked) = (naming.root.clone(), naming.folder.clone(), naming.kind, naming.clone());
        let sources: Vec<_> = naming.of.iter().map(|entry| entry.path.clone()).collect();
        let (path, old, inside) = (root.path.clone(), sources.first().cloned(), folder.clone());
        let work = move |_: &Progress| {
            let result = match &old {
                Some(old) => files::rename(&path, old, &name),
                None => files::make(&path, &inside, &name, kind),
            };
            let mut done = Done::default();
            match (result, old) {
                (Ok(to), old) => {
                    done.moved.extend(old.map(|from| Step { from, to: to.clone() }));
                    done.made.push(to);
                }
                (Err(why), old) => done.failed.push(Problem { path: old.unwrap_or(inside), why }),
            }
            done
        };
        let is_new_file = sources.is_empty() && kind == Kind::File;
        self.change("Renaming".into(), sources, folder, work, move |done| {
            asked.is_busy.set(false);
            if let Some(problem) = done.failed.first() {
                let is_asked =
                    self.tree.naming.with_untracked(|now| now.as_ref().is_some_and(|now| now.id == asked.id));
                if is_asked && !has_left {
                    let says = self
                        .explain(&asked.of.iter().map(|entry| entry.path.clone()).collect::<Vec<_>>(), &problem.why);
                    return asked.problem.set(Some(says));
                }
                let name = asked.text.get_untracked();
                self.notice.set(Some(format!("The name {name} was not given. {}", problem.why)));
            }
            self.end_naming(!has_left);
            if let Some(made) = done.made.first().filter(|_| !has_left || is_new_file) {
                self.tree.go_to(made.clone());
                if is_new_file && let Some(root) = self.root_of(made) {
                    self.open_file(&root, made.clone());
                }
            }
        });
    }

    pub fn end_naming(self, to_tree: bool) {
        if let Some(naming) = self.tree.naming.get_untracked() {
            self.tree.naming.set(None);
            naming.end();
        }
        if to_tree {
            self.tree.focus();
        }
    }

    /// A shell keeps the folder it is in from being moved, and Windows does not say that.
    fn explain(self, sources: &[PathBuf], why: &str) -> String {
        let is_in = |folder: &PathBuf| sources.iter().any(|source| folder.starts_with(source));
        let terminals = self.terminals();
        let is_held = terminals.iter().any(|terminal| terminal.is_live() && terminal.folder.with_untracked(is_in));
        if is_held { format!("{why} A terminal was started in it.") } else { why.into() }
    }

    // The clipboard

    /// Put what is chosen in the tree on the clipboard.
    pub fn take(self, how: How) {
        let paths = self.tree.chosen_entries(self);
        if paths.is_empty() {
            return;
        }
        match clip::put(&paths, how) {
            Ok(()) => self.tree.show_cut(if how == How::Move { paths } else { Vec::new() }, clip::turn()),
            Err(why) => self.notice.set(Some(format!("The clipboard could not be used. {why}"))),
        }
    }

    /// Whether something was cut here that is still on the clipboard. That is over now.
    pub fn cancel_cut(self) -> bool {
        let was_cut = self.tree.forget_cut();
        if was_cut == Some(clip::turn()) {
            clip::clear();
        }
        was_cut.is_some()
    }

    pub fn paste(self, root: &Rc<Root>, folder: PathBuf) {
        let (turn, tree) = (clip::turn(), self.tree);
        let Some((sources, how)) = clip::get() else {
            return self.notice.set(Some("There are no files on the clipboard.".into()));
        };
        self.bring(sources, root, folder, how, move || {
            // What was cut can only be moved once.
            if how == How::Move && clip::turn() == turn {
                clip::clear();
                tree.forget_cut();
            }
        });
    }

    pub fn copy_paths(self, paths: &[PathBuf], are_relative: bool) {
        let text = |path: &PathBuf| {
            let root = self.root_of(path).filter(|root| are_relative && root.path != *path);
            let within =
                root.and_then(|root| path.strip_prefix(&root.path).ok().map(|path| path.display().to_string()));
            within.unwrap_or_else(|| disk::shown(path))
        };
        let text = paths.iter().map(text).collect::<Vec<_>>().join("\r\n");
        if Clipboard::set_contents(text).is_err() {
            self.notice.set(Some("The clipboard could not be used.".into()));
        }
    }

    pub fn reveal_in_system(self, path: PathBuf) {
        let name = disk::name(&path);
        background(
            self.scope,
            move || files::reveal(&path),
            move |result| {
                if let Err(why) = result {
                    self.notice.set(Some(format!("{name} could not be shown in File Explorer. {why}")));
                }
            },
        );
    }

    // Moving and copying

    /// Bring all of these into a folder. Everything that needs a decision is asked about
    /// before anything is done. `then` is called if all of it was done.
    pub fn bring(self, sources: Vec<PathBuf>, root: &Rc<Root>, folder: PathBuf, how: How, then: impl Fn() + 'static) {
        let (root, path) = (root.clone(), root.path.clone());
        let work = move || files::plan(&sources, &path, &folder, how);
        background(self.scope, work, move |plan| match plan {
            Ok(plan) => self.ask_about_import(plan, &root, Rc::new(then)),
            Err(why) => self.notice.set(Some(format!("Nothing was {}. {why}", past(how)))),
        });
    }

    fn ask_about_import(self, plan: Plan, root: &Rc<Root>, then: Rc<dyn Fn()>) {
        let all: Vec<_> = plan.steps.iter().map(|step| step.from.clone()).chain(plan.taken.iter().cloned()).collect();
        let from: Vec<_> = all.iter().filter_map(|path| self.root_of(path)).collect();
        let from = from.into_iter().find(|from| from.trust.get_untracked() != Some(true));
        let (Some(from), Some(true)) = (from, root.trust.get_untracked()) else {
            return self.ask_about_names(plan, then);
        };
        let (what, label) = if plan.how == How::Copy { ("Copy", "Copy") } else { ("Move", "Move") };
        self.ask(Ask {
            what: format!("{what} {} into a trusted folder?", count(&all)),
            details: format!(
                "From {}, which is restricted\ninto {}, which is trusted\n\n{}\n\nPrograms may be started in a trusted folder, and they can use or run what is in it.",
                self.root_name(&from), self.place_name(&plan.folder), names(&all)
            ),
            is_careful: true,
            choices: vec![(label.into(), Weight::Primary, Rc::new(move || self.ask_about_names(plan.clone(), then.clone())))],
        });
    }

    fn ask_about_names(self, plan: Plan, then: Rc<dyn Fn()>) {
        if plan.taken.is_empty() {
            return self.carry_out(plan, then);
        }
        let (others, both, also) = (plan.clone(), plan.clone(), then.clone());
        let others = Plan { taken: Vec::new(), ..others };
        let how = past(plan.how);
        let is_one = plan.taken.len() == 1;
        let mut choices: Vec<Choice> = Vec::new();
        if !others.steps.is_empty() {
            let skip = move || self.carry_out(others.clone(), Rc::new(|| ()));
            choices.push((if is_one { "Skip It" } else { "Skip Them" }.into(), Weight::Plain, Rc::new(skip)));
        }
        let keep = move || {
            let (plan, then) = (both.clone(), also.clone());
            background(self.scope, move || plan.keep_both(), move |plan| self.carry_out(plan, then));
        };
        choices.push(("Keep Both".into(), Weight::Primary, Rc::new(keep)));
        let (names_are, it) = if is_one { ("This name is", "It") } else { ("These names are", "They") };
        self.ask(Ask {
            what: format!("{names_are} taken in {}", disk::name(&plan.folder)),
            details: format!("{}\n\n{it} can be {how} under another name. Nothing is replaced.", names(&plan.taken)),
            is_careful: false,
            choices,
        });
    }

    fn carry_out(self, plan: Plan, then: Rc<dyn Fn()>) {
        let how = plan.how;
        let sources: Vec<_> = plan.steps.iter().map(|step| step.from.clone()).collect();
        if sources.is_empty() {
            return self.report_problems(&Done { failed: plan.refused, ..Done::default() }, &[], past(how));
        }
        let what = format!(
            "{} {} to {}",
            if how == How::Copy { "Copying" } else { "Moving" },
            count(&sources),
            self.place_name(&plan.folder)
        );
        let (moving, folder) = (if how == How::Move { sources.clone() } else { Vec::new() }, plan.folder.clone());
        let work = move |progress: &Progress| {
            let Outcome { done, failed, links, is_stopped } = files::carry_out(&plan, progress);
            let made = done.iter().map(|step| step.to.clone()).collect();
            let moved = if how == How::Move { done } else { Vec::new() };
            Done { moved, made, failed, links, is_stopped, files: progress.files.load(Relaxed), ..Done::default() }
        };
        self.change(what, moving, folder, work, move |done| {
            if !done.made.is_empty() {
                self.tree.choose_all(&done.made);
            }
            if done.failed.is_empty() && !done.is_stopped {
                then();
            }
            self.report_problems(done, &sources, past(how));
        });
    }

    // Recycling

    /// Ask whether what is chosen in the tree goes to the Recycle Bin.
    pub fn delete_chosen(self) {
        let paths = self.tree.chosen_entries(self);
        if paths.is_empty() {
            return;
        }
        let is_folder = |path: &PathBuf| self.tree.entry(path).is_some_and(|entry| entry.kind == Kind::Folder);
        let with = if paths.iter().any(is_folder) { "\n\nA folder goes with everything in it." } else { "" };
        let is_lost = |file: &Rc<OpenFile>| {
            let is_in = file.path.with_untracked(|own| paths.iter().any(|path| own.starts_with(path)));
            is_in && file.unsaved.get_untracked()
        };
        let kept = if self.open_files().iter().any(is_lost) {
            "\n\nChanges that are not saved stay here, in their tabs."
        } else {
            ""
        };
        self.ask(Ask {
            what: format!("Move {} to the Recycle Bin?", count(&paths)),
            details: match &paths[..] {
                [path] => format!("{}{with}{kept}", self.place_name(path)),
                _ => format!("{}{with}{kept}", names(&paths)),
            },
            is_careful: false,
            choices: vec![(
                "Move to Recycle Bin".into(),
                Weight::Primary,
                Rc::new(move || self.recycle(paths.clone())),
            )],
        });
    }

    fn recycle(self, paths: Vec<PathBuf>) {
        let (sources, what) = (paths.clone(), format!("Moving {} to the Recycle Bin", count(&paths)));
        let folder = paths[0].parent().unwrap_or(&paths[0]).to_owned();
        let work = move |_: &Progress| {
            let files::Recycled { gone, failed, refused } = files::recycle(&paths);
            Done { gone, failed, refused, ..Done::default() }
        };
        self.change(what, sources.clone(), folder, work, move |done| {
            self.report_problems(done, &sources, "moved to the Recycle Bin");
        });
    }

    // All of them

    pub fn open_files(self) -> Vec<Rc<OpenFile>> {
        self.tabs.get_untracked().into_iter().filter_map(Tab::file).collect()
    }

    /// Do `work` away from this thread. Files that are open in `sources` are not saved or
    /// read meanwhile. Only once it is done they get their new places, and a save that was
    /// asked for in between goes there. `folder` is what gets something new.
    fn change(
        self,
        what: String,
        sources: Vec<PathBuf>,
        folder: PathBuf,
        work: impl FnOnce(&Progress) -> Done + Send + 'static,
        then: impl FnOnce(&Done) + 'static,
    ) {
        let job = Rc::new(Job { id: next_id(), what, progress: Arc::default(), is_slow: Cell::new(false) });
        self.jobs.update(|jobs| jobs.push(job.clone()));
        let slow = job.clone();
        Timer::after(SOON, move || {
            slow.is_slow.set(true);
            // The window can be gone by then.
            if self.jobs.try_get_untracked().is_some() {
                self.jobs.update(|_| ());
            }
        });
        let is_in =
            |file: &Rc<OpenFile>| file.path.with_untracked(|own| sources.iter().any(|path| own.starts_with(path)));
        let held: Vec<_> = self.open_files().into_iter().filter(is_in).collect();
        let mut folders: Vec<_> = sources.iter().filter_map(|path| path.parent().map(Path::to_owned)).collect();
        folders.push(folder.clone());
        folders.sort();
        folders.dedup();
        let (progress, ids) = (job.progress.clone(), held.iter().map(|file| file.id).collect::<Vec<_>>());
        let begin = move || {
            let work = move || {
                let done = work(&progress);
                let list = |path: PathBuf| (disk::list(&path), path);
                let listings = folders.into_iter().map(list).map(|(listing, path)| (path, listing)).collect();
                (done, listings)
            };
            background(self.scope, work, move |(done, listings): (Done, Listings)| {
                self.jobs.update(|jobs| jobs.retain(|other| other.id != job.id));
                self.follow(&done, &ids);
                self.tree.put(self, listings, (!done.made.is_empty()).then_some(folder));
                then(&done);
            });
        };
        hold_all(&held, begin);
    }

    /// Everything that is open and has been moved gets its new place, and what is gone is
    /// closed unless it has changes.
    fn follow(self, done: &Done, held: &[Id]) {
        for Step { from, to } in &done.moved {
            self.tree.follow(from, to);
        }
        let place = |path: &Path| {
            let path = done.moved.iter().find_map(|step| disk::moved(path, &step.from, &step.to))?;
            let root = self.root_of(&path)?.id;
            Some((path, root))
        };
        let mut closed = Vec::new();
        for file in self.open_files() {
            let (place, was_held) = (file.path.with_untracked(|own| place(own)), held.contains(&file.id));
            let is_gone = file.path.with_untracked(|own| done.gone.iter().any(|path| own.starts_with(path)));
            if is_gone && !file.unsaved.get_untracked() {
                closed.push(file.id);
            }
            if was_held {
                file.release(place);
            } else if let Some(place) = place {
                file.follow(place);
            }
        }
        for terminal in self.terminals() {
            // One that waits starts where its folder is now. What allows it to is the trust
            // in its root, so it does not follow into another one.
            let moved = terminal.folder.with_untracked(|own| place(own));
            if let Some((path, _)) = moved.filter(|(_, root)| *root == terminal.root && !terminal.is_live()) {
                terminal.folder.set(path);
            }
        }
        if !closed.is_empty() {
            self.drop_tabs(|tab| closed.contains(&tab.id()));
        }
    }

    fn report_problems(self, done: &Done, sources: &[PathBuf], past: &str) {
        let mut says = Vec::new();
        if done.is_stopped {
            says.push(match done.files {
                0 => "It was stopped.".into(),
                files => format!("It was stopped. {files} files were {past} until then and are still there."),
            });
        }
        match &done.failed[..] {
            [] => {}
            [Problem { path, why }] => {
                says.push(format!("{} was not {past}. {}", disk::name(path), self.explain(sources, why)))
            }
            all => {
                let named: Vec<_> =
                    all.iter().take(3).map(|Problem { path, why }| format!("{}: {why}", disk::name(path))).collect();
                let more = if all.len() > 3 { format!(" There are {} more.", all.len() - 3) } else { String::new() };
                says.push(format!("{} could not be {past}. {}{more}", all.len(), named.join(" ")));
            }
        }
        // What did arrive is told apart from what did not.
        if !done.failed.is_empty() && !done.is_stopped && done.files > 0 {
            says.push(match done.files {
                1 => format!("1 file was {past}."),
                files => format!("{files} files were {past}."),
            });
        }
        if done.links > 0 {
            let links =
                if done.links == 1 { "A link in it was".into() } else { format!("{} links in it were", done.links) };
            says.push(format!("{links} left out, as links are not copied."));
        }
        // File Explorer can do more about these. They are still chosen, unless someone has gone on to something else.
        if let Some(path) = self.tree.go_to_chosen(&done.refused) {
            says.push(format!("Shift+Alt+R in the explorer reveals {} in File Explorer.", disk::name(&path)));
        }
        if !says.is_empty() {
            self.notice.set(Some(says.join(" ")));
        }
    }

    /// Whether the window has to stay, as files are still on their way.
    pub fn is_busy_with_files(self) -> bool {
        self.jobs.with_untracked(|jobs| !jobs.is_empty())
    }
}

/// Keep these from being saved and read, and call `begin` once no save of them is running
/// any more. Each of them needs a release after that.
pub fn hold_all(files: &[Rc<OpenFile>], begin: impl FnOnce() + 'static) {
    let left = Rc::new(Cell::new(files.len()));
    let begin = Rc::new(RefCell::new(Some(Box::new(begin) as Box<dyn FnOnce()>)));
    let go = move || {
        if let Some(begin) = begin.take() {
            begin();
        }
    };
    if files.is_empty() {
        return go();
    }
    for file in files {
        let (left, go) = (left.clone(), go.clone());
        file.hold(move || {
            left.set(left.get() - 1);
            if left.get() == 0 {
                go();
            }
        });
    }
}

/// What takes a while, each with a way to stop it.
pub fn jobs_view(app: App) -> impl IntoView {
    let tick = RwSignal::new(0_u64);
    let slow = move || app.jobs.with(|jobs| jobs.iter().filter(|job| job.is_slow.get()).cloned().collect::<Vec<_>>());
    // The numbers are looked up only while they are seen.
    Effect::new(move |_| {
        tick.track();
        if !slow().is_empty() {
            Timer::after(Duration::from_millis(250), move || {
                if tick.try_get_untracked().is_some() {
                    tick.update(|tick| *tick += 1);
                }
            });
        }
    });
    let line = move |job: Rc<Job>| {
        let (told, stopped) = (job.clone(), job);
        let files = move || {
            tick.track();
            match told.progress.files.load(Relaxed) {
                _ if told.progress.is_stopped() => "Stopping…".into(),
                0 => String::new(),
                1 => "1 file".into(),
                files => format!("{files} files"),
            }
        };
        Stack::horizontal()
            .children((
                icon(app, || icons::FOLDER, 16.0, |c| c.muted),
                Label::new(stopped.what.clone()).style(|s| s.apply(shortened())),
                Label::new(files).style(move |s| s.flex_grow(1.0).color(app.colors().subtle)),
                button(app, "Stop", Weight::Quiet, move || {
                    stopped.progress.stop();
                    app.return_keyboard();
                }),
            ))
            .style(|s| s.width_full().gap(8.0).items_center())
    };
    Stack::vertical().keyed_children(slow, |job| job.id, line).style(move |s| {
        s.apply(raised())
            .margin_horiz(crate::theme::GAP)
            .margin_top(crate::theme::GAP)
            .padding_vert(4.0)
            .padding_left(14.0)
            .padding_right(4.0)
            .flex_shrink(0.0)
            .apply_if(slow().is_empty(), |s| s.hide())
    })
}
