//! How the work area is divided: splits, groups of tabs in them, and below all of it
//! the groups that can be hidden. A tab is only a number here. What it shows is
//! somewhere else, so a change of the layout can never do more than move it.

use floem::kurbo::{Point, Rect, Size};

use crate::look::{GAP, STRIP};

/// A tab. The program gives it a number that no other one gets later, as from
/// [`next_id`](crate::next_id).
pub type Key = u64;

/// A group of tabs, for as long as it has some.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd)]
pub struct GroupKey(u64);

/// What a program allows in its work area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules {
    /// The smallest group that is still of use.
    pub least: Size,
    /// Whether there can be groups below all others, which can be hidden.
    pub has_bottom: bool,
    /// Without this all tabs are in one group, so there is no bottom either.
    pub may_split: bool,
}

/// How high the groups at the bottom are until someone drags their divider.
const BOTTOM: f64 = 260.0;
/// How close to the border of everything a tab is dropped to go along all of it.
const BORDER: f64 = 12.0;
const BOTTOM_BORDER: f64 = 28.0;
/// How much of a group is an edge of it.
const EDGE: f64 = 0.25;
/// The divider above the bottom. Everything else counts from one.
const BOTTOM_DIVIDER: u64 = 0;
/// No window has room for more splits within each other.
const DEEPEST: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

impl Side {
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Above, Self::Below];

    fn is_beside(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    fn is_first(self) -> bool {
        matches!(self, Self::Left | Self::Above)
    }
}

/// Where a tab can go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Before the tab that has this place in the group, or at the end.
    In(GroupKey, usize),
    /// In a new group on this side of another one.
    Beside(GroupKey, Side),
    /// In a new group along one side of all of them. Below is the bottom.
    Around(Side),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub key: GroupKey,
    pub tabs: Vec<Key>,
    pub front: Option<Key>,
}

impl Group {
    fn new(key: GroupKey, tabs: Vec<Key>) -> Self {
        let front = tabs.first().copied();
        Self { key, tabs, front }
    }

    /// If the one in front goes, the one next to it takes its place.
    fn remove(&mut self, tab: Key) {
        let Some(at) = self.tabs.iter().position(|other| *other == tab) else { return };
        self.tabs.remove(at);
        if self.front == Some(tab) {
            self.front = self.tabs.get(at).or(self.tabs.last()).copied();
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Group(Group),
    Split(Box<Split>),
}

#[derive(Clone, Debug, PartialEq)]
struct Split {
    key: u64,
    is_row: bool,
    /// How much of the room the first part has.
    share: f64,
    parts: [Node; 2],
}

/// Where everything is, in the coordinates of the work area.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    pub groups: Vec<(GroupKey, Rect)>,
    pub(crate) dividers: Vec<Divider>,
}

impl Places {
    pub fn group(&self, key: GroupKey) -> Option<Rect> {
        self.groups.iter().find(|(other, _)| *other == key).map(|(_, place)| *place)
    }

    pub(crate) fn divider(&self, key: u64) -> Option<Divider> {
        self.dividers.iter().find(|divider| divider.key == key).copied()
    }

    /// The group that one gets to from this one in a direction.
    pub(crate) fn next_to(&self, key: GroupKey, side: Side) -> Option<GroupKey> {
        let from = self.group(key)?;
        // How far away it is, and how much of it is beside this one.
        let near = |to: Rect| {
            let (distance, shared) = match side {
                Side::Left => (from.x0 - to.x1, from.y1.min(to.y1) - from.y0.max(to.y0)),
                Side::Right => (to.x0 - from.x1, from.y1.min(to.y1) - from.y0.max(to.y0)),
                Side::Above => (from.y0 - to.y1, from.x1.min(to.x1) - from.x0.max(to.x0)),
                Side::Below => (to.y0 - from.y1, from.x1.min(to.x1) - from.x0.max(to.x0)),
            };
            (distance >= 0.0 && shared > 0.0).then_some((distance, -shared))
        };
        let all = self.groups.iter().filter_map(|(key, place)| Some((near(*place)?, *key)));
        all.min_by(|one, other| one.partial_cmp(other).expect("numbers")).map(|(_, key)| key)
    }
}

/// The gap between two parts, which can be dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Divider {
    pub key: u64,
    pub is_row: bool,
    pub place: Rect,
    /// Where the first part starts, how much room both have, and how much of it the
    /// first can have.
    start: f64,
    room: f64,
    range: (f64, f64),
}

/// Two parts and the gap between them. Each keeps what it needs, as long as there is
/// enough for both.
fn divide(key: u64, whole: Rect, is_row: bool, share: f64, least: [Size; 2]) -> ([Rect; 2], Divider) {
    let (start, length) = if is_row { (whole.x0, whole.width()) } else { (whole.y0, whole.height()) };
    let least = least.map(|least| if is_row { least.width } else { least.height });
    let room = (length - GAP).max(0.0);
    let range = if room >= least[0] + least[1] {
        (least[0], room - least[1])
    } else {
        let first = room * least[0] / (least[0] + least[1]);
        (first, first)
    };
    let first = (room * share).clamp(range.0, range.1).round();
    let part = |from: f64, to: f64| {
        let (from, to) = (start + from, start + to);
        if is_row { Rect { x0: from, x1: to, ..whole } } else { Rect { y0: from, y1: to, ..whole } }
    };
    let divider = Divider { key, is_row, place: part(first, first + GAP), start, room, range };
    ([part(0.0, first), part(first + GAP, room + GAP)], divider)
}

impl Node {
    fn groups<'a>(&'a self, all: &mut Vec<&'a Group>) {
        match self {
            Self::Group(group) => all.push(group),
            Self::Split(split) => split.parts.iter().for_each(|part| part.groups(all)),
        }
    }

    fn group_mut(&mut self, key: GroupKey) -> Option<&mut Self> {
        match self {
            Self::Group(group) => (group.key == key).then_some(self),
            Self::Split(split) => split.parts.iter_mut().find_map(|part| part.group_mut(key)),
        }
    }

    fn split_mut(&mut self, key: u64) -> Option<&mut Split> {
        let Self::Split(split) = self else { return None };
        if split.key == key {
            return Some(split);
        }
        split.parts.iter_mut().find_map(|part| part.split_mut(key))
    }

    /// The room it needs if a group needs `least`.
    fn least(&self, least: Size) -> Size {
        let Self::Split(split) = self else { return least };
        let [one, other] = [split.parts[0].least(least), split.parts[1].least(least)];
        if split.is_row {
            Size::new(one.width + GAP + other.width, one.height.max(other.height))
        } else {
            Size::new(one.width.max(other.width), one.height + GAP + other.height)
        }
    }

    fn place(&self, whole: Rect, least: Size, places: &mut Places) {
        match self {
            Self::Group(group) => places.groups.push((group.key, whole)),
            Self::Split(split) => {
                let both = [split.parts[0].least(least), split.parts[1].least(least)];
                let (parts, divider) = divide(split.key, whole, split.is_row, split.share, both);
                places.dividers.push(divider);
                split.parts.iter().zip(parts).for_each(|(part, place)| part.place(place, least, places));
            }
        }
    }

    /// Without the groups that have no tabs, and the splits that had them.
    fn without_empty(self) -> Option<Self> {
        match self {
            Self::Group(group) => (!group.tabs.is_empty()).then_some(Self::Group(group)),
            Self::Split(mut split) => match split.parts.map(Self::without_empty) {
                [Some(one), Some(other)] => {
                    split.parts = [one, other];
                    Some(Self::Split(split))
                }
                [one, other] => one.or(other),
            },
        }
    }

    /// Put a new group on one side of this.
    fn split(&mut self, key: u64, side: Side, share: f64, group: Group) {
        let old = std::mem::replace(self, Self::Group(Group::new(GroupKey(0), Vec::new())));
        let new = Self::Group(group);
        let (parts, share) = if side.is_first() { ([new, old], share) } else { ([old, new], 1.0 - share) };
        *self = Self::Split(Box::new(Split { key, is_row: side.is_beside(), share, parts }));
    }
}

fn a_share(text: &str) -> Option<f64> {
    text.parse().ok().filter(|share| (0.0..=1.0).contains(share))
}

/// The groups and their tabs. [`Dock`](crate::Dock) changes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    rules: Rules,
    /// There is always a group here, with or without tabs.
    main: Node,
    bottom: Option<Node>,
    is_bottom_shown: bool,
    /// How much of the height is above the bottom, once that was decided.
    share: Option<f64>,
    /// The groups, the one that was used last first.
    recent: Vec<GroupKey>,
    /// The last number that was given out.
    last: u64,
}

impl Layout {
    pub(crate) fn new(rules: Rules) -> Self {
        let rules = Rules { has_bottom: rules.has_bottom && rules.may_split, ..rules };
        let first = GroupKey(1);
        let main = Node::Group(Group::new(first, Vec::new()));
        Self { rules, main, bottom: None, is_bottom_shown: false, share: None, recent: vec![first], last: 1 }
    }

    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    fn next_group(&mut self) -> GroupKey {
        GroupKey(self.next())
    }

    // What there is

    pub fn groups(&self) -> Vec<&Group> {
        let mut all = Vec::new();
        self.main.groups(&mut all);
        self.bottom.iter().for_each(|bottom| bottom.groups(&mut all));
        all
    }

    pub fn group(&self, key: GroupKey) -> Option<&Group> {
        self.groups().into_iter().find(|group| group.key == key)
    }

    pub fn group_of(&self, tab: Key) -> Option<&Group> {
        self.groups().into_iter().find(|group| group.tabs.contains(&tab))
    }

    pub fn tabs(&self) -> Vec<Key> {
        self.groups().into_iter().flat_map(|group| group.tabs.iter().copied()).collect()
    }

    pub(crate) fn rules(&self) -> Rules {
        self.rules
    }

    pub fn has_bottom(&self) -> bool {
        self.bottom.is_some()
    }

    pub fn shows_bottom(&self) -> bool {
        self.is_bottom_shown && self.bottom.is_some()
    }

    pub fn is_at_bottom(&self, group: GroupKey) -> bool {
        let mut below = Vec::new();
        self.bottom.iter().for_each(|bottom| bottom.groups(&mut below));
        below.iter().any(|below| below.key == group)
    }

    fn is_shown(&self, group: GroupKey) -> bool {
        self.is_bottom_shown || !self.is_at_bottom(group)
    }

    /// The tabs that can be seen.
    pub fn in_front(&self) -> Vec<Key> {
        self.groups().into_iter().filter(|group| self.is_shown(group.key)).filter_map(|group| group.front).collect()
    }

    /// The last group that was used among those that are meant.
    pub fn used_last(&self, is_meant: impl Fn(&Group) -> bool) -> Option<&Group> {
        self.recent.iter().filter_map(|key| self.group(*key)).find(|group| is_meant(group))
    }

    /// The group that the work is in.
    pub fn in_use(&self) -> &Group {
        self.used_last(|group| self.is_shown(group.key)).expect("a group above the bottom")
    }

    /// Whether it can be seen while another group is the one in use.
    pub fn is_in_front_elsewhere(&self, tab: Key) -> bool {
        self.in_use().front != Some(tab) && self.in_front().contains(&tab)
    }

    pub fn main_in_use(&self) -> &Group {
        self.used_last(|group| !self.is_at_bottom(group.key)).expect("a group above the bottom")
    }

    /// The room that all groups need, with the gaps between them.
    pub fn least(&self) -> Size {
        let main = self.main.least(self.rules.least);
        match self.bottom.as_ref().filter(|_| self.is_bottom_shown) {
            Some(bottom) => {
                let below = bottom.least(self.rules.least);
                Size::new(main.width.max(below.width), main.height + GAP + below.height)
            }
            None => main,
        }
    }

    pub(crate) fn places(&self, size: Size) -> Places {
        let (whole, mut places) = (size.to_rect(), Places::default());
        let mut main = whole;
        if let Some(bottom) = self.bottom.as_ref().filter(|_| self.is_bottom_shown) {
            let room = (size.height - GAP).max(1.0);
            let share = self.share.unwrap_or((1.0 - BOTTOM / room).max(0.4));
            let least = [self.main.least(self.rules.least), bottom.least(self.rules.least)];
            let ([above, below], divider) = divide(BOTTOM_DIVIDER, whole, false, share, least);
            places.dividers.push(divider);
            bottom.place(below, self.rules.least, &mut places);
            main = above;
        }
        self.main.place(main, self.rules.least, &mut places);
        places
    }

    // Changes

    fn node_mut(&mut self, group: GroupKey) -> Option<&mut Node> {
        let bottom = self.bottom.as_mut();
        self.main.group_mut(group).or_else(|| bottom?.group_mut(group))
    }

    fn group_mut(&mut self, key: GroupKey) -> Option<&mut Group> {
        if let Node::Group(group) = self.node_mut(key)? { Some(group) } else { None }
    }

    fn use_group(&mut self, key: GroupKey) {
        self.recent.retain(|other| *other != key);
        self.recent.insert(0, key);
    }

    /// Bring a tab to the front of its group, which is in use from now on.
    pub(crate) fn show(&mut self, tab: Key) {
        let Some(key) = self.group_of(tab).map(|group| group.key) else { return };
        self.group_mut(key).expect("just found").front = Some(tab);
        self.is_bottom_shown |= self.is_at_bottom(key);
        self.use_group(key);
    }

    /// Bring a tab to the front of its group, and leave it at that.
    pub(crate) fn uncover(&mut self, tab: Key) {
        if let Some(key) = self.group_of(tab).map(|group| group.key) {
            self.group_mut(key).expect("just found").front = Some(tab);
        }
    }

    pub(crate) fn show_bottom(&mut self, is_shown: bool) {
        self.is_bottom_shown = is_shown;
    }

    /// Where a tab at the bottom goes. It opens for the first one. Where there can be none,
    /// this is with the others.
    pub fn at_bottom(&self) -> Target {
        if !self.rules.has_bottom {
            return Target::In(self.main_in_use().key, usize::MAX);
        }
        let used = self.used_last(|group| self.is_at_bottom(group.key));
        used.map_or(Target::Around(Side::Below), |group| Target::In(group.key, usize::MAX))
    }

    fn allows(&self, target: Target) -> bool {
        match target {
            Target::In(..) => true,
            Target::Around(Side::Below) => self.rules.has_bottom,
            Target::Beside(..) | Target::Around(_) => self.rules.may_split,
        }
    }

    /// Put a tab somewhere, and take it from where it was. It comes to the front.
    pub(crate) fn put(&mut self, tab: Key, target: Target) {
        if !self.allows(target) {
            return;
        }
        let own = self.group_of(tab).cloned();
        let take = |layout: &mut Self| {
            if let Some(group) = own.as_ref().and_then(|own| layout.group_mut(own.key)) {
                group.remove(tab);
            }
        };
        match target {
            Target::In(key, at) => {
                let Some(group) = self.group(key) else { return };
                let is_after = group.tabs.iter().position(|other| *other == tab).is_some_and(|own| own < at);
                take(self);
                let group = self.group_mut(key).expect("just found");
                group.tabs.insert((at - usize::from(is_after)).min(group.tabs.len()), tab);
            }
            Target::Beside(key, side) => {
                // The only tab of a group has nothing there to be beside.
                if self.group(key).is_none_or(|group| group.tabs == [tab]) {
                    return;
                }
                take(self);
                let (split, group) = (self.next(), self.next_group());
                self.node_mut(key).expect("just found").split(split, side, 0.5, Group::new(group, vec![tab]));
            }
            Target::Around(Side::Below) => match self.at_bottom() {
                Target::Around(_) => {
                    take(self);
                    let group = self.next_group();
                    self.bottom = Some(Node::Group(Group::new(group, vec![tab])));
                }
                there => return self.put(tab, there),
            },
            Target::Around(side) => {
                take(self);
                let (split, group) = (self.next(), self.next_group());
                self.main.split(split, side, 1.0 / 3.0, Group::new(group, vec![tab]));
            }
        }
        self.collapse();
        self.show(tab);
    }

    /// Put a tab somewhere without showing it. All that is shown stays, also which group was used
    /// before which, and a bottom that is hidden stays so.
    pub(crate) fn put_behind(&mut self, tab: Key, target: Target) {
        let hides_bottom = self.has_bottom() && !self.shows_bottom();
        let used = self.recent.clone();
        let fronts: Vec<_> = self.groups().into_iter().filter_map(|group| group.front).collect();
        self.put(tab, target);
        if let Some(group) = self.group_of(tab).cloned()
            && let Some(front) = fronts.into_iter().find(|front| group.tabs.contains(front))
        {
            self.group_mut(group.key).expect("just found").front = Some(front);
        }
        self.recent.sort_by_key(|key| used.iter().position(|used| used == key).unwrap_or(usize::MAX));
        self.is_bottom_shown &= !hides_bottom;
    }

    /// Have a new tab where an old one was.
    pub(crate) fn swap(&mut self, old: Key, new: Key) {
        if old == new || self.group_of(old).is_none() {
            return;
        }
        self.remove(&[new]);
        let key = self.group_of(old).expect("just found").key;
        let group = self.group_mut(key).expect("just found");
        group.tabs.iter_mut().chain(&mut group.front).filter(|tab| **tab == old).for_each(|tab| *tab = new);
    }

    pub(crate) fn remove(&mut self, tabs: &[Key]) {
        for tab in tabs {
            let Some(key) = self.group_of(*tab).map(|group| group.key) else { continue };
            self.group_mut(key).expect("just found").remove(*tab);
        }
        self.collapse();
    }

    /// Let go of the groups that have no tabs any more.
    fn collapse(&mut self) {
        let empty = Node::Group(Group::new(self.next_group(), Vec::new()));
        let main = std::mem::replace(&mut self.main, empty);
        if let Some(main) = main.without_empty() {
            self.main = main;
        }
        self.bottom = self.bottom.take().and_then(Node::without_empty);
        self.is_bottom_shown &= self.bottom.is_some();
        let keys: Vec<_> = self.groups().into_iter().map(|group| group.key).collect();
        self.recent.retain(|key| keys.contains(key));
        self.recent.extend(keys.iter().filter(|key| !self.recent.contains(key)).copied().collect::<Vec<_>>());
    }

    /// One group above and one at the bottom, for the tabs that belong there. All of
    /// them stay, in the order they had.
    pub(crate) fn reset(&mut self, belongs_to_bottom: impl Fn(Key) -> bool) {
        let belongs_to_bottom = |tab: &Key| self.rules.has_bottom && belongs_to_bottom(*tab);
        let (used, fronts) = (self.in_use().front, self.in_front());
        let (below, above): (Vec<_>, Vec<_>) = self.tabs().into_iter().partition(belongs_to_bottom);
        let mut group = |tabs: Vec<Key>| {
            let front = used.into_iter().chain(fronts.iter().copied()).find(|front| tabs.contains(front));
            let group = Group::new(self.next_group(), tabs);
            Node::Group(Group { front: front.or(group.front), ..group })
        };
        (self.main, self.bottom) = (group(above), Some(group(below)));
        (self.is_bottom_shown, self.share) = (true, None);
        self.collapse();
        if let Some(used) = used {
            self.show(used);
        }
    }

    /// Bring a divider to the pointer, as far as both sides allow.
    pub(crate) fn resize(&mut self, divider: &Divider, at: Point) {
        let at = if divider.is_row { at.x } else { at.y };
        let first = (at - divider.start - GAP / 2.0).clamp(divider.range.0, divider.range.1);
        let share = first / divider.room.max(1.0);
        let bottom = self.bottom.as_mut();
        if divider.key == BOTTOM_DIVIDER {
            self.share = Some(share);
        } else if let Some(split) = self.main.split_mut(divider.key).or_else(|| bottom?.split_mut(divider.key)) {
            split.share = share;
        }
    }

    // Where a tab can go

    /// Where a tab ends up, unless there is no room for it or nothing would change.
    pub(crate) fn preview(&self, tab: Key, target: Target, size: Size) -> Option<Rect> {
        if let Target::In(key, _) = target {
            let is_elsewhere = self.group_of(tab).is_none_or(|group| group.key != key);
            return self.places(size).group(key).filter(|_| is_elsewhere);
        }
        let mut after = self.clone();
        after.put(tab, target);
        let places = after.places(size);
        let least = self.rules.least;
        let has_room = |place: &Rect| place.width() + 0.5 >= least.width && place.height() + 0.5 >= least.height;
        let is_changed = after.main != self.main || after.bottom != self.bottom;
        let is_possible = is_changed && places.groups.iter().all(|(_, place)| has_room(place));
        places.group(after.group_of(tab)?.key).filter(|_| is_possible)
    }

    /// Where a tab goes that is dropped here. `tabs` are the places of the tabs of a
    /// group.
    pub(crate) fn target(
        &self,
        tab: Key,
        at: Point,
        size: Size,
        tabs: impl Fn(GroupKey) -> Vec<Rect>,
    ) -> Option<Target> {
        let whole = size.to_rect();
        if !whole.contains(at) {
            return None;
        }
        let places = self.places(size);
        let nearest = places.groups.iter().find(|(_, place)| place.inflate(GAP / 2.0, GAP / 2.0).contains(at));
        let (key, place) = *nearest?;
        if at.y < place.y0 + STRIP {
            let tabs = tabs(key);
            return Some(Target::In(key, tabs.iter().filter(|tab| tab.center().x < at.x).count()));
        }
        let is_possible = |target: &Target| self.preview(tab, *target, size).is_some();
        let border = match at {
            _ if self.rules.has_bottom && at.y > whole.y1 - BOTTOM_BORDER && !self.shows_bottom() => Some(Side::Below),
            // With one group, that is the same as its edge.
            _ if matches!(self.main, Node::Group(_)) || self.is_at_bottom(key) => None,
            _ if at.x < BORDER => Some(Side::Left),
            _ if at.x > whole.x1 - BORDER => Some(Side::Right),
            _ => None,
        };
        if let Some(target) = border.map(Target::Around).filter(is_possible) {
            return Some(target);
        }
        let body = Rect { y0: place.y0 + STRIP, ..place };
        let (across, down) = ((at.x - body.x0) / body.width(), (at.y - body.y0) / body.height());
        let edges = [across, 1.0 - across, down, 1.0 - down].into_iter().zip(Side::ALL);
        let (distance, side) = edges.min_by(|one, other| one.0.total_cmp(&other.0)).expect("four of them");
        let edge = Some(Target::Beside(key, side)).filter(|_| distance < EDGE).filter(is_possible);
        edge.or(Some(Target::In(key, usize::MAX)).filter(is_possible))
    }

    // Remembering it

    /// As text, with a line for each tab that has a name to be known by.
    pub(crate) fn write(&self, name: impl Fn(Key) -> Option<String>) -> String {
        fn add(node: &Node, used: GroupKey, name: &impl Fn(Key) -> Option<String>, text: &mut String) {
            match node {
                Node::Split(split) => {
                    *text += &format!("{} {:.4}\n", if split.is_row { "row" } else { "column" }, split.share);
                    split.parts.iter().for_each(|part| add(part, used, name, text));
                }
                Node::Group(group) => {
                    let tabs: Vec<_> = group.tabs.iter().filter_map(|tab| Some((*tab, name(*tab)?))).collect();
                    let front = tabs.iter().position(|(tab, _)| Some(*tab) == group.front).unwrap_or(0);
                    let mark = if group.key == used { " used" } else { "" };
                    *text += &format!("tabs {} {front}{mark}\n", tabs.len());
                    tabs.iter().for_each(|(_, name)| *text += &format!("{name}\n"));
                }
            }
        }
        let (mut text, used) = (String::new(), self.in_use().key);
        add(&self.main, used, &name, &mut text);
        if let Some(bottom) = &self.bottom {
            let share = self.share.map_or("-".into(), |share| format!("{share:.4}"));
            text += &format!("bottom {share} {}\n", if self.is_bottom_shown { "shown" } else { "hidden" });
            add(bottom, used, &name, &mut text);
        }
        text
    }

    /// The other way round, with the rules of this one. A tab that `known` has no number for is
    /// left out, and so is a group without any. Nothing comes of text that is not as it was
    /// written. The numbers go on from here, so that no view of a group or a divider is taken for
    /// that of another.
    pub(crate) fn read(&self, text: &str, mut known: impl FnMut(&str) -> Option<Key>) -> Option<Self> {
        struct Reader<'a, F> {
            lines: std::str::Lines<'a>,
            layout: Layout,
            used: Option<Key>,
            /// Those that have a place already. No tab has two.
            placed: Vec<Key>,
            known: F,
        }
        impl<F: FnMut(&str) -> Option<Key>> Reader<'_, F> {
            fn node(&mut self, depth: usize) -> Option<Node> {
                let line: Vec<_> = self.lines.next()?.split(' ').collect();
                match line[..] {
                    [kind @ ("row" | "column"), share] if depth < DEEPEST => {
                        let (share, key) = (a_share(share)?, self.layout.next());
                        let parts = [self.node(depth + 1)?, self.node(depth + 1)?];
                        Some(Node::Split(Box::new(Split { key, is_row: kind == "row", share, parts })))
                    }
                    ["tabs", count, front, ref mark @ ..] if mark.is_empty() || mark == ["used"] => {
                        let (count, front) = (count.parse::<usize>().ok()?, front.parse::<usize>().ok()?);
                        let mut group = Group::new(self.layout.next_group(), Vec::new());
                        for at in 0..count {
                            let tab = (self.known)(self.lines.next()?);
                            let Some(tab) = tab.filter(|tab| !self.placed.contains(tab)) else { continue };
                            self.placed.push(tab);
                            group.tabs.push(tab);
                            if at == front {
                                group.front = Some(tab);
                            }
                        }
                        group.front = group.front.or(group.tabs.first().copied());
                        if !mark.is_empty() {
                            self.used = group.front;
                        }
                        Some(Node::Group(group))
                    }
                    _ => None,
                }
            }
        }
        let (lines, layout) = (text.lines(), Self { last: self.last, ..Self::new(self.rules) });
        let mut reader = Reader { lines, layout, used: None, placed: Vec::new(), known: &mut known };
        let main = reader.node(0)?;
        let (mut bottom, mut share, mut is_shown) = (None, None, false);
        if let Some(line) = reader.lines.next() {
            let ["bottom", how_much, shown @ ("shown" | "hidden")] = line.split(' ').collect::<Vec<_>>()[..] else {
                return None;
            };
            share = if how_much == "-" { None } else { Some(a_share(how_much)?) };
            (bottom, is_shown) = (Some(reader.node(0)?), shown == "shown");
        }
        if reader.lines.next().is_some() {
            return None;
        }
        let Reader { layout, used, .. } = reader;
        let mut layout = Self { main, bottom, is_bottom_shown: is_shown, share, ..layout };
        layout.collapse();
        if let Some(used) = used.filter(|used| layout.group_of(*used).is_some_and(|group| layout.is_shown(group.key))) {
            layout.show(used);
        }
        // A program that allows more can have written it.
        if !layout.rules.may_split {
            layout.reset(|_| false);
        } else if !layout.rules.has_bottom && layout.has_bottom() {
            let (front, used) = (layout.main_in_use().front, layout.in_use().front);
            let is_below = |tab: &Key| layout.group_of(*tab).is_some_and(|group| layout.is_at_bottom(group.key));
            let below: Vec<_> = layout.tabs().into_iter().filter(is_below).collect();
            below.into_iter().for_each(|tab| layout.put(tab, layout.at_bottom()));
            front.into_iter().chain(used).for_each(|tab| layout.show(tab));
        }
        Some(layout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size::new(1400.0, 900.0);
    const LEAST: Size = Size::new(180.0, 120.0);
    const RULES: Rules = Rules { least: LEAST, has_bottom: true, may_split: true };

    /// Tabs 101 and up, all in one group.
    fn with_tabs(count: u64) -> Layout {
        let mut layout = Layout::new(RULES);
        for tab in 101..101 + count {
            layout.put(tab, Target::In(layout.in_use().key, usize::MAX));
        }
        layout
    }

    fn of(layout: &Layout, tab: Key) -> GroupKey {
        layout.group_of(tab).expect("a tab that is there").key
    }

    /// Each group with its tabs, from the first to the last.
    fn rows(layout: &Layout) -> Vec<Vec<Key>> {
        layout.groups().into_iter().map(|group| group.tabs.clone()).collect()
    }

    fn place(layout: &Layout, tab: Key) -> Rect {
        layout.places(SIZE).group(of(layout, tab)).expect("a group that is shown")
    }

    #[test]
    fn a_tab_goes_to_each_side_and_an_empty_group_goes_away() {
        for side in Side::ALL {
            let mut layout = with_tabs(2);
            layout.put(102, Target::Beside(of(&layout, 101), side));
            assert_eq!(layout.places(SIZE).dividers.len(), 1);
            let (one, other) = (place(&layout, 101), place(&layout, 102));
            let is_there = match side {
                Side::Left => other.x1 + GAP == one.x0,
                Side::Right => one.x1 + GAP == other.x0,
                Side::Above => other.y1 + GAP == one.y0,
                Side::Below => one.y1 + GAP == other.y0,
            };
            assert!(is_there, "{side:?}: {one:?} {other:?}");
            assert_eq!(layout.in_use().front, Some(102));
            layout.put(102, Target::In(of(&layout, 101), 0));
            assert_eq!(rows(&layout), [[102, 101]]);
            assert_eq!(place(&layout, 101), SIZE.to_rect(), "it has all of the room again");
        }
    }

    #[test]
    fn every_group_has_what_it_needs_in_the_least_room_for_all() {
        let mut layout = with_tabs(4);
        assert_eq!(layout.least(), LEAST);
        layout.put(102, Target::Beside(of(&layout, 101), Side::Right));
        layout.put(103, Target::Beside(of(&layout, 102), Side::Below));
        let above = Size::new(2.0 * LEAST.width + GAP, 2.0 * LEAST.height + GAP);
        assert_eq!(layout.least(), above);
        layout.put(104, Target::Around(Side::Below));
        assert_eq!(layout.least(), Size::new(above.width, above.height + GAP + LEAST.height));
        let places = layout.places(layout.least());
        assert_eq!(places.groups.len(), 4);
        for (key, place) in places.groups {
            assert!(place.width() >= LEAST.width && place.height() >= LEAST.height, "{key:?} {place:?}");
        }
        layout.show_bottom(false);
        assert_eq!(layout.least(), above, "what is hidden needs nothing");
    }

    #[test]
    fn a_tab_is_put_where_the_marker_was() {
        for (tab, at, expected) in [
            (101, 0, [101, 102, 103]),
            (101, 1, [101, 102, 103]),
            (101, 2, [102, 101, 103]),
            (101, 3, [102, 103, 101]),
            (103, 0, [103, 101, 102]),
            (103, 1, [101, 103, 102]),
            (102, usize::MAX, [101, 103, 102]),
        ] {
            let mut layout = with_tabs(3);
            layout.put(tab, Target::In(layout.in_use().key, at));
            assert_eq!(rows(&layout), [expected], "{tab} to {at}");
            assert_eq!(layout.in_use().front, Some(tab));
        }
    }

    #[test]
    fn the_only_tab_of_a_group_is_not_split_from_itself() {
        let mut layout = with_tabs(1);
        let before = layout.clone();
        layout.put(101, Target::Beside(of(&layout, 101), Side::Left));
        assert_eq!(layout, before);
        assert_eq!(layout.preview(101, Target::Beside(of(&layout, 101), Side::Left), SIZE), None);
    }

    #[test]
    fn the_bottom_is_hidden_with_its_tabs_and_comes_back_for_them() {
        let mut layout = with_tabs(2);
        layout.put(102, Target::Around(Side::Below));
        layout.put(103, layout.at_bottom());
        assert_eq!((rows(&layout), layout.shows_bottom()), (vec![vec![101], vec![102, 103]], true));
        assert_eq!(place(&layout, 103).height(), BOTTOM);
        layout.show_bottom(false);
        assert_eq!((layout.in_front(), layout.in_use().front), (vec![101], Some(101)));
        assert_eq!(layout.places(SIZE).groups.len(), 1);
        layout.show(102);
        assert!(layout.shows_bottom() && layout.in_use().front == Some(102));
        layout.remove(&[102, 103]);
        assert!(!layout.has_bottom() && layout.in_use().front == Some(101));
        layout.remove(&[101]);
        assert_eq!(rows(&layout), [[0; 0]], "there is always a place for the next one");
    }

    #[test]
    fn a_divider_follows_the_pointer_as_far_as_both_sides_allow() {
        let mut layout = with_tabs(3);
        layout.put(102, Target::Beside(of(&layout, 101), Side::Right));
        layout.put(103, Target::Beside(of(&layout, 102), Side::Right));
        let outer = layout.places(SIZE).dividers[0];
        for x in [500.0, 700.0] {
            layout.resize(&outer, Point::new(x, 10.0));
            assert_eq!(place(&layout, 101).x1 + GAP / 2.0, x);
        }
        layout.resize(&outer, Point::new(-500.0, 10.0));
        assert_eq!(place(&layout, 101).width(), LEAST.width);
        layout.resize(&outer, Point::new(9000.0, 10.0));
        assert_eq!((place(&layout, 102).width(), place(&layout, 103).width()), (LEAST.width, LEAST.width));
        // A window that is too small for all of it divides what there is.
        let places = layout.places(Size::new(300.0, 100.0));
        assert!(places.groups.iter().all(|(_, place)| place.width() >= 0.0 && place.x1 <= 300.0));
    }

    #[test]
    fn where_a_tab_is_dropped_says_where_it_goes() {
        let mut layout = with_tabs(3);
        layout.put(103, Target::Beside(of(&layout, 101), Side::Right));
        let (left, right) = (of(&layout, 101), of(&layout, 103));
        let tabs = |key| {
            if key == left {
                vec![Rect::new(6.0, 0.0, 106.0, 40.0), Rect::new(106.0, 0.0, 206.0, 40.0)]
            } else {
                Vec::new()
            }
        };
        let target = |tab, x, y| layout.target(tab, Point::new(x, y), SIZE, tabs);
        assert_eq!(target(103, 20.0, 20.0), Some(Target::In(left, 0)));
        assert_eq!(target(103, 70.0, 20.0), Some(Target::In(left, 1)));
        assert_eq!(target(103, 500.0, 20.0), Some(Target::In(left, 2)));
        assert_eq!(target(103, 350.0, 450.0), Some(Target::In(left, usize::MAX)));
        assert_eq!(target(101, 350.0, 450.0), None, "it is there already");
        assert_eq!(target(101, 100.0, 450.0), Some(Target::Beside(left, Side::Left)));
        assert_eq!(target(101, 640.0, 450.0), Some(Target::Beside(left, Side::Right)));
        assert_eq!(target(101, 350.0, 100.0), Some(Target::Beside(left, Side::Above)));
        assert_eq!(target(101, 1050.0, 800.0), Some(Target::Beside(right, Side::Below)));
        assert_eq!(target(101, 5.0, 450.0), Some(Target::Around(Side::Left)));
        assert_eq!(target(101, 1395.0, 450.0), Some(Target::Around(Side::Right)));
        assert_eq!(target(101, 350.0, 890.0), Some(Target::Around(Side::Below)));
        assert_eq!(target(101, -5.0, 450.0), None);
        // A group that is too small to share its room only takes the tab.
        let small = Size::new(500.0, 230.0);
        assert_eq!(layout.target(101, Point::new(490.0, 150.0), small, tabs), Some(Target::In(right, usize::MAX)));
    }

    #[test]
    fn the_next_group_is_the_nearest_on_that_side() {
        let mut layout = with_tabs(3);
        layout.put(102, Target::Beside(of(&layout, 101), Side::Right));
        layout.put(103, Target::Beside(of(&layout, 102), Side::Below));
        let places = layout.places(SIZE);
        let next = |tab, side| places.next_to(of(&layout, tab), side);
        assert_eq!(next(102, Side::Below), Some(of(&layout, 103)));
        assert_eq!(next(103, Side::Left), Some(of(&layout, 101)));
        assert_eq!((next(101, Side::Left), next(101, Side::Above)), (None, None));
        assert!([Some(of(&layout, 102)), Some(of(&layout, 103))].contains(&next(101, Side::Right)));
    }

    #[test]
    fn a_reset_keeps_every_tab() {
        let mut layout = with_tabs(6);
        layout.put(102, Target::Beside(of(&layout, 101), Side::Right));
        layout.put(103, Target::Around(Side::Below));
        layout.put(104, Target::Beside(of(&layout, 102), Side::Above));
        layout.put(105, Target::Beside(of(&layout, 103), Side::Left));
        layout.show_bottom(false);
        layout.reset(|tab| tab % 2 == 0);
        let mut rows = rows(&layout);
        rows.iter_mut().for_each(|row| row.sort());
        assert_eq!(rows, [[101, 103, 105], [102, 104, 106]]);
        assert!(layout.shows_bottom());
    }

    #[test]
    fn whatever_is_done_no_tab_is_lost_and_no_two_groups_overlap() {
        // Always the same numbers, without a crate for them.
        let mut seed = 7_u64;
        let mut any = |below: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % below
        };
        let mut layout = with_tabs(8);
        for step in 0..5_000 {
            let tab = 101 + any(8) as u64;
            let groups: Vec<_> = layout.groups().iter().map(|group| group.key).collect();
            let (group, side) = (groups[any(groups.len())], Side::ALL[any(4)]);
            let target = match any(4) {
                0 => Target::In(group, any(4)),
                1 => Target::Around(side),
                _ => Target::Beside(group, side),
            };
            match any(12) {
                0 => layout.show_bottom(false),
                1 => layout.show(tab),
                2 if step % 7 == 0 => layout.reset(|tab| tab < 104),
                3 => {
                    let dividers = layout.places(SIZE).dividers;
                    if let Some(divider) = dividers.get(any(4)) {
                        layout.resize(divider, Point::new(any(1500) as f64, any(1000) as f64));
                    }
                }
                _ => layout.put(tab, target),
            }
            let mut tabs = layout.tabs();
            tabs.sort();
            assert_eq!(tabs, (101..109).collect::<Vec<_>>(), "step {step}");
            for group in layout.groups() {
                assert!(group.front.is_none_or(|front| group.tabs.contains(&front)), "step {step}");
                assert_eq!(group.front.is_none(), group.tabs.is_empty());
            }
            assert!(layout.groups().len() <= 9 && layout.recent.len() == layout.groups().len(), "step {step}");
            let places = layout.places(Size::new(5000.0, 5000.0)).groups;
            for (at, (_, one)) in places.iter().enumerate() {
                assert!(one.width() >= LEAST.width && one.height() >= LEAST.height, "step {step}: {one:?}");
                assert!(places[at + 1..].iter().all(|(_, other)| one.intersect(*other).area() == 0.0), "step {step}");
            }
            let again = layout.read(&layout.write(|tab| Some(tab.to_string())), |name| name.parse().ok()).unwrap();
            assert_eq!(rows(&again), rows(&layout), "step {step}");
        }
    }

    #[test]
    fn it_is_the_same_after_it_was_written_down() {
        let mut layout = with_tabs(5);
        layout.put(102, Target::Beside(of(&layout, 101), Side::Right));
        layout.put(103, Target::Around(Side::Below));
        layout.put(104, Target::Beside(of(&layout, 102), Side::Above));
        let divider = layout.places(SIZE).dividers[1];
        layout.resize(&divider, Point::new(400.0, 300.0));
        layout.show(101);
        let text = layout.write(|tab| Some(format!("tab {tab}")));
        let again = layout.read(&text, |name| name.strip_prefix("tab ")?.parse().ok()).expect("what was written");
        assert_eq!((rows(&again), again.in_use().front), (rows(&layout), Some(101)));
        let places =
            |layout: &Layout| layout.places(SIZE).groups.into_iter().map(|(_, place)| place).collect::<Vec<_>>();
        assert_eq!(places(&again), places(&layout));
        // Those that are gone take their groups with them.
        let fewer = layout.read(&text, |name| (name == "tab 105").then_some(105)).unwrap();
        assert_eq!((rows(&fewer), fewer.has_bottom()), (vec![vec![105]], false));
        let none = layout.read(&text, |_| None).unwrap();
        assert_eq!(rows(&none), [[0; 0]]);
    }

    #[test]
    fn what_an_older_version_wrote_down_is_still_a_layout() {
        let written = "\
            row 0.3563\n\
            tabs 1 0\n\
            file C:\\work\\101.txt\n\
            column 0.4744\n\
            tabs 1 0 used\n\
            file C:\\work\\102.txt\n\
            tabs 1 0\n\
            file C:\\work\\103.txt\n\
            bottom 0.7803 shown\n\
            tabs 2 0\n\
            file C:\\work\\104.txt\n\
            file C:\\work\\105.txt\n\
            ";
        let mut layout = with_tabs(6);
        layout.put(102, Target::Beside(of(&layout, 101), Side::Right));
        layout.put(103, Target::Beside(of(&layout, 102), Side::Below));
        layout.put(104, Target::Around(Side::Below));
        layout.put(105, layout.at_bottom());
        for (at, to) in [(1, Point::new(500.0, 0.0)), (2, Point::new(0.0, 300.0)), (0, Point::new(0.0, 700.0))] {
            let divider = layout.places(SIZE).dividers[at];
            layout.resize(&divider, to);
        }
        layout.show(104);
        layout.show(102);
        // One of them has no name to be known by.
        let name = |tab| (tab != 106).then(|| format!("file C:\\work\\{tab}.txt"));
        assert_eq!(layout.write(name), written);
        let known = |name: &str| name.strip_prefix("file C:\\work\\")?.strip_suffix(".txt")?.parse().ok();
        let again = Layout::new(RULES).read(written, known).unwrap();
        assert_eq!(rows(&again), [vec![101], vec![102], vec![103], vec![104, 105]]);
        assert_eq!((again.in_use().front, again.in_front()), (Some(102), vec![101, 102, 103, 104]));
        assert_eq!(again.write(name), written);
    }

    #[test]
    fn a_layout_that_was_written_with_other_rules_keeps_all_its_tabs() {
        let mut layout = with_tabs(5);
        layout.put(103, Target::Beside(of(&layout, 101), Side::Right));
        layout.put(104, Target::Around(Side::Below));
        layout.put(105, layout.at_bottom());
        let known = |name: &str| name.parse().ok();
        for (front, is_shown) in [(104, true), (102, false)] {
            layout.show(front);
            layout.show_bottom(is_shown);
            let text = layout.write(|tab| Some(tab.to_string()));
            let flat = Layout::new(Rules { may_split: false, ..RULES }).read(&text, known).unwrap();
            assert_eq!((rows(&flat), flat.in_use().front), (vec![vec![101, 102, 103, 104, 105]], Some(front)));
            let above = Layout::new(Rules { has_bottom: false, ..RULES }).read(&text, known).unwrap();
            let mut tabs = above.tabs();
            tabs.sort();
            assert_eq!((tabs, above.groups().len()), (vec![101, 102, 103, 104, 105], 2));
            assert_eq!((above.has_bottom(), above.in_use().front), (false, Some(front)));
        }
    }

    #[test]
    fn a_tab_that_is_written_down_twice_is_there_once() {
        let layout = Layout::new(RULES).read("row 0.5\ntabs 2 1\na\nb\ntabs 2 0 used\nb\nc\n", |name| {
            ["a", "b", "c"].iter().position(|known| *known == name).map(|at| at as Key)
        });
        assert_eq!(rows(&layout.unwrap()), [vec![0, 1], vec![2]]);
    }

    #[test]
    fn nothing_goes_where_the_rules_do_not_allow_it() {
        for rules in [Rules { may_split: false, ..RULES }, Rules { has_bottom: false, ..RULES }] {
            let mut layout = Layout::new(rules);
            for tab in 101..104 {
                layout.put(tab, layout.at_bottom());
            }
            let (all, before) = (of(&layout, 101), layout.clone());
            assert_eq!(rows(&layout), [[101, 102, 103]]);
            let is_allowed = |target| match target {
                Target::In(..) => true,
                Target::Beside(..) => rules.may_split,
                Target::Around(side) => rules.may_split && side != Side::Below,
            };
            for (x, y) in (0..1400).step_by(20).flat_map(|x| (0..900).step_by(10).map(move |y| (x, y))) {
                for tab in [101, Key::MAX] {
                    let target = layout.target(tab, Point::new(f64::from(x), f64::from(y)), SIZE, |_| Vec::new());
                    assert!(target.is_none_or(is_allowed), "{target:?}");
                }
            }
            let targets = Side::ALL.into_iter().flat_map(|side| [Target::Beside(all, side), Target::Around(side)]);
            for target in targets.filter(|target| !is_allowed(*target)) {
                layout.put(103, target);
                assert_eq!(layout, before, "{target:?}");
            }
            layout.reset(|tab| tab == 102);
            assert_eq!(rows(&layout), [[101, 102, 103]]);
        }
        // Without a bottom, the sides go down to the corners.
        let mut layout = with_tabs(3);
        layout.rules.has_bottom = false;
        layout.put(103, Target::Beside(of(&layout, 101), Side::Right));
        let corner = layout.target(101, Point::new(5.0, 895.0), SIZE, |_| Vec::new());
        assert_eq!(corner, Some(Target::Around(Side::Left)));
    }

    #[test]
    fn a_new_tab_takes_the_place_of_an_old_one() {
        let mut layout = with_tabs(4);
        layout.put(104, Target::Beside(of(&layout, 101), Side::Right));
        layout.show(102);
        let group = of(&layout, 102);
        layout.swap(102, 200);
        assert_eq!((rows(&layout), of(&layout, 200)), (vec![vec![101, 200, 103], vec![104]], group));
        assert_eq!((layout.in_use().front, layout.in_front()), (Some(200), vec![200, 104]));
        // Behind another one it does not come to the front, and its group is not in use for it.
        layout.show(104);
        layout.swap(101, 201);
        assert_eq!((layout.in_use().front, layout.in_front()), (Some(104), vec![200, 104]));
        // One that is somewhere else already leaves there.
        layout.swap(200, 104);
        assert_eq!((rows(&layout), layout.in_front()), (vec![vec![201, 104, 103]], vec![104]));
        let before = layout.clone();
        layout.swap(7, 201);
        layout.swap(104, 104);
        assert_eq!(layout, before);
    }

    #[test]
    fn a_damaged_record_is_no_layout() {
        let deep = "row 0.5\n".repeat(100_000);
        for damaged in [
            "",
            "tabs",
            "tabs 2 0\na",
            "tabs -1 0",
            "tabs 1 0\na\nmore",
            "row 0.5\ntabs 0 0",
            "row 7\ntabs 0 0\ntabs 0 0",
            "row NaN\ntabs 0 0\ntabs 0 0",
            "heap 0.5\ntabs 0 0\ntabs 0 0",
            "tabs 0 0\nbottom 0.5 maybe\ntabs 0 0",
            "tabs 0 0\nbottom - shown",
            &deep,
        ] {
            assert_eq!(Layout::new(RULES).read(damaged, |_| Some(1)), None, "{:?}", &damaged[..damaged.len().min(40)]);
        }
        assert!(Layout::new(RULES).read("tabs 18446744073709551615 0\na", |_| Some(1)).is_none());
    }
}
