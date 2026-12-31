//! Where unsaved text is kept: a folder for each window, and in it two files for each text, which are written in turn.
//! So while one is written the other is whole, and what cannot be read later has one before it.
//!
//! What a window left is read here as well, also the plain text that versions before this one wrote. That is protected,
//! read again and compared before the plain one goes.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use xvc_base::{Expected, fence, patiently, replace_file};

use crate::app::{Id, next_id};
use crate::disk::Contents;
use crate::drafts::Draft;
use crate::record::{self, About, Print, Unread, print};
use crate::seal;

/// The two files of a text.
const SLOTS: [&str; 2] = ["a", "b"];
const WHOLE: &str = "whole";
/// One that cannot be read. It stays for whoever wants to look at it, and is not offered.
const DAMAGED: &str = "damaged";
/// What an interrupted write leaves.
const SAVING: &str = "saving";
const LOCK: &str = "lock";

/// All that this asks of Windows. Tests put something between.
pub trait System: Send + Sync {
    fn protect(&self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        seal::protect(bytes)
    }

    fn open(&self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        seal::open(bytes)
    }

    /// The file has all of it when this comes back, also on the disk. If it fails, it has what it had before.
    fn replace(&self, path: &Path, pieces: &[&[u8]]) -> io::Result<()> {
        replace_file(path, pieces.iter().copied(), Expected::Anything).map_err(io::Error::other)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        patiently(|| fs::read(path))
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        fence::check(path)?;
        match patiently(|| fs::remove_file(path)) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

pub struct Windows;

impl System for Windows {}

/// A folder for the texts of one window. Whoever has its lock is the only one to look into it. The lock is gone with
/// the program, however that ends.
struct Place {
    folder: PathBuf,
    /// Its own name, which every record in it has as well. It says nothing.
    name: String,
    _lock: File,
}

impl Place {
    fn make(all: &Path) -> io::Result<Self> {
        fence::check(all)?;
        fs::create_dir_all(all)?;
        // The standard library asks the system for these.
        let part = || RandomState::new().build_hasher().finish();
        let folder = all.join(format!("{:016x}{:016x}", part(), part()));
        fs::create_dir(&folder)?;
        Self::claim(folder)?.ok_or_else(|| io::Error::other("Another window has the same folder."))
    }

    /// Nothing if its window is still there.
    fn claim(folder: PathBuf) -> io::Result<Option<Self>> {
        fence::check(&folder)?;
        let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let lock = File::options().create(true).truncate(false).read(true).write(true).open(folder.join(LOCK))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self { folder, name, _lock: lock })),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(error)) => Err(error),
        }
    }

    fn file(&self, id: Id, slot: usize, kind: &str) -> PathBuf {
        self.folder.join(format!("{id}{}.{kind}", SLOTS[slot]))
    }

    /// What there is for a text, in the order in which it can go: whenever that ends, the newest is still the newest.
    fn files(&self, id: Id, first: usize) -> Vec<PathBuf> {
        [first, 1 - first].map(|slot| self.file(id, slot, WHOLE)).into()
    }

    fn names(&self) -> Vec<String> {
        let names = fs::read_dir(&self.folder).into_iter().flatten();
        names.filter_map(|entry| entry.ok()?.file_name().into_string().ok()).collect()
    }

    /// Take the folder away once nothing in it is worth keeping. What an interrupted write left behind is not. A file
    /// that is not from here stays, and the folder with it.
    fn tidy(&self) {
        let names = self.names();
        if names.iter().any(|name| [WHOLE, plain::DRAFT, DAMAGED].iter().any(|kind| has_ending(name, kind))) {
            return;
        }
        for name in names.iter().filter(|name| *name == LOCK || name.starts_with('.') && has_ending(name, SAVING)) {
            let _ = fs::remove_file(self.folder.join(name));
        }
        let _ = fs::remove_dir(&self.folder);
    }
}

fn has_ending(name: &str, ending: &str) -> bool {
    name.strip_suffix(ending).is_some_and(|name| name.ends_with('.'))
}

/// The folders of windows, which have names like that, and nothing else that may be there. A link leads out of here, so
/// it is none. Neither is an empty one, as a window may be about to begin with it.
fn windows_in(all: &Path, is_name: fn(&str) -> bool) -> Vec<PathBuf> {
    let entries = fs::read_dir(all).into_iter().flatten().filter_map(Result::ok);
    let is_window = |entry: &fs::DirEntry| {
        entry.file_name().to_str().is_some_and(is_name) && entry.file_type().is_ok_and(|kind| kind.is_dir())
    };
    let is_used = |folder: &PathBuf| fs::read_dir(folder).is_ok_and(|mut names| names.next().is_some());
    entries.filter(is_window).map(|entry| entry.path()).filter(is_used).collect()
}

fn is_name(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// What stands in one of the two files.
#[derive(Clone, Copy)]
struct Slot {
    sequence: u64,
}

#[derive(Default)]
struct Text {
    /// Nothing where a file is missing or cannot be trusted.
    slots: [Option<Slot>; 2],
    /// Of which version on disk this is the number.
    base: Option<(u64, Print)>,
}

impl Text {
    /// The one that is missing, or else the older one.
    fn next_slot(&self) -> usize {
        let [first, second] = self.slots.map(|slot| slot.map_or(0, |slot| slot.sequence));
        usize::from(second < first)
    }
}

/// What this window keeps. It is used by one thread, so nothing in it can overtake anything else.
pub struct Store {
    all: PathBuf,
    place: Option<Place>,
    texts: HashMap<Id, Text>,
    /// Counts all that was written here. So whatever a file still has from before, the new one is the newest.
    sequence: u64,
    /// What could not be removed yet, and of which text it is.
    leaving: Vec<(Id, Vec<PathBuf>)>,
    system: Arc<dyn System>,
}

impl Store {
    pub fn new(all: PathBuf, system: Arc<dyn System>) -> Self {
        Self { all, place: None, texts: HashMap::new(), sequence: 0, leaving: Vec::new(), system }
    }

    /// Whether what was written before is not there any more, as somebody has cleared it away.
    pub fn is_lost(&self) -> bool {
        self.place.as_ref().is_some_and(|place| !place.folder.is_dir())
    }

    /// Write the text down, and see that it can be read again. Only then is it told that it is written. `is_wanted` is
    /// asked right before the file is replaced: who saved or gave up the text meanwhile does not get it back.
    pub fn write(&mut self, id: Id, draft: &Draft, is_wanted: &dyn Fn() -> bool) -> io::Result<bool> {
        if self.is_lost() {
            (self.place, self.texts) = (None, HashMap::new());
        }
        if self.place.is_none() {
            self.place = Some(Place::make(&self.all)?);
        }
        let Some(place) = &self.place else { return Err(ErrorKind::NotFound.into()) };
        // It has something unsaved again, and what is there gets replaced.
        self.leaving.retain(|(gone, _)| *gone != id);
        self.sequence += 1;
        let text = self.texts.entry(id).or_default();
        let slot = text.next_slot();
        // Until it is there again, this one does not count. The other one does.
        text.slots[slot] = None;
        let base = match text.base {
            Some((version, base)) if version == draft.state.1 => base,
            _ => print(draft.base.pieces()),
        };
        text.base = Some((draft.state.1, base));
        let about = About {
            place: record::Place { window: place.name.clone(), id, slot },
            generation: self.sequence,
            sequence: self.sequence,
            written: SystemTime::now(),
            path: draft.path.clone(),
            root: draft.root.clone(),
            base,
        };
        let is_written = write_whole(&*self.system, &place.file(id, slot, WHOLE), &about, &draft.text, is_wanted)?;
        if is_written {
            text.slots[slot] = Some(Slot { sequence: about.sequence });
        }
        Ok(is_written)
    }

    /// The text was saved or given up. What cannot be removed now is tried again by [`Self::clear`].
    pub fn forget(&mut self, id: Id) {
        if let (Some(place), Some(text)) = (&self.place, self.texts.remove(&id)) {
            self.leaving.push((id, place.files(id, text.next_slot())));
        }
    }

    /// Whether everything that was given up is gone.
    pub fn clear(&mut self) -> bool {
        self.leaving.retain_mut(|(_, files)| {
            // In this order. What cannot go keeps what comes after it.
            while files.first().is_some_and(|file| self.system.remove(file).is_ok()) {
                files.remove(0);
            }
            !files.is_empty()
        });
        self.leaving.is_empty()
    }

    /// Everything was saved or given up.
    pub fn end(&mut self) {
        let ids: Vec<_> = self.texts.keys().copied().collect();
        ids.into_iter().for_each(|id| self.forget(id));
        self.clear();
        self.place.iter().for_each(Place::tidy);
    }
}

/// Protect, write, read and compare. Whether it was written, as it may not be wanted any more.
fn write_whole(
    system: &dyn System,
    file: &Path,
    about: &About,
    text: &Contents,
    is_wanted: &dyn Fn() -> bool,
) -> io::Result<bool> {
    let sealed = system.protect(&record::whole(about, text))?;
    if !is_wanted() {
        return Ok(false);
    }
    system.replace(file, &[&record::head(&sealed), &sealed])?;
    drop(sealed);
    // What is on the disk counts, and not what was meant to be there.
    match read(system, file) {
        Ok(record) if record::is_whole(&record, about, text) => Ok(true),
        Ok(_) | Err(Unread::Damaged) => Err(io::Error::other("What was written could not be read again.")),
        Err(Unread::NotNow(error)) => Err(error),
    }
}

fn read(system: &dyn System, file: &Path) -> Result<Vec<u8>, Unread> {
    let bytes = system.read(file)?;
    Ok(system.open(record::unwrap(&bytes)?)?)
}

fn read_whole(system: &dyn System, file: &Path, place: &record::Place) -> Result<(About, Contents), Unread> {
    record::read_whole(&read(system, file)?, place).ok_or(Unread::Damaged)
}

/// Text that a window left behind when it ended.
pub struct Left {
    pub id: Id,
    pub path: PathBuf,
    pub root: PathBuf,
    pub text: Contents,
    base: Print,
    pub since: SystemTime,
    /// There was something newer, and it cannot be read.
    pub is_older: bool,
    /// All that has to go when it is not needed any more, in this order.
    files: Vec<PathBuf>,
    places: Vec<Arc<Place>>,
    system: Arc<dyn System>,
}

impl Left {
    /// Whether it was made from this version.
    pub fn is_from(&self, version: &Contents) -> bool {
        self.base == print(version.pieces())
    }

    /// It is saved, given up, or written down by this window.
    pub fn remove(&self) -> io::Result<()> {
        self.files.iter().try_for_each(|file| self.system.remove(file))?;
        self.places.iter().for_each(|place| place.tidy());
        Ok(())
    }
}

/// What the windows that are gone have left.
#[derive(Default)]
pub struct Found {
    /// The newest first.
    pub left: Vec<Left>,
    /// How many cannot be read, and were set aside.
    pub damaged: usize,
    /// How many may be read another time, and why not now.
    pub locked: usize,
    pub why: Option<String>,
}

impl Found {
    fn is_locked(&mut self, error: &io::Error) {
        self.locked += 1;
        self.why.get_or_insert_with(|| error.to_string());
    }
}

/// Look for what was left. A window that is still there keeps its own. All of it belongs to whoever asked, until that
/// is dropped. `plain` is where the versions before this one kept it.
pub fn left(all: &Path, plain: &Path, system: &Arc<dyn System>) -> Found {
    let mut found = Found::default();
    let stuck = plain::bring_over(plain, all, system, &mut found);
    for folder in windows_in(all, is_name) {
        let Ok(Some(place)) = Place::claim(folder) else { continue };
        let place = Arc::new(place);
        for id in place.names().iter().filter_map(|name| id_of(name)).collect::<BTreeSet<_>>() {
            read_text(&place, id, system, &mut found);
        }
        place.tidy();
    }
    // The plain one could not be removed, so it goes together with the other.
    for (file, plain) in stuck {
        if let Some(left) = found.left.iter_mut().find(|left| left.files.contains(&file)) {
            left.files.insert(0, plain.0);
            left.places.push(plain.1);
        }
    }
    found.left.sort_by_key(|left| std::cmp::Reverse(left.since));
    found
}

/// Of which text the name is.
fn id_of(name: &str) -> Option<Id> {
    let (name, _) = name.split_once('.').filter(|(_, kind)| *kind == WHOLE)?;
    SLOTS.iter().find_map(|slot| name.strip_suffix(slot))?.parse().ok()
}

/// The newest of the two that can be read.
fn read_text(place: &Arc<Place>, id: Id, system: &Arc<dyn System>, found: &mut Found) {
    let (mut best, mut damaged, mut locked) = (None::<(usize, About, Contents)>, Vec::new(), None);
    for slot in 0..SLOTS.len() {
        let file = place.file(id, slot, WHOLE);
        let whose = record::Place { window: place.name.clone(), id, slot };
        match read_whole(&**system, &file, &whose) {
            Ok((about, text)) => {
                if best.as_ref().is_none_or(|(_, best, _)| best.sequence < about.sequence) {
                    best = Some((slot, about, text));
                }
            }
            Err(Unread::NotNow(error)) if error.kind() == ErrorKind::NotFound => {}
            Err(Unread::NotNow(error)) => locked = Some(error),
            Err(Unread::Damaged) => damaged.push(file),
        }
    }
    let Some((slot, about, text)) = best else {
        if let Some(error) = locked {
            return found.is_locked(&error);
        }
        found.damaged += 1;
        for file in damaged {
            let mut aside = file.clone().into_os_string();
            aside.push(format!(".{DAMAGED}"));
            let _ = fs::rename(&file, aside);
        }
        return;
    };
    found.left.push(Left {
        id: next_id(),
        path: about.path,
        root: about.root,
        text,
        base: about.base,
        since: about.written,
        // A damaged one stays with this one, and goes with it. Nobody can tell which was the newer.
        is_older: !damaged.is_empty() || locked.is_some(),
        // One that may be read another time stays until then. Nobody has seen it.
        files: if locked.is_some() { vec![place.file(id, slot, WHOLE)] } else { place.files(id, 1 - slot) },
        places: vec![place.clone()],
        system: system.clone(),
    });
}

/// What the versions before this one wrote: plain text. It is only read.
mod plain {
    use std::collections::BTreeMap;

    use super::*;

    const HEAD: &str = "xvibecode unsaved 1";
    pub const DRAFT: &str = "draft";

    struct Plain {
        path: PathBuf,
        root: PathBuf,
        base: Print,
        text: Contents,
        since: SystemTime,
    }

    impl Plain {
        fn is(&self, (about, text): &(About, Contents)) -> bool {
            (&self.path, &self.root, self.base, &self.text) == (&about.path, &about.root, about.base, text)
        }

        fn left(self, file: PathBuf, place: &Arc<Place>, system: &Arc<dyn System>) -> Left {
            let Self { path, root, base, text, since } = self;
            let (files, places) = (vec![file], vec![place.clone()]);
            Left {
                id: next_id(),
                path,
                root,
                text,
                base,
                since,
                is_older: false,
                files,
                places,
                system: system.clone(),
            }
        }
    }

    fn read(system: &dyn System, file: &Path) -> Result<Plain, Unread> {
        let bytes = system.read(file)?;
        let since = fs::metadata(file).and_then(|about| about.modified()).unwrap_or(UNIX_EPOCH);
        let parse = || {
            let rest = bytes.strip_prefix(HEAD.as_bytes())?.strip_prefix(b"\ncheck ")?;
            let (check, rest) = (str::from_utf8(rest.get(..16)?).ok()?, rest.get(16..)?.strip_prefix(b"\n")?);
            if u64::from_str_radix(check, 16).ok()? != print(std::iter::once(rest)).0 {
                return None;
            }
            let end = rest.windows(2).position(|two| two == b"\n\n")?;
            let mut about = str::from_utf8(&rest[..end]).ok()?.lines();
            let mut next = |name: &str| about.next()?.strip_prefix(name)?.strip_prefix(' ');
            let (path, root, base) = (next("path")?, next("root")?, next("base")?.split_once(' ')?);
            let base = (u64::from_str_radix(base.0, 16).ok()?, base.1.parse().ok()?);
            Some(Plain { path: path.into(), root: root.into(), base, text: Contents::parse(&rest[end + 2..])?, since })
        };
        parse().ok_or(Unread::Damaged)
    }

    /// When, which process and a number.
    fn is_old_name(name: &str) -> bool {
        name.split('-').count() == 3
            && name.split('-').all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    }

    /// A draft is `7.draft`. While it was written it was `.7.draft.….saving`, and one of these can be all there is.
    fn id_of(name: &str) -> Option<(Id, bool)> {
        let is_whole = !name.starts_with('.');
        let (id, kind) = name.trim_start_matches('.').split_once('.')?;
        let is_one = if is_whole { kind == DRAFT } else { kind.starts_with("draft.") && has_ending(name, SAVING) };
        is_one.then_some((id.parse().ok()?, is_whole))
    }

    /// The same for one window whenever this is tried, so to be interrupted makes no second copy.
    fn new_name(old: &str) -> String {
        let part = |mark: &str| print([mark.as_bytes(), old.as_bytes()].into_iter()).0;
        format!("{:016x}{:016x}", part("first "), part("second "))
    }

    type Old = (PathBuf, Arc<Place>);

    /// Protect all that is there. What cannot be protected stays as it is, and is offered from there. This gives back
    /// what was protected and is still there as well, by the file that it is in now.
    pub fn bring_over(old: &Path, all: &Path, system: &Arc<dyn System>, found: &mut Found) -> Vec<(PathBuf, Old)> {
        let mut stuck = Vec::new();
        for folder in windows_in(old, is_old_name) {
            let Ok(Some(place)) = Place::claim(folder) else { continue };
            let place = Arc::new(place);
            let mut texts = BTreeMap::<Id, Vec<(bool, String)>>::new();
            for name in place.names() {
                if let Some((id, is_whole)) = id_of(&name) {
                    texts.entry(id).or_default().push((is_whole, name));
                }
            }
            for (id, mut names) in texts {
                // The one that was finished comes first.
                names.sort_by(|one, other| other.cmp(one));
                bring_one(&place, id, &names, all, system, found, &mut stuck);
            }
            place.tidy();
        }
        stuck
    }

    fn bring_one(
        place: &Arc<Place>,
        id: Id,
        names: &[(bool, String)],
        all: &Path,
        system: &Arc<dyn System>,
        found: &mut Found,
        stuck: &mut Vec<(PathBuf, Old)>,
    ) {
        let mut good = None;
        for (is_whole, name) in names {
            let file = place.folder.join(name);
            match read(&**system, &file) {
                Ok(plain) => {
                    good = Some((file, plain));
                    break;
                }
                Err(Unread::NotNow(error)) if *is_whole => return found.is_locked(&error),
                Err(Unread::Damaged) if *is_whole => {
                    found.damaged += 1;
                    let _ = fs::rename(&file, file.with_extension(DAMAGED));
                }
                // Half of one, as it was interrupted.
                Err(_) => {}
            }
        }
        let Some((file, plain)) = good else { return };
        let protected = match protect(place, id, &plain, all, system) {
            Ok(protected) => protected,
            // It is at least as safe as it was.
            Err(_) => return found.left.push(plain.left(file, place, system)),
        };
        // Every copy of it that anybody could read, and the finished one last.
        let is_gone = names.iter().rev().all(|(_, name)| system.remove(&place.folder.join(name)).is_ok());
        if !is_gone {
            stuck.push((protected, (file, place.clone())));
        }
    }

    fn protect(place: &Place, id: Id, plain: &Plain, all: &Path, system: &Arc<dyn System>) -> io::Result<PathBuf> {
        fence::check(all)?;
        fs::create_dir_all(all)?;
        let folder = all.join(new_name(&place.name));
        match fs::create_dir(&folder) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
        let new = Place::claim(folder)?.ok_or_else(|| io::Error::other("Another window has it."))?;
        let (file, slot) = (new.file(id, 0, WHOLE), 0);
        let whose = record::Place { window: new.name.clone(), id, slot };
        if read_whole(&**system, &file, &whose).is_ok_and(|found| plain.is(&found)) {
            return Ok(file);
        }
        let Plain { path, root, base, text, since } = plain;
        let (path, root) = (path.clone(), root.clone());
        let about = About { place: whose, generation: 1, sequence: 1, written: *since, path, root, base: *base };
        write_whole(&**system, &file, &about, text, &|| true)?;
        Ok(file)
    }
}

#[cfg(all(test, windows))]
mod tests;
