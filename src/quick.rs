//! Quick Open: type some of a name, and Enter opens the file.

use std::path::{MAIN_SEPARATOR, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use floem::accesskit::Role;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::prelude::*;

use crate::app::{App, Id, background};
use crate::disk;
use crate::explorer::Rows;
use crate::theme::{self, semibold, shortened};
use crate::walk::{End, MOST_FILES, Walk, inside};

const ROW: f64 = 30.0;
const WIDTH: f64 = 600.0;
/// So many are offered. Another letter is quicker than going through more.
const MOST: usize = 100;
const VISIBLE: f64 = 11.0;

type Files = Vec<(usize, PathBuf)>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Hit {
    root: Id,
    /// From the root on.
    path: PathBuf,
}

/// The files as they come in, and what is offered of them.
#[derive(Clone, Copy)]
pub struct Quick {
    pub is_open: RwSignal<bool>,
    query: RwSignal<String>,
    walk: RwSignal<Option<Rc<Walk>>>,
    /// The roots that were open when it began.
    roots: RwSignal<Vec<(Id, PathBuf)>>,
    files: RwSignal<Vec<Arc<Files>>>,
    /// Nothing while it still goes on.
    end: RwSignal<Option<End>>,
    hits: RwSignal<Rc<Vec<Hit>>>,
    /// What these were looked for with.
    answered: RwSignal<Option<String>>,
    at: RwSignal<usize>,
    is_busy: RwSignal<bool>,
    is_outdated: RwSignal<bool>,
    /// Enter was pressed before the answer was there.
    is_awaited: RwSignal<bool>,
}

impl Quick {
    pub fn new() -> Self {
        Self {
            is_open: RwSignal::new(false),
            query: RwSignal::new(String::new()),
            walk: RwSignal::new(None),
            roots: RwSignal::new(Vec::new()),
            files: RwSignal::new(Vec::new()),
            end: RwSignal::new(None),
            hits: RwSignal::new(Rc::default()),
            answered: RwSignal::new(None),
            at: RwSignal::new(0),
            is_busy: RwSignal::new(false),
            is_outdated: RwSignal::new(false),
            is_awaited: RwSignal::new(false),
        }
    }

    pub fn open(self, app: App) {
        if self.is_open.get_untracked() || !app.has_roots() {
            return;
        }
        self.query.set(String::new());
        self.answered.set(None);
        self.at.set(0);
        self.is_awaited.set(false);
        self.is_open.set(true);
        self.begin(app);
    }

    /// Read the folders, also again when other ones are open now.
    fn begin(self, app: App) {
        self.stop();
        let roots =
            app.roots.with_untracked(|roots| roots.iter().map(|root| (root.id, root.path.clone())).collect::<Vec<_>>());
        let paths = roots.iter().map(|(_, path)| path.clone()).collect();
        self.roots.set(roots);
        let take = move |files: Files| {
            if !files.is_empty() {
                self.files.update(|all| all.push(Arc::new(files)));
                self.filter(app);
            }
        };
        let end = move |end| {
            self.end.set(Some(end));
            self.filter(app);
        };
        self.walk.set(Some(Rc::new(Walk::files(app.scope, paths, take, end))));
        self.filter(app);
    }

    fn stop(self) {
        if let Some(walk) = self.walk.get_untracked() {
            walk.end();
        }
        self.walk.set(None);
        self.files.set(Vec::new());
        self.end.set(None);
    }

    /// Nothing of it stays.
    fn close(self) {
        self.is_open.set(false);
        self.stop();
        self.hits.set(Rc::default());
    }

    pub fn dismiss(self, app: App) {
        self.close();
        app.return_keyboard();
    }

    /// Look for the best ones, once at a time. What changes in the meantime is looked at
    /// afterwards, so an older answer never comes after a newer one.
    fn filter(self, app: App) {
        if !self.is_open.get_untracked() {
            return;
        }
        if self.is_busy.get_untracked() {
            return self.is_outdated.set(true);
        }
        let (query, roots) = (self.query.get_untracked(), self.roots.get_untracked());
        let open: Vec<_> =
            app.open_files().iter().map(|file| (file.root.get_untracked(), file.path.get_untracked())).collect();
        let names: Vec<_> =
            roots.iter().map(|(id, _)| app.root(*id).map(|root| app.root_name(&root)).unwrap_or_default()).collect();
        let (files, asked) = (self.files.get_untracked(), query.clone());
        self.is_busy.set(true);
        let work = move || {
            if asked.trim().is_empty() {
                // What is open is what one goes back to.
                let relative = |(id, path): (Id, PathBuf)| {
                    let (_, root) = roots.iter().find(|(root, _)| *root == id)?;
                    Some(Hit { root: id, path: path.strip_prefix(root).ok()?.to_owned() })
                };
                return open.into_iter().filter_map(relative).take(MOST).collect();
            }
            let best = best(&files, &names, &asked);
            best.into_iter().map(|(root, path)| Hit { root: roots[root].0, path }).collect::<Vec<_>>()
        };
        background(app.scope, work, move |hits| {
            self.is_busy.set(false);
            let is_outdated = self.is_outdated.get_untracked();
            self.is_outdated.set(false);
            if !self.is_open.get_untracked() {
                return;
            }
            // Whoever has gone down the list stays on the same file while others come in.
            let before = self.answered.get_untracked();
            let same = self.hits.with_untracked(|hits| hits.get(self.at.get_untracked()).cloned());
            let same = same.filter(|_| self.at.get_untracked() > 0 && before.as_ref() == Some(&query));
            self.at.set(same.and_then(|same| hits.iter().position(|hit| *hit == same)).unwrap_or(0));
            self.hits.set(Rc::new(hits));
            self.answered.set(Some(query));
            if is_outdated {
                self.filter(app);
            }
            if self.is_awaited.get_untracked() {
                self.choose(app);
            }
        });
    }

    fn is_answered(self) -> bool {
        self.query.with_untracked(|query| self.answered.with_untracked(|answered| answered.as_ref() == Some(query)))
    }

    /// Open the chosen one, as soon as it is known which one that is.
    fn choose(self, app: App) {
        let hit = self.hits.with_untracked(|hits| hits.get(self.at.get_untracked()).cloned());
        let is_known = self.is_answered() && (hit.is_some() || self.end.with_untracked(Option::is_some));
        self.is_awaited.set(!is_known);
        if let Some(hit) = hit.filter(|_| is_known) {
            self.close();
            match app.root(hit.root) {
                Some(root) => app.open_file(&root, root.path.join(&hit.path)),
                None => app.return_keyboard(),
            }
        }
    }

    fn step(self, by: isize) {
        let count = self.hits.with_untracked(|hits| hits.len());
        self.is_awaited.set(false);
        if count > 0 {
            self.at.update(|at| *at = (*at as isize + by).rem_euclid(count as isize) as usize);
        }
    }

    fn status(self) -> String {
        let count = self.files.with(|files| files.iter().map(|files| files.len()).sum::<usize>());
        match self.end.get() {
            None => format!("Looking through the folders, {count} files so far"),
            Some(End { is_cut: true, .. }) => format!("Only {MOST_FILES} files are looked at, and there are more."),
            Some(_) if self.query.with(|query| query.trim().is_empty()) => format!("{count} files"),
            Some(End { skipped, .. }) if skipped > 0 => format!("{skipped} folders could not be read."),
            Some(_) if self.hits.with(|hits| hits.is_empty()) && self.answered.with(Option::is_some) => {
                "No matches".into()
            }
            Some(_) => String::new(),
        }
    }

    #[cfg(test)]
    pub fn shown(self) -> Vec<PathBuf> {
        self.hits.with_untracked(|hits| hits.iter().map(|hit| hit.path.clone()).collect())
    }
}

/// The files that fit, the best ones first. Each word has to be somewhere: in the name,
/// in the path, or in the name of the root.
fn best(files: &[Arc<Files>], roots: &[String], query: &str) -> Files {
    let separator = |letter: char| if matches!(letter, '/' | '\\') { MAIN_SEPARATOR } else { letter };
    let words: Vec<Vec<u8>> = query
        .split_whitespace()
        .map(|word| word.chars().map(separator).collect::<String>().to_ascii_lowercase().into_bytes())
        .collect();
    let mut found = Vec::new();
    for (root, path) in files.iter().flat_map(|files| files.iter()) {
        let whole = path.to_string_lossy();
        let name = whole.rfind(MAIN_SEPARATOR).map_or(0, |at| at + 1);
        let word = |word: &Vec<u8>| {
            score(whole.as_bytes(), name, word).or_else(|| {
                let root = roots[*root].as_bytes();
                find(root, word).map(|_| 50)
            })
        };
        if let Some(score) = words.iter().map(word).sum::<Option<i32>>() {
            found.push((-score, whole.len(), root, path));
        }
    }
    if found.len() > MOST {
        found.select_nth_unstable(MOST);
        found.truncate(MOST);
    }
    found.sort_unstable();
    found.into_iter().map(|(_, _, root, path)| (*root, path.clone())).collect()
}

fn find(text: &[u8], word: &[u8]) -> Option<usize> {
    text.windows(word.len()).position(|part| part.eq_ignore_ascii_case(word))
}

/// Whether a word begins here.
fn is_boundary(text: &[u8], at: usize) -> bool {
    let Some(before) = at.checked_sub(1).map(|at| text[at]) else { return true };
    !before.is_ascii_alphanumeric() && before.is_ascii() || before.is_ascii_lowercase() && text[at].is_ascii_uppercase()
}

/// How well a word in small letters fits a path whose last part starts at `name`. A name
/// that is like it comes before one that has it, and both come before the rest of the path.
fn score(path: &[u8], name: usize, word: &[u8]) -> Option<i32> {
    let last = &path[name..];
    if let Some(at) = find(last, word) {
        let is_whole = last.len() == word.len();
        let is_stem = at == 0 && last.get(word.len()) == Some(&b'.');
        return Some(match at {
            0 if is_whole => 1000,
            0 if is_stem => 900,
            0 => 800,
            _ if (0..last.len()).any(|at| is_boundary(last, at) && find(&last[at..], word) == Some(0)) => 700,
            _ => 600,
        });
    }
    if let Some(score) = loose(last, word) {
        return Some(300 + score);
    }
    if find(path, word).is_some() {
        return Some(250);
    }
    loose(path, word)
}

/// The letters are all there, in this order. At the start of a word and beside each other
/// they count more. It is less than 200.
fn loose(text: &[u8], word: &[u8]) -> Option<i32> {
    let (mut at, mut points, mut is_beside) = (0, 0, false);
    for (count, letter) in word.iter().enumerate() {
        let is_it = |at: &usize| text[*at].to_ascii_lowercase() == *letter;
        let next = (at..text.len()).find(is_it)?;
        // The start of a later word is meant more often than the middle of this one.
        let start = (next..text.len()).find(|at| is_it(at) && is_boundary(text, *at));
        let next = match start {
            Some(start) if !(is_boundary(text, next) || is_beside && next == at) => {
                // Not if the rest does not follow.
                let mut after = text[start + 1..].iter();
                let fits = word[count + 1..].iter().all(|letter| after.any(|other| other.eq_ignore_ascii_case(letter)));
                if fits { start } else { next }
            }
            _ => next,
        };
        points += match (is_boundary(text, next), is_beside && next == at) {
            (true, _) => 4,
            (_, true) => 3,
            _ => 1,
        };
        (at, is_beside) = (next + 1, true);
    }
    Some((points * 40 / word.len() as i32).min(199))
}

pub fn view(app: App) -> impl IntoView {
    let quick = app.quick;
    // A folder that comes or goes while it is open.
    Effect::new(move |before: Option<usize>| {
        let turn = app.roots.with(|roots| roots.iter().map(|root| root.id as usize).sum());
        if before.is_some_and(|before| before != turn) && quick.is_open.get_untracked() {
            if app.has_roots() { quick.begin(app) } else { quick.dismiss(app) }
        }
        turn
    });
    Stack::new()
        .children(move || quick.is_open.get().then(|| panel(app)).into_iter().collect::<Vec<_>>())
        .on_event_stop(listener::PointerDown, move |_, _| quick.dismiss(app))
        .style(move |s| s.absolute().inset(0.0).z_index(6).apply_if(!quick.is_open.get(), |s| s.hide()))
}

fn panel(app: App) -> impl IntoView {
    let quick = app.quick;
    let input = TextInput::new(quick.query).placeholder("Go to a file");
    let view = input.view_id();
    Effect::new(move |before: Option<()>| {
        quick.query.track();
        if before.is_some() {
            quick.is_awaited.set(false);
            quick.filter(app);
        }
    });
    Timer::next_frame(move || {
        if view.is_valid() {
            view.request_focus();
        }
    });
    let input = input
        .on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, pressed| {
                let page = VISIBLE as isize - 1;
                match pressed.event.key {
                    Key::Named(NamedKey::Enter) => quick.choose(app),
                    Key::Named(NamedKey::Escape) => quick.dismiss(app),
                    Key::Named(NamedKey::ArrowDown) => quick.step(1),
                    Key::Named(NamedKey::ArrowUp) => quick.step(-1),
                    Key::Named(NamedKey::PageDown) => quick.step(page),
                    Key::Named(NamedKey::PageUp) => quick.step(-page),
                    // It would leave the only thing here that has the keyboard.
                    Key::Named(NamedKey::Tab) => {}
                    _ => return EventPropagation::Continue,
                }
                EventPropagation::Stop
            },
        )
        .accessible_label("Go to a file")
        .style(move |s| s.apply(theme::input(app.colors())).width_full().height(32.0));
    let list = VirtualStack::with_view(move || Rows(quick.hits.get()), move |hit| row(app, hit))
        .item_size_fixed(|| ROW)
        .scroll_to_item(move || Some(quick.at.get()).filter(|at| *at < quick.hits.with(|hits| hits.len())))
        .style(|s| s.width_full().min_width(0.0));
    let list = Scroll::new(list).accessible_role(Role::ListBox).accessible_label("Files").style(move |s| {
        let count = quick.hits.with(|hits| hits.len()) as f64;
        s.width_full().height(ROW * count.min(VISIBLE)).apply_if(count == 0.0, |s| s.hide())
    });
    let status = Label::new(move || quick.status()).style(move |s| {
        s.apply(shortened())
            .height(20.0)
            .padding_horiz(8.0)
            .font_size(12.0)
            .color(app.colors().subtle)
            .apply_if(quick.status().is_empty(), |s| s.hide())
    });
    let panel = Stack::vertical().children((input, list, status));
    panel.on_event_stop(listener::PointerDown, |_, _| ()).style(move |s| {
        let window = app.window_size();
        let width = WIDTH.min(window.width - 4.0 * theme::GAP);
        s.apply(theme::raised(app.colors()))
            .absolute()
            .inset_left((window.width - width) / 2.0)
            .inset_top(theme::TITLE_BAR + 6.0)
            .width(width)
            .max_height(window.height - theme::TITLE_BAR - 30.0)
            .padding(6.0)
            .gap(6.0)
    })
}

fn row(app: App, hit: Hit) -> impl IntoView {
    let quick = app.quick;
    let (name, folder) = (disk::name(&hit.path), inside(&hit.path));
    // With one root there is nothing to tell apart.
    let root = app.root(hit.root).filter(|_| app.roots.with_untracked(|roots| roots.len() > 1));
    let root = root.map(|root| app.root_name(&root)).unwrap_or_default();
    let (own, chosen, of_file, said) = (hit.clone(), hit.clone(), name.clone(), format!("{name} {folder} {root}"));
    let is_chosen = Memo::new(move |_| quick.hits.with(|hits| hits.get(quick.at.get()) == Some(&own)));
    let quiet = move |s: floem::style::Style| s.apply(shortened()).font_size(12.0).color(app.colors().subtle);
    Stack::horizontal()
        .children((
            theme::file_icon(app, move || of_file.clone()),
            Label::new(name).style(|s| s.apply(shortened()).apply(semibold()).flex_shrink(0.2)),
            Label::new(folder).style(move |s| quiet(s).flex_grow(1.0).flex_basis(0.0)),
            Label::new(root).style(move |s| quiet(s).max_width(40.pct())),
        ))
        .on_event_stop(listener::Click, move |_, _| {
            if let Some(at) = quick.hits.with_untracked(|hits| hits.iter().position(|hit| *hit == chosen)) {
                quick.at.set(at);
                quick.choose(app);
            }
        })
        .accessible_role(Role::ListBoxOption)
        .semantics(move |node| {
            node.set_label(said.clone());
            node.set_selected(is_chosen.get());
        })
        .style(move |s| {
            let c = app.colors();
            s.width_full()
                .height(ROW)
                .padding_horiz(8.0)
                .gap(8.0)
                .items_center()
                .border_radius(7.0)
                .hover(|s| s.background(c.hover))
                .apply_if(is_chosen.get(), |s| s.background(c.selected).hover(|s| s.background(c.selected)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranked(query: &str, paths: &[&str]) -> Vec<String> {
        let files = paths.iter().map(|path| (0, path.split('/').collect::<PathBuf>())).collect();
        let name = |(_, path): (usize, PathBuf)| path.to_string_lossy().replace('\\', "/");
        best(&[Arc::new(files)], &["app".into()], query).into_iter().map(name).collect()
    }

    #[test]
    fn the_name_that_is_meant_comes_first() {
        let paths =
            ["src/domain.rs", "main/readme.md", "src/main_window.rs", "src/main.rs", "src/my_main.rs", "docs/x.md"];
        let main = ["src/main.rs", "src/main_window.rs", "src/my_main.rs", "src/domain.rs", "main/readme.md"];
        assert_eq!(ranked("main", &paths), main);
        assert_eq!(ranked("MAIN.rs", &paths)[0], "src/main.rs");
        assert_eq!(ranked("mw", &paths)[0], "src/main_window.rs");
        assert_eq!(ranked("nothing", &paths), [""; 0]);
    }

    #[test]
    fn folders_and_roots_tell_files_of_one_name_apart() {
        let paths = ["api/mod.rs", "ui/mod.rs", "ui/deep/mod.rs"];
        assert_eq!(ranked("ui/mod", &paths), ["ui/mod.rs", "ui/deep/mod.rs"]);
        assert_eq!(ranked("mod deep", &paths), ["ui/deep/mod.rs"]);
        assert_eq!(ranked("mod app", &paths)[0], "ui/mod.rs");
        assert_eq!(ranked("mod other", &paths), [""; 0]);
    }

    #[test]
    fn letters_in_order_are_enough() {
        let paths = ["src/workspace_layout.rs", "src/wall.rs", "sub/QuickOpenView.ts"];
        assert_eq!(ranked("wsl", &paths), ["src/workspace_layout.rs"]);
        assert_eq!(ranked("qov", &paths), ["sub/QuickOpenView.ts"]);
        assert!(loose(b"abc", b"abcd").is_none() && loose(b"", b"a").is_none());
    }

    #[test]
    fn only_the_best_of_many_are_kept() {
        let names: Vec<_> = (0..5000).map(|at| format!("lib/file{at}.txt")).collect();
        let mut paths: Vec<_> = names.iter().map(String::as_str).collect();
        paths.push("lib/file.txt");
        let ranked = ranked("file", &paths);
        assert_eq!((ranked.len(), ranked[0].as_str()), (MOST, "lib/file.txt"));
        assert_eq!(ranked[1], "lib/file0.txt");
    }
}
