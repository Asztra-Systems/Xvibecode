//! Tells of what other programs do to the open folders, such as the ones in a terminal
//! right here.
//!
//! Each root has one watch over everything in it. One for each folder would be cheaper,
//! but Windows lets nobody rename a folder while something in it is watched by itself, so
//! a "git checkout" or an "mv" in a terminal would fail for no reason that one could see.
//! What arrives is compared at once with what is shown, and nearly all of it goes no
//! further. The rest is gathered for a moment, looked at together away from the UI
//! thread, and shown only where it differs.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use floem::prelude::*;
use floem::reactive::{ExtSendTrigger, register_ext_trigger};
use ignore::gitignore::Gitignore;
use notify::event::{EventKind, ModifyKind, RenameMode};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use crate::app::{App, background};
use crate::disk;

/// How long changes are gathered. Builds and checkouts come as thousands of them.
const PAUSE: Duration = Duration::from_millis(80);
/// How long a file has to be gone before it counts as moved.
const ASIDE: Duration = Duration::from_millis(200);
/// More new names than this at once are not compared one by one.
const MOST: usize = 500;

/// What a change has to concern to matter here.
#[derive(Default)]
struct Interest {
    roots: HashSet<PathBuf>,
    /// The folders that are shown.
    folders: HashSet<PathBuf>,
    files: HashSet<PathBuf>,
    /// Both of these, and the folders that the files are in.
    known: HashSet<PathBuf>,
    /// The names of those, to find something again that was moved elsewhere.
    names: HashSet<OsString>,
    /// Each repository and what it ignores.
    repositories: Vec<(PathBuf, Arc<Gitignore>)>,
}

#[derive(Default)]
struct Batch {
    /// Something came or went in these.
    folders: HashSet<PathBuf>,
    files: HashSet<PathBuf>,
    /// What went, and what came that has the name of something known.
    gone: HashSet<PathBuf>,
    came: Vec<PathBuf>,
    /// From where to where, in this order.
    renamed: Vec<(PathBuf, PathBuf)>,
    /// The first half of the last rename.
    half: Option<PathBuf>,
    /// Roots that are not watched any more.
    lost: HashSet<PathBuf>,
    /// Something that Git would tell of happened in these repositories, and whether it was in
    /// their settings.
    repositories: HashMap<PathBuf, bool>,
    /// A repository came or went right in these roots.
    discover: HashSet<PathBuf>,
    /// There was more than could be told.
    is_incomplete: bool,
}

impl Batch {
    fn is_empty(&self) -> bool {
        self.folders.is_empty()
            && self.files.is_empty()
            && self.renamed.is_empty()
            && self.repositories.is_empty()
            && self.discover.is_empty()
            && !self.is_incomplete
    }

    /// Where a path may be now, the likeliest last.
    fn leads(&self, path: &Path) -> Vec<PathBuf> {
        let mut leads = Vec::new();
        for gone in self.gone.iter().filter(|gone| path.starts_with(gone)) {
            let same = self.came.iter().filter(|came| came.file_name() == gone.file_name() && *came != gone);
            leads.extend(same.filter_map(|came| disk::moved(path, gone, came)));
        }
        let mut now = path.to_owned();
        for (from, to) in &self.renamed {
            now = disk::moved(&now, from, to).unwrap_or(now);
        }
        if now != path {
            leads.push(now);
        }
        leads
    }
}

struct Shared {
    interest: Mutex<Interest>,
    batch: Mutex<Batch>,
    is_told: AtomicBool,
    changed: ExtSendTrigger,
}

impl Shared {
    /// Runs on the thread of the watcher, for each single change.
    fn note(&self, result: notify::Result<notify::Event>) {
        let (interest, mut batch) = (self.interest.lock().unwrap(), self.batch.lock().unwrap());
        match result {
            Ok(event) if event.need_rescan() => batch.is_incomplete = true,
            Ok(event) => event.paths.iter().for_each(|path| sort_in(&interest, &mut batch, event.kind, path)),
            Err(error) => {
                batch.lost.extend(error.paths);
                batch.is_incomplete = true;
            }
        }
        let is_empty = batch.is_empty();
        drop((interest, batch));
        if !is_empty && !self.is_told.swap(true, SeqCst) {
            register_ext_trigger(self.changed);
        }
    }
}

fn sort_in(interest: &Interest, batch: &mut Batch, kind: EventKind, path: &Path) {
    let has_gone = matches!(kind, EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From)));
    let has_come = matches!(kind, EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(RenameMode::To)));
    if interest.files.contains(path) {
        batch.files.insert(path.to_owned());
    }
    sort_in_for_git(interest, batch, path, has_gone || has_come);
    if !has_gone && !has_come {
        return;
    }
    if let Some(folder) = path.parent().filter(|folder| interest.folders.contains(*folder)) {
        batch.folders.insert(folder.to_owned());
    }
    if interest.known.contains(path) {
        // With a folder goes what is in it, and comes again.
        batch.files.extend(interest.files.iter().filter(|file| file.starts_with(path)).cloned());
        if has_gone {
            batch.gone.insert(path.to_owned());
        }
        if has_gone && interest.roots.contains(path) {
            batch.folders.insert(path.to_owned());
            batch.lost.insert(path.to_owned());
        }
    }
    if has_come && path.file_name().is_some_and(|name| interest.names.contains(name)) {
        if batch.came.len() < MOST { batch.came.push(path.to_owned()) } else { batch.is_incomplete = true }
    }
    // The two halves of a rename follow each other.
    match kind {
        EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
            let is_known = interest.known.contains(path) || batch.renamed.iter().any(|(_, to)| to == path);
            batch.half = is_known.then(|| path.to_owned());
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
            if let Some(from) = batch.half.take().filter(|_| batch.renamed.len() < MOST) {
                batch.renamed.push((from, path.to_owned()));
            }
        }
        _ => {}
    }
}

/// What Git keeps for itself changes all the time, also by what it is asked from here. Only
/// some of it means that there is something new to tell.
fn sort_in_for_git(interest: &Interest, batch: &mut Batch, path: &Path, is_other: bool) {
    const TELLING: [&str; 11] = [
        "HEAD",
        "index",
        "refs",
        "packed-refs",
        "config",
        "info",
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
    ];
    if is_other && path.file_name().is_some_and(|name| name == ".git") {
        let around = path.ancestors().skip(1).take(2).find(|folder| interest.roots.contains(*folder));
        batch.discover.extend(around.map(Path::to_owned));
    }
    let around = interest.repositories.iter().filter(|(folder, _)| path.starts_with(folder));
    let Some((folder, ignored)) = around.max_by_key(|(folder, _)| folder.components().count()) else { return };
    let mut inside = path.strip_prefix(folder).unwrap_or(path).iter();
    let mut is_settings = false;
    if inside.any(|part| part == ".git") {
        let Some(first) = inside.next().and_then(|part| part.to_str()) else { return };
        if !TELLING.contains(&first) || path.extension().is_some_and(|extension| extension == "lock") {
            return;
        }
        is_settings = first == "config";
    } else if path == folder {
        return;
    } else {
        let is_ignored = ignored.matched_path_or_any_parents(path, false).is_ignore();
        // A folder is written as well when something in it comes or goes, which is told of too.
        if is_ignored || !is_other && path.is_dir() {
            return;
        }
    }
    *batch.repositories.entry(folder.clone()).or_default() |= is_settings;
}

pub struct Watch {
    shared: Arc<Shared>,
    /// To add and to remove a root can take a while, and is done elsewhere.
    watcher: Arc<Mutex<RecommendedWatcher>>,
    /// The last changes are still being looked at.
    is_busy: Cell<bool>,
    lost: Cell<HashSet<PathBuf>>,
}

impl App {
    /// Follow what happens in the roots from now on. Without this, or where it does not
    /// work, coming back to the window and F5 still show it.
    pub fn start_watching(self) {
        let shared = Arc::new(Shared {
            interest: Mutex::default(),
            batch: Mutex::default(),
            is_told: AtomicBool::new(false),
            changed: self.scope.enter(ExtSendTrigger::new),
        });
        let told = shared.clone();
        let watcher = match notify::recommended_watcher(move |result| told.note(result)) {
            Ok(watcher) => Arc::new(Mutex::new(watcher)),
            Err(error) => return self.cannot_watch(&error),
        };
        shared.changed.on_delivery(move || self.look_soon());
        self.watch.set(Some(Rc::new(Watch { shared, watcher, is_busy: Cell::new(false), lost: Cell::default() })));
        Effect::new(move |_| self.tell_interest());
        Effect::new(move |before: Option<Vec<PathBuf>>| {
            let now: Vec<_> = self.roots.with(|roots| roots.iter().map(|root| root.path.clone()).collect());
            let before = before.unwrap_or_default();
            before.iter().filter(|path| !now.contains(path)).for_each(|path| self.leave_root(path.clone()));
            now
        });
    }

    pub fn cannot_watch(self, error: &notify::Error) {
        self.notice.set(Some(format!(
            "What other programs change is only seen when you come back to this window or press F5. {error}"
        )));
    }

    /// Keep what is compared with up to date.
    fn tell_interest(self) {
        let Some(watch) = self.watch.get_untracked() else { return };
        let roots: HashSet<_> = self.roots.with(|roots| roots.iter().map(|root| root.path.clone()).collect());
        let folders = self.tree.open_now();
        let files = self.tabs.with(|tabs| {
            tabs.iter().filter_map(|tab| tab.clone().file()).map(|file| file.path.get()).collect::<HashSet<_>>()
        });
        let mut known = folders.clone();
        for file in &files {
            let is_inside = |path: &&Path| roots.iter().any(|root| path.starts_with(root));
            known.extend(file.ancestors().take_while(is_inside).map(Path::to_owned));
        }
        known.extend(roots.iter().cloned());
        let names = known.iter().filter_map(|path| path.file_name()).map(ToOwned::to_owned).collect();
        let repositories = self.repos.all().iter().map(|repo| (repo.folder.clone(), repo.ignored.get())).collect();
        *watch.shared.interest.lock().unwrap() = Interest { roots, folders, files, known, names, repositories };
    }

    /// Work that begins to watch a root, to be done before it is read. So nothing is missed
    /// in between. A root that was removed in the meantime is left alone.
    pub fn begin_watch(self, path: PathBuf) -> impl FnOnce() -> notify::Result<()> + Send + 'static {
        let watch = self.watch.get_untracked().map(|watch| (watch.watcher.clone(), watch.shared.clone()));
        if let Some((_, shared)) = &watch {
            // What follows the roots may do so only later.
            shared.interest.lock().unwrap().roots.insert(path.clone());
        }
        move || {
            let Some((watcher, shared)) = watch else { return Ok(()) };
            let mut watcher = watcher.lock().unwrap();
            let is_open = shared.interest.lock().unwrap().roots.contains(&path);
            if is_open { watcher.watch(&path, RecursiveMode::Recursive) } else { Ok(()) }
        }
    }

    fn leave_root(self, path: PathBuf) {
        if let Some(watch) = self.watch.get_untracked() {
            let watcher = watch.watcher.clone();
            // It is not watched if that did not work, or if it is gone.
            background(self.scope, move || _ = watcher.lock().unwrap().unwatch(&path), |()| ());
        }
    }

    /// Roots that were gone may be there again.
    pub fn watch_again(self) {
        let Some(watch) = self.watch.get_untracked() else { return };
        for path in watch.lost.take() {
            let root = self.roots.get_untracked().into_iter().find(|root| root.path == path);
            if let Some(root) = root.filter(|_| path.is_dir()) {
                let work = self.begin_watch(path);
                background(self.scope, work, move |result| match result {
                    Ok(()) => self.tree.refresh(&root),
                    Err(error) => self.cannot_watch(&error),
                });
            }
        }
    }

    fn look_soon(self) {
        Timer::after(PAUSE, move || {
            // The window can be gone by then.
            let Some(watch) = self.watch.try_get_untracked().flatten() else { return };
            // One look at a time. What comes in the meantime is gathered.
            if watch.is_busy.get() { self.look_soon() } else { self.look_at_changes(&watch) }
        });
    }

    fn look_at_changes(self, watch: &Rc<Watch>) {
        watch.shared.is_told.store(false, SeqCst);
        let batch = std::mem::take(&mut *watch.shared.batch.lock().unwrap());
        let mut lost = watch.lost.take();
        lost.extend(batch.lost.iter().cloned());
        watch.lost.set(lost);
        self.repositories_changed(&batch.repositories, batch.is_incomplete, &batch.discover);

        let open = self.tree.open_now_untracked();
        let folders: Vec<_> =
            open.iter().filter(|path| batch.is_incomplete || batch.folders.contains(*path)).cloned().collect();
        // Another name for a file that is open, if that has what is known of it.
        let files = self.open_files().into_iter().filter(|file| !file.is_held());
        let files: Vec<_> = files
            .filter_map(|file| {
                let path = file.path.get_untracked();
                let leads = batch.leads(&path);
                (!leads.is_empty()).then(|| (file.id, path, leads, file.known()))
            })
            .collect();
        let moved: Vec<_> = open.iter().filter_map(|path| Some((path.clone(), batch.leads(path).pop()?))).collect();
        let work = move || {
            let is_gone = |path: &Path| std::fs::symlink_metadata(path).is_err();
            let find = |(id, path, leads, known): (_, PathBuf, Vec<PathBuf>, disk::Contents)| {
                let is_it = |path: &PathBuf| disk::load(path).is_ok_and(|found| found == known);
                let lead = if is_gone(&path) { leads.into_iter().rev().find(is_it) } else { None };
                lead.map(|lead| (id, path, lead))
            };
            let mut files: Vec<_> = files.into_iter().filter_map(find).collect();
            if !files.is_empty() {
                // Some programs put the old version aside before they write the new one.
                std::thread::sleep(ASIDE);
                files.retain(|(_, path, _)| is_gone(path));
            }
            let moved: Vec<_> = moved.into_iter().filter(|(from, to)| is_gone(from) && to.is_dir()).collect();
            // A folder that was moved is read where it is now.
            let also = moved.iter().map(|(_, to)| to.clone());
            let mut folders: Vec<_> = folders.into_iter().chain(also).collect();
            folders.sort();
            folders.dedup();
            let listings =
                folders.into_iter().map(|path| (disk::list(&path), path)).map(|(listing, path)| (path, listing));
            (files, moved, listings.collect::<Vec<_>>())
        };
        watch.is_busy.set(true);
        let watch = watch.clone();
        background(self.scope, work, move |(files, moved, listings)| {
            watch.is_busy.set(false);
            for (from, to) in moved {
                if self.root_of(&to).is_some() {
                    self.tree.follow(&from, &to);
                }
            }
            for (id, from, to) in files {
                let file = self.tab(id).and_then(|tab| tab.file()).filter(|file| !file.is_held());
                if let (Some(file), Some(root)) = (file, self.root_of(&to))
                    && file.path.get_untracked() == from
                {
                    file.hold(|| ());
                    file.release(Some((to, root.id)));
                }
            }
            self.tree.put(self, listings, None);
            for file in self.open_files() {
                if batch.is_incomplete || file.path.with_untracked(|path| batch.files.contains(path)) {
                    file.look_at_disk();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, DataChange, RemoveKind};

    fn interest() -> Interest {
        let paths = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<HashSet<_>>();
        Interest {
            roots: paths(&["/app"]),
            folders: paths(&["/app", "/app/src"]),
            files: paths(&["/app/src/deep/a.rs"]),
            known: paths(&["/app", "/app/src", "/app/src/deep", "/app/src/deep/a.rs"]),
            names: ["app", "src", "deep", "a.rs"].map(OsString::from).into(),
            repositories: Vec::new(),
        }
    }

    fn batch(events: &[(EventKind, &str)]) -> Batch {
        let mut batch = Batch::default();
        events.iter().for_each(|(kind, path)| sort_in(&interest(), &mut batch, *kind, Path::new(path)));
        batch
    }

    const WRITTEN: EventKind = EventKind::Modify(ModifyKind::Data(DataChange::Any));
    const MADE: EventKind = EventKind::Create(CreateKind::Any);
    const GONE: EventKind = EventKind::Remove(RemoveKind::Any);
    const FROM: EventKind = EventKind::Modify(ModifyKind::Name(RenameMode::From));
    const TO: EventKind = EventKind::Modify(ModifyKind::Name(RenameMode::To));

    #[test]
    fn a_change_that_nobody_sees_goes_no_further() {
        let quiet = batch(&[
            (MADE, "/app/node_modules/x"),
            (GONE, "/app/.git/index.lock"),
            (WRITTEN, "/app/src/other.rs"),
            (WRITTEN, "/app/src"),
            (FROM, "/app/target/one"),
            (TO, "/app/target/two"),
        ]);
        assert!(quiet.is_empty() && quiet.gone.is_empty() && quiet.came.is_empty());
        let seen = batch(&[(MADE, "/app/src/new.rs"), (WRITTEN, "/app/src/deep/a.rs"), (GONE, "/app/old")]);
        assert_eq!(seen.folders, [PathBuf::from("/app/src"), PathBuf::from("/app")].into());
        assert_eq!(seen.files, [PathBuf::from("/app/src/deep/a.rs")].into());
    }

    #[test]
    fn a_file_is_found_again_wherever_its_folder_went() {
        let file = Path::new("/app/src/deep/a.rs");
        let renamed =
            batch(&[(FROM, "/app/src/deep"), (TO, "/app/src/deeper"), (FROM, "/app/src/deeper"), (TO, "/app/src/low")]);
        assert_eq!(renamed.leads(file), [PathBuf::from("/app/src/low").join("a.rs")]);
        assert!(renamed.files.contains(file));
        // Into another folder it goes in two steps that have nothing to do with each other.
        let moved = batch(&[(GONE, "/app/src/deep"), (MADE, "/app/lib/other"), (MADE, "/app/lib/deep")]);
        assert_eq!(moved.leads(file), [PathBuf::from("/app/lib/deep").join("a.rs")]);
        // A new version that is put in its place is no rename of it.
        let replaced =
            batch(&[(MADE, "/app/src/deep/a.rs.tmp"), (FROM, "/app/src/deep/a.rs.tmp"), (TO, "/app/src/deep/a.rs")]);
        assert!(replaced.leads(file).is_empty() && replaced.files.contains(file));
    }
}
