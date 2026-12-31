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
        assert_eq!((found.plain.damaged, found.plain.locked, found.plain.bare), (0, 0, 0));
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
        for words in ["private", "naïve", "notes", "one\r\ntwo", r"C:\private"] {
            assert!(!desk.says(words), "{words}");
        }
        let names = desk.files().into_iter().map(|file| file.display().to_string()).collect::<String>();
        assert!(!names.contains("notes") && !names.contains(&std::process::id().to_string()));
        assert_eq!(desk.texts(), [""; 0], "the window is still there");
        drop(store);
        let found = desk.found();
        let [one] = &found.left[..] else { panic!("one text") };
        assert_eq!((&one.path, &one.root, &one.text), (&wanted.path, &wanted.root, &wanted.text));
        assert!(one.is_from(&base) && !one.is_from(&contents("the version before\n", bom)) && !one.may_be_older);
        assert_eq!(one.text.bytes(), wanted.text.bytes());
        one.remove().unwrap();
        assert_eq!(fs::read_dir(desk.new_ones()).unwrap().count(), 0, "nothing is left of the window");
    }
}

/// So that a text of a few lines has changes as well.
const EARLY: Limits = Limits { small: 100, changes: 4, bytes: 1000 };

/// Versions of a text of which some are written as changes, and some as a whole again.
fn version(edit: usize) -> String {
    let body = |word: &str| format!("{word} {word}\r\n✓").repeat(100);
    match edit {
        0..6 => format!("{edit}{}", body("one")),
        6..9 => format!("{}{edit}", body("another")),
        // Shorter than what is always written as a whole.
        9 => "9 short".into(),
        _ => format!("{edit}{}", body("last")),
    }
}

/// Which files there are, without the lock.
fn kinds(desk: &Desk) -> Vec<String> {
    let mut names: Vec<_> =
        desk.files().iter().map(|file| crate::disk::name(file)).filter(|name| name != LOCK).collect();
    names.sort();
    names
}

/// What the next start would find now.
fn newest(store: &Store, id: Id) -> (String, bool) {
    let mut read = Read::default();
    (0..2).for_each(|slot| read.look_at(store.place.as_ref().unwrap(), id, slot, &Windows));
    assert!(read.damaged.is_empty() && read.why.is_none());
    let (_, about, text) = read.best.unwrap();
    (String::from(&text.text), read.lost > about.sequence)
}

#[test]
fn a_longer_text_is_written_as_what_was_changed_and_each_place_stands_by_itself() {
    let desk = Desk::new();
    let mut store = desk.store(&Arc::default());
    let line = "a line of an ordinary text ✓\r\n".repeat(20_000);
    let mut text = Rope::from(&line);
    let mut write = |text: &Rope| {
        let now = Draft { text: Contents { text: text.clone(), bom: true }, ..draft("a.txt", "") };
        store.write(1, &now, ALWAYS).unwrap();
        assert_eq!(newest(&store, 1), (String::from(text), false));
        kinds(&desk)
    };
    let type_in = |text: &mut Rope, words: &str| {
        for at in [text.len(), 300_000, 0] {
            let at = (at..).find(|at| text.is_codepoint_boundary(*at)).unwrap();
            text.edit(at..at, words);
        }
    };
    type_in(&mut text, "a");
    assert_eq!(write(&text), ["1a.whole"]);
    type_in(&mut text, "b");
    assert_eq!(write(&text), ["1a.whole", "1b.whole"]);
    let whole = fs::read(&desk.records()[0]).unwrap();
    for word in ["c", "d", "e", "f"] {
        type_in(&mut text, word);
        write(&text);
    }
    assert_eq!(kinds(&desk), ["1a.patch", "1a.whole", "1b.patch", "1b.whole"]);
    assert!(fs::read(&desk.records()[0]).unwrap() == whole);
    let size = |name: &str| fs::metadata(desk.records()[0].with_file_name(name)).unwrap().len();
    assert!(size("1a.patch") < 1000 && size("1b.patch") < 1000);
    // Without one of the places, the other one has all of the version before.
    let expected = String::from(&text);
    for slot in SLOTS {
        let copy = Desk::new();
        let window = desk.records()[0].parent().unwrap().to_owned();
        let to = copy.new_ones().join(window.file_name().unwrap());
        fs::create_dir_all(&to).unwrap();
        for kind in [WHOLE, PATCH] {
            let name = format!("1{slot}.{kind}");
            fs::copy(window.join(&name), to.join(&name)).unwrap();
        }
        let text = copy.texts().remove(0);
        assert!(text == expected || text.len() == expected.len() - 3, "{slot}");
    }
    // Much of it is replaced: both places get the whole text, one after the other.
    let half = (text.len() / 2..).find(|at| text.is_codepoint_boundary(*at)).unwrap();
    text.edit(0..half, "z".repeat(400_000).as_str());
    assert_eq!(write(&text), ["1a.whole", "1b.patch", "1b.whole"]);
    type_in(&mut text, "g");
    assert_eq!(write(&text), ["1a.whole", "1b.whole"]);
    type_in(&mut text, "h");
    assert_eq!(write(&text), ["1a.patch", "1a.whole", "1b.whole"]);
    // Somebody takes one of the files away, or cuts it off. The window has all of it, so that place is written anew.
    type_in(&mut text, "i");
    fs::write(&desk.records()[1], "x").unwrap();
    assert_eq!(write(&text), ["1a.patch", "1a.whole", "1b.whole"]);
    assert!(!desk.says("ordinary"));
}

/// A text that is longer than what can be opened, as it grew here.
#[test]
fn a_text_that_has_grown_too_long_to_open_is_kept_all_the_same() {
    let desk = Desk::new();
    let mut store = desk.store(&Arc::default());
    let mut text = Rope::from("0123456789abcde\n".repeat((17 << 20) / 16));
    for edit in 0..3 {
        text.edit(0..0, "x");
        let now = Draft { text: Contents { text: text.clone(), bom: false }, ..draft("a.txt", "") };
        assert!(store.write(1, &now, ALWAYS).unwrap(), "{edit}");
    }
    drop(store);
    assert_eq!(kinds(&desk), ["1a.patch", "1a.whole", "1b.whole"]);
    assert!(desk.found().left[0].text == Contents { text, bom: false });
}

/// Several versions of one text, and at every step the program ends in each way. What was told to be written is there, or
/// something newer.
#[test]
fn whenever_it_ends_the_last_text_that_was_written_is_there() {
    let whole = Arc::<Faulty>::default();
    let write = |desk: &Desk, system: &Arc<Faulty>| {
        let mut store = desk.store(system);
        store.limits = EARLY;
        (1..=14).take_while(|edit| store.write(1, &draft("a.txt", &version(*edit)), ALWAYS).is_ok()).last().unwrap_or(0)
    };
    let desk = Desk::new();
    assert_eq!(write(&desk, &whole), 14);
    assert_eq!(kinds(&desk), ["1a.patch", "1a.whole", "1b.patch", "1b.whole"]);
    for step in 0..whole.count() {
        for end in [End::Before, End::Half, End::After] {
            let desk = Desk::new();
            let last = write(&desk, &Faulty::ending_at(step, end));
            assert!(last < 14);
            let found = desk.found();
            let texts: Vec<_> = found.left.iter().map(|left| String::from(&left.text.text)).collect();
            let good = [version(last), version(last + 1)];
            let is_good = if last == 0 { texts.is_empty() || texts == good[1..] } else { good.contains(&texts[0]) };
            assert!(is_good && texts.len() < 2, "{step} {end:?}: {last} was written, and there is {texts:?}");
            // A half one is told of, whatever else there is.
            let is_half = end == End::Half && whole.steps.lock().unwrap()[step] == "replace";
            assert_eq!(is_half, found.damaged > 0 || found.left.iter().any(|left| left.may_be_older));
        }
    }
}

#[test]
fn whenever_it_ends_what_was_given_up_never_comes_back_as_something_older() {
    for (step, end) in (0..4).flat_map(|step| [End::Before, End::After].map(|end| (step, end))) {
        let desk = Desk::new();
        let written = Arc::<Faulty>::default();
        let mut store = desk.store(&written);
        store.limits = EARLY;
        (1..=5).for_each(|edit| _ = store.write(1, &draft("a.txt", &version(edit)), ALWAYS).unwrap());
        assert_eq!(kinds(&desk).len(), 4);
        store.system = Faulty::ending_at(step, end);
        store.forget(1);
        assert!(!store.clear());
        drop(store);
        let found = desk.found();
        assert!(found.damaged + found.locked == 0 && found.left.iter().all(|left| !left.may_be_older));
        let texts: Vec<_> = found.left.iter().map(|left| String::from(&left.text.text)).collect();
        assert!(texts.is_empty() || texts == [version(5)], "{step} {end:?}: {texts:?}");
        found.left.iter().for_each(|left| left.remove().unwrap());
        drop(found);
        assert_eq!(fs::read_dir(desk.new_ones()).unwrap().count(), 0, "{step} {end:?}");
    }
}

/// It is saved while the newest version is on its way to the disk. What goes first is still the older one.
#[test]
fn a_write_that_was_cut_short_does_not_bring_back_the_version_before() {
    for (step, end) in (0..4).flat_map(|step| [End::Before, End::After].map(|end| (step, end))) {
        // Once with the whole text, and once with changes.
        for before in [2, 3] {
            let desk = Desk::new();
            let mut store = desk.store(&Arc::default());
            store.limits = EARLY;
            (1..=before).for_each(|edit| _ = store.write(1, &draft("a.txt", &version(edit)), ALWAYS).unwrap());
            store.limits.small = if before == 2 { usize::MAX } else { store.limits.small };
            let asked = std::cell::Cell::new(0);
            let once = || asked.replace(asked.get() + 1) == 0;
            store.write(1, &draft("a.txt", &version(before + 1)), &once).unwrap();
            store.system = Faulty::ending_at(step, end);
            store.forget(1);
            store.clear();
            drop(store);
            let texts = desk.texts();
            assert!(texts.is_empty() || texts == [version(before + 1)], "{step} {end:?} {before}: {}", texts[0]);
        }
    }
}

/// It was saved, and before that could be removed it is unsaved again and saved once more, with nothing written.
#[test]
fn what_could_not_be_removed_before_still_goes_in_the_right_order() {
    for step in 0..2 {
        let (desk, held) = (Desk::new(), Arc::<Faulty>::default());
        let mut store = desk.store(&held);
        (1..=3).for_each(|edit| _ = store.write(1, &draft("a.txt", &version(edit)), ALWAYS).unwrap());
        for refused in ["remove", "protect"] {
            held.refuse(&["remove", refused]);
            _ = store.write(1, &draft("a.txt", &version(9)), ALWAYS).inspect_err(|_| assert_eq!(refused, "protect"));
            if refused == "remove" {
                (4..=6).for_each(|edit| _ = store.write(1, &draft("a.txt", &version(edit)), ALWAYS).unwrap());
            }
            store.forget(1);
            assert!(!store.clear());
        }
        store.system = Faulty::ending_at(step, End::After);
        store.clear();
        drop(store);
        let texts = desk.texts();
        assert!(texts.is_empty() || texts == [version(6)], "{step}: {}", texts[0]);
    }
}

/// Neither whole text can be read. What was changed later is no rest of a removal, and stays beside it.
#[test]
fn changes_stay_beside_a_damaged_text() {
    let desk = Desk::new();
    let mut store = desk.store(&Arc::default());
    store.limits = EARLY;
    (1..=4).for_each(|edit| _ = store.write(1, &draft("a.txt", &version(edit)), ALWAYS).unwrap());
    drop(store);
    assert_eq!(kinds(&desk).len(), 4);
    let wholes: Vec<_> =
        desk.files().into_iter().filter(|file| file.extension().is_some_and(|kind| kind == WHOLE)).collect();
    wholes.iter().for_each(|file| fs::write(file, "broken").unwrap());
    let found = desk.found();
    assert_eq!((found.left.len(), found.damaged), (0, 1));
    drop(found);
    let names = || desk.files().iter().filter(|file| file.extension().is_some_and(|kind| kind == DAMAGED)).count();
    assert_eq!(names(), 4);
    assert_eq!((desk.found().damaged, names()), (0, 4));
}

/// The changes are damaged, are those of another place, or are made to a whole text that is not there any more.
#[test]
fn changes_that_cannot_be_trusted_are_not_made() {
    let desk = Desk::new();
    let mut store = desk.store(&Arc::default());
    store.limits = EARLY;
    (1..=4).for_each(|edit| _ = store.write(1, &draft("a.txt", &version(edit)), ALWAYS).unwrap());
    drop(store);
    let window = desk.records()[0].parent().unwrap().to_owned();
    let [first, second] = ["1a.patch", "1b.patch"].map(|name| window.join(name));
    let (good, other) = (fs::read(&second).unwrap(), fs::read(&first).unwrap());
    let mut bad: Vec<_> =
        (0..good.len()).step_by(3).map(|at| [&good[..at], &[good[at] ^ 4], &good[at + 1..]].concat()).collect();
    bad.extend([good[..good.len() - 1].to_vec(), Vec::new(), other]);
    for (index, bytes) in bad.iter().enumerate() {
        fs::write(&second, bytes).unwrap();
        let found = desk.found();
        let left = &found.left[0];
        assert_eq!((String::from(&left.text.text), left.may_be_older), (version(3), true), "{index}");
    }
    fs::write(&second, &good).unwrap();
    assert_eq!(desk.texts(), [version(4)]);
    // The whole text of the newer place is gone, and what was changed says that there was a newer one.
    fs::remove_file(window.join("1b.whole")).unwrap();
    let found = desk.found();
    assert_eq!((String::from(&found.left[0].text.text), found.left[0].may_be_older), (version(3), true));
}

/// Changes are only right for the text that they were made to, even if that has the right number.
#[test]
fn changes_are_checked_against_the_text_that_they_make() {
    let place = record::Place { window: "w".into(), id: 1, slot: 0 };
    let draft = draft("a.txt", &version(1));
    let about = About {
        place: place.clone(),
        generation: 1,
        sequence: 2,
        written: SystemTime::now(),
        path: draft.path,
        root: draft.root,
        base: (0, 0),
    };
    let whole = Whole { generation: 1, print: print(draft.text.pieces()), text: draft.text, size: 0 };
    let made = changes_to(&whole, &about, &contents(&version(2), false), EARLY).unwrap();
    let read = |patch: &Patch| record::read_patch(&record::patch(patch), &place);
    assert_eq!(read(&made).unwrap().apply(&whole.text), Some(contents(&version(2), false)));
    assert_eq!(made.apply(&contents(&version(3), false)), None);
    let mut other = made.clone();
    other.changes[0].bytes[0] ^= 1;
    assert_eq!(read(&other).unwrap().apply(&whole.text), None);
    other.changes[0].to = usize::MAX;
    assert_eq!(read(&other), None);
    assert_eq!(record::read_patch(&record::whole(&about, &whole.text), &place), None);
    // A mark at the beginning came or went.
    assert!(changes_to(&whole, &about, &contents(&version(2), true), EARLY).is_none());
}

#[test]
fn a_write_that_fails_leaves_the_last_one_and_the_next_one_works() {
    for (fault, before) in ["protect", "replace", "read", "open"].into_iter().flat_map(|fault| [(fault, 1), (fault, 4)])
    {
        let (desk, system) = (Desk::new(), Arc::<Faulty>::default());
        let mut store = desk.store(&system);
        store.limits = EARLY;
        // Once it is the whole text that fails, and once the changes.
        (1..=before).for_each(|edit| _ = store.write(1, &draft("a.txt", &version(edit)), ALWAYS).unwrap());
        system.refuse(&[fault]);
        for _ in 0..3 {
            let error = store.write(1, &draft("a.txt", &version(5)), ALWAYS).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::StorageFull, "{fault}");
            assert!(!desk.says("one one") && !desk.says("a.txt"), "{fault}: nothing is written as it is instead");
            // What was there stays, or the new one is there and could not be looked at.
            assert!([version(before), version(5)].contains(&newest(&store, 1).0), "{fault}");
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
        assert_eq!((String::from(&found.left[0].text.text).as_str(), found.left[0].may_be_older), ("first", true));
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
    assert_eq!((String::from(&found.left[0].text.text).as_str(), found.left[0].may_be_older), ("first", true));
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
    assert_eq!((texts.len(), found.plain.damaged, found.damaged), (3, 1, 0), "{texts:?}");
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
    assert_eq!((String::from(&found.left[0].text.text).as_str(), found.plain.bare), ("text", 1));
    assert!(fs::read(&file).unwrap() == before);
    drop(found);
    // It is protected, and the plain one cannot go. Then it goes with the other.
    system.refuse(&["remove"]);
    let found = desk.found_by(system.clone());
    assert_eq!((found.left.len(), file.exists(), desk.records().len(), found.plain.bare), (1, true, 1, 1));
    assert!(found.left[0].remove().is_err());
    system.refuse(&[]);
    found.left[0].remove().unwrap();
    assert!(!file.exists());
    assert!(desk.files().is_empty());
}

/// It cannot be read back at first, or not opened. There is one of it all the time, and none after it was given up.
#[test]
fn plain_text_that_was_protected_but_not_read_back_is_there_once() {
    for refused in [&["open"][..], &["open", "remove"]] {
        let (desk, system) = (Desk::new(), Arc::<Faulty>::default());
        desk.plain(OLD, "1.draft", &draft("a.txt", "text"));
        desk.plain(OLD, "2.draft", &draft("b.txt", "other"));
        // The text before, or after, that was on its way.
        desk.plain(OLD, ".1.draft.71234-0.saving", &draft("a.txt", "more"));
        system.refuse(refused);
        let found = desk.found_by(system.clone());
        assert_eq!((found.left.len() + found.locked, found.plain.bare), (2, 2), "{refused:?}");
        system.refuse(&[]);
        for left in found.left.iter().filter(|left| left.path.ends_with("a.txt")) {
            left.remove().unwrap();
        }
        let is_given_up = !found.left.is_empty();
        drop(found);
        let mut texts = desk.texts();
        texts.sort();
        assert_eq!(texts, if is_given_up { vec!["other"] } else { vec!["other", "text"] }, "{refused:?}");
    }
}

#[test]
fn an_interrupted_plain_text_that_cannot_be_read_now_stays() {
    let (desk, system) = (Desk::new(), Arc::<Faulty>::default());
    let file = desk.plain(OLD, ".1.draft.71234-0.saving", &draft("a.txt", "text"));
    system.refuse(&["read"]);
    let found = desk.found_by(system);
    assert_eq!((found.left.len(), found.plain.locked, file.exists()), (0, 1, true));
    drop(found);
    assert_eq!(desk.texts(), ["text"]);
}

/// It was interrupted before it had its name, and it cannot be protected. Nothing else takes it away either.
#[test]
fn an_interrupted_plain_text_that_cannot_be_protected_stays() {
    for refused in ["protect", "replace", "open"] {
        let (desk, system) = (Desk::new(), Arc::<Faulty>::default());
        let file = desk.plain(OLD, ".1.draft.71234-0.saving", &draft("a.txt", "text"));
        desk.plain(OLD, "2.draft", &draft("b.txt", "other"));
        fs::write(file.with_file_name(".3.draft.71234-2.saving"), "half").unwrap();
        system.refuse(&[refused]);
        let found = desk.found_by(system.clone());
        assert_eq!((found.left.len(), found.plain.bare, file.exists()), (2, 2, true), "{refused}");
        assert!(!file.with_file_name(".3.draft.71234-2.saving").exists());
        system.refuse(&[]);
        found.left.iter().find(|left| left.path.ends_with("b.txt")).unwrap().remove().unwrap();
        assert!(file.exists(), "{refused}");
        drop(found);
        assert_eq!(desk.texts(), ["text"], "{refused}");
        assert!(!file.exists());
    }
}

/// Windows says that a file is missing when it means the key of the user.
#[test]
fn a_missing_key_is_not_a_missing_text() {
    struct NoKey;
    impl System for NoKey {
        fn open(&self, _: &[u8]) -> io::Result<Vec<u8>> {
            Err(io::Error::from_raw_os_error(2))
        }
    }
    let desk = Desk::new();
    let mut store = desk.store(&Arc::default());
    store.limits = EARLY;
    (1..=4).for_each(|edit| _ = store.write(1, &draft("a.txt", &version(edit)), ALWAYS).unwrap());
    drop(store);
    let found = desk.found_by(Arc::new(NoKey));
    assert_eq!((found.left.len(), found.locked, desk.files().len()), (0, 1, 5));
    drop(found);
    assert_eq!(desk.texts(), [version(4)]);
}

/// The bytes of a mark at the beginning of a file, in a text that has none, and a name that is no text.
#[test]
fn a_text_or_a_name_that_is_out_of_the_ordinary_comes_back_as_it_was() {
    use std::os::windows::ffi::OsStringExt;
    let name = std::ffi::OsString::from_wide(&[0x61, 0xD800, 0x62]);
    for bom in [false, true] {
        let desk = Desk::new();
        let mut store = desk.store(&Arc::default());
        store.limits = EARLY;
        let mut text = Rope::from(format!("\u{FEFF}{}", version(1)));
        let path = Path::new(r"C:\work").join(&name);
        for edit in 0..4 {
            text.edit(9..9, "x");
            let now = Draft { text: Contents { text: text.clone(), bom }, path: path.clone(), ..draft("", "") };
            assert!(store.write(1, &now, ALWAYS).unwrap(), "{edit}");
        }
        assert_eq!(kinds(&desk).len(), 4);
        drop(store);
        let found = desk.found();
        assert!(found.left[0].text == Contents { text, bom } && found.left[0].path == path);
        assert!(!found.left[0].may_be_older);
    }
}

/// Not a test by itself. The one below starts it as a program of its own.
#[test]
fn a_child_that_writes_until_it_is_ended() {
    let Some(folder) = std::env::var_os("XVIBECODE_CHILD") else { return };
    let mut store = Store::new(PathBuf::from(folder).join("recovery"), Arc::new(Windows));
    for edit in 1.. {
        // Now and then all of it is another text, and in between only the number.
        let body = ["x", "y", "z"][edit / 5 % 3].repeat(300_000);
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
        assert_eq!((found.left.len(), found.damaged, found.left[0].may_be_older), (1, 0, false));
        let text = String::from(&found.left[0].text.text);
        let there: u64 = text.split_once(' ').unwrap().0.parse().unwrap();
        assert!(there == last || there == last + 1, "{last} was written, and {there} is there");
        assert_eq!(text.len(), 300_001 + there.to_string().len());
        seen.push(last);
    }
    assert!(seen.iter().any(|last| *last > 2), "{seen:?}");
}

/// Keeps files in memory and counts. What Windows adds when it protects something is added here as well.
#[derive(Default)]
struct Sink {
    files: Mutex<HashMap<PathBuf, Vec<u8>>>,
    /// Bytes written and read, and how many files were written.
    counts: Mutex<[u64; 3]>,
}

impl System for Sink {
    fn protect(&self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        Ok([bytes, &[0; 262]].concat())
    }

    fn open(&self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        Ok(bytes[..bytes.len() - 262].to_vec())
    }

    fn replace(&self, path: &Path, pieces: &[&[u8]]) -> io::Result<()> {
        let bytes = pieces.concat();
        let mut counts = self.counts.lock().unwrap();
        (counts[0], counts[2]) = (counts[0] + bytes.len() as u64, counts[2] + 1);
        self.files.lock().unwrap().insert(path.into(), bytes);
        Ok(())
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let bytes = self.files.lock().unwrap().get(path).cloned().ok_or(ErrorKind::NotFound)?;
        self.counts.lock().unwrap()[1] += bytes.len() as u64;
        Ok(bytes)
    }

    fn size(&self, path: &Path) -> io::Result<u64> {
        Ok(self.files.lock().unwrap().get(path).ok_or(ErrorKind::NotFound)?.len() as u64)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        self.files.lock().unwrap().remove(path);
        Ok(())
    }
}

/// An hour of work, with something written every five seconds: how much is written if it is always the whole text, and
/// how much as it is. Takes a while: `cargo test --release -- --ignored --nocapture an_hour`
#[test]
#[ignore = "it measures"]
fn an_hour_of_work() {
    const LONG: usize = 15_000_000;
    const TIMES: usize = 720;
    // Of which length the text is, where each of the 25 letters goes, and what else is done before it is written.
    type Work = fn(&mut Rope, usize);
    fn typed(text: &mut Rope, places: &[usize]) {
        for (index, letters) in b"abcdefghijklmnopqrstuvwxy".chunks(25usize.div_ceil(places.len())).enumerate() {
            let at = places[index].min(text.len());
            text.edit(at..at, str::from_utf8(letters).unwrap());
        }
    }
    let works: [(&str, usize, usize, Work); 8] = [
        ("typing in one place", LONG, 0, |text, time| typed(text, &[7_000_000 + time * 25])),
        ("typing at both ends in turn", LONG, 0, |text, time| {
            typed(text, &[if time % 2 == 0 { 0 } else { usize::MAX }])
        }),
        ("typing with three cursors", LONG, 0, |text, _| typed(text, &[14_000_000, 7_000_000, 1000])),
        ("and 1 MB replaced every 5 minutes", LONG, 0, |text, time| {
            typed(text, &[7_000_000]);
            if time % 60 == 59 {
                text.edit(2_000_000..3_000_000, "r".repeat(1_000_000).as_str());
            }
        }),
        ("and all of it replaced every 5 minutes", LONG, 0, |text, time| {
            typed(text, &[7_000_000]);
            if time % 60 == 59 {
                *text = Rope::from(["s", "t"][time / 60 % 2].repeat(LONG));
            }
        }),
        ("and saved every 30 seconds", LONG, 6, |text, _| typed(text, &[7_000_000])),
        ("typing in a file of 5 KB", 5000, 0, |text, _| typed(text, &[100])),
        ("typing in a file of 200 KB", 200_000, 0, |text, _| typed(text, &[100])),
    ];
    let folder = tempfile::tempdir().unwrap();
    let run = &|(name, length, saved, work): (&'static str, usize, usize, Work), limits: Limits| {
        let sink = Arc::<Sink>::default();
        let mut store = Store::new(folder.path().join(format!("{name} {}", limits.small)), sink.clone());
        store.limits = limits;
        let mut text = Rope::from("A line of an ordinary text, with words.\n".repeat(length / 40));
        let mut most = 0;
        for time in 0..TIMES {
            work(&mut text, time);
            let now = Draft { text: Contents { text: text.clone(), bom: false }, ..draft("a.txt", "") };
            store.write(1, &now, ALWAYS).unwrap();
            most = most.max(sink.files.lock().unwrap().values().map(Vec::len).sum::<usize>());
            if saved > 0 && time % saved == saved - 1 {
                store.forget(1);
                store.clear();
            }
        }
        let [written, read, files] = *sink.counts.lock().unwrap();
        (written, read, files, most as u64)
    };
    let whole = Limits { small: usize::MAX, ..LIMITS };
    std::thread::scope(|scope| {
        let runs = works.map(|work| scope.spawn(move || (work.0, run(work, whole), run(work, LIMITS))));
        println!("work | always whole: written, read, files, most at once | as it is: the same | less written");
        for (name, before, now) in runs.map(|run| run.join().unwrap()) {
            println!("{name} | {before:?} | {now:?} | {:.2} %", 100.0 - now.0 as f64 * 100.0 / before.0 as f64);
        }
    });
}
