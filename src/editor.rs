//! One open file: its live document, what is on disk, and its editor.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use floem::kurbo::Vec2;
use floem::prelude::*;
use floem::text::FamilyOwned;
use floem::views::editor::Editor;
use floem::views::editor::actions::CommonAction;
use floem::views::editor::command::CommandExecuted;
use floem::views::editor::core::command::EditCommand;
use floem::views::editor::core::cursor::{Cursor, CursorAffinity, CursorMode};
use floem::views::editor::core::editor::EditType;
use floem::views::editor::core::indent::{IndentStyle, auto_detect_indent_style};
use floem::views::editor::core::register::Register;
use floem::views::editor::core::selection::{SelRegion, Selection};
use floem::views::editor::core::xi_rope::Rope;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::{Document, SimpleStyling, WrapMethod};
use floem::views::editor::text_document::TextDocument;
use floem::views::text_editor::EditorCustomStyle;

use crate::app::{App, Id, Place, background, next_id};
use crate::disk::{self, Contents, Trouble};
use crate::find::Find;
use crate::theme;

/// Typing after such a pause is undone by itself.
const PAUSE: Duration = Duration::from_secs(1);

type OnSaved = Box<dyn FnOnce(bool)>;

pub struct OpenFile {
    pub id: Id,
    pub root: RwSignal<Id>,
    /// Resolved, so one file has one path. It follows when the file is moved.
    pub path: RwSignal<PathBuf>,
    /// Ends when the file is closed, and with it whatever is still on its way.
    scope: Scope,
    /// The document outlives every view of it.
    document: RwSignal<Rc<TextDocument>>,
    editor: RefCell<Option<Editor>>,
    /// Where it is scrolled to, also while it is hidden.
    scrolled: Cell<Vec2>,
    /// The version that was last read or saved here.
    disk: RefCell<Contents>,
    /// Counts those versions, to tell when an answer is about an older one.
    version: Cell<u64>,
    /// Counts the edits.
    pub revision: RwSignal<u64>,
    /// Where the last edit left the caret, and when.
    last_edit: Cell<(usize, Instant)>,
    /// The text is nowhere on disk.
    pub unsaved: RwSignal<bool>,
    pub trouble: RwSignal<Option<Trouble>>,
    pub find: Find,
    saving: Cell<bool>,
    /// Told whether the text is on disk once no save is running.
    waiting: RefCell<Vec<OnSaved>>,
    /// Another save was asked for while one was running, or while the file was held.
    save_again: Cell<bool>,
    /// How many are about to move the file. Until they are done nothing reads or writes it.
    held: Cell<usize>,
    /// What waits for a save to end.
    after_save: RefCell<Vec<Box<dyn FnOnce()>>>,
    /// How often it could not be read in a row.
    failures: Cell<u32>,
}

impl OpenFile {
    pub fn new(scope: Scope, root: Id, path: PathBuf, disk: Contents) -> Rc<Self> {
        let document = scope.enter(|| Rc::new(TextDocument::new(scope, disk.text.clone())));
        let file = Rc::new_cyclic(|file| Self {
            id: next_id(),
            root: scope.create_rw_signal(root),
            path: scope.create_rw_signal(path),
            scope,
            document: scope.create_rw_signal(document),
            editor: RefCell::default(),
            scrolled: Cell::default(),
            disk: RefCell::new(disk),
            version: Cell::default(),
            revision: scope.create_rw_signal(0),
            last_edit: Cell::new((0, Instant::now())),
            unsaved: scope.create_rw_signal(false),
            trouble: scope.create_rw_signal(None),
            find: Find::new(scope, file.clone()),
            saving: Cell::default(),
            waiting: RefCell::default(),
            save_again: Cell::default(),
            held: Cell::default(),
            after_save: RefCell::default(),
            failures: Cell::default(),
        });
        file.follow_edits();
        file
    }

    fn follow_edits(self: &Rc<Self>) {
        let file = Rc::downgrade(self);
        self.document().add_on_update(move |edit| {
            if let Some(file) = file.upgrade() {
                let caret = edit.editor.map_or(usize::MAX, caret_of);
                file.last_edit.set((caret, Instant::now()));
                file.revision.update(|revision| *revision += 1);
                file.compare();
            }
        });
    }

    /// How the text is written to disk.
    pub fn format(&self) -> String {
        self.revision.track();
        self.contents().format()
    }

    fn document(&self) -> Rc<TextDocument> {
        self.document.get_untracked()
    }

    pub fn text(&self) -> Rope {
        self.document().text()
    }

    /// All of it as it would be written.
    pub fn contents(&self) -> Contents {
        Contents { text: self.text(), bom: self.disk.borrow().bom }
    }

    pub fn editor(&self) -> Option<Editor> {
        self.editor.borrow().clone()
    }

    pub fn close(&self) {
        self.editor.take();
        self.scope.dispose();
        // The answer to a save will not come any more, and nobody has to wait for it.
        self.go_on();
    }

    pub fn focus(&self) {
        let view = self.editor().and_then(|editor| editor.editor_view_id.try_get_untracked().flatten());
        if let Some(view) = view {
            view.request_focus();
        }
    }

    /// Back to where it was scrolled to: a hidden editor has no size, and so forgets it.
    pub fn restore_scroll(&self) {
        if let Some(editor) = self.editor() {
            editor.scroll_to.set(Some(self.scrolled.get()));
        }
    }

    /// Floem shows the caret again with every new style, which a new size brings as well.
    /// Only a caret that moved may scroll the text.
    fn hold_scroll(self: &Rc<Self>, editor: &Editor) {
        let (file, viewport) = (self.clone(), editor.viewport);
        Effect::new(move |_| {
            let shown = viewport.get();
            if shown.area() > 0.0 {
                file.scrolled.set(shown.origin().to_vec2());
            }
        });
        let (file, cursor, style) = (self.clone(), editor.cursor, editor.es);
        // Effects run in the order they were made in, so this one is after Floem's.
        Effect::new(move |before: Option<Cursor>| {
            style.track();
            let cursor = cursor.get();
            if before.is_some_and(|before| before == cursor) {
                file.restore_scroll();
            }
            cursor
        });
    }

    /// Whether the text is on disk. Undoing everything counts as well, but not while a save is about to put something
    /// else there.
    fn compare(&self) {
        let is_gone = self.trouble.with_untracked(|trouble| *trouble == Some(Trouble::Missing));
        let unsaved = is_gone || self.saving.get() || !disk::same_text(&self.text(), &self.disk.borrow().text);
        if unsaved != self.unsaved.get_untracked() {
            self.unsaved.set(unsaved);
        }
    }

    fn settle(&self, disk: Contents) {
        self.disk.replace(disk);
        self.version.set(self.version.get() + 1);
        self.trouble.set(None);
        self.compare();
    }

    /// Write the text as it is now. `then` is told whether it is on disk.
    pub fn save(self: &Rc<Self>, then: impl FnOnce(bool) + 'static) {
        self.waiting.borrow_mut().push(Box::new(then));
        if self.saving.get() || self.held.get() > 0 {
            self.save_again.set(true);
        } else {
            self.begin_save();
        }
    }

    fn begin_save(self: &Rc<Self>) {
        self.saving.set(true);
        self.save_again.set(false);
        let (path, expected) = (self.path.get_untracked(), self.disk.borrow().clone());
        let (new, file) = (self.contents(), self.clone());
        // What was written comes back with the answer. An edit made since then
        // differs from it and so stays unsaved.
        let write = move || disk::save(&path, &new, &expected).map(|()| new);
        background(self.scope, write, move |result| file.saved(result));
    }

    fn saved(self: &Rc<Self>, result: Result<Contents, Trouble>) {
        self.saving.set(false);
        let succeeded = result.is_ok();
        match result {
            Ok(written) => self.settle(written),
            Err(trouble) => {
                self.trouble.set(Some(trouble));
                self.compare();
            }
        }
        self.go_on();
        if self.saving.get() {
            // The next one has begun at another place, and answers for this one as well.
            return;
        }
        if self.held.get() > 0 && self.save_again.get() {
            // The release takes care of it.
            return;
        }
        if succeeded && self.save_again.get() && self.unsaved.get_untracked() {
            return self.begin_save();
        }
        for then in self.waiting.take() {
            then(succeeded && !self.unsaved.get_untracked());
        }
    }

    /// Keep this from reading and writing its file, which is about to be moved. `then` is
    /// called once a save that runs already has ended. Each hold needs a [`Self::release`].
    pub fn hold(&self, then: impl FnOnce() + 'static) {
        self.held.set(self.held.get() + 1);
        self.after_save.borrow_mut().push(Box::new(then));
        if !self.saving.get() {
            self.go_on();
        }
    }

    pub fn is_held(&self) -> bool {
        self.held.get() > 0
    }

    fn go_on(&self) {
        for then in self.after_save.take() {
            then();
        }
    }

    /// Go on with the file, at its new place if it has one. A save that was asked for
    /// meanwhile goes there.
    pub fn release(self: &Rc<Self>, place: Option<(PathBuf, Id)>) {
        // It can have been closed meanwhile.
        if self.path.try_get_untracked().is_none() {
            return;
        }
        if let Some((path, root)) = place {
            self.path.set(path);
            self.root.set(root);
        }
        self.held.set(self.held.get() - 1);
        self.resume();
        if !self.is_held() && !self.saving.get() {
            // There was nothing left to write for those who asked.
            for then in self.waiting.take() {
                then(true);
            }
        }
    }

    /// Go along with the file, which was moved without being held. A save that runs already is
    /// about the place it had, and has to end before the new one is written or read.
    pub fn follow(self: &Rc<Self>, (path, root): (PathBuf, Id)) {
        self.path.set(path);
        self.root.set(root);
        if self.saving.get() {
            let file = self.clone();
            self.after_save.borrow_mut().push(Box::new(move || file.resume()));
        } else {
            self.resume();
        }
    }

    /// Begin the save that was asked for meanwhile, if it has something to write. Otherwise see
    /// what is on disk.
    fn resume(self: &Rc<Self>) {
        if self.is_held() || self.path.try_get_untracked().is_none() {
            return;
        }
        // What was read before is about the place it had.
        self.version.set(self.version.get() + 1);
        if self.save_again.get() && !self.waiting.borrow().is_empty() && self.unsaved.get_untracked() {
            self.begin_save();
        } else {
            self.look_at_disk();
        }
    }

    /// The version that is on disk, as far as this knows.
    pub fn known(&self) -> Contents {
        self.disk.borrow().clone()
    }

    /// Write the text to another path. The file and its trouble stay as they are.
    pub fn save_copy(self: &Rc<Self>, target: PathBuf, then: impl FnOnce(Result<(), Trouble>) + 'static) {
        let (contents, original, file) = (self.contents(), self.path.get_untracked(), self.clone());
        background(
            self.scope,
            move || disk::save_copy(&target, &contents, &original),
            move |result| {
                then(result);
                // A file that was missing may be back by this.
                file.look_at_disk();
            },
        );
    }

    /// See whether something else wrote the file. One without edits follows.
    pub fn look_at_disk(self: &Rc<Self>) {
        self.read_disk(|file, found| {
            if found.is_ok() {
                file.failures.set(0);
            }
            file.compare_with(found);
        });
    }

    fn compare_with(self: &Rc<Self>, found: Result<Contents, Trouble>) {
        let file = self;
        match found {
            Ok(found) if found == *file.disk.borrow() => {
                // It may have been away for a while.
                let is_elsewhere = |trouble: &Option<_>| matches!(trouble, Some(Trouble::Changed | Trouble::Missing));
                if file.trouble.with_untracked(is_elsewhere) {
                    file.trouble.set(None);
                    file.compare();
                }
            }
            Ok(found) if disk::same_text(&found.text, &file.text()) => file.settle(found),
            // One that was gone counts as unsaved, but there may be no edit to lose.
            Ok(found) if disk::same_text(&file.text(), &file.disk.borrow().text) => file.show(found),
            Ok(_) => file.trouble.set(Some(Trouble::Changed)),
            Err(Trouble::Missing) => {
                file.trouble.set(Some(Trouble::Missing));
                file.compare();
            }
            // Whoever writes it can keep others out for a moment. After that a save will
            // say what is wrong.
            Err(_) if file.failures.get() < 5 => {
                file.failures.set(file.failures.get() + 1);
                let file = Rc::downgrade(file);
                Timer::after(Duration::from_millis(300), move || {
                    let file = file.upgrade().filter(|file| file.path.try_get_untracked().is_some());
                    if let Some(file) = file {
                        file.look_at_disk();
                    }
                });
            }
            Err(_) => {}
        }
    }

    /// Take the version on disk instead of the edits.
    pub fn reload(self: &Rc<Self>) {
        self.read_disk(|file, found| match found {
            Ok(found) => file.show(found),
            Err(trouble) => file.trouble.set(Some(trouble)),
        });
    }

    fn read_disk(self: &Rc<Self>, then: impl FnOnce(&Rc<Self>, Result<Contents, Trouble>) + 'static) {
        if self.saving.get() || self.held.get() > 0 {
            return;
        }
        let (file, path, version) = (self.clone(), self.path.get_untracked(), self.version.get());
        background(
            self.scope,
            move || disk::load(&path),
            move |found| {
                // A save since then knows better.
                if !file.saving.get() && file.held.get() == 0 && file.version.get() == version {
                    then(&file, found);
                }
            },
        );
    }

    /// Make the text that of another version, as one edit that can be undone.
    fn show(self: &Rc<Self>, version: Contents) {
        let Some(editor) = self.editor() else { return };
        let whole = |text: &Rope| text.iter_chunks(..).collect::<Vec<_>>().concat();
        let (old, new) = (whole(&self.text()), whole(&version.text));
        let (start, end, replacement) = difference(&old, &new);
        let (selected, top) = (self.selected().unwrap_or_default(), editor.viewport.get_untracked().origin().to_vec2());
        // Made in the editor, the edit knows where it was when it is undone.
        end_undo_step(&editor, &self.document());
        self.select(start, end);
        self.document().receive_char(&editor, replacement);
        // Another kind of edit has to follow, or typing would join this one.
        self.last_edit.set((usize::MAX, Instant::now()));
        let moved = |offset: usize| match offset {
            _ if offset <= start => offset,
            _ if offset >= end => offset - (end - start) + replacement.len(),
            _ => start,
        };
        self.select(moved(selected.0), moved(selected.1));
        editor.scroll_to.set(Some(top));
        if !disk::same_text(&self.text(), &version.text) {
            // A document gives all that is put into it its own line endings. One
            // with other endings needs a new document, whose history is empty.
            let document = self.scope.enter(|| Rc::new(TextDocument::new(self.scope, version.text.clone())));
            self.document.set(document.clone());
            self.follow_edits();
            editor.update_doc(document, None);
            self.revision.update(|revision| *revision += 1);
        }
        self.settle(version);
    }

    /// What Tab does, and Shift+Tab with `is_back`. A step is a tab or some spaces, as the file has it. Floem would
    /// always take four spaces, and the line below the selected ones too.
    fn indent(&self, editor: &Editor, is_back: bool) {
        let CursorMode::Insert(selection) = editor.cursor.get_untracked().mode else { return };
        let text = self.text();
        // One space is what the lines of a comment begin with, and more than four are several steps.
        let step = auto_detect_indent_style(&text)
            .filter(|style| matches!(style, IndentStyle::Tabs | IndentStyle::Spaces(2..=4)));
        let step = step.unwrap_or(IndentStyle::DEFAULT_INDENT).as_str();
        let start_of = |offset| text.offset_of_line(text.line_of_offset(offset));
        if let Some(caret) = selection.current_caret().filter(|_| !is_back) {
            return self.document().receive_char(editor, &step[(caret - start_of(caret)) % step.len()..]);
        }
        let mut lines = BTreeSet::new();
        for region in selection.regions() {
            let (first, last) = (text.line_of_offset(region.min()), text.line_of_offset(region.max()));
            // A selection that ends where a line begins has nothing of it.
            let is_over = last > first && text.offset_of_line(last) == region.max();
            lines.extend(first..=last - usize::from(is_over));
        }
        // Where something goes away, how much, and what comes there.
        let mut edits = Vec::new();
        let is_typed = selection.is_caret() && !is_back;
        if is_typed {
            let column = |caret| (caret - start_of(caret)) % step.len();
            edits.extend(selection.regions().iter().map(|caret| (caret.start, 0, &step[column(caret.start)..])));
        }
        for line in lines.into_iter().filter(|_| !is_typed) {
            let start = text.offset_of_line(line);
            let line = text.slice_to_cow(start..text.offset_of_line(line + 1));
            let there = line.len() - line.trim_start_matches(&step[..1]).len();
            let over = there % step.len();
            match is_back {
                true if there > 0 => edits.push((start, if over > 0 { over } else { step.len() }, "")),
                false if !line.trim().is_empty() => edits.push((start, 0, &step[over..])),
                _ => {}
            }
        }
        if edits.is_empty() {
            return;
        }
        let moved = |offset: usize| {
            let before = edits.iter().take_while(|(at, ..)| *at < offset || is_typed && *at == offset);
            let (gone, new) = before
                .fold((0, 0), |(gone, new), (at, less, more)| (gone + less.min(&(offset - at)), new + more.len()));
            offset - gone + new
        };
        let mut after = Selection::new();
        for region in selection.regions() {
            after.add_region(SelRegion::new(moved(region.start), moved(region.end), region.affinity, None));
        }
        end_undo_step(editor, &self.document());
        let places =
            edits.iter().map(|(at, gone, new)| (Selection::region(*at, at + gone, CursorAffinity::Backward), *new));
        self.document().edit(&mut places.collect::<Vec<_>>().into_iter(), EditType::Indent);
        editor.cursor.set(Cursor::new(CursorMode::Insert(after), None, None));
    }

    pub fn select(&self, start: usize, end: usize) {
        if let Some(editor) = self.editor() {
            let selection = Selection::region(start, end, CursorAffinity::Backward);
            editor.cursor.set(Cursor::new(CursorMode::Insert(selection), None, None));
        }
    }

    /// Select a match, or go to its line if the text is a different one by now.
    pub fn go_to(&self, place: &Place) {
        let (text, end) = (self.text(), place.start + place.wanted.len());
        let is_there = end <= text.len()
            && text.is_codepoint_boundary(place.start)
            && text.is_codepoint_boundary(end)
            && text.slice_to_cow(place.start..end).eq_ignore_ascii_case(&place.wanted);
        if is_there {
            return self.select(place.start, end);
        }
        let last = text.line_of_offset(text.len());
        let start = text.offset_of_line((place.line - 1).min(last));
        self.select(start, start);
    }

    /// What is selected, if that is part of a line and short enough to look for.
    pub fn selected_words(&self) -> Option<String> {
        let (start, end) = self.selected().filter(|(start, end)| start < end && end - start < 200)?;
        let selected = self.text().slice_to_cow(start..end).into_owned();
        (!selected.contains('\n')).then_some(selected)
    }

    /// The selection from its start to its end, followed as it changes.
    pub fn selected(&self) -> Option<(usize, usize)> {
        let cursor = self.editor()?.cursor.try_get()?;
        let CursorMode::Insert(selection) = &cursor.mode else { return None };
        selection.last_inserted().map(|region| (region.min(), region.max()))
    }
}

/// The one stretch of `old` that differs from `new`, and what `new` has there.
fn difference<'a>(old: &str, new: &'a str) -> (usize, usize, &'a str) {
    let shorter = old.len().min(new.len());
    let mut start = old.bytes().zip(new.bytes()).take_while(|(one, other)| one == other).count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let same = old.bytes().rev().zip(new.bytes().rev()).take_while(|(one, other)| one == other).count();
    let mut after = same.min(shorter - start);
    while !old.is_char_boundary(old.len() - after) || !new.is_char_boundary(new.len() - after) {
        after -= 1;
    }
    (start, old.len() - after, &new[start..new.len() - after])
}

/// Floem joins everything typed into one step until another kind of edit comes.
/// Leaving the insert mode of a modal editor ends the step. Done to a copy of
/// the cursor it does nothing else.
fn end_undo_step(editor: &Editor, document: &TextDocument) {
    let mut cursor = editor.cursor.get_untracked();
    cursor.mode = CursorMode::Insert(Selection::caret(cursor.offset(), CursorAffinity::Forward));
    document.do_edit(editor, &mut cursor, &EditCommand::NormalMode, true, &mut Register::default(), false);
}

fn caret_of(editor: &Editor) -> usize {
    editor.cursor.with_untracked(|cursor| cursor.offset())
}

/// The keys of an editor are known by small letters. Shift and Caps Lock make them large.
pub fn in_small_letters(pressed: &KeypressKey) -> KeypressKey {
    let mut pressed = pressed.clone();
    if let Key::Character(letter) = &mut pressed.key
        && pressed.modifiers.ctrl()
    {
        *letter = letter.to_lowercase();
    }
    pressed
}

/// How high a line of code is.
pub const LINE: f64 = 20.0;

/// How code is written.
pub fn code() -> SimpleStyling {
    let mut styling = SimpleStyling::builder();
    styling.font_family(FamilyOwned::parse_list(theme::CODE).collect()).font_size(13).line_height(LINE as f32 / 13.0);
    styling.build()
}

pub fn colored(app: App, style: EditorCustomStyle) -> EditorCustomStyle {
    let c = app.colors();
    style
        .current_line_color(c.current_line)
        .cursor_color(c.text)
        .selection_color(c.selection)
        .preedit_underline_color(c.text)
}

/// Floem lets the caret of every editor blink, and each time the whole window is drawn. It is only seen in the one that
/// has the keyboard, so the others are kept from it.
pub fn blink_with_keyboard(text: TextEditor) -> impl IntoView {
    let (editor, caret) = (text.editor(), text.editor().cursor_info.clone());
    let (timer, has_keyboard) = (caret.blink_timer, editor.cx.get().create_rw_signal(false));
    editor.cx.get().enter(|| {
        Effect::new(move |_| {
            if timer.get().is_some() && !has_keyboard.get() {
                timer.set(None);
            }
        });
    });
    text.on_event_cont(listener::FocusGained, move |_, _| {
        has_keyboard.set(true);
        caret.reset();
    })
    .on_event_cont(listener::FocusLost, move |_, _| has_keyboard.set(false))
}

pub fn view(app: App, file: &Rc<OpenFile>) -> impl IntoView + use<> {
    let (keys, typed) = (KeypressMap::default(), file.clone());
    let editor = TextEditor::with_key_handler("", move |editor, pressed: &KeypressKey| {
        // This is asked before the key does anything.
        let (caret, at) = typed.last_edit.get();
        let now = editor.get_untracked();
        if caret_of(&now) != caret || at.elapsed() > PAUSE {
            end_undo_step(&now, &typed.document());
        }
        if pressed.key == Key::Named(NamedKey::Tab) && (pressed.modifiers - Modifiers::SHIFT).is_empty() {
            typed.indent(&now, pressed.modifiers.shift());
            return CommandExecuted::Yes;
        }
        keys.handle_keypress(editor, &in_small_letters(pressed))
    });
    let editor = editor.use_doc(file.document()).styling(code()).editor_style(move |s| {
        let c = app.colors();
        colored(app, s)
            .gutter_accent_color(c.text)
            .gutter_dim_color(c.subtle)
            .gutter_left_padding(12.0)
            .gutter_right_padding(16.0)
            .gutter_current_color(c.current_line)
            .wrap_method(WrapMethod::None)
            .scroll_beyond_last_line(true)
            .smart_tab(true)
    });
    file.editor.replace(Some(editor.editor().clone()));
    editor.editor().cx.get().enter(|| file.hold_scroll(editor.editor()));
    let (id, focused, path) = (file.id, editor.editor().editor_view_id, file.path);
    blink_with_keyboard(editor)
        .on_event_cont(listener::FocusGained, move |_, _| {
            if let Some(view) = focused.get_untracked() {
                app.has_keyboard(id, view);
            }
        })
        // The line numbers belong to it as well.
        .on_event_cont(listener::PointerDown, move |_, _| {
            if let Some(view) = focused.get_untracked() {
                view.request_focus();
            }
        })
        .semantics(move |node| node.set_label(disk::name(&path.get())))
        .style(move |s| s.size_full().color(app.colors().text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_difference_is_the_smallest_stretch_of_whole_characters() {
        assert_eq!(difference("one two three", "one 2 three"), (4, 7, "2"));
        assert_eq!(difference("aaa", "aa"), (2, 3, ""));
        assert_eq!(difference("aa", "aaa"), (2, 2, "a"));
        assert_eq!(difference("same", "same"), (4, 4, ""));
        assert_eq!(difference("", "new"), (0, 0, "new"));
        // These differ in their last and in their first byte.
        assert_eq!(difference("xéy", "xèy"), (1, 3, "è"));
        assert_eq!(difference("x\u{e9}y", "x\u{129}y"), (1, 3, "\u{129}"));
    }
}
