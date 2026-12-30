//! What is done to files from the tree, and what is open while that happens.

use super::*;

use floem::event::{
    FileDragDropEvent, FileDragEnterEvent, FileDragEvent, FileDragLeaveEvent, FileDragMoveEvent, Phases, RouteKind,
};

use xvc_base::fence;

use crate::app::Ask;
use crate::clip;
use crate::files::How;

const SHIFT: Modifiers = Modifiers::SHIFT;
const NONE: Modifiers = Modifiers::empty();

impl Test {
    /// Something in the first root, chosen in the tree, which has the keyboard.
    pub fn choose(&mut self, root: &str, path: &str) {
        let root = self.root(root);
        let path = root.path.join(Path::new(path).components().collect::<PathBuf>());
        self.app.tree.reveal(&root, path);
        self.app.tree.focus();
        self.settle();
    }

    fn named(&mut self, key: NamedKey) {
        self.key(Key::Named(key), NONE);
    }

    fn asked(&self) -> Option<Ask> {
        match self.app.question.get_untracked() {
            Some(Question::Ask(ask)) => Some(ask),
            _ => None,
        }
    }

    /// Answer a question about files, as a click on that button would.
    #[track_caller]
    fn answer(&mut self, label: &str) {
        let ask = self.asked().expect("a question");
        let (_, _, action) = ask.choices.iter().find(|(own, ..)| *own == label).unwrap_or_else(|| panic!("no {label}"));
        self.app.cancel_question();
        action();
        self.settle();
    }

    fn bring(&mut self, sources: &[&str], root: &str, folder: &str, how: How) {
        let root = self.root(root);
        let folder =
            folder.split('/').filter(|part| !part.is_empty()).fold(root.path.clone(), |path, part| path.join(part));
        self.app.bring(sources.iter().map(|path| self.path(path)).collect(), &root, folder, how, || ());
        self.settle();
    }
}

#[test]
fn a_file_gets_another_name_with_the_keys_and_stays_what_it_was() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("L");
    test.choose("left/app", "src/main.rs");
    test.named(NamedKey::F2);
    let naming = test.app.tree.naming.get_untracked().expect("a name to type");
    // Everything up to the extension is selected, so typing replaces that.
    test.write("other");
    assert_eq!(naming.text.get_untracked(), "other.rs");
    test.named(NamedKey::Enter);
    assert!(test.app.tree.naming.get_untracked().is_none());
    assert_eq!(test.disk("left/app/src/other.rs"), "// left\nfn main() {}\n");
    assert!(!test.path("left/app/src/main.rs").exists());
    assert!(file.path.get_untracked().ends_with("src/other.rs"));
    assert_eq!((text(&file).as_str(), unsaved(&file)), ("L// left\nfn main() {}\n", true));
    assert_eq!(
        test.app.tree.names(),
        ["app", "src", "deeper", "other.rs", "notes é ✓.txt", "app", "src", "notes é ✓.txt"]
    );

    // A save goes to the new name, and undo still knows what was before.
    file.focus();
    test.settle();
    test.control("s");
    assert_eq!(test.disk("left/app/src/other.rs"), "L// left\nfn main() {}\n");
    assert!(!test.path("left/app/src/main.rs").exists());
    test.control("z");
    assert_eq!(text(&file), "// left\nfn main() {}\n");
}

#[test]
fn a_name_that_cannot_be_is_explained_and_can_be_left() {
    let mut test = Test::new();
    test.choose("left/app", "src/main.rs");
    for (typed, says) in [("deeper", "taken"), ("nul", "Windows keeps"), ("a?b", "Not with")] {
        test.named(NamedKey::F2);
        test.named(NamedKey::End);
        test.key(Key::Named(NamedKey::Home), SHIFT);
        test.write(typed);
        let naming = test.app.tree.naming.get_untracked().unwrap();
        assert!(
            naming.problem.get_untracked().is_some_and(|problem| problem.contains(says)),
            "{typed} {}",
            naming.text.get_untracked()
        );
        test.named(NamedKey::Enter);
        assert!(test.app.tree.naming.get_untracked().is_some(), "{typed}");
        test.named(NamedKey::Escape);
        assert!(test.app.tree.naming.get_untracked().is_none());
    }
    assert!(test.path("left/app/src/main.rs").exists());
    // The tree has the keyboard again.
    test.named(NamedKey::ArrowUp);
    assert!(test.app.tree.selected.get_untracked().unwrap().ends_with("deeper"));
}

#[test]
fn new_files_and_folders_are_made_where_the_tree_is() {
    let mut test = Test::new();
    test.choose("left/app", "src");
    let (root, folder) = test.app.folder_in_use().unwrap();
    test.app.begin_new(&root, folder.clone(), disk::Kind::Folder);
    test.settle();
    test.write("New one");
    test.named(NamedKey::Enter);
    assert!(test.path("left/app/src/New one").is_dir());
    let (root, folder) = test.app.folder_in_use().unwrap();
    assert!(folder.ends_with("New one"));
    test.app.begin_new(&root, folder, disk::Kind::File);
    test.settle();
    test.write(".env");
    test.named(NamedKey::Enter);
    assert_eq!(test.disk("left/app/src/New one/.env"), "");
    let file = test.app.active_file_untracked().expect("it is opened");
    assert!(file.path.get_untracked().ends_with(".env"));
    // Going on with something else gives the name, unless there is none.
    let (root, folder) = test.app.folder_in_use().unwrap();
    test.app.begin_new(&root, folder.clone(), disk::Kind::File);
    test.settle();
    test.app.tree.focus();
    test.settle();
    assert!(test.app.tree.naming.get_untracked().is_none());
    test.app.begin_new(&root, folder, disk::Kind::File);
    test.settle();
    test.write("left.txt");
    file.focus();
    test.settle();
    assert_eq!(test.disk("left/app/src/New one/left.txt"), "");
}

#[test]
fn a_folder_with_an_unsaved_file_is_renamed_and_the_old_path_never_returns() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("L");
    test.file("right/app", "src/main.rs");
    test.choose("left/app", "src/main.rs");
    test.choose("left/app", "src");
    test.named(NamedKey::F2);
    test.write("source");
    // A save that is asked for right before and right after must not go to the old place.
    file.save(|_| ());
    test.window.key_press(Key::Named(NamedKey::Enter), Code::Enter, NONE);
    let saved = Rc::new(Cell::new(None));
    let told = saved.clone();
    file.save(move |is_saved| told.set(Some(is_saved)));
    test.settle();
    assert!(!test.path("left/app/src").exists());
    assert_eq!(test.disk("left/app/source/main.rs"), "L// left\nfn main() {}\n");
    assert_eq!((saved.get(), unsaved(&file)), (Some(true), false));
    assert!(file.path.get_untracked().ends_with("source/main.rs"));
    assert_eq!(test.disk("right/app/src/main.rs"), "// right\nfn main() {}\n");
    // It is as open in the tree as it was.
    assert!(test.app.tree.is_open(&test.root("left/app").path.join("source")));
}

#[test]
fn a_rename_that_fails_changes_nothing() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("L");
    let other = test.path("left/app/src/held.rs");
    fs::write(&other, "held").unwrap();
    let held = fs::File::options().read(true).share_mode(0).open(&other).unwrap();
    test.choose("left/app", "src");
    test.named(NamedKey::F2);
    test.write("source");
    file.save(|_| ());
    test.named(NamedKey::Enter);
    let naming = test.app.tree.naming.get_untracked().expect("it can be tried again");
    assert!(naming.problem.get_untracked().is_some());
    test.named(NamedKey::Escape);
    assert!(file.path.get_untracked().ends_with("src/main.rs"));
    assert_eq!((test.disk("left/app/src/main.rs").as_str(), unsaved(&file)), ("L// left\nfn main() {}\n", false));
    drop(held);
}

#[test]
fn between_roots_files_of_one_name_stay_apart() {
    let mut test = Test::new();
    test.bring(&["left/app/src/main.rs"], "right/app", "src", How::Copy);
    assert!(test.asked().is_some_and(|ask| ask.what.contains("taken") && ask.choices.len() == 1));
    test.answer("Keep Both");
    assert_eq!(test.disk("right/app/src/main.rs"), "// right\nfn main() {}\n");
    assert_eq!(test.disk("right/app/src/main copy.rs"), "// left\nfn main() {}\n");
    assert_eq!(test.disk("left/app/src/main.rs"), "// left\nfn main() {}\n");
    // Without an answer nothing happens, and those that are free can go alone.
    fs::write(test.path("left/app/src/free.rs"), "free").unwrap();
    test.bring(&["left/app/src/main.rs", "left/app/src/free.rs"], "right/app", "src", How::Move);
    test.named(NamedKey::Escape);
    assert!(!test.path("right/app/src/free.rs").exists());
    test.bring(&["left/app/src/main.rs", "left/app/src/free.rs"], "right/app", "src", How::Move);
    test.answer("Skip It");
    assert_eq!(test.disk("right/app/src/free.rs"), "free");
    assert!(test.path("left/app/src/main.rs").exists() && !test.path("left/app/src/free.rs").exists());
}

#[test]
fn what_comes_from_a_restricted_folder_is_asked_about() {
    let mut test = Test::new();
    test.app.decide_trust(&test.root("left/app"), true);
    test.app.decide_trust(&test.root("right/app"), false);
    fs::write(test.path("right/app/run.bat"), "echo").unwrap();
    test.bring(&["right/app/run.bat"], "left/app", "", How::Copy);
    assert!(test.asked().is_some_and(|ask| ask.is_careful && ask.details.contains("restricted")));
    test.named(NamedKey::Enter);
    assert!(!test.path("left/app/run.bat").exists(), "Enter is the careful answer");
    test.bring(&["right/app/run.bat"], "left/app", "", How::Copy);
    test.answer("Copy");
    assert!(test.path("left/app/run.bat").exists());
    // The other way there is nothing to ask.
    test.bring(&["left/app/src/main.rs"], "right/app", "", How::Copy);
    assert!(!test.is_asked());
    assert!(test.path("right/app/main.rs").exists());
}

#[test]
fn an_open_file_follows_into_another_root() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("L");
    test.bring(&["left/app/src"], "right/app", "src/deeper", How::Move);
    let right = test.root("right/app");
    assert!(file.path.get_untracked().starts_with(right.path.join("src")));
    assert_eq!(file.root.get_untracked(), right.id);
    // It belongs to that one now, and stays when the first is removed.
    test.app.close(Closing::Root(test.root("left/app").id));
    test.settle();
    assert_eq!(test.roots(), ["right/app"]);
    file.focus();
    test.settle();
    test.write("M");
    test.control("s");
    assert!(test.disk("right/app/src/deeper/src/main.rs").contains('M'));
}

#[test]
fn what_is_cut_moves_once_and_what_is_copied_stays() {
    let mut test = Test::new();
    test.choose("left/app", "src/main.rs");
    test.control("x");
    assert_eq!(clip::get().map(|(paths, how)| (paths.len(), how)), Some((1, How::Move)));
    test.choose("left/app", "src/deeper");
    test.control("v");
    assert!(test.path("left/app/src/deeper/main.rs").exists() && !test.path("left/app/src/main.rs").exists());
    assert!(clip::get().is_none());
    test.control("v");
    assert!(test.notice().contains("no files"));

    // The result is chosen, so another copy goes beside it.
    test.control("c");
    test.control("v");
    assert!(test.path("left/app/src/deeper/main copy.rs").exists());
    // Escape takes back what was cut.
    test.control("x");
    test.named(NamedKey::Escape);
    assert!(clip::get().is_none());
}

#[test]
fn several_are_chosen_with_the_keys_and_go_together() {
    let mut test = Test::new();
    test.expect_an_editor_to_go();
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        fs::write(test.path("left/app/src").join(name), name).unwrap();
    }
    test.app.look_again();
    test.settle();
    test.choose("left/app", "src/a.txt");
    test.key(Key::Named(NamedKey::ArrowDown), SHIFT);
    test.key(Key::Named(NamedKey::ArrowDown), SHIFT);
    let chosen =
        |test: &Test| test.app.tree.chosen_entries(test.app).iter().map(|path| disk::name(path)).collect::<Vec<_>>();
    assert_eq!(chosen(&test), ["a.txt", "b.txt", "c.txt"]);
    test.key(Key::Named(NamedKey::ArrowUp), SHIFT);
    assert_eq!(chosen(&test), ["a.txt", "b.txt"]);
    let file = test.file("left/app", "src/b.txt");
    test.app.tree.focus();
    test.settle();
    test.named(NamedKey::Delete);
    assert!(test.asked().is_some_and(|ask| ask.what.contains("2 items") && !ask.is_careful));
    // The keyboard is at the answer that most people want.
    test.named(NamedKey::Enter);
    assert!(!test.path("left/app/src/a.txt").exists() && !test.path("left/app/src/b.txt").exists());
    assert!(test.path("left/app/src/c.txt").exists());
    assert!(test.app.open_files().iter().all(|open| open.id != file.id), "without changes it is closed");
    assert_eq!(chosen(&test), ["c.txt"], "the keys go on from there");
    test.control("a");
    assert_eq!(chosen(&test).len(), 8);
    test.named(NamedKey::Escape);
    assert_eq!(chosen(&test).len(), 1);
}

#[test]
fn a_file_with_changes_outlives_its_deletion() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("L");
    test.choose("left/app", "src");
    test.named(NamedKey::Delete);
    assert!(test.asked().is_some_and(|ask| ask.details.contains("not saved stay here")));
    test.answer("Move to Recycle Bin");
    assert!(!test.path("left/app/src").exists());
    assert_eq!((text(&file).as_str(), unsaved(&file)), ("L// left\nfn main() {}\n", true));
    assert_eq!(file.trouble.get_untracked(), Some(Trouble::Missing));
    file.focus();
    test.settle();
    test.control("s");
    assert!(!test.path("left/app/src").exists(), "a save does not bring it back either");
}

#[test]
fn what_the_bin_does_not_take_stays_and_so_does_a_root() {
    let mut test = Test::new();
    let kept = test.path("left/app/kept.txt");
    fs::write(&kept, "x").unwrap();
    let bin = fence::bin(&kept).unwrap();
    fs::create_dir(&bin).unwrap();
    fs::write(bin.join("refuses"), "").unwrap();
    test.app.look_again();
    test.settle();
    test.choose("left/app", "kept.txt");
    test.named(NamedKey::Delete);
    test.answer("Move to Recycle Bin");
    assert!(kept.exists());
    assert!(test.notice().contains("left alone"), "{}", test.notice());
    assert!(test.notice().ends_with("Shift+Alt+R in the explorer reveals kept.txt in File Explorer."));
    // Of several, the keys get to the first, and all of them can be deleted again.
    test.control("a");
    let all = test.app.tree.chosen_entries(test.app);
    test.named(NamedKey::Delete);
    test.answer("Move to Recycle Bin");
    assert!(test.notice().contains(&format!("reveals {} in", disk::name(&all[0]))), "{}", test.notice());
    assert_eq!(test.app.tree.selected.get_untracked().as_ref(), all.first());
    assert_eq!(test.app.tree.chosen_entries(test.app), all);
    test.app.tree.go_to(test.root("left/app").path.clone());
    test.app.tree.focus();
    test.settle();
    for key in [NamedKey::Delete, NamedKey::F2] {
        test.named(key);
        assert!(!test.is_asked() && test.app.tree.naming.get_untracked().is_none());
    }
    assert!(test.path("left/app").exists());
}

#[test]
fn the_menu_of_a_row_belongs_to_what_is_chosen() {
    let mut test = Test::new();
    let labels = |test: &Test| test.app.menu.get_untracked().map(|menu| menu.labels()).unwrap_or_default();
    test.choose("left/app", "src");
    test.key(Key::Named(NamedKey::F10), SHIFT);
    let folder = labels(&test);
    assert!(folder.iter().any(|label| label == "New File") && !folder.iter().any(|label| label == "Paste"));
    test.named(NamedKey::Escape);
    test.control("c");
    test.key(Key::Named(NamedKey::ContextMenu), NONE);
    assert!(labels(&test).iter().any(|label| label == "Paste"));
    test.named(NamedKey::Escape);
    test.app.tree.go_to(test.root("left/app").path.clone());
    test.key(Key::Named(NamedKey::F10), SHIFT);
    let root = labels(&test);
    assert!(root.iter().any(|label| label.starts_with("Remove Folder")) && !root.iter().any(|label| label == "Delete"));
    test.named(NamedKey::Escape);
    // The keys of the tree are not heard anywhere else.
    let file = test.file("left/app", "src/main.rs");
    test.named(NamedKey::Delete);
    assert!(!test.is_asked());
    assert_eq!(text(&file), " left\nfn main() {}\n".replacen(' ', "/ ", 1));
}

#[test]
fn paths_are_copied_as_they_are_written() {
    let mut test = Test::new();
    test.choose("left/app", "src/main.rs");
    let path = test.app.tree.chosen_entries(test.app);
    test.app.copy_paths(&path, false);
    let whole = Clipboard::get_contents().unwrap();
    assert!(whole.ends_with(r"left\app\src\main.rs") && !whole.starts_with(r"\\"), "{whole}");
    test.app.copy_paths(&path, true);
    assert_eq!(Clipboard::get_contents().unwrap(), r"src\main.rs");
}

#[test]
fn the_file_in_front_is_shown_in_the_tree_and_all_of_it_closes_again() {
    let mut test = Test::new();
    test.file("right/app", "src/main.rs");
    assert_eq!(test.app.tree.names().len(), 6);
    test.app.reveal_active();
    test.settle();
    assert!(test.app.tree.names().contains(&"main.rs".to_owned()));
    test.app.tree.collapse_all(test.app);
    test.settle();
    assert_eq!(test.app.tree.names(), ["app", "src", "notes é ✓.txt", "app", "src", "notes é ✓.txt"]);
    let selected = test.app.tree.selected.get_untracked().unwrap();
    assert_eq!(selected, test.root("right/app").path.join("src"));
}

// Dragging

impl Test {
    fn point(&self, root: &str, path: &str) -> Point {
        let root = self.root(root).path.clone();
        self.app
            .tree
            .point_of(&path.split('/').filter(|part| !part.is_empty()).fold(root, |path, part| path.join(part)))
    }

    /// Pull a row to a point and hold it there.
    fn pull_row(&mut self, root: &str, path: &str, to: Point) {
        let from = self.point(root, path);
        self.window.pointer_down(from.x, from.y);
        for step in 1..=4 {
            let at = from.lerp(to, f64::from(step) / 4.0);
            self.window.pointer_move(at.x, at.y);
        }
        self.settle();
    }

    fn let_go(&mut self, at: Point) {
        self.window.pointer_up(at.x, at.y);
        self.settle();
    }

    /// What a drop would do, as it is shown.
    fn says(&self) -> String {
        self.app.drag.get_untracked().map(|drag| self.app.drag_says(&drag)).unwrap_or_default()
    }

    /// Each view that files come over or leave is told so, and with them the whole window.
    fn tell(&mut self, event: FileDragEvent) {
        let whole = self.app.work.get_untracked().unwrap();
        let whole = std::iter::successors(Some(whole), ViewId::parent).filter(|view| view.parent().is_some()).last();
        let target = RouteKind::Directed { target: whole.unwrap().element_id(), phases: Phases::TARGET };
        whole.unwrap().route_event(Event::FileDrag(event), target);
        self.settle();
    }

    /// Another program brings files over a point. A drop is up to the caller.
    fn visit(&mut self, paths: &[PathBuf], at: Point) {
        let (paths, position): (Rc<[PathBuf]>, _) = (paths.into(), at);
        self.tell(FileDragEvent::Enter(FileDragEnterEvent { paths: paths.clone(), position }));
        self.window.dispatch_event(Event::FileDrag(FileDragEvent::Move(FileDragMoveEvent { paths, position })));
        self.settle();
    }

    fn drop_visit(&mut self, paths: &[PathBuf], at: Point) {
        self.visit(paths, at);
        let dropped = FileDragDropEvent { paths: paths.into(), position: at };
        self.window.dispatch_event(Event::FileDrag(FileDragEvent::Drop(dropped)));
        self.settle();
    }
}

#[test]
fn files_are_pulled_within_a_root_and_between_two() {
    let mut test = Test::new();
    let file = test.file("left/app", "notes é ✓.txt");
    test.write("L");
    let src = test.point("left/app", "src");
    test.pull_row("left/app", "notes é ✓.txt", src);
    assert_eq!(test.says(), r"Move to left\app\src");
    // Control makes it a copy, also while the pointer stays where it is.
    test.window.key_down(Key::Named(NamedKey::Control), Code::ControlLeft, NONE);
    assert_eq!(test.says(), r"Copy to left\app\src");
    test.window.key_up(Key::Named(NamedKey::Control), Code::ControlLeft, NONE);
    assert_eq!(test.says(), r"Move to left\app\src");
    test.let_go(src);
    assert!(test.path("left/app/src/notes é ✓.txt").exists() && !test.path("left/app/notes é ✓.txt").exists());
    assert_eq!((text(&file).as_str(), unsaved(&file)), ("Lleft\r\nnotes\r\n", true));
    assert!(file.path.get_untracked().ends_with("src/notes é ✓.txt"));

    // The original stays in another root. On a file it goes to the folder of that.
    let notes = test.point("right/app", "notes é ✓.txt");
    fs::remove_file(test.path("right/app/notes é ✓.txt")).unwrap();
    test.pull_row("left/app", "src/notes é ✓.txt", notes);
    assert_eq!(test.says(), r"Copy from left\app to right\app");
    test.let_go(notes);
    assert_eq!(test.disk("right/app/notes é ✓.txt"), "left\r\nnotes\r\n");
    assert!(test.path("left/app/src/notes é ✓.txt").exists());
}

#[test]
fn a_folder_is_not_pulled_into_itself_and_escape_lets_go() {
    let mut test = Test::new();
    test.choose("left/app", "src/deeper");
    let (deeper, main) = (test.point("left/app", "src/deeper"), test.point("left/app", "src/main.rs"));
    for to in [deeper, main] {
        test.pull_row("left/app", "src", to);
        assert_eq!(test.app.drag.get_untracked().map(|drag| drag.aim), Some(None));
        test.let_go(to);
    }
    // Where it is already, there is nothing to move.
    test.pull_row("left/app", "src/main.rs", deeper + Vec2::new(0.0, -28.0));
    assert_eq!(test.says(), "");
    let root = test.point("left/app", "");
    test.window.pointer_move(root.x, root.y);
    test.settle();
    assert_eq!(test.says(), r"Move to left\app");
    test.named(NamedKey::Escape);
    test.let_go(root);
    assert!(test.path("left/app/src/main.rs").exists() && test.path("left/app/src/deeper").exists());
    assert!(!test.is_asked() && test.notice().is_empty());
}

#[test]
fn several_are_pulled_together_and_a_closed_folder_opens_for_them() {
    let mut test = Test::new();
    for name in ["a.txt", "b.txt"] {
        fs::write(test.path("left/app").join(name), name).unwrap();
    }
    test.app.look_again();
    test.settle();
    test.choose("left/app", "a.txt");
    test.key(Key::Named(NamedKey::ArrowDown), SHIFT);
    let src = test.point("left/app", "src");
    test.pull_row("left/app", "a.txt", src);
    assert!(!test.app.tree.names().contains(&"deeper".into()));
    for _ in 0..20 {
        test.settle();
    }
    assert!(test.app.tree.names().contains(&"deeper".into()), "it opened under the pointer");
    let deeper = test.point("left/app", "src/deeper");
    test.window.pointer_move(deeper.x, deeper.y);
    test.let_go(deeper);
    assert_eq!(
        (test.disk("left/app/src/deeper/a.txt").as_str(), test.disk("left/app/src/deeper/b.txt").as_str()),
        ("a.txt", "b.txt")
    );
}

#[test]
fn files_of_the_tree_open_in_the_group_they_are_dropped_on() {
    let mut test = Test::new();
    let left = test.file("left/app", "src/main.rs");
    let right = test.side(left.id, Side::Right);
    test.pull_row("right/app", "notes é ✓.txt", right);
    assert_eq!(test.says(), "Open here");
    test.let_go(right);
    let notes = test.app.active_file_untracked().unwrap();
    assert!(notes.path.get_untracked().ends_with("right/app/notes é ✓.txt"));
    assert_ne!(test.group(notes.id), test.group(left.id));
    // A press on a row is still a press.
    let row = test.point("left/app", "notes é ✓.txt");
    test.window.click(row.x, row.y);
    test.settle();
    assert_eq!(test.above().len(), 3);
    assert!(test.path("right/app/notes é ✓.txt").exists());
}

#[test]
fn rows_are_chosen_one_by_one_with_the_pointer() {
    let mut test = Test::new();
    test.choose("left/app", "src/main.rs");
    let chosen = |test: &Test| test.app.tree.chosen_entries(test.app).len();
    let click = |test: &mut Test, at: Point, keys: Modifiers| {
        let state = PointerState { position: (at.x, at.y).into(), modifiers: keys, ..PointerState::default() };
        let event = |state| PointerButtonEvent {
            button: Some(PointerButton::Primary),
            pointer: PointerInfo {
                pointer_id: Some(PointerId::PRIMARY),
                persistent_device_id: None,
                pointer_type: PointerType::Mouse,
            },
            state,
        };
        test.window.dispatch_event(Event::Pointer(PointerEvent::Down(event(state.clone()))));
        test.window.dispatch_event(Event::Pointer(PointerEvent::Up(event(state))));
        test.settle();
    };
    let (deeper, notes) = (test.point("left/app", "src/deeper"), test.point("left/app", "notes é ✓.txt"));
    click(&mut test, notes, CONTROL);
    assert_eq!((chosen(&test), test.above().len()), (2, 0), "nothing was opened");
    click(&mut test, notes, CONTROL);
    assert_eq!(chosen(&test), 1);
    click(&mut test, deeper, SHIFT);
    assert_eq!(chosen(&test), 3);
    click(&mut test, deeper, NONE);
    assert_eq!(chosen(&test), 1);
}

#[test]
fn files_from_another_program_are_copied_and_folders_are_added() {
    let mut test = Test::new();
    let outside = test.path("outside");
    fs::create_dir_all(outside.join("tree/deep")).unwrap();
    fs::write(outside.join("tree/deep/x.txt"), "x").unwrap();
    fs::write(outside.join("one.txt"), "one").unwrap();
    let both = [outside.join("tree"), outside.join("one.txt")];
    let src = test.point("left/app", "src");

    // They only pass by.
    test.visit(&both, src);
    assert_eq!(test.says(), r"Copy to left\app\src");
    test.tell(FileDragEvent::Leave(FileDragLeaveEvent { position: src }));
    assert!(test.app.drag.get_untracked().is_none());
    assert_eq!(fs::read_dir(test.path("left/app/src")).unwrap().count(), 2);

    test.drop_visit(&both, src);
    assert_eq!(
        (test.disk("left/app/src/one.txt"), test.disk("left/app/src/tree/deep/x.txt")),
        ("one".into(), "x".into())
    );
    assert!(outside.join("one.txt").exists() && outside.join("tree/deep/x.txt").exists());
    // The same once more meets the names that are there now.
    test.drop_visit(&both, src);
    assert!(test.asked().is_some_and(|ask| ask.details.contains("one.txt")));
    test.answer("Keep Both");
    assert_eq!(test.disk("left/app/src/one copy.txt"), "one");
    assert_eq!(test.disk("left/app/src/tree copy/deep/x.txt"), "x");

    // Below the folders, a folder becomes one of them, and has to be trusted like any other.
    let below = Point::new(src.x, test.app.tree.place().unwrap().y1 - 10.0);
    test.visit(&[outside.join("tree")], below);
    assert_eq!(test.says(), "Add to this window");
    test.drop_visit(&[outside.join("tree")], below);
    assert_eq!(test.roots(), ["left/app", "right/app", "outside/tree"]);
    assert_eq!(test.root("outside/tree").trust.get_untracked(), None);
    // A file cannot be one, and over the editor only files of the window are opened.
    test.drop_visit(&[outside.join("one.txt")], below);
    assert_eq!(test.roots().len(), 3);
    let work = test.app.work.get_untracked().unwrap().visual_rect().center();
    test.drop_visit(&[outside.join("one.txt")], work);
    assert!(test.above().is_empty() && test.notice().contains("one of the folders"));
    test.drop_visit(&[test.path("left/app/src/main.rs"), test.path("left/app/src/one.txt")], work);
    assert_eq!(test.above().len(), 2);
}

#[test]
fn a_folder_is_added_to_an_empty_window_by_dropping_it() {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir_all(folder.path().join("app")).unwrap();
    let mut test = Test::over(folder);
    test.settle();
    let app = test.path("app");
    test.drop_visit(&[app], Point::new(500.0, 350.0));
    assert_eq!(test.roots(), ["app"]);
}

#[test]
fn the_keys_stay_in_the_tree_after_a_click_and_go_to_the_editor_after_two() {
    let mut test = Test::new();
    let notes = test.point("left/app", "notes é ✓.txt");
    test.window.click(notes.x, notes.y);
    test.settle();
    let file = test.app.active_file_untracked().expect("it is shown");
    test.write("x");
    test.named(NamedKey::Delete);
    assert!(test.is_asked() && !unsaved(&file), "the file is meant, and not a letter in it");
    test.named(NamedKey::Escape);
    test.named(NamedKey::F2);
    assert!(test.app.tree.naming.get_untracked().is_some());
    test.named(NamedKey::Escape);
    test.window.double_click(notes.x, notes.y);
    test.settle();
    test.write("x");
    assert!(text(&file).starts_with("xleft"));
    // A click on the line numbers is one into the text.
    test.window.click(notes.x, notes.y);
    test.settle();
    let numbers = test.place(file.id).origin() + (20.0, 60.0);
    test.window.click(numbers.x, numbers.y);
    test.settle();
    test.write("y");
    assert!(text(&file).starts_with("xyleft"));
}
