//! Unsaved text that outlives the program: what is told to the thread that keeps it, and what an earlier window left,
//! which is offered here until somebody decides about it. Nothing of it is opened, saved or thrown away by itself.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use floem::prelude::*;
use floem::reactive::{ExtSendTrigger, register_ext_trigger};

use crate::app::{App, Ask, Question, Tab, background, find_roots};
use crate::disk::{self, Trouble};
use crate::drafts::{self, Drafts, Left};
use crate::editor::OpenFile;
use crate::prefs::Prefs;
use crate::theme::{self, Weight, button, shortened};

/// How many are seen at once. The others are scrolled to.
const SEEN: f64 = 4.0;
const ROW: f64 = 34.0;

/// Those that this window writes.
pub fn drafts_of(prefs: &Prefs, failed: ExtSendTrigger) -> Rc<Drafts> {
    let folder = prefs.drafts().filter(|_| prefs.keeps_unsaved_text());
    Rc::new(Drafts::new(folder, move || register_ext_trigger(failed)))
}

impl App {
    /// Tell of everything that is unsaved, after each edit. `failed` says that it could not be kept.
    pub fn follow_unsaved(self, failed: ExtSendTrigger) {
        failed.on_delivery(move || {
            if let Some(why) = self.drafts.with_untracked(|drafts| drafts.trouble()) {
                let what =
                    "Unsaved text cannot be kept for the case that Xvibecode ends without asking. Save it yourself.";
                self.notice.set(Some(format!("{what} {why}")));
            }
        });
        Effect::new(move |_| {
            // To know what they are is enough here. All that changes comes with one of these.
            self.tabs.with(|tabs| {
                for file in tabs.iter().cloned().filter_map(Tab::file) {
                    file.revision.track();
                    file.unsaved.track();
                    file.path.track();
                    file.trouble.track();
                }
            });
            self.tell_unsaved();
        });
    }

    fn tell_unsaved(self) {
        let unsaved = self.open_files().into_iter().filter(|file| file.unsaved.get_untracked());
        let draft = |file: Rc<OpenFile>| {
            let root = Effect::untrack(|| self.root(file.root.get_untracked()));
            Some((file.id, file.draft(root?.path.clone())))
        };
        let unsaved = unsaved.filter_map(draft).collect();
        self.drafts.with_untracked(|drafts| drafts.follow(unsaved));
    }

    /// What is not written down yet is, before Windows ends the session.
    #[cfg(windows)]
    pub fn watch_session(self) {
        Timer::next_frame(move || {
            self.with_window_handle(|app, window| app.drafts.with_untracked(|drafts| drafts.watch_session(window)))
        });
    }

    /// See what windows that are gone have left.
    pub fn look_for_left(self) {
        let Some(folder) = self.prefs.with_untracked(Prefs::drafts) else { return };
        let shown = disk::shown(&folder);
        background(
            self.scope,
            move || drafts::left(&folder),
            move |(left, damaged)| {
                if damaged > 0 {
                    let what = if damaged == 1 { "One text".into() } else { format!("{damaged} texts") };
                    self.notice.set(Some(format!("{what} that was not saved cannot be read. It stays in {shown}.")));
                }
                self.left.set(left.into_iter().map(Arc::new).collect());
            },
        );
    }

    /// Open it as unsaved text of its file. The folder is opened for that if it has to be, as restricted as it is.
    pub fn open_left(self, left: Arc<Left>) {
        if self.root_of(&left.path).is_some() {
            return self.read_for_left(left);
        }
        let (prefs, root) = (self.prefs.get_untracked(), left.root.clone());
        background(
            self.scope,
            move || find_roots(&prefs, vec![root]),
            move |found| {
                self.add_roots(found);
                // If not, it was said why.
                if self.root_of(&left.path).is_some() {
                    self.read_for_left(left);
                }
            },
        );
    }

    fn read_for_left(self, left: Arc<Left>) {
        let path = left.path.clone();
        let read = move || {
            // A link leads to another file, which this text is not of.
            let is_itself = std::fs::canonicalize(&path).map(|real| real == path);
            if is_itself.is_ok_and(|is_itself| !is_itself) { Err(Trouble::Changed) } else { disk::load(&path) }
        };
        background(self.scope, read, move |found| {
            // A second click, or the folder was removed.
            let is_offered = self.left.with_untracked(|all| all.iter().any(|other| other.id == left.id));
            let Some(root) = self.root_of(&left.path).filter(|_| is_offered) else { return };
            let name = disk::name(&left.path);
            let open = self.open_files().into_iter().find(|file| file.path.get_untracked() == left.path);
            if open.as_ref().is_some_and(|file| file.unsaved.get_untracked() || file.is_held()) {
                let why = "has other unsaved text. Save or close it first, or save a copy of this one.";
                return self.notice.set(Some(format!("{name} {why}")));
            }
            if found.as_ref().is_ok_and(|found| *found == left.text) {
                self.notice.set(Some(format!("{name} has this text already.")));
                return self.forget_left(&left);
            }
            let is_new = open.is_none();
            let file = open.unwrap_or_else(|| {
                OpenFile::new(self.scope.create_child(), root.id, left.path.clone(), left.text.clone())
            });
            file.restore(&left.text, found.map(|found| (left.is_from(&found), found)));
            if is_new {
                self.add_tab(Tab::File(file.clone()), self.place_for_file(), true);
            }
            // It goes only once it is written down for this window.
            self.tell_unsaved();
            self.drafts.with_untracked(|drafts| drafts.take(file.id, file.revision.get_untracked(), left.clone()));
            self.left.update(|all| all.retain(|other| other.id != left.id));
            self.show(file.id);
        });
    }

    fn save_left(self, left: Arc<Left>) {
        let (text, path) = (left.text.clone(), left.path.clone());
        self.save_as(&left.path, move |target, then| {
            background(self.scope, move || disk::save_copy(&target, &text, &path), then);
        });
    }

    pub fn ask_about_left(self, left: Arc<Left>) {
        let details = format!(
            "{}\n\nThis text was never saved and is nowhere else. The file itself stays as it is.",
            disk::shown(&left.path)
        );
        self.bring_up(Question::Ask(Ask {
            what: format!("Discard the unsaved text of {}?", disk::name(&left.path)),
            details,
            is_careful: true,
            choices: vec![("Discard".into(), Weight::Plain, Rc::new(move || self.forget_left(&left)))],
        }));
    }

    fn forget_left(self, left: &Arc<Left>) {
        self.left.update(|all| all.retain(|other| other.id != left.id));
        let left = left.clone();
        background(
            self.scope,
            move || left.remove(),
            move |removed| {
                if let Err(error) = removed {
                    self.notice.set(Some(format!("It could not be removed, and will be offered again. {error}")));
                }
            },
        );
    }
}

fn ago(since: SystemTime) -> String {
    let minutes = since.elapsed().unwrap_or_default().as_secs() / 60;
    let count = |number: u64, one: &str| format!("{number} {one}{} ago", if number == 1 { "" } else { "s" });
    match minutes {
        0 => "just now".into(),
        1..60 => count(minutes, "minute"),
        60..1440 => count(minutes / 60, "hour"),
        _ => count(minutes / 1440, "day"),
    }
}

/// What was left, with what can be done about it.
pub fn view(app: App) -> impl IntoView {
    let line = move |left: Arc<Left>| {
        let act = |label, weight, act: fn(App, Arc<Left>)| {
            let left = left.clone();
            button(label, weight, move || {
                app.return_keyboard();
                act(app, left.clone());
            })
        };
        let name = disk::name(&left.path);
        let place = left.path.parent().map(PathBuf::from).unwrap_or_default();
        Stack::horizontal()
            .children((
                theme::file_icon(app, move || name.clone()),
                Label::new(disk::name(&left.path)).style(|s| s.apply(shortened())),
                // This gives way first.
                Label::new(format!("{} · {}", disk::shown(&place), ago(left.since)))
                    .style(move |s| s.apply(shortened()).flex_shrink(50.0).color(app.colors().subtle)),
                Empty::new().style(|s| s.flex_grow(1.0)),
                act("Discard", Weight::Quiet, App::ask_about_left),
                act("Save a Copy…", Weight::Quiet, App::save_left),
                act("Open", Weight::Plain, App::open_left),
            ))
            .style(|s| s.width_full().height(ROW).flex_shrink(0.0).gap(8.0).items_center())
    };
    let rows = Stack::vertical().keyed_children(move || app.left.get(), |left| left.id, line);
    let rows = rows.style(|s| s.width_full());
    let rows = Scroll::new(rows).style(|s| s.width_full().max_height(SEEN * ROW));
    let head = Label::new("Xvibecode ended with unsaved text. Open it to look at it. Nothing is saved by that.")
        .style(|s| s.apply(theme::wrapped()).padding_vert(6.0));
    Stack::vertical().children((head, rows)).style(move |s| {
        s.apply(theme::raised())
            .margin_horiz(theme::GAP)
            .margin_top(theme::GAP)
            .padding_vert(4.0)
            .padding_left(14.0)
            .padding_right(6.0)
            .flex_shrink(0.0)
            .apply_if(app.left.with(Vec::is_empty), |s| s.hide())
    })
}
