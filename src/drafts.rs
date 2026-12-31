//! Unsaved text, kept in this user's own folder until it is saved or given up. So it is still there after the program,
//! or the session of Windows, ended without asking.
//!
//! The window only says what is unsaved right now. One thread writes it down, always the newest there is, and takes away
//! what is not needed any more. As it is the only one, nothing that was given up can come back by a write that was late.
//! None of it knows the window, so what Windows says at the end of a session can be answered whatever the window is doing.
//! How it is written is in [`crate::store`].

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::app::Id;
use crate::disk::Contents;
use crate::store::{Left, Store, System};

/// Text is written once typing has paused for this long, and at least this often while it goes on.
const PAUSE: Duration = Duration::from_millis(750);
const AT_LEAST_EVERY: Duration = Duration::from_secs(5);
/// Windows takes about this long to protect a byte and to open it again. A write begins earlier by that, so that a long
/// text is not without protection for longer than a short one.
const FOR_EACH_BYTE: Duration = Duration::from_nanos(90);
const EARLIER: Duration = Duration::from_millis(2500);
/// After a write that failed, and at most after it failed many times.
const AGAIN_AFTER: Duration = Duration::from_secs(5);
const AGAIN_AT_LAST: Duration = Duration::from_secs(60);
/// How long the end of a session may be held up. Windows itself waits for five seconds.
const LAST_WRITE: Duration = Duration::from_millis(2500);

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
}

/// Unsaved text that cannot be kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Trouble {
    pub why: String,
    pub files: Vec<Id>,
}

struct Wanted {
    draft: Draft,
    last_edit: Instant,
    /// The first edit that no write has begun with.
    first_edit: Option<Instant>,
    /// How often it could not be written in a row, why, and when to try again.
    failures: u32,
    why: Option<String>,
    again_at: Option<Instant>,
}

#[derive(Default)]
struct State {
    /// What is unsaved now.
    wanted: HashMap<Id, Wanted>,
    /// What there may be a file of, though the write of it failed.
    tried: HashSet<Id>,
    /// What is written down, and since when.
    kept: HashMap<Id, (Draft, SystemTime)>,
    /// What an earlier window left, and is open in this one. It goes when this one has written it down.
    /// With the edit that brought it in.
    taken: HashMap<Id, (u64, Arc<Left>)>,
    /// Nothing more is written. What is written down stays until it is saved or given up.
    is_off: bool,
    /// The user has said no in this window, which could not be written down.
    is_refused: bool,
    /// Do not wait for a pause, and try each once.
    is_urgent: bool,
    /// Something that was given up could not be removed, and it is tried again then.
    clear_at: Option<Instant>,
    is_running: bool,
    end: Option<End>,
}

impl State {
    fn trouble(&self) -> Option<Trouble> {
        let failed = self.wanted.iter().filter(|_| !self.is_off);
        let mut failed: Vec<_> = failed.filter_map(|(id, wanted)| Some((*id, wanted.why.clone()?))).collect();
        failed.sort();
        Some(Trouble { why: failed.first()?.1.clone(), files: failed.into_iter().map(|(id, _)| id).collect() })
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
    /// Try again to remove what could not be removed.
    Clear,
    Write(Id, Draft),
    End(End),
}

struct Shared {
    /// Where the texts of every window are. Nothing is written without it, and what an earlier window left is still
    /// taken care of.
    all: Option<PathBuf>,
    /// Whether this user wants it. Asked before every write, as another window may have been told.
    is_allowed: Box<dyn Fn() -> bool + Send + Sync>,
    system: Arc<dyn System>,
    state: Mutex<State>,
    /// Something is to be done, and something was done.
    begin: Condvar,
    done: Condvar,
    changed: Box<dyn Fn() + Send + Sync>,
}

/// The drafts of this window.
pub struct Drafts(Arc<Shared>);

impl Drafts {
    /// `changed` is called on another thread when a text cannot be kept, when it can again, and when somebody has turned
    /// this off or on.
    pub fn new(
        all: Option<PathBuf>,
        system: Arc<dyn System>,
        is_allowed: impl Fn() -> bool + Send + Sync + 'static,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let state = Mutex::new(State { is_off: !is_allowed(), ..State::default() });
        let (is_allowed, changed, begin, done) =
            (Box::new(is_allowed), Box::new(changed), <_>::default(), <_>::default());
        Self(Arc::new(Shared { all, is_allowed, system, state, begin, done, changed }))
    }

    /// All that is unsaved right now. What is missing here was saved or given up.
    pub fn follow(&self, unsaved: Vec<(Id, Draft)>) {
        let (now, mut state) = (Instant::now(), self.0.state());
        let is_wanted = |id: &Id| unsaved.iter().any(|(wanted, _)| wanted == id);
        let (is_less, before) = (!state.wanted.keys().all(is_wanted), state.trouble());
        state.wanted.retain(|id, _| is_wanted(id));
        let is_better = before != state.trouble();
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
                    let (last_edit, first_edit) = (now, Some(now));
                    let wanted = Wanted { draft, last_edit, first_edit, failures: 0, why: None, again_at: None };
                    state.wanted.insert(id, wanted);
                }
            }
        }
        if is_new || is_less {
            self.0.go_on(state);
        } else {
            drop(state);
        }
        if is_better {
            (self.0.changed)();
        }
    }

    /// This file has the text of `left` since this edit.
    pub fn take(&self, id: Id, edit: u64, left: Arc<Left>) {
        let mut state = self.0.state();
        state.taken.insert(id, (edit, left));
        self.0.go_on(state);
    }

    /// What cannot be kept, as long as that is so.
    pub fn trouble(&self) -> Option<Trouble> {
        self.0.state().trouble()
    }

    /// When this text was last written down.
    pub fn kept_since(&self, id: Id) -> Option<SystemTime> {
        self.0.state().kept.get(&id).map(|(_, since)| *since)
    }

    /// Try now what failed.
    pub fn try_again(&self) {
        self.0.go_on(self.0.state());
        self.0.hurry();
    }

    pub fn is_on(&self) -> bool {
        self.0.all.is_some() && !self.0.state().is_off
    }

    /// The user has turned it off or on, here or in another window. Off, even a write that has begun does not come to
    /// anything.
    pub fn look_whether_on(&self) {
        let is_allowed = (self.0.is_allowed)();
        let mut state = self.0.state();
        let is_off = !is_allowed || state.is_refused;
        if state.is_off != is_off {
            state.is_off = is_off;
            self.0.go_on(state);
            (self.0.changed)();
        }
    }

    /// Whatever stands in the preferences, it is off here, or that is over.
    pub fn refuse(&self, is_refused: bool) {
        self.0.state().is_refused = is_refused;
        self.look_whether_on();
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

/// When a text is written: once typing pauses, and at the latest some time after the first edit that is not written.
fn due(last_edit: Instant, first_edit: Option<Instant>, length: usize) -> Instant {
    let earlier = (FOR_EACH_BYTE * u32::try_from(length).unwrap_or(u32::MAX)).min(EARLIER);
    let paused = last_edit + PAUSE;
    first_edit.map_or(paused, |first| paused.min(first + (AT_LEAST_EVERY - earlier)))
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn go_on(self: &Arc<Self>, mut state: MutexGuard<State>) {
        // A window in which nothing is ever unsaved needs no thread and no folder.
        let is_idle = state.wanted.is_empty() && state.taken.is_empty() && state.tried.is_empty();
        if !state.is_running && !is_idle && state.end.is_none() {
            let shared = self.clone();
            let began = thread::Builder::new().name("drafts".into()).spawn(move || shared.run());
            state.is_running = began.is_ok();
            if let Err(error) = began {
                state.wanted.values_mut().for_each(|wanted| wanted.why = Some(error.to_string()));
                drop(state);
                return (self.changed)();
            }
        }
        drop(state);
        self.begin.notify_all();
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
        !state.is_urgent && state.trouble().is_none()
    }

    /// What is to be done next. Waits until there is something.
    fn next(&self) -> Step {
        let mut state = self.state();
        loop {
            if let Some(end) = state.end {
                return Step::End(end);
            }
            let gone = |id: &&Id| !state.wanted.contains_key(id);
            let tried: Vec<_> = state.tried.iter().filter(gone).copied().collect();
            let taken: Vec<_> = state.taken.keys().filter(gone).copied().collect();
            if !tried.is_empty() || !taken.is_empty() {
                for id in &tried {
                    state.tried.remove(id);
                    state.kept.remove(id);
                }
                let taken = taken.iter().filter_map(|id| state.taken.remove(id)).map(|(_, left)| left).collect();
                return Step::Forget(tried, taken);
            }
            let now = Instant::now();
            let is_due = |(id, wanted): (&Id, &Wanted)| {
                let is_kept = || state.kept.get(id).is_some_and(|(kept, _)| kept.is(&wanted.draft));
                if self.all.is_none() || state.is_off || is_kept() {
                    return None;
                }
                let at = due(wanted.last_edit, wanted.first_edit, wanted.draft.text.text.len());
                Some((wanted.again_at.unwrap_or(if state.is_urgent { now } else { at }), *id))
            };
            let first = state.wanted.iter().filter_map(is_due).min();
            if state.is_urgent && first.is_none_or(|(at, _)| at > now) {
                state.is_urgent = false;
                self.done.notify_all();
                continue;
            }
            if let Some((at, id)) = first
                && at <= now
                && let Some(wanted) = state.wanted.get_mut(&id)
            {
                wanted.first_edit = None;
                let draft = wanted.draft.clone();
                state.tried.insert(id);
                return Step::Write(id, draft);
            }
            if state.clear_at.is_some_and(|at| at <= now) {
                state.clear_at = None;
                return Step::Clear;
            }
            let next = first.map(|(at, _)| at).into_iter().chain(state.clear_at).min();
            state = match next {
                Some(at) => self.begin.wait_timeout(state, at - now).unwrap_or_else(PoisonError::into_inner).0,
                None => self.begin.wait(state).unwrap_or_else(PoisonError::into_inner),
            };
        }
    }

    fn run(&self) {
        let mut store = self.all.clone().map(|all| Store::new(all, self.system.clone()));
        // What earlier windows left and is not needed any more, but could not be removed yet.
        let mut leaving = Vec::<Arc<Left>>::new();
        loop {
            match self.next() {
                Step::Write(id, draft) => {
                    let Some(store) = &mut store else { continue };
                    leaving.extend(self.write(store, id, draft));
                }
                Step::Forget(kept, taken) => {
                    store.iter_mut().for_each(|store| kept.iter().for_each(|id| store.forget(*id)));
                    leaving.extend(taken);
                }
                Step::Clear => {}
                Step::End(end) => {
                    let (kept, taken) = {
                        let mut state = self.state();
                        // Those are still to come back.
                        if end == End::Leave {
                            state.taken.clear();
                        }
                        (std::mem::take(&mut state.kept), std::mem::take(&mut state.taken))
                    };
                    leaving.extend(taken.into_values().map(|(_, left)| left));
                    leaving.iter().for_each(|left| _ = left.remove());
                    match store {
                        Some(mut store) if end == End::Clean => store.end(),
                        Some(mut store) => _ = store.clear(),
                        None => {}
                    }
                    drop(kept);
                    // The folder is let go by now. Only then may another window look into it.
                    self.state().is_running = false;
                    return self.done.notify_all();
                }
            }
            // If one cannot be removed it is offered again some day, which is better than one that is missing.
            leaving.retain(|left| left.remove().is_err());
            let is_clear = store.as_mut().is_none_or(Store::clear);
            if !is_clear || !leaving.is_empty() {
                self.state().clear_at.get_or_insert(Instant::now() + AGAIN_AFTER);
            }
        }
    }

    /// Gives back what an earlier window left of this text, which is not needed any more then.
    fn write(&self, store: &mut Store, id: Id, draft: Draft) -> Option<Arc<Left>> {
        if !(self.is_allowed)() {
            self.state().is_off = true;
            (self.changed)();
            return None;
        }
        // Somebody may have cleared it away. Then all of it has to be written anew.
        if store.is_lost() {
            self.state().kept.clear();
        }
        let is_wanted = || {
            let state = self.state();
            !state.is_off && state.end != Some(End::Clean) && state.wanted.contains_key(&id)
        };
        let written = store.write(id, &draft, &is_wanted);
        let mut state = self.state();
        let before = state.trouble();
        let mut taken = None;
        match written {
            Ok(false) => {}
            Ok(true) => {
                if state.taken.get(&id).is_some_and(|(edit, _)| draft.state.0 >= *edit) {
                    taken = state.taken.remove(&id).map(|(_, left)| left);
                }
                state.kept.insert(id, (draft, SystemTime::now()));
                if let Some(wanted) = state.wanted.get_mut(&id) {
                    (wanted.failures, wanted.why, wanted.again_at) = (0, None, None);
                }
            }
            Err(error) => {
                if let Some(wanted) = state.wanted.get_mut(&id) {
                    let wait = (AGAIN_AFTER * 2u32.pow(wanted.failures.min(8))).min(AGAIN_AT_LAST);
                    (wanted.failures, wanted.why) = (wanted.failures + 1, Some(error.to_string()));
                    // The edits it has are as old as they were.
                    wanted.first_edit.get_or_insert_with(Instant::now);
                    wanted.again_at = Some(Instant::now() + wait);
                }
            }
        }
        let is_changed = before != state.trouble();
        drop(state);
        if is_changed {
            (self.changed)();
        }
        taken
    }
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

#[cfg(all(test, windows))]
mod tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::{fs, io};

    use floem::views::editor::core::rope::Rope;
    use tempfile::TempDir;

    use super::*;
    use crate::store::{Windows, left};

    const SOON: Duration = Duration::from_secs(20);

    fn draft(name: &str, text: &str, edits: u64) -> Draft {
        let root = PathBuf::from(r"C:\work");
        let contents = |text: &str| Contents { text: Rope::from(text), bom: false };
        Draft { path: root.join(name), root, text: contents(text), base: contents("base"), state: (edits, 0) }
    }

    fn all(folder: &TempDir) -> PathBuf {
        folder.path().join("all")
    }

    fn drafts(folder: &TempDir) -> Drafts {
        Drafts::new(Some(all(folder)), Arc::new(Windows), || true, || ())
    }

    fn take(folder: &TempDir) -> Vec<Left> {
        let found = left(&all(folder), &folder.path().join("old"), &(Arc::new(Windows) as Arc<dyn System>));
        assert_eq!((found.damaged, found.locked), (0, 0));
        found.left
    }

    fn found(folder: &TempDir) -> Vec<(String, String)> {
        let mut found: Vec<_> =
            take(folder).iter().map(|left| (crate::disk::name(&left.path), String::from(&left.text.text))).collect();
        found.sort();
        found
    }

    fn records(folder: &TempDir) -> usize {
        let below = |path: PathBuf| fs::read_dir(path).into_iter().flatten().map(|entry| entry.unwrap().path());
        let files = below(all(folder)).flat_map(below);
        files.filter(|path| path.extension().is_some_and(|ending| ending == "whole")).count()
    }

    fn wait_until(what: impl Fn() -> bool) {
        let end = Instant::now() + SOON;
        while !what() {
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Refuses to write as long as it is told to, and says when it is about to.
    #[derive(Default)]
    struct Gate {
        /// It writes, and cannot read that.
        is_blind: AtomicBool,
        is_shut: AtomicBool,
        /// Whoever comes waits here.
        waits: AtomicBool,
        asked: AtomicUsize,
    }

    impl System for Gate {
        fn protect(&self, bytes: &[u8]) -> io::Result<Vec<u8>> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            while self.waits.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }
            Windows.protect(bytes)
        }

        fn open(&self, bytes: &[u8]) -> io::Result<Vec<u8>> {
            if self.is_blind.load(Ordering::SeqCst) { Err(io::ErrorKind::Other.into()) } else { Windows.open(bytes) }
        }

        fn replace(&self, path: &Path, pieces: &[&[u8]]) -> io::Result<()> {
            if self.is_shut.load(Ordering::SeqCst) {
                Err(io::ErrorKind::StorageFull.into())
            } else {
                Windows.replace(path, pieces)
            }
        }
    }

    #[test]
    fn a_long_text_begins_earlier_and_no_text_waits_longer() {
        let start = Instant::now();
        let after = |edit: f64| start + Duration::from_secs_f64(edit);
        let due = |last, first, length| (super::due(after(last), first, length) - start).as_secs_f64();
        assert_eq!(due(0.0, Some(start), 100), 0.75);
        assert_eq!(due(1.0, None, 100), 1.75);
        // While typing goes on, five seconds count from the first edit, and of those the time that Windows needs.
        assert!((due(4.9, Some(start), 1000) - 5.0).abs() < 0.001);
        assert!((due(4.9, Some(start), 15_000_000) - 3.65).abs() < 0.001);
        assert!((due(4.9, Some(start), usize::MAX) - 2.5).abs() < 0.001);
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
        assert!(!all(&folder).exists(), "nothing unsaved, nothing written");
        let begun = Instant::now();
        drafts.follow(vec![(1, draft("a.txt", "a", 1))]);
        wait_until(|| drafts.kept_since(1).is_some());
        assert!(begun.elapsed() >= PAUSE && records(&folder) == 1);
        drafts.end();
        assert_eq!(fs::read_dir(all(&folder)).unwrap().count(), 0);
    }

    /// The text is saved or thrown away, or the user turns all of it off, while it is on its way.
    #[test]
    fn a_write_that_is_late_brings_nothing_back() {
        for case in 0..3 {
            let (folder, gate, is_on) =
                (tempfile::tempdir().unwrap(), Arc::<Gate>::default(), Arc::new(AtomicBool::new(true)));
            let asked = is_on.clone();
            let drafts = Drafts::new(Some(all(&folder)), gate.clone(), move || asked.load(Ordering::SeqCst), || ());
            drafts.follow(vec![(1, draft("a.txt", "first", 1))]);
            assert!(drafts.write_now(SOON));
            gate.waits.store(true, Ordering::SeqCst);
            drafts.follow(vec![(1, draft("a.txt", "second", 2))]);
            drafts.0.hurry();
            wait_until(|| gate.asked.load(Ordering::SeqCst) == 2);
            match case {
                0 => drafts.follow(Vec::new()),
                1 => drafts.0.state().end = Some(End::Clean),
                _ => {
                    is_on.store(false, Ordering::SeqCst);
                    drafts.look_whether_on();
                }
            }
            gate.waits.store(false, Ordering::SeqCst);
            assert!(drafts.write_now(SOON) || case == 1);
            assert_eq!(drafts.is_on(), case != 2);
            drop(drafts);
            // Turned off, what was there stays, as nobody has decided about it.
            let left = if case == 2 { vec![("a.txt".to_owned(), "first".to_owned())] } else { Vec::new() };
            assert_eq!(found(&folder), left, "{case}");
        }
    }

    #[test]
    fn a_text_that_was_there_goes_when_it_is_saved_though_it_is_off() {
        let (folder, is_on) = (tempfile::tempdir().unwrap(), Arc::new(AtomicBool::new(true)));
        let asked = is_on.clone();
        let drafts = Drafts::new(Some(all(&folder)), Arc::new(Windows), move || asked.load(Ordering::SeqCst), || ());
        let texts = |edit| vec![(1, draft("a.txt", "a", edit)), (2, draft("b.txt", "b", edit))];
        drafts.follow(texts(1));
        assert!(drafts.write_now(SOON) && records(&folder) == 2);
        // Another window was told, and this one finds out by itself.
        is_on.store(false, Ordering::SeqCst);
        drafts.follow(texts(2));
        assert!(drafts.write_now(SOON) && !drafts.is_on() && records(&folder) == 2);
        drafts.follow(texts(2).split_off(1));
        wait_until(|| records(&folder) == 1);
        is_on.store(true, Ordering::SeqCst);
        drafts.look_whether_on();
        drafts.follow(vec![(2, draft("b.txt", "more", 3))]);
        assert!(drafts.is_on() && drafts.write_now(SOON));
        // What cannot be written down as a choice counts all the same.
        drafts.refuse(true);
        drafts.look_whether_on();
        assert!(!drafts.is_on());
        drop(drafts);
        assert_eq!(found(&folder), [("b.txt".into(), "more".into())]);
    }

    #[test]
    fn a_write_that_fails_is_told_of_until_it_works_again() {
        let (folder, gate, told) =
            (tempfile::tempdir().unwrap(), Arc::<Gate>::default(), Arc::new(AtomicUsize::new(0)));
        let count = told.clone();
        let changed = move || _ = count.fetch_add(1, Ordering::SeqCst);
        let drafts = Drafts::new(Some(all(&folder)), gate.clone(), || true, changed);
        drafts.follow(vec![(1, draft("a.txt", "first", 1))]);
        assert!(drafts.write_now(SOON));
        let since = drafts.kept_since(1);
        gate.is_shut.store(true, Ordering::SeqCst);
        for edit in 2..5 {
            drafts.follow(vec![(1, draft("a.txt", "second", edit))]);
            assert!(!drafts.write_now(SOON));
        }
        assert_eq!(drafts.trouble().unwrap().files, [1]);
        assert_eq!((told.load(Ordering::SeqCst), drafts.kept_since(1)), (1, since));
        // It waits longer each time, and not for ever.
        let wait = drafts.0.state().wanted[&1].again_at.unwrap() - Instant::now();
        assert!(wait > AGAIN_AFTER * 3 && wait <= AGAIN_AT_LAST);
        gate.is_shut.store(false, Ordering::SeqCst);
        drafts.try_again();
        assert!(drafts.write_now(SOON) && drafts.trouble().is_none());
        assert!(told.load(Ordering::SeqCst) == 2 && drafts.kept_since(1) > since);
        // It is over as well when nothing is unsaved any more.
        gate.is_shut.store(true, Ordering::SeqCst);
        drafts.follow(vec![(1, draft("a.txt", "third", 9))]);
        assert!(!drafts.write_now(SOON));
        drafts.follow(Vec::new());
        assert!(drafts.trouble().is_none() && told.load(Ordering::SeqCst) == 4);
    }

    #[test]
    fn a_write_that_could_not_be_checked_goes_when_the_text_is_saved() {
        let (folder, gate) = (tempfile::tempdir().unwrap(), Arc::<Gate>::default());
        gate.is_blind.store(true, Ordering::SeqCst);
        let drafts = Drafts::new(Some(all(&folder)), gate, || true, || ());
        drafts.follow(vec![(1, draft("a.txt", "text", 1))]);
        assert!(!drafts.write_now(SOON) && records(&folder) == 1);
        drafts.follow(Vec::new());
        wait_until(|| records(&folder) == 0);
    }

    #[test]
    fn without_a_folder_to_write_to_it_says_so_and_tries_again() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(all(&folder), "in the way").unwrap();
        let drafts = drafts(&folder);
        drafts.follow(vec![(1, draft("a.txt", "text", 1))]);
        assert!(!drafts.write_now(SOON) && drafts.trouble().is_some());
        fs::remove_file(all(&folder)).unwrap();
        assert!(drafts.write_now(SOON));
        // Somebody clears it away while the window is there.
        fs::remove_dir_all(all(&folder)).unwrap();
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

        // Where nothing is kept, it stays until it is saved or given up.
        let off = Drafts::new(Some(all(&folder)), Arc::new(Windows), || false, || ());
        off.follow(vec![(7, draft("a.txt", "left", 3))]);
        off.take(7, 3, Arc::new(take(&folder).remove(0)));
        assert!(off.write_now(SOON));
        drop(off);
        assert_eq!(records(&folder), 1);

        let gate = Arc::<Gate>::default();
        let drafts = Drafts::new(Some(all(&folder)), gate.clone(), || true, || ());
        gate.is_shut.store(true, Ordering::SeqCst);
        drafts.follow(vec![(7, draft("a.txt", "left", 3))]);
        drafts.take(7, 3, Arc::new(take(&folder).remove(0)));
        assert!(!drafts.write_now(SOON) && records(&folder) == 1, "it could not be written yet");
        gate.is_shut.store(false, Ordering::SeqCst);
        assert!(drafts.write_now(SOON));
        wait_until(|| records(&folder) == 1);
        drop(drafts);
        assert_eq!(found(&folder), [("a.txt".into(), "left".into())]);
    }
}
