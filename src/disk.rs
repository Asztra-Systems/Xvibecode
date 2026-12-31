//! Everything that reads or writes the user's folders. Nothing here knows about
//! the window, and all of it may block, so it runs away from the UI thread.

use std::fs;
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};

use floem::views::editor::core::rope::Rope;
use xvc_base::{Expected, WriteError, replace_file};

const BOM: &[u8] = b"\xEF\xBB\xBF";
/// The editor is slow with larger files, so they are declined.
const LARGEST: u64 = 16 * 1024 * 1024;
/// As much of a file as is compared at once.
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
    let pieces = |text| Rope::iter_chunks(text, ..).map(str::as_bytes);
    one.len() == other.len() && is_same(pieces(one), pieces(other))
}

/// The same for the pieces themselves.
pub fn is_same<'a>(mut ones: impl Iterator<Item = &'a [u8]>, mut others: impl Iterator<Item = &'a [u8]>) -> bool {
    let (mut left, mut right): (&[u8], &[u8]) = (&[], &[]);
    loop {
        if left.is_empty() {
            let Some(next) = ones.next() else { return right.is_empty() && others.all(<[u8]>::is_empty) };
            left = next;
        } else if right.is_empty() {
            let Some(next) = others.next() else { return false };
            right = next;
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
    pub fn pieces(&self) -> impl Iterator<Item = &[u8]> {
        let mark: &[u8] = if self.bom { BOM } else { &[] };
        std::iter::once(mark).chain(self.text.iter_chunks(..).map(str::as_bytes))
    }

    /// Nothing if it is not UTF-8.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let body = bytes.strip_prefix(BOM);
        Some(Self { text: Rope::from(str::from_utf8(body.unwrap_or(bytes)).ok()?), bom: body.is_some() })
    }

    /// Of no file that can be opened here, so it is never what is on disk.
    pub fn unknown(bom: bool) -> Self {
        Self { text: Rope::from("\0"), bom }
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

impl From<WriteError> for Trouble {
    fn from(error: WriteError) -> Self {
        match error {
            WriteError::Changed => Self::Changed,
            WriteError::Missing => Self::Missing,
            other => Self::Failed(other.to_string()),
        }
    }
}

pub fn load(path: &Path) -> Result<Contents, Trouble> {
    let refuse = |why: &str| Err(Trouble::Failed(why.to_owned()));
    if fs::metadata(path)?.len() > LARGEST {
        return refuse("It is larger than 16 MB.");
    }
    let bytes = fs::read(path)?;
    if bytes.contains(&0) {
        return refuse("It is a binary file, or text in an encoding other than UTF-8.");
    }
    // The editor turns these into another line ending as it loads them.
    let is_lone = bytes.iter().zip(bytes.iter().skip(1).chain(&[0])).any(|pair| *pair.0 == b'\r' && *pair.1 != b'\n');
    match Contents::parse(&bytes) {
        None => refuse("It is not UTF-8 text."),
        Some(_) if is_lone => refuse("It has carriage returns without line feeds, which the editor would change."),
        Some(contents) => Ok(contents),
    }
}

/// Replace a file that still is as `expected`.
pub fn save(path: &Path, new: &Contents, expected: &Contents) -> Result<(), Trouble> {
    let is_expected = |file: &mut dyn Read| expected.is_all_of(BufReader::with_capacity(PIECE, file));
    Ok(replace_file(path, new.pieces(), Expected::Version(&is_expected))?)
}

/// Write to a path the user chose in the save dialog, which has asked about
/// replacing a file that is there. `original` keeps what it has on disk.
pub fn save_copy(target: &Path, contents: &Contents, original: &Path) -> Result<(), Trouble> {
    if fs::canonicalize(target).is_ok_and(|target| target == original) {
        return Err(Trouble::Failed("Choose another name. The copy cannot replace the file it is for.".into()));
    }
    Ok(replace_file(target, contents.pieces(), Expected::Anything)?)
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
        fs::File::create(&path).unwrap().set_len(LARGEST + 1).unwrap();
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

    #[test]
    fn a_resolved_path_is_shown_as_people_write_it() {
        assert_eq!(shown(Path::new(r"\\?\C:\a\b")), r"C:\a\b");
        assert_eq!(shown(Path::new(r"\\?\UNC\host\share\a")), r"\\host\share\a");
        assert_eq!(hints(&[r"\\?\C:\app".into(), r"\\?\D:\app".into()]), [r"C:\", r"D:\"]);
    }
}
