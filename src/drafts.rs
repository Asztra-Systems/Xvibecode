//! Unsaved text, kept in this user's own folder until it is saved or given up. So it is still there after the program,
//! or the session of Windows, ended without asking.
//!
//! The window only says what is unsaved right now. One thread writes it down, always the newest there is, and takes away
//! what is not needed any more. As it is the only one, nothing that was given up can come back by a write that was late.
//! None of it knows the window, so what Windows says at the end of a session can be answered whatever the window is doing.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use xvc_base::{Expected, fence, patiently, replace_file};

use crate::app::{Id, next_id};
use crate::disk::Contents;

/// Text is written once typing has paused for this long, and at least this often while it goes on.
const PAUSE: Duration = Duration::from_millis(750);
const AT_LEAST_EVERY: Duration = Duration::from_secs(5);
/// After a write that failed.
const AGAIN_AFTER: Duration = Duration::from_secs(5);
/// How long the end of a session may be held up. Windows itself waits for five seconds.
const LAST_WRITE: Duration = Duration::from_millis(2500);

const HEAD: &str = "xvibecode unsaved 1";
const DRAFT: &str = "draft";
/// One that cannot be read. It stays for whoever wants to look at it, and is not offered.
const DAMAGED: &str = "damaged";
const LOCK: &str = "lock";

/// Tells one version of a file from another: a number made of its bytes, and how many there are.
type Print = (u64, u64);

fn print<'a>(pieces: impl Iterator<Item = &'a [u8]>) -> Print {
    pieces.fold((0xcbf2_9ce4_8422_2325, 0), |(print, length), piece| {
        let print = piece.iter().fold(print, |print, byte| (print ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3));
        (print, length + piece.len() as u64)
    })
}

/// The text of a file that is not saved. To copy it costs next to nothing.
#[derive(Clone)]
pub struct Draft {
    pub path: PathBuf,
    /// The opened folder that it belongs to.
    pub root: PathBuf,
    pub text: Contents,
    /// The version on disk that it was made from.
    pub base: Contents,
    /// Counts the edits, and the versions on disk.
    pub state: (u64, u64),
}

impl Draft {
    /// Whether what is written down for the one is right for the other.
    fn is(&self, other: &Self) -> bool {
        self.state == other.state && self.path == other.path && self.root == other.root
    }

    fn write(&self, to: &Path) -> io::Result<()> {
        let (base, length) = print(self.base.pieces());
        // Neither can have a line break on Windows. Elsewhere such a path is one that is not there.
        let line = |path: &Path| path.to_string_lossy().replace(['\n', '\r'], " ");
        let about = format!("path {}\nroot {}\nbase {base:016x} {length}\n\n", line(&self.path), line(&self.root));
        let (check, _) = print(std::iter::once(about.as_bytes()).chain(self.text.pieces()));
        let head = format!("{HEAD}\ncheck {check:016x}\n{about}");
        let pieces = std::iter::once(head.as_bytes()).chain(self.text.pieces());
        replace_file(to, pieces, Expected::Anything).map_err(io::Error::other)
    }
}

/// A folder for the drafts of one window. Whoever has its lock is the only one to look into it. The lock is gone with
/// the program, however that ends.
struct Place {
    folder: PathBuf,
    _lock: File,
}

impl Place {
    fn make(all: &Path) -> io::Result<Self> {
        fence::check(all)?;
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        let folder = all.join(format!("{since}-{}-{}", std::process::id(), next_id()));
        fs::create_dir_all(&folder)?;
        Self::claim(folder)?.ok_or_else(|| io::Error::other("Another window has the same folder."))
    }

    /// Nothing if its window is still there.
    fn claim(folder: PathBuf) -> io::Result<Option<Self>> {
        fence::check(&folder)?;
        let lock = File::options().create(true).truncate(false).read(true).write(true).open(folder.join(LOCK))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self { folder, _lock: lock })),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(error)) => Err(error),
        }
    }

    fn file(&self, id: Id) -> PathBuf {
        self.folder.join(format!("{id}.{DRAFT}"))
    }

    /// Take the folder away once nothing in it is worth keeping. What an interrupted write left behind is not.
    fn tidy(&self) {
        let Ok(names) = fs::read_dir(&self.folder) else { return };
        let rest: Vec<_> = names.filter_map(|entry| Some(entry.ok()?.path())).collect();
        if rest.iter().any(|path| has_ending(path, DRAFT) || has_ending(path, DAMAGED)) {
            return;
        }
        for path in rest {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir(&self.folder);
    }
}

fn has_ending(path: &Path, ending: &str) -> bool {
    path.extension().is_some_and(|own| own == ending)
}

fn remove(file: &Path) -> io::Result<()> {
    fence::check(file)?;
    match patiently(|| fs::remove_file(file)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Text that a window left behind when it ended.
pub struct Left {
    pub id: Id,
    pub path: PathBuf,
    pub root: PathBuf,
    pub text: Contents,
    base: Print,
    pub since: SystemTime,
    file: PathBuf,
    place: Arc<Place>,
}

impl Left {
    /// Whether it was made from this version.
    pub fn is_from(&self, version: &Contents) -> bool {
        self.base == print(version.pieces())
    }

    /// It is saved, given up, or written down by this window.
    pub fn remove(&self) -> io::Result<()> {
        remove(&self.file)?;
        self.place.tidy();
        Ok(())
    }

    fn read(file: PathBuf, place: &Arc<Place>) -> io::Result<Option<Self>> {
        let bytes = patiently(|| fs::read(&file))?;
        let since = fs::metadata(&file).and_then(|about| about.modified()).unwrap_or(UNIX_EPOCH);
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
            Some((
                PathBuf::from(path),
                PathBuf::from(root),
                (u64::from_str_radix(base.0, 16).ok()?, base.1.parse().ok()?),
                Contents::parse(&rest[end + 2..])?,
            ))
        };
        let Some((path, root, base, text)) = parse() else { return Ok(None) };
        Ok(Some(Self { id: next_id(), path, root, text, base, since, file, place: place.clone() }))
    }
}

/// What the windows that are gone have left, the newest first, and how much of it cannot be read. One that is still there
/// keeps its own. All of it belongs to whoever asked, until that is dropped.
pub fn left(all: &Path) -> (Vec<Left>, usize) {
    let (mut found, mut damaged) = (Vec::new(), 0);
    let folders = fs::read_dir(all).into_iter().flatten().filter_map(|entry| Some(entry.ok()?.path()));
    for folder in folders.filter(|path| path.is_dir()) {
        let names = fs::read_dir(&folder).into_iter().flatten().filter_map(|entry| Some(entry.ok()?.path()));
        let names: Vec<_> = names.collect();
        // A window may be about to begin with it.
        if names.is_empty() {
            continue;
        }
        let Ok(Some(place)) = Place::claim(folder) else { continue };
        let place = Arc::new(place);
        for file in names.into_iter().filter(|path| has_ending(path, DRAFT)) {
            match Left::read(file.clone(), &place) {
                Ok(Some(left)) => found.push(left),
                Ok(None) => {
                    damaged += 1;
                    let _ = fs::rename(&file, file.with_extension(DAMAGED));
                }
                // It cannot be read just now, and may be the next time.
                Err(_) => damaged += 1,
            }
        }
        place.tidy();
    }
    found.sort_by_key(|left| std::cmp::Reverse(left.since));
    (found, damaged)
}

struct Wanted {
    draft: Draft,
    last_edit: Instant,
    /// The first edit that no write has begun with.
    first_edit: Option<Instant>,
    /// Not before this, since the last write failed.
    again_at: Option<Instant>,
}

#[derive(Default)]
struct State {
    /// What is unsaved now.
    wanted: HashMap<Id, Wanted>,
    /// What is written down.
    kept: HashMap<Id, Draft>,
    /// What an earlier window left, and is open in this one. It goes when this one has written it down.
    /// With the edit that brought it in.
    taken: HashMap<Id, (u64, Arc<Left>)>,
    /// Do not wait for a pause, and try each once.
    is_urgent: bool,
    trouble: Option<String>,
    is_running: bool,
    end: Option<End>,
}

impl State {
    /// It is over once nothing waits to be tried again.
    fn see_trouble(&mut self) {
        if self.wanted.values().all(|wanted| wanted.again_at.is_none()) {
            self.trouble = None;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum End {
    /// Everything was saved or given up.
    Clean,
    /// Leave all of it for the next one.
    Leave,
}

enum Step {
    Forget(Vec<Id>, Vec<Arc<Left>>),
    Write(Id, Draft),
    End(End),
}

struct Shared {
    /// Nothing is written without one, and what an earlier window left is still taken care of.
    all: Option<PathBuf>,
    state: Mutex<State>,
    /// Something is to be done, and something was done.
    begin: Condvar,
    done: Condvar,
    failed: Box<dyn Fn() + Send + Sync>,
}

/// The drafts of this window.
pub struct Drafts(Arc<Shared>);

impl Drafts {
    /// `all` is the folder for the drafts of every window. `failed` is called on another thread when one could not be
    /// written, the first time in a row.
    pub fn new(all: Option<PathBuf>, failed: impl Fn() + Send + Sync + 'static) -> Self {
        let (state, begin, done) = (Mutex::default(), Condvar::new(), Condvar::new());
        Self(Arc::new(Shared { all, state, begin, done, failed: Box::new(failed) }))
    }

    /// All that is unsaved right now. What is missing here was saved or given up.
    pub fn follow(&self, unsaved: Vec<(Id, Draft)>) {
        let (now, mut state) = (Instant::now(), self.0.state());
        let is_wanted = |id: &Id| unsaved.iter().any(|(wanted, _)| wanted == id);
        let is_less = !state.wanted.keys().all(is_wanted);
        state.wanted.retain(|id, _| is_wanted(id));
        state.see_trouble();
        let mut is_new = false;
        for (id, draft) in unsaved {
            match state.wanted.get_mut(&id) {
                Some(wanted) if wanted.draft.is(&draft) => {}
                Some(wanted) => {
                    // Whoever waits for a pause finds out by itself that it is not there yet.
                    is_new |= wanted.first_edit.is_none();
                    wanted.first_edit.get_or_insert(now);
                    (wanted.draft, wanted.last_edit) = (draft, now);
                }
                None => {
                    is_new = true;
                    state.wanted.insert(id, Wanted { draft, last_edit: now, first_edit: Some(now), again_at: None });
                }
            }
        }
        if is_new || is_less {
            self.0.go_on(state);
        }
    }

    /// This file has the text of `left` since this edit.
    pub fn take(&self, id: Id, edit: u64, left: Arc<Left>) {
        let mut state = self.0.state();
        state.taken.insert(id, (edit, left));
        self.0.go_on(state);
    }

    pub fn trouble(&self) -> Option<String> {
        self.0.state().trouble.clone()
    }

    /// Everything was saved or given up, so nothing stays. Ends the thread, and waits for that.
    pub fn end(&self) {
        self.0.end(End::Clean);
    }

    /// Write what is unsaved without waiting for a pause. Whether it is written, if `limit` was enough.
    #[cfg(test)]
    pub fn write_now(&self, limit: Duration) -> bool {
        self.0.write_now(limit)
    }

    /// End as if the program had been ended.
    #[cfg(test)]
    pub fn leave(&self) {
        self.0.end(End::Leave);
    }

    /// Hear from Windows that the session ends.
    #[cfg(windows)]
    pub fn watch_session(&self, window: raw_window_handle::WindowHandle) {
        if let raw_window_handle::RawWindowHandle::Win32(window) = window.as_raw() {
            session::watch(window.hwnd.get() as _, &self.0);
        }
    }
}

impl Drop for Drafts {
    fn drop(&mut self) {
        self.0.end(End::Leave);
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn go_on(self: &Arc<Self>, mut state: MutexGuard<State>) {
        // A window in which nothing is ever unsaved needs no thread and no folder.
        let is_idle = state.wanted.is_empty() && state.taken.is_empty() && state.kept.is_empty();
        if !state.is_running && !is_idle && state.end.is_none() {
            let shared = self.clone();
            let began = thread::Builder::new().name("drafts".into()).spawn(move || shared.run());
            state.is_running = began.is_ok();
            if let Err(error) = began {
                self.fail(&mut state, &error);
            }
        }
        drop(state);
        self.begin.notify_all();
    }

    fn fail(&self, state: &mut State, error: &io::Error) {
        if state.trouble.replace(error.to_string()).is_none() {
            (self.failed)();
        }
    }

    fn end(&self, end: End) {
        let mut state = self.state();
        state.end.get_or_insert(end);
        self.begin.notify_all();
        let limit = Instant::now() + LAST_WRITE;
        while state.is_running && Instant::now() < limit {
            let wait = limit.saturating_duration_since(Instant::now());
            state = self.done.wait_timeout(state, wait).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    fn hurry(&self) {
        let mut state = self.state();
        state.is_urgent = state.is_running;
        state.wanted.values_mut().for_each(|wanted| wanted.again_at = None);
        self.begin.notify_all();
    }

    fn write_now(&self, limit: Duration) -> bool {
        self.hurry();
        let (limit, mut state) = (Instant::now() + limit, self.state());
        while state.is_urgent && Instant::now() < limit {
            let wait = limit.saturating_duration_since(Instant::now());
            state = self.done.wait_timeout(state, wait).unwrap_or_else(PoisonError::into_inner).0;
        }
        !state.is_urgent && state.trouble.is_none()
    }

    /// What is to be done next. Waits until there is something.
    fn next(&self) -> Step {
        let mut state = self.state();
        loop {
            if let Some(end) = state.end {
                return Step::End(end);
            }
            let gone = |id: &&Id| !state.wanted.contains_key(id);
            let kept: Vec<_> = state.kept.keys().filter(gone).copied().collect();
            let taken: Vec<_> = state.taken.keys().filter(gone).copied().collect();
            if !kept.is_empty() || !taken.is_empty() {
                kept.iter().for_each(|id| _ = state.kept.remove(id));
                let taken = taken.iter().filter_map(|id| state.taken.remove(id)).map(|(_, left)| left).collect();
                return Step::Forget(kept, taken);
            }
            let now = Instant::now();
            let is_due = |(id, wanted): (&Id, &Wanted)| {
                if self.all.is_none() || state.kept.get(id).is_some_and(|kept| kept.is(&wanted.draft)) {
                    return None;
                }
                let paused = wanted.last_edit + PAUSE;
                let at = wanted.first_edit.map_or(paused, |first| paused.min(first + AT_LEAST_EVERY));
                Some((wanted.again_at.unwrap_or(if state.is_urgent { now } else { at }), *id))
            };
            let first = state.wanted.iter().filter_map(is_due).min();
            if state.is_urgent && first.is_none_or(|(at, _)| at > now) {
                state.is_urgent = false;
                self.done.notify_all();
                continue;
            }
            let Some((at, id)) = first else {
                state = self.begin.wait(state).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            if at <= now
                && let Some(wanted) = state.wanted.get_mut(&id)
            {
                wanted.first_edit = None;
                return Step::Write(id, wanted.draft.clone());
            }
            state = self.begin.wait_timeout(state, at - now).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    fn run(&self) {
        let mut place = None;
        loop {
            match self.next() {
                Step::Write(id, draft) => {
                    let written = self.write(&mut place, id, &draft);
                    let mut state = self.state();
                    match written {
                        Ok(()) => {
                            let has_it = state.taken.get(&id).is_some_and(|(edit, _)| draft.state.0 >= *edit);
                            let taken = if has_it { state.taken.remove(&id) } else { None };
                            state.kept.insert(id, draft);
                            if let Some(wanted) = state.wanted.get_mut(&id) {
                                wanted.again_at = None;
                            }
                            state.see_trouble();
                            drop(state);
                            taken.iter().for_each(|(_, left)| _ = left.remove());
                        }
                        Err(error) => {
                            if let Some(wanted) = state.wanted.get_mut(&id) {
                                wanted.again_at = Some(Instant::now() + AGAIN_AFTER);
                            }
                            self.fail(&mut state, &error);
                        }
                    }
                }
                Step::Forget(kept, taken) => forget(place.as_ref(), &kept, &taken),
                Step::End(end) => {
                    if end == End::Clean {
                        let (kept, taken) = {
                            let mut state = self.state();
                            (state.kept.drain().map(|(id, _)| id).collect::<Vec<_>>(), std::mem::take(&mut state.taken))
                        };
                        forget(place.as_ref(), &kept, &taken.into_values().map(|(_, left)| left).collect::<Vec<_>>());
                        place.iter().for_each(Place::tidy);
                    }
                    // Only then may another window look into it.
                    drop(place);
                    self.state().is_running = false;
                    return self.done.notify_all();
                }
            }
        }
    }

    fn write(&self, place: &mut Option<Place>, id: Id, draft: &Draft) -> io::Result<()> {
        let all = self.all.as_ref().ok_or(io::ErrorKind::NotFound)?;
        // Somebody may have cleared it away.
        let is_there = place.as_ref().is_some_and(|place| place.folder.is_dir());
        if !is_there {
            *place = Some(Place::make(all)?);
            // What was in the old one has to be written anew as well.
            self.state().kept.clear();
        }
        draft.write(&place.as_ref().ok_or(io::ErrorKind::NotFound)?.file(id))
    }
}

/// If one cannot be removed it is offered again some day, which is better than one that is missing.
fn forget(place: Option<&Place>, kept: &[Id], taken: &[Arc<Left>]) {
    if let Some(place) = place {
        kept.iter().for_each(|id| _ = remove(&place.file(*id)));
    }
    taken.iter().for_each(|left| _ = left.remove());
}

/// What Windows sends to every window before it ends the session. A program that takes its time or shows a question then
/// is ended all the same, so this only writes down what is not written yet, and that in the time there is.
#[cfg(windows)]
#[allow(unsafe_code)]
mod session {
    use std::sync::{Arc, OnceLock};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, GWLP_WNDPROC, SetWindowLongPtrW, WM_ENDSESSION, WM_QUERYENDSESSION, WNDPROC,
    };

    use super::{LAST_WRITE, Shared};

    static WATCHED: OnceLock<(Arc<Shared>, WNDPROC)> = OnceLock::new();

    pub fn watch(window: HWND, shared: &Arc<Shared>) {
        let shared = shared.clone();
        WATCHED.get_or_init(|| {
            // SAFETY: the window is of this thread, and there is one. What is called instead stays as long as the
            // program, and calls what was there before with all that it gets.
            let before = unsafe { SetWindowLongPtrW(window, GWLP_WNDPROC, hear as *const () as isize) };
            // SAFETY: that is what Windows gives back for this index, or nothing.
            (shared, unsafe { std::mem::transmute::<isize, WNDPROC>(before) })
        });
    }

    unsafe extern "system" fn hear(window: HWND, message: u32, one: WPARAM, two: LPARAM) -> LRESULT {
        let Some((shared, before)) = WATCHED.get() else {
            // SAFETY: handed on as it came. This is so only while the line above has not come back yet.
            return unsafe { DefWindowProcW(window, message, one, two) };
        };
        match message {
            // The answer is what it always was, and comes at once. The session may go on after all.
            WM_QUERYENDSESSION => shared.hurry(),
            WM_ENDSESSION if one != 0 => _ = shared.write_now(LAST_WRITE),
            _ => {}
        }
        // SAFETY: as above.
        unsafe { CallWindowProcW(*before, window, message, one, two) }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use floem::views::editor::core::xi_rope::Rope;
    use tempfile::TempDir;

    use super::*;

    const SOON: Duration = Duration::from_secs(20);

    fn contents(text: &str, bom: bool) -> Contents {
        Contents { text: Rope::from(text), bom }
    }

    fn draft(name: &str, text: &str, edits: u64) -> Draft {
        let root = PathBuf::from(r"C:\work\naïve ✓");
        Draft {
            path: root.join(name),
            root,
            text: contents(text, false),
            base: contents("base", false),
            state: (edits, 0),
        }
    }

    fn drafts(folder: &TempDir) -> Drafts {
        Drafts::new(Some(folder.path().join("all")), || ())
    }

    fn found(folder: &TempDir) -> Vec<(String, String)> {
        let (left, damaged) = left(&folder.path().join("all"));
        assert_eq!(damaged, 0);
        let mut found: Vec<_> =
            left.iter().map(|left| (crate::disk::name(&left.path), String::from(&left.text.text))).collect();
        found.sort();
        found
    }

    fn files(folder: &TempDir) -> Vec<PathBuf> {
        let below = |path: PathBuf| fs::read_dir(path).into_iter().flatten().map(|entry| entry.unwrap().path());
        below(folder.path().join("all")).flat_map(below).collect()
    }

    fn drafts_in(folder: &TempDir) -> Vec<PathBuf> {
        files(folder).into_iter().filter(|path| has_ending(path, DRAFT)).collect()
    }

    #[test]
    fn every_byte_comes_back() {
        let folder = tempfile::tempdir().unwrap();
        let texts = [
            ("", false),
            ("one\r\ntwo\nthree", true),
            ("\n\npath x\nroot y\n\n", false),
            ("ǘ → 😀 \u{10FFFF}\r\n", true),
        ];
        for (text, bom) in texts {
            let drafts = drafts(&folder);
            let base = contents("the version before\r\n", bom);
            let wanted = Draft { text: contents(text, bom), base: base.clone(), ..draft("notes é.txt", "", 1) };
            drafts.follow(vec![(1, wanted.clone())]);
            assert!(drafts.write_now(SOON));
            drop(drafts);
            let (left, damaged) = left(&folder.path().join("all"));
            let [one] = &left[..] else { panic!("one text") };
            assert_eq!((&one.path, &one.root, &one.text), (&wanted.path, &wanted.root, &wanted.text));
            assert!(damaged == 0 && one.is_from(&base) && !one.is_from(&contents("the version before\n", bom)));
            one.remove().unwrap();
            assert_eq!(fs::read_dir(folder.path().join("all")).unwrap().count(), 0, "nothing is left of the window");
        }
    }

    #[test]
    fn what_a_window_still_has_is_not_offered_to_another() {
        let folder = tempfile::tempdir().unwrap();
        let (first, second) = (drafts(&folder), drafts(&folder));
        first.follow(vec![(1, draft("notes.txt", "of the first", 1))]);
        second.follow(vec![(1, draft("notes.txt", "of the second", 1))]);
        assert!(first.write_now(SOON) && second.write_now(SOON));
        assert_eq!(found(&folder), []);
        drop(first);
        let all = folder.path().join("all");
        let (held, _) = left(&all);
        assert_eq!(held.iter().map(|left| String::from(&left.text.text)).collect::<Vec<_>>(), ["of the first"]);
        assert_eq!(found(&folder), [], "who asked first has it");
        drop(held);
        assert_eq!(found(&folder), [("notes.txt".into(), "of the first".into())], "nobody decided about it");
        assert!(second.write_now(SOON));
        drop(second);
        assert_eq!(found(&folder).len(), 2);
    }

    #[test]
    fn only_the_newest_is_kept_and_what_was_given_up_stays_away() {
        let folder = tempfile::tempdir().unwrap();
        let drafts = drafts(&folder);
        for edit in 1..200 {
            let mut now = vec![(1, draft("a.txt", &format!("a{edit}"), edit))];
            // The other one is given up every second time, with a write of it on its way.
            if edit % 2 == 0 {
                now.push((2, draft("b.txt", &format!("b{edit}"), edit)));
            }
            drafts.follow(now);
            drafts.0.hurry();
        }
        assert!(drafts.write_now(SOON));
        drop(drafts);
        assert_eq!(found(&folder), [("a.txt".into(), "a199".into())]);
    }

    #[test]
    fn it_is_written_once_typing_pauses_and_goes_with_a_clean_end() {
        let folder = tempfile::tempdir().unwrap();
        let drafts = drafts(&folder);
        drafts.follow(Vec::new());
        assert!(!folder.path().join("all").exists(), "nothing unsaved, nothing written");
        let begun = Instant::now();
        drafts.follow(vec![(1, draft("a.txt", "a", 1))]);
        while drafts_in(&folder).is_empty() {
            assert!(begun.elapsed() < SOON);
            thread::sleep(Duration::from_millis(5));
        }
        assert!(begun.elapsed() >= PAUSE);
        drafts.end();
        assert_eq!(fs::read_dir(folder.path().join("all")).unwrap().count(), 0);
    }

    #[test]
    fn a_text_that_was_cut_short_or_changed_is_told_of_once_and_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let all = folder.path().join("all");
        let drafts = drafts(&folder);
        let texts: Vec<_> = (1..=5).map(|id| (id, draft(&format!("{id}.txt"), "a longer text", 1))).collect();
        drafts.follow(texts);
        assert!(drafts.write_now(SOON));
        drop(drafts);
        let mut written = drafts_in(&folder);
        written.sort();
        let whole = fs::read(&written[0]).unwrap();
        fs::write(&written[0], &whole[..whole.len() - 1]).unwrap();
        fs::write(&written[1], &whole[..40]).unwrap();
        fs::write(&written[2], "").unwrap();
        let mut changed = fs::read(&written[3]).unwrap();
        *changed.last_mut().unwrap() ^= 1;
        fs::write(&written[3], &changed).unwrap();
        // The draft of a write that was cut off.
        fs::write(written[4].with_file_name(".5.draft.1-0.saving"), "half").unwrap();
        let (good, damaged) = left(&all);
        assert_eq!((good.len(), damaged), (1, 4));
        drop(good);
        let (good, damaged) = left(&all);
        assert_eq!((good.len(), damaged), (1, 0));
        good[0].remove().unwrap();
        assert_eq!(files(&folder).iter().filter(|path| has_ending(path, DAMAGED)).count(), 4, "they stay");
        assert!(changed == fs::read(written[3].with_extension(DAMAGED)).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn a_write_that_fails_leaves_the_last_one_and_is_told_of_once() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = tempfile::tempdir().unwrap();
        let told = Arc::new(AtomicUsize::new(0));
        let count = told.clone();
        let failed = move || _ = count.fetch_add(1, Ordering::SeqCst);
        let drafts = Drafts::new(Some(folder.path().join("all")), failed);
        drafts.follow(vec![(1, draft("a.txt", "first", 1))]);
        assert!(drafts.write_now(SOON));
        let file = drafts_in(&folder).remove(0);
        let before = fs::read(&file).unwrap();
        // Another program holds it, so that nobody can replace it.
        let held = File::options().read(true).share_mode(1).open(&file).unwrap();
        for edit in 2..4 {
            // What can be written is, whatever came before it.
            drafts.follow(vec![(1, draft("a.txt", "second", edit)), (2, draft("b.txt", "other", edit))]);
            assert!(!drafts.write_now(SOON));
            assert_eq!(drafts_in(&folder).len(), 2);
        }
        assert!(drafts.trouble().is_some());
        assert_eq!((told.load(Ordering::SeqCst), fs::read(&file).unwrap()), (1, before));
        drop(held);
        assert!(drafts.write_now(SOON));
        assert_eq!(drafts.trouble(), None);
        drop(drafts);
        assert_eq!(found(&folder), [("a.txt".into(), "second".into()), ("b.txt".into(), "other".into())]);
    }

    #[test]
    fn without_a_folder_to_write_to_it_says_so_and_tries_again() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("all"), "in the way").unwrap();
        let drafts = drafts(&folder);
        drafts.follow(vec![(1, draft("a.txt", "text", 1))]);
        assert!(!drafts.write_now(SOON) && drafts.trouble().is_some());
        fs::remove_file(folder.path().join("all")).unwrap();
        assert!(drafts.write_now(SOON));
        // Somebody clears it away while the window is there.
        fs::remove_dir_all(folder.path().join("all")).unwrap();
        drafts.follow(vec![(1, draft("a.txt", "more", 2))]);
        assert!(drafts.write_now(SOON));
        drop(drafts);
        assert_eq!(found(&folder), [("a.txt".into(), "more".into())]);
    }

    #[test]
    fn what_was_left_goes_only_once_it_is_written_down_anew() {
        let folder = tempfile::tempdir().unwrap();
        let earlier = drafts(&folder);
        earlier.follow(vec![(1, draft("a.txt", "left", 1))]);
        assert!(earlier.write_now(SOON));
        drop(earlier);
        let old = drafts_in(&folder).remove(0);
        let take = || Arc::new(left(&folder.path().join("all")).0.remove(0));

        // Where nothing is kept, it stays until it is saved or given up.
        let off = Drafts::new(None, || ());
        off.follow(vec![(7, draft("a.txt", "left", 3))]);
        off.take(7, 3, take());
        assert!(off.write_now(SOON) && old.exists());
        drop(off);
        assert!(old.exists());

        let drafts = drafts(&folder);
        drafts.follow(vec![(7, draft("a.txt", "left", 3))]);
        drafts.take(7, 3, take());
        assert!(drafts.write_now(SOON));
        let end = Instant::now() + SOON;
        while old.exists() {
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(drafts_in(&folder).len(), 1);
        drop(drafts);
        assert_eq!(found(&folder), [("a.txt".into(), "left".into())]);
    }
}
