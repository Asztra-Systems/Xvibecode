//! Where unsaved text is kept: a folder for each window, and in it two places for each text, which are written in turn.
//! So while one is written the other is complete, and what cannot be read later has one before it.
//!
//! A place has the whole text in a file. Of a longer text it can have a second file with what was changed since, made
//! to that whole one and to nothing else, so no place needs the other one. Once there is much to change, it gets the
//! whole text again.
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

use floem::views::editor::core::rope::Rope;
use xvc_base::{Expected, fence, patiently, replace_file};

use crate::app::{Id, next_id};
use crate::changes;
use crate::disk::{Contents, is_same};
use crate::drafts::Draft;
use crate::record::{self, About, Patch, Print, Unread, print};
use crate::seal;

/// The two places of a text.
const SLOTS: [&str; 2] = ["a", "b"];
const WHOLE: &str = "whole";
const PATCH: &str = "patch";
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

    fn size(&self, path: &Path) -> io::Result<u64> {
        Ok(fs::metadata(path)?.len())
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
    /// Changes without their whole text are nothing.
    fn files(&self, id: Id, first: usize) -> Vec<PathBuf> {
        [first, 1 - first].into_iter().flat_map(|slot| self.files_of(id, slot)).collect()
    }

    fn files_of(&self, id: Id, slot: usize) -> [PathBuf; 2] {
        [WHOLE, PATCH].map(|kind| self.file(id, slot, kind))
    }

    fn names(&self) -> Vec<String> {
        let names = fs::read_dir(&self.folder).into_iter().flatten();
        names.filter_map(|entry| entry.ok()?.file_name().into_string().ok()).collect()
    }

    /// Take the folder away once nothing in it is worth keeping. What an interrupted write left behind is not. A file
    /// that is not from here stays, and the folder with it.
    fn tidy(&self) {
        let names = self.names();
        let has = |kinds: &[&str]| names.iter().any(|name| kinds.iter().any(|kind| has_ending(name, kind)));
        // While a plain text was written it had another name, and that can be all there is of it. Whoever has read it
        // sees to that one.
        if has(&[WHOLE, PATCH]) || names.iter().any(|name| plain::id_of(name).is_some()) {
            return;
        }
        let is_done = !has(&[DAMAGED]);
        let is_left = |name: &&String| is_done && *name == LOCK || name.starts_with('.') && has_ending(name, SAVING);
        for name in names.iter().filter(is_left) {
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

/// When changes are written instead of the whole text.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Up to this length it is always the whole text.
    pub small: usize,
    /// The most changes, and the most bytes in them. They are also at most a quarter of the text.
    pub changes: usize,
    pub bytes: usize,
}

const LIMITS: Limits = Limits { small: 64 << 10, changes: 1024, bytes: 256 << 10 };

/// What stands in one of the two places.
struct Slot {
    sequence: u64,
    /// The whole text there, if it is long enough for changes. It shares its pieces with the text in the window.
    whole: Option<Whole>,
}

struct Whole {
    generation: u64,
    text: Contents,
    print: Print,
    /// How long its file is.
    size: u64,
}

#[derive(Default)]
struct Text {
    /// Nothing where a file is missing or cannot be trusted.
    slots: [Option<Slot>; 2],
    /// The number of what is in the files of each, also if nobody has seen that it can be read.
    written: [u64; 2],
    /// Of which version on disk this is the number.
    base: Option<(u64, Print)>,
}

impl Text {
    /// The one that is missing, or else the older one.
    fn next_slot(&self) -> usize {
        let [first, second] = self.slots.each_ref().map(|slot| slot.as_ref().map_or(0, |slot| slot.sequence));
        usize::from(second < first)
    }
}

/// What could not be removed yet of a text that was given up.
struct Leaving {
    id: Id,
    files: Vec<PathBuf>,
    /// As in [`Text`]. The text can be unsaved again before they are gone.
    written: [u64; 2],
}

/// What this window keeps. It is used by one thread, so nothing in it can overtake anything else.
pub struct Store {
    all: PathBuf,
    place: Option<Place>,
    texts: HashMap<Id, Text>,
    /// Counts all that was written here. So whatever a file still has from before, the new one is the newest.
    sequence: u64,
    leaving: Vec<Leaving>,
    limits: Limits,
    system: Arc<dyn System>,
}

impl Store {
    pub fn new(all: PathBuf, system: Arc<dyn System>) -> Self {
        Self { all, place: None, texts: HashMap::new(), sequence: 0, leaving: Vec::new(), limits: LIMITS, system }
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
        let before = self.leaving.iter().position(|gone| gone.id == id).map(|at| self.leaving.remove(at).written);
        self.sequence += 1;
        let text = self.texts.entry(id).or_default();
        text.written = before.unwrap_or(text.written);
        let slot = text.next_slot();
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
        let [whole, patch] = place.files_of(id, slot);
        if let Some(before) = &mut text.slots[slot]
            && let Some(made) =
                before.whole.as_ref().and_then(|whole| changes_to(whole, &about, &draft.text, self.limits))
            && self.system.size(&whole).is_ok_and(|size| Some(size) == before.whole.as_ref().map(|whole| whole.size))
        {
            // If it cannot be written, there is still what was there.
            let is_written = write_patch(&*self.system, &patch, &made, is_wanted, &mut text.written[slot])?;
            if let Some(is_written) = is_written {
                before.sequence = if is_written { about.sequence } else { before.sequence };
                return Ok(is_written);
            }
            // What is there now is not what was meant. The whole text takes its place.
        }
        // Until it is there again, this one does not count. The other one does.
        text.slots[slot] = None;
        let written = &mut text.written[slot];
        let size = write_whole(&*self.system, &whole, &about, &draft.text, is_wanted, written)?;
        let Some(size) = size else { return Ok(false) };
        // Changes to what was there before are made to nothing now. If they cannot go, whoever reads them sees that.
        let _ = self.system.remove(&patch);
        let is_long = draft.text.text.len() > self.limits.small;
        let whole = is_long.then(|| Whole {
            generation: about.generation,
            text: draft.text.clone(),
            print: print(draft.text.text.iter_chunks(..).map(str::as_bytes)),
            size,
        });
        text.slots[slot] = Some(Slot { sequence: about.sequence, whole });
        Ok(true)
    }

    /// The text was saved or given up. What cannot be removed now is tried again by [`Self::clear`].
    pub fn forget(&mut self, id: Id) {
        if let (Some(place), Some(text)) = (&self.place, self.texts.remove(&id)) {
            let (written, files) = (text.written, place.files(id, usize::from(text.written[1] < text.written[0])));
            self.leaving.push(Leaving { id, files, written });
        }
    }

    /// Remove what was given up, as far as that is possible now. Whether all of it is gone.
    pub fn clear(&mut self) -> bool {
        (0..self.leaving.len()).for_each(|_| self.clear_one());
        self.leaving.is_empty()
    }

    /// How many texts were given up and are not removed yet.
    pub fn given_up(&self) -> usize {
        self.leaving.len()
    }

    /// The same for one text. If it cannot go, the others come before it the next time.
    pub fn clear_one(&mut self) {
        if self.leaving.is_empty() {
            return;
        }
        let mut gone = self.leaving.remove(0);
        // In this order. What cannot go keeps what comes after it.
        while gone.files.first().is_some_and(|file| self.system.remove(file).is_ok()) {
            gone.files.remove(0);
        }
        if !gone.files.is_empty() {
            self.leaving.push(gone);
        }
    }

    /// Everything was saved or given up.
    pub fn end(&mut self) {
        let ids: Vec<_> = self.texts.keys().copied().collect();
        ids.into_iter().for_each(|id| self.forget(id));
        self.clear();
        self.place.iter().for_each(Place::tidy);
    }
}

/// What makes this text of the whole one, if that is less than to write all of it. It is tried before it counts.
fn changes_to(whole: &Whole, about: &About, text: &Contents, limits: Limits) -> Option<Patch> {
    let length = text.text.len();
    if length <= limits.small || whole.text.bom != text.bom {
        return None;
    }
    let changes = changes::between(&whole.text.text, &text.text, limits.changes, limits.bytes.min(length / 4))?;
    let pieces = |text| Rope::iter_chunks(text, ..).map(str::as_bytes);
    let to = print(pieces(&text.text));
    let is_right = changes::is_sound(&changes, whole.text.text.len())
        && is_same(changes::made(pieces(&whole.text.text), &changes), pieces(&text.text));
    let about = About { generation: whole.generation, ..about.clone() };
    is_right.then_some(Patch { about, from: whole.print, to, changes })
}

/// The same as [`write_whole`] for changes. Nothing if something else can be read there afterwards.
fn write_patch(
    system: &dyn System,
    file: &Path,
    patch: &Patch,
    is_wanted: &dyn Fn() -> bool,
    written: &mut u64,
) -> io::Result<Option<bool>> {
    let sealed = system.protect(&record::patch(patch))?;
    if !is_wanted() {
        return Ok(Some(false));
    }
    system.replace(file, &[&record::head(&sealed), &sealed])?;
    *written = patch.about.sequence;
    let found = read(system, file).ok().and_then(|record| record::read_patch(&record, &patch.about.place));
    // It is the one that made the right text before.
    let is_it = |found: &Patch| {
        found.about.is(&patch.about) && (found.from, found.to, &found.changes) == (patch.from, patch.to, &patch.changes)
    };
    Ok(found.is_some_and(|found| is_it(&found)).then_some(true))
}

/// Protect, write, read and compare. How long the file is, or nothing if it is not wanted any more. `written` gets the
/// number of the text as soon as the file has it.
fn write_whole(
    system: &dyn System,
    file: &Path,
    about: &About,
    text: &Contents,
    is_wanted: &dyn Fn() -> bool,
    written: &mut u64,
) -> io::Result<Option<u64>> {
    let sealed = system.protect(&record::whole(about, text))?;
    if !is_wanted() {
        return Ok(None);
    }
    let head = record::head(&sealed);
    let size = (head.len() + sealed.len()) as u64;
    system.replace(file, &[&head, &sealed])?;
    *written = about.sequence;
    drop(sealed);
    // Nobody waits for it any more, so it can go at once.
    if !is_wanted() {
        return Ok(None);
    }
    // What is on the disk counts, and not what was meant to be there.
    match read(system, file) {
        Ok(record) if record::is_whole(&record, about, text) => Ok(Some(size)),
        Ok(_) | Err(Unread::Damaged | Unread::Missing) => {
            Err(io::Error::other("What was written could not be read again."))
        }
        Err(Unread::NotNow(error)) => Err(error),
    }
}

fn read(system: &dyn System, file: &Path) -> Result<Vec<u8>, Unread> {
    let bytes = system.read(file).map_err(not_read)?;
    // Windows has many reasons not to open it, and says of some that a file is missing. That is not this one.
    system.open(record::unwrap(&bytes)?).map_err(Unread::NotNow)
}

fn not_read(error: io::Error) -> Unread {
    if error.kind() == ErrorKind::NotFound { Unread::Missing } else { Unread::NotNow(error) }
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
    /// There is another copy that cannot be read, or there was one. It may have been newer.
    pub may_be_older: bool,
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
    /// The same of what the versions before this one left as plain text, and how much of it could not be protected or
    /// removed. All of that can be read by others.
    pub plain: Plain,
}

#[derive(Default)]
pub struct Plain {
    pub damaged: usize,
    pub locked: usize,
    pub bare: usize,
    pub why: Option<String>,
}

fn because(why: &mut Option<String>, error: &io::Error) {
    why.get_or_insert_with(|| error.to_string());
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
    for plain::Stuck { protected, files, place } in stuck {
        if let Some(left) = found.left.iter_mut().find(|left| left.files.contains(&protected)) {
            left.files.splice(0..0, files);
            left.places.push(place);
        }
    }
    found.left.sort_by_key(|left| std::cmp::Reverse(left.since));
    found
}

/// Of which text the name is.
fn id_of(name: &str) -> Option<Id> {
    let (name, _) = name.split_once('.').filter(|(_, kind)| [WHOLE, PATCH].contains(kind))?;
    SLOTS.iter().find_map(|slot| name.strip_suffix(slot))?.parse().ok()
}

/// What can be read of a text.
#[derive(Default)]
struct Read {
    best: Option<(usize, About, Contents)>,
    /// The highest number of what was made for a whole text that is not there.
    lost: u64,
    damaged: Vec<PathBuf>,
    /// Places with something that may be read another time.
    locked: [bool; 2],
    why: Option<io::Error>,
}

impl Read {
    fn look_at(&mut self, place: &Place, id: Id, slot: usize, system: &dyn System) {
        let [whole, patch] = place.files_of(id, slot);
        let whose = record::Place { window: place.name.clone(), id, slot };
        let mut better = |about: About, text: Contents| {
            if self.best.as_ref().is_none_or(|(_, best, _)| best.sequence < about.sequence) {
                self.best = Some((slot, about, text));
            }
        };
        let changes =
            read(system, &patch).and_then(|record| record::read_patch(&record, &whose).ok_or(Unread::Damaged));
        let whole = match read_whole(system, &whole, &whose) {
            Ok((about, text)) => {
                // What was changed is only right for the whole text that it was made to. After that was replaced, what
                // is left from before means nothing.
                let is_from_before = |patch: &Patch| patch.about.generation < about.generation;
                match changes.map(|patch| (is_from_before(&patch), patch)) {
                    Ok((true, _)) => better(about, text),
                    Ok((_, made)) if made.about.generation == about.generation => match made.apply(&text) {
                        Some(newer) => better(made.about, newer),
                        None => {
                            better(about, text);
                            self.damaged.push(patch);
                        }
                    },
                    Ok(_) => {
                        better(about, text);
                        self.damaged.push(patch);
                    }
                    Err(unread) => {
                        better(about, text);
                        self.is_unread(unread, patch, slot);
                    }
                }
                return;
            }
            Err(unread) => {
                self.is_unread(unread, whole, slot);
                changes
            }
        };
        match whole {
            Ok(patch) => self.lost = self.lost.max(patch.about.sequence),
            Err(unread) => self.is_unread(unread, patch, slot),
        }
    }

    fn is_unread(&mut self, unread: Unread, file: PathBuf, slot: usize) {
        match unread {
            Unread::Missing => {}
            Unread::NotNow(error) => (self.locked[slot], self.why) = (true, Some(error)),
            Unread::Damaged => self.damaged.push(file),
        }
    }
}

/// The newest that can be read.
fn read_text(place: &Arc<Place>, id: Id, system: &Arc<dyn System>, found: &mut Found) {
    let mut read = Read::default();
    (0..SLOTS.len()).for_each(|slot| read.look_at(place, id, slot, &**system));
    let Some((slot, about, text)) = read.best else {
        if let Some(error) = read.why {
            found.locked += 1;
            return because(&mut found.why, &error);
        }
        if read.damaged.is_empty() {
            // Changes whose whole text went before them, when this was given up and only that much was done.
            return place.files(id, 0).iter().for_each(|file| _ = system.remove(file));
        }
        found.damaged += 1;
        // Changes stay with their whole text. Alone they would be taken for what is left of a removal.
        let changes = read.damaged.iter().filter(|file| file.extension().is_some_and(|kind| kind == WHOLE));
        let changes: Vec<_> = changes.map(|file| file.with_extension(PATCH)).collect();
        for file in read.damaged.into_iter().chain(changes) {
            let mut aside = file.clone().into_os_string();
            aside.push(format!(".{DAMAGED}"));
            let _ = fs::rename(&file, aside);
        }
        return;
    };
    let is_locked = |slot: usize| read.locked[slot];
    found.left.push(Left {
        id: next_id(),
        path: about.path,
        root: about.root,
        text,
        base: about.base,
        since: about.written,
        // A damaged one stays with this one, and goes with it. Nobody can tell which was the newer.
        may_be_older: !read.damaged.is_empty() || read.why.is_some() || read.lost > about.sequence,
        // One that may be read another time stays until then. Nobody has seen it.
        files: [1 - slot, slot]
            .into_iter()
            .filter(|slot| !is_locked(*slot))
            .flat_map(|slot| place.files_of(id, slot))
            .collect(),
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

    struct Old {
        path: PathBuf,
        root: PathBuf,
        base: Print,
        text: Contents,
        since: SystemTime,
    }

    impl Old {
        fn is(&self, (about, text): &(About, Contents)) -> bool {
            (&self.path, &self.root, self.base, &self.text) == (&about.path, &about.root, about.base, text)
        }

        fn left(self, files: Vec<PathBuf>, place: &Arc<Place>, system: &Arc<dyn System>) -> Left {
            let Self { path, root, base, text, since } = self;
            let places = vec![place.clone()];
            Left {
                id: next_id(),
                path,
                root,
                text,
                base,
                since,
                may_be_older: false,
                files,
                places,
                system: system.clone(),
            }
        }
    }

    fn read(system: &dyn System, file: &Path) -> Result<Old, Unread> {
        let bytes = system.read(file).map_err(not_read)?;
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
            Some(Old { path: path.into(), root: root.into(), base, text: Contents::parse(&rest[end + 2..])?, since })
        };
        parse().ok_or(Unread::Damaged)
    }

    /// When, which process and a number.
    fn is_old_name(name: &str) -> bool {
        name.split('-').count() == 3
            && name.split('-').all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    }

    /// A draft is `7.draft`. While it was written it was `.7.draft.….saving`, and one of these can be all there is.
    pub fn id_of(name: &str) -> Option<(Id, bool)> {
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

    /// Files that are still there as plain text though there is a protected one, and go together with that.
    pub struct Stuck {
        pub protected: PathBuf,
        pub files: Vec<PathBuf>,
        pub place: Arc<Place>,
    }

    /// Protect all that is there. What cannot be protected stays as it is, and is offered from there.
    pub fn bring_over(old: &Path, all: &Path, system: &Arc<dyn System>, found: &mut Found) -> Vec<Stuck> {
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
            let before = found.plain.locked;
            for (id, mut names) in texts {
                // The one that was finished comes last, also when they go.
                names.sort();
                bring_one(&place, id, &names, all, system, found, &mut stuck);
            }
            // One that could not be read now may be all there is of a text, whatever its name.
            if found.plain.locked == before {
                place.tidy();
            }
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
        stuck: &mut Vec<Stuck>,
    ) {
        let (mut good, mut locked, mut halves) = (None, None, Vec::new());
        for (is_whole, name) in names.iter().rev() {
            let file = place.folder.join(name);
            match read(&**system, &file) {
                Ok(old) => {
                    good = Some(old);
                    break;
                }
                Err(Unread::NotNow(error)) => {
                    locked = Some(error);
                    if *is_whole {
                        break;
                    }
                }
                Err(Unread::Damaged) if *is_whole => {
                    found.plain.damaged += 1;
                    let _ = fs::rename(&file, file.with_extension(DAMAGED));
                }
                // Half of one, as it was interrupted.
                Err(_) => halves.push(file),
            }
        }
        let Some(old) = good else {
            halves.iter().for_each(|file| _ = system.remove(file));
            if let Some(error) = locked {
                found.plain.locked += 1;
                because(&mut found.plain.why, &error);
            }
            return;
        };
        // Every copy of it that anybody could read.
        let files: Vec<_> = names.iter().map(|(_, name)| place.folder.join(name)).collect();
        let removed = |files: &[PathBuf]| files.iter().try_for_each(|file| system.remove(file));
        let (protected, result) = match protect(place, id, &old, all, system) {
            Ok(protected) => (protected, removed(&files)),
            Err((written, error)) => {
                found.plain.bare += 1;
                because(&mut found.plain.why, &error);
                // It is at least as safe as it was. What was written of it and could not be checked must not come back
                // by itself, and if it cannot go, both go together.
                match written.filter(|written| system.remove(written).is_err()) {
                    None => found.left.push(old.left(files, place, system)),
                    Some(protected) => stuck.push(Stuck { protected, files, place: place.clone() }),
                }
                return;
            }
        };
        if let Err(error) = result {
            found.plain.bare += 1;
            because(&mut found.plain.why, &error);
            stuck.push(Stuck { protected, files, place: place.clone() });
        }
    }

    /// The file that it is in now. Without success, the one that may have it all the same.
    fn protect(
        place: &Place,
        id: Id,
        plain: &Old,
        all: &Path,
        system: &Arc<dyn System>,
    ) -> Result<PathBuf, (Option<PathBuf>, io::Error)> {
        let claim = || {
            fence::check(all)?;
            fs::create_dir_all(all)?;
            let folder = all.join(new_name(&place.name));
            match fs::create_dir(&folder) {
                Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
                _ => {}
            }
            Place::claim(folder)?.ok_or_else(|| io::Error::other("Another window has it."))
        };
        let new = claim().map_err(|error| (None, error))?;
        let (file, slot) = (new.file(id, 0, WHOLE), 0);
        let whose = record::Place { window: new.name.clone(), id, slot };
        if read_whole(&**system, &file, &whose).is_ok_and(|found| plain.is(&found)) {
            return Ok(file);
        }
        let Old { path, root, base, text, since } = plain;
        let (path, root) = (path.clone(), root.clone());
        let about = About { place: whose, generation: 1, sequence: 1, written: *since, path, root, base: *base };
        match write_whole(&**system, &file, &about, text, &|| true, &mut 0) {
            Ok(_) => Ok(file),
            Err(error) => Err((Some(file), error)),
        }
    }
}

#[cfg(all(test, windows))]
mod tests;
