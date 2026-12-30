//! What every text that can be written in needs.

use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use floem::prelude::*;
use floem::views::editor::Editor;
use floem::views::editor::actions::CommonAction;
use floem::views::editor::core::command::EditCommand;
use floem::views::editor::core::cursor::{CursorAffinity, CursorMode};
use floem::views::editor::core::register::Register;
use floem::views::editor::core::selection::Selection;
use floem::views::editor::text_document::TextDocument;

/// What is typed after such a rest is undone by itself.
const REST: Duration = Duration::from_secs(1);

/// Floem lets the caret of every editor blink, and each time the whole window is drawn. It is only seen in the one that
/// has the keyboard, so the others are kept from it.
pub fn blink_with_keyboard(text: TextEditor) -> TextEditor {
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

/// Make what is typed in one place, without a rest, one step to undo. Floem joins everything typed until some other kind
/// of edit comes, wherever it was typed. A document that the editor gets later is followed too.
pub fn undo_by_place(editor: &Editor) {
    let (within, editor) = (editor.cx.get(), editor.clone());
    let seen = Cell::new(None);
    within.enter(|| {
        Effect::new(move |_| {
            let revision = editor.doc_track().cache_rev();
            let (caret, count) = (editor.cursor.with(|cursor| cursor.offset()), revision.get());
            let Some(before) = seen.replace(Some((caret, count))) else { return };
            if count != before.1 {
                let editor = editor.clone();
                Timer::after(REST, move || {
                    let is_there = editor.viewport.try_get_untracked().is_some();
                    if is_there && revision.try_get_untracked() == Some(count) {
                        end_undo_step(&editor);
                    }
                });
            } else if caret != before.0 {
                Effect::untrack(|| end_undo_step(&editor));
            }
        });
    });
}

/// What is typed from now on is undone by itself. Leaving the insert mode of a modal editor is what ends a step in Floem.
/// Done to a copy of the caret it does nothing else.
pub fn end_undo_step(editor: &Editor) {
    let document: Rc<dyn Any> = editor.doc();
    let Ok(document) = document.downcast::<TextDocument>() else { return };
    let mut caret = editor.cursor.get_untracked();
    caret.mode = CursorMode::Insert(Selection::caret(caret.offset(), CursorAffinity::Forward));
    document.do_edit(editor, &mut caret, &EditCommand::NormalMode, true, &mut Register::default(), false);
}

#[cfg(test)]
mod tests {
    use floem::ui_events::keyboard::Modifiers;
    use floem::views::editor::command::Command;
    use floem::views::editor::core::command::MoveCommand;

    use super::*;

    #[test]
    fn one_undo_takes_back_what_was_typed_in_one_place() {
        Scope::new().enter(|| {
            let document = |text: &str| Rc::new(TextDocument::new(Scope::current(), text));
            let editor = TextEditor::new("").use_doc(document("something else")).editor().clone();
            editor.viewport.set(floem::kurbo::Rect::new(0.0, 0.0, 500.0, 200.0));
            undo_by_place(&editor);
            let run = |command: Command| {
                editor.doc().run_command(&editor, &command, None, Modifiers::default());
            };
            let text = || editor.doc().text().to_string();
            // Twice, as the text of an editor can become another one.
            for _ in 0..2 {
                editor.update_doc(document("one\ntwo"), None);
                run(Command::Move(MoveCommand::DocumentStart));
                editor.receive_char("a");
                editor.receive_char("b");
                run(Command::Move(MoveCommand::Down));
                editor.receive_char("c");
                assert_eq!(text(), "abone\ntwco");
                run(Command::Edit(EditCommand::Undo));
                assert_eq!(text(), "abone\ntwo");
                run(Command::Edit(EditCommand::Undo));
                assert_eq!(text(), "one\ntwo");
                run(Command::Edit(EditCommand::Redo));
                run(Command::Edit(EditCommand::Redo));
                assert_eq!(text(), "abone\ntwco");
            }
        });
    }
}
