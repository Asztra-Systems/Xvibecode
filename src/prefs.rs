//! What this user decided, kept in their own local folder and never in a
//! project: how the window looks, which folders are trusted, and what was open last.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::{env, fs};

use floem::window::Theme;
use xvc_base::{Expected, fence, patiently, replace_file};

use crate::theme::{ACCENTS, Accent};

const TRUSTED: &str = "trusted";
const RESTRICTED: &str = "restricted";

/// What was open in a window, and where. Only paths, and nothing of what was in them.
#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    pub roots: Vec<PathBuf>,
    /// What [`Dock::write`](xvc_core::Dock::write) makes of it.
    pub layout: String,
}

const WORKSPACE: &str = "xvibecode workspace 1";

/// The small files are read again for each question, since another window may have
/// written them.
#[derive(Clone)]
pub struct Prefs {
    /// Without one nothing is remembered. A folder that others can write to
    /// would let them decide about trust.
    folder: Option<PathBuf>,
}

impl Prefs {
    pub fn of_this_user() -> Self {
        let home = || env::var_os("LOCALAPPDATA").or_else(|| env::var_os("HOME")).map(PathBuf::from);
        // A build for tests does not know what this user decided.
        let home = if fence::IS_ON { fence::root().ok() } else { home() };
        Self { folder: home.map(|home| home.join("Xvibecode")) }
    }

    #[cfg(test)]
    pub fn in_folder(folder: PathBuf) -> Self {
        Self { folder: Some(folder) }
    }

    fn folder(&self) -> io::Result<&PathBuf> {
        self.folder.as_ref().ok_or_else(|| io::Error::other("There is no folder for this user's settings."))
    }

    pub fn theme(&self) -> Option<Theme> {
        match fs::read_to_string(self.folder().ok()?.join("theme.txt")).ok()?.trim() {
            "dark" => Some(Theme::Dark),
            "light" => Some(Theme::Light),
            _ => None,
        }
    }

    /// The name of the shell that was chosen last.
    pub fn shell(&self) -> Option<String> {
        Some(fs::read_to_string(self.folder().ok()?.join("shell.txt")).ok()?.trim().to_owned())
    }

    pub fn set_shell(&self, name: &str) -> io::Result<()> {
        self.replace("shell.txt", &format!("{name}\n"))
    }

    /// Where unsaved text is kept, protected for this user.
    pub fn unsaved(&self) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join("recovery"))
    }

    /// Where the versions before kept it as plain text. They look nowhere else, and would throw away what they do not
    /// know, so it is another folder now.
    pub fn plain_unsaved(&self) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join("unsaved"))
    }

    /// Whether it is kept. It is, unless this user has said no. An error is no answer.
    pub fn keeps_unsaved_text(&self) -> io::Result<bool> {
        let file = self.folder()?.join("unsaved.txt");
        match patiently(|| fs::read(&file)) {
            // People were told to write it by hand, and not every program does that in UTF-8.
            Ok(said) => Ok(!said.into_iter().filter(u8::is_ascii_alphabetic).eq(*b"off")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
            Err(error) => Err(error),
        }
    }

    pub fn set_keeps_unsaved_text(&self, keeps: bool) -> io::Result<()> {
        self.replace("unsaved.txt", if keeps { "on\n" } else { "off\n" })
    }

    /// Together with the accent, since a theme alone means that there was only one
    /// to choose from. See [`Self::accent`].
    pub fn set_theme(&self, theme: Theme, accent: &Accent) -> io::Result<()> {
        self.set_accent(accent)?;
        self.replace("theme.txt", if theme == Theme::Dark { "dark\n" } else { "light\n" })
    }

    /// Whoever chose a theme before there were accents keeps the colors they know.
    pub fn accent(&self) -> &'static Accent {
        let [first, before, ..] = &ACCENTS;
        let Ok(folder) = self.folder() else { return first };
        match fs::read(folder.join("accent.txt")) {
            Ok(name) => str::from_utf8(&name).ok().and_then(|name| Accent::named(name.trim())).unwrap_or(first),
            Err(error) if error.kind() == ErrorKind::NotFound && self.theme().is_some() => before,
            Err(_) => first,
        }
    }

    pub fn set_accent(&self, accent: &Accent) -> io::Result<()> {
        self.replace("accent.txt", &format!("{}\n", accent.name))
    }

    /// What was open last. Nothing if there is no record that can be read.
    pub fn workspace(&self) -> Option<Workspace> {
        let text = fs::read_to_string(self.folder().ok()?.join("workspace.txt")).ok()?;
        let mut rest = text.strip_prefix(WORKSPACE)?.strip_prefix('\n')?;
        let mut roots = Vec::new();
        while let Some((root, after)) = rest.strip_prefix("root ").and_then(|line| line.split_once('\n')) {
            roots.push(PathBuf::from(root));
            rest = after;
        }
        (!roots.is_empty()).then(|| Workspace { roots, layout: rest.into() })
    }

    pub fn set_workspace(&self, workspace: &Workspace) -> io::Result<()> {
        let mut text = format!("{WORKSPACE}\n");
        for root in workspace.roots.iter().filter_map(|root| root.to_str()).filter(|root| !root.contains('\n')) {
            text += &format!("root {root}\n");
        }
        self.replace("workspace.txt", &(text + &workspace.layout))
    }

    /// The decision about exactly this resolved folder. None was made, or none
    /// can be read, unless there is one.
    pub fn trust(&self, root: &Path) -> Option<bool> {
        let root = root.to_str()?;
        let decision = |line: &str| match line.split_once(' ') {
            Some((TRUSTED, path)) if path == root => Some(true),
            Some((RESTRICTED, path)) if path == root => Some(false),
            _ => None,
        };
        self.decisions().ok()?.lines().rev().find_map(decision)
    }

    /// Keep a decision, and those about every other folder.
    pub fn set_trust(&self, root: &Path, trusted: bool) -> io::Result<()> {
        let root = root.to_str().filter(|root| !root.contains('\n'));
        let root = root.ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "Its path cannot be written down."))?;
        let mut all = String::new();
        for line in self.decisions()?.lines() {
            if line.split_once(' ').is_some_and(|(_, path)| path != root) {
                all += &format!("{line}\n");
            }
        }
        all += &format!("{} {root}\n", if trusted { TRUSTED } else { RESTRICTED });
        self.replace("folders.txt", &all)
    }

    fn decisions(&self) -> io::Result<String> {
        match fs::read(self.folder()?.join("folders.txt")) {
            Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
            Err(error) => Err(error),
        }
    }

    fn replace(&self, name: &str, text: &str) -> io::Result<()> {
        let folder = self.folder()?;
        fence::check(folder)?;
        fs::create_dir_all(folder)?;
        let written = replace_file(&folder.join(name), [text.as_bytes()].into_iter(), Expected::Anything);
        written.map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decision_is_about_one_exact_folder() {
        let folder = tempfile::tempdir().unwrap();
        let prefs = Prefs::in_folder(folder.path().join("new"));
        let [left, right] = [r"C:\left\my app", r"C:\right\my app"].map(Path::new);
        assert_eq!(prefs.trust(left), None);
        prefs.set_trust(left, true).unwrap();
        prefs.set_trust(right, false).unwrap();
        assert_eq!((prefs.trust(left), prefs.trust(right)), (Some(true), Some(false)));
        for near in [r"C:\left", r"C:\left\my app\src", r"C:\left\my", r"c:\left\my app"] {
            assert_eq!(prefs.trust(Path::new(near)), None, "{near}");
        }
        prefs.set_trust(left, false).unwrap();
        assert_eq!(prefs.trust(left), Some(false));
        assert_eq!(fs::read_to_string(folder.path().join("new/folders.txt")).unwrap().lines().count(), 2);
    }

    #[test]
    fn a_damaged_or_unreadable_record_grants_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let prefs = Prefs::in_folder(folder.path().into());
        let (file, root) = (folder.path().join("folders.txt"), Path::new("/app"));
        for damaged in [&b"trusted"[..], b"/app", b"TRUSTED /app", b"trusted  /app", b"\xFF\0 trusted /app"] {
            fs::write(&file, damaged).unwrap();
            assert_eq!(prefs.trust(root), None, "{damaged:?}");
        }
        prefs.set_trust(root, true).unwrap();
        assert_eq!(prefs.trust(root), Some(true), "a damaged record can be used again");
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        assert_eq!(prefs.trust(root), None);
        assert!(prefs.set_trust(root, true).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn a_decision_waits_for_a_program_that_reads_the_record() {
        use std::os::windows::fs::OpenOptionsExt;
        const NOBODY_MAY_REPLACE_IT: u32 = 3;
        let folder = tempfile::tempdir().unwrap();
        let prefs = Prefs::in_folder(folder.path().into());
        prefs.set_trust(Path::new("/a"), true).unwrap();
        let mut options = fs::File::options();
        let held =
            options.read(true).share_mode(NOBODY_MAY_REPLACE_IT).open(folder.path().join("folders.txt")).unwrap();
        let reader = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            drop(held);
        });
        prefs.set_trust(Path::new("/b"), true).unwrap();
        reader.join().unwrap();
        assert_eq!(["/a", "/b"].map(|root| prefs.trust(Path::new(root))), [Some(true); 2]);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1, "nothing stays beside it");
    }

    #[test]
    fn a_workspace_is_remembered_and_a_damaged_one_is_none() {
        let folder = tempfile::tempdir().unwrap();
        let prefs = Prefs::in_folder(folder.path().join("prefs"));
        assert_eq!(prefs.workspace(), None);
        for roots in [vec![PathBuf::from("/a b"), PathBuf::from("/root é")], vec!["/c".into()]] {
            let workspace = Workspace { roots, layout: "tabs 1 0 used\nfile /a b/root x\n".into() };
            prefs.set_workspace(&workspace).unwrap();
            assert_eq!(prefs.workspace(), Some(workspace));
        }
        for damaged in [
            &b""[..],
            b"\xFF\0",
            b"xvibecode workspace 1",
            b"xvibecode workspace 1\ntabs 0 0\n",
            b"xvibecode workspace 2\nroot /c\n",
        ] {
            fs::write(folder.path().join("prefs/workspace.txt"), damaged).unwrap();
            assert_eq!(prefs.workspace(), None, "{damaged:?}");
        }
        assert_eq!(prefs.trust(Path::new("/c")), None, "to be open is not to be trusted");
    }

    #[test]
    fn unsaved_text_is_kept_until_somebody_says_no() {
        let folder = tempfile::tempdir().unwrap();
        let prefs = Prefs::in_folder(folder.path().join("prefs"));
        assert!(prefs.keeps_unsaved_text().unwrap());
        for keeps in [false, true, false] {
            prefs.set_keeps_unsaved_text(keeps).unwrap();
            assert_eq!(prefs.keeps_unsaved_text().unwrap(), keeps);
        }
        // As people were told to write it by hand, with what some programs make of that.
        let file = folder.path().join("prefs/unsaved.txt");
        for off in [&b"off"[..], b"\xEF\xBB\xBFoff\r\n", b"\xFF\xFEo\0f\0f\0\r\0\n\0"] {
            fs::write(&file, off).unwrap();
            assert!(!prefs.keeps_unsaved_text().unwrap());
        }
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(prefs.keeps_unsaved_text().is_err());
    }

    #[test]
    fn without_a_folder_nothing_is_trusted() {
        let prefs = Prefs { folder: None };
        assert!(prefs.set_trust(Path::new("/app"), true).is_err());
        assert_eq!((prefs.trust(Path::new("/app")), prefs.theme()), (None, None));
    }

    #[test]
    fn the_theme_is_remembered() {
        let folder = tempfile::tempdir().unwrap();
        let prefs = Prefs::in_folder(folder.path().into());
        assert_eq!(prefs.theme(), None);
        for theme in [Theme::Dark, Theme::Light] {
            prefs.set_theme(theme, &ACCENTS[0]).unwrap();
            assert_eq!(prefs.theme(), Some(theme));
        }
        fs::write(folder.path().join("theme.txt"), "sepia").unwrap();
        assert_eq!(prefs.theme(), None);
    }

    #[test]
    fn the_accent_is_remembered_and_an_older_choice_keeps_its_look() {
        let folder = tempfile::tempdir().unwrap();
        let prefs = Prefs::in_folder(folder.path().join("prefs"));
        let (theme, accent) = (folder.path().join("prefs/theme.txt"), folder.path().join("prefs/accent.txt"));
        assert_eq!(prefs.accent().name, "Electric Violet", "a new installation");
        assert_eq!(Prefs { folder: None }.accent().name, "Electric Violet");
        fs::create_dir(folder.path().join("prefs")).unwrap();
        for saved in ["dark\n", "light\n"] {
            fs::write(&theme, saved).unwrap();
            assert_eq!(prefs.accent().name, "Slate Blue", "{saved:?} from before there were accents");
        }
        fs::write(&theme, "sepia").unwrap();
        assert_eq!(prefs.accent().name, "Electric Violet", "nothing that was ever saved");
        for choice in &ACCENTS {
            prefs.set_accent(choice).unwrap();
            assert_eq!(prefs.accent().name, choice.name);
        }
        assert_eq!(prefs.theme(), None, "the theme still follows the system");
        fs::write(&theme, "dark\n").unwrap();
        for damaged in [&b""[..], b"Teal", b"electric violet", b"\xFF\0"] {
            fs::write(&accent, damaged).unwrap();
            assert_eq!((prefs.accent().name, prefs.theme()), ("Electric Violet", Some(Theme::Dark)), "{damaged:?}");
        }
        // The first press of the button for light and dark is not an older choice.
        fs::remove_file(&accent).unwrap();
        fs::remove_file(&theme).unwrap();
        prefs.set_theme(Theme::Light, prefs.accent()).unwrap();
        assert_eq!((prefs.accent().name, prefs.theme()), ("Electric Violet", Some(Theme::Light)));
    }
}
