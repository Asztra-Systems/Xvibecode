//! What other programs do while the window stays in use. These run with the real watcher.

use super::*;
use crate::disk::Trouble;

impl Test {
    /// Like the application itself.
    fn watched() -> Self {
        let mut test = Self::with_folders();
        test.app.start_watching();
        test.open(&["left/app", "right/app"]);
        test
    }

    fn shows(&self, name: &str) -> bool {
        self.app.tree.names().contains(&name.into())
    }

    #[track_caller]
    pub fn wait_until(&mut self, is_so: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !is_so(self) {
            assert!(Instant::now() < end, "waited in vain");
            std::thread::sleep(Duration::from_millis(5));
            self.settle();
        }
    }

    /// Long enough for everything so far to arrive.
    pub fn quiet(&mut self) {
        let end = Instant::now() + Duration::from_millis(900);
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
            self.settle();
        }
    }
}

#[test]
fn what_comes_and_goes_shows_in_the_tree() {
    let mut test = Test::watched();
    fs::write(test.path("left/app/new.txt"), "").unwrap();
    test.wait_until(|test| test.shows("new.txt"));
    fs::create_dir(test.path("left/app/made")).unwrap();
    test.wait_until(|test| test.shows("made"));
    fs::rename(test.path("left/app/new.txt"), test.path("left/app/.other")).unwrap();
    test.wait_until(|test| !test.shows("new.txt") && test.shows(".other"));
    fs::remove_dir(test.path("left/app/made")).unwrap();
    test.wait_until(|test| !test.shows("made"));
    // What nobody has opened is not read for it.
    fs::write(test.path("left/app/src/deeper/x"), "").unwrap();
    test.quiet();
    assert_eq!(test.app.tree.open_folders().len(), 2);
}

#[test]
fn a_file_without_changes_follows_and_one_with_changes_waits() {
    let mut test = Test::watched();
    let (left, right) = (test.file("left/app", "src/main.rs"), test.file("right/app", "src/main.rs"));
    fs::write(test.path("left/app/src/main.rs"), "new\n").unwrap();
    test.wait_until(|_| text(&left) == "new\n");
    // Written beside it and put in its place, as many programs do.
    fs::write(test.path("left/app/src/main.rs.tmp"), "newer\n").unwrap();
    fs::rename(test.path("left/app/src/main.rs.tmp"), test.path("left/app/src/main.rs")).unwrap();
    test.wait_until(|_| text(&left) == "newer\n");
    // The old one put aside, and then written.
    fs::rename(test.path("left/app/src/main.rs"), test.path("left/app/src/main.rs~")).unwrap();
    fs::write(test.path("left/app/src/main.rs"), "newest\n").unwrap();
    test.wait_until(|_| text(&left) == "newest\n");
    assert!(left.path.get_untracked().ends_with("main.rs"));

    test.write("mine ");
    fs::write(test.path("right/app/src/main.rs"), "theirs\n").unwrap();
    test.wait_until(|_| right.trouble.get_untracked() == Some(Trouble::Changed));
    assert_eq!(text(&right), "mine // right\nfn main() {}\n");
    assert_eq!(test.disk("right/app/src/main.rs"), "theirs\n");
}

#[test]
fn an_open_file_is_followed_when_its_folder_is_renamed_elsewhere() {
    let mut test = Test::watched();
    let left = test.file("left/app", "src/main.rs");
    test.choose("left/app", "src");
    test.app.show(left.id);
    test.settle();
    test.write("mine ");
    fs::rename(test.path("left/app/src"), test.path("left/app/lib")).unwrap();
    test.wait_until(|_| left.path.get_untracked().ends_with("lib/main.rs"));
    assert_eq!((text(&left).as_str(), unsaved(&left)), ("mine // left\nfn main() {}\n", true));
    test.control("s");
    test.settle();
    assert_eq!(test.disk("left/app/lib/main.rs"), "mine // left\nfn main() {}\n");
    assert!(!test.path("left/app/src").exists());
    // Into another folder.
    fs::rename(test.path("left/app/lib/main.rs"), test.path("left/app/main.rs")).unwrap();
    test.wait_until(|_| left.path.get_untracked().ends_with("app/main.rs"));
}

#[test]
fn a_file_that_is_deleted_elsewhere_keeps_its_text() {
    let mut test = Test::watched();
    let left = test.file("left/app", "src/main.rs");
    fs::remove_file(test.path("left/app/src/main.rs")).unwrap();
    test.wait_until(|_| left.trouble.get_untracked() == Some(Trouble::Missing));
    assert_eq!(text(&left), "// left\nfn main() {}\n");
    assert!(!test.path("left/app/src/main.rs").exists());
    fs::write(test.path("left/app/src/main.rs"), "back\n").unwrap();
    test.wait_until(|_| text(&left) == "back\n");
    assert_eq!((left.trouble.get_untracked(), unsaved(&left)), (None, false));
    // With an edit it is up to the user.
    test.write("mine ");
    fs::remove_file(test.path("left/app/src/main.rs")).unwrap();
    test.wait_until(|_| left.trouble.get_untracked() == Some(Trouble::Missing));
    fs::write(test.path("left/app/src/main.rs"), "again\n").unwrap();
    test.wait_until(|_| left.trouble.get_untracked() == Some(Trouble::Changed));
    assert_eq!(text(&left), "mine back\n");
}

#[test]
fn thousands_of_changes_arrive_as_one_picture() {
    let mut test = Test::watched();
    let left = test.file("left/app", "src/main.rs");
    for at in 0..3000 {
        fs::write(test.path("left/app").join(format!("f{at:04}")), "x").unwrap();
    }
    fs::write(test.path("left/app/src/main.rs"), "last\n").unwrap();
    test.wait_until(|test| test.shows("f2999") && text(&left) == "last\n");
    let count = |test: &Test| test.app.tree.names().iter().filter(|name| name.starts_with('f')).count();
    assert_eq!(count(&test), 3000);
    for at in 0..3000 {
        fs::remove_file(test.path("left/app").join(format!("f{at:04}"))).unwrap();
    }
    test.wait_until(|test| count(test) == 0);
}

#[test]
fn a_removed_root_is_not_watched_any_more() {
    let mut test = Test::watched();
    let root = test.root("left/app");
    test.app.close(crate::app::Closing::Root(root.id));
    test.settle();
    fs::write(test.path("left/app/late.txt"), "").unwrap();
    test.quiet();
    assert_eq!(test.roots(), ["right/app"]);
    assert!(!test.shows("late.txt"));
    // Its parent can be renamed again, which a watch would not let anyone do.
    fs::rename(test.path("left"), test.path("gone")).unwrap();
    // The other one goes on.
    fs::write(test.path("right/app/late.txt"), "").unwrap();
    test.wait_until(|test| test.shows("late.txt"));
}
