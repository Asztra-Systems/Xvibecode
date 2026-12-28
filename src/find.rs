//! Finding text in a file. Each has its own bar, which goes where the file goes.

use std::rc::{Rc, Weak};

use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::prelude::*;
use floem::views::editor::core::xi_rope::Rope;

use crate::app::{App, background};
use crate::editor::OpenFile;
use crate::theme::{self, icon_button, icons};

/// Nobody goes through more matches than this one by one.
const MOST: usize = 9_999;

pub struct Find {
    file: Weak<OpenFile>,
    scope: Scope,
    pub is_open: RwSignal<bool>,
    query: RwSignal<String>,
    /// Where the matches start.
    found: RwSignal<Rc<Vec<usize>>>,
    /// The last search. The answer to an earlier one is dropped.
    turn: RwSignal<u64>,
    input: RwSignal<Option<floem::ViewId>>,
}

impl Find {
    /// It ends with `scope`, which is that of the file.
    pub fn new(scope: Scope, file: Weak<OpenFile>) -> Self {
        Self {
            file,
            scope,
            is_open: scope.create_rw_signal(false),
            query: scope.create_rw_signal(String::new()),
            found: scope.create_rw_signal(Rc::default()),
            turn: scope.create_rw_signal(0),
            input: scope.create_rw_signal(None),
        }
    }

    /// Search again when the query or the text changes, as long as it is open.
    fn follow(&self, file: &Rc<OpenFile>) {
        let weak = Rc::downgrade(file);
        let search = move |before: Option<String>| {
            let Some(file) = weak.upgrade().filter(|file| file.find.is_open.get()) else { return String::new() };
            let find = &file.find;
            let query = find.query.get();
            file.revision.track();
            find.turn.update(|turn| *turn += 1);
            let turn = find.turn.get_untracked();
            if query.is_empty() {
                find.found.set(Rc::default());
                return query;
            }
            let is_typed = before.is_some_and(|before| before != query);
            let (text, wanted, weak) = (file.text(), query.clone(), weak.clone());
            background(
                find.scope,
                move || matches(&text, &wanted),
                move |found| {
                    let Some(file) = weak.upgrade().filter(|file| file.find.turn.get_untracked() == turn) else {
                        return;
                    };
                    file.find.found.set(Rc::new(found));
                    if is_typed {
                        file.find.go(|found, (start, _)| found.partition_point(|at| *at < start));
                    }
                },
            );
            query
        };
        Effect::new(search);
    }

    /// Open the bar with what is selected, if that is part of a line.
    pub fn open(&self, app: App) {
        let Some(file) = self.file.upgrade() else { return };
        let text = file.text();
        // Otherwise with what was looked for last, here or in another file.
        self.query.set(app.wanted.get_untracked());
        if let Some((start, end)) = file.selected().filter(|(start, end)| start < end && end - start < 200) {
            let selected = text.slice_to_cow(start..end);
            if !selected.contains('\n') {
                self.query.set(selected.into_owned());
            }
        }
        self.is_open.set(true);
        let input = self.input;
        Timer::next_frame(move || {
            if let Some(input) = input.get_untracked() {
                input.request_focus();
            }
        });
    }

    fn close(&self, app: App) {
        app.wanted.set(self.query.get_untracked());
        self.is_open.set(false);
        if let Some(file) = self.file.upgrade() {
            file.focus();
        }
    }

    fn step(&self, forward: bool) {
        if forward {
            self.go(|found, (_, end)| found.partition_point(|at| *at < end));
        } else {
            self.go(|found, (start, _)| found.partition_point(|at| *at < start) + found.len() - 1);
        }
    }

    /// Select the match that `pick` chooses by what is selected now. The first
    /// follows the last.
    fn go(&self, pick: impl FnOnce(&[usize], (usize, usize)) -> usize) {
        let (Some(file), found) = (self.file.upgrade(), self.found.get_untracked()) else { return };
        if !found.is_empty() {
            let start = found[pick(&found, file.selected().unwrap_or_default()) % found.len()];
            file.select(start, start + self.query.with_untracked(String::len));
        }
    }

    fn status(&self) -> String {
        let found = self.found.get();
        if found.is_empty() {
            return if self.query.with(String::is_empty) { String::new() } else { "No matches".into() };
        }
        let more = if found.len() == MOST { "+" } else { "" };
        let selected = self.file.upgrade().and_then(|file| file.selected());
        match selected.and_then(|(start, _)| found.binary_search(&start).ok()) {
            Some(at) => format!("{} of {}{more}", at + 1, found.len()),
            None => format!("{}{more} matches", found.len()),
        }
    }
}

/// Where `wanted` starts in the text. The case of ASCII letters makes no
/// difference.
fn matches(text: &Rope, wanted: &str) -> Vec<usize> {
    let (text, wanted) = (String::from(text), wanted.as_bytes());
    let (text, mut at, mut found) = (text.as_bytes(), 0, Vec::new());
    while at + wanted.len() <= text.len() && found.len() < MOST {
        if text[at..at + wanted.len()].eq_ignore_ascii_case(wanted) {
            found.push(at);
            at += wanted.len();
        } else {
            at += 1;
        }
    }
    found
}

/// Only there while it is open.
pub fn view(app: App, file: &Rc<OpenFile>) -> impl IntoView + use<> {
    file.find.follow(file);
    let (is_open, file) = (file.find.is_open, file.clone());
    Stack::new()
        .children(move || is_open.get().then(|| bar(app, file.clone())).into_iter().collect::<Vec<_>>())
        .style(|s| s.width_full().flex_shrink(0.0))
}

fn bar(app: App, file: Rc<OpenFile>) -> impl IntoView {
    let id = file.id;
    let input = TextInput::new(file.find.query).placeholder("Find");
    let view = input.view_id();
    file.find.input.set(Some(view));
    let on = || file.clone();
    let (pressed_in, told, up, down, closed) = (on(), on(), on(), on(), on());
    let input = input
        .on_event_cont(listener::FocusGained, move |_, _| app.has_keyboard(id, view))
        .on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, pressed| {
                match pressed.event.key {
                    Key::Named(NamedKey::Enter) => pressed_in.find.step(!pressed.event.modifiers.shift()),
                    Key::Named(NamedKey::Escape) => pressed_in.find.close(app),
                    _ => return EventPropagation::Continue,
                }
                EventPropagation::Stop
            },
        )
        .accessible_label("Find")
        .style(move |s| s.apply(theme::input(app.colors())).width(240.0).flex_shrink(1.0).min_width(60.0));
    Stack::horizontal()
        .children((
            input,
            Label::new(move || told.find.status())
                .style(move |s| s.apply(theme::shortened()).flex_grow(1.0).padding_left(6.0).color(app.colors().muted)),
            icon_button(app, || icons::UP, || "Previous match (Shift+Enter)", move || up.find.step(false)),
            icon_button(app, || icons::DOWN, || "Next match (Enter)", move || down.find.step(true)),
            icon_button(app, || icons::CLOSE, || "Close (Esc)", move || closed.find.close(app)),
        ))
        .style(move |s| {
            s.width_full()
                .height(theme::STRIP)
                .gap(4.0)
                .padding_left(12.0)
                .padding_right(6.0)
                .items_center()
                .border_bottom(1.0)
                .border_color(app.colors().rule)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_do_not_overlap_and_keep_their_place_in_bytes() {
        let found = |text: &str, wanted: &str| matches(&Rope::from(text), wanted);
        assert_eq!(found("aaaa", "aa"), [0, 2]);
        assert_eq!(found("é Main main MAIN", "main"), [3, 8, 13]);
        assert_eq!(found("Ä ä", "ä"), [3]);
        assert_eq!(found("ab", "abc"), [0; 0]);
        assert_eq!(found(&"x".repeat(MOST + 5), "x").len(), MOST);
    }
}
