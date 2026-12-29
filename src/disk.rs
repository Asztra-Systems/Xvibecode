//! Everything that reads or writes the user's folders. Nothing here knows about
//! the window, and all of it may block, so it runs away from the UI thread.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};

use floem::views::editor::core::xi_rope::Rope;

const BOM: &[u8] = b"\xEF\xBB\xBF";
/// The editor is slow with larger files, so they are declined.
const LARGEST: u64 = 16 * 1024 * 1024;
/// How many names a save tries for its draft.
const DRAFTS: u32 = 100;
/// As much of a file as is written or compared at once.
const PIECE: usize = 64 * 1024;

/// The text of a file, and whether a byte order mark comes before it. Together
/// they are every byte of the file, so they also tell one version of it from
/// another.
#[derive(Clone, Debug)]
pub struct Contents {
    pub text: Rope,
    pub bom: bool,
}

impl PartialEq for Contents {
    fn eq(&self, other: &Self) -> bool {
        self.bom == other.bom && same_text(&self.text, &other.text)
    }
}

impl Eq for Contents {}

/// Whether two texts are the same, whatever pieces they are in. This is asked after every
/// edit, so nothing is copied.
pub fn same_text(one: &Rope, other: &Rope) -> bool {
    if one.len() != other.len() {
        return false;
    }
    let (mut ones, mut others) = (one.iter_chunks(..), other.iter_chunks(..));
    let (mut left, mut right): (&[u8], &[u8]) = (&[], &[]);
    loop {
        if left.is_empty() {
            let Some(next) = ones.next() else { return true };
            left = next.as_bytes();
        } else if right.is_empty() {
            let Some(next) = others.next() else { return false };
            right = next.as_bytes();
        } else {
            let both = left.len().min(right.len());
            // What was not edited is the same piece in both.
            if left.as_ptr() != right.as_ptr() && left[..both] != right[..both] {
                return false;
            }
            (left, right) = (&left[both..], &right[both..]);
        }
    }
}

impl Contents {
    /// What is in the file, piece by piece.
    fn pieces(&self) -> impl Iterator<Item = &[u8]> {
        let mark: &[u8] = if self.bom { BOM } else { &[] };
        std::iter::once(mark).chain(self.text.iter_chunks(..).map(str::as_bytes))
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.pieces().collect::<Vec<_>>().concat()
    }

    /// Whether this is all that comes from there.
    fn is_all_of(&self, mut from: impl BufRead) -> io::Result<bool> {
        for mut piece in self.pieces() {
            while !piece.is_empty() {
                let found = from.fill_buf()?;
                let both = found.len().min(piece.len());
                if both == 0 || found[..both] != piece[..both] {
                    return Ok(false);
                }
                from.consume(both);
                piece = &piece[both..];
            }
        }
        Ok(from.fill_buf()?.is_empty())
    }

    /// The encoding and the first line ending, in a few words.
    pub fn format(&self) -> String {
        let bom = if self.bom { " with BOM" } else { "" };
        let mut before = 0;
        let end = self.text.iter_chunks(..).find_map(|chunk| {
            let end = chunk.find('\n').map(|at| before + at);
            before += chunk.len();
            end
        });
        let ending = match end {
            Some(end) if end > 0 && self.text.byte_at(end - 1) == b'\r' => " · CRLF",
            Some(_) => " · LF",
            None => "",
        };
        format!("UTF-8{bom}{ending}")
    }
}

/// Why a file could not be read or saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Something else wrote the file since it was last read or saved here.
    Changed,
    /// The file is no longer where it was.
    Missing,
    Failed(String),
}

impl From<io::Error> for Trouble {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            ErrorKind::NotFound => Self::Missing,
            _ => Self::Failed(error.to_string()),
        }
    }
}

pub fn load(path: &Path) -> Result<Contents, Trouble> {
    let refuse = |why: &str| Err(Trouble::Failed(why.to_owned()));
    if fs::metadata(path)?.len() > LARGEST {
        return refuse("It is larger than 16 MB.");
    }
    let bytes = fs::read(path)?;
    let bom = bytes.starts_with(BOM);
    let body = if bom { &bytes[BOM.len()..] } else { &bytes[..] };
    if body.contains(&0) {
        return refuse("It is a binary file, or text in an encoding other than UTF-8.");
    }
    let Ok(text) = str::from_utf8(body) else {
        return refuse("It is not UTF-8 text.");
    };
    // The editor turns these into another line ending as it loads them.
    if text.bytes().zip(text.bytes().skip(1).chain([0])).any(|pair| pair.0 == b'\r' && pair.1 != b'\n') {
        return refuse("It has carriage returns without line feeds, which the editor would change.");
    }
    Ok(Contents { text: Rope::from(text), bom })
}

/// Replace a file that still is as `expected`. The new version is written beside
/// it and renamed over it, so a reader finds the old file or the new one.
pub fn save(path: &Path, new: &Contents, expected: &Contents) -> Result<(), Trouble> {
    check_unchanged(path, expected)?;
    // Renaming can replace a file that may not be written. Opening it cannot.
    File::options().write(true).open(path)?;
    write_beside(path, new, true, || check_unchanged(path, expected))
}

/// Write to a path the user chose in the save dialog, which has asked about
/// replacing a file that is there. `original` keeps what it has on disk.
pub fn save_copy(target: &Path, contents: &Contents, original: &Path) -> Result<(), Trouble> {
    if fs::canonicalize(target).is_ok_and(|target| target == original) {
        return Err(Trouble::Failed("Choose another name. The copy cannot replace the file it is for.".into()));
    }
    write_beside(target, contents, false, || Ok(()))
}

fn check_unchanged(path: &Path, expected: &Contents) -> Result<(), Trouble> {
    let length: usize = expected.pieces().map(<[u8]>::len).sum();
    let same = fs::metadata(path)?.len() == length as u64
        && expected.is_all_of(BufReader::with_capacity(PIECE, File::open(path)?))?;
    if same { Ok(()) } else { Err(Trouble::Changed) }
}

/// With `is_there` it only ever takes the place of a file. One that was moved away
/// meanwhile must not appear again where it was.
fn write_beside(
    path: &Path,
    new: &Contents,
    is_there: bool,
    ready: impl Fn() -> Result<(), Trouble>,
) -> Result<(), Trouble> {
    // From here on the draft is ours. Without one there is nothing to clean up.
    let (draft, file) = create_draft(path)?;
    let mut is_replacing = false;
    let write = || {
        let mut to = BufWriter::with_capacity(PIECE, file);
        new.pieces().try_for_each(|piece| to.write_all(piece))?;
        let file = to.into_inner().map_err(io::IntoInnerError::into_error)?;
        file.sync_all()?;
        drop(file);
        ready()?;
        is_replacing = is_there || path.exists();
        if is_replacing {
            replace(path, &draft)?
        } else {
            fs::rename(&draft, path)?
        }
        Ok(())
    };
    let written = write();
    // Should Windows fail halfway, the draft is the only file there is. Where there was
    // nothing to replace, it did not begin.
    if written.is_err() && (!is_replacing || written == Err(Trouble::Missing) || path.exists()) {
        let _ = fs::remove_file(&draft);
    }
    written
}

/// A new file beside `path`. A name that is taken, by a save that is under way
/// or by anything else, is passed over and what has it stays as it is.
fn create_draft(path: &Path) -> io::Result<(PathBuf, File)> {
    for number in 0..DRAFTS {
        let draft = draft_path(path, number);
        match File::options().write(true).create_new(true).open(&draft) {
            // Windows denies access where a folder has the name.
            Err(error) if error.kind() == ErrorKind::AlreadyExists || fs::symlink_metadata(&draft).is_ok() => {}
            file => return Ok((draft, file?)),
        }
    }
    Err(io::Error::new(ErrorKind::AlreadyExists, "Too many files from unfinished saves are beside it."))
}

fn draft_path(path: &Path, number: u32) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.{}-{number}.saving", std::process::id()))
}

/// Put the draft in the place of a file, which keeps its permissions, attributes
/// and other streams. A rename would give it the permissions of its folder, and
/// so open a protected file to others.
#[cfg(windows)]
#[allow(unsafe_code)]
fn replace(path: &Path, draft: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null;
    let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (path, draft) = (wide(path), wide(draft));
    // SAFETY: Both paths end in a zero and outlive the call. The rest may be null.
    let is_done = unsafe {
        windows_sys::Win32::Storage::FileSystem::ReplaceFileW(path.as_ptr(), draft.as_ptr(), null(), 0, null(), null())
    };
    if is_done == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(not(windows))]
fn replace(path: &Path, draft: &Path) -> io::Result<()> {
    fs::set_permissions(draft, fs::metadata(path)?.permissions())?;
    fs::rename(draft, path)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Folder,
    File,
    /// A symbolic link or a junction. It is shown and not followed.
    Link,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub kind: Kind,
}

/// What one folder holds, folders first. Nothing below them is read.
pub fn list(folder: &Path) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(folder).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let kind = match entry.file_type() {
            Ok(kind) if kind.is_symlink() => Kind::Link,
            Ok(kind) if kind.is_dir() => Kind::Folder,
            _ => Kind::File,
        };
        if kind == Kind::Folder && entry.file_name() == ".git" {
            continue;
        }
        entries.push(Entry { path: entry.path(), name: entry.file_name().to_string_lossy().into_owned(), kind });
    }
    entries.sort_by_cached_key(|entry| (entry.kind != Kind::Folder, entry.name.to_lowercase(), entry.name.clone()));
    Ok(entries)
}

/// The one path of a folder, whichever way it was written or linked to.
pub fn resolve_folder(path: &Path) -> Result<PathBuf, String> {
    let problem = |why: &str| format!("{} cannot be opened. {why}", shown(path));
    let resolved = fs::canonicalize(path).map_err(|error| problem(&error.to_string()))?;
    if resolved.is_dir() { Ok(resolved) } else { Err(problem("It is not a folder.")) }
}

/// A resolved path as people write it. Windows resolves to `\\?\C:\…`.
pub fn shown(path: &Path) -> String {
    let path = path.display().to_string();
    match (path.strip_prefix(r"\\?\UNC\"), path.strip_prefix(r"\\?\")) {
        (Some(share), _) => format!(r"\\{share}"),
        (None, Some(local)) => local.to_owned(),
        _ => path,
    }
}

/// Where a path leads after `from`, which it is or is in, has become `to`.
pub fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let within = path.strip_prefix(from).ok()?;
    // Joining nothing would add a separator.
    Some(if within.as_os_str().is_empty() { to.to_owned() } else { to.join(within) })
}

pub fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| shown(path), |name| name.to_string_lossy().into_owned())
}

/// For each path, as much of the folders above it as tells it from the others
/// with its name. Nothing where the name is enough.
pub fn hints(paths: &[PathBuf]) -> Vec<String> {
    let parts: Vec<Vec<_>> = paths.iter().map(|path| path.components().rev().collect()).collect();
    let hint = |own: &Vec<_>| {
        let shared = |other: &Vec<_>| own.iter().zip(other).take_while(|(one, other)| one == other).count();
        let most = parts.iter().filter(|other| *other != own).map(shared).max().unwrap_or(0);
        shown(&own.iter().take(most + 1).skip(1).rev().collect::<PathBuf>())
    };
    parts.iter().map(|own| if own.is_empty() { String::new() } else { hint(own) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contents(text: &str, bom: bool) -> Contents {
        Contents { text: Rope::from(text), bom }
    }

    fn names(folder: &Path) -> Vec<String> {
        list(folder).unwrap().into_iter().map(|entry| entry.name).collect()
    }

    #[test]
    fn a_save_keeps_the_mark_and_the_line_endings() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("naïve file ✓.txt");
        fs::write(&path, "\u{FEFF}one\r\ntwo\nthree").unwrap();
        let old = load(&path).unwrap();
        assert_eq!(old, contents("one\r\ntwo\nthree", true));
        save(&path, &contents("ONE\r\ntwo\nthree", true), &old).unwrap();
        assert_eq!(fs::read(&path).unwrap(), "\u{FEFF}ONE\r\ntwo\nthree".as_bytes());
        assert_eq!(names(folder.path()), ["naïve file ✓.txt"], "no draft stays behind");
    }

    #[test]
    fn a_version_from_elsewhere_is_never_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.rs");
        fs::write(&path, "old").unwrap();
        let old = load(&path).unwrap();
        // As long as the old one, and with a mark, are the ones easily missed.
        for theirs in ["new", "\u{FEFF}old", "longer"] {
            fs::write(&path, theirs).unwrap();
            assert_eq!(save(&path, &contents("mine", false), &old), Err(Trouble::Changed));
            assert_eq!(fs::read_to_string(&path).unwrap(), theirs);
        }
        // So is the last letter of a file that is not read in one go.
        let long = "x".repeat(3 * PIECE);
        for (mine, theirs) in [(true, long.clone() + "a"), (false, long.clone() + "b"), (false, long.clone())] {
            fs::write(&path, &theirs).unwrap();
            let saved = save(&path, &contents("mine", false), &contents(&(long.clone() + "a"), false));
            assert_eq!((saved.is_ok(), fs::read_to_string(&path).unwrap() == theirs), (mine, !mine));
        }
        fs::remove_file(&path).unwrap();
        assert_eq!(save(&path, &contents("mine", false), &old), Err(Trouble::Missing));
        assert!(!path.exists());
    }

    #[test]
    fn a_text_is_the_same_in_any_pieces() {
        let line = "é a line like all the others ✓\r\n";
        let (text, half) = (line.repeat(301), line.len() * 150);
        let whole = Rope::from(&text);
        // What is put together from parts is cut at other places.
        let mut parts = Rope::from(&text[half..]);
        parts.edit(0..0, Rope::from(&text[..half]));
        assert!(same_text(&whole, &parts) && same_text(&whole, &Rope::from(&text)));
        for at in [3, half + 3, whole.len() - 1] {
            for (other, same) in [("?", false), (&text[at..at + 1], true)] {
                parts.edit(at..at + 1, other);
                assert_eq!((same_text(&whole, &parts), same_text(&parts, &whole)), (same, same), "at {at}");
            }
        }
        assert!(!same_text(&whole, &Rope::from(&text[..half])) && same_text(&Rope::from(""), &Rope::default()));
        assert_ne!(contents(&text, true), contents(&text, false));
    }

    #[test]
    fn a_change_during_the_save_is_caught_before_the_file_is_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.rs");
        fs::write(&path, "old").unwrap();
        let old = load(&path).unwrap();
        let result = write_beside(&path, &contents("mine", false), true, || {
            fs::write(&path, "theirs")?;
            check_unchanged(&path, &old)
        });
        assert_eq!(result, Err(Trouble::Changed));
        assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
        assert_eq!(names(folder.path()), ["a.rs"]);
    }

    #[test]
    fn a_file_with_the_name_of_a_draft_is_neither_used_nor_removed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.rs");
        fs::write(&path, "old").unwrap();
        let old = load(&path).unwrap();
        fs::write(draft_path(&path, 0), "someone else's").unwrap();
        fs::create_dir(draft_path(&path, 1)).unwrap();
        let before = names(folder.path());
        let untouched = || {
            assert_eq!(fs::read_to_string(draft_path(&path, 0)).unwrap(), "someone else's");
            assert_eq!(names(folder.path()), before);
        };

        // Neither by a save that fails after it wrote its own draft, nor by one that works.
        let refused = write_beside(&path, &contents("mine", false), true, || {
            assert_eq!(fs::read_to_string(draft_path(&path, 2)).unwrap(), "mine");
            Err(Trouble::Changed)
        });
        assert_eq!(refused, Err(Trouble::Changed));
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
        untouched();
        save(&path, &contents("mine", false), &old).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        untouched();
    }

    #[test]
    fn a_save_without_a_free_name_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.rs");
        fs::write(&path, "old").unwrap();
        for number in 0..DRAFTS {
            fs::write(draft_path(&path, number), number.to_string()).unwrap();
        }
        let result = save(&path, &contents("mine", false), &load(&path).unwrap());
        assert!(matches!(result, Err(Trouble::Failed(_))));
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
        for number in 0..DRAFTS {
            assert_eq!(fs::read_to_string(draft_path(&path, number)).unwrap(), number.to_string());
        }
        assert_eq!(names(folder.path()).len(), DRAFTS as usize + 1);
    }

    #[test]
    fn two_saves_at_once_keep_to_their_own_drafts() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.rs");
        fs::write(&path, "old").unwrap();
        // While the first one has its draft, another one fails and a third one works.
        write_beside(&path, &contents("first", false), true, || {
            let second = write_beside(&path, &contents("second", false), true, || Err(Trouble::Changed));
            assert_eq!(second, Err(Trouble::Changed));
            assert_eq!(fs::read_to_string(&path).unwrap(), "old");
            write_beside(&path, &contents("third", false), true, || Ok(()))?;
            assert_eq!(fs::read_to_string(&path).unwrap(), "third");
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "first");
        assert_eq!(names(folder.path()), ["a.rs"]);
    }

    #[test]
    fn a_save_that_fails_leaves_no_draft_where_there_is_no_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.rs");
        fs::write(&path, "old").unwrap();
        let old = load(&path).unwrap();
        let result = write_beside(&path, &contents("mine", false), true, || {
            fs::remove_file(&path)?;
            check_unchanged(&path, &old)
        });
        assert_eq!(result, Err(Trouble::Missing));
        assert_eq!(names(folder.path()), [""; 0]);
    }

    #[test]
    fn a_file_that_may_not_be_written_stays() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.rs");
        fs::write(&path, "old").unwrap();
        let old = load(&path).unwrap();
        let writable = fs::metadata(&path).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        fs::set_permissions(&path, read_only).unwrap();
        assert!(matches!(save(&path, &contents("mine", false), &old), Err(Trouble::Failed(_))));
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(names(folder.path()), ["a.rs"]);
        fs::set_permissions(&path, writable).unwrap();
        save(&path, &contents("mine", false), &old).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
    }

    #[test]
    fn a_copy_leaves_the_original_alone() {
        let folder = tempfile::tempdir().unwrap();
        let original = fs::canonicalize(folder.path()).unwrap().join("a.rs");
        fs::write(&original, "theirs").unwrap();
        let mine = contents("mine\r\n", true);
        assert!(matches!(save_copy(&folder.path().join("a.rs"), &mine, &original), Err(Trouble::Failed(_))));
        save_copy(&folder.path().join("b.rs"), &mine, &original).unwrap();
        assert_eq!(fs::read_to_string(&original).unwrap(), "theirs");
        assert_eq!(fs::read_to_string(folder.path().join("b.rs")).unwrap(), "\u{FEFF}mine\r\n");
    }

    #[test]
    fn what_cannot_be_edited_faithfully_is_declined() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file");
        for bytes in [&b"\x7FELF\0\0"[..], b"\xFF\xFEh\0i\0", b"caf\xE9", b"one\rtwo", b"end\r"] {
            fs::write(&path, bytes).unwrap();
            assert!(matches!(load(&path), Err(Trouble::Failed(_))), "{bytes:?}");
        }
        File::create(&path).unwrap().set_len(LARGEST + 1).unwrap();
        assert!(matches!(load(&path), Err(Trouble::Failed(_))));
        fs::write(&path, "").unwrap();
        assert_eq!(load(&path).unwrap(), contents("", false));
    }

    #[test]
    fn folders_come_first_and_the_git_folder_does_not_come_at_all() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["src", ".git", "Zed", "assets"] {
            fs::create_dir_all(folder.path().join(name).join("below")).unwrap();
        }
        for name in ["Makefile", ".gitignore", "b.rs", "A.rs"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        assert_eq!(names(folder.path()), ["assets", "src", "Zed", ".gitignore", "A.rs", "b.rs", "Makefile"]);
        assert!(list(&folder.path().join("gone")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn a_hidden_file_is_saved_and_stays_hidden() {
        use std::os::windows::fs::MetadataExt;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(".env.example");
        fs::write(&path, "old and longer").unwrap();
        assert!(std::process::Command::new("attrib").arg("+h").arg(&path).status().unwrap().success());
        let old = load(&path).unwrap();
        save(&path, &contents("new", false), &old).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(fs::metadata(&path).unwrap().file_attributes() & 2, 2);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_keeps_its_own_permissions() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("key.pem");
        fs::write(&path, "old").unwrap();
        let permissions = |change: &[&str]| {
            let output = std::process::Command::new("icacls").arg(&path).args(change).output().unwrap();
            assert!(output.status.success());
            output.stdout
        };
        // Nothing from the folder any more, and full access for whoever owns it.
        permissions(&["/inheritance:r", "/grant", "*S-1-3-4:F"]);
        let before = permissions(&[]);
        save(&path, &contents("new", false), &load(&path).unwrap()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(permissions(&[]), before);
        assert_eq!(names(folder.path()), ["key.pem"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_is_a_link_and_resolves_to_its_target() {
        let folder = tempfile::tempdir().unwrap();
        let (target, junction) = (folder.path().join("target"), folder.path().join("junction"));
        fs::create_dir(&target).unwrap();
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&junction).arg(&target).output();
        assert!(made.unwrap().status.success());
        let kinds: Vec<_> = list(folder.path()).unwrap().into_iter().map(|entry| (entry.name, entry.kind)).collect();
        assert_eq!(kinds, [("target".into(), Kind::Folder), ("junction".into(), Kind::Link)]);
        assert_eq!(resolve_folder(&junction).unwrap(), resolve_folder(&target).unwrap());
        assert_eq!(resolve_folder(&folder.path().join("TARGET")).unwrap(), resolve_folder(&target).unwrap());
    }

    #[test]
    fn a_path_is_shown_with_as_much_as_tells_it_apart() {
        let paths = ["left/app/src/main.rs", "right/app/src/main.rs", "right/app/src/lib.rs", "left/app", "right/app"];
        let paths = paths.map(|path| Path::new(path).components().collect::<PathBuf>());
        let expected = ["left/app/src", "right/app/src", "", "left", "right"];
        let native = |path: &str| path.replace('/', std::path::MAIN_SEPARATOR_STR);
        assert_eq!(hints(&paths), expected.map(native));
        assert_eq!(hints(&paths[..1]), [""]);
    }

    #[cfg(windows)]
    #[test]
    fn a_save_never_makes_a_file_that_was_moved_away() {
        let folder = tempfile::tempdir().unwrap();
        let (path, moved) = (folder.path().join("old.rs"), folder.path().join("new.rs"));
        fs::write(&path, "old").unwrap();
        // The last check saw it, and then it went.
        let result = write_beside(&path, &contents("mine", false), true, || Ok(fs::rename(&path, &moved)?));
        assert_eq!(result, Err(Trouble::Missing));
        assert_eq!(fs::read_to_string(&moved).unwrap(), "old");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1, "no draft either");
    }

    #[test]
    fn a_resolved_path_is_shown_as_people_write_it() {
        assert_eq!(shown(Path::new(r"\\?\C:\a\b")), r"C:\a\b");
        assert_eq!(shown(Path::new(r"\\?\UNC\host\share\a")), r"\\host\share\a");
        assert_eq!(hints(&[r"\\?\C:\app".into(), r"\\?\D:\app".into()]), [r"C:\", r"D:\"]);
    }
}
