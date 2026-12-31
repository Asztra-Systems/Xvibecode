use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use floem::views::editor::core::rope::Rope;
use tempfile::TempDir;

use super::*;

/// How a step ends at which the program ends as well.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Before,
    /// Half of a file is written.
    Half,
    After,
}

/// Windows, until something goes wrong. It counts the steps, so each of them can be the one.
#[derive(Default)]
pub struct Faulty {
    steps: Mutex<Vec<&'static str>>,
    end: Option<(usize, End)>,
    /// These fail each time.
    refused: Mutex<Vec<&'static str>>,
}

impl Faulty {
    fn ending_at(step: usize, end: End) -> Arc<Self> {
        Arc::new(Self { end: Some((step, end)), ..Self::default() })
    }

    fn refuse(&self, what: &[&'static str]) {
        *self.refused.lock().unwrap() = what.to_vec();
    }

    fn count(&self) -> usize {
        self.steps.lock().unwrap().len()
    }

    fn step(&self, what: &'static str) -> io::Result<Option<End>> {
        let mut steps = self.steps.lock().unwrap();
        steps.push(what);
        let now = steps.len() - 1;
        match self.end {
            // Whoever is not there any more does nothing.
            Some((at, _)) if now > at => Err(ErrorKind::BrokenPipe.into()),
            Some((at, end)) if now == at => Ok(Some(end)),
            _ if self.refused.lock().unwrap().contains(&what) => Err(ErrorKind::StorageFull.into()),
            _ => Ok(None),
        }
    }

    fn run<T>(&self, what: &'static str, act: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        match self.step(what)? {
            None => act(),
            Some(End::After) => act().and(Err(ErrorKind::BrokenPipe.into())),
            Some(_) => Err(ErrorKind::BrokenPipe.into()),
        }
    }
}

impl System for Faulty {
    fn protect(&self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        self.run("protect", || Windows.protect(bytes))
    }

    fn open(&self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        self.run("open", || Windows.open(bytes))
    }

    fn replace(&self, path: &Path, pieces: &[&[u8]]) -> io::Result<()> {
        if let Some(End::Half) = self.step("replace")? {
            // Worse than what Windows does: the file itself has only half.
            let all = pieces.concat();
            fs::write(path, &all[..all.len() / 2]).unwrap();
            fs::write(path.with_file_name(".1a.whole.7-0.saving"), &all[..9]).unwrap();
            return Err(ErrorKind::BrokenPipe.into());
        }
        // The step was counted already, so this one is asked about how it ends.
        let ends = self.end.is_some_and(|(at, end)| at + 1 == self.count() && end != End::Half);
        if ends && matches!(self.end, Some((_, End::Before))) {
            return Err(ErrorKind::BrokenPipe.into());
        }
        Windows.replace(path, pieces)?;
        if ends { Err(ErrorKind::BrokenPipe.into()) } else { Ok(()) }
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.run("read", || Windows.read(path))
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        self.run("remove", || Windows.remove(path))
    }
}

fn contents(text: &str, bom: bool) -> Contents {
    Contents { text: Rope::from(text), bom }
}

fn draft(name: &str, text: &str) -> Draft {
    let root = PathBuf::from(r"C:\private work\naïve ✓");
    let (path, text, base) = (root.join(name), contents(text, false), contents("base", false));
    Draft { path, root, text, base, state: (0, 0) }
}

struct Desk {
    folder: TempDir,
}

impl Desk {
    fn new() -> Self {
        Self { folder: tempfile::tempdir().unwrap() }
    }

    fn new_ones(&self) -> PathBuf {
        self.folder.path().join("recovery")
    }

    fn old_ones(&self) -> PathBuf {
        self.folder.path().join("unsaved")
    }

    fn store(&self, system: &Arc<Faulty>) -> Store {
        Store::new(self.new_ones(), system.clone())
    }

    fn found_by(&self, system: Arc<dyn System>) -> Found {
        left(&self.new_ones(), &self.old_ones(), &system)
    }

    fn found(&self) -> Found {
        self.found_by(Arc::new(Windows))
    }

    /// The texts that are offered, and nothing was wrong with any.
    fn texts(&self) -> Vec<String> {
        let found = self.found();
        assert_eq!((found.damaged, found.locked), (0, 0));
        found.left.iter().map(|left| String::from(&left.text.text)).collect()
    }

    fn files(&self) -> Vec<PathBuf> {
        let below = |path: PathBuf| fs::read_dir(path).into_iter().flatten().map(|entry| entry.unwrap().path());
        [self.new_ones(), self.old_ones()].into_iter().flat_map(below).flat_map(below).collect()
    }

    fn records(&self) -> Vec<PathBuf> {
        let mut records = self.files();
        records.retain(|path| path.extension().is_some_and(|ending| ending == WHOLE));
        records.sort();
        records
    }

    /// As the version before this one wrote it.
    fn plain(&self, window: &str, name: &str, draft: &Draft) -> PathBuf {
        let (base, length) = print(draft.base.pieces());
        let (path, root) = (draft.path.display(), draft.root.display());
        let about = format!("path {path}\nroot {root}\nbase {base:016x} {length}\n\n");
        let (check, _) = print(std::iter::once(about.as_bytes()).chain(draft.text.pieces()));
        let folder = self.old_ones().join(window);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(LOCK), "").unwrap();
        let file = folder.join(name);
        let head = format!("xvibecode unsaved 1\ncheck {check:016x}\n{about}");
        fs::write(&file, [head.as_bytes(), &draft.text.bytes()].concat()).unwrap();
        file
    }

    /// Whether any file has these words, in either way that Windows writes text.
    fn says(&self, words: &str) -> bool {
        let wide: Vec<u8> = words.encode_utf16().flat_map(u16::to_le_bytes).collect();
        self.files().iter().any(|file| {
            let bytes = fs::read(file).unwrap_or_default();
            [words.as_bytes(), &wide].iter().any(|words| memchr::memmem::find(&bytes, words).is_some())
        })
    }
}

const ALWAYS: &dyn Fn() -> bool = &|| true;
const OLD: &str = "1798709986859-71234-3";

#[test]
fn every_byte_comes_back_and_none_can_be_read_by_others() {
    let desk = Desk::new();
    let long = "a private line ✓\r\n".repeat(20_000);
    let texts = [
        ("", false),
        ("one\r\ntwo\nthree", true),
        ("\n\npath x\nroot y\n\n", false),
        ("ǘ → 😀 \u{10FFFF}\r\n", true),
        (&long, false),
    ];
    for (text, bom) in texts {
        let mut store = desk.store(&Arc::default());
        let base = contents("the version before\r\n", bom);
        let wanted = Draft { text: contents(text, bom), base: base.clone(), ..draft("notes é.txt", "") };
        assert!(store.write(1, &wanted, ALWAYS).unwrap());
        for words in ["private", "naïve", "notes", "one\r\ntwo", "😀", "C:\\"] {
            assert!(!desk.says(words), "{words}");
        }
        let names = desk.files().into_iter().map(|file| file.display().to_string()).collect::<String>();
        assert!(!names.contains("notes") && !names.contains(&std::process::id().to_string()));
        assert_eq!(desk.texts(), [""; 0], "the window is still there");
        drop(store);
        let found = desk.found();
        let [one] = &found.left[..] else { panic!("one text") };
        assert_eq!((&one.path, &one.root, &one.text), (&wanted.path, &wanted.root, &wanted.text));
        assert!(one.is_from(&base) && !one.is_from(&contents("the version before\n", bom)) && !one.is_older);
        assert_eq!(one.text.bytes(), wanted.text.bytes());
        one.remove().unwrap();
        assert_eq!(fs::read_dir(desk.new_ones()).unwrap().count(), 0, "nothing is left of the window");
    }
}

/// Four versions of one text, and at every step the program ends in each way. What was told to be written is there, or
/// something newer.
#[test]
fn whenever_it_ends_the_last_text_that_was_written_is_there() {
    let whole = Arc::<Faulty>::default();
    let write = |desk: &Desk, system: &Arc<Faulty>| {
        let mut store = desk.store(system);
        let mut last = 0;
        for edit in 1..=4 {
            if store.write(1, &draft("a.txt", &format!("text {edit}")), ALWAYS).is_err() {
                break;
            }
            last = edit;
        }
        last
    };
    assert_eq!(write(&Desk::new(), &whole), 4);
    for step in 0..whole.count() {
        for end in [End::Before, End::Half, End::After] {
            let desk = Desk::new();
            let last = write(&desk, &Faulty::ending_at(step, end));
            assert!(last < 4);
            let found = desk.found();
            let texts: Vec<_> = found.left.iter().map(|left| String::from(&left.text.text)).collect();
            let good = [format!("text {last}"), format!("text {}", last + 1)];
            let is_good = if last == 0 { texts.is_empty() || texts == good[1..] } else { good.contains(&texts[0]) };
            assert!(is_good && texts.len() < 2, "{step} {end:?}: {last} was written, and there is {texts:?}");
            // A half one is told of, whatever else there is.
            let is_half = end == End::Half && whole.steps.lock().unwrap()[step] == "replace";
            assert_eq!(is_half, found.damaged > 0 || found.left.iter().any(|left| left.is_older));
        }
    }
}

#[test]
fn whenever_it_ends_what_was_given_up_never_comes_back_as_something_older() {
    for (step, end) in (0..2).flat_map(|step| [End::Before, End::After].map(|end| (step, end))) {
        let desk = Desk::new();
        let written = Arc::<Faulty>::default();
        let mut store = desk.store(&written);
        (1..=3).for_each(|edit| _ = store.write(1, &draft("a.txt", &format!("text {edit}")), ALWAYS).unwrap());
        store.system = Faulty::ending_at(step, end);
        store.forget(1);
        assert!(!store.clear());
        drop(store);
        let texts = desk.texts();
        assert!(texts.is_empty() || texts == ["text 3"], "{step} {end:?}: {texts:?}");
    }
}

#[test]
fn a_write_that_fails_leaves_the_last_one_and_the_next_one_works() {
    for fault in ["protect", "replace", "read", "open"] {
        let (desk, system) = (Desk::new(), Arc::<Faulty>::default());
        let mut store = desk.store(&system);
        store.write(1, &draft("a.txt", "first"), ALWAYS).unwrap();
        system.refuse(&[fault]);
        for _ in 0..3 {
            let error = store.write(1, &draft("a.txt", "second"), ALWAYS).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::StorageFull, "{fault}");
            assert!(!desk.says("second") && !desk.says("a.txt"), "{fault}: nothing is written as it is instead");
        }
        system.refuse(&[]);
        store.write(1, &draft("a.txt", "third"), ALWAYS).unwrap();
        drop(store);
        assert_eq!(desk.texts(), ["third"], "{fault}");
    }
}

#[test]
fn what_is_not_wanted_any_more_is_not_written_and_goes() {
    let (desk, system) = (Desk::new(), Arc::<Faulty>::default());
    let mut store = desk.store(&system);
    store.write(1, &draft("a.txt", "first"), ALWAYS).unwrap();
    assert!(!store.write(1, &draft("a.txt", "second"), &|| false).unwrap());
    assert_eq!(desk.records().len(), 1);
    // Somebody holds a file, so it cannot go now.
    system.refuse(&["remove"]);
    store.forget(1);
    assert!(!store.clear() && desk.records().len() == 1);
    // It is unsaved again before that. What is written now has the names of what should have gone.
    store.write(1, &draft("a.txt", "third"), ALWAYS).unwrap();
    system.refuse(&[]);
    assert!(store.clear());
    store.write(2, &draft("b.txt", "other"), ALWAYS).unwrap();
    store.forget(2);
    assert!(store.clear());
    drop(store);
    assert_eq!(desk.texts(), ["third"]);
}

#[test]
fn a_record_that_was_touched_or_put_elsewhere_is_no_text() {
    let desk = Desk::new();
    let mut store = desk.store(&Arc::default());
    for (id, name) in [(1, "a.txt"), (2, "b.txt"), (3, "c.txt")] {
        store.write(id, &draft(name, name), ALWAYS).unwrap();
    }
    drop(store);
    let records = desk.records();
    let whole = fs::read(&records[0]).unwrap();
    // The text of the first in the place of the second is not the second.
    fs::write(&records[1], &whole).unwrap();
    // No byte can change without being seen, and no end can be missing.
    let system: Arc<dyn System> = Arc::new(Windows);
    let place = record::Place { window: "x".into(), id: 1, slot: 0 };
    let mut touched: Vec<_> =
        (0..whole.len()).map(|at| (at, [&whole[..at], &[whole[at] ^ 1], &whole[at + 1..]].concat())).collect();
    touched.extend((0..whole.len()).step_by(7).map(|at| (at, whole[..at].to_vec())));
    let file = desk.folder.path().join("touched");
    for (at, bytes) in touched {
        fs::write(&file, bytes).unwrap();
        // A later version may have written it if only its number is another one.
        let is_later = matches!(read_whole(&*system, &file, &place), Err(Unread::NotNow(_)));
        assert!(read_whole(&*system, &file, &place).is_err() && is_later == (at == 20 && is_later), "at {at}");
    }
    let found = desk.found();
    let texts: Vec<_> = found.left.iter().map(|left| String::from(&left.text.text)).collect();
    assert_eq!((found.damaged, texts.contains(&"b.txt".into()), texts.len()), (1, false, 2));
    drop(found);
    assert_eq!(desk.found().damaged, 0, "it is told of once");
    assert!(desk.files().iter().any(|file| file.to_string_lossy().ends_with("2a.whole.damaged")), "and it stays");
    assert_eq!(desk.texts().len(), 2);
}

#[test]
fn an_older_text_is_offered_as_that_and_goes_with_the_newer() {
    let desk = Desk::new();
    let mut store = desk.store(&Arc::default());
    for text in ["first", "second"] {
        store.write(1, &draft("a.txt", text), ALWAYS).unwrap();
    }
    drop(store);
    let newest = desk.records().remove(1);
    let bytes = fs::read(&newest).unwrap();
    fs::write(&newest, &bytes[..bytes.len() - 1]).unwrap();
    for _ in 0..2 {
        let found = desk.found();
        assert_eq!((String::from(&found.left[0].text.text).as_str(), found.left[0].is_older), ("first", true));
        assert_eq!((found.left.len(), found.damaged), (1, 0));
    }
    desk.found().left[0].remove().unwrap();
    assert!(desk.files().is_empty());
}

/// The same text is offered whatever one of its files says later, and that one is not thrown away unseen.
#[test]
fn one_that_may_be_read_later_does_not_go_with_the_older() {
    let desk = Desk::new();
    let mut store = desk.store(&Arc::default());
    for text in ["first", "second"] {
        store.write(1, &draft("a.txt", text), ALWAYS).unwrap();
    }
    drop(store);
    let newest = desk.records().remove(1);
    let bytes = fs::read(&newest).unwrap();
    let later = [b"xvibecode protected 2\n", &bytes[22..]].concat();
    fs::write(&newest, &later).unwrap();
    let found = desk.found();
    assert_eq!((String::from(&found.left[0].text.text).as_str(), found.left[0].is_older), ("first", true));
    found.left[0].remove().unwrap();
    drop(found);
    let found = desk.found();
    assert_eq!((found.left.len(), found.locked, fs::read(&newest).unwrap() == later), (0, 1, true));
}

/// Another account, or a password that somebody else has set.
#[test]
fn what_windows_does_not_open_stays_until_it_does() {
    let desk = Desk::new();
    let mut store = desk.store(&Arc::default());
    store.write(1, &draft("a.txt", "text"), ALWAYS).unwrap();
    drop(store);
    let before = fs::read(&desk.records()[0]).unwrap();
    let locked = Arc::<Faulty>::default();
    locked.refuse(&["open"]);
    for _ in 0..2 {
        let found = desk.found_by(locked.clone());
        assert_eq!((found.left.len(), found.damaged, found.locked, found.why.is_some()), (0, 0, 1, true));
    }
    assert!(fs::read(&desk.records()[0]).unwrap() == before);
    assert_eq!(desk.texts(), ["text"]);
}

#[test]
fn windows_do_not_disturb_each_other() {
    let desk = Desk::new();
    let [mut first, mut second] = [desk.store(&Arc::default()), desk.store(&Arc::default())];
    // Two files of one name, in two folders.
    first.write(1, &draft(r"left\main.rs", "of the first"), ALWAYS).unwrap();
    second.write(1, &draft(r"right\main.rs", "of the second"), ALWAYS).unwrap();
    assert_eq!(desk.texts(), [""; 0]);
    drop(first);
    let held = desk.found();
    assert_eq!(String::from(&held.left[0].text.text), "of the first");
    assert_eq!(desk.texts(), [""; 0], "who asked first has it");
    drop(held);
    second.write(1, &draft(r"right\main.rs", "of the second again"), ALWAYS).unwrap();
    drop(second);
    assert_eq!(desk.texts(), ["of the second again", "of the first"]);
}

#[test]
fn only_what_is_from_here_is_ever_removed() {
    let desk = Desk::new();
    let mut store = desk.store(&Arc::default());
    store.write(1, &draft("a.txt", "text"), ALWAYS).unwrap();
    let window = desk.records()[0].parent().unwrap().to_owned();
    fs::write(window.join("mine.txt"), "mine").unwrap();
    // A link with the name of a window, which leads to a real folder.
    let real = desk.folder.path().join("real");
    fs::create_dir(&real).unwrap();
    fs::write(real.join("1a.whole"), "not a record").unwrap();
    for (all, name) in [(desk.new_ones(), "0".repeat(32)), (desk.old_ones(), OLD.into())] {
        fs::create_dir_all(all.join("another folder")).unwrap();
        fs::write(all.join("another folder").join("1a.whole"), "x").unwrap();
        let link = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(all.join(name)).arg(&real).output();
        assert!(link.unwrap().status.success());
    }
    store.forget(1);
    store.end();
    drop(store);
    assert_eq!(desk.texts(), [""; 0]);
    assert_eq!(fs::read_dir(&window).unwrap().count(), 1);
    assert_eq!(fs::read_to_string(window.join("mine.txt")).unwrap(), "mine");
    assert_eq!(fs::read_dir(&real).unwrap().count(), 1);
    assert_eq!(fs::read_dir(desk.new_ones().join("another folder")).unwrap().count(), 1);
}

#[test]
fn it_goes_on_after_somebody_has_cleared_it_away() {
    let desk = Desk::new();
    let mut store = desk.store(&Arc::default());
    store.write(1, &draft("a.txt", "text"), ALWAYS).unwrap();
    assert!(!store.is_lost());
    fs::remove_dir_all(desk.new_ones()).unwrap();
    assert!(store.is_lost());
    store.write(1, &draft("a.txt", "more"), ALWAYS).unwrap();
    drop(store);
    assert_eq!(desk.texts(), ["more"]);
}

#[test]
fn plain_text_from_before_is_protected_and_goes() {
    let desk = Desk::new();
    let wanted = Draft { text: contents("private\r\nold\n", true), ..draft("old é.txt", "") };
    desk.plain(OLD, "4.draft", &wanted);
    let since = SystemTime::now() - Duration::from_secs(7200);
    let file = File::options().write(true).open(desk.old_ones().join(OLD).join("4.draft")).unwrap();
    file.set_modified(since).unwrap();
    drop(file);
    desk.plain(OLD, "5.draft", &draft("other.txt", "other"));
    // What an interrupted write left: something of the first, and all that there is of a third.
    desk.plain(OLD, ".4.draft.71234-0.saving", &draft("old é.txt", "private too"));
    desk.plain(OLD, ".6.draft.71234-1.before.saving", &draft("third.txt", "third"));
    fs::write(desk.old_ones().join(OLD).join(".7.draft.71234-2.saving"), "half").unwrap();
    // One that nobody can read, and one of a window that is still there.
    fs::write(desk.old_ones().join(OLD).join("8.draft"), "damaged").unwrap();
    let theirs = desk.plain("1798709986860-4-1", "1.draft", &draft("theirs.txt", "theirs"));
    let lock = File::open(theirs.with_file_name(LOCK)).unwrap();
    lock.lock().unwrap();

    let found = desk.found();
    let texts: Vec<_> = found.left.iter().map(|left| String::from(&left.text.text)).collect();
    assert_eq!((texts.len(), found.damaged, found.locked), (3, 1, 0), "{texts:?}");
    let first = found.left.iter().find(|left| left.path == wanted.path).unwrap();
    assert_eq!((first.text.bytes(), &first.root), (wanted.text.bytes(), &wanted.root));
    assert!(first.is_from(&wanted.base) && since.duration_since(first.since).unwrap() < Duration::from_secs(1));
    // The folder of the window that is still there says the root as well.
    let is_readable = ["private\r\nold", "private too", "old é", "third"].iter().any(|words| desk.says(words));
    assert!(!is_readable && theirs.exists());
    drop(found);
    assert_eq!(fs::read(desk.old_ones().join(OLD).join("8.damaged")).unwrap(), b"damaged");
    drop(lock);
    let mut texts = desk.texts();
    texts.sort();
    assert_eq!(texts, ["other", "private\r\nold\n", "theirs", "third"]);
    assert!(!theirs.exists() && desk.records().len() == 4);
}

#[test]
fn whenever_that_ends_the_next_start_has_each_text_once() {
    let begin = || {
        let desk = Desk::new();
        desk.plain(OLD, "1.draft", &draft("a.txt", "first"));
        desk.plain(OLD, "2.draft", &draft("b.txt", "second"));
        desk.plain(OLD, ".2.draft.71234-0.saving", &draft("b.txt", "before"));
        desk
    };
    let whole = Arc::<Faulty>::default();
    assert_eq!(begin().found_by(whole.clone()).left.len(), 2);
    for step in 0..whole.count() {
        for end in [End::Before, End::Half, End::After] {
            let desk = begin();
            drop(desk.found_by(Faulty::ending_at(step, end)));
            let mut texts = desk.texts();
            texts.sort();
            assert_eq!(texts, ["first", "second"], "{step} {end:?}");
            assert_eq!(desk.records().len(), 2);
            assert_eq!(fs::read_dir(desk.old_ones()).unwrap().count(), 0, "{step} {end:?}: no plain text stays");
        }
    }
}

#[test]
fn plain_text_that_cannot_be_protected_is_offered_as_it_is() {
    let (desk, system) = (Desk::new(), Arc::<Faulty>::default());
    let file = desk.plain(OLD, "1.draft", &draft("a.txt", "text"));
    let before = fs::read(&file).unwrap();
    system.refuse(&["protect"]);
    let found = desk.found_by(system.clone());
    assert_eq!(String::from(&found.left[0].text.text), "text");
    assert!(fs::read(&file).unwrap() == before);
    drop(found);
    // It is protected, and the plain one cannot go. Then it goes with the other.
    system.refuse(&["remove"]);
    let found = desk.found_by(system.clone());
    assert_eq!((found.left.len(), file.exists(), desk.records().len()), (1, true, 1));
    assert!(found.left[0].remove().is_err());
    system.refuse(&[]);
    found.left[0].remove().unwrap();
    assert!(!file.exists());
    assert!(desk.files().is_empty());
}

/// Not a test by itself. The one below starts it as a program of its own.
#[test]
fn a_child_that_writes_until_it_is_ended() {
    let Some(folder) = std::env::var_os("XVIBECODE_CHILD") else { return };
    let mut store = Store::new(PathBuf::from(folder).join("recovery"), Arc::new(Windows));
    let body = "x".repeat(300_000);
    for edit in 1.. {
        store.write(1, &draft("a.txt", &format!("{edit} {body}")), ALWAYS).unwrap();
        println!("wrote {edit}");
    }
}

#[test]
fn a_program_that_is_ended_at_any_moment_leaves_what_it_said_was_written() {
    let mut seen = Vec::new();
    for round in 0..6 {
        let desk = Desk::new();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "store::tests::a_child_that_writes_until_it_is_ended", "--nocapture"])
            .env("XVIBECODE_CHILD", desk.folder.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);
        let wrote = |line: String| line.split_once("wrote ")?.1.parse::<u64>().ok();
        let end = Instant::now() + Duration::from_secs(60);
        let first = lines.by_ref().find_map(wrote).unwrap();
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(40 + round * 23));
        child.kill().unwrap();
        child.wait().unwrap();
        let last = lines.filter_map(wrote).last().unwrap_or(first);
        let found = desk.found();
        assert_eq!((found.left.len(), found.damaged, found.left[0].is_older), (1, 0, false));
        let text = String::from(&found.left[0].text.text);
        let there: u64 = text.split_once(' ').unwrap().0.parse().unwrap();
        assert!(there == last || there == last + 1, "{last} was written, and {there} is there");
        assert_eq!(text.len(), 300_001 + there.to_string().len());
        seen.push(last);
    }
    assert!(seen.iter().any(|last| *last > 2), "{seen:?}");
}
