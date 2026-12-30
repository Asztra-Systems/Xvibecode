//! Git in the whole window, over repositories that are thrown away.

use floem::accessibility::tree_update;

use super::*;
use crate::app::Tab;
use crate::diff::{Between, Diff};
use crate::git::tests::{git, make};
use crate::git::{Change, Name, What};
use crate::repos::Repo;

const SHIFT: Modifiers = Modifiers::SHIFT;

impl Test {
    /// Both folders are repositories with one commit of the same files, and trusted.
    fn repositories() -> Self {
        let mut test = Self::with_repositories();
        test.open(&["left/app", "right/app"]);
        test.trust("left/app");
        test.trust("right/app");
        test
    }

    /// The same before they are open.
    fn with_repositories() -> Self {
        let test = Self::with_folders();
        for side in ["left/app", "right/app"] {
            fs::remove_dir(test.path(side).join(".git")).unwrap();
            make(&test.path(side));
            test.git(side, &["add", "."]);
            test.git(side, &["commit", "-qm", "first"]);
        }
        test
    }

    fn git(&self, folder: &str, arguments: &[&str]) -> String {
        git(&self.path(folder), arguments)
    }

    fn trust(&mut self, root: &str) {
        let root = self.root(root);
        self.app.decide_trust(&root, true);
        self.wait_until(|test| test.app.repos.all().iter().any(|repo| repo.root.id == root.id && is_known(repo)));
    }

    fn repo(&self, folder: &str) -> Rc<Repo> {
        self.app.repos.of_path(&disk::resolve_folder(&self.path(folder)).unwrap()).expect("a repository")
    }

    /// The letters of each changed file, in the index and in the working tree.
    fn changes(&self, folder: &str) -> Vec<String> {
        let letter = |what: Option<What>| what.map_or(".", What::letter);
        let line =
            |change: &Change| format!("{}{} {}", letter(change.staged), letter(change.unstaged), change.name.text());
        let status = self.repo(folder).status.get_untracked().expect("a status");
        status.changes.iter().map(line).collect()
    }

    fn change(&self, folder: &str, name: &str) -> Change {
        let status = self.repo(folder).status.get_untracked().unwrap();
        status.change(&Name(name.into())).cloned().expect("a change")
    }

    /// Wait for Git to be done with what was asked, and for a look after that.
    fn done(&mut self, repo: &Rc<Repo>) {
        self.wait_until(|_| !repo.is_busy());
        self.settle();
    }

    fn look(&mut self, folder: &str) {
        let (repo, before) = (self.repo(folder), Instant::now());
        self.app.refresh(&repo);
        self.wait_until(|_| repo.looked().is_some_and(|looked| looked > before) && is_known(&repo));
    }

    fn stage(&mut self, folder: &str, name: &str) {
        let (repo, change) = (self.repo(folder), self.change(folder, name));
        self.app.stage(&repo, &[change]);
        self.done(&repo);
    }

    /// Everything about a repository that must not change by accident.
    fn picture(&self, folder: &str) -> Vec<String> {
        let mut picture = vec![self.git(folder, &["rev-parse", "HEAD"]), self.git(folder, &["ls-files", "--stage"])];
        picture.push(self.git(folder, &["for-each-ref"]));
        picture.push(self.git(folder, &["--no-optional-locks", "status", "--porcelain=v2"]));
        picture.push(self.disk(&format!("{folder}/src/main.rs")));
        picture
    }

    fn diff(&mut self, folder: &str, name: &str, between: Between) -> Rc<Diff> {
        self.app.show_change(&self.repo(folder), Name(name.into()), between, true, false);
        self.settle();
        let diff = Effect::untrack(|| self.app.current_tab()).and_then(Tab::diff).expect("a diff in front");
        self.wait_until(|_| !diff.shown().is_empty());
        diff
    }

    fn save(&self, path: &str, text: &str) {
        fs::write(self.path(path), text).unwrap();
    }

    /// Click on the button with these words.
    #[track_caller]
    fn press(&mut self, words: &str) {
        let nodes = tree_update(self.window.root_id()).nodes;
        let (label, _) = nodes.iter().find(|(_, node)| node.value() == Some(words)).expect(words);
        let at = ViewId::from_accesskit_id(*label).unwrap().visual_rect().center();
        self.window.click(at.x, at.y);
        self.settle();
    }
}

fn is_known(repo: &Repo) -> bool {
    repo.status.with_untracked(Option::is_some) || repo.problem.with_untracked(Option::is_some)
}

fn said(repo: &Repo) -> String {
    repo.said.get_untracked().map(|said| said.text).unwrap_or_default()
}

#[test]
fn a_commit_in_one_repository_leaves_the_other_as_it_is() {
    let mut test = Test::repositories();
    test.save("left/app/src/main.rs", "left again\n");
    test.save("right/app/src/main.rs", "right again\n");
    test.git("right/app", &["add", "."]);
    test.save("right/app/src/main.rs", "right once more\n");
    let before = test.picture("right/app");
    test.look("left/app");
    test.look("right/app");
    assert_eq!(test.changes("left/app"), [".M src/main.rs"]);
    assert_eq!(test.changes("right/app"), ["MM src/main.rs"]);

    let repo = test.repo("left/app");
    test.app.source.open(test.app, Some(repo.clone()));
    test.settle();
    assert_eq!(test.app.source.repo(test.app).unwrap().id, repo.id);
    assert_eq!(test.app.source.shown(test.app), ["Changes 1", "  M src/main.rs"]);
    test.stage("left/app", "src/main.rs");
    assert_eq!(test.app.source.shown(test.app), ["Staged 1", "  M src/main.rs"]);
    // The keyboard is in the message.
    test.write("second");
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    test.write("with more");
    assert_eq!(repo.message_text(), "second\n\nwith more");
    test.key(Key::Named(NamedKey::Enter), CONTROL);
    test.done(&repo);
    assert_eq!(test.git("left/app", &["log", "-1", "--format=%B"]).trim_end(), "second\n\nwith more");
    assert_eq!(test.git("left/app", &["show", "HEAD:src/main.rs"]), "left again\n");
    assert!(said(&repo).starts_with("Committed"), "{}", said(&repo));
    assert_eq!((repo.message_text().as_str(), test.changes("left/app").len()), ("", 0));
    assert_eq!(test.picture("right/app"), before);
}

#[test]
fn git_starts_only_with_trust_and_ends_with_it() {
    let mut test = Test::with_repositories();
    // The message is an editor as well.
    test.expect_an_editor_to_go();
    test.open(&["left/app", "right/app"]);
    test.app.source.open(test.app, None);
    test.app.refresh_all();
    test.quiet();
    assert!(test.app.repos.all().is_empty());
    let left = test.root("left/app");
    assert!(test.app.repos.of_root(left.id).is_none());
    test.trust("left/app");
    assert_eq!(test.app.repos.all().len(), 1);
    let repo = test.repo("left/app");
    let place = repo.place().unwrap();
    test.app.decide_trust(&left, false);
    test.settle();
    assert!(test.app.repos.all().is_empty());
    // Whoever still holds on to it gets nothing more from Git.
    let answer = place.status(&crate::git::Stop::default());
    assert!(matches!(answer, Err(crate::git::Problem::Restricted)));
}

#[test]
fn what_was_staged_elsewhere_has_to_be_looked_at() {
    let mut test = Test::repositories();
    test.save("left/app/src/main.rs", "new\n");
    test.save("left/app/other", "other\n");
    test.look("left/app");
    test.stage("left/app", "src/main.rs");
    let repo = test.repo("left/app");
    test.app.source.open(test.app, Some(repo.clone()));
    test.settle();
    test.write("one");
    assert!(!repo.is_changed.get_untracked());
    // Right before the commit, without a chance to notice.
    test.git("left/app", &["add", "other"]);
    let before = test.git("left/app", &["rev-parse", "HEAD"]);
    test.key(Key::Named(NamedKey::Enter), CONTROL);
    test.done(&repo);
    assert_eq!(test.git("left/app", &["rev-parse", "HEAD"]), before);
    assert!(repo.is_changed.get_untracked());
    assert_eq!(repo.message_text(), "one");
    assert_eq!(test.app.source.shown(test.app), ["Staged 2", "  A other", "  M src/main.rs"]);
    // Nothing goes on before it was seen.
    test.key(Key::Named(NamedKey::Enter), CONTROL);
    test.done(&repo);
    assert_eq!(test.git("left/app", &["rev-parse", "HEAD"]), before);
    repo.accept();
    test.key(Key::Named(NamedKey::Enter), CONTROL);
    test.done(&repo);
    assert_eq!(test.git("left/app", &["show", "--name-only", "--format=%s"]), "one\n\nother\nsrc/main.rs\n");
    // What is staged from here needs no such look.
    test.save("left/app/other", "again\n");
    test.look("left/app");
    test.write("two");
    test.stage("left/app", "other");
    assert!(!repo.is_changed.get_untracked());
}

#[test]
fn each_version_of_a_file_is_told_apart() {
    let mut test = Test::repositories();
    test.save("left/app/src/main.rs", "one\n");
    test.save("left/app/src/main.rs", "staged\n");
    test.look("left/app");
    test.stage("left/app", "src/main.rs");
    test.save("left/app/src/main.rs", "saved\n");
    let file = test.file("left/app", "src/main.rs");
    test.write("typed ");
    test.look("left/app");
    assert_eq!(test.changes("left/app"), ["MM src/main.rs"]);

    let diff = test.diff("left/app", "src/main.rs", Between::Staged);
    assert_eq!(diff.shown(), ["-// left", "-fn main() {}", "+staged"]);
    test.app.show_change(&diff.repo, Name("src/main.rs".into()), Between::Unstaged, true, false);
    test.wait_until(|_| diff.shown() == ["-staged", "+saved"]);
    test.app.show_change(&diff.repo, Name("src/main.rs".into()), Between::Unsaved, true, false);
    test.wait_until(|_| diff.shown() == ["-saved", "+typed saved"]);
    // It was the same tab all the time, and it follows what is typed.
    assert_eq!(test.app.tabs.get_untracked().into_iter().filter_map(Tab::diff).count(), 1);
    test.app.show(file.id);
    test.settle();
    test.write("more ");
    test.app.show(diff.id);
    test.wait_until(|_| diff.shown() == ["-saved", "+typed more saved"]);

    // A commit takes what was staged and nothing else.
    test.app.source.open(test.app, Some(diff.repo.clone()));
    test.settle();
    test.write("m");
    test.key(Key::Named(NamedKey::Enter), CONTROL);
    test.done(&diff.repo);
    assert_eq!(test.git("left/app", &["show", "HEAD:src/main.rs"]), "staged\n");
    assert_eq!(test.disk("left/app/src/main.rs"), "saved\n");
    assert_eq!((text(&file).as_str(), unsaved(&file)), ("typed more saved\n", true));
    assert_eq!(test.changes("left/app"), [".M src/main.rs"]);
}

#[test]
fn one_diff_takes_the_place_of_another_unless_it_is_kept() {
    let mut test = Test::repositories();
    test.expect_an_editor_to_go();
    for name in ["a", "b", "c"] {
        test.save(&format!("left/app/{name}"), "1\n");
        test.save(&format!("right/app/{name}"), "1\n");
    }
    test.look("left/app");
    test.look("right/app");
    let count = |test: &Test| test.app.tabs.get_untracked().into_iter().filter_map(Tab::diff).count();
    let first = test.diff("left/app", "a", Between::Untracked);
    let second = test.diff("left/app", "b", Between::Untracked);
    assert_eq!((first.id, count(&test)), (second.id, 1));
    test.app.show_change(&first.repo, Name("b".into()), Between::Untracked, true, true);
    test.diff("left/app", "c", Between::Untracked);
    assert_eq!(count(&test), 2);
    let other = test.diff("right/app", "c", Between::Untracked);
    assert_eq!(count(&test), 3);
    assert_ne!(other.repo.id, first.repo.id);
    // Once it is staged there is something else to see.
    test.stage("right/app", "c");
    test.wait_until(|_| other.between.get_untracked() == Between::Staged);
    // They go with their root, and do not come back with the workspace.
    test.app.close(Closing::Root(test.root("left/app").id));
    test.settle();
    assert_eq!(count(&test), 1);
    let mut test = test.restart();
    test.settle();
    assert_eq!(count(&test), 0);
}

#[test]
fn the_window_follows_what_git_and_other_programs_do() {
    let mut test = Test::with_repositories();
    test.save("left/app/.gitignore", "made/\n*.log\n");
    test.git("left/app", &["add", "."]);
    test.git("left/app", &["commit", "-qm", "ignore"]);
    fs::create_dir(test.path("left/app/made")).unwrap();
    test.app.start_watching();
    test.open(&["left/app", "right/app"]);
    test.trust("left/app");
    test.trust("right/app");
    test.quiet();
    let (left, right) = (test.repo("left/app"), test.repo("right/app"));
    let untouched = right.looked();

    // Saved here, and written elsewhere.
    let file = test.file("left/app", "src/main.rs");
    test.write("new ");
    test.control("s");
    test.wait_until(|test| !unsaved(&file) && test.changes("left/app") == [".M src/main.rs"]);
    let path = file.path.get_untracked();
    assert_eq!(test.app.repos.mark(&path), Some(Some(What::Modified)));
    assert_eq!(test.app.repos.mark(path.parent().unwrap()), Some(None));
    test.save("left/app/src/more.rs", "");
    test.wait_until(|test| test.changes("left/app") == [".M src/main.rs", ".U src/more.rs"]);
    // Staged and committed in a terminal, on another branch.
    test.git("left/app", &["add", "src/more.rs"]);
    test.wait_until(|test| test.changes("left/app") == [".M src/main.rs", "A. src/more.rs"]);
    test.git("left/app", &["commit", "-qm", "more"]);
    test.wait_until(|test| test.changes("left/app") == [".M src/main.rs"]);
    test.git("left/app", &["switch", "-qc", "topic/new"]);
    let branch = || left.status.get_untracked().and_then(|status| status.branch.clone());
    test.wait_until(|_| branch().as_deref() == Some("topic/new"));
    fs::rename(test.path("left/app/src/more.rs"), test.path("left/app/src/moved.rs")).unwrap();
    test.wait_until(|test| test.changes("left/app").len() == 3);

    // What Git does not care about does not start it, and neither does Git itself.
    test.quiet();
    let before = left.looked();
    for at in 0..50 {
        test.save(&format!("left/app/made/{at}"), "x");
        test.save(&format!("left/app/{at}.log"), "x");
    }
    test.git("left/app", &["--no-optional-locks", "status"]);
    test.save("left/app/.git/COMMIT_EDITMSG", "x");
    test.quiet();
    assert_eq!(left.looked(), before);
    assert_eq!(right.looked(), untouched);
}

#[test]
fn trying_again_leaves_the_keyboard_in_the_file() {
    let mut test = Test::repositories();
    let (repo, index) = (test.repo("left/app"), test.path("left/app/.git/index"));
    test.app.source.open(test.app, Some(repo.clone()));
    let file = test.file("left/app", "src/main.rs");
    let whole = fs::read(&index).unwrap();
    fs::write(&index, "broken").unwrap();
    test.app.refresh(&repo);
    test.wait_until(|_| repo.problem.with_untracked(Option::is_some));
    fs::write(&index, whole).unwrap();
    test.press("Try Again");
    test.wait_until(|_| repo.problem.with_untracked(Option::is_none));
    test.write("x");
    assert!(unsaved(&file));
}

#[test]
fn repositories_come_and_go_with_their_folders() {
    let mut test = Test::with_folders();
    // One folder with two repositories, and one with none.
    fs::remove_dir(test.path("right/app/.git")).unwrap();
    fs::remove_dir(test.path("left/app/.git")).unwrap();
    for name in ["one [1]", "två"] {
        make(&test.path("left/app").join(name));
    }
    test.app.start_watching();
    test.open(&["left/app", "right/app"]);
    test.trust("left/app");
    let names =
        |test: &Test| -> Vec<String> { test.app.entries().iter().map(|entry| disk::name(&entry.folder)).collect() };
    assert_eq!(names(&test), ["one [1]", "två", "app"]);
    let right = test.root("right/app");
    test.app.decide_trust(&right, true);
    test.quiet();
    assert_eq!(test.app.repos.all().len(), 2);
    let kept = test.repo("left/app/one [1]").id;
    make(&test.path("right/app"));
    test.wait_until(|test| test.app.repos.all().len() == 3);
    assert_eq!(names(&test), ["one [1]", "två", "app"]);
    // Nothing is committed yet, and the first commit works.
    test.save("left/app/one [1]/-n [x].txt", "1\n");
    test.wait_until(|test| test.changes("left/app/one [1]") == [".U -n [x].txt"]);
    test.stage("left/app/one [1]", "-n [x].txt");
    let repo = test.repo("left/app/one [1]");
    test.app.source.open(test.app, Some(repo.clone()));
    test.settle();
    test.write("first");
    test.key(Key::Named(NamedKey::Enter), CONTROL);
    test.done(&repo);
    assert_eq!(test.git("left/app/one [1]", &["show", "--name-only", "--format=%s"]), "first\n\n-n [x].txt\n");
    fs::remove_dir_all(test.path("left/app/två")).unwrap();
    test.wait_until(|test| test.app.repos.all().len() == 2);
    assert_eq!(repo.id, kept);
}

#[test]
fn a_folder_can_go_while_git_looks_at_it() {
    let mut test = Test::repositories();
    for at in 0..400 {
        test.save(&format!("left/app/f{at}"), "x");
    }
    let (left, root) = (test.repo("left/app"), test.root("left/app"));
    test.expect_an_editor_to_go();
    test.diff("left/app", "src/main.rs", Between::Unstaged);
    for _ in 0..5 {
        test.app.refresh(&left);
        test.app.refresh(&left);
    }
    test.app.close(Closing::Root(root.id));
    test.quiet();
    assert_eq!((test.roots(), test.app.repos.all().len()), (vec!["right/app".to_owned()], 1));
    test.look("right/app");
}

#[test]
fn a_pull_waits_for_edits_that_are_not_saved() {
    let mut test = Test::with_repositories();
    // Someone else has pushed something about the same file.
    let remote = test.path("remote.git");
    fs::create_dir(&remote).unwrap();
    git(&remote, &["init", "-q", "--bare"]);
    test.git("left/app", &["remote", "add", "origin", &disk::shown(&remote)]);
    test.git("left/app", &["push", "-qu", "origin", "main"]);
    test.git("right", &["clone", "-q", &disk::shown(&remote), "other"]);
    test.save("right/other/src/main.rs", "theirs\n");
    test.git("right/other", &["commit", "-qam", "theirs"]);
    test.git("right/other", &["push", "-q"]);
    test.open(&["left/app"]);
    test.trust("left/app");
    let file = test.file("left/app", "src/main.rs");
    test.write("mine ");
    let repo = test.repo("left/app");
    test.app.pull(&repo);
    test.done(&repo);
    assert!(test.is_asked(), "{}", said(&repo));
    test.app.cancel_question();
    test.settle();
    assert_eq!(test.disk("left/app/src/main.rs"), "// left\nfn main() {}\n");
    assert_eq!(text(&file), "mine // left\nfn main() {}\n");
    test.control("z");
    test.wait_until(|_| !unsaved(&file));
    test.app.pull(&repo);
    test.done(&repo);
    assert!(!test.is_asked());
    assert_eq!(test.disk("left/app/src/main.rs"), "theirs\n");
    test.wait_until(|_| text(&file) == "theirs\n");
    assert!(said(&repo).starts_with("Pulled"), "{}", said(&repo));
    // It can be edited and saved as before.
    test.write("mine ");
    test.control("s");
    test.wait_until(|_| !unsaved(&file));
    assert_eq!(test.disk("left/app/src/main.rs"), "mine theirs\n");
}

#[test]
fn a_new_branch_is_pushed_only_after_a_question() {
    let mut test = Test::with_repositories();
    let remote = test.path("remote.git");
    fs::create_dir(&remote).unwrap();
    git(&remote, &["init", "-q", "--bare"]);
    test.git("left/app", &["remote", "add", "origin", &disk::shown(&remote)]);
    test.open(&["left/app"]);
    test.trust("left/app");
    let repo = test.repo("left/app");
    test.app.push(&repo);
    test.done(&repo);
    let Some(Question::Ask(ask)) = test.app.question.get_untracked() else { panic!("no question") };
    assert_eq!(git(&remote, &["for-each-ref"]), "");
    assert_eq!(ask.choices.len(), 1);
    assert_eq!(ask.choices[0].0, "Push to origin/main");
    test.app.cancel_question();
    (ask.choices[0].2)();
    test.done(&repo);
    assert!(said(&repo).starts_with("Pushed main"), "{}", said(&repo));
    assert_eq!(git(&remote, &["rev-parse", "main"]), test.git("left/app", &["rev-parse", "HEAD"]));
    // From now on it is known.
    test.git("left/app", &["commit", "-q", "--allow-empty", "-m", "x"]);
    test.app.push(&repo);
    test.done(&repo);
    assert!(!test.is_asked());
    assert_eq!(git(&remote, &["rev-parse", "main"]), test.git("left/app", &["rev-parse", "HEAD"]));
}

#[test]
fn the_list_is_used_with_the_keys() {
    let mut test = Test::repositories();
    test.expect_an_editor_to_go();
    for name in ["a", "b", "c"] {
        test.save(&format!("left/app/{name}"), "1\n");
    }
    test.look("left/app");
    test.key(Key::Character("G".into()), CONTROL | SHIFT);
    let shown = |test: &Test| test.app.source.shown(test.app);
    assert_eq!(shown(&test), ["Untracked 3", "  U a", "  U b", "  U c"]);
    // Out of the message and into the list.
    test.key(Key::Named(NamedKey::Tab), Modifiers::default());
    test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
    test.key(Key::Named(NamedKey::ArrowDown), SHIFT);
    let repo = test.repo("left/app");
    test.key(Key::Character(" ".into()), Modifiers::default());
    test.done(&repo);
    assert_eq!(shown(&test), ["Staged 2", "  A a", "  A b", "Untracked 1", "  U c"]);
    // The keys have gone on to what was next.
    test.key(Key::Character(" ".into()), Modifiers::default());
    test.done(&repo);
    assert_eq!(shown(&test), ["Staged 3", "  A a", "  A b", "  A c"]);
    test.key(Key::Named(NamedKey::Home), Modifiers::default());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert!(Effect::untrack(|| test.app.current_tab()).and_then(Tab::diff).is_some());
    test.key(Key::Character("g".into()), CONTROL | SHIFT);
    assert!(!test.app.source.has_keyboard());
    test.key(Key::Named(NamedKey::Tab), Modifiers::default());
    assert!(test.app.source.has_keyboard());
    test.key(Key::Character("g".into()), CONTROL | SHIFT);
    assert!(!test.app.source.has_keyboard());
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    assert!(!test.app.source.is_open.get_untracked());
}

#[test]
fn a_window_stays_open_while_git_works() {
    let mut test = Test::repositories();
    test.expect_an_editor_to_go();
    let hook = test.path("left/app/.git/hooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\nsleep 2\n").unwrap();
    test.save("left/app/new", "x");
    test.look("left/app");
    test.stage("left/app", "new");
    let (repo, root) = (test.repo("left/app"), test.root("left/app"));
    test.app.source.open(test.app, Some(repo.clone()));
    test.settle();
    test.write("m");
    // To settle would be to wait for the end of it.
    test.window.key_press(Key::Named(NamedKey::Enter), Code::Enter, CONTROL);
    assert!(repo.is_busy());
    assert!(!test.app.close(Closing::Root(root.id)));
    assert!(!test.app.close(Closing::Window));
    // The other one can be closed.
    let other = test.root("right/app");
    test.app.close(Closing::Root(other.id));
    assert_eq!(test.roots(), ["left/app"]);
    // A press on a button takes the keyboard from the message.
    test.window.pointer_down(70.0, 23.0);
    test.window.pointer_up(70.0, 300.0);
    test.app.decide_trust(&root, false);
    assert_eq!(root.trust.get_untracked(), Some(true));
    assert!(test.notice().contains("still at work in app"), "{}", test.notice());
    assert!(repo.is_busy());
    test.done(&repo);
    assert_eq!(test.git("left/app", &["log", "-1", "--format=%s"]), "m\n");
    test.write("n");
    assert_eq!(repo.message_text(), "n", "it has the keyboard again");
    test.app.close(Closing::Root(root.id));
    test.settle();
    assert!(test.roots().is_empty());
}

#[test]
fn a_folder_stays_open_for_git_that_begins_behind_its_question() {
    let mut test = Test::repositories();
    test.expect_an_editor_to_go();
    let hook = test.path("left/app/.git/hooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\nsleep 2\n").unwrap();
    test.save("left/app/new", "x");
    test.look("left/app");
    test.stage("left/app", "new");
    let (repo, root) = (test.repo("left/app"), test.root("left/app"));
    test.app.source.open(test.app, Some(repo.clone()));
    test.settle();
    test.write("m");
    test.file("left/app", "src/main.rs");
    test.write("L");
    assert!(!test.app.close(Closing::Root(root.id)));
    test.app.commit(&repo);
    assert!(repo.is_busy());
    // The file is on disk long before Git is done.
    test.app.save_and_close();
    test.done(&repo);
    assert!(!test.is_asked());
    assert!(test.notice().contains("still at work in app"), "{}", test.notice());
    assert_eq!(test.roots(), ["left/app", "right/app"]);
    assert_eq!(test.git("left/app", &["log", "-1", "--format=%s"]), "m\n");
    assert!(test.disk("left/app/src/main.rs").starts_with("L//"));
    assert!(test.app.close(Closing::Root(root.id)));
}

#[test]
fn a_conflict_is_solved_only_after_a_question() {
    let mut test = Test::with_repositories();
    let there = "left/app";
    test.git(there, &["switch", "-qc", "theirs"]);
    test.save("left/app/src/main.rs", "theirs\n");
    test.git(there, &["commit", "-qam", "theirs"]);
    test.git(there, &["switch", "-q", "main"]);
    test.save("left/app/src/main.rs", "mine\n");
    test.git(there, &["commit", "-qam", "mine"]);
    // It stops at the conflict, which is no success.
    let folder = test.path(there);
    let merge = std::panic::catch_unwind(|| git(&folder, &["merge", "-q", "theirs"]));
    assert!(merge.is_err());
    test.open(&[there]);
    test.trust(there);
    let repo = test.repo(there);
    test.app.source.open(test.app, Some(repo.clone()));
    test.settle();
    assert_eq!(test.app.source.shown(test.app), ["Conflicts 1", "  ! src/main.rs"]);
    // Stage All leaves it alone.
    let changes = repo.status.get_untracked().unwrap().changes.clone();
    test.key(Key::Named(NamedKey::Tab), Modifiers::default());
    test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
    test.key(Key::Character(" ".into()), Modifiers::default());
    assert!(test.is_asked());
    test.app.cancel_question();
    test.settle();
    assert_eq!(repo.status.get_untracked().unwrap().changes, changes);
    test.save("left/app/src/main.rs", "both\n");
    test.key(Key::Character(" ".into()), Modifiers::default());
    let Some(Question::Ask(ask)) = test.app.question.get_untracked() else { panic!("no question") };
    test.app.cancel_question();
    (ask.choices[0].2)();
    test.done(&repo);
    assert_eq!(test.app.source.shown(test.app), ["Staged 1", "  M src/main.rs"]);
    test.key(Key::Character("g".into()), CONTROL | SHIFT);
    test.write("merged");
    test.key(Key::Named(NamedKey::Enter), CONTROL);
    test.done(&repo);
    assert_eq!(test.git(there, &["log", "-1", "--format=%s %p"]).split(' ').count(), 3);
    assert_eq!(test.git(there, &["show", "HEAD:src/main.rs"]), "both\n");
}
