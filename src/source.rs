//! Source control: one repository at a time, what differs in it, and what can be done with
//! that. It takes the place of the tree for as long as it is open.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use floem::ViewId;
use floem::accesskit::Role;
use floem::event::EventPropagation;
use floem::kurbo::Point;
use floem::prelude::*;
use floem::style::Style;
use floem::text::FamilyOwned;
use floem::ui_events::pointer::PointerButton;
use floem::views::editor::command::CommandExecuted;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::{SimpleStyling, WrapMethod};

use crate::app::{App, Id};
use crate::diff::Between;
use crate::disk;
use crate::editor;
use crate::explorer::{ROW, Rows};
use crate::frame::Menu;
use crate::git::{Change, Name, Status, What};
use crate::repos::{Entry, Found, Repo, count};
use crate::theme::{self, Weight, button, icon, icon_button, icons, semibold, shortened};
use crate::window::scoped;

/// How high the message is. A longer one is scrolled.
const MESSAGE: f64 = 68.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Conflicts,
    Staged,
    Changes,
    Untracked,
}

impl Group {
    fn name(self) -> &'static str {
        match self {
            Self::Conflicts => "Conflicts",
            Self::Staged => "Staged",
            Self::Changes => "Changes",
            Self::Untracked => "Untracked",
        }
    }

    fn has(self, change: &Change) -> bool {
        match self {
            Self::Conflicts => change.unstaged == Some(What::Conflict),
            Self::Staged => change.staged.is_some(),
            Self::Changes => change.unstaged.is_some_and(|what| !matches!(what, What::Conflict | What::Untracked)),
            Self::Untracked => change.unstaged == Some(What::Untracked),
        }
    }

    fn between(self) -> Between {
        match self {
            Self::Conflicts => Between::Conflict,
            Self::Staged => Between::Staged,
            Self::Changes => Between::Unstaged,
            Self::Untracked => Between::Untracked,
        }
    }
}

const GROUPS: [Group; 4] = [Group::Conflicts, Group::Staged, Group::Changes, Group::Untracked];

/// One file in one group. The same file can be in two of them.
type Item = (Group, Name);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Row {
    Group(Group, usize),
    File(Group, Rc<Change>),
}

impl Row {
    fn item(&self) -> Option<Item> {
        if let Self::File(group, change) = self { Some((*group, change.name.clone())) } else { None }
    }
}

fn rows(status: &Status) -> Vec<Row> {
    let changes: Vec<_> = status.changes.iter().cloned().map(Rc::new).collect();
    let mut rows = Vec::new();
    for group in GROUPS {
        let own: Vec<_> = changes.iter().filter(|change| group.has(change)).collect();
        if !own.is_empty() {
            rows.push(Row::Group(group, own.len()));
            rows.extend(own.into_iter().map(|change| Row::File(group, change.clone())));
        }
    }
    rows
}

#[derive(Clone, Copy)]
pub struct Source {
    pub is_open: RwSignal<bool>,
    /// The root and the repository that were chosen. It is never another one by itself while
    /// that one is there.
    chosen: RwSignal<Option<(Id, Id)>>,
    /// All that a key or a menu acts on, and the row that the keys are at.
    marked: RwSignal<HashSet<Item>>,
    at: RwSignal<Option<Item>>,
    anchor: RwSignal<Option<Item>>,
    list: RwSignal<Option<ViewId>>,
    message: RwSignal<Option<ViewId>>,
    has_keyboard: RwSignal<bool>,
    /// Who had the keyboard before.
    before: RwSignal<Option<ViewId>>,
}

impl Source {
    pub fn new() -> Self {
        Self {
            is_open: RwSignal::new(false),
            chosen: RwSignal::new(None),
            marked: RwSignal::new(HashSet::new()),
            at: RwSignal::new(None),
            anchor: RwSignal::new(None),
            list: RwSignal::new(None),
            message: RwSignal::new(None),
            has_keyboard: RwSignal::new(false),
            before: RwSignal::new(None),
        }
    }

    /// Open it, or go back to it. Without `repo` it shows the one from before, or that of
    /// what is in front.
    pub fn open(self, app: App, repo: Option<Rc<Repo>>) {
        if !app.has_roots() {
            return;
        }
        app.search.close(app);
        app.sidebar.set(true);
        let keyboard = app.keyboard.get_untracked().filter(|view| !self.is_at(Some(*view)));
        self.before.set(keyboard.or(self.before.get_untracked()));
        let in_use = || Effect::untrack(|| app.repo_in_use());
        if let Some(repo) = repo.or_else(|| in_use().filter(|_| self.chosen.get_untracked().is_none())) {
            self.choose(repo.root.id, repo.id);
        }
        if !self.is_open.get_untracked() {
            self.is_open.set(true);
        }
        self.focus();
    }

    /// Whether this view belongs to it.
    pub fn is_at(self, view: Option<ViewId>) -> bool {
        view.is_some() && [self.list.get_untracked(), self.message.get_untracked()].contains(&view)
    }

    pub fn close(self, app: App) {
        if !self.is_open.get_untracked() {
            return;
        }
        self.is_open.set(false);
        if let Some(before) = self.before.get_untracked() {
            app.keyboard.set(Some(before));
        }
        self.before.set(None);
        app.return_keyboard();
    }

    /// To the message, or to what there is instead of it.
    fn focus(self) {
        let (message, list) = (self.message, self.list);
        Timer::next_frame(move || {
            let views = [message.get_untracked(), list.get_untracked()];
            if let Some(view) = views.into_iter().flatten().find(ViewId::is_valid) {
                view.request_focus();
            }
        });
    }

    fn choose(self, root: Id, entry: Id) {
        if self.chosen.get_untracked() != Some((root, entry)) {
            self.chosen.set(Some((root, entry)));
            self.marked.set(HashSet::new());
            self.at.set(None);
            self.anchor.set(None);
        }
    }

    /// What is shown. If the chosen one is gone, that is something in the same root.
    fn entry(self, app: App) -> Option<Entry> {
        let (entries, chosen) = (app.entries(), self.chosen.get());
        let find = |is_it: &dyn Fn(&Entry) -> bool| entries.iter().find(|entry| is_it(entry)).cloned();
        chosen
            .and_then(|(root, id)| find(&|entry| entry.id == id).or_else(|| find(&|entry| entry.root.id == root)))
            .or_else(|| entries.first().cloned())
    }

    fn mark_only(self, item: Item) {
        self.anchor.set(Some(item.clone()));
        self.marked.set(HashSet::from([item.clone()]));
        self.at.set(Some(item));
    }

    fn mark_to(self, rows: &[Row], item: Item) {
        let place = |item: &Item| rows.iter().position(|row| row.item().as_ref() == Some(item));
        let anchor = self.anchor.get_untracked().or(self.at.get_untracked()).unwrap_or(item.clone());
        if let (Some(from), Some(to)) = (place(&anchor), place(&item)) {
            let range = &rows[from.min(to)..=from.max(to)];
            self.marked.set(range.iter().filter_map(Row::item).collect());
        }
        self.at.set(Some(item));
    }

    fn toggle(self, item: Item) {
        self.marked.update(|marked| {
            if !marked.remove(&item) {
                marked.insert(item.clone());
            }
        });
        self.anchor.set(Some(item.clone()));
        self.at.set(Some(item));
    }

    /// Everything of this group that is marked, or this one alone if it is not.
    fn meant(self, status: &Status, item: &Item) -> Vec<Change> {
        let marked = self.marked.get_untracked();
        let is_meant = |change: &&Change| {
            let own = (item.0, change.name.clone());
            item.0.has(change) && if marked.contains(item) { marked.contains(&own) } else { own == *item }
        };
        status.changes.iter().filter(is_meant).cloned().collect()
    }

    #[cfg(test)]
    pub fn shown(self, app: App) -> Vec<String> {
        let status = self.entry(app).and_then(|entry| entry.repo).and_then(|repo| repo.status.get());
        let row = |row: &Row| match row {
            Row::Group(group, count) => format!("{} {count}", group.name()),
            Row::File(group, change) => format!("  {} {}", letter(*group, change).letter(), change.name.text()),
        };
        status.map(|status| rows(&status).iter().map(row).collect()).unwrap_or_default()
    }

    #[cfg(test)]
    pub fn has_keyboard(self) -> bool {
        self.has_keyboard.get_untracked()
    }

    /// The repository that is shown.
    pub fn repo(self, app: App) -> Option<Rc<Repo>> {
        self.entry(app)?.repo
    }
}

/// What happened to a file, as far as its group is about that.
fn letter(group: Group, change: &Change) -> What {
    let of_group = if group == Group::Staged { change.staged } else { change.unstaged };
    of_group.unwrap_or(What::Modified)
}

/// Stage what is not staged, and the other way around.
fn turn(app: App, repo: &Rc<Repo>, group: Group, changes: &[Change]) {
    if group == Group::Staged { app.unstage(repo, changes) } else { app.stage(repo, changes) }
}

/// All of a group, as it is shown. What comes in between is not meant.
fn turn_all(app: App, repo: &Rc<Repo>, group: Group) {
    let status = repo.status.get_untracked().unwrap_or_default();
    turn(app, repo, group, &status.changes.iter().filter(|change| group.has(change)).cloned().collect::<Vec<_>>());
}

/// Everything that can be staged without a question.
fn stage_all(app: App, repo: &Rc<Repo>) {
    let status = repo.status.get_untracked().unwrap_or_default();
    let is_meant = |change: &&Change| change.unstaged.is_some_and(|what| what != What::Conflict);
    app.stage(repo, &status.changes.iter().filter(is_meant).cloned().collect::<Vec<_>>());
}

pub fn view(app: App) -> impl IntoView {
    let source = app.source;
    Effect::new(move |_| {
        if !app.has_roots() {
            source.close(app);
        }
    });
    scoped(Stack::new())
        .children(move || source.is_open.get().then(|| panel(app)).into_iter().collect::<Vec<_>>())
        .style(move |s| s.size_full().min_width(0.0).apply_if(!source.is_open.get(), |s| s.hide()))
}

fn panel(app: App) -> impl IntoView {
    let source = app.source;
    let header = Stack::horizontal();
    let id = header.view_id();
    let more = move || {
        let place = id.visual_rect();
        if let Some(entry) = Effect::untrack(|| source.entry(app)) {
            app.open_menu(more_menu(app, &entry, Point::new(place.x1 - 68.0, place.y1)));
        }
    };
    let header = header
        .children((
            Label::new("Source Control").style(|s| s.apply(semibold()).apply(shortened()).flex_grow(1.0)),
            icon_button(app, || icons::REFRESH, || "Refresh (F5)", move || app.refresh_all()),
            icon_button(app, || icons::MORE, || "More", more),
            icon_button(app, || icons::CLOSE, || "Back to the folders (Esc)", move || source.close(app)),
        ))
        .style(|s| {
            s.width_full().height(theme::STRIP).flex_shrink(0.0).items_center().padding_left(16.0).padding_right(6.0)
        });
    // Another repository has other views, so that nothing of one is ever taken for another.
    let shown = Memo::new(move |_| source.entry(app).map(|entry| (entry.id, entry.repo.is_some())));
    let content = move || {
        shown.track();
        let entry = Effect::untrack(|| source.entry(app));
        let content = entry.map(|entry| match &entry.repo {
            Some(repo) => repository(app, repo).into_any(),
            None => without(app, &entry).into_any(),
        });
        content.into_iter().collect::<Vec<_>>()
    };
    Stack::vertical()
        .children((
            header,
            chooser(app),
            scoped(Stack::new())
                .children(content)
                .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0)),
        ))
        .style(|s| s.size_full().min_width(0.0))
}

/// Which repository this is about, with a list of all.
fn chooser(app: App) -> impl IntoView {
    let source = app.source;
    let entry = Memo::new(move |_| {
        source.entry(app).map(|entry| (disk::name(&entry.folder), entry.hint, disk::shown(&entry.folder)))
    });
    let part = move |of: fn(&(String, String, String)) -> &String| {
        move || entry.with(|entry| entry.as_ref().map(|entry| of(entry).clone()).unwrap_or_default())
    };
    let choose = Button::new().children((
        icon(app, || icons::FOLDER, 15.0, |c| c.muted),
        Label::new(part(|entry| &entry.0)).style(|s| s.apply(semibold()).apply(shortened())),
        Label::new(part(|entry| &entry.1))
            .style(move |s| s.apply(shortened()).flex_grow(1.0).font_size(12.0).color(app.colors().subtle)),
        icon(app, || icons::DOWN, 13.0, |c| c.subtle),
    ));
    let id = choose.view_id();
    let name = part(|entry| &entry.0);
    let choose = choose
        .on_click(move |_| {
            let below = id.visual_rect();
            app.open_menu(entries_menu(app, Point::new(below.x0, below.y1 + 4.0)));
        })
        .semantics(move |node| node.set_label(format!("Repository {}", name())))
        .style(move |s| {
            let c = app.colors();
            s.width_full()
                .height(30.0)
                .gap(7.0)
                .padding_horiz(8.0)
                .items_center()
                .border(1.0)
                .border_color(c.border)
                .border_radius(7.0)
                .background(c.window)
                .hover(|s| s.background(c.hover))
                .apply(theme::focus_ring(c))
        });
    theme::tip(app, choose, part(|entry| &entry.2)).style(|s| s.flex_shrink(0.0).margin_horiz(10.0))
}

/// Every repository, and the folders without one.
fn entries_menu(app: App, at: Point) -> Menu {
    let entries = Effect::untrack(|| app.entries());
    entries.into_iter().fold(Menu::new(at).wide(320.0), |menu, entry| {
        let of_repo = |repo: &Rc<Repo>| repo.status.get_untracked().map(|status| describe(&status));
        let state = match &entry.repo {
            Some(repo) => of_repo(repo).unwrap_or_default(),
            None if entry.root.trust.get_untracked() != Some(true) => "restricted".into(),
            None => "no repository".into(),
        };
        let note =
            [entry.hint.as_str(), &state].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
        let (root, id) = (entry.root.id, entry.id);
        menu.item(disk::name(&entry.folder), note, move || {
            app.source.choose(root, id);
            app.source.focus();
        })
    })
}

/// The branch, how far it is from the one that it follows, and how much has changed.
pub fn describe(status: &Status) -> String {
    let branch = status.branch.clone().unwrap_or_else(|| format!("no branch, at {}", short(status)));
    let apart = apart(status);
    let changes = if status.changes.is_empty() { String::new() } else { format!("{} changed", status.changes.len()) };
    [branch, apart, changes].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("  ")
}

fn short(status: &Status) -> &str {
    status.head.as_deref().and_then(|head| head.get(..7)).unwrap_or("nothing")
}

fn apart(status: &Status) -> String {
    let (ahead, behind) = status.apart.unwrap_or_default();
    let part = |sign: &str, count: usize| if count == 0 { String::new() } else { format!("{sign}{count}") };
    [part("↑", ahead), part("↓", behind)].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

fn open_terminal(app: App, entry: &Entry) -> impl Fn() + Clone + 'static {
    let (root, folder) = (entry.root.clone(), entry.folder.clone());
    move || app.open_terminal_here(&root, folder.clone())
}

fn more_menu(app: App, entry: &Entry, at: Point) -> Menu {
    let mut menu = Menu::new(at);
    if let Some(repo) = &entry.repo {
        let on = || repo.clone();
        let (staged, unstaged) = (on(), on());
        menu = menu
            .item("Stage All", "", move || stage_all(app, &staged))
            .item("Unstage All", "", move || turn_all(app, &unstaged, Group::Staged))
            .rule();
        let remotes = repo.remotes.get_untracked().unwrap_or_default();
        for remote in remotes.names() {
            let repo = on();
            menu = menu.item(format!("Fetch from {remote}"), "", move || app.fetch(&repo, remote.clone()));
        }
        let status = repo.status.get_untracked().unwrap_or_default();
        if let Some(github) = remotes.github(status.branch.as_deref()) {
            let (repository, requests) = (github.repository(), github.pull_requests());
            menu = menu.rule().item("Open Repository", "GitHub", move || app.browse(repository.clone())).item(
                "Open Pull Requests",
                "GitHub",
                move || app.browse(requests.clone()),
            );
            // Only a branch that is there can be compared.
            let theirs = status.branch.as_deref().and_then(|branch| remotes.follows(branch));
            if let Some((_, theirs)) = theirs.filter(|_| status.apart.is_some()) {
                let compare = github.compare(theirs);
                menu = menu.item(format!("Compare {theirs}"), "GitHub", move || app.browse(compare.clone()));
            }
        }
        menu = menu.rule();
    }
    menu.item("Open Terminal Here", "", open_terminal(app, entry)).item("Refresh", "F5", move || app.refresh_all())
}

fn wrapped(app: App, text: impl Fn() -> String + 'static) -> impl IntoView {
    Label::new(text).style(move |s| s.apply(theme::wrapped()).width_full().line_height(1.4).color(app.colors().muted))
}

fn padded(s: Style) -> Style {
    s.width_full().flex_shrink(0.0).padding_horiz(14.0).padding_vert(12.0).gap(10.0)
}

/// Why there is nothing to see in this folder, and what helps.
fn without(app: App, entry: &Entry) -> impl IntoView + use<> {
    let (root, name) = (entry.root.clone(), disk::name(&entry.folder));
    let is_trusted = move || root.trust.get() == Some(true);
    let (id, told, root) = (entry.root.id, is_trusted.clone(), entry.root.clone());
    let text = move || match app.repos.of_root(id) {
        _ if !told() => format!("{name} is restricted, so Git does not run in it, not even to look."),
        Some(Found::NoGit) => {
            "Git is not installed, or not where programs are looked for. Install it and press F5.".into()
        }
        Some(Found::Nothing { around: Some(around) }) => format!(
            "{name} is a part of the repository {}, which is around it. Open that folder to use Git. Nothing outside of an open folder is touched.",
            disk::name(&around)
        ),
        Some(Found::Nothing { around: None }) => {
            format!("{name} is not a Git repository. The command git init in a terminal makes it one.")
        }
        _ => "Looking for a repository…".into(),
    };
    let shown = is_trusted.clone();
    let trust = button(app, "Trust Folder", Weight::Primary, move || app.decide_trust(&root, true))
        .style(move |s| s.apply_if(shown(), |s| s.hide()));
    let is_plain = move || is_trusted() && matches!(app.repos.of_root(id), Some(Found::Nothing { .. }));
    let terminal = button(app, "Open Terminal", Weight::Plain, open_terminal(app, entry))
        .style(move |s| s.apply_if(!is_plain(), |s| s.hide()));
    Stack::vertical().children((wrapped(app, text), Stack::horizontal().children((trust, terminal)))).style(padded)
}

fn repository(app: App, repo: &Rc<Repo>) -> impl IntoView + use<> {
    app.need_remotes(repo);
    let (status, problem) = (repo.status, repo.problem);
    let (again, entry) = (repo.clone(), Effect::untrack(|| app.source.entry(app)));
    let retry = button(app, "Try Again", Weight::Plain, move || app.refresh(&again));
    let terminal = entry.map(|entry| button(app, "Open Terminal", Weight::Quiet, open_terminal(app, &entry)));
    let buttons = Stack::horizontal().children(retry).children(terminal.into_iter().collect::<Vec<_>>());
    let broken = Stack::vertical()
        .children((wrapped(app, move || problem.get().unwrap_or_default()), buttons.style(|s| s.gap(6.0))))
        .style(move |s| s.apply(padded(Style::new())).apply_if(problem.with(Option::is_none), |s| s.hide()));
    let reading = Stack::new().children(wrapped(app, || "Asking Git…".into())).style(move |s| {
        s.apply(padded(Style::new()))
            .apply_if(status.with(Option::is_some) || problem.with(Option::is_some), |s| s.hide())
    });
    let known = Stack::vertical()
        .children((branch(app, repo), work_line(app, repo), said(app, repo), commit(app, repo), list(app, repo)))
        .style(move |s| s.size_full().min_width(0.0).apply_if(status.with(Option::is_none), |s| s.hide()));
    Stack::vertical().children((broken, reading, known)).style(|s| s.size_full().min_width(0.0))
}

/// The branch and what connects it with a remote.
fn branch(app: App, repo: &Rc<Repo>) -> impl IntoView + use<> {
    let status = repo.status;
    let get = move || status.get().unwrap_or_default();
    let name = move || {
        let status = get();
        status.branch.clone().unwrap_or_else(|| format!("No branch, at {}", short(&status)))
    };
    let beside = move || {
        let status = get();
        match (&status.upstream, status.apart) {
            (None, _) => String::new(),
            (Some(upstream), None) => format!("{upstream} is not there"),
            (Some(upstream), Some((0, 0))) => format!("= {upstream}"),
            (Some(upstream), Some(_)) => format!("{} {upstream}", apart(&status)),
        }
    };
    let tip = move || {
        let status = get();
        let going_on = status.going_on.map(|what| format!("\n{what} is not finished.")).unwrap_or_default();
        let (ahead, behind) = status.apart.unwrap_or_default();
        let to =
            status.upstream.as_ref().map(|to| format!("\n{ahead} ahead of {to}, {behind} behind")).unwrap_or_default();
        format!("{}{to}{going_on}", name())
    };
    let line = Stack::horizontal()
        .children((
            icon(app, || icons::BRANCH, 14.0, |c| c.muted),
            // What is beside it gives way first.
            Label::new(name).style(|s| s.apply(shortened()).apply(semibold())),
            Label::new(beside)
                .style(move |s| s.apply(shortened()).flex_shrink(50.0).font_size(12.0).color(app.colors().subtle)),
        ))
        .style(|s| s.width_full().height(28.0).gap(7.0).items_center().padding_horiz(18.0));
    let going_on =
        Label::new(move || get().going_on.map(|what| format!("{what} is not finished.")).unwrap_or_default());
    let going_on = going_on.style(move |s| {
        let s = s.apply(theme::wrapped()).padding_horiz(18.0).padding_bottom(4.0).font_size(12.0);
        s.color(app.colors().warning).apply_if(get().going_on.is_none(), |s| s.hide())
    });

    let on = || repo.clone();
    let (fetched, pulled, pushed, known) = (on(), on(), on(), on());
    let remotes = repo.remotes;
    let fetch_from = move || {
        let (remotes, branch) = (remotes.get().unwrap_or_default(), get().branch.clone());
        let followed =
            branch.as_deref().and_then(|branch| remotes.follows(branch)).map(|(remote, _)| remote.to_owned());
        let names = remotes.names();
        followed.or_else(|| if let [only] = &names[..] { Some(only.clone()) } else { None })
    };
    let row = Stack::horizontal();
    let id = row.view_id();
    let fetch = move || match Effect::untrack(fetch_from) {
        Some(remote) => app.fetch(&fetched, remote),
        // There are several, and none belongs to the branch.
        None => {
            let below = id.visual_rect();
            let names = fetched.remotes.get_untracked().unwrap_or_default().names();
            app.open_menu(names.into_iter().fold(Menu::new(Point::new(below.x0, below.y1)), |menu, remote| {
                let repo = fetched.clone();
                menu.item(format!("Fetch from {remote}"), "", move || app.fetch(&repo, remote.clone()))
            }));
        }
    };
    let address = move |remote: &str| remotes.get().unwrap_or_default().address(remote);
    let fetch_tip = move || match fetch_from() {
        Some(remote) => format!("Fetch from {remote}, {}. This changes no file.", address(&remote)),
        None => "Choose where to fetch from. This changes no file.".into(),
    };
    let follows = move || {
        get().branch.as_deref().and_then(|branch| {
            let remotes = remotes.get()?;
            remotes.follows(branch).map(|(remote, theirs)| format!("{remote}/{theirs}"))
        })
    };
    let pull_tip = move || match follows() {
        Some(from) => format!("Pull {from} into {}, only if that needs no merge", name()),
        None => "The branch follows none on a remote".into(),
    };
    let push_tip = move || {
        let status = get();
        match (&status.branch, &status.head, follows()) {
            (None, ..) => "Without a branch there is nothing to push".into(),
            (_, None, _) => "There is no commit yet".into(),
            (Some(branch), _, Some(to)) => format!("Push {branch} to {to}"),
            (Some(branch), _, None) => format!("Push {branch}, which is on no remote yet. You are asked where to."),
        }
    };
    let counted = |word: &'static str, sign: &'static str, count: usize| {
        if count == 0 { word.to_owned() } else { format!("{word} {sign}{count}") }
    };
    let is_free = move || known.work.with(Option::is_none);
    let is_known = move || remotes.with(Option::is_some);
    let can_push = move || get().branch.is_some() && get().head.is_some();
    let small = move |label: Box<dyn Fn() -> String>,
                      tip: Box<dyn Fn() -> String>,
                      is_on: Rc<dyn Fn() -> bool>,
                      action: Box<dyn Fn()>| {
        let shown = is_on.clone();
        let button = Button::new()
            .children(Label::new(label))
            .on_click(move |_| {
                app.return_keyboard();
                if Effect::untrack(|| is_on()) {
                    action();
                }
            })
            .style(move |s| {
                let c = app.colors();
                let s = s.apply(theme::weighty(c, Weight::Plain)).height(24.0).padding_horiz(8.0);
                s.apply_if(!shown(), |s| s.color(c.subtle).background(Color::TRANSPARENT))
            });
        theme::tip(app, button, tip).style(|s| s.flex_shrink(0.0))
    };
    let is_on = |also: Box<dyn Fn() -> bool>| -> Rc<dyn Fn() -> bool> {
        let is_free = is_free.clone();
        Rc::new(move || is_free() && also())
    };
    let row = row
        .children((
            small(Box::new(|| "Fetch".into()), Box::new(fetch_tip), is_on(Box::new(is_known)), Box::new(fetch)),
            small(
                Box::new(move || counted("Pull", "↓", get().apart.unwrap_or_default().1)),
                Box::new(pull_tip),
                is_on(Box::new(move || follows().is_some())),
                Box::new(move || app.pull(&pulled)),
            ),
            small(
                Box::new(move || counted("Push", "↑", get().apart.unwrap_or_default().0)),
                Box::new(push_tip),
                is_on(Box::new(move || is_known() && can_push())),
                Box::new(move || app.push(&pushed)),
            ),
        ))
        .style(move |s| {
            // The row has its place at once where a branch follows another. Nothing can be done
            // before the remotes are known, or without any.
            let has_any = remotes.with(|remotes| match remotes {
                Some(remotes) => !remotes.names().is_empty(),
                None => get().upstream.is_some(),
            });
            s.width_full().gap(6.0).padding_horiz(10.0).padding_bottom(8.0).apply_if(!has_any, |s| s.hide())
        });
    let line = theme::tip(app, line, tip).style(|s| s.width_full());
    Stack::vertical().children((line, going_on, row)).style(|s| s.width_full().flex_shrink(0.0).padding_top(4.0))
}

/// What Git is doing now, with a way to stop it. It is only there once that takes a while.
fn work_line(app: App, repo: &Rc<Repo>) -> impl IntoView + use<> {
    let (work, is_slow) = (repo.work, RwSignal::new(false));
    Effect::new(move |_| {
        let now = work.get().map(|work| Rc::as_ptr(&work));
        is_slow.set(false);
        if now.is_some() {
            Timer::after(std::time::Duration::from_millis(300), move || {
                let is_same = work.try_get_untracked().flatten().map(|work| Rc::as_ptr(&work)) == now;
                if is_same && is_slow.try_get_untracked().is_some() {
                    is_slow.set(true);
                }
            });
        }
    });
    let what = move || work.get().map(|work| format!("{}…", work.what)).unwrap_or_default();
    let stop = button(app, "Stop", Weight::Quiet, move || {
        if let Some(work) = work.get_untracked() {
            work.stop();
        }
        app.return_keyboard();
    });
    Stack::horizontal()
        .children((Label::new(what).style(|s| s.apply(shortened()).flex_grow(1.0).flex_basis(0.0)), stop))
        .style(move |s| {
            let s = s.width_full().flex_shrink(0.0).height(30.0).items_center().padding_left(18.0).padding_right(8.0);
            s.color(app.colors().muted).apply_if(!is_slow.get(), |s| s.hide())
        })
}

fn boxed(app: App, is_problem: impl Fn() -> bool + 'static) -> impl Fn(Style) -> Style + 'static {
    move |s| {
        let c = app.colors();
        let (fill, line) = if is_problem() { (c.warning_back, c.warning_border) } else { (c.hover, c.hover) };
        s.margin_horiz(10.0)
            .margin_bottom(8.0)
            .flex_shrink(0.0)
            .gap(4.0)
            .padding_vert(5.0)
            .padding_left(10.0)
            .padding_right(4.0)
            .border(1.0)
            .border_radius(7.0)
            .border_color(line)
            .background(fill)
    }
}

/// How the last thing ended.
fn said(app: App, repo: &Rc<Repo>) -> impl IntoView + use<> {
    let said = repo.said;
    let is_problem = move || said.with(|said| said.as_ref().is_some_and(|said| said.is_problem));
    let text = Label::new(move || said.get().map(|said| said.text).unwrap_or_default()).style(|s| {
        // The bar stands beside the text.
        let s = s.apply(theme::wrapped()).width_full().padding_right(8.0);
        s.font_size(12.0).line_height(1.4).selectable(true)
    });
    // A hook can have a lot to say.
    let text = Scroll::new(text)
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).max_height(160.0).padding_vert(4.0));
    let line = Stack::horizontal()
        .children((text, icon_button(app, || icons::CLOSE, || "Dismiss", move || said.set(None))))
        .style(|s| s.width_full().gap(4.0));
    let entry = Effect::untrack(|| app.source.entry(app));
    let terminal = entry.map(|entry| button(app, "Open Terminal", Weight::Plain, open_terminal(app, &entry)));
    let terminal = Stack::new().children(terminal.into_iter().collect::<Vec<_>>()).style(move |s| {
        let is_needed = said.with(|said| said.as_ref().is_some_and(|said| said.needs_terminal));
        s.padding_bottom(5.0).apply_if(!is_needed, |s| s.hide())
    });
    let look = boxed(app, is_problem);
    Stack::vertical()
        .children((line, terminal))
        .style(move |s| look(s).apply_if(said.with(Option::is_none), |s| s.hide()))
}

/// The message and the button, which says what it will do and where.
fn commit(app: App, repo: &Rc<Repo>) -> impl IntoView + use<> {
    let source = app.source;
    let on = || repo.clone();
    let (pressed, clicked, labeled, told, looked, by_label) = (on(), on(), on(), on(), on(), on());
    let keys = KeypressMap::default();
    let message = TextEditor::with_key_handler("", move |editor, key: &KeypressKey| {
        let modifiers = key.modifiers;
        match &key.key {
            Key::Named(NamedKey::Enter) if modifiers == Modifiers::CONTROL => app.commit(&pressed),
            Key::Named(NamedKey::Escape) => source.close(app),
            // It is no place for tabs, and the way to the list.
            Key::Named(NamedKey::Tab) => {
                if let Some(list) = source.list.get_untracked() {
                    list.request_focus();
                }
            }
            _ => return keys.handle_keypress(editor, &editor::in_small_letters(key)),
        }
        CommandExecuted::Yes
    });
    let mut styling = SimpleStyling::builder();
    styling.font_family(FamilyOwned::parse_list(theme::INTERFACE).collect()).font_size(13).line_height(18.0 / 13.0);
    let document = repo.message.clone();
    let message = message.use_doc(document.clone()).styling(styling.build());
    let (width, inner) = (RwSignal::new(0.0), message.editor().clone());
    // It ends with the editor.
    inner.cx.get().enter(|| Effect::new(move |_| width.set(inner.viewport.get().width() as f32)));
    let message = message.editor_style(move |s| {
        // The space at the end of a wrapped line needs a place too, or there is a bar for it. The
        // other bar stands beside the text then.
        let width = (width.get() - 8.0).max(40.0);
        let s = editor::colored(app, s).wrap_method(WrapMethod::WrapWidth { width }).scroll_beyond_last_line(false);
        s.hide_gutter(true).current_line_color(Color::TRANSPARENT).placeholder_color(app.colors().subtle)
    });
    document.add_placeholder(message.editor_id(), "Message".into());
    let view = message.editor().editor_view_id;
    source.message.set(view.get_untracked());
    let is_focused = RwSignal::new(false);
    let name = by_label.name();
    let message = editor::blink_with_keyboard(message)
        .on_event_cont(listener::FocusGained, move |_, _| {
            is_focused.set(true);
            app.keyboard.set(view.get_untracked());
        })
        .on_event_cont(listener::FocusLost, move |_, _| is_focused.set(false))
        .semantics(move |node| node.set_label(format!("Commit message for {name}")))
        .style(move |s| s.size_full().color(app.colors().text));
    let message = Stack::new().children(message).style(move |s| {
        let c = app.colors();
        s.margin_horiz(10.0)
            .height(MESSAGE)
            .flex_shrink(0.0)
            .padding_vert(6.0)
            .padding_horiz(8.0)
            .background(c.window)
            .border(1.0)
            .border_color(if is_focused.get() { c.focus } else { c.border })
            .border_radius(7.0)
    });

    // Someone else has staged something, or has gone to another branch.
    let is_changed = repo.is_changed;
    let warning = Label::new(
        "What is staged, or the branch, was changed elsewhere since you began the message. Look at the list again.",
    )
    .style(|s| s.apply(theme::wrapped()).width_full().font_size(12.0).line_height(1.4).padding_vert(4.0));
    let seen = button(app, "I Have Looked", Weight::Plain, move || {
        looked.accept();
        app.return_keyboard();
    });
    let look = boxed(app, || true);
    let warning = Stack::vertical()
        .children((warning, seen.style(|s| s.margin_bottom(5.0))))
        .style(move |s| look(s).margin_top(8.0).margin_bottom(0.0).apply_if(!is_changed.get(), |s| s.hide()));

    let problem = Memo::new(move |_| app.problem_with_commit(&told));
    let label = move || {
        let status = labeled.status.get().unwrap_or_default();
        let staged = status.changes.iter().filter(|change| change.staged.is_some()).count();
        let onto = status.branch.as_ref().map_or("no branch".to_owned(), |branch| branch.clone());
        if staged == 0 { format!("Commit to {onto}") } else { format!("Commit {} to {onto}", count(staged)) }
    };
    let (said, name) = (label.clone(), repo.name());
    let tip = move || match problem.get() {
        Some(problem) => format!("{problem}."),
        None => format!("{} in {name} (Ctrl+Enter)", said()),
    };
    let act = Button::new()
        .children(Label::new(label).style(|s| s.apply(shortened())))
        .on_click(move |_| {
            app.return_keyboard();
            app.commit(&clicked);
        })
        .style(move |s| {
            let c = app.colors();
            let weight = if problem.with(Option::is_none) { Weight::Primary } else { Weight::Plain };
            let s = s.apply(theme::weighty(c, weight)).width_full().min_width(0.0);
            s.apply_if(weight == Weight::Plain, |s| s.color(c.subtle).background(Color::TRANSPARENT))
        });
    let act =
        theme::tip(app, act, tip).style(|s| s.margin_horiz(10.0).margin_vert(8.0).flex_shrink(0.0).min_width(0.0));

    // What is only in an editor is in no commit.
    let of_files = repo.clone();
    let unsaved = Memo::new(move |_| {
        let status = of_files.status.get().unwrap_or_default();
        let is_staged = |path: &std::path::Path| {
            let name = Name::in_folder(&of_files.folder, path);
            name.and_then(|name| status.change(&name).cloned()).is_some_and(|change| change.staged.is_some())
        };
        let files = app.tabs.get().into_iter().filter_map(crate::app::Tab::file);
        files.filter(|file| file.unsaved.get() && is_staged(&file.path.get())).count()
    });
    let unsaved_note = Label::new(move || match unsaved.get() {
        1 => "1 staged file has edits that are not saved. They are not in the commit.".into(),
        files => format!("{files} staged files have edits that are not saved. They are not in the commit."),
    })
    .style(move |s| {
        let s = s.apply(theme::wrapped()).padding_horiz(18.0).padding_bottom(8.0).font_size(12.0);
        s.color(app.colors().warning).apply_if(unsaved.get() == 0, |s| s.hide())
    });
    Stack::vertical().children((message, warning, act, unsaved_note)).style(|s| s.width_full().flex_shrink(0.0))
}

fn list(app: App, repo: &Rc<Repo>) -> impl IntoView + use<> {
    let (source, status) = (app.source, repo.status);
    let rows = Memo::new(move |_| Rc::new(status.get().map(|status| rows(&status)).unwrap_or_default()));
    // What is gone from the list is not meant any more.
    Effect::new(move |_| {
        let now: HashSet<_> = rows.with(|rows| rows.iter().filter_map(Row::item).collect());
        if source.marked.with_untracked(|marked| marked.iter().any(|item| !now.contains(item))) {
            source.marked.update(|marked| marked.retain(|item| now.contains(item)));
        }
        if source.at.with_untracked(|at| at.as_ref().is_some_and(|at| !now.contains(at))) {
            source.at.set(None);
        }
    });
    let own = repo.clone();
    let list = VirtualStack::with_view(move || Rows(rows.get()), move |row| row_view(app, &own, rows, row))
        .item_size_fixed(|| ROW)
        .scroll_to_item(move || {
            let at = source.at.get()?;
            rows.with_untracked(|rows| rows.iter().position(|row| row.item().as_ref() == Some(&at)))
        })
        .style(|s| s.width_full().min_width(0.0));
    let list = Scroll::new(list);
    let id = list.view_id();
    source.list.set(Some(id));
    // One that went with the keyboard has not told that it lost it.
    source.has_keyboard.set(false);
    let (acted, turned) = (repo.clone(), repo.clone());
    let list = list
        .on_event_cont(listener::KeyUp, move |_, pressed| {
            let is_space = matches!(&pressed.event.key, Key::Character(key) if key == " ");
            if is_space && pressed.event.modifiers.is_empty() && source.has_keyboard.get_untracked() {
                turn_marked(app, &turned, &rows.get_untracked());
            }
        })
        .on_event(listener::KeyDown, move |_, pressed| {
            let is_ours =
                source.has_keyboard.get_untracked() && key(app, &acted, &rows.get_untracked(), &pressed.event);
            if is_ours { EventPropagation::Stop } else { EventPropagation::Continue }
        })
        .on_event_cont(listener::FocusGained, move |_, _| {
            app.keyboard.set(Some(id));
            source.has_keyboard.set(true);
        })
        .on_event_cont(listener::FocusLost, move |_, _| source.has_keyboard.set(false))
        .accessible_role(Role::List)
        .accessible_label("Changed files")
        .style(|s| {
            s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).padding_horiz(6.0).keyboard_navigable()
        });
    let is_partial = move || status.with(|status| status.as_ref().is_some_and(|status| status.is_cut));
    let none = Label::new(move || {
        if is_partial() { "There are too many changes. Not all are shown." } else { "Nothing has changed." }
    })
    .style(move |s| {
        let s = s.padding_horiz(18.0).padding_vert(4.0).flex_shrink(0.0).color(app.colors().subtle);
        s.apply_if(!is_partial() && rows.with(|rows| !rows.is_empty()), |s| s.hide())
    });
    Stack::vertical().children((none, list)).style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0))
}

/// The keys of the list. Whether this was one.
fn key(app: App, repo: &Rc<Repo>, rows: &[Row], pressed: &KeyboardEvent) -> bool {
    let source = app.source;
    let is_range = pressed.modifiers == Modifiers::SHIFT;
    let at = source.at.get_untracked();
    let here = rows.iter().position(|row| row.item().is_some() && row.item() == at);
    let is_a = matches!(&pressed.key, Key::Character(key) if key.eq_ignore_ascii_case("a"));
    if is_a && pressed.modifiers == Modifiers::CONTROL {
        // All of the group that the keys are in.
        let group = at.map(|(group, _)| group).or_else(|| rows.iter().find_map(Row::item).map(|(group, _)| group));
        let of_group = rows.iter().filter_map(Row::item).filter(|(own, _)| Some(*own) == group);
        source.marked.set(of_group.collect());
        return true;
    }
    if is_range && pressed.key == Key::Named(NamedKey::F10) || pressed.key == Key::Named(NamedKey::ContextMenu) {
        if let (Some(place), Some(item)) = (source.list.get_untracked(), at) {
            let place = place.visual_rect();
            app.open_menu(row_menu(app, repo, &item, Point::new(place.x0 + 24.0, place.y0 + ROW)));
        }
        return true;
    }
    if !pressed.modifiers.is_empty() && !is_range {
        return false;
    }
    let forward = |from: usize| rows.iter().skip(from).find_map(Row::item);
    let backward = |to: usize| rows[..rows.len().min(to)].iter().rev().find_map(Row::item);
    let to = match (&pressed.key, here) {
        (Key::Named(NamedKey::Escape), _) => {
            source.close(app);
            return true;
        }
        (Key::Named(NamedKey::Home), _) | (Key::Named(NamedKey::ArrowDown), None) => forward(0),
        (Key::Named(NamedKey::End), _) | (Key::Named(NamedKey::ArrowUp), None) => backward(rows.len()),
        (Key::Named(NamedKey::ArrowDown), Some(at)) => forward(at + 1),
        (Key::Named(NamedKey::ArrowUp), Some(at)) => backward(at),
        (Key::Named(NamedKey::PageDown), at) => forward(at.unwrap_or(0) + 15).or_else(|| backward(rows.len())),
        (Key::Named(NamedKey::PageUp), at) => backward((at.unwrap_or(0) + 1).saturating_sub(15)).or_else(|| forward(0)),
        (Key::Named(NamedKey::Enter), Some(_)) => {
            if let Some((group, name)) = at {
                app.show_change(repo, name, group.between(), true, false);
            }
            return true;
        }
        // It acts once it is let go.
        (Key::Character(space), _) if space == " " => return true,
        _ => return false,
    };
    match to {
        Some(item) if is_range => source.mark_to(rows, item),
        Some(item) => source.mark_only(item),
        None => {}
    }
    true
}

/// Stage or unstage what the keys are at. This is for the end of a press, as a button of the
/// question that may come would take that for its own.
fn turn_marked(app: App, repo: &Rc<Repo>, rows: &[Row]) {
    let source = app.source;
    let Some(item) = source.at.get_untracked() else { return };
    let Some(here) = rows.iter().position(|row| row.item().as_ref() == Some(&item)) else { return };
    // The keys go on with what is next in the same group.
    let status = repo.status.get_untracked().unwrap_or_default();
    let meant = source.meant(&status, &item);
    let is_other = |next: &Item| next.0 == item.0 && !meant.iter().any(|change| change.name == next.1);
    let after = rows[here..].iter().filter_map(Row::item).find(is_other);
    let next = after.or_else(|| rows[..here].iter().rev().filter_map(Row::item).find(is_other));
    turn(app, repo, item.0, &meant);
    if let Some(next) = next.filter(|_| item.0 != Group::Conflicts) {
        source.mark_only(next);
    }
}

fn row_menu(app: App, repo: &Rc<Repo>, item: &Item, at: Point) -> Menu {
    let status = repo.status.get_untracked().unwrap_or_default();
    let meant = app.source.meant(&status, item);
    let (group, name) = item.clone();
    let of = if meant.len() > 1 { format!(" {}", count(meant.len())) } else { String::new() };
    let label = match group {
        Group::Staged => format!("Unstage{of}"),
        Group::Conflicts => format!("Mark{of} as Resolved…"),
        Group::Changes | Group::Untracked => format!("Stage{of}"),
    };
    let on = || repo.clone();
    let (turned, shown, kept, opened) = (on(), on(), on(), on());
    let (first, second, path) = (name.clone(), name.clone(), name.path().map(|path| repo.folder.join(path)));
    let is_there = status.change(&name).is_some_and(|change| change.unstaged.or(change.staged) != Some(What::Deleted));
    let mut menu = Menu::new(at)
        .item(label, "Space", move || turn(app, &turned, group, &meant))
        .rule()
        .item("Show Changes", "Enter", move || app.show_change(&shown, first.clone(), group.between(), true, false))
        .item("Show in a Tab of Its Own", "", move || {
            app.show_change(&kept, second.clone(), group.between(), true, true)
        });
    if let Some(path) = path {
        let whole = path.clone();
        if is_there {
            menu = menu.item("Open File", "", move || app.open_file(&opened.root, path.clone()));
        }
        menu = menu.rule().item("Copy Path", "", move || app.copy_paths(std::slice::from_ref(&whole), false));
    }
    menu
}

fn row_view(app: App, repo: &Rc<Repo>, rows: Memo<Rc<Vec<Row>>>, row: Row) -> Box<dyn View> {
    match row {
        Row::Group(group, count) => group_view(app, repo, group, count).into_any(),
        Row::File(group, change) => file_view(app, repo, rows, group, change).into_any(),
    }
}

/// A small sign at the end of a row, which does not take the keyboard.
fn sign(
    app: App,
    svg: &'static str,
    name: String,
    is_shown: impl Fn() -> bool + Copy + 'static,
    action: impl Fn() + 'static,
) -> impl IntoView {
    let said = name.clone();
    let button = Button::new()
        .children(icon(app, move || svg, 14.0, move |c| if is_shown() { c.muted } else { Color::TRANSPARENT }))
        .on_click(move |_| {
            app.return_keyboard();
            action();
        })
        .semantics(move |node| node.set_label(said.clone()))
        .style(move |s| {
            let c = app.colors();
            let s = s.size(22.0, 22.0).items_center().justify_center().border_radius(5.0).focus_none();
            s.hover(|s| s.background(c.selected))
        });
    theme::tip(app, button, move || name.clone()).style(|s| s.flex_shrink(0.0))
}

fn group_view(app: App, repo: &Rc<Repo>, group: Group, number: usize) -> impl IntoView + use<> {
    let (own, is_staged) = (repo.clone(), group == Group::Staged);
    let word = if is_staged { "Unstage" } else { "Stage" };
    let name = format!("{word} {} in {}", count(number), repo.name());
    let act = (group != Group::Conflicts).then(|| {
        let svg = if is_staged { icons::MINIMIZE } else { icons::PLUS };
        sign(app, svg, name, || true, move || turn_all(app, &own, group))
    });
    Stack::horizontal()
        .children((
            Label::new(group.name()).style(|s| s.apply(semibold()).font_size(12.0)),
            Label::new(number.to_string()).style(move |s| s.flex_grow(1.0).font_size(12.0).color(app.colors().subtle)),
        ))
        .children(act.into_iter().collect::<Vec<_>>())
        .style(move |s| {
            let s = s.width_full().height(ROW).gap(6.0).padding_left(12.0).padding_right(5.0).items_center();
            s.color(app.colors().muted)
        })
}

fn file_view(
    app: App,
    repo: &Rc<Repo>,
    rows: Memo<Rc<Vec<Row>>>,
    group: Group,
    change: Rc<Change>,
) -> impl IntoView + use<> {
    let source = app.source;
    let whole = change.name.text();
    let short = whole.trim_end_matches('/');
    let (folder, name) = short.rsplit_once('/').map_or(("", short), |(folder, name)| (folder, name));
    let (folder, name) = (folder.to_owned(), name.to_owned());
    let what = letter(group, &change);
    let item: Item = (group, change.name.clone());
    let is_near = RwSignal::new(false);
    let at = item.clone();
    let has_keys = Memo::new(move |_| source.has_keyboard.get() && source.at.with(|now| now.as_ref() == Some(&at)));

    let of_file = name.clone();
    let picture = if change.is_repository {
        icon(app, || icons::FOLDER, 16.0, |c| c.muted).into_any()
    } else {
        theme::file_icon(app, move || of_file.clone()).into_any()
    };
    let (acted, turned) = (repo.clone(), item.clone());
    let act = move || {
        let status = acted.status.get_untracked().unwrap_or_default();
        turn(app, &acted, group, &source.meant(&status, &turned));
    };
    let (svg, word) = match group {
        Group::Staged => (icons::MINIMIZE, "Unstage"),
        Group::Conflicts => (icons::CHECK, "Mark as resolved"),
        Group::Changes | Group::Untracked => (icons::PLUS, "Stage"),
    };
    // Another repository in this one is not staged from here.
    let act =
        (!change.is_repository).then(|| sign(app, svg, word.into(), move || is_near.get() || has_keys.get(), act));
    let path = change.name.path().map(|path| repo.folder.join(path));
    let is_unsaved = Memo::new(move |_| {
        let files = app.tabs.get().into_iter().filter_map(crate::app::Tab::file);
        path.is_some() && files.into_iter().any(|file| file.unsaved.get() && Some(file.path.get()) == path)
    });
    let dot = Empty::new().style(move |s| {
        let s = s.size(7.0, 7.0).border_radius(4.0).flex_shrink(0.0).background(app.colors().subtle);
        s.apply_if(!is_unsaved.get(), |s| s.hide())
    });
    let from = change.from.as_ref().map(|from| format!("\nbefore: {}", from.text())).unwrap_or_default();
    let about = if change.is_repository { "a repository of its own" } else { what.word() };
    let tip = format!("{whole}\n{about}{from}");
    let tip =
        move || if is_unsaved.get() { format!("{tip}\nThe editor has edits that are not saved") } else { tip.clone() };

    let on = || item.clone();
    let (own, pressed_on, opened) = (on(), on(), on());
    let is_marked = Memo::new(move |_| source.marked.with(|marked| marked.contains(&own)));
    let line = Stack::horizontal();
    let id = line.view_id();
    let keys = Rc::new(Cell::new(Modifiers::empty()));
    let (with, menu_of, shown_in, said) = (keys.clone(), repo.clone(), repo.clone(), format!("{name}, {about}"));
    let line = line
        .children((
            picture,
            Label::new(name).style(move |s| s.apply(shortened()).flex_shrink(0.3)),
            Label::new(folder).style(move |s| {
                s.apply(shortened()).flex_grow(1.0).flex_basis(0.0).font_size(12.0).color(app.colors().subtle)
            }),
            dot,
        ))
        .children(act.into_iter().collect::<Vec<_>>())
        .children(Label::new(what.letter()).style(move |s| {
            s.width(12.0).flex_shrink(0.0).font_size(12.0).apply(semibold()).color(app.colors().change(what))
        }))
        .on_event_cont(listener::PointerDown, move |_, press| {
            let modifiers = press.state.modifiers;
            let is_marked = source.marked.with_untracked(|marked| marked.contains(&pressed_on));
            if let Some(list) = source.list.get_untracked() {
                list.request_focus();
            }
            match press.button {
                Some(PointerButton::Primary) => {
                    keys.set(modifiers);
                    if modifiers == Modifiers::CONTROL {
                        source.toggle(pressed_on.clone());
                    } else if modifiers == Modifiers::SHIFT {
                        source.mark_to(&rows.get_untracked(), pressed_on.clone());
                    } else if !is_marked {
                        source.mark_only(pressed_on.clone());
                    }
                }
                Some(PointerButton::Secondary) => {
                    if !is_marked {
                        source.mark_only(pressed_on.clone());
                    }
                    let at = id.visual_rect_no_clip().origin() + press.state.logical_point().to_vec2();
                    app.open_menu(row_menu(app, &menu_of, &pressed_on, at));
                }
                _ => {}
            }
        })
        .on_event_cont(listener::Click, move |_, _| {
            if with.get().is_empty() {
                source.mark_only(opened.clone());
                app.show_change(&shown_in, opened.1.clone(), group.between(), false, false);
            }
        })
        .on_event_cont(listener::PointerEnter, move |_, _| is_near.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| is_near.set(false))
        .accessible_role(Role::ListItem)
        .semantics(move |node| {
            node.set_label(said.clone());
            node.set_selected(is_marked.get());
        })
        .style(move |s| {
            let c = app.colors();
            let fill = is_marked
                .get()
                .then(|| if source.marked.with(|marked| marked.len() > 1) { c.selection } else { c.selected });
            s.width_full()
                .height(ROW)
                .padding_left(12.0)
                .padding_right(8.0)
                .gap(6.0)
                .items_center()
                .border(1.0)
                .border_radius(7.0)
                .border_color(if has_keys.get() { c.focus } else { Color::TRANSPARENT })
                .hover(|s| s.background(c.hover))
                .apply_opt(fill, |s, fill| s.background(fill).hover(|s| s.background(fill)))
        });
    theme::tip(app, line, tip).style(|s| s.width_full())
}

/// The branch of what is in front, in the line at the bottom.
pub fn status(app: App) -> impl IntoView {
    let repo = Memo::new(move |_| app.repo_in_use().map(|repo| (repo.id, repo.name())));
    let status = move || {
        repo.track();
        app.repo_in_use().and_then(|repo| repo.status.get())
    };
    let tip = move || {
        let name = repo.get().map(|(_, name)| name).unwrap_or_default();
        let status = status().unwrap_or_default();
        format!("{name}: {}\nSource Control (Ctrl+Shift+G)", describe(&status))
    };
    let label = move || {
        let status = status().unwrap_or_default();
        let branch = status.branch.clone().unwrap_or_else(|| short(&status).to_owned());
        // With several, also without Git, it has to be clear whose branch this is.
        let several = app.repos.all().len().max(app.roots.with(Vec::len)) > 1;
        let whose = repo.get().filter(|_| several).map(|(_, name)| format!("{name}:")).unwrap_or_default();
        [whose, branch, apart(&status)].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
    };
    let has_changes = Memo::new(move |_| status().is_some_and(|status| !status.changes.is_empty()));
    let button = Button::new()
        .children((
            icon(app, || icons::BRANCH, 13.0, |c| c.muted),
            Label::new(label).style(|s| s.apply(shortened()).max_width(220.0)),
            Empty::new().style(move |s| {
                let s = s.size(6.0, 6.0).border_radius(3.0).flex_shrink(0.0).background(app.colors().warning);
                s.apply_if(!has_changes.get(), |s| s.hide())
            }),
        ))
        .on_click(move |_| app.source.open(app, Effect::untrack(|| app.repo_in_use())))
        .style(move |s| {
            let c = app.colors();
            let s = s.height(20.0).gap(5.0).padding_horiz(6.0).items_center().border_radius(5.0);
            s.hover(|s| s.background(c.hover)).apply(theme::focus_ring(c))
        });
    theme::tip(app, button, tip).style(move |s| s.flex_shrink(0.0).apply_if(status().is_none(), |s| s.hide()))
}
