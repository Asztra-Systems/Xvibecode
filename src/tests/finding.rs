//! Quick Open and the search in all folders.

use super::*;
use crate::disk::Kind;

const BOTH: Modifiers = Modifiers::CONTROL.union(Modifiers::SHIFT);

impl Test {
    fn search_for(&mut self, text: &str) {
        self.key(Key::Character("F".into()), BOTH);
        self.settle();
        self.write(text);
        self.until_found();
    }

    fn until_found(&mut self) {
        for _ in 0..6 {
            self.settle();
        }
    }

    fn quick(&self) -> Vec<String> {
        self.app.quick.shown().iter().map(|path| path.to_string_lossy().replace('\\', "/")).collect()
    }

    fn found(&self) -> Vec<String> {
        self.app.search.shown().iter().map(|line| line.replace('\\', "/")).collect()
    }
}

#[test]
fn a_file_is_opened_by_some_of_its_name() {
    let mut test = Test::new();
    let left = test.file("left/app", "src/main.rs");
    test.control("p");
    assert!(test.app.quick.is_open.get_untracked());
    assert_eq!(test.quick(), ["src/main.rs"], "what is open is there at once");
    test.write("main");
    assert_eq!(test.quick(), ["src/main.rs", "src/main.rs"]);
    assert_eq!(text(&left), "// left\nfn main() {}\n", "the letters went to the picker");
    // The same name in the other root.
    test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    assert!(!test.app.quick.is_open.get_untracked());
    let right = test.app.active_file_untracked().unwrap();
    assert_eq!(text(&right), "// right\nfn main() {}\n");
    assert_eq!(test.group(right.id), test.group(left.id));
    test.write("x");
    assert_eq!(text(&right), "x// right\nfn main() {}\n");

    // The name of the root says which one, too. Escape changes nothing.
    test.control("p");
    test.write("notes left");
    assert_eq!(test.quick(), ["notes é ✓.txt"]);
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    assert!(!test.app.quick.is_open.get_untracked() && test.quick().is_empty());
    test.write("y");
    assert_eq!(text(&right), "xy// right\nfn main() {}\n");
    assert_eq!(test.above().len(), 2);
}

#[test]
fn enter_waits_for_the_answer_to_what_was_typed() {
    let mut test = Test::new();
    test.control("p");
    for letter in "notes".chars() {
        test.window.key_press(Key::Character(letter.to_string()), Code::Unidentified, Modifiers::default());
    }
    test.window.key_press(Key::Named(NamedKey::Enter), Code::Enter, Modifiers::default());
    test.until_found();
    assert!(test.app.active_file_untracked().unwrap().path.get_untracked().ends_with("notes é ✓.txt"));
}

impl Test {
    /// Hold a key as a keyboard does. The first repeats come before the next frame, the others after it.
    fn hold(&mut self, key: NamedKey, code: Code) {
        self.window.dispatch_event(pressed(key, code, false));
        self.go_on_holding(key, code);
    }

    fn go_on_holding(&mut self, key: NamedKey, code: Code) {
        for count in 0..11 {
            self.window.dispatch_event(pressed(key, code, true));
            if count > 2 {
                self.settle();
            }
        }
    }
}

fn pressed(key: NamedKey, code: Code, repeat: bool) -> Event {
    Event::Key(KeyboardEvent { key: Key::Named(key), code, repeat, ..KeyboardEvent::default() }.into())
}

#[test]
fn an_enter_that_is_still_held_after_it_chose_writes_into_no_file() {
    for code in [Code::Enter, Code::NumpadEnter] {
        // One that is not open yet, one behind the other, and the one that had the keyboard before.
        for (name, path) in
            [("notes left", "notes é ✓.txt"), ("left main", "src/main.rs"), ("right main", "src/main.rs")]
        {
            let mut test = Test::new();
            let files = [test.file("left/app", "src/main.rs"), test.file("right/app", "src/main.rs")];
            test.control("p");
            test.write(name);
            test.until_found();
            test.hold(NamedKey::Enter, code);
            test.until_found();
            test.go_on_holding(NamedKey::Enter, code);
            let front = test.app.active_file_untracked().unwrap();
            assert!(front.path.get_untracked().ends_with(path), "{name}");
            assert!(!unsaved(&front) && files.iter().all(|file| !unsaved(file)), "{name}: {:?}", text(&front));
            // A press of its own counts at once, and so do its repeats.
            let before = text(&front);
            test.hold(NamedKey::Enter, code);
            assert_eq!(text(&front).matches('\n').count(), before.matches('\n').count() + 12, "{name}");
        }
        let mut test = Test::new();
        test.search_for("MAIN");
        test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
        test.hold(NamedKey::Enter, code);
        test.until_found();
        test.go_on_holding(NamedKey::Enter, code);
        let front = test.app.active_file_untracked().unwrap();
        assert!(!unsaved(&front), "{:?}", text(&front));
    }
}

/// Escape takes back what stands in the line of this shell.
#[test]
fn a_key_that_put_away_what_lay_over_a_shell_is_not_for_the_shell() {
    let mut test = Test::new();
    let terminal = test.terminal("left/app");
    test.write("some");
    test.wait_for(|| screen(&terminal).contains(">some"));
    test.app.quick.open(test.app);
    test.settle();
    test.hold(NamedKey::Escape, Code::Escape);
    test.go_on_holding(NamedKey::Escape, Code::Escape);
    assert!(!test.app.quick.is_open.get_untracked() && test.app.terminal_in_use().is_some());
    test.write("thing");
    test.wait_for(|| screen(&terminal).contains(">something"));
    // One of its own counts.
    test.hold(NamedKey::Escape, Code::Escape);
    test.write("else");
    test.wait_for(|| screen(&terminal).contains(">else"));
}

#[test]
fn a_held_enter_that_named_a_file_writes_nothing_into_it() {
    let mut test = Test::new();
    let root = test.root("left/app");
    test.app.begin_new(&root, root.path.clone(), Kind::File);
    test.settle();
    test.write("new.txt");
    test.hold(NamedKey::Enter, Code::Enter);
    test.until_found();
    test.go_on_holding(NamedKey::Enter, Code::Enter);
    let file = test.app.active_file_untracked().unwrap();
    assert_eq!((text(&file).as_str(), test.disk("left/app/new.txt").as_str(), unsaved(&file)), ("", "", false));
}

/// While text is composed, Windows gives the Enter that ends it another name, and its repeats the usual one.
#[test]
fn an_enter_that_ended_what_was_composed_writes_nothing_else() {
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.hold(NamedKey::Enter, Code::Enter);
    let before = text(&file);
    test.window.dispatch_event(pressed(NamedKey::Process, Code::Enter, false));
    test.go_on_holding(NamedKey::Enter, Code::Enter);
    assert_eq!(text(&file), before);
}

/// It may have chosen something there, as in a window of Windows that opens a file.
#[test]
fn an_enter_that_went_down_in_another_window_is_for_nothing_here() {
    use floem::event::WindowEvent;
    let mut test = Test::new();
    let file = test.file("left/app", "src/main.rs");
    test.hold(NamedKey::Enter, Code::Enter);
    let before = text(&file);
    test.window.dispatch_event(Event::Window(WindowEvent::FocusLost));
    test.settle();
    test.window.dispatch_event(Event::Window(WindowEvent::FocusGained));
    test.settle();
    test.go_on_holding(NamedKey::Enter, Code::Enter);
    assert_eq!(text(&file), before);
    test.hold(NamedKey::Enter, Code::Enter);
    assert_eq!(text(&file).len(), before.len() + 12);
}

#[test]
fn quick_open_follows_the_folders_that_are_open() {
    let mut test = Test::new();
    test.control("p");
    test.write("main");
    assert_eq!(test.quick().len(), 2);
    let root = test.root("left/app");
    test.app.close(Closing::Root(root.id));
    test.until_found();
    assert_eq!(test.quick().len(), 1);
    let root = test.root("right/app");
    test.app.close(Closing::Root(root.id));
    test.until_found();
    assert!(!test.app.quick.is_open.get_untracked());
}

#[test]
fn text_is_found_in_every_root_and_opened_where_it_is() {
    let mut test = Test::new();
    test.search_for("MAIN");
    assert_eq!(
        test.found(),
        ["left/app", "  src/main.rs", "    2: fn main() {}", "right/app", "  src/main.rs", "    2: fn main() {}"]
    );
    assert_eq!(test.app.search.says(), "2 lines in 2 files");
    // The second one, with the keys.
    test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
    test.key(Key::Named(NamedKey::ArrowDown), Modifiers::default());
    test.key(Key::Named(NamedKey::Enter), Modifiers::default());
    let right = test.app.active_file_untracked().unwrap();
    assert_eq!((text(&right).as_str(), right.selected()), ("// right\nfn main() {}\n", Some((12, 16))));
    test.write("other");
    assert_eq!(text(&right), "// right\nfn other() {}\n");

    // What is only in the editor yet is found, and what is only on disk is not.
    test.search_for("other");
    assert_eq!(test.found(), ["right/app", "  src/main.rs", "    2: fn other() {}"]);
    test.search_for("main");
    assert_eq!(test.found()[..2], ["left/app", "  src/main.rs"]);
    assert_eq!(test.found().len(), 3);
    test.key(Key::Named(NamedKey::Escape), Modifiers::default());
    assert!(!test.app.search.is_open.get_untracked() && test.found().is_empty());
    test.write("!");
    assert_eq!(text(&right), "// right\nfn other!() {}\n", "the keyboard is where it was");
}

#[test]
fn a_newer_search_takes_the_place_of_an_older_one() {
    let mut test = Test::new();
    fs::create_dir_all(test.path("left/app/many")).unwrap();
    for at in 0..300 {
        fs::write(test.path("left/app/many").join(format!("{at}.txt")), "needle\n".repeat(30)).unwrap();
    }
    test.search_for("needle");
    let search = test.app.search;
    test.wait_for(|| search.says().starts_with("Only the first"));
    // The words are typed on while it still runs.
    test.search_for("fn");
    assert_eq!(test.found().len(), 6);
    // A root that goes takes its lines along, also in the middle of it.
    test.search_for("needle");
    let root = test.root("left/app");
    test.app.close(Closing::Root(root.id));
    test.until_found();
    assert_eq!((test.found(), test.app.search.says()), (vec![], "Nothing found".into()));
}

#[test]
fn the_keys_for_finding_stay_with_a_shell_that_has_the_keyboard() {
    let mut test = Test::new();
    test.terminal("left/app");
    test.control("p");
    test.key(Key::Character("F".into()), BOTH);
    assert!(!test.app.quick.is_open.get_untracked() && !test.app.search.is_open.get_untracked());
}

#[test]
fn a_new_file_brings_the_tree_back() {
    let mut test = Test::new();
    test.search_for("main");
    let root = test.root("left/app");
    test.app.begin_new(&root, root.path.clone(), crate::disk::Kind::File);
    test.settle();
    assert!(!test.app.search.is_open.get_untracked() && test.app.tree.naming.get_untracked().is_some());
}
