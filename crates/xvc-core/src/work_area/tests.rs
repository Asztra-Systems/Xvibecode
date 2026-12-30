//! The work area in a window, for programs that are as small as they can be.

use std::time::Duration;

use floem::ViewId;
use floem::accessibility::tree_update;
use floem::event::{Event, WindowEvent};
use floem::headless::HeadlessHarness;
use floem::kurbo::{Shape, Vec2};
use floem::paint::PaintEntry;
use floem::peniko::Brush;
use floem::ui_events::keyboard::{self, Code};
use floem::ui_events::pointer::{PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerState, PointerType};

use super::*;
use crate::dock::Move;
use crate::layout::{Rules, Side, Target};
use crate::palette::rgb;

const RULES: Rules = Rules { least: Size::new(180.0, 120.0), has_bottom: true, may_split: true };
const RED: Color = rgb(0xff0000);

fn memo<T: PartialEq + 'static>(value: impl Fn() -> T + 'static) -> Memo<T> {
    Memo::new(move |_| value())
}

fn plain(tab: Key, can_close: Memo<bool>) -> Face {
    let (name, nothing) = (memo(move || format!("Label {tab}")), memo(String::new));
    Face { sign: Empty::new().into_any(), name, hint: nothing, tip: nothing, mark: memo(|| None), can_close }
}

/// What a tab shows, and what only that knows.
#[derive(Clone, Copy)]
struct Body {
    tab: Key,
    view: ViewId,
    clicks: RwSignal<usize>,
    is_shown: Memo<bool>,
}

/// A program whose tabs are plain labels, which count how often they were clicked.
#[derive(Clone, Copy)]
struct Labels {
    dock: Dock,
    bodies: RwSignal<Vec<Body>>,
    came_up: RwSignal<Vec<Key>>,
    /// What had the keyboard last, and how often it was given back.
    keyboard: RwSignal<Option<ViewId>>,
    returned: RwSignal<usize>,
    standing_out: RwSignal<Option<GroupKey>>,
    /// What was in front as a tab was about to be dropped.
    left: RwSignal<Vec<(Key, Vec<Key>)>>,
    /// It reads this for all that it is asked and told, and counts how often that is.
    mood: RwSignal<usize>,
    heard: RwSignal<usize>,
}

impl Labels {
    fn new(dock: Dock) -> Self {
        Self {
            dock,
            bodies: RwSignal::new(Vec::new()),
            came_up: RwSignal::new(Vec::new()),
            keyboard: RwSignal::new(None),
            returned: RwSignal::new(0),
            standing_out: RwSignal::new(None),
            left: RwSignal::new(Vec::new()),
            mood: RwSignal::new(0),
            heard: RwSignal::new(0),
        }
    }

    fn hear(self) {
        self.mood.get();
        self.heard.update(|count| *count += 1);
    }

    fn body_of(self, tab: Key) -> Body {
        self.bodies.with_untracked(|bodies| *bodies.iter().find(|body| body.tab == tab).expect("a body"))
    }
}

impl TabHost for Labels {
    fn dock(self) -> Dock {
        self.dock
    }

    fn face(self, tab: Key) -> Face {
        self.hear();
        plain(tab, memo(|| true))
    }

    fn body(self, tab: Key, is_shown: Memo<bool>) -> AnyView {
        self.hear();
        let clicks = RwSignal::new(0);
        let label = Label::new(move || format!("{} clicks", clicks.get()));
        let view = label.view_id();
        self.bodies.update(|bodies| bodies.push(Body { tab, view, clicks, is_shown }));
        label
            .on_event_stop(listener::Click, move |_, _| clicks.update(|clicks| *clicks += 1))
            .on_event_cont(listener::FocusGained, move |_, _| self.keyboard.set(Some(view)))
            .style(|s| s.size_full().keyboard_navigable())
            .into_any()
    }

    fn bar(self, _: GroupKey) -> Option<AnyView> {
        self.hear();
        None
    }

    fn nothing(self) -> AnyView {
        self.hear();
        Label::new("Nothing is open").into_any()
    }

    fn outline(self, group: GroupKey) -> Option<Color> {
        (self.standing_out.get() == Some(group)).then_some(RED)
    }

    fn choose(self, tab: Key) {
        self.hear();
        self.dock.show(tab);
        self.focus(tab);
    }

    fn leave_for(self, tab: Key) {
        self.hear();
        self.left.update(|left| left.push((tab, self.dock.layout.with(Layout::in_front))));
    }

    fn focus(self, tab: Key) {
        self.hear();
        Timer::next_frame(move || self.body_of(tab).view.request_focus());
    }

    fn return_keyboard(self) {
        self.hear();
        self.returned.update(|count| *count += 1);
        if let Some(view) = self.keyboard.get_untracked() {
            view.request_focus();
        }
    }

    fn came_up(self, tab: Key) {
        self.hear();
        self.came_up.update(|tabs| tabs.push(tab));
    }

    fn close(self, tab: Key) {
        self.hear();
        self.dock.remove(&[tab]);
    }

    fn menu(self, _: Point, tab: Key) {
        self.hear();
        self.dock.put(tab, Target::Around(Side::Below));
    }
}

/// A program that closes nothing, and only remembers that it was asked to.
#[derive(Clone, Copy)]
struct Stubborn {
    dock: Dock,
    asked: RwSignal<Vec<Key>>,
    can_close: RwSignal<bool>,
    more: RwSignal<&'static str>,
}

impl Stubborn {
    fn new(dock: Dock) -> Self {
        Self { dock, asked: RwSignal::new(Vec::new()), can_close: RwSignal::new(true), more: RwSignal::new("") }
    }
}

impl TabHost for Stubborn {
    fn dock(self) -> Dock {
        self.dock
    }

    fn face(self, tab: Key) -> Face {
        let (hint, mark) = (memo(|| "here".into()), memo(|| Some(Mark { color: RED, says: "not finished" })));
        let name = memo(move || format!("Label {tab}{}", self.more.get()));
        Face { name, hint, mark, ..plain(tab, memo(move || self.can_close.get())) }
    }

    fn body(self, _: Key, _: Memo<bool>) -> AnyView {
        Empty::new().into_any()
    }

    fn bar(self, _: GroupKey) -> Option<AnyView> {
        Some(Label::new("After the tabs").into_any())
    }

    fn nothing(self) -> AnyView {
        Empty::new().into_any()
    }

    fn outline(self, _: GroupKey) -> Option<Color> {
        None
    }

    fn choose(self, tab: Key) {
        self.dock.show(tab);
    }

    fn focus(self, _: Key) {}

    fn return_keyboard(self) {}

    fn close(self, tab: Key) {
        self.asked.update(|asked| asked.push(tab));
    }

    fn menu(self, _: Point, _: Key) {}
}

struct Test<H> {
    window: HeadlessHarness,
    host: H,
}

impl<H: TabHost> Test<H> {
    /// A window that is all work area, with these tabs in one group and the last one in front.
    fn new(rules: Rules, tabs: &[Key], host: impl Fn(Dock) -> H) -> Self {
        let scope = Scope::new();
        let host = scope.enter(|| host(Dock::new(scope, rules)));
        let view = move |_| {
            let work = Stack::horizontal().children(work_area(host)).style(|s| s.size_full());
            Stack::new().children((work, held_tab(host))).style(|s| s.size_full())
        };
        let window = HeadlessHarness::open(view, (1000.0, 700.0));
        let mut test = Self { window, host };
        for tab in tabs {
            test.dock().add(*tab, test.top(), true);
        }
        test.settle();
        test
    }

    fn dock(&self) -> Dock {
        self.host.dock()
    }

    /// The end of the group that is in use above the bottom.
    fn top(&self) -> Target {
        self.dock().layout.with_untracked(|layout| Target::In(layout.main_in_use().key, usize::MAX))
    }

    fn settle(&mut self) {
        self.window.settle().unwrap();
        self.window.advance_clock(Duration::from_millis(50));
        self.window.settle().unwrap();
    }

    fn layout(&self) -> Layout {
        self.dock().layout.get_untracked()
    }

    fn group(&self, tab: Key) -> GroupKey {
        self.layout().group_of(tab).expect("a tab of the dock").key
    }

    /// The group that a tab is in, in the window.
    fn place(&self, tab: Key) -> Rect {
        self.dock().places.get_untracked().group(self.group(tab)).expect("a group that is shown")
    }

    fn name(&self, tab: Key) -> Point {
        let place = self.dock().tab_view(tab).expect("a tab of the dock").visual_rect();
        Point::new(place.x0 + 24.0, place.center().y)
    }

    /// In the middle of what a tab shows, or so far from there to one side that a tab splits it.
    fn side(&self, tab: Key, side: Option<Side>) -> Point {
        let place = self.place(tab);
        let (middle, half) = (place.center() + Vec2::new(0.0, 20.0), place.size() / 2.0);
        middle
            + match side {
                None => Vec2::ZERO,
                Some(Side::Left) => Vec2::new(-half.width * 0.8, 0.0),
                Some(Side::Right) => Vec2::new(half.width * 0.8, 0.0),
                Some(Side::Above) => Vec2::new(0.0, -half.height * 0.8),
                Some(Side::Below) => Vec2::new(0.0, half.height * 0.7),
            }
    }

    /// Pull a tab to a point and hold it there.
    fn pull(&mut self, tab: Key, to: Point) {
        let from = self.name(tab);
        self.window.pointer_down(from.x, from.y);
        for step in 1..=4 {
            let at = from.lerp(to, f64::from(step) / 4.0);
            self.window.pointer_move(at.x, at.y);
        }
        self.settle();
    }

    fn drop(&mut self, at: Point) {
        self.window.pointer_up(at.x, at.y);
        self.settle();
    }

    fn click(&mut self, at: Point) {
        self.window.click(at.x, at.y);
        self.settle();
    }

    fn middle_click(&mut self, at: Point) {
        let state = PointerState { position: (at.x, at.y).into(), scale_factor: 1.0, ..PointerState::default() };
        let pointer = PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        };
        let press = PointerButtonEvent { button: Some(PointerButton::Auxiliary), pointer, state };
        self.window.dispatch_event(Event::Pointer(PointerEvent::Down(press.clone())));
        self.window.dispatch_event(Event::Pointer(PointerEvent::Up(press)));
        self.settle();
    }

    fn close_button(&self, tab: Key) -> Point {
        let place = self.dock().tab_view(tab).expect("a tab of the dock").visual_rect();
        Point::new(place.x1 - 14.0, place.center().y)
    }

    /// What a screen reader says of everything that has this role.
    fn says(&self, role: Role) -> Vec<String> {
        let all = tree_update(self.window.root_id()).nodes.into_iter().filter(|(_, node)| node.role() == role);
        all.filter_map(|(_, node)| node.label().or(node.value()).map(Into::into)).collect()
    }
}

#[test]
fn what_a_tab_shows_is_made_once_and_keeps_its_state_wherever_it_goes() {
    let mut test = Test::new(RULES, &[1, 2, 3], Labels::new);
    let views = [1, 2, 3].map(|tab| test.host.body_of(tab).view);
    for step in 0..20 {
        // Out of the group to each side in turn, and back into it.
        let to = (step % 2 == 0).then(|| Side::ALL[step / 2 % 4]);
        let (before, at) = (test.group(1), test.side(3, to));
        test.pull(1, at);
        test.drop(at);
        assert_ne!(test.group(1), before, "step {step}");
        assert_eq!(test.dock().current.get_untracked(), Some(1), "step {step}");
        assert!(test.window.is_focused(views[0]), "step {step}: it has the keyboard");
        test.click(test.side(1, None));
        assert_eq!(test.host.body_of(1).clicks.get_untracked(), step + 1);
    }
    assert_eq!(test.host.bodies.with_untracked(Vec::len), 3, "none was made anew");
    assert_eq!([1, 2, 3].map(|tab| test.host.body_of(tab).clicks.get_untracked()), [20, 0, 0]);
    assert!(views.iter().all(ViewId::is_valid));
    test.dock().remove(&[1]);
    test.settle();
    assert_eq!(views.map(|view| view.is_valid()), [false, true, true]);
}

#[test]
fn a_program_knows_which_of_its_tabs_can_be_seen() {
    let mut test = Test::new(RULES, &[], Labels::new);
    let is_empty = |test: &Test<Labels>| test.says(Role::Label).contains(&"Nothing is open".into());
    assert!(is_empty(&test));
    for tab in [1, 2] {
        test.dock().add(tab, test.top(), true);
        test.settle();
    }
    let shown = |test: &Test<Labels>| [1, 2].map(|tab| test.host.body_of(tab).is_shown.get_untracked());
    assert_eq!((shown(&test), test.host.came_up.get_untracked()), ([false, true], vec![]));
    assert!(!is_empty(&test));
    test.click(test.name(1));
    assert_eq!((shown(&test), test.host.came_up.get_untracked()), ([true, false], vec![1]));
    test.dock().put(1, Target::Around(Side::Below));
    test.settle();
    assert_eq!((shown(&test), test.host.came_up.get_untracked()), ([true, true], vec![1, 2]));
    test.dock().hide_bottom();
    test.settle();
    assert_eq!(shown(&test), [false, true]);
    test.dock().remove(&[1, 2]);
    test.settle();
    assert!(is_empty(&test));
}

#[test]
fn a_program_that_refuses_to_close_a_tab_keeps_everything() {
    let mut test = Test::new(RULES, &[1, 2, 3], Stubborn::new);
    let before = test.layout();
    test.click(test.close_button(3));
    test.middle_click(test.name(1));
    assert_eq!((test.host.asked.get_untracked(), test.layout()), (vec![3, 1], before.clone()));
    // Two of one name are told apart, also by someone who does not see them.
    assert_eq!(test.says(Role::Tab), [1, 2, 3].map(|tab| format!("Label {tab}, here, not finished")));
    let crosses: Vec<_> = test.says(Role::Button).into_iter().filter(|name| name.starts_with("Close")).collect();
    assert_eq!(crosses, [1, 2, 3].map(|tab| format!("Close Label {tab}, here")));
    // One that cannot be closed does not offer it.
    test.host.can_close.set(false);
    test.settle();
    test.click(test.close_button(3));
    test.middle_click(test.name(1));
    assert_eq!((test.host.asked.get_untracked().len(), test.layout()), (2, before));
}

#[test]
fn without_splits_there_is_never_a_second_group() {
    let mut test = Test::new(Rules { may_split: false, ..RULES }, &[1, 2, 3], Labels::new);
    let sides = Side::ALL.map(|side| test.side(1, Some(side)));
    for at in sides.into_iter().chain([Point::new(4.0, 350.0), Point::new(500.0, 696.0)]) {
        test.pull(1, at);
        assert_eq!(test.dock().held(), Some(1));
        assert_eq!(test.dock().aim(Some(1), at), None);
        test.drop(at);
        assert_eq!(test.layout().groups().len(), 1);
    }
    let all = test.group(1);
    assert_eq!(
        test.dock().moves(2),
        [(Move::Before, Target::In(all, 0)), (Move::After, Target::In(all, 3))],
        "only along the row"
    );
    assert_eq!(test.dock().aim(None, sides[0]).map(|(target, _)| target), Some(Target::In(all, usize::MAX)));
}

#[test]
fn without_a_bottom_nothing_can_go_there() {
    let mut test = Test::new(Rules { has_bottom: false, ..RULES }, &[1, 2], Labels::new);
    let at = Point::new(500.0, 696.0);
    let below = Target::Beside(test.group(1), Side::Below);
    assert_eq!(test.dock().aim(Some(1), at).map(|(target, _)| target), Some(below));
    assert_eq!(test.dock().aim(None, at).map(|(target, _)| target), Some(below));
    assert!(test.dock().moves(1).iter().all(|(to, _)| !matches!(to, Move::Down | Move::Up)));
    test.pull(1, at);
    test.drop(at);
    assert_eq!((test.layout().groups().len(), test.layout().has_bottom()), (2, false));
    assert!(test.place(1).y0 > test.place(2).y1);
}

#[test]
fn a_new_tab_shows_what_it_has_where_an_old_one_was() {
    let mut test = Test::new(RULES, &[1, 2, 3], Labels::new);
    test.dock().put(3, Target::Beside(test.group(1), Side::Right));
    test.dock().show(2);
    test.settle();
    let (group, place) = (test.group(2), test.place(2));
    let old = test.host.body_of(2).view;
    // Even while the old one is held.
    test.pull(2, test.side(3, None));
    assert_eq!(test.dock().held(), Some(2));
    test.dock().swap(2, 20);
    test.settle();
    assert_eq!((test.dock().held(), test.host.returned.get_untracked()), (None, 1));
    test.drop(test.side(3, None));
    assert_eq!((test.group(20), test.place(20), test.dock().current.get_untracked()), (group, place, Some(20)));
    assert_eq!(test.layout().group(group).unwrap().tabs, [1, 20]);
    assert!(!old.is_valid() && test.host.body_of(20).is_shown.get_untracked());
    assert!(test.says(Role::Tab).contains(&"Label 20".into()));
    // The next one in use is the one that would have been.
    test.dock().remove(&[1, 20]);
    assert_eq!(test.dock().current.get_untracked(), Some(3));
}

#[test]
fn what_was_written_down_comes_back_without_what_is_gone() {
    let test = Test::new(RULES, &[1, 2, 3], Labels::new);
    test.dock().put(2, Target::Beside(test.group(1), Side::Right));
    test.dock().put(3, Target::Around(Side::Below));
    test.dock().show(1);
    let text = test.dock().write(|tab| Some(format!("label {tab}")));
    assert_eq!(test.dock().names(&text).unwrap(), ["label 1", "label 2", "label 3"]);

    let mut later = Test::new(RULES, &[], Labels::new);
    // The one that was on the right is not known any more.
    let known = |name: &str| name.strip_prefix("label ")?.parse().ok().filter(|tab| *tab != 2);
    assert!(later.dock().read(&text, known));
    later.settle();
    assert_eq!((later.layout().tabs(), later.dock().current.get_untracked()), (vec![1, 3], Some(1)));
    assert_eq!(later.host.bodies.with_untracked(Vec::len), 2);
    assert!(later.layout().shows_bottom() && later.place(1).width() == 1000.0);
    let before = later.layout();
    assert!(!later.dock().read("something else", |_| Some(9)));
    assert_eq!((later.layout(), later.dock().names("something else")), (before, None));
}

#[test]
fn what_is_read_over_something_else_has_views_of_its_own() {
    let mut test = Test::new(RULES, &[], Labels::new);
    let known = |name: &str| name.parse().ok();
    assert!(test.dock().read("row 0.5\ntabs 1 0 used\n1\ntabs 1 0\n2\n", known));
    test.settle();
    let (view, group) = (test.host.body_of(1).view, test.group(1));
    assert!(test.dock().read("column 0.5\ntabs 1 0 used\n1\ntabs 1 0\n2\n", known));
    test.settle();
    assert!(test.group(1) != group && test.host.body_of(1).view == view && view.is_valid());
    // The divider between them is one between rows now.
    let divider = test.dock().work.get_untracked().unwrap().children()[2].children()[0];
    divider.request_focus();
    test.settle();
    let before = test.place(1).y1;
    test.window.key_press(keyboard::Key::Named(NamedKey::ArrowDown), Code::Unidentified, Modifiers::empty());
    test.settle();
    assert_eq!(test.place(1).y1, before + 16.0);
}

#[test]
fn whatever_ends_the_hold_of_a_tab_gives_the_keyboard_back() {
    let mut test = Test::new(RULES, &[1, 2], Labels::new);
    test.click(test.side(2, None));
    let (keyboard, before) = (test.host.body_of(2).view, test.layout());
    let side = test.side(2, Some(Side::Right));
    assert!(test.window.is_focused(keyboard) && !test.dock().cancel(), "nothing is held");
    let ends: [fn(&mut Test<Labels>); 4] = [
        |test| assert!(test.dock().cancel()),
        |test| _ = test.window.dispatch_event(Event::Window(WindowEvent::FocusLost)),
        |test| test.dock().tab_view(1).unwrap().release_pointer_capture(PointerId::PRIMARY),
        // Where nothing can go.
        |test| _ = test.window.pointer_up(-20.0, 300.0),
    ];
    for (count, end) in ends.iter().enumerate() {
        test.pull(1, side);
        assert_eq!(test.dock().held(), Some(1), "{count}");
        end(&mut test);
        test.settle();
        test.window.pointer_move(side.x + 1.0, side.y);
        test.drop(side);
        assert_eq!((test.dock().held(), test.dock().cancel()), (None, false), "{count}");
        assert_eq!(test.host.returned.get_untracked(), count + 1);
        assert!(test.window.is_focused(keyboard), "{count}");
        assert_eq!(test.layout(), before, "{count}");
    }
}

#[test]
fn whatever_ends_the_hold_of_a_divider_gives_the_keyboard_back() {
    let mut test = Test::new(RULES, &[1, 2], Labels::new);
    test.dock().put(2, Target::Beside(test.group(1), Side::Right));
    test.settle();
    test.click(test.side(1, None));
    let keyboard = test.host.body_of(1).view;
    let ends: [fn(&mut Test<Labels>); 2] = [
        |test| _ = test.window.dispatch_event(Event::Window(WindowEvent::FocusLost)),
        // It goes with one of the groups beside it.
        |test| test.dock().remove(&[2]),
    ];
    for (count, end) in ends.iter().enumerate() {
        let at = test.dock().places.get_untracked().dividers[0].place.center();
        test.window.pointer_down(at.x, at.y);
        test.settle();
        assert!(!test.window.is_focused(keyboard), "{count}");
        end(&mut test);
        test.settle();
        let layout = test.layout();
        test.window.pointer_move(at.x - 50.0, at.y);
        test.drop(at - Vec2::new(50.0, 0.0));
        assert_eq!(test.layout(), layout, "{count}: it does not go on");
        assert_eq!(test.host.returned.get_untracked(), count + 1);
        assert!(test.window.is_focused(keyboard), "{count}");
    }
}

#[test]
fn a_program_knows_what_is_in_front_before_a_tab_is_dropped() {
    let mut test = Test::new(RULES, &[1, 2, 3], Labels::new);
    test.dock().put(3, Target::Beside(test.group(1), Side::Right));
    test.settle();
    let at = test.side(3, None);
    test.pull(1, at);
    assert_eq!(test.host.left.get_untracked(), []);
    test.drop(at);
    assert_eq!((test.host.left.get_untracked(), test.layout().in_front()), (vec![(1, vec![2, 3])], vec![2, 1]));
    // One that stays where it is leaves nothing.
    test.pull(2, at);
    test.dock().cancel();
    test.drop(at);
    test.pull(2, Point::new(-20.0, 300.0));
    test.drop(Point::new(-20.0, 300.0));
    assert_eq!(test.host.left.get_untracked().len(), 1);
}

#[test]
fn what_a_program_reads_when_it_is_asked_or_told_something_is_not_followed() {
    let mut test = Test::new(RULES, &[1, 2, 3], Labels::new);
    /// Nothing is heard, and nothing in the window has to be done, when that changes.
    #[track_caller]
    fn is_left_alone(test: &mut Test<Labels>) {
        // What has begun ends first, such as a tab that comes into view.
        test.window.advance_clock(Duration::from_secs(1));
        test.settle();
        let heard = test.host.heard.get_untracked();
        test.window.counts();
        test.host.mood.update(|mood| *mood += 1);
        test.settle();
        assert_eq!((test.host.heard.get_untracked(), test.window.counts().effect_runs), (heard, 0));
    }
    is_left_alone(&mut test);
    // A click, a menu and the button that closes one. The one behind it comes up.
    test.click(test.name(1));
    let name = test.name(2);
    test.window.secondary_click(name.x, name.y);
    test.settle();
    test.click(test.close_button(1));
    assert_eq!((test.layout().tabs(), test.host.came_up.get_untracked()), (vec![3, 2], vec![1, 2, 3]));
    is_left_alone(&mut test);
    // A tab that is held, let go of and dropped.
    let at = test.side(2, None);
    test.pull(3, at);
    is_left_alone(&mut test);
    test.dock().cancel();
    test.drop(at);
    assert_eq!(test.host.returned.get_untracked(), 1);
    is_left_alone(&mut test);
    test.pull(3, at);
    test.drop(at);
    assert_eq!(test.host.left.get_untracked().len(), 1);
    is_left_alone(&mut test);
    test.dock().remove(&[2, 3]);
    test.settle();
    assert!(test.says(Role::Label).contains(&"Nothing is open".into()));
    is_left_alone(&mut test);
}

#[test]
fn a_tab_that_is_held_is_seen_at_the_pointer_and_where_it_would_go() {
    let mut test = Test::new(RULES, &[1, 2], Labels::new);
    let at = test.side(2, Some(Side::Left));
    // The words that are drawn right below the pointer, and what is marked.
    let drawn = |test: &mut Test<Labels>| {
        let (near, mark) = (Rect::from_origin_size(at, (120.0, 50.0)), palette().accent_line.with_alpha(0.16));
        let (nodes, all) = (tree_update(test.window.root_id()).nodes, test.window.paint_record());
        let (mut words, mut marks) = (Vec::new(), Vec::new());
        for entry in all.entries() {
            match entry {
                PaintEntry::Glyphs { view: Some(view), glyphs, .. }
                    if glyphs.iter().all(|glyph| near.contains(glyph.baseline)) =>
                {
                    let node = nodes.iter().find(|(id, _)| *id == view.accesskit_id());
                    words.extend(node.and_then(|(_, node)| node.value()).map(String::from));
                }
                PaintEntry::Fill { path, brush: Brush::Solid(color), .. } if *color == mark => {
                    marks.push(path.bounding_box().round());
                }
                _ => {}
            }
        }
        (words, marks)
    };
    assert_eq!(drawn(&mut test), (vec![], vec![]));
    test.pull(1, at);
    let (target, place) = test.dock().aim(Some(1), at).unwrap();
    assert_eq!(target, Target::Beside(test.group(2), Side::Left));
    assert_eq!(drawn(&mut test), (vec!["Label 1".into()], vec![place.round()]));
    test.dock().cancel();
    test.settle();
    assert_eq!(drawn(&mut test), (vec![], vec![]));
}

#[test]
fn a_row_with_more_tabs_than_fit_goes_on_while_one_is_held_over_its_end() {
    let tabs: Vec<_> = (1..=20).collect();
    let mut test = Test::new(RULES, &tabs, Labels::new);
    test.dock().show(1);
    test.settle();
    let is_seen = |test: &Test<Labels>, tab| {
        let place = test.dock().tab_view(tab).unwrap().visual_rect_no_clip();
        place.x0 >= 0.0 && place.x1 <= 1000.0
    };
    assert!(is_seen(&test, 1) && !is_seen(&test, 20));
    test.pull(1, Point::new(985.0, 20.0));
    for _ in 0..40 {
        test.window.advance_clock(Duration::from_millis(60));
        test.settle();
    }
    assert!(!is_seen(&test, 1) && is_seen(&test, 20));
    test.drop(Point::new(985.0, 20.0));
    assert_eq!(test.layout().tabs().last(), Some(&1));
}

#[test]
fn a_divider_moves_with_the_arrow_keys_and_gives_the_keyboard_back_after_the_pointer() {
    let mut test = Test::new(RULES, &[1, 2], Labels::new);
    test.dock().put(2, Target::Beside(test.group(1), Side::Right));
    test.settle();
    let divider = test.dock().places.get_untracked().dividers[0];
    assert!(divider.is_row);
    let view = test.dock().work.get_untracked().unwrap().children()[2].children()[0];
    view.request_focus();
    test.settle();
    assert!(test.window.is_focused(view));
    let key = |test: &mut Test<Labels>, arrow| {
        let before = test.place(1).x1;
        test.window.key_press(keyboard::Key::Named(arrow), Code::Unidentified, Modifiers::empty());
        test.settle();
        test.place(1).x1 - before
    };
    assert_eq!(key(&mut test, NamedKey::ArrowRight), 16.0);
    assert_eq!(key(&mut test, NamedKey::ArrowRight), 16.0);
    assert_eq!(key(&mut test, NamedKey::ArrowLeft), -16.0);
    assert_eq!(key(&mut test, NamedKey::ArrowDown), 0.0);
    assert!(test.window.is_focused(view), "for the next press");

    test.click(test.side(1, None));
    let keyboard = test.host.body_of(1).view;
    let from = test.dock().places.get_untracked().dividers[0].place.center();
    test.window.pointer_down(from.x, from.y);
    test.window.pointer_move(from.x - 100.0, from.y);
    test.drop(from - Vec2::new(100.0, 0.0));
    assert_eq!(test.dock().places.get_untracked().dividers[0].place.center().x, from.x - 100.0);
    assert!(test.host.returned.get_untracked() == 1 && test.window.is_focused(keyboard));
}

#[test]
fn a_group_stands_out_as_long_as_the_program_wants_it() {
    let mut test = Test::new(RULES, &[1, 2], Labels::new);
    let reds = |test: &mut Test<Labels>| {
        let is_red = |entry: &&PaintEntry| matches!(entry, PaintEntry::Stroke { brush: Brush::Solid(color), .. } if *color == RED);
        test.window.paint_record().entries().iter().filter(is_red).count()
    };
    assert_eq!(reds(&mut test), 0);
    test.host.standing_out.set(Some(test.group(1)));
    test.settle();
    assert!(reds(&mut test) > 0);
    test.host.standing_out.set(None);
    test.settle();
    assert_eq!(reds(&mut test), 0);
}

#[test]
fn a_tab_is_never_wider_than_its_row() {
    let mut test = Test::new(RULES, &[1, 2], Stubborn::new);
    test.dock().put(2, Target::Beside(test.group(1), Side::Right));
    test.settle();
    let divider = test.dock().places.get_untracked().dividers[0].place.center();
    test.window.pointer_down(divider.x, divider.y);
    test.window.pointer_move(990.0, divider.y);
    test.drop(Point::new(990.0, divider.y));
    assert_eq!(test.place(2).width(), RULES.least.width);
    test.host.more.set(" with a name that nobody would call short");
    test.settle();
    let row = test.dock().tab_view(2).unwrap().parent().and_then(|row| row.parent()).unwrap().visual_rect_no_clip();
    let tab = test.dock().tab_view(2).unwrap().visual_rect_no_clip();
    assert!(row.union(tab) == row, "{tab} in {row}");
    test.click(test.close_button(2));
    assert_eq!(test.host.asked.get_untracked(), [2]);
}
