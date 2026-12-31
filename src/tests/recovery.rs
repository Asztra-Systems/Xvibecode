//! What is unsaved when the program ends without asking, and how it comes back.

use std::collections::HashSet;

use super::*;
use crate::store::Left;

const SOON: Duration = Duration::from_secs(20);

impl Test {
    /// All that is unsaved is written down, as after a pause.
    fn keep(&mut self) {
        assert!(self.app.drafts.with_untracked(|drafts| drafts.write_now(SOON)));
    }

    /// The program ends without asking, and is started again.
    fn crash(self) -> Self {
        self.app.drafts.with_untracked(|drafts| drafts.leave());
        let mut test = self.restart();
        test.app.look_for_left();
        test.settle();
        test
    }

    fn left(&self, folder: &str) -> std::sync::Arc<Left> {
        let folder = disk::resolve_folder(&self.path(folder)).unwrap();
        self.app.left.get_untracked().into_iter().find(|left| left.root == folder).expect("text that was left")
    }

    fn open_left(&mut self, folder: &str) -> Rc<OpenFile> {
        let left = self.left(folder);
        self.app.open_left(left.clone());
        self.settle();
        self.app.open_files().into_iter().find(|file| file.path.get_untracked() == left.path).expect("it is open")
    }

    /// How many texts are written down.
    fn kept(&self) -> usize {
        let below = |path: PathBuf| fs::read_dir(path).into_iter().flatten().map(|entry| entry.unwrap().path());
        let files = below(self.path("prefs/recovery")).flat_map(below);
        // Each has two files, which are written in turn.
        let texts = files.filter(|path| path.extension().is_some_and(|ending| ending == "whole"));
        texts
            .map(|path| (path.with_file_name(""), disk::name(&path).replace(['a', 'b'], "")))
            .collect::<HashSet<_>>()
            .len()
    }
}

fn trouble(file: &OpenFile) -> Option<Trouble> {
    file.trouble.get_untracked()
}

/// Both files are named `main.rs`, and both have text that is not saved.
fn two_unsaved() -> Test {
    let mut test = Test::new();
    test.file("left/app", "src/main.rs");
    test.write("L✓");
    test.file("right/app", "src/main.rs");
    test.write("R");
    test.keep();
    assert_eq!(test.kept(), 2);
    test
}

#[test]
fn unsaved_text_comes_back_as_unsaved_text_and_nothing_else_happens() {
    let mut test = two_unsaved().crash();
    assert_eq!((test.app.left.with_untracked(Vec::len), test.above().len()), (2, 0), "it is only offered");
    let file = test.open_left("left/app");
    // The folder came with it, as restricted as it was.
    assert_eq!(test.roots(), ["left/app"]);
    assert_eq!(test.root("left/app").trust.get_untracked(), None);
    assert!(test.app.terminals().is_empty());
    assert_eq!((text(&file).as_str(), unsaved(&file), trouble(&file)), ("L✓// left\nfn main() {}\n", true, None));
    assert_eq!(test.disk("left/app/src/main.rs"), "// left\nfn main() {}\n");
    // The next end finds it again, and once.
    test.keep();
    let mut test = test.crash();
    assert_eq!(test.app.left.with_untracked(Vec::len), 2);
    let file = test.open_left("left/app");
    test.write("more ");
    file.save(|_| ());
    test.settle();
    assert_eq!(test.disk("left/app/src/main.rs"), "more L✓// left\nfn main() {}\n");
    assert!(!unsaved(&file));
    test.keep();
    let right = test.left("right/app");
    test.app.open_folders(vec![test.path("right/app")]);
    test.settle();
    let other = test.file("right/app", "src/main.rs");
    assert_eq!(text(&other), "// right\nfn main() {}\n");
    // It takes the text of a tab that has nothing to lose.
    test.app.open_left(right);
    test.settle();
    assert_eq!((text(&other).as_str(), unsaved(&other)), ("R// right\nfn main() {}\n", true));
    assert!(test.app.left.with_untracked(Vec::is_empty));
}

#[test]
fn what_is_saved_undone_or_given_up_is_not_kept() {
    let mut test = two_unsaved();
    let left = test.app.open_files()[0].clone();
    left.save(|_| ());
    test.settle();
    let end = Instant::now() + SOON;
    while test.kept() > 1 {
        assert!(Instant::now() < end);
        test.settle();
    }
    test.control("z");
    test.keep();
    assert_eq!(test.kept(), 0, "undone");
    test.write("x");
    test.keep();
    assert_eq!(test.kept(), 1);
    assert!(!test.app.close(Closing::Window));
    test.app.close_anyway();
    test.settle();
    assert!(test.window.is_window_closed());
    assert_eq!(fs::read_dir(test.path("prefs/recovery")).unwrap().count(), 0);
    let mut test = test.restart();
    test.app.look_for_left();
    test.settle();
    assert!(test.app.left.with_untracked(Vec::is_empty) && test.notice().is_empty());
}

#[test]
fn a_file_that_changed_since_is_not_overwritten() {
    let test = two_unsaved();
    test.app.drafts.with_untracked(|drafts| drafts.leave());
    fs::write(test.path("left/app/src/main.rs"), "theirs\n").unwrap();
    fs::remove_file(test.path("right/app/src/main.rs")).unwrap();
    let mut test = test.crash();
    let file = test.open_left("left/app");
    assert_eq!((trouble(&file), unsaved(&file)), (Some(Trouble::Changed), true));
    for _ in 0..2 {
        file.save(|_| ());
        test.settle();
        assert_eq!((test.disk("left/app/src/main.rs").as_str(), trouble(&file)), ("theirs\n", Some(Trouble::Changed)));
    }
    assert_eq!(text(&file), "L✓// left\nfn main() {}\n");
    // The same as with every file that another program has changed.
    file.reload();
    test.settle();
    assert_eq!((text(&file).as_str(), unsaved(&file)), ("theirs\n", false));
    test.control("z");
    assert_eq!((text(&file).as_str(), unsaved(&file)), ("L✓// left\nfn main() {}\n", true));

    let gone = test.open_left("right/app");
    assert_eq!((trouble(&gone), unsaved(&gone)), (Some(Trouble::Missing), true));
    gone.save(|_| ());
    test.settle();
    assert!(!test.path("right/app/src/main.rs").exists() && unsaved(&gone));
    let copy = test.path("right/app/src/copy.rs");
    gone.save_copy(copy.clone(), |result| assert_eq!(result, Ok(())));
    test.settle();
    assert_eq!(fs::read_to_string(copy).unwrap(), "R// right\nfn main() {}\n");
}

/// The version on disk is then the one that this window wrote itself.
#[test]
fn an_edit_behind_a_save_is_kept_as_one_of_the_saved_version() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("a");
    test.keep();
    file.save(|_| ());
    file.insert("b");
    test.settle();
    assert!(unsaved(&file));
    test.keep();
    let mut test = test.crash();
    let file = test.open_left("left/app");
    assert_eq!((text(&file).as_str(), trouble(&file)), ("ba// left\nfn main() {}\n", None));
}

/// Closing saves, somebody changes their mind and types on, closes again and throws that away or is ended.
#[test]
fn an_edit_during_a_save_that_closes_is_kept_until_that_is_decided() {
    for is_ended in [true, false] {
        let mut test = Test::new();
        let file = test.file("left/app", "src/main.rs");
        test.write("a");
        test.keep();
        assert!(!test.app.close(Closing::Window));
        test.app.save_and_close();
        // The save is on its way, and what it was for is taken back.
        test.app.cancel_question();
        file.insert("b");
        test.settle();
        assert!(!test.window.is_window_closed() && unsaved(&file));
        assert_eq!(test.disk("left/app/src/main.rs"), "a// left\nfn main() {}\n");
        test.keep();
        assert!(!test.app.close(Closing::Window), "it is asked about again");
        if is_ended {
            let mut test = test.crash();
            assert_eq!(text(&test.open_left("left/app")), "ba// left\nfn main() {}\n");
        } else {
            test.app.close_anyway();
            test.settle();
            assert_eq!(fs::read_dir(test.path("prefs/recovery")).unwrap().count(), 0);
            assert_eq!(test.disk("left/app/src/main.rs"), "a// left\nfn main() {}\n");
        }
    }
}

/// A tab that moves is still the same file, with one text that is written down.
#[test]
fn a_file_in_a_split_is_kept_once_and_with_what_came_later() {
    let mut test = two_unsaved();
    let [left, right] = &test.app.open_files()[..] else { panic!("two files") };
    let (left, right) = (left.clone(), right.clone());
    test.app.move_tab(right.id, Target::Beside(test.group(left.id), Side::Right));
    test.settle();
    left.insert("more ");
    right.insert("too ");
    test.keep();
    assert_eq!(test.kept(), 2);
    let expected = [text(&left), text(&right)];
    let mut test = test.crash();
    assert_eq!(["left/app", "right/app"].map(|folder| text(&test.open_left(folder))), expected);
}

#[test]
fn text_goes_along_with_a_file_that_is_renamed() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.write("a");
    test.keep();
    let root = test.root("left/app");
    let to = root.path.join("src").join("other.rs");
    fs::rename(test.path("left/app/src/main.rs"), &to).unwrap();
    file.follow((to.clone(), root.id));
    test.settle();
    test.keep();
    assert_eq!(test.kept(), 1);
    let mut test = test.crash();
    let file = test.open_left("left/app");
    assert_eq!((file.path.get_untracked(), text(&file).as_str()), (to, "a// left\nfn main() {}\n"));
}

#[test]
fn other_unsaved_text_of_the_file_is_not_replaced() {
    let mut test = two_unsaved().crash();
    test.open(&["left/app"]);
    let file = test.file("left/app", "src/main.rs");
    test.write("new ");
    test.app.open_left(test.left("left/app"));
    test.settle();
    assert_eq!(text(&file), "new // left\nfn main() {}\n");
    assert!(test.notice().contains("other unsaved text"), "{}", test.notice());
    assert_eq!(test.app.left.with_untracked(Vec::len), 2);
}

#[test]
fn a_mark_and_mixed_line_endings_come_back_byte_for_byte() {
    let mut test = Test::new();
    let bytes = "\u{FEFF}one\r\ntwo\nthree ✓ 😀";
    fs::write(test.path("left/app/mixed.txt"), bytes).unwrap();
    let file = test.file("left/app", "mixed.txt");
    test.write("x");
    let expected = file.contents().bytes();
    assert_eq!(expected.len(), bytes.len() + 1);
    test.keep();
    let mut test = test.crash();
    let file = test.open_left("left/app");
    file.save(|_| ());
    test.settle();
    assert_eq!(fs::read(test.path("left/app/mixed.txt")).unwrap(), expected);
}

#[test]
fn who_keeps_unsaved_text_out_of_the_folder_has_none_there() {
    let folder = Test::with_folders().folder;
    fs::create_dir_all(folder.path().join("prefs")).unwrap();
    fs::write(folder.path().join("prefs/unsaved.txt"), "off\n").unwrap();
    let mut test = Test::over(folder);
    test.open(&["left/app"]);
    test.file("left/app", "src/main.rs");
    test.write("a");
    test.keep();
    assert!(!test.path("prefs/recovery").exists());
}

/// Press what the question offers.
fn answer(test: &mut Test, label: &str) {
    let Some(Question::Ask(asked)) = test.app.question.get_untracked() else { panic!("not asked") };
    let choice = asked.choices.into_iter().find(|(own, ..)| own == label).expect("it is offered");
    test.app.cancel_question();
    choice.2();
    test.settle();
}

#[test]
fn recovery_can_be_turned_off_and_what_there_is_stays() {
    let mut test = two_unsaved();
    test.app.ask_about_recovery();
    test.settle();
    // The careful answer has the keyboard.
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert!(test.app.protection.get_untracked().is_on && !test.is_asked());
    test.app.ask_about_recovery();
    answer(&mut test, "Turn Off");
    assert!(!test.app.protection.get_untracked().is_on);
    test.write("not kept ");
    test.keep();
    let mut test = test.crash();
    assert!(!test.app.protection.get_untracked().is_on, "it is remembered");
    let file = test.open_left("right/app");
    assert_eq!(text(&file), "R// right\nfn main() {}\n", "as it was when it was turned off");
    test.app.ask_about_recovery();
    answer(&mut test, "Turn On");
    test.write("kept ");
    test.keep();
    let mut test = test.crash();
    assert_eq!(text(&test.open_left("right/app")), "kept R// right\nfn main() {}\n");
}

#[test]
fn text_that_was_saved_all_the_same_is_not_offered() {
    let test = two_unsaved();
    test.app.drafts.with_untracked(|drafts| drafts.leave());
    // It was saved in the last moment, and only the copy did not go any more.
    fs::write(test.path("left/app/src/main.rs"), "L✓// left\nfn main() {}\n").unwrap();
    let test = test.crash();
    assert_eq!((test.app.left.with_untracked(Vec::len), test.kept()), (1, 1));
    assert!(test.notice().is_empty());
}

#[test]
fn plain_text_of_the_version_before_comes_back_and_is_protected() {
    let mut test = Test::new();
    let path = disk::resolve_folder(&test.path("left/app")).unwrap();
    let about = format!(
        "path {}\nroot {}\nbase 0 0\n\nold text\r\n",
        path.join("src").join("main.rs").display(),
        path.display()
    );
    let (check, _) = crate::record::print(std::iter::once(about.as_bytes()));
    let folder = test.path("prefs/unsaved/1798709986859-7-3");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("lock"), "").unwrap();
    fs::write(folder.join("2.draft"), format!("xvibecode unsaved 1\ncheck {check:016x}\n{about}")).unwrap();
    test.app.look_for_left();
    test.settle();
    assert_eq!((test.kept(), folder.exists()), (1, false));
    let file = test.open_left("left/app");
    // It is not known to be from what is on the disk.
    assert_eq!((text(&file).as_str(), trouble(&file)), ("old text\r\n", Some(Trouble::Changed)));
    test.keep();
    assert_eq!(test.kept(), 1);
}

#[test]
fn a_folder_that_cannot_be_written_to_is_told_of() {
    let mut test = Test::new();
    fs::create_dir_all(test.path("prefs")).unwrap();
    fs::write(test.path("prefs/recovery"), "in the way").unwrap();
    test.file("left/app", "src/main.rs");
    test.write("a");
    assert!(!test.app.drafts.with_untracked(|drafts| drafts.write_now(SOON)));
    test.settle();
    let file = test.app.open_files()[0].clone();
    let trouble = |test: &Test| test.app.protection.get_untracked().trouble.map(|trouble| trouble.files);
    assert_eq!(trouble(&test), Some(vec![file.id]));
    fs::remove_file(test.path("prefs/recovery")).unwrap();
    test.app.drafts.with_untracked(|drafts| drafts.try_again());
    test.keep();
    test.settle();
    assert_eq!((trouble(&test), test.kept()), (None, 1));
}

#[test]
fn what_was_left_can_be_given_up_or_kept_for_later() {
    let mut test = two_unsaved().crash();
    // The careful answer has the keyboard.
    test.app.ask_about_left(test.left("left/app"));
    test.settle();
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert_eq!((test.is_asked(), test.kept()), (false, 2));
    test.app.ask_about_left(test.left("left/app"));
    test.settle();
    let Some(Question::Ask(asked)) = test.app.question.get_untracked() else { panic!("not asked") };
    test.app.cancel_question();
    asked.choices[0].2();
    test.settle();
    assert_eq!((test.app.left.with_untracked(Vec::len), test.kept()), (1, 1));
    // To close the window decides nothing.
    test.app.close(Closing::Window);
    test.settle();
    assert_eq!(test.kept(), 1);
}
