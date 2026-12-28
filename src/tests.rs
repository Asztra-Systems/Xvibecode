//! The whole window without a screen, over folders that are thrown away.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Point as Place};
use floem::Clipboard;
use floem::diagnostics::DiagnosticKind;
use floem::event::{Event, WindowEvent};
use floem::headless::HeadlessHarness;
use floem::prelude::*;
use floem::ui_events::keyboard::Code;
use floem::window::Theme;
use tempfile::TempDir;

use crate::app::{App, Closing, Question, Root, Tab};
use crate::disk::{self, Trouble};
use crate::editor::OpenFile;
use crate::prefs::Prefs;
use crate::terminal::{State, Terminal, shells};
use crate::theme::ACCENTS;
use crate::window;

const CONTROL: Modifiers = Modifiers::CONTROL;

struct Test {
    app: App,
    window: HeadlessHarness,
    folder: TempDir,
}

impl Test {
    /// `left/app` and `right/app`, each with its own `src/main.rs`, both open.
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        for side in ["left", "right"] {
            let app = folder.path().join(side).join("app");
            fs::create_dir_all(app.join("src/deeper")).unwrap();
            fs::create_dir_all(app.join(".git")).unwrap();
            fs::write(app.join("src/main.rs"), format!("// {side}\nfn main() {{}}\n")).unwrap();
            fs::write(app.join("notes é ✓.txt"), format!("{side}\r\nnotes\r\n")).unwrap();
        }
        let mut test = Self::over(folder);
        test.open(&["left/app", "right/app"]);
        test
    }

    fn over(folder: TempDir) -> Self {
        let (made, prefs) = (Rc::new(Cell::new(None)), Prefs::in_folder(folder.path().join("prefs")));
        let make = made.clone();
        let window = HeadlessHarness::open(
            move |window| {
                let app = App::new(window, prefs);
                make.set(Some(app));
                window::view(app)
            },
            (1000.0, 700.0),
        );
        Self { app: made.get().unwrap(), window, folder }
    }

    /// Another window with the same preferences.
    fn restart(self) -> Self {
        let Self { window, folder, .. } = self;
        drop(window);
        Self::over(folder)
    }

    fn settle(&mut self) {
        self.window.settle().unwrap();
        self.window.advance_clock(Duration::from_millis(50));
        self.window.settle().unwrap();
    }

    fn open(&mut self, folders: &[&str]) {
        self.app.open_folders(folders.iter().map(|folder| self.path(folder)).collect());
        self.settle();
    }

    fn path(&self, path: &str) -> PathBuf {
        self.folder.path().join(path)
    }

    fn disk(&self, path: &str) -> String {
        String::from_utf8(fs::read(self.path(path)).unwrap()).unwrap()
    }

    fn root(&self, path: &str) -> Rc<Root> {
        let path = disk::resolve_folder(&self.path(path)).unwrap();
        self.app.roots.get_untracked().into_iter().find(|root| root.path == path).expect("an open folder")
    }

    /// Open a file and bring it to the front.
    fn file(&mut self, root: &str, path: &str) -> Rc<OpenFile> {
        let root = self.root(root);
        self.app.open_file(&root, root.path.join(Path::new(path).components().collect::<PathBuf>()));
        self.settle();
        self.app.active_file_untracked().expect("a file in front")
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        // A button wants to know which key it is.
        let code = if key == Key::Named(NamedKey::Enter) { Code::Enter } else { Code::Unidentified };
        self.window.key_press(key, code, modifiers);
        self.settle();
    }

    fn control(&mut self, letter: &str) {
        self.key(Key::Character(letter.into()), CONTROL);
    }

    fn write(&mut self, text: &str) {
        for letter in text.chars() {
            self.key(Key::Character(letter.to_string()), Modifiers::default());
        }
    }

    fn roots(&self) -> Vec<String> {
        let root =
            |path: &Path| path.strip_prefix(disk::resolve_folder(self.folder.path()).unwrap()).unwrap().to_owned();
        let name = |path: PathBuf| path.to_string_lossy().replace('\\', "/");
        self.app.roots.get_untracked().iter().map(|open| name(root(&open.path))).collect()
    }

    fn notice(&self) -> String {
        self.app.notice.get_untracked().unwrap_or_default()
    }

    /// As its view goes, an editor of Floem's ends its signals before the effects
    /// that read them. A debug build remarks on it.
    fn expect_an_editor_to_go(&mut self) {
        self.window.expect_diagnostic_at(DiagnosticKind::DisposedReader, "text_editor.rs", 126);
    }

    /// A small shell in this folder, which gets trusted for it.
    fn terminal(&mut self, root: &str) -> Rc<Terminal> {
        fs::create_dir_all(self.path("prefs")).unwrap();
        fs::write(self.path("prefs/shell.txt"), "Command Prompt\n").unwrap();
        let root = self.root(root);
        self.app.decide_trust(&root, true);
        self.app.open_terminal_here(&root, root.path.clone());
        self.settle();
        let terminal = self.app.terminal_in_use().expect("a terminal with the keyboard");
        self.wait_for(|| screen(&terminal).contains(['>', '$']));
        terminal
    }

    /// Shells take their time.
    #[track_caller]
    fn wait_for(&mut self, is_so: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !is_so() {
            assert!(Instant::now() < end, "waited in vain");
            std::thread::sleep(Duration::from_millis(5));
            self.settle();
        }
    }

    /// Type a command where the keyboard is.
    fn command(&mut self, text: &str) {
        self.write(text);
        self.key(Key::Named(NamedKey::Enter), Modifiers::default());
    }

    fn is_asked(&self) -> bool {
        self.app.question.with_untracked(Option::is_some)
    }
}

/// Everything a terminal has, a line for each row.
fn screen(terminal: &Terminal) -> String {
    let grid = terminal.grid.lock();
    let (first, last) = (Place::new(grid.topmost_line(), Column(0)), grid.bottommost_line());
    grid.bounds_to_string(first, Place::new(last, grid.last_column()))
}

fn names(tabs: &RwSignal<Vec<Tab>>) -> Vec<u64> {
    tabs.with_untracked(|tabs| tabs.iter().map(Tab::id).collect())
}

fn text(file: &OpenFile) -> String {
    String::from(&file.text())
}

fn unsaved(file: &OpenFile) -> bool {
    file.unsaved.get_untracked()
}

#[test]
fn opening_folders_reads_only_the_folders_themselves() {
    let test = Test::new();
    assert_eq!(test.roots(), ["left/app", "right/app"]);
    let mut read = test.app.tree.open_folders();
    read.sort();
    assert_eq!(read, [test.root("left/app").path.clone(), test.root("right/app").path.clone()]);
}

#[test]
fn a_folder_is_open_once_and_never_inside_another() {
    let mut test = Test::new();
    test.open(&["left/../left/app", "right/app"]);
    assert_eq!((test.roots().len(), test.notice()), (2, String::new()));
    for (folder, relation) in [("left/app/src", "is inside"), ("left", "contains")] {
        test.open(&[folder]);
        assert_eq!(test.roots(), ["left/app", "right/app"]);
        assert!(test.notice().contains(relation), "{}", test.notice());
    }
    test.open(&["nowhere", "left/app/notes é ✓.txt"]);
    assert_eq!(test.roots(), ["left/app", "right/app"]);
}

#[test]
fn trust_belongs_to_one_folder_and_is_remembered() {
    let mut test = Test::new();
    let trust = |test: &Test, root: &str| test.root(root).trust.get_untracked();
    assert_eq!((trust(&test, "left/app"), trust(&test, "right/app")), (None, None));
    test.app.decide_trust(&test.root("left/app"), true);
    test.app.close(Closing::Root(test.root("left/app").id));
    test.settle();
    assert_eq!(test.roots(), ["right/app"]);
    test.open(&["left/app"]);
    assert_eq!(test.roots(), ["right/app", "left/app"]);
    assert_eq!((trust(&test, "left/app"), trust(&test, "right/app")), (Some(true), None));
    test.app.decide_trust(&test.root("left/app"), false);
    let mut test = test.restart();
    test.open(&["left/app"]);
    assert_eq!(trust(&test, "left/app"), Some(false));
}

#[test]
fn a_trust_that_cannot_be_written_down_is_not_given() {
    let test = Test::new();
    fs::create_dir_all(test.path("prefs/folders.txt")).unwrap();
    let root = test.root("left/app");
    test.app.decide_trust(&root, true);
    assert_eq!(root.trust.get_untracked(), Some(false));
    assert!(!test.notice().is_empty());
}

#[test]
fn two_files_of_one_name_are_edited_and_saved_apart() {
    let mut test = Test::new();
    let left = test.file("left/app", "src/main.rs");
    test.write("L");
    let right = test.file("right/app", "src/main.rs");
    test.write("R");
    assert!(unsaved(&left) && unsaved(&right));
    let theme = test.app.theme.get_untracked();
    test.app.switch_theme();
    test.settle();
    assert_ne!(test.app.theme.get_untracked(), theme);
    test.write("S");
    assert_eq!(text(&right), "RS// right\nfn main() {}\n", "the keyboard stays in the editor");
    test.control("z");
    assert_eq!(text(&right), "// right\nfn main() {}\n");
    assert!(!unsaved(&right), "undoing everything leaves nothing to save");
    test.key(Key::Named(NamedKey::Tab), CONTROL);
    test.control("s");
    assert_eq!(test.disk("left/app/src/main.rs"), "L// left\nfn main() {}\n");
    assert_eq!(test.disk("right/app/src/main.rs"), "// right\nfn main() {}\n");
    assert!(!unsaved(&left));
    let mut test = test.restart();
    assert_ne!(test.app.theme.get_untracked(), theme);
    assert!(matches!(test.app.theme.get_untracked(), Theme::Dark | Theme::Light));
    test.settle();
}

#[test]
fn opening_a_file_again_shows_the_same_document() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("x");
    test.file("right/app", "src/main.rs");
    let again = test.file("left/app", "src/main.rs");
    assert!(Rc::ptr_eq(&file, &again));
    assert_eq!(test.app.main.tabs.with_untracked(Vec::len), 2);
    test.control("z");
    assert_eq!(text(&file), "// left\nfn main() {}\n");
}

#[test]
fn an_edit_made_during_a_save_stays_unsaved() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("a");
    file.save(|_| ());
    // The answer can only come once the window gets to its work again.
    test.window.key_press(Key::Character("b".into()), Code::Unidentified, Modifiers::default());
    test.settle();
    assert_eq!(text(&file), "ab// left\nfn main() {}\n");
    assert_eq!(test.disk("left/app/src/main.rs"), "a// left\nfn main() {}\n");
    assert!(unsaved(&file));
    file.save(|_| ());
    test.window.key_press(Key::Character("c".into()), Code::Unidentified, Modifiers::default());
    file.save(|_| ());
    test.settle();
    assert_eq!(test.disk("left/app/src/main.rs"), "abc// left\nfn main() {}\n", "asked for twice, saved twice");
    assert!(!unsaved(&file));
}

#[test]
fn a_change_from_elsewhere_is_never_overwritten() {
    let mut test = Test::new();
    let (file, path) = (test.file("left/app", "src/main.rs"), "left/app/src/main.rs");
    test.write("mine ");
    fs::write(test.path(path), "theirs\n").unwrap();
    for _ in 0..2 {
        test.control("s");
        assert_eq!(file.trouble.get_untracked(), Some(Trouble::Changed));
        assert_eq!(test.disk(path), "theirs\n");
    }
    file.save_copy(test.path("left/app/src/copy.rs"), |result| assert_eq!(result, Ok(())));
    test.settle();
    assert_eq!(test.disk("left/app/src/copy.rs"), "mine // left\nfn main() {}\n");
    assert_eq!((test.disk(path).as_str(), unsaved(&file)), ("theirs\n", true));
    file.reload();
    test.settle();
    assert_eq!((text(&file).as_str(), unsaved(&file), file.trouble.get_untracked()), ("theirs\n", false, None));
    // Having seen their version, undo and save is how to keep one's own.
    test.control("z");
    assert_eq!(text(&file), "mine // left\nfn main() {}\n");
    test.control("s");
    assert_eq!(test.disk(path), "mine // left\nfn main() {}\n");
}

#[test]
fn a_file_without_edits_follows_the_disk() {
    let mut test = Test::new();
    let file = test.file("left/app", "notes é ✓.txt");
    // Their line endings are not the ones that the document has.
    for theirs in ["left\r\nnew\r\n", "one\ntwo\n", "\u{FEFF}one\ntwo\n"] {
        fs::write(test.path("left/app/notes é ✓.txt"), theirs).unwrap();
        test.window.dispatch_event(Event::Window(WindowEvent::FocusGained));
        test.settle();
        assert_eq!(text(&file), theirs.trim_start_matches('\u{FEFF}'));
        assert!(!unsaved(&file) && file.trouble.get_untracked().is_none());
    }
    test.write("x");
    test.control("s");
    assert!(text(&file).contains('x'));
    assert_eq!(test.disk("left/app/notes é ✓.txt"), format!("\u{FEFF}{}", text(&file)));
}

#[test]
fn a_file_that_is_gone_keeps_its_text_here() {
    let mut test = Test::new();
    let (file, path) = (test.file("left/app", "src/main.rs"), test.path("left/app/src/main.rs"));
    fs::remove_file(&path).unwrap();
    test.app.look_again();
    test.settle();
    assert_eq!((file.trouble.get_untracked(), unsaved(&file)), (Some(Trouble::Missing), true));
    test.control("s");
    assert!(!path.exists());
    test.control("w");
    assert!(test.is_asked());
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    fs::write(&path, "// left\nfn main() {}\n").unwrap();
    test.app.look_again();
    test.settle();
    assert_eq!((file.trouble.get_untracked(), unsaved(&file)), (None, false));
}

#[test]
fn closing_a_folder_asks_about_its_unsaved_files() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    let left = test.file("left/app", "src/main.rs");
    test.write("L");
    let right = test.file("right/app", "src/main.rs");
    let root = test.root("left/app").id;
    assert!(!test.app.close(Closing::Root(root)));
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    assert!(!test.is_asked());
    assert_eq!((test.roots().len(), test.app.main.tabs.with_untracked(Vec::len)), (2, 2));
    test.write("R");
    assert_eq!(text(&right), "R// right\nfn main() {}\n", "the keyboard is back in the editor");

    // A save that fails keeps all of it open.
    fs::write(test.path("left/app/src/main.rs"), "theirs").unwrap();
    test.app.close(Closing::Root(root));
    test.app.save_and_close();
    test.settle();
    assert_eq!((test.roots().len(), text(&left).as_str()), (2, "L// left\nfn main() {}\n"));
    assert_eq!(test.app.main.front.get_untracked(), Some(left.id));

    // So does a cancel while it is still saving.
    left.reload();
    test.settle();
    test.write("L");
    test.app.close(Closing::Root(root));
    test.app.save_and_close();
    test.app.cancel_question();
    test.settle();
    assert_eq!((test.roots().len(), unsaved(&left)), (2, false));

    test.write("M");
    let expected = text(&left);
    test.app.close(Closing::Root(root));
    test.app.save_and_close();
    test.settle();
    assert_eq!(test.roots(), ["right/app"]);
    assert_eq!(test.disk("left/app/src/main.rs"), expected);
    assert_eq!(test.app.main.front.get_untracked(), Some(right.id));
    assert!(unsaved(&right));
}

#[test]
fn the_window_closes_only_after_an_answer() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    test.file("left/app", "src/main.rs");
    test.write("L");
    let close = |test: &mut Test| {
        test.window.dispatch_event(Event::Window(WindowEvent::CloseRequested));
        test.settle();
        test.window.is_window_closed()
    };
    assert!(!close(&mut test) && test.is_asked());
    // A second try does not get around the question.
    assert!(!close(&mut test) && test.is_asked());
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    assert!(!close(&mut test));
    test.app.close_anyway();
    test.settle();
    assert!(test.window.is_window_closed());
    assert_eq!(test.disk("left/app/src/main.rs"), "// left\nfn main() {}\n");
}

#[test]
fn what_was_asked_of_a_closed_folder_is_dropped() {
    let mut test = Test::new();
    let root = test.root("left/app");
    test.app.open_file(&root, root.path.join("src").join("main.rs"));
    test.app.tree.read(&root, vec![root.path.join("src")]);
    test.app.close(Closing::Root(root.id));
    test.settle();
    assert_eq!(test.app.main.tabs.with_untracked(Vec::len), 0);
    assert_eq!(test.app.tree.open_folders(), [test.root("right/app").path.clone()]);
}

#[test]
fn undo_goes_back_step_by_step() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("ab");
    test.key(Key::Named(NamedKey::End), Modifiers::default());
    test.write("cd");
    std::thread::sleep(Duration::from_millis(1100));
    test.write("e");
    let line = |file: &OpenFile| text(file).lines().next().unwrap().to_owned();
    assert_eq!(line(&file), "ab// leftcde");
    for expected in ["ab// leftcd", "ab// left", "// left"] {
        test.control("z");
        assert_eq!(line(&file), expected);
    }
    for expected in ["ab// left", "ab// leftcd", "ab// leftcde"] {
        test.control("y");
        assert_eq!(line(&file), expected);
    }
}

#[test]
fn undo_and_redo_work_with_large_letters() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("x");
    test.control("Z");
    assert!(!unsaved(&file));
    test.key(Key::Character("Z".into()), CONTROL | Modifiers::SHIFT);
    assert!(unsaved(&file));
    test.control("S");
    assert!(!unsaved(&file));
}

#[test]
fn the_tree_is_used_from_the_keyboard() {
    let mut test = Test::new();
    let key = |test: &mut Test, key| test.key(Key::Named(key), Modifiers::default());
    key(&mut test, NamedKey::Home);
    key(&mut test, NamedKey::ArrowDown);
    key(&mut test, NamedKey::ArrowRight);
    let src = test.root("left/app").path.join("src");
    assert!(test.app.tree.open_folders().contains(&src));
    // Past `deeper`, which stays closed.
    key(&mut test, NamedKey::ArrowDown);
    key(&mut test, NamedKey::ArrowDown);
    key(&mut test, NamedKey::Enter);
    let file = test.app.active_file_untracked().expect("Enter opens the file");
    assert_eq!(file.path, src.join("main.rs"));
    test.write("x");
    assert!(unsaved(&file), "and the keyboard goes with it");
}

#[test]
fn a_file_stays_where_it_was_scrolled_to() {
    let mut test = Test::new();
    let lines: String = (1..=300).map(|line| format!("line {line}\n")).collect();
    fs::write(test.path("left/app/src/main.rs"), lines).unwrap();
    let file = test.file("left/app", "src/main.rs");
    let top = |file: &OpenFile| file.editor().unwrap().viewport.get_untracked().y0;
    // Once with the caret in view and once without.
    for (key, turns) in [(Some(NamedKey::PageDown), 0.0), (None, 900.0)] {
        if let Some(key) = key {
            test.key(Key::Named(key), Modifiers::default());
            test.key(Key::Named(key), Modifiers::default());
        }
        test.window.scroll_down(600.0, 400.0, turns);
        test.settle();
        let before = top(&file);
        assert!(before > 0.0);
        test.file("right/app", "src/main.rs");
        test.file("left/app", "src/main.rs");
        assert_eq!(top(&file), before);
        test.app.switch_theme();
        test.settle();
        assert_eq!(top(&file), before);
    }
}

#[test]
fn the_view_stays_put_when_another_version_comes_in() {
    let mut test = Test::new();
    let path = test.path("left/app/src/main.rs");
    let lines: String = (1..=300).map(|line| format!("line {line}\n")).collect();
    fs::write(&path, &lines).unwrap();
    let file = test.file("left/app", "src/main.rs");
    let top = |file: &OpenFile| file.editor().unwrap().viewport.get_untracked().y0;

    test.write("mine ");
    fs::write(&path, format!("theirs\n{lines}")).unwrap();
    file.reload();
    test.settle();
    // The caret stood right behind what is gone now.
    assert_eq!((file.selected(), top(&file)), (Some((7, 7)), 0.0));
    test.control("z");
    assert_eq!(text(&file), format!("mine {lines}"));
    assert_eq!((file.selected(), top(&file)), (Some((0, 5)), 0.0), "undo shows what differed");
    test.key(Key::Character("z".into()), CONTROL | Modifiers::SHIFT);
    test.write("x");
    test.control("z");
    assert_eq!((text(&file), unsaved(&file)), (format!("theirs\n{lines}"), false), "typing is a step of its own");

    test.window.scroll_down(600.0, 400.0, 1500.0);
    test.settle();
    let before = top(&file);
    fs::write(&path, format!("theirs\n{lines}more\n")).unwrap();
    test.app.look_again();
    test.settle();
    assert!(text(&file).ends_with("more\n"));
    assert_eq!(top(&file), before);
}

#[test]
fn a_press_beside_the_question_keeps_the_keyboard_there() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    test.file("left/app", "src/main.rs");
    test.write("L");
    test.control("w");
    test.window.click(900.0, 650.0);
    test.settle();
    assert!(test.is_asked());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert_eq!(test.disk("left/app/src/main.rs"), "L// left\nfn main() {}\n");
    assert_eq!(test.app.main.tabs.with_untracked(Vec::len), 0);
}

#[test]
fn the_keyboard_goes_to_the_tree_and_back() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    let file = test.file("left/app", "src/main.rs");
    test.control("b");
    test.write("x");
    assert!(unsaved(&file), "hiding the folders goes to the file");
    test.control("z");
    test.control("b");
    test.write("x");
    assert!(!unsaved(&file), "showing them goes to them");
    // So does closing the last file. Root, `src`, `deeper`, `main.rs`.
    test.control("w");
    test.key(Key::Named(NamedKey::Home), Modifiers::default());
    test.key(Key::Named(NamedKey::ArrowLeft), Modifiers::default());
    assert!(!test.app.tree.open_folders().contains(&test.root("left/app").path));
}

#[test]
fn find_goes_around() {
    let mut test = Test::new();
    fs::write(test.path("left/app/src/main.rs"), "one Two\ntwo three\ntwo\n").unwrap();
    let file = test.file("left/app", "src/main.rs");
    test.control("f");
    test.write("two");
    assert_eq!(file.selected(), Some((4, 7)));
    for (modifiers, expected) in
        [(Modifiers::default(), 8), (Modifiers::default(), 18), (Modifiers::default(), 4), (Modifiers::SHIFT, 18)]
    {
        test.key(Key::Named(NamedKey::Enter), modifiers);
        assert_eq!(file.selected(), Some((expected, expected + 3)));
    }
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    test.write("2");
    assert_eq!(text(&file), "one Two\ntwo three\n2\n");
}

#[test]
fn a_menu_is_used_from_the_keyboard_and_gives_it_back() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    let is_open = |test: &Test| test.app.menu.with_untracked(Option::is_some);
    test.window.click(70.0, 23.0);
    test.settle();
    assert!(is_open(&test), "the name in the title bar opens the folders");
    test.write("x");
    assert!(!unsaved(&file), "what is typed at the menu stays out of the file");
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    assert!(!is_open(&test));
    test.write("x");
    assert!(unsaved(&file));

    // The second folder: Enter goes to it in the tree.
    test.window.click(70.0, 23.0);
    test.settle();
    test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert!(!is_open(&test));
    test.key(Key::Named(NamedKey::ArrowLeft), Modifiers::default());
    let open = test.app.tree.open_folders();
    assert!(open.contains(&test.root("left/app").path) && !open.contains(&test.root("right/app").path));
}

#[test]
fn a_press_on_the_frame_leaves_the_keyboard_in_the_file() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    for (x, y) in [(400.0, 23.0), (400.0, 690.0)] {
        test.window.click(x, y);
        test.settle();
        test.write("x");
    }
    assert!(text(&file).starts_with("xx// left"));
}

#[test]
fn the_status_names_how_a_file_is_written() {
    let mut test = Test::new();
    fs::write(test.path("left/app/marked.txt"), "\u{feff}one\r\ntwo\r\n").unwrap();
    assert_eq!(test.file("left/app", "src/main.rs").format(), "UTF-8 · LF");
    assert_eq!(test.file("left/app", "notes é ✓.txt").format(), "UTF-8 · CRLF");
    assert_eq!(test.file("left/app", "marked.txt").format(), "UTF-8 with BOM · CRLF");
}

/// What a shell of the system calls a variable.
fn variable(name: &str) -> String {
    if cfg!(windows) { format!("%{name}%") } else { format!("${name}") }
}

fn set(name: &str, value: &str) -> String {
    if cfg!(windows) { format!("set {name}={value}") } else { format!("{name}={value}") }
}

#[test]
fn nothing_starts_in_a_folder_that_is_not_trusted() {
    let mut test = Test::new();
    let root = test.root("left/app");
    let folder = root.path.join("src");
    for answer in [None, Some(false)] {
        root.trust.set(answer);
        test.app.open_terminal_here(&root, folder.clone());
        test.settle();
        assert!(matches!(test.app.question.get_untracked(), Some(Question::Trust(launch)) if launch.folder == folder));
        test.key(Key::Named(NamedKey::Escape), Modifiers::default());
        assert!(!test.is_asked() && test.app.terminals().is_empty());
        assert_eq!(root.trust.get_untracked(), answer);
    }
    test.app.open_terminal_here(&root, folder.clone());
    let Some(Question::Trust(launch)) = test.app.question.get_untracked() else { panic!("no question") };
    test.app.trust_and_open(launch);
    test.settle();
    assert_eq!(root.trust.get_untracked(), Some(true));
    let [terminal] = &test.app.terminals()[..] else { panic!("no terminal") };
    assert_eq!(terminal.folder, folder);
    assert_eq!(test.root("right/app").trust.get_untracked(), None);
}

#[test]
fn a_question_takes_the_keyboard_from_the_shell() {
    let mut test = Test::new();
    let terminal = test.terminal("right/app");
    let left = test.root("left/app");
    test.app.open_terminal_here(&left, left.path.clone());
    test.settle();
    assert!(test.is_asked() && !terminal.has_keyboard.get_untracked());
    test.write("not-for-the-shell");
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert!(!test.is_asked() && test.app.terminals().len() == 1, "Enter alone is no trust");
    assert!(terminal.has_keyboard.get_untracked() && !screen(&terminal).contains("not-for"));
    // The same from the menu of the folder.
    test.window.secondary_click(60.0, 101.0);
    test.settle();
    assert!(test.app.menu.with_untracked(Option::is_some));
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert!(test.is_asked());
    test.key(Key::Named(NamedKey::Tab), Modifiers::default());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert_eq!((left.trust.get_untracked(), test.app.terminals().len()), (Some(true), 2));
}

#[test]
fn a_shell_gets_no_key_that_was_pressed_elsewhere() {
    let mut test = Test::new();
    let terminal = test.terminal("left/app");
    test.write("echo half");
    test.wait_for(|| screen(&terminal).contains("echo half"));
    // Neither from the tree, nor from a question, nor when it is hidden.
    test.app.tree.focus();
    test.settle();
    let keys = [NamedKey::Enter, NamedKey::Escape, NamedKey::F7].map(Key::Named);
    let press = |test: &mut Test| {
        for key in &keys {
            test.key(key.clone(), Modifiers::default());
        }
        test.key(Key::Named(NamedKey::Enter), Modifiers::SHIFT);
        test.control("c");
        // The last one, as it goes on to something else.
        test.key(Key::Named(NamedKey::Tab), Modifiers::default());
    };
    press(&mut test);
    test.app.close(Closing::Tab(terminal.id));
    test.settle();
    test.key(Key::Named(NamedKey::F7), Modifiers::default());
    test.control("c");
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    test.app.toggle_panel();
    test.settle();
    press(&mut test);
    test.app.show(terminal.id);
    test.settle();
    test.command("-done");
    test.wait_for(|| screen(&terminal).contains("\nhalf-done"));
    assert_eq!(screen(&terminal).matches("half").count(), 2, "{}", screen(&terminal));
}

#[test]
fn shells_stay_apart_and_keep_going_wherever_they_are_shown() {
    let mut test = Test::new();
    let left = test.terminal("left/app");
    test.command(&set("SIDE", "one"));
    let right = test.terminal("right/app");
    test.command(&set("SIDE", "two"));
    assert_eq!(names(&test.app.bottom.tabs), [left.id, right.id]);
    let file = test.file("left/app", "src/main.rs");
    test.write("x");
    assert_eq!(text(&file), "x// left\nfn main() {}\n", "typing goes to the file now");

    // Into the tabs, below again, and out of sight.
    test.app.move_terminal(left.id);
    test.settle();
    assert_eq!((names(&test.app.main.tabs), names(&test.app.bottom.tabs)), (vec![file.id, left.id], vec![right.id]));
    test.command(&format!("echo {}-main", variable("SIDE")));
    test.wait_for(|| screen(&left).contains("one-main"));
    test.app.move_terminal(left.id);
    test.settle();
    assert_eq!(test.app.main.front.get_untracked(), Some(file.id));
    test.command(&format!("echo {}-below", variable("SIDE")));
    test.app.toggle_panel();
    test.settle();
    assert!(!test.app.panel.get_untracked());
    test.wait_for(|| screen(&left).contains("one-below"));
    test.write("y");
    assert_eq!(text(&file), "xy// left\nfn main() {}\n", "hiding gives the keyboard back");
    test.app.show(right.id);
    test.settle();
    test.command(&format!("echo {}-right", variable("SIDE")));
    test.wait_for(|| screen(&right).contains("two-right"));

    let folder = |side: &str| Path::new(side).join("app").display().to_string();
    assert!(screen(&left).contains(&folder("left")) && !screen(&left).contains("two"), "{}", screen(&left));
    assert!(screen(&right).contains(&folder("right")) && !screen(&right).contains("one"));
    assert!(left.is_live() && right.is_live());
}

#[test]
fn a_terminal_says_how_its_shell_ended() {
    let mut test = Test::new();
    let terminal = test.terminal("left/app");
    test.command("exit 7");
    test.wait_for(|| !terminal.is_live());
    let State::Ended(how) = terminal.state.get_untracked() else { panic!("it has not ended") };
    assert!(how.contains("exit code 7"), "{how}");
    // What it wrote can still be read, and there is nothing left to ask about.
    assert!(screen(&terminal).contains("exit 7"));
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert!(!test.is_asked() && test.app.terminals().is_empty() && !test.app.panel.get_untracked());
}

#[test]
fn a_folder_that_is_gone_is_not_replaced_by_another() {
    let mut test = Test::new();
    let root = test.root("left/app");
    test.app.decide_trust(&root, true);
    test.app.open_terminal_here(&root, root.path.join("gone"));
    test.settle();
    let terminal = test.app.terminals().remove(0);
    test.wait_for(|| !terminal.is_live());
    let State::Ended(how) = terminal.state.get_untracked() else { panic!("it runs") };
    assert!(how.contains("did not start"), "{how}");
}

#[test]
fn ending_a_shell_is_asked_about() {
    let mut test = Test::new();
    let terminal = test.terminal("left/app");
    let root = test.root("left/app");
    let file = test.file("left/app", "src/main.rs");
    for closing in [Closing::Tab(terminal.id), Closing::Root(root.id), Closing::Terminals(root.id), Closing::Window] {
        assert!(!test.app.close(closing));
        test.settle();
        test.key(Key::Named(NamedKey::Escape), Modifiers::default());
        assert!(terminal.is_live() && !test.is_asked(), "{closing:?}");
    }
    // One question is enough for both.
    test.app.show(file.id);
    test.settle();
    test.write("x");
    test.app.close(Closing::Root(root.id));
    let Some(Question::Close { files, terminals, .. }) = test.app.question.get_untracked() else { panic!("not asked") };
    assert_eq!((files.len(), terminals.len()), (1, 1));
    test.app.save_and_close();
    test.expect_an_editor_to_go();
    test.settle();
    assert_eq!(test.disk("left/app/src/main.rs"), "x// left\nfn main() {}\n");
    assert_eq!((test.roots(), test.app.terminals().len(), test.is_asked()), (vec!["right/app".into()], 0, false));
}

#[test]
fn taking_trust_back_offers_to_end_what_runs() {
    let mut test = Test::new();
    let left = test.terminal("left/app");
    let right = test.terminal("right/app");
    let root = test.root("left/app");
    test.app.decide_trust(&root, false);
    test.settle();
    assert!(test.is_asked() && left.is_live());
    test.app.open_terminal_here(&root, root.path.clone());
    assert!(matches!(test.app.question.get_untracked(), Some(Question::Trust(_))), "no new one starts");
    test.app.cancel_question();
    test.app.close(Closing::Terminals(root.id));
    test.app.close_anyway();
    test.settle();
    assert_eq!(names(&test.app.bottom.tabs), [right.id]);
    assert!(right.is_live());
}

#[test]
fn a_flood_arrives_complete_and_only_its_end_is_kept() {
    let mut test = Test::new();
    let terminal = test.terminal("left/app");
    test.app.toggle_panel();
    test.settle();
    let count = 20_000;
    let flood = if cfg!(windows) {
        format!("for /l %i in (1,1,{count}) do @echo line %i.\r")
    } else {
        format!("for i in $(seq {count}); do echo line $i.; done\r")
    };
    terminal.send(flood.into_bytes());
    test.wait_for(|| screen(&terminal).contains(&format!("line {count}.")));
    let text = screen(&terminal);
    let lines: Vec<u32> =
        text.lines().filter_map(|line| line.strip_prefix("line ")?.strip_suffix('.')?.parse().ok()).collect();
    assert!((4_000..=5_100).contains(&lines.len()), "{} lines are kept", lines.len());
    assert!(lines.windows(2).all(|two| two[0] + 1 == two[1]), "none is missing or in another place");
}

#[test]
fn several_lines_are_not_pasted_into_a_shell_by_accident() {
    let mut test = Test::new();
    let terminal = test.terminal("left/app");
    let paste = |test: &mut Test, text: &str| {
        Clipboard::set_contents(text.into()).unwrap();
        test.key(Key::Character("V".into()), CONTROL | Modifiers::SHIFT);
    };
    paste(&mut test, "echo pasted-once");
    test.wait_for(|| screen(&terminal).contains("echo pasted-once"));
    assert!(!test.is_asked());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    paste(&mut test, "echo first-line\necho second-line\n");
    assert!(test.is_asked() && !screen(&terminal).contains("first-line"));
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    assert!(!test.is_asked() && !screen(&terminal).contains("first-line"));
    paste(&mut test, "echo first-line\necho second-line\n");
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    test.wait_for(|| screen(&terminal).matches("second-line").count() == 2);
}

#[test]
fn the_keys_in_a_terminal_are_for_the_shell() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("x");
    let terminal = test.terminal("left/app");
    for letter in ["s", "w", "f", "b"] {
        test.control(letter);
    }
    test.key(Key::Named(NamedKey::Tab), Modifiers::default());
    assert!(unsaved(&file) && !test.is_asked() && !test.app.find.is_open.get_untracked());
    assert!(test.app.sidebar.get_untracked() && terminal.has_keyboard.get_untracked());
    // One that waits is interrupted, and the shell goes on.
    test.control("c");
    test.command(if cfg!(windows) { "ping -n 60 127.0.0.1" } else { "sleep 60" });
    std::thread::sleep(Duration::from_millis(500));
    test.control("c");
    test.command("echo still-here");
    test.wait_for(|| screen(&terminal).matches("still-here").count() == 2);
    // With Shift it is the tab that closes, after a question.
    test.key(Key::Character("W".into()), CONTROL | Modifiers::SHIFT);
    assert!(test.is_asked() && terminal.is_live());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert!(test.app.terminals().is_empty() && unsaved(&file));
}

#[test]
fn the_key_for_the_panel_goes_there_before_it_hides_it() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    let terminal = test.terminal("left/app");
    let press = |test: &mut Test| {
        test.app.go_to_panel();
        test.settle();
        (test.app.panel.get_untracked(), terminal.has_keyboard.get_untracked())
    };
    test.app.show(file.id);
    test.settle();
    assert_eq!(press(&mut test), (true, true));
    assert_eq!(press(&mut test), (false, false));
    test.write("typed ");
    assert!(text(&file).contains("typed "));
    assert_eq!(press(&mut test), (true, true));
}

#[test]
fn a_new_terminal_goes_where_the_work_is() {
    let mut test = Test::new();
    // Neither folder is in use yet.
    let roots = ["left/app", "right/app"].map(|root| test.root(root));
    roots.iter().for_each(|root| test.app.decide_trust(root, true));
    test.app.tree.selected.set(None);
    test.app.new_terminal(Default::default());
    test.settle();
    assert!(test.app.menu.with_untracked(Option::is_some) && test.app.terminals().is_empty());
    test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    let folders = |test: &Test| test.app.terminals().iter().map(|terminal| terminal.root).collect::<Vec<_>>();
    assert_eq!(folders(&test), [roots[1].id]);
    test.file("left/app", "src/main.rs");
    test.app.new_terminal(Default::default());
    test.settle();
    assert_eq!(folders(&test), [roots[1].id, roots[0].id]);
    test.app.show(test.app.terminals()[0].id);
    test.settle();
    test.app.new_terminal(Default::default());
    test.settle();
    assert_eq!(folders(&test), [roots[1].id, roots[0].id, roots[1].id]);
    assert!(!shells().is_empty());
}

#[test]
fn the_arrow_beside_a_new_terminal_offers_the_shells() {
    let mut test = Test::new();
    test.terminal("left/app");
    let window = test.app.window_size();
    // The panel is 260 high, with the footer and a gap below it.
    let strip = window.height - 780.0 + 515.0;
    test.window.click(window.width - 89.0, strip);
    test.settle();
    assert!(test.app.menu.with_untracked(Option::is_some));
    // The last one is started, and it is the one from now on.
    test.key(Key::Named(NamedKey::ArrowUp), Modifiers::default());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert_eq!(test.app.terminals().len(), 2);
    let name = &shells().last().unwrap().name;
    assert_eq!(test.disk("prefs/shell.txt").trim(), name);
}

#[test]
fn what_a_command_did_to_a_file_shows_when_the_keyboard_leaves_the_terminal() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.terminal("left/app");
    test.command(if cfg!(windows) { "echo new> src\\main.rs" } else { "echo new > src/main.rs" });
    let path = test.path("left/app/src/main.rs");
    test.wait_for(|| fs::read_to_string(&path).is_ok_and(|text| text.starts_with("new") && text.ends_with('\n')));
    assert!(text(&file).starts_with("// left"));
    test.app.show(file.id);
    test.settle();
    test.wait_for(|| text(&file).starts_with("new"));
    // Not when there are edits. Those stay, and saving is refused.
    test.write("mine ");
    test.app.show(test.app.terminals()[0].id);
    test.settle();
    test.command(if cfg!(windows) { "echo theirs> src\\main.rs" } else { "echo theirs > src/main.rs" });
    test.wait_for(|| fs::read_to_string(&path).is_ok_and(|text| text.starts_with("theirs")));
    test.app.show(file.id);
    test.settle();
    test.wait_for(|| file.trouble.get_untracked().is_some());
    assert!(text(&file).starts_with("mine new"));
}

#[test]
fn a_shell_starts_in_a_folder_with_any_name_and_takes_any_text() {
    let mut test = Test::new();
    let name = "naïve café (1) & co";
    fs::create_dir_all(test.path("left/app").join(name)).unwrap();
    let root = test.root("left/app");
    test.app.decide_trust(&root, true);
    fs::create_dir_all(test.path("prefs")).unwrap();
    fs::write(test.path("prefs/shell.txt"), "Command Prompt\n").unwrap();
    test.app.open_terminal_here(&root, root.path.join(name));
    test.settle();
    let terminal = test.app.terminals().remove(0);
    test.wait_for(|| screen(&terminal).contains(name));
    // An input method hands over whole words.
    test.window.type_text("日本語 é 👍");
    test.wait_for(|| screen(&terminal).contains("日本語 é 👍"));
}

#[test]
fn an_accent_is_chosen_from_its_menu_and_remembered() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    let is_open = |test: &Test| test.app.menu.with_untracked(Option::is_some);
    let name = |test: &Test| test.app.accent.get_untracked().name;
    let theme = test.app.theme.get_untracked();
    assert_eq!(name(&test), "Electric Violet");
    // The button left of the one for light and dark.
    let open = |test: &mut Test| {
        test.window.click(808.0, 23.0);
        test.settle();
        assert!(is_open(test));
    };
    open(&mut test);
    test.write("x");
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    assert!(!is_open(&test) && !unsaved(&file) && name(&test) == "Electric Violet");
    test.write("x");
    assert!(unsaved(&file), "the file has the keyboard again");

    // It starts at the accent there is, wherever that is in the menu.
    for (keys, expected) in [(1, "Slate Blue"), (0, "Slate Blue"), (2, "Emerald"), (3, "Electric Violet")] {
        open(&mut test);
        for _ in 0..keys {
            test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
        }
        test.key(Key::Named(NamedKey::Enter), Modifiers::default());
        assert_eq!((name(&test), is_open(&test)), (expected, false));
        assert_eq!(test.disk("prefs/accent.txt").trim(), expected);
    }
    test.write("y");
    assert!(text(&file).starts_with("xy"), "it keeps the keyboard and the place in the text");
    open(&mut test);
    test.window.click(760.0, 206.0);
    test.settle();
    assert_eq!((name(&test), is_open(&test)), ("Rose", false), "a press on the last one");
    assert_eq!(test.app.theme.get_untracked(), theme);
    assert!(!test.path("prefs/theme.txt").exists(), "light and dark still follow the system");
    let test = test.restart();
    assert_eq!(name(&test), "Rose");
}

#[test]
fn a_change_of_colors_leaves_work_and_shells_alone() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("ab");
    test.key(Key::Named(NamedKey::ArrowRight), Modifiers::SHIFT);
    let cursor = file.editor().unwrap().cursor.get_untracked();
    let (left, right) = (test.terminal("left/app"), test.terminal("right/app"));
    test.command(&set("KEPT", "still-here"));
    let tabs = (names(&test.app.main.tabs), names(&test.app.bottom.tabs));
    for accent in &ACCENTS {
        for _ in 0..2 {
            test.app.choose_accent(accent);
            test.app.switch_theme();
            test.settle();
            let colors = accent.colors(test.app.theme.get_untracked());
            assert!(std::ptr::eq(test.app.colors(), colors));
            for terminal in [&left, &right] {
                assert!(terminal.is_live() && std::ptr::eq(*terminal.shared.colors.lock().unwrap(), colors));
            }
        }
    }
    assert_eq!((names(&test.app.main.tabs), names(&test.app.bottom.tabs)), tabs);
    assert!(right.has_keyboard.get_untracked());
    // It is the same shell, that still knows what it was told.
    test.command(&format!("echo {}", variable("KEPT")));
    test.wait_for(|| screen(&right).matches("still-here").count() > 1);
    let editor = file.editor().unwrap();
    assert_eq!(format!("{:?}", editor.cursor.get_untracked()), format!("{cursor:?}"));
    assert!(unsaved(&file));
    test.app.show(file.id);
    test.settle();
    test.control("z");
    assert_eq!(text(&file), "// left\nfn main() {}\n");
}
