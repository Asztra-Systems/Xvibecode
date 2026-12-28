//! Finding text in the file in front.

use std::rc::Rc;

use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::prelude::*;
use floem::views::editor::core::xi_rope::Rope;

use crate::app::{App, background};
use crate::theme::{self, icon_button, icons};

/// Nobody goes through more matches than this one by one.
const MOST: usize = 9_999;

#[derive(Clone, Copy)]
pub struct Find {
    pub is_open: RwSignal<bool>,
    query: RwSignal<String>,
    /// Where the matches start.
    found: RwSignal<Rc<Vec<usize>>>,
    /// The last search. The answer to an earlier one is dropped.
    turn: RwSignal<u64>,
    input: RwSignal<Option<floem::ViewId>>,
}

impl Find {
    pub fn new() -> Self {
        Self {
            is_open: RwSignal::new(false),
            query: RwSignal::new(String::new()),
            found: RwSignal::new(Rc::default()),
            turn: RwSignal::new(0),
            input: RwSignal::new(None),
        }
    }

    /// Search again when the query, the file or its text changes.
    pub fn follow(self, app: App) {
        Effect::new(move |before: Option<String>| {
            let query = self.query.get();
            let file = app.active_file();
            if let Some(file) = &file {
                file.revision.track();
            }
            self.turn.update(|turn| *turn += 1);
            let turn = self.turn.get_untracked();
            let Some(file) = file.filter(|_| self.is_open.get() && !query.is_empty()) else {
                self.found.set(Rc::default());
                return query;
            };
            let is_typed = before.is_some_and(|before| before != query);
            let (text, wanted) = (file.text(), query.clone());
            background(
                app.scope,
                move || matches(&text, &wanted),
                move |found| {
                    if self.turn.get_untracked() == turn {
                        self.found.set(Rc::new(found));
                        if is_typed {
                            self.go(app, |found, (start, _)| found.partition_point(|at| *at < start));
                        }
                    }
                },
            );
            query
        });
    }

    /// Open the bar with what is selected, if that is part of a line.
    pub fn open(self, app: App) {
        let Some(file) = app.active_file_untracked() else { return };
        let text = file.text();
        if let Some((start, end)) = file.selected().filter(|(start, end)| start < end && end - start < 200) {
            let selected = text.slice_to_cow(start..end);
            if !selected.contains('\n') {
                self.query.set(selected.into_owned());
            }
        }
        self.is_open.set(true);
        Timer::next_frame(move || {
            if let Some(input) = self.input.get_untracked() {
                input.request_focus();
            }
        });
    }

    pub fn close(self, app: App) {
        self.is_open.set(false);
        if let Some(file) = app.active_file_untracked() {
            file.focus();
        }
    }

    fn step(self, app: App, forward: bool) {
        if forward {
            self.go(app, |found, (_, end)| found.partition_point(|at| *at < end));
        } else {
            self.go(app, |found, (start, _)| found.partition_point(|at| *at < start) + found.len() - 1);
        }
    }

    /// Select the match that `pick` chooses by what is selected now. The first
    /// follows the last.
    fn go(self, app: App, pick: impl FnOnce(&[usize], (usize, usize)) -> usize) {
        let (Some(file), found) = (app.active_file_untracked(), self.found.get_untracked()) else { return };
        if !found.is_empty() {
            let start = found[pick(&found, file.selected().unwrap_or_default()) % found.len()];
            file.select(start, start + self.query.with_untracked(String::len));
        }
    }

    fn status(self, app: App) -> String {
        let found = self.found.get();
        if found.is_empty() {
            return if self.query.with(String::is_empty) { String::new() } else { "No matches".into() };
        }
        let more = if found.len() == MOST { "+" } else { "" };
        let selected = app.active_file().and_then(|file| file.selected());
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

pub fn view(app: App) -> impl IntoView {
    let find = app.find;
    let input = TextInput::new(find.query).placeholder("Find");
    let id = input.view_id();
    find.input.set(Some(id));
    let input = input
        .on_event_cont(listener::FocusGained, move |_, _| app.keyboard.set(Some(id)))
        .on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig { phases: Phases::CAPTURE_AND_TARGET },
            move |_, pressed| {
                match pressed.event.key {
                    Key::Named(NamedKey::Enter) => find.step(app, !pressed.event.modifiers.shift()),
                    Key::Named(NamedKey::Escape) => find.close(app),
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
            Label::new(move || find.status(app))
                .style(move |s| s.apply(theme::shortened()).flex_grow(1.0).padding_left(6.0).color(app.colors().muted)),
            icon_button(app, || icons::UP, || "Previous match (Shift+Enter)", move || find.step(app, false)),
            icon_button(app, || icons::DOWN, || "Next match (Enter)", move || find.step(app, true)),
            icon_button(app, || icons::CLOSE, || "Close (Esc)", move || find.close(app)),
        ))
        .style(move |s| {
            s.width_full()
                .height(theme::STRIP)
                .flex_shrink(0.0)
                .gap(4.0)
                .padding_left(12.0)
                .padding_right(6.0)
                .items_center()
                .border_bottom(1.0)
                .border_color(app.colors().rule)
                .apply_if(!find.is_open.get() || app.active_file().is_none(), |s| s.hide())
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
