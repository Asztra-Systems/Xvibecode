//! Finding text in the file in front.

use std::rc::Rc;

use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::prelude::*;
use floem::views::editor::core::xi_rope::Rope;

use crate::app::{App, background};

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
        .style(|s| s.width(240.0).padding_vert(2.0));
    let button = |label: &'static str, name: &'static str| {
        Button::new().children(label).accessible_label(name).style(|s| s.padding_vert(2.0).padding_horiz(8.0))
    };
    Stack::horizontal()
        .children((
            input,
            Label::new(move || find.status(app)).style(|s| s.min_width(90.0)),
            button("↑", "Previous match").on_click(move |_| find.step(app, false)),
            button("↓", "Next match").on_click(move |_| find.step(app, true)),
            button("×", "Close find").on_click(move |_| find.close(app)),
        ))
        .style(move |s| {
            s.width_full()
                .flex_shrink(0.0)
                .gap(6.0)
                .padding(5.0)
                .items_center()
                .border_bottom(1.0)
                .with_theme(|s, t| s.background(t.bg_elevated()).border_color(t.border()))
                .apply_if(!find.is_open.get() || app.active.get().is_none(), |s| s.hide())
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
