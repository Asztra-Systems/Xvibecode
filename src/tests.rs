//! The whole window without a screen, over folders that are thrown away.

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Point as Place};
use floem::Clipboard;
use floem::ViewId;
use floem::diagnostics::DiagnosticKind;
use floem::event::{Event, WindowEvent};
use floem::headless::HeadlessHarness;
use floem::kurbo::{Point, Rect, Vec2};
use floem::prelude::*;
use floem::ui_events::keyboard::Code;
use floem::ui_events::pointer::{
    PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerState, PointerType,
};
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::selection::{SelRegion, Selection};
use floem::window::Theme;
use tempfile::TempDir;
use xvc_core::{GroupKey, Layout, Side, Target};

use crate::app::{App, Closing, Loss, Question, Root, Shown};
use crate::disk::{self, Trouble};
use crate::editor::OpenFile;
use crate::prefs::Prefs;
use crate::terminal::{State, Terminal, shells};
use crate::theme::ACCENTS;
use crate::window;

mod explorer;
mod finding;
mod recovery;
mod source;
mod watch;

const CONTROL: Modifiers = Modifiers::CONTROL;

struct Test {
    app: App,
    window: HeadlessHarness,
    folder: TempDir,
}

impl Test {
    /// `left/app` and `right/app`, each with its own `src/main.rs`, both open.
    fn new() -> Self {
        let mut test = Self::with_folders();
        test.open(&["left/app", "right/app"]);
        test
    }

    /// The same before they are open.
    fn with_folders() -> Self {
        let folder = tempfile::tempdir().unwrap();
        for side in ["left", "right"] {
            let app = folder.path().join(side).join("app");
            fs::create_dir_all(app.join("src/deeper")).unwrap();
            fs::create_dir_all(app.join(".git")).unwrap();
            fs::write(app.join("src/main.rs"), format!("// {side}\nfn main() {{}}\n")).unwrap();
            fs::write(app.join("notes é ✓.txt"), format!("{side}\r\nnotes\r\n")).unwrap();
        }
        Self::over(folder)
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
        // A button wants to know which key it is, and Floem offers Escape to every view for its code.
        let code = match &key {
            Key::Named(NamedKey::Enter) => Code::Enter,
            Key::Named(NamedKey::Escape) => Code::Escape,
            Key::Character(space) if space == " " => Code::Space,
            _ => Code::Unidentified,
        };
        self.window.key_down(key.clone(), code, modifiers);
        // By the time it comes up there can be a question that it brought.
        self.settle();
        self.window.key_up(key, code, modifiers);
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
        let end = Instant::now() + Duration::from_secs(60);
        while !is_so() {
            assert!(Instant::now() < end, "waited in vain");
            std::thread::sleep(Duration::from_millis(5));
            self.settle();
        }
    }

    /// As another program does it, once a save has written its "a" and before the window has heard of that.
    #[track_caller]
    fn rename_once_saved(&self, from: &str, to: &str) {
        let (from, to) = (self.path(from), self.path(to));
        let end = Instant::now() + Duration::from_secs(20);
        while !fs::read(&from).is_ok_and(|text| text.starts_with(b"a//")) || fs::rename(&from, &to).is_err() {
            assert!(Instant::now() < end, "waited in vain");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Type a command where the keyboard is.
    fn command(&mut self, text: &str) {
        self.write(text);
        self.key(Key::Named(NamedKey::Enter), Modifiers::default());
    }

    /// Where the name of a tab is.
    fn name_of(&self, tab: u64) -> Point {
        let place = self.app.tab_view(tab).expect("a tab").visual_rect();
        Point::new(place.x0 + 30.0, place.center().y)
    }

    fn group(&self, tab: u64) -> GroupKey {
        self.app.layout.with_untracked(|layout| layout.group_of(tab).unwrap().key)
    }

    /// The group that a tab is in, in the window.
    fn place(&self, tab: u64) -> Rect {
        let origin = self.app.work.get_untracked().unwrap().visual_rect().origin().to_vec2();
        self.app.places.get_untracked().group(self.group(tab)).expect("it is shown") + origin
    }

    /// Pull a tab to a point and hold it there.
    fn pull(&mut self, tab: u64, to: Point) {
        let from = self.name_of(tab);
        self.window.pointer_down(from.x, from.y);
        for step in 1..=4 {
            let at = from.lerp(to, f64::from(step) / 4.0);
            self.window.pointer_move(at.x, at.y);
        }
        self.settle();
    }

    fn drag(&mut self, tab: u64, to: Point) {
        self.pull(tab, to);
        self.window.pointer_up(to.x, to.y);
        self.settle();
    }

    /// The point of a group that belongs to one of its sides.
    fn side(&self, tab: u64, side: Side) -> Point {
        let place = self.place(tab);
        let (middle, half) = (place.center() + Vec2::new(0.0, 20.0), place.size() / 2.0);
        match side {
            Side::Left => Point::new(middle.x - half.width * 0.8, middle.y),
            Side::Right => Point::new(middle.x + half.width * 0.8, middle.y),
            Side::Above => Point::new(middle.x, place.y0 + 60.0),
            Side::Below => Point::new(middle.x, place.y1 - 40.0),
        }
    }

    fn tabs(&self, are_below: bool) -> Vec<u64> {
        self.app.layout.with_untracked(|layout| {
            let groups = layout.groups().into_iter().filter(|group| layout.is_at_bottom(group.key) == are_below);
            groups.flat_map(|group| group.tabs.clone()).collect()
        })
    }

    fn above(&self) -> Vec<u64> {
        self.tabs(false)
    }

    fn below(&self) -> Vec<u64> {
        self.tabs(true)
    }

    fn shows_bottom(&self) -> bool {
        self.app.layout.with_untracked(Layout::shows_bottom)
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
    assert_eq!(test.above().len(), 2);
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
fn what_is_undone_during_a_save_is_not_lost_with_its_tab() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    let file = test.file("left/app", "src/main.rs");
    test.write("a");
    file.save(|_| ());
    test.window.key_press(Key::Character("z".into()), Code::Unidentified, CONTROL);
    assert_eq!(text(&file), "// left\nfn main() {}\n");
    assert!(!test.app.close(Closing::Tab(file.id)), "the disk is about to have something else");
    test.app.save_and_close();
    test.settle();
    assert_eq!(test.disk("left/app/src/main.rs"), "// left\nfn main() {}\n");
    assert!(test.above().is_empty());
}

#[test]
fn a_file_that_is_renamed_during_a_save_is_saved_once_at_a_time() {
    let mut test = Test::new();
    let (file, told) = (test.file("left/app", "src/main.rs"), Rc::new(RefCell::new(Vec::new())));
    for letter in ["a", "b"] {
        // A key would also let the window hear of the first save, if that is done by then.
        file.editor().unwrap().receive_char(letter);
        let told = told.clone();
        file.save(move |is_saved| told.borrow_mut().push(is_saved));
    }
    test.rename_once_saved("left/app/src/main.rs", "left/app/src/other.rs");
    file.follow((file.path.get_untracked().with_file_name("other.rs"), file.root.get_untracked()));
    test.settle();
    assert_eq!((file.trouble.get_untracked(), unsaved(&file)), (None, false));
    assert_eq!(test.disk("left/app/src/other.rs"), "ab// left\nfn main() {}\n");
    assert!(!test.path("left/app/src/main.rs").exists());
    assert_eq!(*told.borrow(), [true, true], "both hear of it once all of it is on disk");
}

#[test]
fn a_save_that_comes_too_late_for_a_rename_goes_along() {
    let mut test = Test::new();
    let (file, told) = (test.file("left/app", "src/main.rs"), Rc::new(Cell::new(None)));
    test.write("a");
    fs::rename(test.path("left/app/src/main.rs"), test.path("left/app/src/other.rs")).unwrap();
    let answer = told.clone();
    file.save(move |is_saved| answer.set(Some(is_saved)));
    file.follow((file.path.get_untracked().with_file_name("other.rs"), file.root.get_untracked()));
    test.settle();
    assert_eq!((file.trouble.get_untracked(), unsaved(&file), told.get()), (None, false, Some(true)));
    assert_eq!(test.disk("left/app/src/other.rs"), "a// left\nfn main() {}\n");
    assert!(!test.path("left/app/src/main.rs").exists());
}

#[test]
fn a_file_that_is_renamed_during_a_save_is_not_written_without_need() {
    let mut test = Test::new();
    let (file, told) = (test.file("left/app", "src/main.rs"), Rc::new(RefCell::new(Vec::new())));
    test.window.key_press(Key::Character("a".into()), Code::Unidentified, Modifiers::default());
    for _ in 0..2 {
        let told = told.clone();
        file.save(move |is_saved| told.borrow_mut().push(is_saved));
    }
    test.rename_once_saved("left/app/src/main.rs", "left/app/src/other.rs");
    let written = |test: &Test| fs::metadata(test.path("left/app/src/other.rs")).unwrap().modified().unwrap();
    let before = written(&test);
    file.follow((file.path.get_untracked().with_file_name("other.rs"), file.root.get_untracked()));
    test.settle();
    assert_eq!(written(&test), before, "the first save has written all of it");
    assert_eq!((file.trouble.get_untracked(), unsaved(&file)), (None, false));
    assert_eq!(*told.borrow(), [true, true]);
}

#[test]
fn a_file_that_is_renamed_twice_during_a_save_is_known_by_its_new_name() {
    let mut test = Test::new();
    let (file, root) = (test.file("left/app", "src/main.rs"), test.root("left/app"));
    let place = |name: &str| (root.path.join("src").join(name), root.id);
    test.window.key_press(Key::Character("a".into()), Code::Unidentified, Modifiers::default());
    file.save(|_| ());
    test.rename_once_saved("left/app/src/main.rs", "left/app/src/other.rs");
    file.follow(place("other.rs"));
    assert_eq!(file.path.get_untracked(), place("other.rs").0, "or it would be opened a second time");
    assert!(!file.is_held(), "or nobody would look where it went from there");
    fs::rename(test.path("left/app/src/other.rs"), test.path("left/app/src/third.rs")).unwrap();
    file.follow(place("third.rs"));
    test.settle();
    assert_eq!((file.path.get_untracked(), file.trouble.get_untracked()), (place("third.rs").0, None));
    test.write("b");
    test.control("s");
    assert_eq!(test.disk("left/app/src/third.rs"), "ab// left\nfn main() {}\n");
    assert!(!unsaved(&file));
}

#[test]
fn a_save_of_what_was_undone_does_not_get_in_the_way_of_a_pull() {
    let mut test = Test::new();
    let (file, told) = (test.file("left/app", "src/main.rs"), Rc::new(Cell::new(None)));
    file.hold(|| ());
    test.write("a");
    let tell = told.clone();
    file.save(move |is_saved| tell.set(Some(is_saved)));
    test.control("z");
    fs::write(test.path("left/app/src/main.rs"), "pulled\n").unwrap();
    file.release(None);
    test.settle();
    assert_eq!((text(&file).as_str(), file.trouble.get_untracked()), ("pulled\n", None));
    assert_eq!(told.get(), Some(true));
}

#[test]
fn a_file_can_be_closed_before_it_is_let_go_of() {
    let mut test = Test::new();
    let root = test.root("left/app");
    let path = root.path.join("src").join("main.rs");
    let open = || OpenFile::new(test.app.scope.create_child(), root.id, path.clone(), disk::load(&path).unwrap());
    // Git holds it.
    let held = open();
    held.hold(|| ());
    held.close();
    held.release(None);
    // It is renamed elsewhere, and the first of two saves has not ended.
    let renamed = open();
    renamed.save(|_| ());
    renamed.save(|_| ());
    renamed.follow((path.with_file_name("other.rs"), root.id));
    renamed.close();
    test.settle();
    assert!(!test.path("left/app/src/other.rs").exists());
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
    assert_eq!((test.roots().len(), test.above().len()), (2, 2));
    test.write("R");
    assert_eq!(text(&right), "R// right\nfn main() {}\n", "the keyboard is back in the editor");

    // A save that fails keeps all of it open.
    fs::write(test.path("left/app/src/main.rs"), "theirs").unwrap();
    test.app.close(Closing::Root(root));
    test.app.save_and_close();
    test.settle();
    assert_eq!((test.roots().len(), text(&left).as_str()), (2, "L// left\nfn main() {}\n"));
    assert_eq!(test.app.current.get_untracked(), Some(left.id));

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
    assert_eq!(test.app.current.get_untracked(), Some(right.id));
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

/// Whoever cancels has taken the answer back, also when a save that it began ends later.
#[test]
fn an_answer_that_was_taken_back_does_not_close_the_window_later() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    let left = test.file("left/app", "src/main.rs");
    let right = test.file("right/app", "src/main.rs");
    test.app.show(left.id);
    test.settle();
    test.write("L");
    assert!(!test.app.close(Closing::Window));
    test.app.save_and_close();
    // The save has not come back yet.
    test.app.cancel_question();
    right.insert("R");
    assert!(!test.app.close(Closing::Window));
    test.settle();
    assert_eq!(test.disk("left/app/src/main.rs"), "L// left\nfn main() {}\n", "what was asked for is saved");
    assert!(!test.window.is_window_closed() && test.is_asked(), "this question has no answer yet");
    assert!(unsaved(&right));
    assert_eq!(test.disk("right/app/src/main.rs"), "// right\nfn main() {}\n");

    // Its own answer counts, for all that is unsaved by then.
    test.app.save_and_close();
    left.insert("M");
    test.settle();
    assert!(!test.window.is_window_closed(), "something was typed since");
    assert!(unsaved(&left) && !unsaved(&right));
    assert!(!test.app.close(Closing::Window));
    test.app.save_and_close();
    test.settle();
    assert!(test.window.is_window_closed());
    assert_eq!(test.disk("left/app/src/main.rs"), "ML// left\nfn main() {}\n");
    assert_eq!(test.disk("right/app/src/main.rs"), "R// right\nfn main() {}\n");
}

#[test]
fn only_what_a_question_named_is_discarded() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    let left = test.file("left/app", "src/main.rs");
    let right = test.file("right/app", "src/main.rs");
    test.app.show(left.id);
    test.settle();
    test.write("L");
    for file in [&right, &left] {
        assert!(!test.app.close(Closing::Window));
        file.insert("n");
        test.app.close_anyway();
        test.settle();
        assert!(!test.window.is_window_closed() && test.is_asked(), "it is asked about that as well");
        test.app.cancel_question();
    }
    assert!(!test.app.close(Closing::Window));
    test.app.close_anyway();
    test.settle();
    assert!(test.window.is_window_closed());
    assert_eq!(test.disk("left/app/src/main.rs"), "// left\nfn main() {}\n");
}

#[test]
fn a_window_stays_open_for_files_that_move_behind_its_question() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    test.file("left/app", "src/main.rs");
    test.write("L");
    test.choose("right/app", "src/main.rs");
    test.key(Key::Named(NamedKey::F2), Modifiers::default());
    test.write("other");
    let naming = test.app.tree.naming.get_untracked().expect("a name to type");
    assert!(!test.app.close(Closing::Window));
    test.app.finish_naming(&naming, false);
    assert!(test.app.is_busy_with_files());
    test.app.close_anyway();
    assert!(!test.is_asked());
    assert!(test.notice().contains("The window stays open"), "{}", test.notice());
    test.settle();
    assert!(!test.window.is_window_closed());
    assert!(test.path("right/app/src/other.rs").exists());
    // Nothing is in the way any more.
    assert!(!test.app.close(Closing::Window));
    test.app.close_anyway();
    test.settle();
    assert!(test.window.is_window_closed());
}

/// What Windows calls a failure ends the program in the library that draws. The function that keeps it from that comes
/// from another library, so only the program itself can tell that it is the one that is called.
#[cfg(windows)]
#[test]
#[allow(unsafe_code)]
fn a_picture_that_is_not_shown_ends_nothing() {
    use windows_sys::Win32::Graphics::OpenGL::SwapBuffers;
    // SAFETY: without a window there is nothing to do.
    assert_eq!(unsafe { SwapBuffers(std::ptr::null_mut()) }, 1);
}

#[test]
fn what_was_asked_of_a_closed_folder_is_dropped() {
    let mut test = Test::new();
    let root = test.root("left/app");
    test.app.open_file(&root, root.path.join("src").join("main.rs"));
    test.app.tree.read(&root, vec![root.path.join("src")]);
    test.app.close(Closing::Root(root.id));
    test.settle();
    assert_eq!(test.above().len(), 0);
    assert_eq!(test.app.tree.open_folders(), [test.root("right/app").path.clone()]);
}

#[test]
fn undo_goes_back_step_by_step() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("ab");
    test.key(Key::Named(NamedKey::End), Modifiers::default());
    test.write("cd");
    test.window.advance_clock(Duration::from_millis(1100));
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
fn tab_and_shift_tab_move_lines_by_the_steps_of_the_file() {
    let mut test = Test::new();
    let (plain, back) = (Modifiers::default(), Modifiers::SHIFT);
    let tabs = "if:\n\tone\n\t\ttwo\n";
    // The text, what is selected, the keys, and both afterwards.
    let cases = [
        // A file without steps gets four spaces, and a blank line none.
        ("one\r\n\r\ntwo\r\n", (0, 12), plain, "    one\r\n\r\n    two\r\n", (0, 20)),
        ("one\n", (1, 1), plain, "o   ne\n", (4, 4)),
        ("one\n", (4, 4), back, "one\n", (4, 4)),
        (tabs, (4, 15), plain, "if:\n\t\tone\n\t\t\ttwo\n", (4, 17)),
        (tabs, (4, 15), back, "if:\none\n\ttwo\n", (4, 13)),
        (tabs, (12, 12), back, "if:\n\tone\n\ttwo\n", (11, 11)),
        (tabs, (3, 3), plain, "if:\t\n\tone\n\t\ttwo\n", (4, 4)),
        // The selection ends where the last line begins, so that one stays.
        ("a:\n  b:\n    c\nd\n", (0, 14), plain, "  a:\n    b:\n      c\nd\n", (0, 20)),
        // Only a part of a line, and one that is between two steps.
        ("{\n    one\n  two\n}", (7, 8), plain, "{\n        one\n  two\n}", (11, 12)),
        ("{\n    one\n      two\n}", (18, 19), back, "{\n    one\n    two\n}", (16, 17)),
        // It ends behind a letter of two bytes, or within the space that goes away.
        ("a café b\n", (2, 7), plain, "    a café b\n", (6, 11)),
        ("    café", (4, 9), back, "café", (0, 5)),
        ("    a\n    b\n", (2, 8), back, "a\nb\n", (0, 2)),
        // The space before the lines of a comment is no step.
        ("/*\n * é\n */\nx\n", (13, 13), plain, "/*\n * é\n */\n    x\n", (17, 17)),
    ];
    for (number, (before, selected, keys, after, then)) in cases.into_iter().enumerate() {
        fs::write(test.path(&format!("left/app/{number}.txt")), before).unwrap();
        let file = test.file("left/app", &format!("{number}.txt"));
        file.select(selected.0, selected.1);
        test.key(Key::Named(NamedKey::Tab), keys);
        assert_eq!((text(&file).as_str(), file.selected()), (after, Some(then)), "{number}");
        test.control("z");
        assert_eq!((text(&file).as_str(), unsaved(&file)), (before, false), "{number}");
    }
    // What was selected upward goes on from there.
    let file = test.file("left/app", "3.txt");
    file.select(15, 4);
    test.key(Key::Named(NamedKey::Tab), plain);
    test.key(Key::Named(NamedKey::ArrowDown), back);
    assert_eq!(file.selected(), Some((10, 17)));
    // Each line keeps its own ending, however often.
    fs::write(test.path("left/app/ends.txt"), "a\nb\r\n\r\nc\r\n").unwrap();
    let file = test.file("left/app", "ends.txt");
    file.select(0, 10);
    for (keys, expected) in [
        (plain, "    a\n    b\r\n\r\n    c\r\n"),
        (plain, "        a\n        b\r\n\r\n        c\r\n"),
        (back, "    a\n    b\r\n\r\n    c\r\n"),
    ] {
        test.key(Key::Named(NamedKey::Tab), keys);
        assert_eq!((text(&file).as_str(), file.selected()), (expected, Some((0, expected.len()))));
    }
    // Several places at once: what is selected in two lines, and two carets.
    fs::write(test.path("left/app/more.txt"), "one two\nthree\nfour\n").unwrap();
    let file = test.file("left/app", "more.txt");
    let choose = |places: [(usize, usize); 2]| {
        let mut all = Selection::new();
        for (start, end) in places {
            all.add_region(SelRegion::new(start, end, CursorAffinity::Backward, None));
        }
        file.editor().unwrap().cursor.set(Cursor::new(CursorMode::Insert(all), None, None));
    };
    let chosen = || match file.editor().unwrap().cursor.get_untracked().mode {
        CursorMode::Insert(all) => all.regions().iter().map(|region| (region.start, region.end)).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    choose([(0, 3), (18, 14)]);
    test.key(Key::Named(NamedKey::Tab), plain);
    assert_eq!((text(&file).as_str(), chosen()), ("    one two\nthree\n    four\n", vec![(0, 7), (26, 18)]));
    test.control("z");
    choose([(1, 1), (8, 8)]);
    test.key(Key::Named(NamedKey::Tab), plain);
    assert_eq!((text(&file).as_str(), chosen()), ("o   ne two\n    three\nfour\n", vec![(4, 4), (15, 15)]));
    test.control("z");
    assert_eq!(text(&file), "one two\nthree\nfour\n");
}

#[test]
fn only_the_caret_with_the_keyboard_blinks() {
    let mut test = Test::new();
    let files = [test.file("left/app", "src/main.rs"), test.file("left/app", "notes é ✓.txt")];
    let blinks =
        || files.each_ref().map(|file| file.editor().unwrap().cursor_info.blink_timer.get_untracked().is_some());
    assert_eq!(blinks(), [false, true]);
    // Also when the other text changes and its caret with it.
    files[0].select(3, 3);
    test.settle();
    assert_eq!(blinks(), [false, true]);
    test.file("left/app", "src/main.rs");
    assert_eq!(blinks(), [true, false]);
    test.terminal("left/app");
    assert_eq!(blinks(), [false, false]);
    test.file("left/app", "notes é ✓.txt");
    assert_eq!(blinks(), [false, true]);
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
    assert_eq!(file.path.get_untracked(), src.join("main.rs"));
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
    assert_eq!(test.above().len(), 0);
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

    // The second folder: Enter goes to it in the tree. A press between the rows of the menu and
    // its edge chooses nothing, and leaves it the keyboard.
    for (x, y) in [(70.0, 23.0), (60.0, 45.0)] {
        test.window.click(x, y);
        test.settle();
        assert!(is_open(&test));
    }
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
    assert_eq!(terminal.folder.get_untracked(), folder);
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
    // After what makes a file and a folder.
    test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
    test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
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
    test.app.toggle_bottom();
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
    assert_eq!(test.below(), [left.id, right.id]);
    let file = test.file("left/app", "src/main.rs");
    test.write("x");
    assert_eq!(text(&file), "x// left\nfn main() {}\n", "typing goes to the file now");

    // Into the tabs, below again, and out of sight.
    test.app.move_across(left.id);
    test.settle();
    assert_eq!((test.above(), test.below()), (vec![file.id, left.id], vec![right.id]));
    test.command(&format!("echo {}-main", variable("SIDE")));
    test.wait_for(|| screen(&left).contains("one-main"));
    test.app.move_across(left.id);
    test.settle();
    assert_eq!(test.app.current.get_untracked(), Some(left.id));
    assert_eq!(test.app.active_file_untracked().map(|front| front.id), Some(file.id), "it is in front again above");
    test.command(&format!("echo {}-below", variable("SIDE")));
    test.app.toggle_bottom();
    test.settle();
    assert!(!test.shows_bottom());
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
    assert!(!test.is_asked() && test.app.terminals().is_empty() && !test.shows_bottom());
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
    let Some(Question::Close(Loss { files, terminals, .. })) = test.app.question.get_untracked() else {
        panic!("not asked")
    };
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
    assert_eq!(test.below(), [right.id]);
    assert!(right.is_live());
}

#[test]
fn a_flood_arrives_complete_and_only_its_end_is_kept() {
    let mut test = Test::new();
    let terminal = test.terminal("left/app");
    test.app.toggle_bottom();
    test.settle();
    // From a file, as a shell that prints line by line takes minutes for so many beside other work.
    let count = 20_000;
    let flood: String = (1..=count).map(|line| format!("line {line}.\r\n")).collect();
    fs::write(test.path("left/app/flood"), flood).unwrap();
    terminal.send(if cfg!(windows) { b"type flood\r".to_vec() } else { b"cat flood\r".to_vec() });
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
    assert!(unsaved(&file) && !test.is_asked() && !file.find.is_open.get_untracked());
    assert!(test.app.sidebar.get_untracked() && terminal.has_keyboard.get_untracked());
    // One that waits is interrupted, and the shell goes on.
    test.control("c");
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    test.command(if cfg!(windows) { "ping -n 300 127.0.0.1" } else { "echo 127.0.0.1; sleep 300" });
    test.wait_for(|| screen(&terminal).matches("127.0.0.1").count() > 1);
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
        test.app.go_to_bottom();
        test.settle();
        (test.shows_bottom(), terminal.has_keyboard.get_untracked())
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
    test.app.new_terminal(Default::default(), Shown::Nearby);
    test.settle();
    assert!(test.app.menu.with_untracked(Option::is_some) && test.app.terminals().is_empty());
    test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    let folders = |test: &Test| test.app.terminals().iter().map(|terminal| terminal.root).collect::<Vec<_>>();
    assert_eq!(folders(&test), [roots[1].id]);
    test.file("left/app", "src/main.rs");
    test.app.new_terminal(Default::default(), Shown::Nearby);
    test.settle();
    assert_eq!(folders(&test), [roots[1].id, roots[0].id]);
    test.app.show(test.app.terminals()[0].id);
    test.settle();
    test.app.new_terminal(Default::default(), Shown::Nearby);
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
    assert!(std::ptr::eq(xvc_core::palette(), &test.app.colors().palette), "a new window has its own colors");
    let file = test.file("left/app", "src/main.rs");
    test.write("ab");
    test.key(Key::Named(NamedKey::ArrowRight), Modifiers::SHIFT);
    let cursor = file.editor().unwrap().cursor.get_untracked();
    let (left, right) = (test.terminal("left/app"), test.terminal("right/app"));
    test.command(&set("KEPT", "still-here"));
    let tabs = (test.above(), test.below());
    for accent in &ACCENTS {
        for _ in 0..2 {
            test.app.choose_accent(accent);
            test.app.switch_theme();
            test.settle();
            let colors = accent.colors(test.app.theme.get_untracked());
            assert!(std::ptr::eq(test.app.colors(), colors));
            assert!(std::ptr::eq(xvc_core::palette(), &colors.palette));
            for terminal in [&left, &right] {
                assert!(terminal.is_live() && std::ptr::eq(*terminal.shared.colors.lock().unwrap(), colors));
            }
        }
    }
    assert_eq!((test.above(), test.below()), tabs);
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

#[test]
fn a_grip_moves_with_the_arrow_keys_and_a_press_leaves_the_keyboard_alone() {
    let mut test = Test::new();
    let left = test.file("left/app", "src/main.rs");
    let below = test.file("left/app", "notes é ✓.txt");
    let right = test.file("right/app", "src/main.rs");
    test.app.move_tab(right.id, Target::Beside(test.group(left.id), Side::Right));
    test.app.move_across(below.id);
    test.settle();
    // Each is before the group of a tab, and a press is seldom quite in its middle.
    let (beside, above) = (Vec2::new(-2.0, 60.0), Vec2::new(60.0, -2.0));
    let (across, down) = ((NamedKey::ArrowRight, NamedKey::ArrowLeft), (NamedKey::ArrowDown, NamedKey::ArrowUp));
    for (name, tab, press, (on, back), step) in [
        ("beside the explorer", left.id, beside, across, Vec2::new(16.0, 0.0)),
        ("between two groups", right.id, beside, across, Vec2::new(16.0, 0.0)),
        ("above the bottom", below.id, above, down, Vec2::new(0.0, 16.0)),
    ] {
        let place = test.place(tab);
        let at = place.origin() + press;
        let grip = test.window.element_id_at(at.x, at.y).unwrap();
        test.app.show(right.id);
        test.settle();
        test.window.click(at.x, at.y);
        test.settle();
        assert_eq!(test.place(tab), place, "{name}, after a press");
        test.write("x");
        assert!(text(&right).starts_with('x'), "{name}: the file has the keyboard");
        test.control("z");

        // From the explorer the Tab key gets to it backwards, as it writes in the file that comes
        // next. The one above the bottom is between two files.
        if tab == below.id {
            grip.owning_id().request_focus()
        } else {
            test.app.tree.focus()
        }
        test.settle();
        for _ in 0..40 {
            if !test.window.is_focused(grip) {
                test.window.key_press(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::SHIFT);
                test.settle();
            }
        }
        assert!(test.window.is_focused(grip), "{name}: it has the keyboard");
        test.key(Key::Named(on), Modifiers::default());
        assert_eq!(test.place(tab).origin(), place.origin() + step, "{name}");
        test.key(Key::Named(back), Modifiers::default());
        assert_eq!(test.place(tab), place, "{name}");
    }
}

#[test]
fn what_comes_up_while_something_is_held_keeps_the_keyboard() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    let (left, right) = (test.file("left/app", "src/main.rs"), test.file("right/app", "src/main.rs"));
    test.app.move_tab(right.id, Target::Beside(test.group(left.id), Side::Right));
    test.settle();
    test.write("R");
    let hold = |test: &mut Test, from: Point, to: Point| {
        test.window.pointer_down(from.x, from.y);
        for step in 1..=4 {
            let at = from.lerp(to, f64::from(step) / 4.0);
            test.window.pointer_move(at.x, at.y);
        }
        test.settle();
    };
    let (beside, nowhere) = (Vec2::new(-2.0, 60.0), Point::new(500.0, 20.0));
    let [explorer, divider] = [left.id, right.id].map(|tab| test.place(tab).origin() + beside);
    // A question comes up by itself as well, as when a file is in the way of another.
    let come_up: [fn(&Test); 3] = [
        |test| assert!(!test.app.close(Closing::Window)),
        |test| test.app.open_move_menu(),
        |test| test.app.quick.open(test.app),
    ];
    let tab = test.name_of(left.id);
    for (what, from, to) in
        [("the explorer", explorer, explorer), ("a divider", divider, divider), ("a tab", tab, nowhere)]
    {
        for (name, come_up) in ["a question", "the menu", "the search for a file"].into_iter().zip(come_up) {
            hold(&mut test, from, to);
            come_up(&test);
            test.settle();
            test.window.pointer_up(to.x, to.y);
            test.settle();
            test.write("x");
            assert_eq!(text(&right), "R// right\nfn main() {}\n", "{name}, {what}");
            test.key(Key::Named(NamedKey::Escape), Modifiers::default());
            test.write("y");
            assert_eq!(text(&right), "Ry// right\nfn main() {}\n", "{name}, {what}: it has the keyboard again");
            test.key(Key::Named(NamedKey::Backspace), Modifiers::default());
        }
    }
    // A file in the explorer. Enter is the answer.
    let from = test.app.tree.point_of(&test.root("left/app").path.join("notes é ✓.txt"));
    hold(&mut test, from, nowhere);
    assert!(!test.app.close(Closing::Tab(right.id)));
    test.settle();
    test.window.pointer_up(nowhere.x, nowhere.y);
    test.settle();
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert_eq!((test.is_asked(), test.disk("right/app/src/main.rs").as_str()), (false, "R// right\nfn main() {}\n"));
}

/// This view and all that are in it.
fn views(view: ViewId) -> usize {
    1 + view.children().into_iter().map(views).sum::<usize>()
}

#[test]
fn a_file_and_a_shell_are_moved_to_every_side_and_stay_the_same() {
    let mut test = Test::new();
    let lines: String = (1..=300).map(|line| format!("line {line}\n")).collect();
    fs::write(test.path("left/app/src/main.rs"), &lines).unwrap();
    let other = test.file("right/app", "src/main.rs");
    let file = test.file("left/app", "src/main.rs");
    test.write("mine ");
    let terminal = test.terminal("left/app");
    test.command(&set("KEPT", "same-shell"));
    test.app.show(file.id);
    test.settle();
    file.select(5, 9);
    test.settle();
    test.window.scroll_down(600.0, 200.0, 900.0);
    test.settle();
    let editor = file.editor().unwrap();
    let state = || {
        let cursor = format!("{:?}", editor.cursor.get_untracked().mode);
        (cursor, editor.viewport.get_untracked().y0, editor.editor_view_id.get_untracked(), text(&file))
    };
    let (before, screen_view) = (state(), terminal.view.get());
    assert!(before.1 > 0.0);
    let count = views(test.app.window_view());
    for round in 0..3 {
        for side in Side::ALL {
            for tab in [file.id, terminal.id] {
                test.drag(tab, test.side(other.id, side));
                assert_eq!(test.group(tab), test.app.layout.with_untracked(|layout| layout.in_use().key));
                assert_ne!(test.group(tab), test.group(other.id), "{side:?} in round {round}");
                assert_eq!(state(), before, "{side:?} in round {round}");
            }
            assert!(terminal.has_keyboard.get_untracked(), "it is where the last tab went");
            // Back into one group.
            for tab in [file.id, terminal.id] {
                test.drag(tab, test.place(other.id).center() + Vec2::new(0.0, 20.0));
                assert_eq!(test.group(tab), test.group(other.id));
            }
            test.app.show(file.id);
            test.settle();
            assert_eq!(state(), before);
        }
    }
    assert!(Rc::ptr_eq(&file, &test.app.active_file_untracked().unwrap()));
    assert_eq!(terminal.view.get(), screen_view, "the view is never made anew");
    test.app.reset_layout();
    test.settle();
    assert_eq!((test.above(), test.below()), (vec![other.id, file.id], vec![terminal.id]));
    assert_eq!(views(test.app.window_view()), count, "nothing is left of all the groups there were");
    test.app.show(terminal.id);
    test.settle();
    test.command(&format!("echo {}", variable("KEPT")));
    test.wait_for(|| screen(&terminal).matches("same-shell").count() > 1);
    test.app.show(file.id);
    test.settle();
    test.control("z");
    assert_eq!(text(&file), lines, "undo knows everything from before");
}

#[test]
fn a_tab_that_is_held_can_be_let_go_of_without_moving() {
    let mut test = Test::new();
    let (left, right) = (test.file("left/app", "src/main.rs"), test.file("right/app", "src/main.rs"));
    let layout = |test: &Test| test.app.layout.get_untracked();
    let before = layout(&test);
    // Escape, and nothing that is typed before it arrives anywhere.
    let side = test.side(right.id, Side::Right);
    test.pull(left.id, side);
    assert_eq!(test.app.held(), Some(left.id));
    assert!(matches!(test.app.aim(Some(left.id), side), Some((Target::Beside(_, Side::Right), _))));
    test.write("x");
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    assert_eq!(test.app.held(), None);
    let end = test.side(right.id, Side::Left);
    test.window.pointer_move(end.x, end.y);
    test.settle();
    assert_eq!(test.app.held(), None, "it does not come back");
    test.window.pointer_up(end.x, end.y);
    test.settle();
    assert_eq!(layout(&test), before);
    test.write("1");
    assert_eq!(text(&right), "1// right\nfn main() {}\n", "the keyboard is where it was");
    // Outside of the groups.
    for outside in [Point::new(100.0, 300.0), Point::new(500.0, 20.0), Point::new(-50.0, 900.0)] {
        test.pull(left.id, outside);
        assert_eq!(test.app.aim(Some(left.id), outside), None);
        test.window.pointer_up(outside.x, outside.y);
        test.settle();
        assert_eq!(layout(&test), before);
    }
    // Escape while the pointer is still on the tab it came from: that is no press on it.
    let name = test.name_of(left.id);
    test.pull(left.id, name + Vec2::new(20.0, 3.0));
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    test.window.pointer_up(name.x + 20.0, name.y + 3.0);
    test.settle();
    assert_eq!(layout(&test), before);
    // The window goes to the back.
    test.pull(left.id, test.side(right.id, Side::Right));
    test.window.dispatch_event(Event::Window(WindowEvent::FocusLost));
    test.settle();
    assert_eq!(test.app.held(), None);
    test.window.pointer_up(10.0, 10.0);
    test.settle();
    test.write("2");
    assert_eq!((layout(&test), text(&right).starts_with("12//")), (before, true));
}

#[test]
fn a_tab_that_can_be_held_no_longer_is_let_go_of() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    let (left, right) = (test.file("left/app", "src/main.rs"), test.file("right/app", "src/main.rs"));
    let side = test.side(right.id, Side::Right);
    test.pull(left.id, side);
    test.app.tab_view(left.id).unwrap().release_pointer_capture(PointerId::PRIMARY);
    test.settle();
    test.window.pointer_move(side.x + 1.0, side.y);
    assert_eq!(test.app.held(), None, "something else has the pointer");
    test.window.pointer_up(side.x, side.y);
    test.settle();
    test.write("1");
    assert_eq!((test.group(left.id), text(&right).starts_with("1//")), (test.group(right.id), true));

    test.pull(left.id, side);
    test.app.close(Closing::Tab(left.id));
    test.settle();
    assert_eq!(test.app.held(), None, "it is closed");
    test.write("2");
    assert!(text(&right).starts_with("12//"));
    test.window.pointer_up(side.x, side.y);
    test.settle();
    assert_eq!(test.above(), [right.id]);
}

#[test]
fn a_press_that_shakes_is_no_drag() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    let (left, right) = (test.file("left/app", "src/main.rs"), test.file("right/app", "src/main.rs"));
    let name = test.name_of(left.id);
    test.window.pointer_down(name.x, name.y);
    test.window.pointer_move(name.x + 3.0, name.y + 3.0);
    assert_eq!(test.app.held(), None);
    test.window.pointer_up(name.x + 3.0, name.y + 3.0);
    test.settle();
    assert_eq!((test.app.current.get_untracked(), test.above()), (Some(left.id), vec![left.id, right.id]));
    // The button that closes a tab does not pull it, and does nothing if one leaves it.
    let close = test.app.tab_view(left.id).unwrap().visual_rect();
    let close = Point::new(close.x1 - 14.0, close.center().y);
    test.window.pointer_down(close.x, close.y);
    for step in 1..=5 {
        test.window.pointer_move(close.x + 60.0 * f64::from(step), close.y + 40.0 * f64::from(step));
    }
    assert_eq!(test.app.held(), None);
    test.window.pointer_up(close.x + 300.0, close.y + 200.0);
    test.settle();
    assert_eq!(test.above(), [left.id, right.id]);
    test.window.click(close.x, close.y);
    test.settle();
    assert_eq!(test.above(), [right.id]);
}

#[test]
fn tabs_change_places_along_their_row() {
    let mut test = Test::new();
    let ids = [("left/app", "src/main.rs"), ("right/app", "src/main.rs"), ("left/app", "notes é ✓.txt")]
        .map(|(root, path)| test.file(root, path).id);
    let [one, two, three] = ids;
    test.drag(one, test.name_of(three) - Vec2::new(25.0, 0.0));
    assert_eq!(test.above(), [two, one, three]);
    test.drag(three, test.name_of(two) - Vec2::new(25.0, 0.0));
    assert_eq!(test.above(), [three, two, one]);
    // The rest of the row is behind the last one.
    test.drag(three, Point::new(900.0, 66.0));
    assert_eq!((test.above(), test.app.current.get_untracked()), (vec![two, one, three], Some(three)));
}

#[test]
fn a_tab_is_moved_from_the_keyboard() {
    let mut test = Test::new();
    let (left, right) = (test.file("left/app", "src/main.rs"), test.file("right/app", "src/main.rs"));
    let choose = |test: &mut Test, downs: usize| {
        test.key(Key::Character("M".into()), CONTROL | Modifiers::SHIFT);
        assert!(test.app.menu.with_untracked(Option::is_some));
        for _ in 0..downs {
            test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
        }
        test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    };
    // Left, right, above and below.
    choose(&mut test, 1);
    assert!(test.place(left.id).x1 < test.place(right.id).x0);
    test.write("R");
    assert!(unsaved(&right), "the keyboard went with it");
    let beside = |test: &mut Test, arrow| test.key(Key::Named(arrow), CONTROL | Modifiers::ALT);
    beside(&mut test, NamedKey::ArrowLeft);
    test.write("L");
    assert_eq!(text(&left), "L// left\nfn main() {}\n");
    beside(&mut test, NamedKey::ArrowLeft);
    beside(&mut test, NamedKey::ArrowRight);
    test.write("R");
    assert_eq!(text(&right), "RR// right\nfn main() {}\n");
    // Into the one group on the left, and to the bottom.
    choose(&mut test, 0);
    assert_eq!(test.above(), [left.id, right.id]);
    test.app.move_across(right.id);
    test.settle();
    assert_eq!((test.above(), test.below()), (vec![left.id], vec![right.id]));
    test.key(Key::Character("j".into()), CONTROL);
    test.write("l");
    assert_eq!((test.shows_bottom(), text(&left).starts_with("Ll//")), (false, true));
    test.key(Key::Character("j".into()), CONTROL);
    test.write("r");
    assert_eq!((test.shows_bottom(), text(&right).starts_with("RRr//")), (true, true));
}

#[test]
fn only_the_terminal_in_use_hears_the_keyboard() {
    let mut test = Test::new();
    let (left, right) = (test.terminal("left/app"), test.terminal("right/app"));
    test.app.move_tab(right.id, Target::Beside(test.group(left.id), Side::Right));
    test.settle();
    assert_eq!(test.place(left.id).y0, test.place(right.id).y0, "both can be seen");
    let size = |terminal: &Terminal| terminal.grid.lock().columns();
    test.wait_for(|| size(&left) == size(&right));
    test.command("echo for-the-right");
    test.wait_for(|| screen(&right).matches("for-the-right").count() == 2);
    let place = test.place(left.id);
    test.window.click(place.center().x, place.center().y);
    test.settle();
    assert!(left.has_keyboard.get_untracked() && !right.has_keyboard.get_untracked());
    test.command("echo for-the-left");
    test.wait_for(|| screen(&left).matches("for-the-left").count() == 2);
    assert!(!screen(&left).contains("for-the-right") && !screen(&right).contains("for-the-left"));

    // Dragged with the mouse, both are told of their size, and the window with them.
    let before = size(&left);
    let (x, y) = (place.x1 + 4.0, place.center().y);
    test.window.pointer_down(x, y);
    test.window.pointer_move(x - 160.0, y);
    test.window.pointer_up(x - 160.0, y);
    test.settle();
    test.wait_for(|| size(&left) == before - 20 && size(&right) == before + 20);
    assert!(left.is_live() && right.is_live());
    test.app.close(Closing::Tab(left.id));
    test.app.close_anyway();
    test.settle();
    assert!(right.is_live() && right.has_keyboard.get_untracked(), "the other one has all of the room");
    test.wait_for(|| size(&right) > 2 * before);
}

#[test]
fn a_workspace_opens_again_where_it_was_and_starts_nothing() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    fs::write(test.path("right/app/gone.txt"), "soon\n").unwrap();
    let left = test.file("left/app", "src/main.rs");
    let right = test.file("right/app", "src/main.rs");
    let gone = test.file("right/app", "gone.txt");
    let shell = test.terminal("left/app");
    test.app.move_tab(right.id, Target::Beside(test.group(left.id), Side::Right));
    test.app.move_tab(shell.id, Target::Beside(test.group(right.id), Side::Below));
    test.app.move_tab(gone.id, Target::Around(Side::Below));
    test.settle();
    let divider = test.place(left.id);
    let (x, y) = (divider.x1 + 4.0, divider.center().y);
    test.window.pointer_down(x, y);
    test.window.pointer_move(x - 60.0, y);
    test.window.pointer_up(x - 60.0, y);
    test.app.show(left.id);
    test.settle();
    let places = [left.id, right.id].map(|tab| test.place(tab));
    test.app.decide_trust(&test.root("right/app"), false);
    test.settle();
    test.app.close(Closing::Window);
    test.app.close_anyway();
    test.settle();
    let record = test.disk("prefs/workspace.txt");
    assert!(record.contains("gone.txt") && !record.contains("line") && !record.contains("echo"), "{record}");
    fs::remove_file(test.path("right/app/gone.txt")).unwrap();

    let mut test = test.restart();
    assert!(test.roots().is_empty(), "only when it is asked for");
    let last = test.app.last_workspace().expect("the last workspace");
    test.app.reopen(last);
    test.settle();
    test.settle();
    assert_eq!(test.roots(), ["left/app", "right/app"]);
    assert_eq!(test.root("left/app").trust.get_untracked(), Some(true));
    assert_eq!(test.root("right/app").trust.get_untracked(), Some(false));
    assert!(test.notice().contains("gone.txt"), "{}", test.notice());
    let left = test.app.active_file_untracked().expect("the file that was in use");
    assert!(left.path.get_untracked().ends_with("left/app/src/main.rs") && text(&left).starts_with("// left"));
    let [waiting] = &test.app.terminals()[..] else { panic!("no terminal") };
    let waiting = waiting.clone();
    assert_eq!(waiting.state.get_untracked(), State::Waiting);
    let right = test.above().into_iter().find(|tab| ![left.id, waiting.id].contains(tab)).unwrap();
    assert!(test.below().is_empty());
    // The bottom is gone with its only file, so these are higher now.
    for (tab, before) in [left.id, right].into_iter().zip(places) {
        assert_eq!((test.place(tab).x0, test.place(tab).x1), (before.x0, before.x1));
    }
    test.write("x");
    assert!(unsaved(&left), "and it has the keyboard");

    // It starts when someone says so, and not without trust.
    let root = test.root("left/app");
    root.trust.set(None);
    test.app.show(waiting.id);
    test.settle();
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert!(test.is_asked() && waiting.state.get_untracked() == State::Waiting);
    let Some(Question::Trust(launch)) = test.app.question.get_untracked() else { panic!("no question") };
    test.app.trust_and_open(launch);
    test.settle();
    test.wait_for(|| waiting.is_live() && screen(&waiting).contains(['>', '$']));
    assert_eq!(test.app.terminals().len(), 1);
}

#[test]
fn a_record_that_cannot_be_used_is_not_offered() {
    let test = Test::over(tempfile::tempdir().unwrap());
    fs::create_dir_all(test.path("prefs")).unwrap();
    let root = test.folder.path().display().to_string();
    for damaged in [
        String::new(),
        "xvibecode workspace 2\nroot x\ntabs 0 0\n".into(),
        format!("root {root}\ntabs 0 0\n"),
        "xvibecode workspace 1\ntabs 0 0\n".into(),
        format!("xvibecode workspace 1\nroot {root}\ntabs 9 0\nfile a\n"),
    ] {
        fs::write(test.path("prefs/workspace.txt"), &damaged).unwrap();
        assert!(test.app.last_workspace().is_none(), "{damaged:?}");
    }
    fs::write(test.path("prefs/workspace.txt"), b"xvibecode workspace 1\nroot \xFF\ntabs 0 0\n").unwrap();
    assert!(test.app.last_workspace().is_none());
    fs::write(test.path("prefs/workspace.txt"), format!("xvibecode workspace 1\nroot {root}\ntabs 0 0\n")).unwrap();
    assert!(test.app.last_workspace().is_some());
}

#[test]
fn what_is_gone_or_elsewhere_does_not_come_back_with_a_workspace() {
    let test = Test::new();
    let secret = test.path("secret.txt");
    fs::write(&secret, "not in a folder that was open\n").unwrap();
    let root = test.root("left/app").path.clone();
    let mut test = test.restart();
    let file = root.join("src").join("main.rs");
    let secret = fs::canonicalize(&secret).unwrap();
    let layout = format!("tabs 4 3\nfile {0}\nfile {0}\nfile {1}\nother {0}\n", file.display(), secret.display());
    let missing = test.path("away").join("app");
    test.app.reopen(crate::prefs::Workspace { roots: vec![missing, root], layout });
    test.settle();
    test.settle();
    assert_eq!((test.roots(), test.above().len()), (vec!["left/app".to_owned()], 1), "one file is open once");
    assert!(test.notice().contains("away") && test.notice().contains("secret.txt"), "{}", test.notice());
}

#[test]
fn each_file_has_its_own_search() {
    let mut test = Test::new();
    let (left, right) = (test.file("left/app", "src/main.rs"), test.file("right/app", "src/main.rs"));
    test.app.move_tab(right.id, Target::Beside(test.group(left.id), Side::Right));
    test.settle();
    test.control("f");
    test.write("main");
    assert!(right.find.is_open.get_untracked() && !left.find.is_open.get_untracked());
    assert_eq!((right.selected(), left.selected()), (Some((12, 16)), Some((0, 0))));
    test.app.move_tab(right.id, Target::Beside(test.group(left.id), Side::Below));
    test.settle();
    assert!(right.find.is_open.get_untracked() && right.selected() == Some((12, 16)), "it goes with the file");
    test.control("f");
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    test.app.show(left.id);
    test.settle();
    test.control("f");
    test.settle();
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert_eq!(left.selected(), Some((11, 15)), "it starts with what was looked for last");
}

#[test]
fn every_file_that_can_be_seen_follows_the_disk() {
    let mut test = Test::new();
    let (left, right) = (test.file("left/app", "src/main.rs"), test.file("right/app", "src/main.rs"));
    test.app.move_tab(right.id, Target::Beside(test.group(left.id), Side::Right));
    test.settle();
    test.write("mine ");
    for side in ["left", "right"] {
        fs::write(test.path(side).join("app/src/main.rs"), "theirs\n").unwrap();
    }
    test.window.dispatch_event(Event::Window(WindowEvent::FocusGained));
    test.settle();
    assert_eq!(text(&left), "theirs\n");
    assert_eq!((right.trouble.get_untracked(), text(&right).starts_with("mine")), (Some(Trouble::Changed), true));
}

#[test]
fn a_file_opens_beside_the_files_and_not_beside_a_shell() {
    let mut test = Test::new();
    let left = test.file("left/app", "src/main.rs");
    let terminal = test.terminal("left/app");
    test.app.move_tab(terminal.id, Target::Beside(test.group(left.id), Side::Right));
    test.settle();
    let right = test.file("right/app", "src/main.rs");
    assert_eq!((test.group(right.id), test.above()), (test.group(left.id), vec![left.id, right.id, terminal.id]));
    // A new shell goes to the one that is in use.
    test.app.show(terminal.id);
    test.settle();
    let another = test.terminal("left/app");
    assert_eq!(test.group(another.id), test.group(terminal.id));
}

#[test]
fn a_question_has_the_keyboard_whatever_comes_to_the_front() {
    let mut test = Test::new();
    let (left, right) = (test.terminal("left/app"), test.terminal("right/app"));
    test.app.move_tab(right.id, Target::Beside(test.group(left.id), Side::Right));
    test.settle();
    // The middle button on the tab of the one that is not in use.
    let name = test.name_of(left.id);
    let middle = |test: &mut Test| {
        test.window.pointer_move(name.x, name.y);
        let pointer = PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        };
        let mut state = PointerState { count: 1, ..Default::default() };
        (state.position.x, state.position.y) = (name.x, name.y);
        let press = PointerButtonEvent { button: Some(PointerButton::Auxiliary), pointer, state };
        test.window.dispatch_event(Event::Pointer(PointerEvent::Down(press.clone())));
        test.window.dispatch_event(Event::Pointer(PointerEvent::Up(press)));
        test.settle();
    };
    middle(&mut test);
    assert!(test.is_asked() && !left.has_keyboard.get_untracked() && !right.has_keyboard.get_untracked());
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    assert!(!test.is_asked() && left.is_live() && right.has_keyboard.get_untracked(), "back to where it was");
    assert_eq!(test.app.current.get_untracked(), Some(right.id));
    // It takes the place of a menu, or nothing would have the keyboard after it.
    test.app.open_menu(crate::frame::Menu::new(Point::new(300.0, 300.0)).item("Nothing", "", || ()));
    test.settle();
    middle(&mut test);
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    assert!(!test.is_asked() && test.app.menu.with_untracked(Option::is_none) && right.has_keyboard.get_untracked());
    middle(&mut test);
    test.app.show(left.id);
    test.settle();
    assert!(!left.has_keyboard.get_untracked());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert!(!test.is_asked(), "Enter is the answer");
    assert_eq!(test.below(), [right.id]);
}
