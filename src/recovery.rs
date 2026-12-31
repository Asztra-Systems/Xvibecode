//! Unsaved text that outlives the program: what is told to the thread that keeps it, and what an earlier window left,
//! which is offered here until somebody decides about it. Nothing of it is opened, saved or thrown away by itself.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use floem::prelude::*;
use floem::reactive::{ExtSendTrigger, register_ext_trigger};

use crate::app::{App, Ask, Question, Tab, background, find_roots};
use crate::disk::{self, Contents, Trouble};
use crate::drafts::{self, Drafts};
use crate::editor::OpenFile;
use crate::prefs::Prefs;
use crate::seal;
use crate::store::{self, Found, Left, Plain, System, Windows};
use crate::theme::{self, Weight, button, icon, icons, press_button, shortened};

/// How many are seen at once. The others are scrolled to.
const SEEN: f64 = 4.0;
const ROW: f64 = 34.0;

/// How it stands with the unsaved text of this window.
#[derive(Clone, PartialEq)]
pub struct Protection {
    pub is_on: bool,
    pub trouble: Option<drafts::Trouble>,
}

impl Protection {
    pub fn of(drafts: &Drafts) -> Self {
        Self { is_on: drafts.is_on(), trouble: drafts.trouble() }
    }
}

/// Those that this window writes. `changed` says that its protection has.
pub fn drafts_of(prefs: &Prefs, changed: ExtSendTrigger) -> Rc<Drafts> {
    let folder = prefs.unsaved().filter(|_| seal::IS_THERE);
    let asked = prefs.clone();
    let is_allowed = move || asked.keeps_unsaved_text();
    Rc::new(Drafts::new(folder, Arc::new(Windows), is_allowed, move || register_ext_trigger(changed)))
}

impl App {
    /// Tell of everything that is unsaved, after each edit.
    pub fn follow_unsaved(self, changed: ExtSendTrigger) {
        changed.on_delivery(move || {
            let protection = self.drafts.with_untracked(|drafts| Protection::of(drafts));
            if self.protection.with_untracked(|before| *before != protection) {
                self.protection.set(protection);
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
        let folders = self.prefs.with_untracked(|prefs| prefs.unsaved().zip(prefs.plain_unsaved()));
        let Some((folder, plain)) = folders.filter(|_| seal::IS_THERE) else { return };
        let (shown, plain_shown) = (disk::shown(&folder), disk::shown(&plain));
        let look = move || {
            let system: Arc<dyn System> = Arc::new(Windows);
            let mut found = store::left(&folder, &plain, &system);
            // It was saved, and only this was not done any more. Nobody has to decide about it.
            found.left.retain(|left| {
                let is_saved = !left.may_be_older && read_itself(&left.path).is_ok_and(|saved| saved == left.text);
                !is_saved || left.remove().is_err()
            });
            found
        };
        background(self.scope, look, move |found: Found| {
            let texts = |count| if count == 1 { "One text".into() } else { format!("{count} texts") };
            let mut said = Vec::new();
            if found.damaged > 0 {
                let what = texts(found.damaged);
                said.push(format!("{what} that was not saved cannot be read. It stays in {shown}."));
            }
            if let Some(why) = found.why {
                let what = texts(found.locked);
                said.push(format!("{what} that was not saved cannot be opened now, and is tried again at the next start. It stays in {shown}. {why}"));
            }
            let Plain { damaged, locked, bare, why } = found.plain;
            if damaged > 0 {
                let what = texts(damaged);
                said.push(format!("{what} of an earlier version cannot be read as a whole. It stays in {plain_shown} and is not encrypted."));
            }
            if locked + bare > 0 {
                let (what, why) = (texts(locked + bare), why.unwrap_or_default());
                said.push(format!("{what} of an earlier version could not be encrypted yet, and can be read in {plain_shown}. It is tried again at the next start. {why}"));
            }
            if !said.is_empty() {
                self.notice.set(Some(said.join(" ")));
            }
            self.left.set(found.left.into_iter().map(Arc::new).collect());
        });
    }

    /// Say what is kept of unsaved text and where, and offer to turn it off or on.
    pub fn ask_about_recovery(self) {
        let Some(folder) = self.prefs.with_untracked(Prefs::unsaved) else { return };
        let is_on = self.protection.with_untracked(|protection| protection.is_on);
        let what = if is_on { "Recovery of unsaved text is on" } else { "Recovery of unsaved text is off" };
        let details = format!(
            "If Windows or a crash ends Xvibecode, the next start offers the text that you had not saved. For that a copy \
             is written while you type. It does not save your files, and the last few seconds can be missing.\n\n\
             The copies are in\n{}\nWindows encrypts them for your account. Another account cannot open them, and \
             neither can you after Windows was installed anew or somebody else has reset your password.\n\n\
             A copy goes when you save the text, undo all of it or discard it. Otherwise it stays.{}",
            disk::shown(&folder),
            if is_on {
                " If you turn this off, nothing more is written, and copies that are there stay until then."
            } else {
                ""
            },
        );
        let (label, weight) = if is_on { ("Turn Off", Weight::Plain) } else { ("Turn On", Weight::Primary) };
        self.bring_up(Question::Ask(Ask {
            what: what.into(),
            details,
            is_careful: is_on,
            choices: vec![(label.into(), weight, Rc::new(move || self.turn_recovery(!is_on)))],
        }));
    }

    pub fn turn_recovery(self, on: bool) {
        let kept = self.prefs.with_untracked(|prefs| prefs.set_keeps_unsaved_text(on));
        let is_on = self.drafts.with_untracked(|drafts| {
            drafts.refuse(!on && kept.is_err());
            drafts.is_on()
        });
        if let Err(error) = &kept {
            let now = match (on, is_on) {
                (true, true) => "It is on in this window",
                (true, false) => "It stays off",
                (false, _) => "It is off in this window until you close it",
            };
            self.notice.set(Some(format!("This could not be written down. {now}. {error}")));
        }
    }

    fn unprotected_file(self) -> Option<Rc<OpenFile>> {
        let files =
            self.protection.with(|protection| protection.trouble.as_ref().map(|trouble| trouble.files.clone()))?;
        let id = self.current.get().filter(|id| files.contains(id)).or(files.first().copied())?;
        self.tab(id).and_then(Tab::file)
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
        background(
            self.scope,
            move || read_itself(&path),
            move |found| {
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
                if left.may_be_older {
                    let since = ago(left.since);
                    self.notice.set(Some(format!(
                        "Another copy of {name} cannot be read, and may have been newer. This one is from {since}."
                    )));
                }
                self.show(file.id);
            },
        );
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

/// The file at this path. A link leads to another one, which no text here is of.
fn read_itself(path: &Path) -> Result<Contents, Trouble> {
    let is_itself = std::fs::canonicalize(path).map(|real| real == path);
    if is_itself.is_ok_and(|is_itself| !is_itself) { Err(Trouble::Changed) } else { disk::load(path) }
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

/// Whether unsaved text is kept, at the foot of the window. A press says more about it.
pub fn status(app: App) -> impl IntoView {
    let says = move || match app.protection.get() {
        Protection { is_on: false, .. } => "Recovery off",
        Protection { trouble: Some(_), .. } => "Recovery failing",
        _ => "Recovery on",
    };
    let sign = Label::new(says).style(move |s| {
        let is_failing = app.protection.with(|protection| protection.trouble.is_some());
        s.apply_if(is_failing, |s| s.color(app.colors().warning))
    });
    let button = press_button()
        .children(sign)
        .on_click(move |_| {
            app.return_keyboard();
            app.ask_about_recovery();
        })
        .style(move |s| {
            let s = s.height(20.0).padding_horiz(6.0).items_center().border_radius(5.0);
            s.hover(|s| s.background(app.colors().hover)).apply(theme::focus_ring())
        });
    theme::tip(button, || "What is kept of unsaved text")
        .style(|s| s.flex_shrink(0.0).apply_if(!seal::IS_THERE, |s| s.hide()))
}

/// Unsaved text that cannot be kept, for as long as that is so.
pub fn trouble_bar(app: App) -> impl IntoView {
    let says = move || {
        let Some(file) = app.unprotected_file() else { return String::new() };
        let why = app.protection.with(|protection| protection.trouble.as_ref().map(|trouble| trouble.why.clone()));
        let last = match app.drafts.with_untracked(|drafts| drafts.kept_since(file.id)) {
            Some(since) => format!("The last copy is from {}.", ago(since)),
            None => "There is no copy of it.".into(),
        };
        let (name, why) = (disk::name(&file.path.get()), why.unwrap_or_default());
        format!("The unsaved text of {name} is not protected against a crash. {last} {why}")
    };
    let copy = move || {
        app.return_keyboard();
        if let Some(file) = app.unprotected_file() {
            app.save_copy(&file);
        }
    };
    let retry = move || {
        app.return_keyboard();
        app.drafts.with_untracked(|drafts| drafts.try_again());
    };
    Stack::horizontal()
        .children((
            icon(app, || icons::WARNING, 16.0, |c| c.warning),
            Label::new(says).style(|s| s.apply(theme::wrapped()).flex_grow(1.0).flex_basis(0.0)),
            button("Retry", Weight::Quiet, retry),
            button("Save a Copy…", Weight::Quiet, copy),
        ))
        .style(move |s| {
            let c = app.colors();
            s.gap(8.0)
                .margin_horiz(theme::GAP)
                .margin_top(theme::GAP)
                .padding_vert(6.0)
                .padding_left(14.0)
                .padding_right(8.0)
                .items_center()
                .flex_shrink(0.0)
                .border(1.0)
                .border_radius(8.0)
                .background(c.warning_back)
                .border_color(c.warning_border)
                .apply_if(app.protection.with(|protection| protection.trouble.is_none()), |s| s.hide())
        })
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
        let older = left.may_be_older.then(|| {
            let says = Label::new("Another copy cannot be read, and may have been newer");
            says.style(move |s| s.apply(shortened()).color(app.colors().warning))
        });
        Stack::horizontal()
            .children((
                theme::file_icon(app, move || name.clone()),
                Label::new(disk::name(&left.path)).style(|s| s.apply(shortened())),
                // This gives way first.
                Label::new(format!("{} · {}", disk::shown(&place), ago(left.since)))
                    .style(move |s| s.apply(shortened()).flex_shrink(50.0).color(app.colors().subtle)),
            ))
            .children(older.into_iter().collect::<Vec<_>>())
            .children((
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
