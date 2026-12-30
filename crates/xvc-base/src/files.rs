//! A file is replaced whole or not at all, and never by a program that has not seen what is in it.

use std::fs::{self, File};
use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::fence;

/// How many names a save tries for its draft.
const DRAFTS: u32 = 100;
const PIECE: usize = 64 * 1024;

/// Why a file was not written. It is as it was then, or as somebody else left it.
#[derive(Debug)]
pub enum WriteError {
    /// Something else wrote the file since the caller last saw it.
    Changed,
    /// The file is no longer where it was.
    Missing,
    /// The file is marked as one that may not be written.
    ReadOnly,
    Io(io::Error),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Changed => f.write_str("It changed on disk."),
            Self::Missing => f.write_str("It is not there any more."),
            Self::ReadOnly => f.write_str("It is marked as read-only."),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for WriteError {}

impl From<io::Error> for WriteError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// What has to be at a path for a new version to take its place.
#[derive(Clone, Copy)]
pub enum Expected<'a> {
    /// A file for which this is true. It is asked again right before the file is replaced, and once more about what
    /// was replaced.
    Version(&'a dyn Fn(&mut dyn Read) -> io::Result<bool>),
    /// Anything, or nothing. This is for a copy to a place that the user chose.
    Anything,
}

impl Expected<'_> {
    fn check(self, path: &Path) -> Result<(), WriteError> {
        let Self::Version(is_expected) = self else { return Ok(()) };
        let mut file = match File::open(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Err(WriteError::Missing),
            file => file?,
        };
        if is_expected(&mut file)? { Ok(()) } else { Err(WriteError::Changed) }
    }
}

/// Replace a file that still is as `expected`.
///
/// The new version is written beside it and then takes its place at once, so whoever reads the file finds the old one
/// or the new one. (On a drive without hard links, such as many sticks, there is none for a moment.) It keeps its permissions, attributes and other streams. Somebody else who writes at the last moment gets
/// their version back, and this returns `Changed`. While another program has the file open, this waits, for less than
/// a second.
pub fn replace_file<'a>(
    path: &Path,
    pieces: impl Iterator<Item = &'a [u8]>,
    expected: Expected,
) -> Result<(), WriteError> {
    fence::check(path)?;
    replace_by(path, pieces, expected, &mut replace)
}

/// Write a file where there is none. One that comes there at the last moment stays, and the error is of the kind
/// `AlreadyExists`.
pub fn create_file<'a>(path: &Path, pieces: impl Iterator<Item = &'a [u8]>) -> io::Result<()> {
    fence::check(path)?;
    let draft = Draft::write(path, pieces)?;
    let arrived = patiently(|| move_without_replacing(&draft.new, path));
    if arrived.is_err() {
        remove(&draft.new);
    }
    arrived
}

/// On Windows, a program that has a file open for a moment, such as a compiler, an indexer or a virus scanner, makes
/// others fail to read or replace it. So this tries again for a little more than half a second.
pub fn patiently<T>(mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut wait = Duration::from_millis(5);
    loop {
        match attempt() {
            Err(error) if is_in_use(&error) && wait < Duration::from_millis(400) => {
                std::thread::sleep(wait);
                wait *= 2;
            }
            result => return result,
        }
    }
}

fn is_in_use(error: &io::Error) -> bool {
    /// Access denied, a sharing violation, a lock violation, and a file that could not be removed to be replaced.
    const IN_USE: [i32; 4] = [5, 32, 33, 1175];
    cfg!(windows) && error.raw_os_error().is_some_and(|code| IN_USE.contains(&code))
}

/// Puts the second file in the place of the first, which gets the third name.
type Replace<'a> = &'a mut dyn FnMut(&Path, &Path, &Path) -> io::Result<()>;

fn replace_by<'a>(
    path: &Path,
    pieces: impl Iterator<Item = &'a [u8]>,
    expected: Expected,
    replace: Replace,
) -> Result<(), WriteError> {
    // Whoever is too late need not write anything.
    settle(patiently(|| unsettle(expected.check(path))))?;
    let draft = Draft::write(path, pieces)?;
    let mut was_there = true;
    let mut attempt = || {
        expected.check(path)?;
        // One that was moved away must not appear again where it was.
        was_there = !matches!(expected, Expected::Anything) || !is_gone(path);
        if !was_there {
            return Ok(move_without_replacing(&draft.new, path)?);
        }
        if fs::metadata(path)?.permissions().readonly() {
            return Err(WriteError::ReadOnly);
        }
        // Whoever may not write a file may still be able to replace it.
        File::options().write(true).open(path)?;
        Ok(replace(path, &draft.new, &draft.old)?)
    };
    let replaced = settle(patiently(|| unsettle(attempt())));
    match replaced {
        Ok(()) if !was_there => Ok(()),
        Ok(()) => draft.replaced(path, expected, replace),
        // Windows stopped halfway. The file is there under its other name only.
        Err(why) if is_gone(path) && !is_gone(&draft.old) => Err(draft.stuck(path, why)),
        Err(why) => {
            remove(&draft.new);
            Err(if was_there && is_gone(path) { WriteError::Missing } else { why })
        }
    }
}

/// The result of an attempt as `patiently` wants it: an answer is not tried again.
fn unsettle(result: Result<(), WriteError>) -> io::Result<Result<(), WriteError>> {
    match result {
        Err(WriteError::Io(error)) => Err(error),
        answer => Ok(answer),
    }
}

fn settle(result: io::Result<Result<(), WriteError>>) -> Result<(), WriteError> {
    result.unwrap_or_else(|error| Err(WriteError::Io(error)))
}

/// The two names beside a file that a save needs. They belong to it alone.
struct Draft {
    new: PathBuf,
    /// Has the version before, from when the new one is in its place until it is known to be the expected one.
    old: PathBuf,
}

impl Draft {
    fn names(path: &Path, number: u32) -> Self {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let beside = |what: &str| path.with_file_name(format!(".{name}.{}-{number}{what}.saving", std::process::id()));
        Self { new: beside(""), old: beside(".before") }
    }

    /// Everything on disk, under a name that nothing had.
    fn write<'a>(path: &Path, mut pieces: impl Iterator<Item = &'a [u8]>) -> io::Result<Self> {
        let (draft, file) = Self::create(path)?;
        let write = || {
            let mut to = BufWriter::with_capacity(PIECE, file);
            pieces.try_for_each(|piece| to.write_all(piece))?;
            to.into_inner().map_err(io::IntoInnerError::into_error)?.sync_all()
        };
        match write() {
            Ok(()) => Ok(draft),
            Err(error) => {
                remove(&draft.new);
                Err(error)
            }
        }
    }

    /// A name that is taken, by a save that is under way or by anything else, is passed over, and what has it stays as
    /// it is.
    fn create(path: &Path) -> io::Result<(Self, File)> {
        for draft in (0..DRAFTS).map(|number| Self::names(path, number)) {
            match File::options().write(true).create_new(true).open(&draft.new) {
                // Asked only now, as another save has the second name for a moment longer than the first.
                Ok(file) if is_gone(&draft.old) => return Ok((draft, file)),
                Ok(_) => remove(&draft.new),
                // Windows denies access where a folder has the name.
                Err(error) if error.kind() == ErrorKind::AlreadyExists || !is_gone(&draft.new) => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(ErrorKind::AlreadyExists, "Too many files from unfinished saves are beside it."))
    }

    /// The new version is in place. What it replaced goes, if that is what the caller had seen.
    fn replaced(&self, path: &Path, expected: Expected, replace: Replace) -> Result<(), WriteError> {
        let why = match settle(patiently(|| unsettle(expected.check(&self.old)))) {
            Ok(()) | Err(WriteError::Missing) => {
                remove(&self.old);
                return Ok(());
            }
            Err(why) => why,
        };
        // It is not, or nobody can tell. The caller still has the new version, so that is the one to go.
        match patiently(|| replace(path, &self.old, &self.new)) {
            Ok(()) => {
                remove(&self.new);
                Err(why)
            }
            Err(_) if is_gone(path) => Err(self.stuck(path, why)),
            Err(_) => {
                let place = self.old.display();
                Err(io::Error::other(format!("It changed while it was saved. The other version is {place}.")).into())
            }
        }
    }

    /// Nothing is where the file was. Put back what was there, and if even that fails, remove nothing.
    fn stuck(&self, path: &Path, why: WriteError) -> WriteError {
        if patiently(|| move_without_replacing(&self.old, path)).is_ok() {
            remove(&self.new);
            return why;
        }
        let (old, new) = (self.old.display(), self.new.display());
        io::Error::other(format!("{why} The version before is {old} and the new one is {new}.")).into()
    }
}

fn is_gone(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == ErrorKind::NotFound)
}

/// Of what is left behind, nothing is lost. So whoever cannot remove it goes on.
fn remove(path: &Path) {
    let _ = patiently(|| fs::remove_file(path));
}

/// Give a file another path. If something has it already, that stays, and the error is of the kind `AlreadyExists`.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn move_without_replacing(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    fence::check(from)?;
    fence::check(to)?;
    let (from, to) = (whole(from)?, whole(to)?);
    // SAFETY: Both paths end in a zero and outlive the call.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(not(windows))]
pub fn move_without_replacing(from: &Path, to: &Path) -> io::Result<()> {
    fence::check(from)?;
    fence::check(to)?;
    // Only the letters of its name change, on a system that does not tell them apart.
    let is_same = fs::canonicalize(to).is_ok_and(|to| fs::canonicalize(from).is_ok_and(|from| from == to));
    if !is_gone(to) && !is_same {
        return Err(ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

#[cfg(windows)]
fn replace(path: &Path, new: &Path, old: &Path) -> io::Result<()> {
    replace_unseen(path, new, old, || {})
}

/// `replace_in_steps` leaves nothing at the path for a moment. A program that reads the file just then, such as a
/// compiler, finds none. So it works on a second name of the file, and what comes of it takes the place at once.
#[cfg(windows)]
fn replace_unseen(path: &Path, new: &Path, old: &Path, meanwhile: impl FnOnce()) -> io::Result<()> {
    use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
    let second = second_name(new);
    if fs::hard_link(path, &second).is_err() {
        // Not every drive has them.
        return replace_in_steps(path, new, old);
    }
    // From here on the file has its path and a second name, which is `second` first and then `old`.
    if let Err(error) = replace_in_steps(&second, new, old) {
        remove(&second);
        remove(old);
        return Err(error);
    }
    meanwhile();
    let put = is_same(path, old).and_then(|is_same| {
        // Somebody else has put another file there. That is seen when this is tried again.
        let changed = || io::Error::from_raw_os_error(ERROR_SHARING_VIOLATION as i32);
        if is_same { fs::rename(&second, path) } else { Err(changed()) }
    });
    if put.is_err() {
        let _ = patiently(|| fs::rename(&second, new));
        remove(old);
    }
    put
}

#[cfg(windows)]
fn second_name(new: &Path) -> PathBuf {
    let mut name = new.as_os_str().to_owned();
    name.push(".saving");
    name.into()
}

/// Whether two paths are names of one file.
#[cfg(windows)]
#[allow(unsafe_code)]
fn is_same(one: &Path, other: &Path) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
    let (one, other) = (File::open(one)?, File::open(other)?);
    let identity = |file: &File| {
        // SAFETY: The structure is plain data for which zero is valid, and the file is open.
        let mut told: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut told) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((told.dwVolumeSerialNumber, told.nFileIndexHigh, told.nFileIndexLow))
    };
    // Both stay open meanwhile, so that no number is given away again.
    Ok(identity(&one)? == identity(&other)?)
}

/// A rename would give the file the permissions of its folder, and so open a protected one to others. This keeps them.
#[cfg(windows)]
#[allow(unsafe_code)]
fn replace_in_steps(path: &Path, new: &Path, old: &Path) -> io::Result<()> {
    use std::ptr::null;
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
    let (path, new, old) = (whole(path)?, whole(new)?, whole(old)?);
    // SAFETY: The paths end in a zero and outlive the call. The rest has to be null.
    let is_done = unsafe { ReplaceFileW(path.as_ptr(), new.as_ptr(), old.as_ptr(), 0, null(), null()) };
    if is_done == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(not(windows))]
fn replace(path: &Path, new: &Path, old: &Path) -> io::Result<()> {
    fs::set_permissions(new, fs::metadata(path)?.permissions())?;
    fs::hard_link(path, old)?;
    fs::rename(new, path).inspect_err(|_| remove(old))
}

/// With its folder looked up, a path may have any length.
#[cfg(windows)]
fn whole(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let folder = path.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let path = fs::canonicalize(folder)?.join(path.file_name().unwrap_or_default());
    Ok(path.as_os_str().encode_wide().chain([0]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Desk {
        folder: tempfile::TempDir,
        path: PathBuf,
    }

    impl Desk {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("naïve paper ✓.txt");
            fs::write(&path, "old").unwrap();
            Self { folder, path }
        }

        fn text(&self) -> String {
            fs::read_to_string(&self.path).unwrap()
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<_> =
                fs::read_dir(self.folder.path()).unwrap().map(|one| one.unwrap().file_name()).collect();
            names.sort();
            names.into_iter().map(|name| name.into_string().unwrap()).collect()
        }

        /// Whether nothing but the file is there.
        fn is_clean(&self) -> bool {
            self.names() == ["naïve paper ✓.txt"]
        }
    }

    fn is(text: &'static str) -> impl Fn(&mut dyn Read) -> io::Result<bool> {
        move |file| {
            let mut found = String::new();
            file.read_to_string(&mut found)?;
            Ok(found == text)
        }
    }

    fn save(path: &Path, text: &str, over: &'static str) -> Result<(), WriteError> {
        replace_file(path, [text.as_bytes()].into_iter(), Expected::Version(&is(over)))
    }

    fn save_by(path: &Path, text: &str, over: &'static str, replace: Replace) -> Result<(), WriteError> {
        replace_by(path, [text.as_bytes()].into_iter(), Expected::Version(&is(over)), replace)
    }

    #[test]
    fn a_file_is_replaced_by_all_the_pieces_and_nothing_stays_behind() {
        let desk = Desk::new();
        replace_file(&desk.path, [&b"one"[..], b"", b"two"].into_iter(), Expected::Version(&is("old"))).unwrap();
        assert_eq!(desk.text(), "onetwo");
        save(&desk.path, "", "onetwo").unwrap();
        assert!(desk.text().is_empty() && desk.is_clean());
    }

    #[test]
    fn a_version_nobody_saw_is_never_replaced() {
        let desk = Desk::new();
        assert!(matches!(save(&desk.path, "mine", "older"), Err(WriteError::Changed)));
        assert_eq!(desk.text(), "old");
        fs::remove_file(&desk.path).unwrap();
        assert!(matches!(save(&desk.path, "mine", "old"), Err(WriteError::Missing)));
        assert_eq!(desk.names(), [""; 0], "it does not come back");
    }

    #[test]
    fn whoever_writes_while_the_new_version_is_written_keeps_theirs() {
        let desk = Desk::new();
        let pieces = std::iter::once_with(|| {
            fs::write(&desk.path, "theirs").unwrap();
            &b"mine"[..]
        });
        assert!(matches!(replace_file(&desk.path, pieces, Expected::Version(&is("old"))), Err(WriteError::Changed)));
        assert!(desk.text() == "theirs" && desk.is_clean());
    }

    #[test]
    fn whoever_writes_at_the_very_last_moment_gets_their_version_back() {
        let desk = Desk::new();
        let mut is_first = true;
        let result = save_by(&desk.path, "mine", "old", &mut |path, new, old| {
            if std::mem::take(&mut is_first) {
                fs::write(path, "theirs").unwrap();
            }
            replace(path, new, old)
        });
        assert!(matches!(result, Err(WriteError::Changed)), "{result:?}");
        assert!(desk.text() == "theirs" && desk.is_clean());
    }

    #[test]
    fn a_file_that_is_moved_away_at_the_last_moment_does_not_come_back() {
        let desk = Desk::new();
        let moved = desk.folder.path().join("moved.txt");
        let result = save_by(&desk.path, "mine", "old", &mut |path, new, old| {
            fs::rename(path, &moved)?;
            replace(path, new, old)
        });
        assert!(matches!(result, Err(WriteError::Missing)), "{result:?}");
        assert_eq!((fs::read_to_string(&moved).unwrap().as_str(), desk.names()), ("old", vec!["moved.txt".to_owned()]));
        // The same between the last look at it and that.
        fs::rename(&moved, &desk.path).unwrap();
        let seen = std::cell::Cell::new(0);
        let is_old = |_: &mut dyn Read| {
            seen.set(seen.get() + 1);
            if seen.get() == 2 {
                fs::rename(&desk.path, &moved)?;
            }
            Ok(true)
        };
        let result = replace_file(&desk.path, [&b"mine"[..]].into_iter(), Expected::Version(&is_old));
        assert!(matches!(result, Err(WriteError::Missing)), "{result:?}");
        assert_eq!(desk.names(), ["moved.txt"]);
    }

    #[test]
    fn a_replacement_that_stops_halfway_is_taken_back() {
        let desk = Desk::new();
        // This is what Windows leaves when it returns the error.
        let result = save_by(&desk.path, "mine", "old", &mut |path, _, old| {
            fs::rename(path, old)?;
            Err(io::Error::from_raw_os_error(1177))
        });
        assert!(matches!(result, Err(WriteError::Io(_))), "{result:?}");
        assert!(desk.text() == "old" && desk.is_clean());
        // It would be the same after an error that is tried again.
        let result = save_by(&desk.path, "mine", "old", &mut |path, _, old| {
            fs::rename(path, old)?;
            Err(io::Error::from_raw_os_error(32))
        });
        assert!(result.is_err() && desk.text() == "old" && desk.is_clean(), "{result:?}");
    }

    #[test]
    fn if_nothing_can_be_taken_back_both_versions_stay_and_are_named() {
        let desk = Desk::new();
        let draft = Draft::write(&desk.path, [&b"mine"[..]].into_iter()).unwrap();
        fs::rename(&desk.path, &draft.old).unwrap();
        fs::create_dir(&desk.path).unwrap();
        let said = draft.stuck(&desk.path, WriteError::Missing).to_string();
        assert!(said.contains(&*draft.old.to_string_lossy()) && said.contains(&*draft.new.to_string_lossy()), "{said}");
        assert_eq!(fs::read_to_string(&draft.old).unwrap(), "old");
        assert_eq!(fs::read_to_string(&draft.new).unwrap(), "mine");
    }

    #[test]
    fn the_names_of_others_are_passed_over() {
        let desk = Desk::new();
        let taken = [Draft::names(&desk.path, 0).new, Draft::names(&desk.path, 1).old];
        for path in &taken {
            fs::write(path, "someone else's").unwrap();
        }
        fs::create_dir(Draft::names(&desk.path, 2).new).unwrap();
        let before = desk.names();
        save(&desk.path, "mine", "old").unwrap();
        assert!(matches!(save(&desk.path, "again", "old"), Err(WriteError::Changed)));
        assert_eq!((desk.text().as_str(), desk.names()), ("mine", before));
        assert!(taken.iter().all(|path| fs::read_to_string(path).unwrap() == "someone else's"));
        for number in 0..DRAFTS {
            let _ = fs::write(Draft::names(&desk.path, number).new, "someone else's");
        }
        assert!(matches!(save(&desk.path, "again", "mine"), Err(WriteError::Io(_))));
        assert_eq!(desk.text(), "mine");
    }

    #[test]
    fn two_saves_at_once_keep_to_their_own_drafts() {
        let desk = Desk::new();
        // While the first one is being written, another one fails and a third one works.
        let pieces = std::iter::once_with(|| {
            assert!(matches!(save(&desk.path, "second", "older"), Err(WriteError::Changed)));
            save(&desk.path, "third", "old").unwrap();
            assert_eq!(desk.text(), "third");
            &b"first"[..]
        });
        replace_file(&desk.path, pieces, Expected::Anything).unwrap();
        assert!(desk.text() == "first" && desk.is_clean());
    }

    #[test]
    fn a_file_marked_as_read_only_stays() {
        let desk = Desk::new();
        let writable = fs::metadata(&desk.path).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        fs::set_permissions(&desk.path, read_only).unwrap();
        assert!(matches!(save(&desk.path, "mine", "old"), Err(WriteError::ReadOnly)));
        assert!(desk.text() == "old" && desk.is_clean());
        fs::set_permissions(&desk.path, writable).unwrap();
        save(&desk.path, "mine", "old").unwrap();
    }

    #[test]
    fn a_new_file_never_takes_the_place_of_another() {
        let desk = Desk::new();
        let new = desk.folder.path().join("new.txt");
        create_file(&new, [&b"one"[..], b"two"].into_iter()).unwrap();
        let error = create_file(&new, [&b"three"[..]].into_iter()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&new).unwrap(), "onetwo");
        assert_eq!(desk.names().len(), 2);
        let nowhere = desk.folder.path().join("no folder/new.txt");
        assert_eq!(create_file(&nowhere, [&b""[..]].into_iter()).unwrap_err().kind(), ErrorKind::NotFound);
    }

    #[test]
    fn a_copy_goes_where_the_user_chose() {
        let desk = Desk::new();
        for path in [&desk.path, &desk.folder.path().join("copy.txt")] {
            replace_file(path, [&b"copy"[..]].into_iter(), Expected::Anything).unwrap();
            assert_eq!(fs::read_to_string(path).unwrap(), "copy");
        }
        assert_eq!(desk.names().len(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_another_program_has_open_for_a_moment_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt;
        const READ_AND_WRITE: u32 = 3;
        let desk = Desk::new();
        // A typesetter reads it like this: others may write it, and nobody may replace it.
        let held = File::options().read(true).share_mode(READ_AND_WRITE).open(&desk.path).unwrap();
        let waiting = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            drop(held);
        });
        save(&desk.path, "mine", "old").unwrap();
        waiting.join().unwrap();
        assert!(desk.text() == "mine" && desk.is_clean());

        // Longer than that, and the save fails with everything as it was.
        let held = File::options().read(true).share_mode(READ_AND_WRITE).open(&desk.path).unwrap();
        assert!(matches!(save(&desk.path, "again", "mine"), Err(WriteError::Io(_))));
        assert!(desk.text() == "mine" && desk.is_clean());
        drop(held);

        // Whoever lets others replace it goes on reading the old one.
        let mut held = File::open(&desk.path).unwrap();
        save(&desk.path, "again", "mine").unwrap();
        let mut read = String::new();
        held.read_to_string(&mut read).unwrap();
        assert_eq!((read.as_str(), desk.text().as_str()), ("mine", "again"));
        drop(held);
        assert!(desk.is_clean());
    }

    #[test]
    fn whoever_reads_during_a_save_finds_a_whole_version() {
        let desk = Desk::new();
        let version = |number: usize| vec![b'a' + (number % 26) as u8; 50_000];
        fs::write(&desk.path, version(0)).unwrap();
        let is_done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let mut read = 0;
                while !is_done.load(std::sync::atomic::Ordering::Relaxed) {
                    let found = fs::read(&desk.path).expect("it is always there");
                    assert!(found.len() == 50_000 && found.iter().all(|byte| *byte == found[0]));
                    read += 1;
                }
                read
            });
            for number in 1..=200 {
                replace_file(&desk.path, [&version(number)[..]].into_iter(), Expected::Anything).unwrap();
            }
            is_done.store(true, std::sync::atomic::Ordering::Relaxed);
            assert!(reader.join().unwrap() > 10);
        });
        assert!(desk.is_clean());
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_another_one_replaces_during_the_last_steps_is_not_lost() {
        let desk = Desk::new();
        let mut comes = Some("theirs");
        let result = save_by(&desk.path, "mine", "old", &mut |path, new, old| {
            replace_unseen(path, new, old, || {
                if let Some(theirs) = comes.take() {
                    let other = path.with_file_name("other");
                    fs::write(&other, theirs).unwrap();
                    fs::rename(&other, path).unwrap();
                }
            })
        });
        assert!(matches!(result, Err(WriteError::Changed)), "{result:?}");
        assert!(desk.text() == "theirs" && desk.is_clean());
        // It is moved away then.
        let moved = desk.folder.path().join("moved.txt");
        let result = save_by(&desk.path, "mine", "theirs", &mut |path, new, old| {
            replace_unseen(path, new, old, || fs::rename(path, &moved).unwrap())
        });
        assert!(matches!(result, Err(WriteError::Missing)), "{result:?}");
        assert_eq!(
            (fs::read_to_string(&moved).unwrap().as_str(), desk.names()),
            ("theirs", vec!["moved.txt".to_owned()])
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_without_second_names_works_as_well() {
        let desk = Desk::new();
        // It is the same for a save if the one it wants is taken.
        fs::create_dir(second_name(&Draft::names(&desk.path, 0).new)).unwrap();
        save(&desk.path, "mine", "old").unwrap();
        assert_eq!((desk.text().as_str(), desk.names().len()), ("mine", 2));
    }

    #[cfg(windows)]
    #[test]
    fn a_file_keeps_its_other_streams_and_may_have_a_long_path() {
        let desk = Desk::new();
        let deep = (0..6).fold(desk.folder.path().to_path_buf(), |path, _| path.join("a folder ".repeat(5).trim()));
        fs::create_dir_all(&deep).unwrap();
        let path = deep.join("a.txt");
        assert!(path.as_os_str().len() > 300);
        fs::write(&path, "old").unwrap();
        fs::write(deep.join("a.txt:note"), "stays").unwrap();
        save(&path, "mine", "old").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        assert_eq!(fs::read_to_string(deep.join("a.txt:note")).unwrap(), "stays");
        assert_eq!(fs::read_dir(&deep).unwrap().count(), 1);
    }
}
