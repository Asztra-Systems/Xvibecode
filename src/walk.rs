//! Goes through the files of the open folders, for as long as somebody waits for it.
//! Nothing is kept: the next time looks at what is there then.
//!
//! What a project ignores is left out, and so are the insides of Git and what package
//! managers and compilers put beside the sources.

use std::cell::Cell;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use floem::prelude::*;
use floem::reactive::{ExtSendTrigger, register_ext_trigger};
use floem::views::editor::core::xi_rope::Rope;
use ignore::{DirEntry, WalkBuilder, WalkState};
use memchr::{memchr, memchr2_iter};

use crate::app::background;

/// The first is shown at once, and then what comes within such a moment together. Every time is work for the window.
const MOMENT: Duration = Duration::from_millis(50);
/// More files than this are not offered.
pub const MOST_FILES: usize = 200_000;
/// Nobody reads more lines than this.
pub const MOST_LINES: usize = 5_000;
/// A larger file is no source.
const LARGEST: u64 = 16 * 1024 * 1024;
/// These are made by tools, and some projects forget to ignore them.
const MADE_BY_TOOLS: [&str; 5] = ["node_modules", "bower_components", "__pycache__", ".venv", ".git"];
/// As much of a line as is shown, and how much of that is before the match. This is so
/// little that the match can be seen in an explorer of the usual width.
const SHOWN: (usize, usize) = (240, 12);

/// One time through the files. What it finds comes to the UI thread while it goes on.
pub struct Walk {
    scope: Scope,
    stop: Arc<AtomicBool>,
}

/// What it had to leave out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct End {
    /// There is more than anybody wants to see.
    pub is_cut: bool,
    /// Too large, or not to be read.
    pub skipped: usize,
}

struct Shared<T> {
    found: Mutex<Vec<T>>,
    is_told: AtomicBool,
    changed: ExtSendTrigger,
    count: AtomicUsize,
    skipped: AtomicUsize,
}

impl<T> Shared<T> {
    fn push(&self, item: T) {
        self.found.lock().unwrap().push(item);
        if !self.is_told.swap(true, SeqCst) {
            register_ext_trigger(self.changed);
        }
    }

    fn take(&self) -> Vec<T> {
        self.is_told.store(false, SeqCst);
        std::mem::take(&mut *self.found.lock().unwrap())
    }
}

impl Walk {
    fn start<T: Send + 'static>(
        scope: Scope,
        work: impl FnOnce(&Shared<T>, &AtomicBool) + Send + 'static,
        most: usize,
        take: impl Fn(Vec<T>) + 'static,
        end: impl FnOnce(End) + 'static,
    ) -> Self {
        let (scope, stop) = (scope.create_child(), Arc::new(AtomicBool::new(false)));
        let shared = Arc::new(Shared {
            found: Mutex::default(),
            is_told: AtomicBool::new(false),
            changed: scope.enter(ExtSendTrigger::new),
            count: AtomicUsize::new(0),
            skipped: AtomicUsize::new(0),
        });
        let take = std::rc::Rc::new(take);
        let (told, take_some, stopped) = (shared.clone(), take.clone(), stop.clone());
        let next = Cell::new(Instant::now());
        let deliver = move || {
            let (told, take_some, stopped) = (told.clone(), take_some.clone(), stopped.clone());
            let wait = next.get().saturating_duration_since(Instant::now());
            next.set(Instant::now() + wait + MOMENT);
            Timer::after(wait, move || {
                if !stopped.load(SeqCst) {
                    take_some(told.take());
                }
            });
        };
        scope.enter(|| shared.changed.on_delivery(deliver));
        let (worker, stopped) = (shared.clone(), stop.clone());
        background(
            scope,
            move || work(&worker, &stopped),
            move |()| {
                take(shared.take());
                let is_cut = shared.count.load(SeqCst) > most;
                end(End { is_cut, skipped: shared.skipped.load(SeqCst) });
            },
        );
        Self { scope, stop }
    }

    /// All the files, each with the number of its root.
    pub fn files(
        scope: Scope,
        roots: Vec<PathBuf>,
        take: impl Fn(Vec<(usize, PathBuf)>) + 'static,
        end: impl FnOnce(End) + 'static,
    ) -> Self {
        let work = move |shared: &Shared<_>, stop: &AtomicBool| {
            go_through(&roots, stop, &shared.skipped, |root, entry| {
                if shared.count.fetch_add(1, SeqCst) >= MOST_FILES {
                    return WalkState::Quit;
                }
                let path = entry.path().strip_prefix(&roots[root]).unwrap_or(entry.path());
                shared.push((root, path.to_owned()));
                WalkState::Continue
            });
        };
        Self::start(scope, work, MOST_FILES, take, end)
    }

    /// The lines that have this text, with the files they are in. Some files have a
    /// newer text in an editor.
    pub fn lines(
        scope: Scope,
        roots: Vec<PathBuf>,
        wanted: String,
        edited: Vec<(PathBuf, Rope)>,
        take: impl Fn(Vec<Found>) + 'static,
        end: impl FnOnce(End) + 'static,
    ) -> Self {
        let work = move |shared: &Shared<_>, stop: &AtomicBool| {
            go_through(&roots, stop, &shared.skipped, |root, entry| {
                let edited = edited.iter().find(|(path, _)| path == entry.path()).map(|(_, text)| String::from(text));
                let text = match edited {
                    Some(text) => text.into_bytes(),
                    None => match entry.metadata().map(|about| about.len()) {
                        Ok(length) if length <= LARGEST => match fs::read(entry.path()) {
                            Ok(text) => text,
                            Err(_) => {
                                shared.skipped.fetch_add(1, SeqCst);
                                return WalkState::Continue;
                            }
                        },
                        _ => {
                            shared.skipped.fetch_add(1, SeqCst);
                            return WalkState::Continue;
                        }
                    },
                };
                // The mark at its start is no part of the text.
                let text = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&text);
                let before = shared.count.load(SeqCst);
                if before > MOST_LINES {
                    return WalkState::Quit;
                }
                let lines = lines_with(text, wanted.as_bytes(), MOST_LINES + 1 - before);
                if lines.is_empty() {
                    return WalkState::Continue;
                }
                let before = shared.count.fetch_add(lines.len(), SeqCst);
                let lines: Vec<_> = lines.into_iter().take(MOST_LINES.saturating_sub(before)).collect();
                if !lines.is_empty() {
                    let path = entry.path().strip_prefix(&roots[root]).unwrap_or(entry.path()).to_owned();
                    shared.push(Found { root, path, lines });
                }
                WalkState::Continue
            });
        };
        Self::start(scope, work, MOST_LINES, take, end)
    }

    /// Nothing comes from it any more.
    pub fn end(&self) {
        self.stop.store(true, SeqCst);
        self.scope.dispose();
    }
}

/// The lines of a file with the wanted text.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub root: usize,
    /// From the root on.
    pub path: PathBuf,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Line {
    /// Counted from one, as people do.
    pub number: usize,
    /// Where the first match is in the whole text.
    pub start: usize,
    /// The line, or the part of it with that match, and where the matches are in it.
    pub text: String,
    pub marks: Vec<Range<usize>>,
}

fn is_wanted(entry: &DirEntry) -> bool {
    if entry.depth() == 0 {
        return true;
    }
    if entry.file_name() == ".git" {
        // In a worktree it is a file.
        return false;
    }
    let is_folder = entry.file_type().is_some_and(|kind| kind.is_dir());
    let is_made = |entry: &DirEntry| {
        // Compilers and others leave this mark in what they can make again.
        MADE_BY_TOOLS.iter().any(|name| entry.file_name() == *name) || entry.path().join("CACHEDIR.TAG").exists()
    };
    !is_folder || !is_made(entry)
}

/// Each file, on several threads. It blocks until all of them are done.
fn go_through(
    roots: &[PathBuf],
    stop: &AtomicBool,
    skipped: &AtomicUsize,
    each: impl Fn(usize, &DirEntry) -> WalkState + Sync,
) {
    // One is left for the window.
    let threads = std::thread::available_parallelism().map_or(2, |count| count.get().saturating_sub(1)).clamp(1, 8);
    for (at, root) in roots.iter().enumerate() {
        let mut walk = WalkBuilder::new(root);
        walk.hidden(false).require_git(false).follow_links(false).threads(threads).filter_entry(is_wanted);
        walk.build_parallel().run(|| {
            Box::new(|entry| {
                if stop.load(SeqCst) {
                    return WalkState::Quit;
                }
                match entry {
                    Ok(entry) if entry.file_type().is_some_and(|kind| kind.is_file()) => each(at, &entry),
                    Ok(_) => WalkState::Continue,
                    Err(_) => {
                        skipped.fetch_add(1, SeqCst);
                        WalkState::Continue
                    }
                }
            })
        });
    }
}

/// The case of ASCII letters makes no difference, as in the search of a file. Something
/// that is no text has no lines.
fn lines_with(text: &[u8], wanted: &[u8], most: usize) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let Some(first) = wanted.first() else { return lines };
    if memchr(0, text).is_some() {
        return lines;
    }
    let (mut number, mut counted, mut from, mut line_end) = (1, 0, 0, 0);
    for at in memchr2_iter(first.to_ascii_lowercase(), first.to_ascii_uppercase(), text) {
        let end = at + wanted.len();
        if at < from || end > text.len() || !text[at..end].eq_ignore_ascii_case(wanted) {
            continue;
        }
        from = end;
        if at < line_end {
            // Another one in the same line.
            continue;
        }
        if lines.len() == most {
            break;
        }
        number += memchr::memchr_iter(b'\n', &text[counted..at]).count();
        counted = at;
        let start = memchr::memrchr(b'\n', &text[..at]).map_or(0, |before| before + 1);
        line_end = memchr(b'\n', &text[at..]).map_or(text.len(), |after| at + after);
        let (shown, marks) = shorten(&text[start..line_end], at - start, wanted);
        lines.push(Line { number, start: at, text: shown, marks });
    }
    lines
}

/// The part of a line around its first match, and where all the matches are in that.
fn shorten(line: &[u8], at: usize, wanted: &[u8]) -> (String, Vec<Range<usize>>) {
    let is_start = |at: usize| line.get(at).is_none_or(|byte| byte & 0xC0 != 0x80);
    let indent = line.iter().take_while(|byte| byte.is_ascii_whitespace()).count().min(at);
    let mut start = if at - indent > SHOWN.1 { at - SHOWN.1 } else { indent };
    while !is_start(start) {
        start += 1;
    }
    let mut end = line.len().min(start + SHOWN.0.max(SHOWN.1 + wanted.len()));
    while !is_start(end) {
        end += 1;
    }
    let mut text = String::from(if start > indent { "…" } else { "" });
    text += String::from_utf8_lossy(&line[start..end]).trim_end();
    let (mut marks, mut from) = (Vec::new(), 0);
    while let Some(part) = text.as_bytes().get(from..from + wanted.len()) {
        if part.eq_ignore_ascii_case(wanted) && text.is_char_boundary(from) {
            marks.push(from..from + wanted.len());
            from += wanted.len();
        } else {
            from += 1;
        }
    }
    (text, marks)
}

/// The folder of a file, as it is shown beside its name.
pub fn inside(path: &Path) -> String {
    path.parent().map(|folder| folder.display().to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, wanted: &str) -> Vec<(usize, usize, String)> {
        let lines = lines_with(text.as_bytes(), wanted.as_bytes(), 100);
        lines.into_iter().map(|line| (line.number, line.start, line.text)).collect()
    }

    #[test]
    fn each_line_comes_once_with_its_number() {
        let line = |number, start, text: &str| (number, start, text.to_owned());
        let text = "one\r\n\ttwo Two\r\n\r\n  é tWo\nend two";
        assert_eq!(found(text, "two"), [line(2, 6, "two Two"), line(4, 22, "é tWo"), line(5, 30, "end two")]);
        assert_eq!(found("aaaa", "aa"), [line(1, 0, "aaaa")]);
        assert_eq!((found(text, ""), found(text, "three"), found("two\0", "two")), (vec![], vec![], vec![]));
        assert_eq!(lines_with(b"x\nx\nx", b"x", 2).len(), 2);
    }

    #[test]
    fn a_long_line_is_cut_around_the_match() {
        let text = format!("{}wanted{}", "é".repeat(500), "x".repeat(500));
        let line = lines_with(text.as_bytes(), b"WANTED", 9).remove(0);
        assert_eq!((line.start, line.marks.len()), (1000, 1));
        assert!(line.text.starts_with("…é") && line.text.len() < 300);
        assert_eq!(&line.text[line.marks[0].clone()], "wanted");
        let twice = lines_with(b"    let a = a;", b"a", 9).remove(0);
        assert_eq!((twice.text.as_str(), twice.marks), ("let a = a;", vec![4..5, 8..9]));
    }

    #[test]
    fn what_is_ignored_or_made_by_tools_is_passed_over() {
        let folder = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = folder.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(".gitignore", "*.log\n/out\n");
        write(".env", "");
        write("src/a.rs", "");
        write("src/.gitignore", "made.rs\n");
        for passed in ["b.log", "out/c", "src/made.rs", ".git/config", "deep/node_modules/x/index.js", "target/o"] {
            write(passed, "");
        }
        write("target/CACHEDIR.TAG", "");
        let (paths, roots) = (Mutex::new(Vec::new()), [folder.path().to_owned()]);
        go_through(&roots, &AtomicBool::new(false), &AtomicUsize::new(0), |_, entry| {
            let path = entry.path().strip_prefix(folder.path()).unwrap();
            paths.lock().unwrap().push(path.to_string_lossy().replace('\\', "/"));
            WalkState::Continue
        });
        let mut paths = paths.into_inner().unwrap();
        paths.sort();
        assert_eq!(paths, [".env", ".gitignore", "src/.gitignore", "src/a.rs"]);
    }
}
