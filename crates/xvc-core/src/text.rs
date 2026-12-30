//! What every text that can be written in needs.

use floem::prelude::*;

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
