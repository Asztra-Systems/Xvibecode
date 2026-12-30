//! Builds for tests stay in a folder of their own, whatever is asked of them.
//!
//! With the feature `disposable`, everything here that makes, writes, moves or deletes a file asks the fence first, and
//! what is deleted goes to a stand-in for the Recycle Bin. So such a build knows neither the files of whoever runs it
//! nor their Recycle Bin. A program asks about what it writes by itself. An ordinary build has no fence.

use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::{env, fs};

use crate::{Kept, move_without_replacing};

pub const IS_ON: bool = cfg!(any(test, feature = "disposable"));

struct Named {
    root: PathBuf,
    bin: PathBuf,
}

static NAMED: OnceLock<Named> = OnceLock::new();

/// Every program calls this before anything else, and ends with what it says if it fails. A build for tests has to be
/// told its folder by the variable of the environment with this name. `bin` is what stands in for the Recycle Bin in
/// there. An ordinary build looks at neither.
pub fn start(variable: &str, bin: &str) -> Result<(), String> {
    if !IS_ON {
        return Ok(());
    }
    let named = Named::by(variable, env::var_os(variable), bin)?;
    NAMED.set(named).map_err(|_| "The folder for tests has been named already.".into())
}

impl Named {
    fn by(variable: &str, folder: Option<OsString>, bin: &str) -> Result<Self, String> {
        let folder = folder.filter(|folder| !folder.is_empty()).ok_or_else(|| {
            format!("This build is for automated tests. Set {variable} to a folder that may be thrown away.")
        })?;
        let root = fs::canonicalize(folder)
            .map_err(|error| format!("The folder that {variable} names cannot be used. {error}"))?;
        Ok(Self { bin: root.join(bin), root })
    }
}

/// The folder that a build for tests stays in. Tests in the narrow sense start no program, so nobody names one, and
/// they have the folder for temporary files.
pub fn root() -> io::Result<PathBuf> {
    NAMED.get().map_or_else(|| fs::canonicalize(env::temp_dir()), |named| Ok(named.root.clone()))
}

/// An error if a build for tests must not touch this. Links are followed, so none leads out.
pub fn check(path: &Path) -> io::Result<()> {
    if IS_ON { check_in(&root()?, path) } else { Ok(()) }
}

fn check_in(root: &Path, path: &Path) -> io::Result<()> {
    let whole = std::path::absolute(path)?;
    // What is not there yet is where the folder is that will hold it. A link that leads nowhere is there.
    let nearest = whole.ancestors().find(|part| fs::symlink_metadata(part).is_ok());
    if nearest.is_some_and(|part| fs::canonicalize(part).is_ok_and(|real| real.starts_with(root))) {
        return Ok(());
    }
    let why = format!("This build is for tests and leaves {} alone.", path.display());
    Err(io::Error::new(ErrorKind::PermissionDenied, why))
}

/// What stands in for the Recycle Bin when this is deleted. A file `refuses` in it makes it one that takes nothing.
/// Tests run beside each other, so where no folder was named, each has one in its own folder for temporary files.
pub fn bin(path: &Path) -> io::Result<PathBuf> {
    if let Some(named) = NAMED.get() {
        return Ok(named.bin.clone());
    }
    let (root, folder) = (root()?, fs::canonicalize(path.parent().unwrap_or(path))?);
    let own = folder.strip_prefix(&root).ok().and_then(|below| below.iter().next());
    Ok(own.map_or(root.clone(), |own| root.join(own)).join("recycled"))
}

pub(crate) fn recycle(path: &Path) -> Result<(), Kept> {
    check(path).map_err(Kept::Io)?;
    let bin = bin(path).map_err(Kept::Io)?;
    if bin.join("refuses").exists() {
        return Err(Kept::NoBin);
    }
    let place = free_place(&bin).map_err(Kept::Io)?;
    let moved = move_without_replacing(path, &place.join(path.file_name().unwrap_or_default()));
    moved.map_err(|error| match error.raw_os_error() {
        Some(5 | 32 | 33) => Kept::InUse,
        _ => Kept::Io(error),
    })
}

/// A new folder in the bin, as it can have several things of one name.
fn free_place(bin: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(bin)?;
    let mut number = 0;
    loop {
        let place = bin.join(number.to_string());
        match fs::create_dir(&place) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
            made => return made.map(|()| place),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Expected, Older, WriteError, create_file, replace_file};

    #[test]
    fn nothing_outside_the_folder_of_the_test_is_touched() {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap().join("root");
        fs::create_dir_all(root.join("a")).unwrap();
        for inside in ["", "a", "a/new.txt", "new/folder/new.txt"] {
            assert!(check_in(&root, &root.join(inside)).is_ok(), "{inside}");
        }
        for outside in ["..", "../root-2", "a/../../x.txt"] {
            assert!(check_in(&root, &folder.path().join("root").join(outside)).is_err(), "{outside}");
        }
        // Whatever the test itself may use, this is not it.
        for own in ["USERPROFILE", "LOCALAPPDATA", "HOME"] {
            if let Some(own) = env::var_os(own) {
                assert!(check(Path::new(&own)).is_err() && check(&Path::new(&own).join("Documents/x")).is_err());
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn no_link_leads_out_even_if_nothing_is_there() {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap().join("root");
        let (link, target) = (root.join("link"), folder.path().join("target"));
        fs::create_dir_all(&root).unwrap();
        fs::create_dir(&target).unwrap();
        let plain = folder.path().join("root").join("link");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(plain).arg(&target).output();
        assert!(made.unwrap().status.success());
        assert!(check_in(&root, &link.join("x.txt")).is_err());
        fs::remove_dir(&target).unwrap();
        assert!(check_in(&root, &link.join("x.txt")).is_err());
    }

    #[test]
    fn everything_that_changes_a_file_asks_first() {
        // Tests may write to all of the folder for temporary files, and even this program can be in there. So it runs
        // this test again with a smaller fence, and then there is a place outside that is thrown away as well.
        const SMALLER: &str = "XVC_BASE_SMALLER_FENCE";
        if env::var_os(SMALLER).is_none() {
            let folder = tempfile::tempdir().unwrap();
            let [inside, outside] = ["inside", "outside"].map(|name| folder.path().join(name));
            fs::create_dir(&inside).and_then(|()| fs::create_dir(outside)).unwrap();
            let mut again = std::process::Command::new(env::current_exe().unwrap());
            again.args(["--exact", "fence::tests::everything_that_changes_a_file_asks_first"]).env(SMALLER, inside);
            let said = String::from_utf8(again.output().unwrap().stdout).unwrap();
            return assert!(said.contains("1 passed"), "{said}");
        }
        start(SMALLER, "bin").unwrap();
        let inside = root().unwrap();
        let outside = inside.with_file_name("outside");
        let (own, theirs) = (inside.join("own.txt"), outside.join("theirs.txt"));
        fs::write(&own, "own").unwrap();
        fs::write(&theirs, "theirs").unwrap();
        let is_refused = |error: &io::Error| error.kind() == ErrorKind::PermissionDenied;
        let text = || [&b"new"[..]].into_iter();
        let said = replace_file(&theirs, text(), Expected::Anything);
        assert!(matches!(&said, Err(WriteError::Io(error)) if is_refused(error)), "{said:?}");
        assert!(is_refused(&create_file(&outside.join("new.txt"), text()).unwrap_err()));
        assert!(is_refused(&move_without_replacing(&own, &outside.join("new.txt")).unwrap_err()));
        assert!(is_refused(&move_without_replacing(&theirs, &inside.join("new.txt")).unwrap_err()));
        let said = crate::recycle(&theirs, Older::Stay);
        assert!(matches!(&said, Err(Kept::Io(error)) if is_refused(error)), "{said:?}");
        assert_eq!((fs::read(&own).unwrap(), fs::read(&theirs).unwrap()), (b"own".to_vec(), b"theirs".to_vec()));
        assert_eq!(fs::read_dir(outside).unwrap().count(), 1);
    }

    #[test]
    fn what_is_deleted_goes_to_the_stand_in() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("deep").join("a.txt");
        fs::create_dir(path.parent().unwrap()).unwrap();
        for text in ["one", "two"] {
            fs::write(&path, text).unwrap();
            crate::recycle(&path, Older::Stay).unwrap();
            assert!(!path.exists());
        }
        let bin = bin(&path).unwrap();
        assert_eq!(bin, fs::canonicalize(folder.path()).unwrap().join("recycled"));
        assert_eq!(["0", "1"].map(|place| fs::read(bin.join(place).join("a.txt")).unwrap()), [b"one", b"two"]);
        fs::write(&path, "three").unwrap();
        fs::write(bin.join("refuses"), "").unwrap();
        assert!(matches!(crate::recycle(&path, Older::Stay), Err(Kept::NoBin)));
        assert_eq!(fs::read(&path).unwrap(), b"three");
    }

    #[test]
    fn a_program_for_tests_needs_a_folder_and_says_which_variable_names_it() {
        let folder = tempfile::tempdir().unwrap();
        for wrong in [None, Some(OsString::new()), Some(folder.path().join("gone").into())] {
            let said = Named::by("SOME_TEST_ROOT", wrong, "bin").err().unwrap();
            assert!(said.contains("SOME_TEST_ROOT"), "{said}");
        }
        let named = Named::by("SOME_TEST_ROOT", Some(folder.path().into()), "bin").ok().unwrap();
        assert_eq!(named.root, fs::canonicalize(folder.path()).unwrap());
        assert_eq!(named.bin, named.root.join("bin"));
    }
}
