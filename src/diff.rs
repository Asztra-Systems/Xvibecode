//! What is different in one file, in a tab. It is only to be read, and says between which
//! two versions the difference is.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use floem::kurbo::{Point, Rect, Size, Vec2};
use floem::prelude::*;
use floem::text::{Attrs, AttrsList, FamilyOwned, TextLayout};
use floem::views::Canvas;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::selection::Selection;
use floem::views::editor::id::EditorId;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::layout::{LineExtraStyle, TextLayoutLine};
use floem::views::editor::text::{SimpleStyling, Styling, WrapMethod};
use floem::views::editor::text_document::TextDocument;
use floem::views::editor::{Editor, EditorStyle};
use xvc_core::scoped;

use crate::app::{App, Id, Place, Tab, background, next_id};
use crate::disk;
use crate::editor::{self, LINE, OpenFile};
use crate::git::{self, Line, Mark, Name, Problem, Side, Stop, What};
use crate::repos::Repo;
use crate::theme::{self, Weight, button, icon, icon_button, icons, press_button, shortened};

/// So many lines are left above a change that is gone to. Near the top all of them are.
const ABOVE: usize = 4;

/// Between which two versions of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Between {
    Conflict,
    Staged,
    Unstaged,
    Untracked,
    Unsaved,
}

impl Between {
    /// For what is not staged.
    fn of(what: What) -> Self {
        match what {
            What::Conflict => Self::Conflict,
            What::Untracked => Self::Untracked,
            _ => Self::Unstaged,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Conflict => "Conflict",
            Self::Staged => "Staged",
            Self::Unstaged => "Unstaged",
            Self::Untracked => "Untracked",
            Self::Unsaved => "Unsaved",
        }
    }

    fn explained(self, is_first: bool) -> &'static str {
        match self {
            Self::Conflict => "HEAD → working tree, with both versions",
            Self::Staged if is_first => "nothing → index",
            Self::Staged => "HEAD → index",
            Self::Unstaged => "index → working tree",
            Self::Untracked => "nothing → working tree",
            Self::Unsaved => "working tree → editor",
        }
    }
}

type Found = Result<Rc<git::Diff>, String>;

pub struct Diff {
    pub id: Id,
    pub repo: Rc<Repo>,
    pub name: RwSignal<Name>,
    pub between: RwSignal<Between>,
    /// Another change that is chosen gets a tab of its own, and this one stays.
    is_kept: Cell<bool>,
    scope: Scope,
    /// Nothing until the first answer.
    found: RwSignal<Option<Found>>,
    /// It is about something else than what was shown last, so it starts at its first change.
    is_new: Cell<bool>,
    /// Something has changed while it could not be seen.
    is_stale: Cell<bool>,
    reading: RefCell<Option<Arc<Stop>>>,
    editor: RefCell<Option<Editor>>,
    /// The line that the caret is in.
    caret: RwSignal<usize>,
}

impl Diff {
    pub fn close(&self) {
        if let Some(stop) = self.reading.take() {
            stop.stop();
        }
        self.editor.take();
        // Its view still has to go.
        let scope = self.scope;
        Timer::next_frame(move || scope.dispose());
    }

    /// Whether it has yet to be asked for again.
    pub fn is_stale(&self) -> bool {
        self.is_stale.get()
    }

    pub fn focus(&self) {
        let view = self.editor.borrow().as_ref().and_then(|editor| editor.editor_view_id.try_get_untracked().flatten());
        if let Some(view) = view {
            view.request_focus();
        }
    }

    pub fn file_name(&self) -> String {
        let name = self.name.get().text();
        name.rsplit('/').next().unwrap_or(&name).to_owned()
    }

    /// The document of the same file, if that is open.
    fn open_file(&self, app: App) -> Option<Rc<OpenFile>> {
        let path = self.repo.folder.join(self.name.get().path()?);
        app.tabs.with(|tabs| tabs.iter().cloned().filter_map(Tab::file).find(|file| file.path.get() == path))
    }

    /// Everything that there is to compare for this file now.
    fn choices(&self, app: App) -> Vec<Between> {
        let status = self.repo.status.get().unwrap_or_default();
        let mut choices = Vec::new();
        if let Some(change) = status.change(&self.name.get()) {
            choices.extend(change.staged.map(|_| Between::Staged));
            choices.extend(change.unstaged.map(Between::of));
        }
        if self.open_file(app).is_some_and(|file| file.unsaved.get()) {
            choices.push(Between::Unsaved);
        }
        choices
    }

    fn go_to_line(&self, line: usize) {
        if let Some(editor) = &*self.editor.borrow() {
            let start = editor.offset_of_line(line);
            let caret = CursorMode::Insert(Selection::caret(start, CursorAffinity::Backward));
            editor.cursor.set(Cursor::new(caret, None, None));
            let top = if line > 2 * ABOVE { line - ABOVE } else { 0 };
            editor.scroll_to.set(Some(Vec2::new(0.0, top as f64 * LINE)));
        }
    }

    /// Go to the next change, or to the one before. The first follows the last.
    pub fn step(&self, forward: bool) {
        let Some(Ok(diff)) = self.found.get_untracked() else { return };
        let (changes, caret) = (&diff.changes, self.caret.get_untracked());
        if changes.is_empty() {
            return;
        }
        let at = if forward {
            changes.partition_point(|start| *start <= caret)
        } else {
            changes.partition_point(|start| *start < caret) + changes.len() - 1
        };
        self.go_to_line(changes[at % changes.len()]);
    }

    fn position(&self) -> String {
        let Some(Ok(diff)) = self.found.get() else { return String::new() };
        let caret = self.caret.get();
        match (diff.changes.len(), diff.changes.partition_point(|start| *start <= caret)) {
            (0, _) => String::new(),
            (1, 0) => "1 change".into(),
            (all, 0) => format!("{all} changes"),
            (all, at) => format!("{at} of {all}"),
        }
    }

    #[cfg(test)]
    pub fn shown(&self) -> Vec<String> {
        match self.found.get_untracked() {
            Some(Ok(diff)) => {
                let sign = |line: &Line| match line.mark {
                    Mark::Same => ' ',
                    Mark::Added => '+',
                    Mark::Removed => '-',
                    Mark::Note => '~',
                };
                let lines = diff.text.split('\n').zip(&diff.lines);
                lines.map(|(text, line)| format!("{}{text}", sign(line))).chain(diff.note.clone()).collect()
            }
            Some(Err(why)) => vec![why],
            None => Vec::new(),
        }
    }
}

impl App {
    /// Show what is different in a file. Each repository has one tab for that, which shows
    /// the change that was chosen last, unless that was to be kept.
    pub fn show_change(self, repo: &Rc<Repo>, name: Name, between: Between, takes_keyboard: bool, is_kept: bool) {
        let all: Vec<_> = self.tabs.get_untracked().into_iter().filter_map(Tab::diff).collect();
        let of_this = |diff: &&Rc<Diff>| diff.repo.id == repo.id;
        let is_it = |diff: &&Rc<Diff>| of_this(diff) && diff.name.with_untracked(|own| *own == name);
        let known =
            all.iter().find(is_it).or_else(|| all.iter().filter(of_this).find(|diff| !is_kept && !diff.is_kept.get()));
        let diff = known.cloned().unwrap_or_else(|| {
            let scope = repo.scope.create_child();
            let diff = Rc::new(Diff {
                id: next_id(),
                repo: repo.clone(),
                name: scope.create_rw_signal(name.clone()),
                between: scope.create_rw_signal(between),
                is_kept: Cell::new(false),
                scope,
                found: scope.create_rw_signal(None),
                is_new: Cell::new(true),
                is_stale: Cell::new(true),
                reading: RefCell::default(),
                editor: RefCell::default(),
                caret: scope.create_rw_signal(0),
            });
            self.add_tab(Tab::Diff(diff.clone()), self.place_for_file(), true);
            diff
        });
        diff.is_kept.set(diff.is_kept.get() || is_kept);
        if diff.name.with_untracked(|own| *own != name) {
            diff.name.set(name);
            diff.is_new.set(true);
        }
        self.compare(&diff, between);
        if takes_keyboard { self.show(diff.id) } else { self.bring_to_front(diff.id) }
    }

    /// What has changed in this file, first what is not staged.
    pub fn change_of(self, path: &Path) -> Option<(Rc<Repo>, Name, Between)> {
        let repo = self.repos.of_path(path)?;
        let name = Name::in_folder(&repo.folder, path)?;
        let change = repo.status.with(|status| status.as_ref()?.change(&name).cloned())?;
        let between = change.unstaged.map_or(Between::Staged, Between::of);
        Some((repo, name, between))
    }

    fn compare(self, diff: &Rc<Diff>, between: Between) {
        if diff.between.get_untracked() != between {
            diff.between.set(between);
            diff.is_new.set(true);
        }
        if diff.is_new.get() {
            // What is there is about something else.
            diff.found.set(None);
        }
        self.look_at_diff(diff);
    }

    /// Git may have another answer for these by now.
    pub fn look_at_diffs(self, repo: &Rc<Repo>) {
        let all: Vec<_> = self.tabs.get_untracked().into_iter().filter_map(Tab::diff).collect();
        for diff in all.into_iter().filter(|diff| diff.repo.id == repo.id) {
            let (now, choices) = (diff.between.get_untracked(), Effect::untrack(|| diff.choices(self)));
            let is_over = matches!(now, Between::Untracked | Between::Conflict) && !choices.contains(&now);
            match choices.first().filter(|_| is_over) {
                Some(other) => self.compare(&diff, *other),
                None => self.look_at_diff(&diff),
            }
        }
    }

    /// Ask Git for it, if it can be seen. Otherwise that waits until it is.
    pub fn look_at_diff(self, diff: &Rc<Diff>) {
        diff.is_stale.set(true);
        if !self.layout.with_untracked(|layout| layout.in_front().contains(&diff.id)) {
            return;
        }
        let Some(place) = diff.repo.place() else { return };
        diff.is_stale.set(false);
        let name = diff.name.get_untracked();
        let status = diff.repo.status.get_untracked().unwrap_or_default();
        let from = status.change(&name).and_then(|change| change.from.clone());
        let side = match diff.between.get_untracked() {
            Between::Conflict => Side::Conflict,
            Between::Staged => Side::Staged,
            Between::Unstaged => Side::Unstaged,
            Between::Untracked => Side::Untracked,
            Between::Unsaved => match Effect::untrack(|| diff.open_file(self)) {
                Some(file) => Side::Unsaved(file.contents()),
                // Without an editor, there is nothing that is not saved.
                None => return diff.found.set(Some(Ok(Rc::new(git::Diff::nothing())))),
            },
        };
        let stop = Arc::new(Stop::default());
        if let Some(before) = diff.reading.replace(Some(stop.clone())) {
            before.stop();
        }
        let diff = diff.clone();
        background(
            diff.scope,
            move || place.diff(&name, from.as_ref(), &side, &stop),
            move |found| {
                let found = match found {
                    Ok(found) => Ok(Rc::new(found)),
                    // Another question was asked instead.
                    Err(Problem::Stopped) => return,
                    Err(problem) => Err(problem.text()),
                };
                if diff.found.with_untracked(|old| old.as_ref() != Some(&found)) {
                    diff.found.set(Some(found));
                }
            },
        );
    }
}

/// Gives each line its color.
struct Look {
    app: App,
    base: SimpleStyling,
    diff: Rc<git::Diff>,
    id: Id,
}

fn ground(app: App, mark: Mark) -> Option<Color> {
    match mark {
        Mark::Added => Some(app.colors().changed_line(true)),
        Mark::Removed => Some(app.colors().changed_line(false)),
        Mark::Same | Mark::Note => None,
    }
}

impl Styling for Look {
    fn id(&self) -> u64 {
        self.id
    }

    fn font_size(&self, editor: EditorId, line: usize) -> usize {
        self.base.font_size(editor, line)
    }

    fn line_height(&self, editor: EditorId, line: usize) -> f32 {
        self.base.line_height(editor, line)
    }

    fn font_family(&self, editor: EditorId, line: usize) -> Cow<'_, [FamilyOwned]> {
        self.base.font_family(editor, line)
    }

    fn apply_attr_styles(&self, _: EditorId, _: &EditorStyle, line: usize, default: Attrs, attrs: &mut AttrsList) {
        if self.diff.lines.get(line).is_some_and(|line| line.mark == Mark::Note) {
            let all: Range<usize> = 0..usize::MAX;
            attrs.add_span(all, default.color(self.app.colors().subtle));
        }
    }

    fn apply_layout_styles(&self, _: EditorId, _: &EditorStyle, line: usize, layout: &mut TextLayoutLine) {
        let color = self.diff.lines.get(line).and_then(|line| ground(self.app, line.mark));
        layout.extra_style.extend(color.map(|color| LineExtraStyle {
            x: 0.0,
            y: 0.0,
            // All of what is seen.
            width: None,
            height: LINE,
            bg_color: Some(color),
            under_line: None,
            wave_line: None,
        }));
    }
}

pub fn view(app: App, diff: &Rc<Diff>) -> impl IntoView + use<> {
    let keys = KeypressMap::default();
    let text = TextEditor::with_key_handler("", move |editor, pressed: &KeypressKey| {
        keys.handle_keypress(editor, &editor::in_small_letters(pressed))
    });
    let text = text.styling(editor::code()).read_only().editor_style(move |s| {
        editor::colored(app, s).hide_gutter(true).wrap_method(WrapMethod::None).scroll_beyond_last_line(true)
    });
    let editor = text.editor().clone();
    diff.editor.replace(Some(editor.clone()));
    let (id, shown, focused) = (diff.id, diff.clone(), editor.editor_view_id);
    let old: Cell<Option<Scope>> = Cell::new(None);
    let changed = editor.clone();
    Effect::new(move |_| {
        let Some(Ok(found)) = shown.found.get() else { return };
        let scope = shown.scope.create_child();
        let document = scope.enter(|| Rc::new(TextDocument::new(scope, found.text.as_str())));
        let look = Look { app, base: editor::code(), diff: found.clone(), id: next_id() };
        let (at, top) = (changed.cursor.get_untracked(), changed.viewport.get_untracked().origin().to_vec2());
        changed.update_doc(document, Some(Rc::new(look)));
        if let Some(old) = old.replace(Some(scope)) {
            // The editor lets go of it when it is drawn again.
            Timer::next_frame(move || old.dispose());
        }
        if shown.is_new.replace(false) {
            let first = found.changes.first().copied().unwrap_or(0);
            let shown = shown.clone();
            shown.go_to_line(first);
        } else {
            // It stays where it is being read, as far as that is still there.
            let end = found.text.len();
            let line = changed.line_of_offset(at.offset().min(end));
            let caret = CursorMode::Insert(Selection::caret(changed.offset_of_line(line), CursorAffinity::Backward));
            changed.cursor.set(Cursor::new(caret, None, None));
            changed.scroll_to.set(Some(top));
        }
    });
    let (moved, caret) = (editor.clone(), diff.caret);
    // It ends with the editor.
    editor.cx.get().enter(|| {
        Effect::new(move |_| caret.set(moved.cursor.with(|cursor| moved.line_of_offset(cursor.offset()))));
    });
    let label = diff.clone();
    let text = xvc_core::blink_with_keyboard(text)
        .on_event_cont(listener::FocusGained, move |_, _| {
            if let Some(view) = focused.get_untracked() {
                app.has_keyboard(id, view);
            }
        })
        .semantics(move |node| node.set_label(format!("Changes in {}", label.file_name())))
        .style(move |s| s.height_full().flex_grow(1.0).flex_basis(0.0).min_width(0.0).color(app.colors().text));
    let own = diff.clone();
    let has_lines = Memo::new(move |_| matches!(own.found.get(), Some(Ok(diff)) if !diff.lines.is_empty()));
    let body = Stack::horizontal().children((numbers(app, diff, &editor), text)).style(move |s| {
        let s = s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0);
        s.apply_if(!has_lines.get(), |s| s.hide())
    });
    // What was typed is compared once there is a pause.
    let typed = diff.clone();
    Effect::new(move |_| {
        if typed.between.get() != Between::Unsaved {
            return;
        }
        let Some(file) = typed.open_file(app) else { return };
        let revision = file.revision.get();
        let diff = typed.clone();
        Timer::after(Duration::from_millis(300), move || {
            if file.revision.try_get_untracked() == Some(revision) && diff.between.try_get_untracked().is_some() {
                app.look_at_diff(&diff);
            }
        });
    });
    Stack::vertical()
        .children((header(app, diff), unsaved_bar(app, diff), note(app, diff), body))
        .style(|s| s.size_full())
}

/// The number of each line before and after, and whether it came or went. This does not go
/// to the side with the text.
fn numbers(app: App, diff: &Rc<Diff>, editor: &Editor) -> impl IntoView + use<> {
    const DIGIT: f64 = 7.7;
    const EDGE: f64 = 12.0;
    let own = diff.clone();
    // How wide the numbers before and after are. A side without any has no place.
    let widths = Memo::new(move |_| {
        let Some(Ok(diff)) = own.found.get() else { return (0.0, 0.0) };
        let wide = |number: fn(&Line) -> usize| match diff.lines.iter().map(number).max().unwrap_or(0) {
            0 => 0.0,
            most => f64::from(most.ilog10() + 1).max(2.0) * DIGIT + EDGE,
        };
        (wide(|line| line.old), wide(|line| line.new))
    });
    let (found, editor, text) = (diff.found, editor.clone(), editor.editor_view_id);
    let family: Vec<_> = FamilyOwned::parse_list(theme::CODE).collect();
    let paint = move |cx: &mut floem::context::PaintCx, size: Size| {
        let Some(Ok(diff)) = found.get() else { return };
        let (c, top, (old, new)) = (app.colors(), editor.viewport.get().y0, widths.get());
        editor.screen_lines.with(|shown| {
            for (at, y) in shown.iter_lines_y() {
                let Some(line) = diff.lines.get(at) else { break };
                let y = y - top;
                if let Some(color) = ground(app, line.mark) {
                    cx.fill(&Rect::new(0.0, y, size.width, y + LINE), color, 0.0);
                }
                let mut write = |text: &str, right: f64, color: Color| {
                    let attrs = Attrs::new().family(&family).font_size(13.0).color(color);
                    let mut layout = TextLayout::new();
                    layout.set_text(text, AttrsList::new(attrs), None);
                    let own = layout.size();
                    layout.draw(cx, Point::new(right - own.width, y + (LINE - own.height) / 2.0));
                };
                for (number, right) in [(line.old, old), (line.new, old + new)] {
                    if number > 0 {
                        write(&number.to_string(), right, c.subtle);
                    }
                }
                match line.mark {
                    Mark::Added => write("+", old + new + 18.0, c.change(What::Added)),
                    Mark::Removed => write("-", old + new + 18.0, c.change(What::Deleted)),
                    Mark::Same | Mark::Note => {}
                }
            }
        });
    };
    Canvas::new(paint)
        .on_event(listener::PointerWheel, move |cx, _| {
            // The text is in the scroll that the editor makes.
            match text.get_untracked().and_then(|text| text.parent()) {
                Some(scroll) => cx.pass_to(scroll),
                None => floem::event::EventPropagation::Continue,
            }
        })
        .style(move |s| {
            let (old, new) = widths.get();
            s.width(old + new + 26.0).height_full().flex_shrink(0.0)
        })
}

fn header(app: App, diff: &Rc<Diff>) -> impl IntoView + use<> {
    let own = || diff.clone();
    let (of_choices, chosen, explained, told, back, on, changed, opened) =
        (own(), own(), own(), own(), own(), own(), own(), own());
    let choices = Memo::new(move |_| {
        let (mut choices, now) = (of_choices.choices(app), of_choices.between.get());
        if !choices.contains(&now) {
            choices.push(now);
            choices.sort_by_key(|between| *between as u8);
        }
        choices
    });
    let choice = move |between: Between| {
        let (diff, now) = (chosen.clone(), chosen.between);
        let choose = move || {
            app.compare(&diff, between);
            diff.focus();
        };
        button(app, between.name(), Weight::Quiet, choose).style(move |s| {
            let c = app.colors();
            let s = s.height(24.0).padding_horiz(8.0).color(c.muted);
            s.apply_if(now.get() == between, |s| s.background(c.selected).color(c.text))
        })
    };
    let choices = scoped(Stack::horizontal())
        .keyed_children(move || choices.get(), |between| *between, choice)
        .style(|s| s.gap(2.0).flex_shrink(0.0));
    let explained = move || {
        let is_first = explained.repo.status.with(|status| status.as_ref().is_some_and(|status| status.head.is_none()));
        explained.between.get().explained(is_first)
    };
    let found = diff.found;
    let is_same = Memo::new(move |_| !matches!(found.get(), Some(Ok(diff)) if !diff.changes.is_empty()));
    let action = move || match changed.between.get() {
        Between::Staged => "Unstage",
        Between::Unsaved => "Save",
        Between::Conflict => "Resolve",
        Between::Unstaged | Between::Untracked => "Stage",
    };
    let label = action.clone();
    let act_on = own();
    let act = move || {
        let status = act_on.repo.status.get_untracked().unwrap_or_default();
        let change = status.change(&act_on.name.get_untracked()).cloned();
        match (act_on.between.get_untracked(), change) {
            (Between::Unsaved, _) => {
                if let Some(file) = Effect::untrack(|| act_on.open_file(app)) {
                    file.save(|_| ());
                }
            }
            (Between::Staged, Some(change)) => app.unstage(&act_on.repo, &[change]),
            (_, Some(change)) => app.stage(&act_on.repo, &[change]),
            _ => {}
        }
        act_on.focus();
    };
    let of_action = own();
    let can_act = Memo::new(move |_| of_action.choices(app).contains(&of_action.between.get()));
    let act = press_button().children(Label::new(label)).on_click(move |_| act()).style(move |s| {
        let s = s.apply(theme::weighty(app.colors(), Weight::Plain)).height(24.0).padding_horiz(8.0);
        s.apply_if(!can_act.get(), |s| s.hide())
    });
    let of_file = own();
    let is_there = Memo::new(move |_| {
        let status = of_file.repo.status.get().unwrap_or_default();
        !status
            .change(&of_file.name.get())
            .is_some_and(|change| change.unstaged.or(change.staged) == Some(What::Deleted))
    });
    let open = button(app, "Open File", Weight::Quiet, move || app.open_changed(&opened))
        .style(move |s| s.height(24.0).padding_horiz(8.0).apply_if(!is_there.get(), |s| s.hide()));
    Stack::horizontal()
        .children((
            choices,
            Label::new(explained).style(move |s| {
                s.apply(shortened())
                    .flex_grow(1.0)
                    .flex_basis(0.0)
                    .padding_left(6.0)
                    .font_size(12.0)
                    .color(app.colors().subtle)
            }),
            Label::new(move || told.position())
                .style(move |s| s.flex_shrink(0.0).font_size(12.0).color(app.colors().muted)),
            Stack::horizontal()
                .children((
                    icon_button(app, || icons::UP, || "Previous change (Shift+F7)", move || back.step(false)),
                    icon_button(app, || icons::DOWN, || "Next change (F7)", move || on.step(true)),
                ))
                .style(move |s| s.flex_shrink(0.0).apply_if(is_same.get(), |s| s.hide())),
            act,
            open,
        ))
        .style(move |s| {
            s.width_full()
                .height(36.0)
                .flex_shrink(0.0)
                .gap(4.0)
                .padding_left(8.0)
                .padding_right(6.0)
                .items_center()
                .border_bottom(1.0)
                .border_color(app.colors().rule)
        })
}

impl App {
    /// The file itself, at the line where the caret is in its changes.
    fn open_changed(self, diff: &Diff) {
        let Some(path) = diff.name.get_untracked().path().map(|name| diff.repo.folder.join(name)) else { return };
        let caret = diff.caret.get_untracked();
        let line = match diff.found.get_untracked() {
            Some(Ok(found)) => found.lines.iter().skip(caret).map(|line| line.new).find(|line| *line > 0),
            _ => None,
        };
        // Without words to look for, only the line counts.
        let place = Place { line: line.unwrap_or(1), start: usize::MAX, wanted: String::new() };
        self.open_file_at(&diff.repo.root, path, place);
    }
}

/// Git does not know of edits that are only in the editor, so this says that there are some.
fn unsaved_bar(app: App, diff: &Rc<Diff>) -> impl IntoView + use<> {
    let (own, shown) = (diff.clone(), diff.clone());
    let is_shown = Memo::new(move |_| {
        own.between.get() != Between::Unsaved && own.open_file(app).is_some_and(|file| file.unsaved.get())
    });
    let text =
        move || format!("The editor has edits to {} that are not saved. They are not in here.", shown.file_name());
    bar(app, Label::new(text), true).style(move |s| s.apply_if(!is_shown.get(), |s| s.hide()))
}

/// What there is to say about it besides its lines.
fn note(app: App, diff: &Rc<Diff>) -> impl IntoView + use<> {
    let found = diff.found;
    let text = move || match found.get() {
        Some(Ok(diff)) => diff.note.clone().unwrap_or_default(),
        Some(Err(why)) => why,
        None => String::new(),
    };
    bar(app, Label::new(text), false).style(move |s| s.apply_if(text().is_empty(), |s| s.hide()))
}

fn bar(app: App, text: Label, is_warning: bool) -> Stack {
    let sign = is_warning.then(|| icon(app, || icons::WARNING, 14.0, |c| c.warning));
    let text = text.style(|s| s.apply(theme::wrapped()).flex_grow(1.0).flex_basis(0.0));
    Stack::horizontal().children(sign.into_iter().collect::<Vec<_>>()).children(text).style(move |s| {
        let c = app.colors();
        let s = s.width_full().flex_shrink(0.0).gap(8.0).padding_vert(6.0).padding_horiz(14.0).items_center();
        let s = s.border_bottom(1.0).border_color(if is_warning { c.warning_border } else { c.rule });
        if is_warning { s.background(c.warning_back) } else { s.color(c.muted) }
    })
}

/// What a tab says beside the name of the file.
pub fn hint(app: App, diff: &Diff) -> String {
    let between = diff.between.get().name().to_lowercase();
    let others = app.repos.all().len() > 1;
    if others { format!("{between} in {}", diff.repo.name()) } else { between }
}

pub fn path(diff: &Diff) -> String {
    let path = diff.name.get().path().map(|name| disk::shown(&diff.repo.folder.join(name)));
    path.unwrap_or_else(|| diff.name.get().text())
}
