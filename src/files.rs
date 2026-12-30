//! What people do to files and folders: make, rename, move, copy and recycle them.
//!
//! Nothing here replaces anything. A name that is taken stays with what has it, also
//! when it is taken at the last moment. Like the rest of what touches the disk, all of
//! it may block.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering::Relaxed};

use xvc_base::{Kept, Older, fence, move_without_replacing, recycle_all};

use crate::disk::{self, Kind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Copy,
    Move,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// Something that was not done, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub path: PathBuf,
    pub why: String,
}

impl Problem {
    fn new(path: &Path, why: impl Into<String>) -> Self {
        Self { path: path.to_owned(), why: why.into() }
    }
}

/// What bringing something into a folder comes to. Nothing has been done yet.
#[derive(Clone, Debug)]
pub struct Plan {
    pub how: How,
    pub folder: PathBuf,
    pub steps: Vec<Step>,
    /// Their names are taken in that folder.
    pub taken: Vec<PathBuf>,
    pub refused: Vec<Problem>,
}

/// What was done.
#[derive(Debug, Default)]
pub struct Outcome {
    pub done: Vec<Step>,
    pub failed: Vec<Problem>,
    /// Links inside of a folder that was copied. A copy leaves them out.
    pub links: usize,
    pub is_stopped: bool,
}

/// How far it is, and the way to stop it.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    /// Windows looks at it while it copies.
    stop: AtomicI32,
}

impl Progress {
    pub fn stop(&self) {
        self.stop.store(1, Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Relaxed) != 0
    }
}

/// What is wrong with a name for a new file or folder. The system takes some of these
/// and then cannot find what it made.
pub fn problem_with(name: &str) -> Option<&'static str> {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let is_numbered = |of: &str| {
        let rest = stem.strip_prefix(of).unwrap_or_default();
        matches!(rest, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
    };
    if name.trim().is_empty() {
        Some("It needs a name.")
    } else if name == "." || name == ".." {
        Some("This stands for a folder.")
    } else if name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']) || name.contains(char::is_control) {
        Some("Not with < > : \" / \\ | ? *")
    } else if name.ends_with([' ', '.']) {
        Some("No space or dot at its end.")
    } else if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || is_numbered("COM")
        || is_numbered("LPT")
    {
        Some("Windows keeps this name.")
    } else if name.encode_utf16().count() > 255 {
        Some("This name is too long.")
    } else {
        None
    }
}

/// An error of the system in words that help.
fn says(error: &io::Error) -> String {
    let why = match error.raw_os_error() {
        _ if error.kind() == ErrorKind::NotFound => "It is not there any more.",
        Some(5) => "Windows denies access to it. It may be protected, or something in it may be in use.",
        Some(32 | 33) => "It is in use by another program.",
        Some(80 | 183) => "Something with this name is there already.",
        Some(39 | 112) => "There is not enough space on the disk.",
        Some(19) => "The disk is protected against writing.",
        Some(206) => "The path would be too long.",
        _ => return error.to_string(),
    };
    why.into()
}

fn is_there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// A folder of the tree has to be where it says, and not behind a link that took its
/// place, or something outside of the root would be changed.
fn check_folder(root: &Path, folder: &Path) -> Result<(), String> {
    let resolved = fs::canonicalize(folder).map_err(|error| format!("{}. {}", disk::name(folder), says(&error)))?;
    if resolved != folder || !resolved.starts_with(root) {
        return Err(format!("{} leads to another place now.", disk::name(folder)));
    }
    if resolved.is_dir() { Ok(()) } else { Err(format!("{} is not a folder.", disk::name(folder))) }
}

pub fn make(root: &Path, folder: &Path, name: &str, kind: Kind) -> Result<PathBuf, String> {
    if let Some(problem) = problem_with(name) {
        return Err(problem.into());
    }
    check_folder(root, folder)?;
    let path = folder.join(name);
    fence::check(&path).map_err(|error| says(&error))?;
    let made = match kind {
        Kind::Folder => fs::create_dir(&path),
        _ => File::options().write(true).create_new(true).open(&path).map(drop),
    };
    // Windows denies access to a file where a folder has the name.
    made.map_err(|error| if is_there(&path) { says(&io::Error::from_raw_os_error(183)) } else { says(&error) })?;
    Ok(path)
}

/// Give something in the tree another name. It can be one that differs only in its
/// large and small letters.
pub fn rename(root: &Path, path: &Path, name: &str) -> Result<PathBuf, String> {
    if let Some(problem) = problem_with(name) {
        return Err(problem.into());
    }
    let folder = path.parent().filter(|_| path != root).ok_or("This folder cannot be renamed here.")?;
    check_folder(root, folder)?;
    let to = folder.join(name);
    if to != path {
        move_without_replacing(path, &to).map_err(|error| says(&error))?;
    }
    Ok(to)
}

/// Without those that are in another one, as they come along with it.
fn outermost(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    paths.retain(|path| seen.insert(path.clone()));
    let all = paths.clone();
    paths.retain(|path| !all.iter().any(|other| path != other && path.starts_with(other)));
    paths
}

/// Where something from anywhere is, with a link itself and not what it leads to.
fn locate(path: &Path) -> io::Result<PathBuf> {
    if !fs::symlink_metadata(path)?.is_symlink() {
        return fs::canonicalize(path);
    }
    let (folder, name) = (path.parent(), path.file_name());
    let folder = fs::canonicalize(folder.ok_or(ErrorKind::NotFound)?)?;
    Ok(folder.join(name.ok_or(ErrorKind::NotFound)?))
}

/// See what it takes to bring all of these into a folder of a root.
pub fn plan(sources: &[PathBuf], root: &Path, folder: &Path, how: How) -> Result<Plan, String> {
    check_folder(root, folder)?;
    let mut plan = Plan { how, folder: folder.to_owned(), steps: Vec::new(), taken: Vec::new(), refused: Vec::new() };
    let mut found = Vec::new();
    for source in sources {
        match locate(source) {
            Ok(path) => found.push(path),
            Err(error) => plan.refused.push(Problem::new(source, says(&error))),
        }
    }
    let mut names = HashSet::new();
    for from in outermost(found) {
        let Some(name) = from.file_name() else {
            plan.refused.push(Problem::new(&from, "A whole drive cannot be brought into a folder."));
            continue;
        };
        let is_link = fs::symlink_metadata(&from).is_ok_and(|data| data.is_symlink());
        let to = folder.join(name);
        if from.parent() == Some(folder) {
            // It is where it should go already. A copy of it gets another name.
            if how == How::Move {
                continue;
            }
        } else if folder.starts_with(&from) {
            plan.refused.push(Problem::new(&from, "A folder cannot go into itself."));
            continue;
        }
        if is_link && how == How::Copy {
            plan.refused.push(Problem::new(&from, "It is a link, and those are not copied."));
        } else if from.parent() == Some(folder) {
            let to = free_name(&from, folder, &mut names);
            plan.steps.push(Step { from, to });
        } else if is_there(&to) || !names.insert(lowered(&to)) {
            plan.taken.push(from);
        } else {
            plan.steps.push(Step { from, to });
        }
    }
    Ok(plan)
}

impl Plan {
    /// Bring those along too whose names are taken, under other names.
    pub fn keep_both(mut self) -> Self {
        let mut names: HashSet<_> = self.steps.iter().map(|step| lowered(&step.to)).collect();
        for from in std::mem::take(&mut self.taken) {
            let to = free_name(&from, &self.folder, &mut names);
            self.steps.push(Step { from, to });
        }
        self
    }
}

fn lowered(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// "name copy.txt" and so on, the first one that nothing has.
fn free_name(from: &Path, folder: &Path, names: &mut HashSet<String>) -> PathBuf {
    let whole = from.file_name().unwrap_or_default();
    // Only the name of a file has an extension.
    let is_folder = fs::symlink_metadata(from).is_ok_and(|data| data.is_dir());
    let (stem, extension) =
        if is_folder { (whole, None) } else { (from.file_stem().unwrap_or(whole), from.extension()) };
    let numbered = |number: u32| {
        let mut name = stem.to_owned();
        name.push(if number == 1 { " copy".into() } else { format!(" copy {number}") });
        if let Some(extension) = extension {
            name.push(".");
            name.push(extension);
        }
        folder.join(name)
    };
    let is_free = |path: &PathBuf| !is_there(path) && !names.contains(&lowered(path));
    let free = (1..).map(numbered).find(is_free).expect("numbers without end");
    names.insert(lowered(&free));
    free
}

/// Do what was planned. One that fails does not keep the others from going on.
pub fn carry_out(plan: &Plan, progress: &Progress) -> Outcome {
    let mut outcome = Outcome { failed: plan.refused.clone(), ..Outcome::default() };
    for step in &plan.steps {
        if progress.is_stopped() {
            outcome.is_stopped = true;
            break;
        }
        // It may have become something else since the plan was made.
        if let Some(folder) = step.to.parent()
            && fs::canonicalize(folder).ok().as_deref() != Some(folder)
        {
            outcome.failed.push(Problem::new(&step.from, "The folder it should go to is not there any more."));
            continue;
        }
        let is_done = match plan.how {
            How::Copy => copy(&step.from, &step.to, progress, &mut outcome),
            How::Move => match move_without_replacing(&step.from, &step.to) {
                Ok(()) => true,
                Err(error) if is_elsewhere(&error) => move_across(step, progress, &mut outcome),
                Err(error) => {
                    outcome.failed.push(Problem::new(&step.from, says(&error)));
                    false
                }
            },
        };
        if is_done {
            outcome.done.push(step.clone());
        }
    }
    outcome
}

/// Another drive cannot take it over, so it gets a copy. Only once that is complete the
/// original goes, and it goes to the Recycle Bin.
fn move_across(step: &Step, progress: &Progress, outcome: &mut Outcome) -> bool {
    let links = outcome.links;
    if !copy(&step.from, &step.to, progress, outcome) || outcome.links > links {
        let why = "It could not be copied to the other drive completely. The original is still where it was.";
        outcome.failed.push(Problem::new(&step.from, why));
        return false;
    }
    let recycled = recycle(std::slice::from_ref(&step.from));
    for Problem { path, why } in recycled.failed {
        let stayed = if is_there(&path) { ", and the original stayed" } else { "" };
        let why = format!("It was copied to the other drive{stayed}. {why}");
        outcome.failed.push(Problem { path, why });
    }
    !recycled.gone.is_empty()
}

/// Whether all of it was copied, apart from links.
fn copy(from: &Path, to: &Path, progress: &Progress, outcome: &mut Outcome) -> bool {
    let mut fail = |error: &io::Error| {
        outcome.failed.push(Problem::new(from, says(error)));
        false
    };
    let kind = match fence::check(to).and_then(|()| fs::symlink_metadata(from)) {
        Ok(data) => data.file_type(),
        Err(error) => return fail(&error),
    };
    if kind.is_symlink() {
        outcome.links += 1;
        return true;
    }
    if !kind.is_dir() {
        return match copy_file(from, to, progress) {
            Ok(()) => {
                progress.files.fetch_add(1, Relaxed);
                true
            }
            Err(_) if progress.is_stopped() => {
                outcome.is_stopped = true;
                false
            }
            Err(error) => fail(&error),
        };
    }
    let entries = match fs::read_dir(from).and_then(|entries| fs::create_dir(to).map(|()| entries)) {
        Ok(entries) => entries,
        Err(error) => return fail(&error),
    };
    let mut is_whole = true;
    for entry in entries {
        if progress.is_stopped() {
            outcome.is_stopped = true;
            return false;
        }
        is_whole &= match entry {
            Ok(entry) => copy(&entry.path(), &to.join(entry.file_name()), progress, outcome),
            Err(error) => {
                outcome.failed.push(Problem::new(from, says(&error)));
                false
            }
        };
    }
    is_whole
}

#[derive(Debug, Default)]
pub struct Recycled {
    pub gone: Vec<PathBuf>,
    pub failed: Vec<Problem>,
    /// Those of them that stay because of the bin, and not because of another program.
    pub refused: Vec<PathBuf>,
}

/// Put these into the Recycle Bin. What that may not keep, or is in use, stays where it is:
/// nothing is ever deleted for good.
pub fn recycle(paths: &[PathBuf]) -> Recycled {
    let (mut recycled, mut paths) = (Recycled::default(), outermost(paths.to_vec()));
    // The folder it is in must not have been replaced by a link.
    paths.retain(|path| {
        let folder = path.parent().unwrap_or(path);
        let is_same = fs::canonicalize(folder).is_ok_and(|resolved| resolved == folder);
        if !is_same {
            recycled.failed.push(Problem::new(path, "It is not there any more."));
        }
        is_same
    });
    // As in the File Explorer. A bin that nobody empties would soon take nothing any more.
    let done = recycle_all(&paths, Older::MayGo);
    for (path, done) in paths.into_iter().zip(done) {
        let stays = is_there(&path);
        let is_refused = matches!(done, Err(Kept::NoBin | Kept::NoRoom | Kept::TooLarge { .. } | Kept::TooLong));
        let why = match done {
            Ok(()) => None,
            // Someone else was faster.
            Err(Kept::Io(_)) if !stays => None,
            Err(Kept::Io(error)) => Some(says(&error)),
            Err(why) => Some(why.to_string()),
        };
        if let Some(why) = why {
            let why = if stays { format!("It was left alone. {why}") } else { why };
            recycled.failed.push(Problem::new(&path, why));
        }
        if !stays {
            recycled.gone.push(path);
        } else if is_refused {
            recycled.refused.push(path);
        }
    }
    recycled
}

#[cfg(windows)]
pub fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// The paths are on different drives.
fn is_elsewhere(error: &io::Error) -> bool {
    error.kind() == ErrorKind::CrossesDevices
}

/// Fails if something has the name. A copy that is stopped leaves nothing behind.
#[cfg(windows)]
#[allow(unsafe_code)]
fn copy_file(from: &Path, to: &Path, progress: &Progress) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{COPY_FILE_FAIL_IF_EXISTS, CopyFileExW};
    let (from, to) = (wide(from), wide(to));
    // SAFETY: Both paths end in a zero, and they and the flag outlive the call. Windows
    // only reads the flag. There is no callback, so there is nothing to hand to it.
    let is_done = unsafe {
        let stop = progress.stop.as_ptr();
        CopyFileExW(from.as_ptr(), to.as_ptr(), None, std::ptr::null(), stop, COPY_FILE_FAIL_IF_EXISTS)
    };
    if is_done == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(not(windows))]
fn copy_file(from: &Path, to: &Path, _: &Progress) -> io::Result<()> {
    let mut new = File::options().write(true).create_new(true).open(to)?;
    io::copy(&mut File::open(from)?, &mut new)?;
    new.set_permissions(fs::metadata(from)?.permissions())
}

/// Show it in the file manager of the system, selected. The one that runs already does
/// this. No program is started in the folder.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn reveal(path: &Path) -> Result<(), String> {
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    if !is_there(path) {
        return Err("It is not there any more.".into());
    }
    let shown = wide(Path::new(&disk::shown(path)));
    // SAFETY: This thread is made for the call and starts COM once. The path ends in a
    // zero, and the list made of it is freed once, after its last use.
    let result = unsafe {
        let started = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let item = ILCreateFromPathW(shown.as_ptr());
        let result = if item.is_null() { -1 } else { SHOpenFolderAndSelectItems(item, 0, std::ptr::null(), 0) };
        ILFree(item);
        if started >= 0 {
            CoUninitialize();
        }
        result
    };
    if result >= 0 { Ok(()) } else { Err(format!("Windows answered with {result:#x}.")) }
}

#[cfg(not(windows))]
pub fn reveal(_: &Path) -> Result<(), String> {
    Err("Only Windows has it.".into())
}

/// Show a page in the browser of the user. Windows would start a program just as well, so
/// this takes nothing else than an address of the web.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn browse(address: &str) -> Result<(), String> {
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    if !address.starts_with("https://") {
        return Err("That is no address of the web.".into());
    }
    let (open, address) = (wide(Path::new("open")), wide(Path::new(address)));
    // SAFETY: This thread is made for the call and starts COM once. Both texts end in a
    // zero and live for as long as the call, and the others may be null.
    let result = unsafe {
        let started = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let (window, none) = (std::ptr::null_mut(), std::ptr::null());
        let result = ShellExecuteW(window, open.as_ptr(), address.as_ptr(), none, none, SW_SHOWNORMAL);
        if started >= 0 {
            CoUninitialize();
        }
        result as usize
    };
    // Everything above this means that it worked.
    if result > 32 { Ok(()) } else { Err(format!("Windows answered with {result}.")) }
}

#[cfg(not(windows))]
pub fn browse(_: &str) -> Result<(), String> {
    Err("Only Windows has it.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// "one/a.txt", "one/deep/b.txt" and an empty "two".
    fn folder() -> (TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        fs::create_dir_all(root.join("one/deep")).unwrap();
        fs::create_dir(root.join("two")).unwrap();
        fs::write(root.join("one/a.txt"), "a").unwrap();
        fs::write(root.join("one/deep/b.txt"), "b").unwrap();
        (folder, root)
    }

    fn at(root: &Path, path: &str) -> PathBuf {
        path.split('/').fold(root.to_owned(), |path, part| path.join(part))
    }

    fn bring(root: &Path, sources: &[&str], folder: &str, how: How) -> (Plan, Outcome) {
        let sources: Vec<_> = sources.iter().map(|path| at(root, path)).collect();
        let plan = plan(&sources, root, &at(root, folder), how).unwrap();
        let outcome = carry_out(&plan, &Progress::default());
        (plan, outcome)
    }

    fn text(root: &Path, path: &str) -> String {
        fs::read_to_string(at(root, path)).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    fn lock(path: &Path) -> File {
        use std::os::windows::fs::OpenOptionsExt;
        File::options().read(true).share_mode(0).open(path).unwrap()
    }

    #[test]
    fn names_that_windows_cannot_keep_are_refused() {
        for name in
            ["", "  ", ".", "..", "a/b", "a\\b", "a:b", "a?", "a\tb", "a ", "a.", "CON", "nul.txt", "com1", "Lpt9.x"]
        {
            assert!(problem_with(name).is_some(), "{name:?}");
        }
        for name in
            [".env", ".gitignore", "a b", " a", "é ✓.txt", "console", "com10", "com", "a..b", "x".repeat(255).as_str()]
        {
            assert_eq!(problem_with(name), None, "{name:?}");
        }
        assert!(problem_with(&"x".repeat(256)).is_some());
    }

    #[test]
    fn making_never_replaces() {
        let (_folder, root) = folder();
        assert_eq!(make(&root, &root.join("one"), ".env", Kind::File), Ok(root.join("one").join(".env")));
        assert!(make(&root, &root.join("two"), "new", Kind::Folder).unwrap().is_dir());
        for (name, kind) in
            [("a.txt", Kind::File), ("A.TXT", Kind::Folder), ("deep", Kind::File), ("deep", Kind::Folder)]
        {
            assert!(make(&root, &root.join("one"), name, kind).unwrap_err().contains("already"), "{name} {kind:?}");
        }
        assert_eq!(text(&root, "one/a.txt"), "a");
        assert!(make(&root, &root.join("three"), "a", Kind::File).is_err());
    }

    #[test]
    fn a_rename_can_change_only_the_letters_and_never_replaces() {
        let (_folder, root) = folder();
        let names = |folder: &str| -> Vec<String> {
            disk::list(&at(&root, folder)).unwrap().into_iter().map(|entry| entry.name).collect()
        };
        assert_eq!(rename(&root, &at(&root, "one/a.txt"), "A.txt"), Ok(at(&root, "one/A.txt")));
        assert_eq!(rename(&root, &at(&root, "one/deep"), "Deep"), Ok(at(&root, "one/Deep")));
        assert_eq!(names("one"), ["Deep", "A.txt"]);
        fs::write(root.join("one/b.txt"), "b").unwrap();
        assert!(rename(&root, &at(&root, "one/b.txt"), "a.txt").unwrap_err().contains("already"));
        assert!(rename(&root, &at(&root, "one/b.txt"), "deep").unwrap_err().contains("already"));
        assert_eq!((text(&root, "one/A.txt"), text(&root, "one/b.txt")), ("a".into(), "b".into()));
        assert!(rename(&root, &at(&root, "one/gone"), "x").unwrap_err().contains("not there"));
        assert!(rename(&root, &root, "x").is_err());
        let held = lock(&at(&root, "one/b.txt"));
        assert!(rename(&root, &at(&root, "one/b.txt"), "c.txt").unwrap_err().contains("in use"));
        assert!(rename(&root, &at(&root, "one"), "c").is_err());
        drop(held);
        assert!(rename(&root, &at(&root, "one/b.txt"), "c.txt").is_ok());
    }

    #[test]
    fn a_folder_moves_with_all_that_is_in_it() {
        let (_folder, root) = folder();
        // What is inside of another one comes along with it.
        let (plan, outcome) = bring(&root, &["one", "one/a.txt", "one/deep/b.txt", "one"], "two", How::Move);
        assert_eq!((plan.steps.len(), outcome.done.len(), outcome.failed.len()), (1, 1, 0));
        assert_eq!((text(&root, "two/one/a.txt"), text(&root, "two/one/deep/b.txt")), ("a".into(), "b".into()));
        assert!(!root.join("one").exists());
    }

    #[test]
    fn nothing_goes_into_itself_or_to_where_it_is() {
        let (_folder, root) = folder();
        for (source, target) in [("one", "one"), ("one", "one/deep")] {
            for how in [How::Copy, How::Move] {
                let (plan, outcome) = bring(&root, &[source], target, how);
                assert_eq!((plan.steps.len(), outcome.done.len(), outcome.failed.len()), (0, 0, 1), "{target} {how:?}");
            }
        }
        let (plan, outcome) = bring(&root, &["one"], "", How::Move);
        assert_eq!((plan.steps.len(), outcome.failed.len()), (0, 0));
        assert_eq!(text(&root, "one/deep/b.txt"), "b");
    }

    #[test]
    fn a_copy_beside_the_original_gets_its_own_name() {
        let (_folder, root) = folder();
        fs::write(root.join("one/.env"), "e").unwrap();
        fs::create_dir(root.join("one/v1.2")).unwrap();
        for _ in 0..2 {
            bring(&root, &["one/a.txt", "one/.env", "one/v1.2"], "one", How::Copy);
        }
        for name in ["a copy.txt", "a copy 2.txt", ".env copy", ".env copy 2", "v1.2 copy", "v1.2 copy 2"] {
            assert!(root.join("one").join(name).exists(), "{name}");
        }
    }

    #[test]
    fn a_name_that_is_taken_is_never_replaced() {
        let (_folder, root) = folder();
        fs::write(root.join("two/A.txt"), "other").unwrap();
        fs::create_dir(root.join("three")).unwrap();
        fs::write(root.join("three/a.txt"), "third").unwrap();
        for how in [How::Copy, How::Move] {
            let (plan, outcome) = bring(&root, &["one/a.txt"], "two", how);
            assert_eq!((plan.taken.len(), outcome.done.len()), (1, 0));
        }
        // Two of one name from different folders cannot both have it either.
        fs::create_dir(root.join("four")).unwrap();
        let sources = [at(&root, "one/a.txt"), at(&root, "three/a.txt")];
        let both = plan(&sources, &root, &root.join("four"), How::Copy).unwrap();
        assert_eq!((both.steps.len(), both.taken.len()), (1, 1));
        assert_eq!(carry_out(&both.keep_both(), &Progress::default()).done.len(), 2);
        assert_eq!((text(&root, "four/a.txt"), text(&root, "four/a copy.txt")), ("a".into(), "third".into()));

        let both = plan(&sources, &root, &root.join("two"), How::Move).unwrap().keep_both();
        // Someone else can be faster after the plan was made.
        fs::write(root.join("two/a copy.txt"), "faster").unwrap();
        let outcome = carry_out(&both, &Progress::default());
        assert_eq!((outcome.done.len(), outcome.failed.len()), (1, 1));
        assert_eq!((text(&root, "two/A.txt"), text(&root, "two/a copy.txt")), ("other".into(), "faster".into()));
        assert_eq!((text(&root, "one/a.txt"), text(&root, "two/a copy 2.txt")), ("a".into(), "third".into()));
    }

    #[test]
    fn a_copy_that_fails_says_what_is_missing() {
        let (_folder, root) = folder();
        let held = lock(&at(&root, "one/a.txt"));
        let (_, outcome) = bring(&root, &["one"], "two", How::Copy);
        assert!(outcome.done.is_empty());
        assert_eq!(
            outcome.failed.iter().map(|problem| problem.path.clone()).collect::<Vec<_>>(),
            [at(&root, "one/a.txt")]
        );
        assert_eq!(text(&root, "two/one/deep/b.txt"), "b");
        let (_, outcome) = bring(&root, &["one/a.txt", "one/deep"], "two", How::Move);
        assert_eq!((outcome.done.len(), outcome.failed.len()), (1, 1), "the other one moved");
        drop(held);
        assert_eq!(text(&root, "one/a.txt"), "a");
    }

    #[test]
    fn a_stopped_copy_keeps_the_originals() {
        let (_folder, root) = folder();
        let plan = plan(&[root.join("one")], &root, &root.join("two"), How::Copy).unwrap();
        let progress = Progress::default();
        progress.stop();
        let outcome = carry_out(&plan, &progress);
        assert!(outcome.is_stopped && outcome.done.is_empty());
        assert!(copy_file(&at(&root, "one/a.txt"), &at(&root, "two/a.txt"), &progress).is_err());
        assert!(!root.join("two/a.txt").exists());
        assert_eq!(text(&root, "one/a.txt"), "a");
    }

    #[test]
    fn to_another_drive_it_is_copied_and_then_recycled() {
        let (_folder, root) = folder();
        let step = Step { from: root.join("one"), to: root.join("two").join("one") };
        let mut outcome = Outcome::default();
        let held = lock(&at(&root, "one/a.txt"));
        assert!(!move_across(&step, &Progress::default(), &mut outcome));
        assert_eq!(outcome.failed.len(), 2, "the file, and the folder that stays for it");
        drop(held);
        assert_eq!(text(&root, "one/deep/b.txt"), "b");
        fs::remove_dir_all(&step.to).unwrap();
        assert!(move_across(&step, &Progress::default(), &mut Outcome::default()));
        assert_eq!(text(&root, "two/one/deep/b.txt"), "b");
        assert!(!step.from.exists());
        assert!(is_elsewhere(&io::Error::from_raw_os_error(17)));
    }

    #[test]
    fn what_the_bin_does_not_take_stays_and_says_why() {
        let (_folder, root) = folder();
        let held = lock(&at(&root, "one/deep/b.txt"));
        let recycled = recycle(&[at(&root, "one/deep/b.txt"), at(&root, "one/a.txt"), at(&root, "one/gone")]);
        assert_eq!(recycled.gone, [at(&root, "one/a.txt"), at(&root, "one/gone")]);
        let [Problem { path, why }] = &recycled.failed[..] else { panic!("{recycled:?}") };
        assert!(*path == at(&root, "one/deep/b.txt") && why.contains("left alone") && why.contains("in use"), "{why}");
        assert!(recycled.refused.is_empty(), "the bin would have taken it");
        drop(held);
        // What is in another one goes with it.
        let recycled = recycle(&[root.join("one").join("deep"), at(&root, "one/deep/b.txt")]);
        assert_eq!((recycled.gone, recycled.failed), (vec![root.join("one").join("deep")], vec![]));
        fs::write(fence::bin(&root.join("one")).unwrap().join("refuses"), "").unwrap();
        let recycled = recycle(&[root.join("one"), root.join("two")]);
        assert_eq!((recycled.gone.len(), recycled.failed.len()), (0, 2));
        assert_eq!(recycled.refused, [root.join("one"), root.join("two")]);
        assert!(root.join("one").exists() && root.join("two").exists());
    }

    // The tests would use the Recycle Bin of whoever runs them.
    const _: () = assert!(fence::IS_ON, "tests need xvc-base with its feature `disposable`");

    #[test]
    fn no_test_changes_what_belongs_to_the_user() {
        // This comes first, and it only asks. So nothing is changed even if it fails.
        for own in ["USERPROFILE", "LOCALAPPDATA"] {
            let own = PathBuf::from(std::env::var_os(own).unwrap());
            assert!(fence::check(&own.join("x.txt")).is_err(), "there is no fence");
        }
        // Tests may write to all of the folder for temporary files, and even this program can
        // be in there. So it runs this test again with a smaller fence around "one", and then
        // "two" is a place outside that is thrown away as well.
        const SMALLER: &str = "XVIBECODE_SMALLER_FENCE";
        if std::env::var_os(SMALLER).is_none() {
            let (_folder, root) = folder();
            let mut again = std::process::Command::new(std::env::current_exe().unwrap());
            again.args(["--exact", "files::tests::no_test_changes_what_belongs_to_the_user"]);
            let said = String::from_utf8(again.env(SMALLER, root.join("one")).output().unwrap().stdout).unwrap();
            return assert!(said.contains("1 passed"), "{said}");
        }
        fence::start(SMALLER, "recycled").unwrap();
        let root = fence::root().unwrap();
        let outside = root.with_file_name("two");
        fs::write(outside.join("theirs.txt"), "theirs").unwrap();
        assert!(make(&outside, &outside, "new", Kind::Folder).is_err());
        assert!(rename(&outside, &outside.join("theirs.txt"), "new.txt").is_err());
        for how in [How::Copy, How::Move] {
            let plan = plan(&[root.join("a.txt")], &outside, &outside, how).unwrap();
            assert_eq!(carry_out(&plan, &Progress::default()).failed.len(), 1);
        }
        let recycled = recycle(&[outside.join("theirs.txt"), root.join("a.txt")]);
        assert_eq!((recycled.gone.len(), recycled.failed.len()), (1, 1));
        assert_eq!(disk::list(&outside).unwrap().len(), 1);
        let bin = fence::bin(&root.join("a.txt")).unwrap();
        assert!(bin.starts_with(&root) && bin.join("0").join("a.txt").exists());
    }

    #[test]
    fn a_junction_is_never_followed() {
        let (_folder, root) = folder();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("kept.txt"), "kept").unwrap();
        let link = root.join("one").join("link");
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([disk::shown(&link), outside.path().display().to_string()])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        assert!(make(&root, &link, "x", Kind::File).unwrap_err().contains("another place"));
        assert!(plan(&[at(&root, "one/a.txt")], &root, &link, How::Move).is_err());
        let (_, outcome) = bring(&root, &["one"], "two", How::Copy);
        assert_eq!((outcome.links, outcome.done.len(), outcome.failed.len()), (1, 1, 0));
        assert!(!root.join("two/one/link").exists());
        let (_, outcome) = bring(&root, &["one/link"], "two", How::Copy);
        assert_eq!((outcome.done.len(), outcome.failed.len()), (0, 1));
        // It is moved and recycled itself.
        let (_, outcome) = bring(&root, &["one/link"], "two", How::Move);
        assert_eq!(outcome.done.len(), 1);
        assert_eq!(recycle(&[root.join("two").join("link")]).gone.len(), 1);
        assert_eq!(fs::read_to_string(outside.path().join("kept.txt")).unwrap(), "kept");
    }
}
