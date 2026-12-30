//! What is open, as numbers in groups: where each tab is, which one is in use and which one is
//! held with the pointer.

use std::collections::HashMap;
use std::time::Duration;

use floem::ViewId;
use floem::kurbo::{Point, Rect, Size};
use floem::prelude::*;
use floem::reactive::Trigger;

use crate::layout::{GroupKey, Key, Layout, Places, Rules, Side, Target};
use crate::look::STRIP;

/// Stands for something that has no tab yet.
const NO_TAB: Key = Key::MAX;
/// How wide the line is between two tabs that something goes to.
pub(crate) const LINE: f64 = 2.0;
/// How long the tabs at the pointer are looked at before the next ones come into view.
const PAUSE: Duration = Duration::from_millis(120);

/// A step that a tab can take from where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// Into a new group on this side of its own one.
    Split(Side),
    /// Into the next group on this side.
    Into(Side),
    /// To the bottom, and from there to the others.
    Down,
    Up,
    /// One place along its row.
    Before,
    After,
}

/// A tab that is held.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Held {
    pub tab: Key,
    /// The pointer, in the window.
    pub at: Point,
    /// Where a drop would put it, and what shows that in the window.
    pub aim: Option<(Target, Rect)>,
}

/// Where the tabs of a window are. All of it is signals, so it is handed around by copying.
#[derive(Clone, Copy)]
pub struct Dock {
    /// The groups and what is in them, to look at.
    pub layout: RwSignal<Layout>,
    /// Where everything goes in the work area.
    pub places: Memo<Places>,
    /// The tab that is in use.
    pub current: Memo<Option<Key>>,
    /// The view of the work area.
    pub work: RwSignal<Option<ViewId>>,
    pub(crate) area: RwSignal<Size>,
    /// The row of tabs of each group.
    pub(crate) rows: RwSignal<HashMap<GroupKey, ViewId>>,
    pub(crate) held: RwSignal<Option<Held>>,
    /// A tab that stays where it is, or a divider, was let go of.
    pub(crate) let_go: Trigger,
}

impl Dock {
    pub fn new(scope: Scope, rules: Rules) -> Self {
        let (layout, area) = (scope.create_rw_signal(Layout::new(rules)), scope.create_rw_signal(Size::ZERO));
        Self {
            layout,
            places: scope.create_memo(move |_| layout.with(|layout| layout.places(area.get()))),
            current: scope.create_memo(move |_| layout.with(|layout| layout.in_use().front)),
            work: scope.create_rw_signal(None),
            area,
            rows: scope.create_rw_signal(HashMap::new()),
            held: scope.create_rw_signal(None),
            let_go: scope.create_trigger(),
        }
    }

    /// Give a new tab a place. If it cannot be there, as that group is gone by now, it goes to
    /// the bottom or else to the others. Without `in_front`, all that is shown stays, a bottom that
    /// is hidden stays so, and no group counts as used for it.
    pub fn add(self, tab: Key, to: Target, in_front: bool) {
        self.layout.update(|layout| {
            let put = if in_front { Layout::put } else { Layout::put_behind };
            put(layout, tab, to);
            if layout.group_of(tab).is_none() {
                put(layout, tab, layout.at_bottom());
            }
        });
    }

    /// Move a tab, and bring it to the front there. It stays if it cannot be there. One that closed meanwhile does not
    /// come back.
    pub fn put(self, tab: Key, to: Target) {
        if self.layout.with_untracked(|layout| layout.group_of(tab).is_some()) {
            self.layout.update(|layout| layout.put(tab, to));
        }
    }

    /// Have a new tab where an old one was, also in the order in which they were used.
    pub fn swap(self, old: Key, new: Key) {
        self.layout.update(|layout| layout.swap(old, new));
    }

    /// Bring a tab to the front of its group, which is in use from now on.
    pub fn show(self, tab: Key) {
        self.layout.update(|layout| layout.show(tab));
    }

    /// Bring a tab to the front of its group. It does not count as used, and the group in use stays that.
    pub fn uncover(self, tab: Key) {
        self.layout.update(|layout| layout.uncover(tab));
    }

    /// Take these away. In each group, the one next to it comes to the front.
    pub fn remove(self, tabs: &[Key]) {
        self.layout.update(|layout| layout.remove(tabs));
    }

    /// Hide the groups at the bottom, until one of their tabs is shown.
    pub fn hide_bottom(self) {
        self.layout.update(|layout| layout.show_bottom(false));
    }

    /// One group above and one at the bottom, for the tabs that belong there.
    pub fn reset(self, belongs_to_bottom: impl Fn(Key) -> bool) {
        self.layout.update(|layout| layout.reset(belongs_to_bottom));
    }

    /// Everywhere that a tab can go from where it is.
    pub fn moves(self, tab: Key) -> Vec<(Move, Target)> {
        let (places, size) = (self.places.get_untracked(), self.area.get_untracked());
        self.layout.with_untracked(|layout| {
            let Some(group) = layout.group_of(tab) else { return Vec::new() };
            let key = group.key;
            let splits = Side::ALL.map(|side| (Move::Split(side), Target::Beside(key, side)));
            let next = |side| Some((Move::Into(side), Target::In(places.next_to(key, side)?, usize::MAX)));
            let across = if layout.is_at_bottom(key) {
                Some((Move::Up, Target::In(layout.main_in_use().key, usize::MAX)))
            } else {
                layout.rules().has_bottom.then(|| (Move::Down, layout.at_bottom()))
            };
            let at = group.tabs.iter().position(|other| *other == tab).expect("just found");
            let before = (at > 0).then(|| (Move::Before, Target::In(key, at - 1)));
            let after = (at + 1 < group.tabs.len()).then(|| (Move::After, Target::In(key, at + 2)));
            let has_room = |(_, target): &(Move, Target)| layout.preview(tab, *target, size).is_some();
            let splits = splits.into_iter().filter(has_room);
            splits.chain(Side::ALL.into_iter().filter_map(next)).chain(across).chain(before).chain(after).collect()
        })
    }

    /// The tab after the one in use, or before it, in the same group.
    pub fn next(self, forward: bool) -> Option<Key> {
        self.layout.with_untracked(|layout| {
            let group = layout.in_use();
            let at = group.tabs.iter().position(|tab| Some(*tab) == group.front)?;
            let step = if forward { 1 } else { group.tabs.len() - 1 };
            Some(group.tabs[(at + step) % group.tabs.len()])
        })
    }

    /// The tab in front of the next group on this side of the one in use.
    pub fn beside(self, side: Side) -> Option<Key> {
        let places = self.places.get_untracked();
        self.layout.with_untracked(|layout| layout.group(places.next_to(layout.in_use().key, side)?)?.front)
    }

    /// Of the tabs that can be seen, the one that is meant and was used last.
    pub fn last_seen(self, which: impl Fn(Key) -> bool) -> Option<Key> {
        self.layout.with(|layout| {
            let shown = layout.in_front();
            let meant = |tab: Option<Key>| tab.filter(|tab| shown.contains(tab) && which(*tab));
            layout.used_last(|group| meant(group.front).is_some())?.front
        })
    }

    /// All of it as text, with the names that these tabs can be found by. One without a name is
    /// left out.
    pub fn write(self, name: impl Fn(Key) -> Option<String>) -> String {
        self.layout.with_untracked(|layout| layout.write(name))
    }

    /// The names in such a text, or nothing if it cannot be read.
    pub fn names(self, text: &str) -> Option<Vec<String>> {
        let mut names = Vec::new();
        self.layout.get_untracked().read(text, |name| {
            names.push(name.into());
            None
        })?;
        Some(names)
    }

    /// Arrange everything as it was written down. `key` finds a tab by its name, or makes it, and
    /// all of them are found before anything changes. What it does not find is left out, and a tab
    /// that is not in the text has no place any more. Whether the text could be read. If not,
    /// everything stays.
    pub fn read(self, text: &str, key: impl FnMut(&str) -> Option<Key>) -> bool {
        let layout = self.layout.get_untracked().read(text, key);
        let is_read = layout.is_some();
        if let Some(layout) = layout {
            self.layout.set(layout);
        }
        is_read
    }

    /// The view of a tab in its row.
    pub fn tab_view(self, tab: Key) -> Option<ViewId> {
        let (group, at) = self.layout.with_untracked(|layout| {
            let group = layout.group_of(tab)?;
            Some((group.key, group.tabs.iter().position(|other| *other == tab)?))
        })?;
        self.rows.with_untracked(|rows| rows.get(&group)?.children().get(at).copied())
    }

    // A tab that is held

    /// The tab that is held, if one is.
    pub fn held(self) -> Option<Key> {
        self.held.with(|held| held.map(|held| held.tab))
    }

    /// It is held at this point of the window.
    pub(crate) fn hold(self, tab: Key, at: Point) {
        let before = self.held.get_untracked().and_then(|held| held.aim);
        let aim = self.aim(Some(tab), at);
        self.held.set(Some(Held { tab, at, aim }));
        let target = aim.map(|(target, _)| target);
        if matches!(target, Some(Target::In(_, index)) if index != usize::MAX)
            && target != before.map(|(target, _)| target)
        {
            // Other tabs can be at the pointer by then.
            Timer::after(PAUSE, move || {
                if let Some(now) = self.held.try_get_untracked().flatten() {
                    self.hold(now.tab, now.at);
                }
            });
        }
    }

    /// Let go of a tab and leave it where it is. The keyboard goes back. Whether one was held.
    pub fn cancel(self) -> bool {
        let is_held = self.held.with_untracked(Option::is_some);
        if is_held {
            self.held.set(None);
            self.let_go.notify();
        }
        is_held
    }

    /// Where a tab goes that is dropped at this point of the window, and what shows that there.
    /// Without a tab this is about something that has none yet. If there are more tabs than fit,
    /// those at the point come into view, so asking again leads on to the next ones.
    pub fn aim(self, tab: Option<Key>, at: Point) -> Option<(Target, Rect)> {
        let origin = self.work.get_untracked()?.visual_rect_no_clip().origin().to_vec2();
        let (tab, size) = (tab.unwrap_or(NO_TAB), self.area.get_untracked());
        let row = |group: GroupKey| -> Vec<ViewId> {
            self.rows.with_untracked(|rows| rows.get(&group).map(ViewId::children)).unwrap_or_default()
        };
        let tabs = |group| row(group).iter().map(|tab| tab.visual_rect_no_clip() - origin).collect::<Vec<_>>();
        let (target, place) = self.layout.with_untracked(|layout| {
            let target = layout.target(tab, at - origin, size, tabs)?;
            let place = match target {
                Target::In(group, index) if index != usize::MAX => {
                    let (row, tabs) = (layout.places(size).group(group)?, tabs(group));
                    let after = tabs.last().map_or(row.x0, |tab| tab.x1);
                    let x = tabs.get(index).map_or(after, |tab| tab.x0).clamp(row.x0 + 6.0, row.x1 - 6.0);
                    Rect::new(x - LINE / 2.0, row.y0 + 6.0, x + LINE / 2.0, row.y0 + STRIP - 6.0)
                }
                _ => layout.preview(tab, target, size)?,
            };
            Some((target, place + origin))
        })?;
        if let Target::In(group, index) = target
            && index != usize::MAX
        {
            let row = row(group);
            [index.saturating_sub(1), index].iter().filter_map(|at| row.get(*at)).for_each(|tab| tab.scroll_to(None));
        }
        Some((target, place))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: Rules = Rules { least: Size::new(180.0, 120.0), has_bottom: true, may_split: true };

    #[test]
    fn what_is_opened_behind_the_others_changes_nothing_that_is_shown() {
        let dock = Dock::new(Scope::new(), RULES);
        let main = Target::In(dock.layout.with_untracked(|layout| layout.in_use().key), usize::MAX);
        dock.add(1, main, true);
        dock.add(2, Target::Around(Side::Below), true);
        dock.add(3, main, false);
        assert_eq!(dock.layout.with_untracked(Layout::in_front), [1, 2]);
        assert_eq!(dock.current.get_untracked(), Some(2));
        // Nor does a bottom that is hidden open for it.
        dock.show(1);
        dock.hide_bottom();
        dock.add(4, dock.layout.with_untracked(Layout::at_bottom), false);
        assert_eq!(dock.layout.with_untracked(Layout::in_front), [1]);
        assert_eq!(dock.current.get_untracked(), Some(1));
        dock.show(4);
        assert_eq!(dock.layout.with_untracked(Layout::in_front), [1, 4]);
    }

    #[test]
    fn what_is_opened_behind_the_others_does_not_count_as_used() {
        let dock = Dock::new(Scope::new(), RULES);
        let group = |tab| dock.layout.with_untracked(|layout| layout.group_of(tab).unwrap().key);
        dock.add(1, dock.layout.with_untracked(|layout| Target::In(layout.in_use().key, 0)), true);
        dock.add(2, Target::Beside(group(1), Side::Right), true);
        dock.add(3, Target::Beside(group(2), Side::Right), true);
        dock.show(1);
        let others = || dock.last_seen(|tab| tab != 1);
        assert_eq!(others(), Some(3));
        // Neither a new one nor one that only gets another place in its group.
        dock.add(4, Target::In(group(2), usize::MAX), false);
        assert_eq!((others(), dock.current.get_untracked()), (Some(3), Some(1)));
        dock.add(2, Target::In(group(2), usize::MAX), false);
        assert_eq!((others(), dock.current.get_untracked()), (Some(3), Some(1)));
        assert_eq!(dock.layout.with_untracked(Layout::in_front), [1, 2, 3]);
        // Nor does one that comes up there.
        dock.uncover(4);
        assert_eq!((others(), dock.current.get_untracked()), (Some(3), Some(1)));
        assert_eq!(dock.layout.with_untracked(Layout::in_front), [1, 4, 3]);
        dock.add(5, Target::In(group(1), usize::MAX), false);
        dock.uncover(5);
        assert_eq!(dock.current.get_untracked(), Some(5), "in the group in use it is the one in use");
    }

    #[test]
    fn a_tab_that_closed_meanwhile_does_not_come_back() {
        let dock = Dock::new(Scope::new(), RULES);
        let main = dock.layout.with_untracked(|layout| layout.in_use().key);
        dock.add(1, Target::In(main, 0), true);
        dock.add(2, Target::In(main, 1), true);
        dock.remove(&[2]);
        for to in [Target::In(main, 0), Target::Beside(main, Side::Right), Target::Around(Side::Below)] {
            dock.put(2, to);
            assert_eq!(dock.layout.with_untracked(Layout::tabs), [1]);
        }
    }
}
