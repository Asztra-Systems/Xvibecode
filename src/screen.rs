//! What a terminal looks like, and what the keyboard and the mouse do in it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::iter;
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Point as Place, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell as Character, Flags};
use alacritty_terminal::term::{Term, TermMode, color, viewport_to_point};
use alacritty_terminal::vte::ansi::{self, CursorShape};
use floem::Clipboard;
use floem::accesskit::Role;
use floem::event::{Event, EventPropagation, ImeEvent};
use floem::kurbo::{Point, Rect, Size as Extent, Stroke, Vec2};
use floem::paint::PaintCx;
use floem::prelude::*;
use floem::style::CursorStyle;
use floem::text::{Attrs, AttrsList, FamilyOwned, FontStyle, FontWeight, LineHeightValue, TextLayout};
use floem::ui_events::ScrollDelta;
use floem::ui_events::pointer::{PointerButton, PointerState};

use crate::app::{App, Closing, Question};
use crate::frame::Menu;
use crate::keys;
use crate::terminal::{Size, State, Terminal};
use crate::theme::{self, Colors, Weight, button};

/// How wide and high a character is. On whole pixels there is no seam between two
/// blocks, and at about this height the lines of a table meet.
const COLUMN: f64 = 8.0;
const ROW: f64 = 16.0;
/// Around the characters.
const MARGIN: (f64, f64) = (12.0, 6.0);
const SCROLLBAR: f64 = 6.0;
/// The lines that a notch of the wheel goes.
const NOTCH: f64 = 3.0;

/// Text that is drawn in one go.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Run {
    text: String,
    color: [u8; 4],
    is_bold: bool,
    is_italic: bool,
    is_wide: bool,
}

impl Run {
    fn new(text: impl Into<String>, color: Color) -> Self {
        let color = color.to_rgba8().to_u8_array();
        Self { text: text.into(), color, is_bold: false, is_italic: false, is_wide: false }
    }

    fn goes_on(&self, next: &Self) -> bool {
        (self.color, self.is_bold, self.is_italic) == (next.color, next.is_bold, next.is_italic)
    }

    fn layout(&self) -> TextLayout {
        // About 13.6 in Cascadia Mono.
        static SIZE: LazyLock<f32> = LazyLock::new(|| {
            let digits = Run::new("0".repeat(100), Color::BLACK);
            (COLUMN * 100.0 * 100.0 / digits.layout_at(100.0).size().width) as f32
        });
        self.layout_at(*SIZE)
    }

    fn layout_at(&self, size: f32) -> TextLayout {
        static FAMILIES: LazyLock<[Vec<FamilyOwned>; 2]> = LazyLock::new(|| {
            [theme::TERMINAL, theme::TERMINAL_WIDE].map(|families| FamilyOwned::parse_list(families).collect())
        });
        let [red, green, blue, alpha] = self.color;
        let attributes = Attrs::new()
            .family(&FAMILIES[usize::from(self.is_wide)])
            .font_size(size)
            .line_height(LineHeightValue::Pt(ROW as f32))
            .color(Color::from_rgba8(red, green, blue, alpha))
            .weight(if self.is_bold { FontWeight::BOLD } else { FontWeight::NORMAL })
            .font_style(if self.is_italic { FontStyle::Italic } else { FontStyle::Normal });
        TextLayout::new_with_text(&self.text, AttrsList::new(attributes), None)
    }
}

fn cells(row: usize, columns: Range<usize>) -> Rect {
    let across = |at: usize| MARGIN.0 + at as f64 * COLUMN;
    let top = MARGIN.1 + row as f64 * ROW;
    Rect::new(across(columns.start), top, across(columns.end), top + ROW)
}

/// What is to be painted, taken from the grid so that the shell can go on.
#[derive(Default)]
struct Picture {
    grounds: Vec<(usize, Range<usize>, Color)>,
    runs: Vec<(usize, usize, Run)>,
    /// How far from the top of the row.
    lines: Vec<(usize, Range<usize>, f64, Color)>,
    blocks: Vec<(Rect, Color)>,
    cursor: Option<(usize, Range<usize>, CursorShape)>,
    /// What the block of the cursor covers.
    covered: Option<Run>,
    /// How much of everything is above the screen, and how much the screen is.
    scrolled: Option<(f64, f64)>,
}

/// These are as wide as a digit in the fonts for code, so many can be drawn at once.
fn is_regular(letter: char) -> bool {
    matches!(letter, ' '..='~' | '\u{a0}'..='\u{17f}' | '\u{2500}'..='\u{259f}')
}

fn picture<T: EventListener>(grid: &Term<T>, c: &Colors) -> Picture {
    let content = grid.renderable_content();
    let (offset, own) = (content.display_offset as i32, content.colors);
    let mut picture = Picture::default();
    // Where the last run ends, if more letters can follow in it.
    let mut open: Option<(usize, usize)> = None;
    let cursor = Some(content.cursor).filter(|cursor| cursor.shape != CursorShape::Hidden);
    for indexed in content.display_iter {
        let (at, cell) = (indexed.point, indexed.cell);
        let (row, column) = ((at.line.0 + offset) as usize, at.column.0);
        let mut ground = resolve(cell.bg, own, |index| c.terminal_ground(index));
        let mut color = if is_plain_on_color(cell.fg, cell.bg) {
            Colors::terminal_text_on(ground)
        } else {
            resolve(cell.fg, own, |index| c.terminal(index))
        };
        if cell.flags.contains(Flags::INVERSE) {
            (ground, color) = (color.with_alpha(1.0), ground);
        }
        if cell.flags.contains(Flags::DIM) && color.components[3] == 1.0 {
            color = color.with_alpha(theme::FAINT);
        }
        let is_selected = content.selection.is_some_and(|selection| selection.contains(at));
        if is_selected {
            ground = c.selection;
        }
        if is_selected || ground != c.pane {
            match picture.grounds.last_mut() {
                Some((last, columns, same)) if *last == row && columns.end == column && *same == ground => {
                    columns.end += 1;
                }
                _ => picture.grounds.push((row, column..column + 1, ground)),
            }
        }
        if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let width = if cell.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
        let marks = cell.zerowidth().unwrap_or_default();
        let is_hidden = cell.flags.contains(Flags::HIDDEN) || cell.c.is_control();
        // Of a blank there is nothing to draw.
        let mut letter = Some(cell.c).filter(|letter| !is_hidden && (*letter != ' ' || !marks.is_empty()));
        if let Some((parts, strength)) = letter.and_then(block) {
            let (place, eighth) = (cells(row, column..column + 1), Vec2::new(COLUMN / 8.0, ROW / 8.0));
            picture.blocks.extend(parts.into_iter().map(|part| {
                let part = Rect::new(part.x0 * eighth.x, part.y0 * eighth.y, part.x1 * eighth.x, part.y1 * eighth.y);
                (part + place.origin().to_vec2(), color.multiply_alpha(strength))
            }));
            letter = None;
        }
        let text = |letter: char| iter::once(letter).chain(marks.iter().copied()).collect();
        if cursor.is_some_and(|cursor| cursor.point == at) {
            let shape = cursor.map_or(CursorShape::Block, |cursor| cursor.shape);
            picture.cursor = Some((row, column..column + width, shape));
            picture.covered = letter.map(|letter| Run { text: text(letter), ..look_of(cell, c.pane) });
        }
        for (flag, from_top) in [(Flags::ALL_UNDERLINES, ROW - 2.0), (Flags::STRIKEOUT, ROW / 2.0)] {
            if !cell.flags.intersects(flag) {
                continue;
            }
            let color = match cell.underline_color() {
                Some(own_color) if flag == Flags::ALL_UNDERLINES => resolve(own_color, own, |index| c.terminal(index)),
                _ => color,
            };
            match picture.lines.last_mut() {
                Some((last, columns, height, same))
                    if (*last, columns.end, *height, *same) == (row, column, from_top, color) =>
                {
                    columns.end += width;
                }
                _ => picture.lines.push((row, column..column + width, from_top, color)),
            }
        }
        let Some(letter) = letter else { continue };
        let (look, is_one) = (look_of(cell, color), width == 1 && marks.is_empty() && is_regular(letter));
        if let Some((_, _, last)) = picture.runs.last_mut()
            && let Some((_, end)) = open.filter(|(same, _)| is_one && *same == row)
            && last.goes_on(&look)
        {
            last.text.extend(iter::repeat_n(' ', column - end));
            last.text.push(letter);
        } else {
            picture.runs.push((row, column, Run { text: text(letter), ..look }));
        }
        open = is_one.then_some((row, column + 1));
    }
    let (history, screen) = (grid.history_size() as f64, grid.screen_lines() as f64);
    if history > 0.0 {
        let all = history + screen;
        picture.scrolled = Some(((history - f64::from(offset)) / all, screen / all));
    }
    picture
}

/// A run without its text.
fn look_of(cell: &Character, color: Color) -> Run {
    Run {
        is_bold: cell.flags.contains(Flags::BOLD),
        // A sign from another font would lean into its neighbors.
        is_italic: cell.flags.contains(Flags::ITALIC) && (is_regular(cell.c) || cell.c.is_alphanumeric()),
        is_wide: cell.flags.contains(Flags::WIDE_CHAR),
        ..Run::new("", color)
    }
}

/// The parts of a block character, in eighths of its place, and how much of the
/// color they have. The ones in a font leave a line between two rows.
fn block(letter: char) -> Option<(Vec<Rect>, f32)> {
    let number = (letter as u32).checked_sub(0x2580)?;
    let eighths = f64::from(number % 8);
    let (left, top, right, bottom) = match number {
        0 => (0.0, 0.0, 8.0, 4.0),
        1..=7 => (0.0, 8.0 - eighths, 8.0, 8.0),
        8 | 17..=19 => (0.0, 0.0, 8.0, 8.0),
        9..=15 => (0.0, 0.0, 8.0 - eighths, 8.0),
        16 => (4.0, 0.0, 8.0, 8.0),
        20 => (0.0, 0.0, 8.0, 1.0),
        21 => (7.0, 0.0, 8.0, 8.0),
        22..=31 => {
            // Four quarters: top left, top right, bottom left and bottom right.
            const QUARTERS: [&str; 10] =
                ["..x.", "...x", "x...", "x.xx", "x..x", "xxx.", "xx.x", ".x..", ".xx.", ".xxx"];
            let quarters = QUARTERS[number as usize - 22].bytes().zip([(0.0, 0.0), (4.0, 0.0), (0.0, 4.0), (4.0, 4.0)]);
            let parts =
                quarters.filter(|(quarter, _)| *quarter == b'x').map(|(_, (x, y))| Rect::new(x, y, x + 4.0, y + 4.0));
            return Some((parts.collect(), 1.0));
        }
        _ => return None,
    };
    let strength = if (17..=19).contains(&number) { (number - 16) as f32 / 4.0 } else { 1.0 };
    Some((vec![Rect::new(left, top, right, bottom)], strength))
}

/// Black, white or no color at all, on one of the sixteen colors.
fn is_plain_on_color(letter: ansi::Color, ground: ansi::Color) -> bool {
    use ansi::Color::{Indexed, Named};
    use ansi::NamedColor::{Black, BrightWhite, Foreground, White};
    let is_plain = matches!(letter, Named(Black | White | BrightWhite | Foreground) | Indexed(0 | 7 | 15));
    let is_color = match ground {
        Named(name) => (name as usize) < 16,
        Indexed(index) => index < 16,
        ansi::Color::Spec(_) => false,
    };
    // One that is the same is there to hide the text.
    is_plain && is_color && letter != ground
}

/// A color as the program gave it. It can have changed what a number stands for.
fn resolve(color: ansi::Color, own: &color::Colors, known: impl Fn(usize) -> Color) -> Color {
    let index = match color {
        ansi::Color::Spec(color) => return Color::from_rgb8(color.r, color.g, color.b),
        ansi::Color::Named(name) => name as usize,
        ansi::Color::Indexed(index) => index.into(),
    };
    own[index].map_or_else(|| known(index), |color| Color::from_rgb8(color.r, color.g, color.b))
}

/// The layouts of the last picture. Most of the next one is the same.
type Layouts = HashMap<Run, Rc<TextLayout>>;

fn paint(cx: &mut PaintCx, size: Extent, app: App, terminal: &Terminal, unfinished: &str, layouts: &mut Layouts) {
    let c = app.colors();
    let picture = picture(&terminal.to_paint(), c);
    let mut before = std::mem::take(layouts);
    let mut draw = |cx: &mut PaintCx, row: usize, column: usize, run: Run| {
        let known = layouts.get(&run).cloned().or_else(|| before.remove(&run));
        let layout = known.unwrap_or_else(|| Rc::new(run.layout()));
        let left = MARGIN.0 + column as f64 * COLUMN;
        layout.draw(cx, Point::new(left, MARGIN.1 + row as f64 * ROW));
        layouts.insert(run, layout);
    };
    for (row, columns, color) in picture.grounds {
        cx.fill(&cells(row, columns), color, 0.0);
    }
    for (row, column, run) in picture.runs {
        draw(cx, row, column, run);
    }
    for (part, color) in picture.blocks {
        // The edges are drawn a little soft. Two that touch have to overlap.
        let overlap = if color.components[3] == 1.0 { 0.25 } else { 0.0 };
        cx.fill(&part.inflate(overlap, overlap), color, 0.0);
    }
    for (row, columns, from_top, color) in picture.lines {
        let place = cells(row, columns);
        cx.fill(&Rect::new(place.x0, place.y0 + from_top, place.x1, place.y0 + from_top + 1.0), color, 0.0);
    }
    let has_keyboard = terminal.has_keyboard.get();
    if let Some((row, columns, shape)) = picture.cursor.filter(|_| terminal.state.get() == State::Running) {
        let (place, start) = (cells(row, columns.clone()), columns.start);
        if !unfinished.is_empty() {
            // What an input method is still composing.
            let run = Run::new(unfinished, c.text);
            let width = run.layout().size().width;
            let ground = Rect::new(place.x0, place.y0, place.x0 + width, place.y1);
            cx.fill(&ground, c.selected, 0.0);
            draw(cx, row, start, run);
        } else if !has_keyboard {
            cx.stroke(&place.inset(-0.5), c.muted, &Stroke::new(1.0));
        } else {
            match shape {
                CursorShape::Beam => cx.fill(&Rect { x1: place.x0 + 2.0, ..place }, c.text, 0.0),
                CursorShape::Underline => cx.fill(&Rect { y0: place.y1 - 2.0, ..place }, c.text, 0.0),
                _ => {
                    cx.fill(&place, c.text, 0.0);
                    if let Some(run) = picture.covered {
                        draw(cx, row, start, run);
                    }
                }
            }
        }
    }
    if let Some((above, shown)) = picture.scrolled {
        let height = (shown * size.height).max(24.0);
        let top = above / (1.0 - shown) * (size.height - height);
        let bar = Rect::new(size.width - SCROLLBAR, top, size.width, top + height);
        cx.fill(&bar.to_rounded_rect(SCROLLBAR / 2.0), c.scrollbar, 0.0);
    }
}

/// What the mouse is doing while its button is down.
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Select,
    /// The program that runs is told.
    Report(u8),
    /// The bar follows it.
    Scroll,
}

/// The place under the mouse, which can be beside the characters.
fn place_of<T>(grid: &Term<T>, at: Point) -> (Place, Side) {
    let across = ((at.x - MARGIN.0) / COLUMN).max(0.0);
    let (last_column, last_row) = (grid.columns() - 1, grid.screen_lines() - 1);
    let row = ((at.y - MARGIN.1) / ROW).max(0.0) as usize;
    let side = if across.fract() < 0.5 && across as usize <= last_column { Side::Left } else { Side::Right };
    let place = Place::new(row.min(last_row), Column((across as usize).min(last_column)));
    (viewport_to_point(grid.grid().display_offset(), place), side)
}

fn scroll_to(terminal: &Terminal, at: f64, height: f64) {
    let mut grid = terminal.grid.lock();
    let all = grid.total_lines() as f64;
    let above = (at / height.max(1.0) * all - grid.screen_lines() as f64 / 2.0).max(0.0) as i32;
    let offset = grid.grid().display_offset() as i32;
    let wanted = grid.history_size() as i32 - above;
    grid.scroll_display(Scroll::Delta(wanted - offset));
}

/// Where an input method shows what can be chosen.
fn place_input_method(terminal: &Terminal) {
    let Some(view) = terminal.view.get() else { return };
    let grid = terminal.grid.lock();
    let (at, offset) = (grid.grid().cursor.point, grid.grid().display_offset() as i32);
    drop(grid);
    let place = cells((at.line.0 + offset).max(0) as usize, at.column.0..at.column.0 + 1);
    let origin = view.visual_rect_no_clip().origin() + place.origin().to_vec2();
    view.window().set_ime_cursor_area(origin, place.size());
}

/// Tell the program about the mouse. Whether it wanted to know.
fn report(terminal: &Terminal, button: u8, is_down: bool, state: &PointerState) -> bool {
    let grid = terminal.grid.lock();
    let mode = *grid.mode();
    if !mode.intersects(TermMode::MOUSE_MODE) || state.modifiers.shift() {
        return false;
    }
    let (place, _) = place_of(&grid, state.logical_point());
    let row = place.line.0 + grid.grid().display_offset() as i32;
    drop(grid);
    let at = (place.column.0, row.max(0) as usize);
    terminal.send(keys::mouse(button, is_down, at, state.modifiers, mode));
    true
}

fn button_number(button: Option<PointerButton>) -> Option<u8> {
    match button? {
        PointerButton::Primary => Some(keys::LEFT),
        PointerButton::Auxiliary => Some(1),
        PointerButton::Secondary => Some(2),
        _ => None,
    }
}

fn copy(app: App, terminal: &Terminal) {
    let selected = terminal.grid.lock().selection_to_string().filter(|text| !text.is_empty());
    if let Some(Err(error)) = selected.map(Clipboard::set_contents) {
        app.notice.set(Some(format!("Nothing was copied. {error:?}")));
    }
}

/// Several lines would run one after the other in a shell that does not know a
/// paste from typing, so that is asked about first.
fn paste(app: App, terminal: &Rc<Terminal>) {
    let Ok(text) = Clipboard::get_contents() else { return };
    let mode = *terminal.grid.lock().mode();
    let has_lines = text.trim_end_matches(['\r', '\n']).contains('\n');
    if has_lines && !mode.contains(TermMode::BRACKETED_PASTE) {
        app.bring_up(Question::Paste(terminal.clone(), text));
    } else {
        terminal.type_in(keys::paste(&text, mode));
    }
}

/// The keys that are for the terminal itself. Whether this was one.
fn own_key(app: App, terminal: &Rc<Terminal>, pressed: &KeyboardEvent) -> bool {
    const CONTROL_SHIFT: Modifiers = Modifiers::CONTROL.union(Modifiers::SHIFT);
    let held = pressed.modifiers;
    let scroll = match &pressed.key {
        Key::Character(letter) if held == CONTROL_SHIFT && letter.eq_ignore_ascii_case("c") => {
            copy(app, terminal);
            return true;
        }
        Key::Character(letter) if held == CONTROL_SHIFT && letter.eq_ignore_ascii_case("v") => {
            paste(app, terminal);
            return true;
        }
        Key::Character(letter) if held == CONTROL_SHIFT && letter.eq_ignore_ascii_case("w") => {
            app.close(Closing::Tab(terminal.id));
            return true;
        }
        Key::Named(NamedKey::Insert) if held == Modifiers::SHIFT => {
            paste(app, terminal);
            return true;
        }
        Key::Named(NamedKey::Enter) if terminal.state.get_untracked() == State::Waiting => {
            app.start_terminal(terminal);
            return true;
        }
        Key::Named(NamedKey::PageUp) if held == Modifiers::SHIFT => Scroll::PageUp,
        Key::Named(NamedKey::PageDown) if held == Modifiers::SHIFT => Scroll::PageDown,
        Key::Named(NamedKey::Enter) if matches!(terminal.state.get_untracked(), State::Ended(_)) => {
            // One that is still held from ending the shell closes nothing.
            if !pressed.repeat {
                app.close(Closing::Tab(terminal.id));
            }
            return true;
        }
        _ => return false,
    };
    let mut grid = terminal.grid.lock();
    // A program that uses the whole screen has nothing above it, and can want these.
    if grid.mode().contains(TermMode::ALT_SCREEN) {
        return false;
    }
    grid.scroll_display(scroll);
    drop(grid);
    terminal.repaint();
    true
}

fn terminal_menu(app: App, terminal: &Rc<Terminal>, at: Point) -> Menu {
    let (copied, pasted) = (terminal.clone(), terminal.clone());
    let menu = Menu::new(at)
        .item("Copy", "Ctrl+Shift+C", move || copy(app, &copied))
        .item("Paste", "Ctrl+Shift+V", move || paste(app, &pasted))
        .rule();
    app.tab_menu(menu, terminal.id)
}

fn wheel(terminal: &Terminal, delta: &ScrollDelta, state: &PointerState, left_over: &Cell<f64>) {
    let lines = match delta {
        ScrollDelta::LineDelta(_, lines) => f64::from(*lines) * NOTCH,
        ScrollDelta::PixelDelta(pixels) => pixels.y / state.scale_factor / ROW,
        ScrollDelta::PageDelta(_, pages) => f64::from(*pages) * terminal.grid.lock().screen_lines() as f64,
    };
    let lines = lines + left_over.get();
    left_over.set(lines.fract());
    let (count, is_up) = (lines.abs() as usize, lines > 0.0);
    if count == 0 {
        return;
    }
    let mode = *terminal.grid.lock().mode();
    if mode.intersects(TermMode::MOUSE_MODE) && !state.modifiers.shift() {
        // One for each notch.
        for _ in 0..count.div_ceil(NOTCH as usize) {
            report(terminal, if is_up { keys::WHEEL_UP } else { keys::WHEEL_DOWN }, true, state);
        }
    } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        let key = Key::Named(if is_up { NamedKey::ArrowUp } else { NamedKey::ArrowDown });
        let arrow = keys::key(&KeyboardEvent { key, ..Default::default() }, mode);
        terminal.send(arrow.unwrap_or_default().repeat(count));
    } else {
        terminal.grid.lock().scroll_display(Scroll::Delta(if is_up { count as i32 } else { -(count as i32) }));
        terminal.repaint();
    }
}

pub fn view(app: App, terminal: &Rc<Terminal>) -> impl IntoView + use<> {
    let screen = Canvas::new({
        let (terminal, layouts) = (terminal.clone(), RefCell::new(Layouts::new()));
        let unfinished = terminal.unfinished;
        move |cx, size| {
            unfinished.with(|unfinished| paint(cx, size, app, &terminal, unfinished, &mut layouts.borrow_mut()));
        }
    });
    let id = screen.view_id();
    terminal.view.set(Some(id));
    let (drag, extent, left_over) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(Extent::ZERO)), Cell::new(0.0));
    let (moved, released) = (drag.clone(), drag.clone());
    let height = extent.clone();
    let on = || terminal.clone();
    let (sized, typed, composed, gained, lost, pressed, dragged, let_go, wheeled) =
        (on(), on(), on(), on(), on(), on(), on(), on(), on());
    let committed = on();
    let screen = screen
        .on_event_cont(listener::LayoutChanged, move |_, layout| {
            let size = layout.new_box.size();
            // A hidden one has none, and stays as large as it was.
            if size.area() > 0.0 {
                extent.set(size);
                let columns = ((size.width - 2.0 * MARGIN.0) / COLUMN).clamp(2.0, 1000.0);
                let rows = ((size.height - 2.0 * MARGIN.1) / ROW).clamp(1.0, 1000.0);
                sized.resize(Size { columns: columns as u16, rows: rows as u16 });
            }
        })
        .on_event(listener::KeyDown, move |cx, pressed| {
            // Enter, Tab and others are offered to every view when nobody wanted them.
            if !typed.has_keyboard.get_untracked() {
                return EventPropagation::Continue;
            }
            if !own_key(app, &typed, &pressed.event) {
                let mode = *typed.grid.lock().mode();
                let Some(input) = keys::key(&pressed.event, mode) else { return EventPropagation::Continue };
                typed.type_in(input);
            }
            // The Tab key would go on to the next button.
            cx.prevent_default();
            EventPropagation::Stop
        })
        .on_event_stop(listener::ImePreedit, move |cx, _| {
            if let Event::Ime(ImeEvent::Preedit { text, .. }) = &cx.event {
                place_input_method(&composed);
                composed.unfinished.set(text.clone());
            }
        })
        .on_event_stop(listener::ImeCommit, move |_, text| {
            committed.unfinished.set(String::new());
            committed.type_in(text.clone().into_bytes());
        })
        .on_event_cont(listener::FocusGained, move |_, _| {
            app.has_keyboard(gained.id, id);
            id.window().set_ime_allowed(true);
            place_input_method(&gained);
            gained.has_keyboard.set(true);
            if gained.grid.lock().mode().contains(TermMode::FOCUS_IN_OUT) {
                gained.send(b"\x1b[I".into());
            }
        })
        .on_event_cont(listener::FocusLost, move |_, _| {
            id.window().set_ime_allowed(false);
            lost.unfinished.set(String::new());
            lost.has_keyboard.set(false);
            if lost.grid.lock().mode().contains(TermMode::FOCUS_IN_OUT) {
                lost.send(b"\x1b[O".into());
            }
            // What ran here may have written files.
            app.look_again();
        })
        .on_event_stop(listener::PointerDown, move |cx, press| {
            id.request_focus();
            let (state, at) = (&press.state, press.state.logical_point());
            let Some(button) = button_number(press.button) else { return };
            if let Some(pointer) = press.pointer.pointer_id {
                cx.request_pointer_capture(pointer);
            }
            if button == keys::LEFT && at.x > height.get().width - 2.0 * SCROLLBAR {
                drag.set(Some(Drag::Scroll));
                scroll_to(&pressed, at.y, height.get().height);
            } else if report(&pressed, button, true, state) {
                drag.set(Some(Drag::Report(button)));
            } else if button == keys::LEFT {
                drag.set(Some(Drag::Select));
                let mut grid = pressed.grid.lock();
                let (place, side) = place_of(&grid, at);
                let kind = match state.count {
                    0 | 1 if state.modifiers.alt() => SelectionType::Block,
                    0 | 1 => SelectionType::Simple,
                    2 => SelectionType::Semantic,
                    _ => SelectionType::Lines,
                };
                grid.selection = Some(Selection::new(kind, place, side));
            } else if press.button == Some(PointerButton::Secondary) {
                let at = id.visual_rect_no_clip().origin() + at.to_vec2();
                app.open_menu(terminal_menu(app, &pressed, at));
            }
            pressed.repaint();
        })
        .on_event_stop(listener::PointerMove, move |_, update| {
            let (state, at) = (&update.current, update.current.logical_point());
            match moved.get() {
                Some(Drag::Select) => {
                    let mut grid = dragged.grid.lock();
                    if at.y < 0.0 || at.y > grid.screen_lines() as f64 * ROW + MARGIN.1 {
                        grid.scroll_display(Scroll::Delta(if at.y < 0.0 { 1 } else { -1 }));
                    }
                    let (place, side) = place_of(&grid, at);
                    if let Some(selection) = &mut grid.selection {
                        selection.update(place, side);
                    }
                }
                Some(Drag::Scroll) => scroll_to(&dragged, at.y, id.visual_rect_no_clip().height()),
                held => {
                    let mode = *dragged.grid.lock().mode();
                    let button = if let Some(Drag::Report(button)) = held { button } else { keys::NO_BUTTON };
                    let wants = TermMode::MOUSE_MOTION
                        | if held.is_some() { TermMode::MOUSE_DRAG } else { TermMode::MOUSE_MOTION };
                    if mode.intersects(wants) {
                        report(&dragged, button + keys::MOVED, true, state);
                    }
                    return;
                }
            }
            dragged.repaint();
        })
        .on_event_stop(listener::PointerUp, move |_, release| {
            if let Some(Drag::Report(button)) = released.take() {
                report(&let_go, button, false, &release.state);
            }
        })
        .on_event_stop(listener::PointerWheel, move |_, turn| {
            wheel(&wheeled, &turn.delta, &turn.state, &left_over);
        })
        .accessible_role(Role::Terminal)
        .accessible_label("Terminal")
        .style(|s| {
            s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).keyboard_navigable().cursor(CursorStyle::Text)
        });
    Stack::vertical().children((screen, end_bar(app, terminal))).style(|s| s.size_full().min_width(0.0).min_height(0.0))
}

/// Says how the shell ended, below what it wrote, or that it waits to be started.
fn end_bar(app: App, terminal: &Rc<Terminal>) -> impl IntoView + use<> {
    let (id, state, waiting) = (terminal.id, terminal.state, terminal.clone());
    let how = move || match state.get() {
        State::Ended(how) => how,
        State::Waiting => format!("{} is not running. Nothing starts by itself.", waiting.shell.name),
        _ => String::new(),
    };
    let starting = terminal.clone();
    let start = button("Start", Weight::Quiet, move || app.start_terminal(&starting))
        .style(move |s| s.apply_if(state.with(|state| *state != State::Waiting), |s| s.hide()));
    Stack::horizontal()
        .children((
            Label::new(how).style(|s| s.apply(theme::wrapped()).flex_grow(1.0).flex_basis(0.0)),
            start,
            button("Close", Weight::Quiet, move || _ = app.close(Closing::Tab(id))),
        ))
        .style(move |s| {
            let c = app.colors();
            s.width_full()
                .flex_shrink(0.0)
                .gap(8.0)
                .padding_vert(6.0)
                .padding_left(14.0)
                .padding_right(8.0)
                .items_center()
                .color(c.muted)
                .border_top(1.0)
                .border_color(c.rule)
                .apply_if(!state.with(|state| matches!(state, State::Ended(_) | State::Waiting)), |s| s.hide())
        })
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::{Config, Term};
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
    use floem::window::Theme;

    use super::*;
    use crate::theme::ACCENTS;

    fn picture_of(text: &str) -> Picture {
        picture_in(ACCENTS[0].colors(Theme::Dark), text)
    }

    fn picture_in(c: &Colors, text: &str) -> Picture {
        let mut grid = Term::new(Config::default(), &Size { columns: 20, rows: 3 }, VoidListener);
        Processor::<StdSyncHandler>::new().advance(&mut grid, text.as_bytes());
        picture(&grid, c)
    }

    #[test]
    fn text_of_one_look_is_drawn_at_once_and_the_rest_in_its_place() {
        let picture = picture_of("one \x1b[1mtwo\x1b[0m\r\n日x\u{301} é│\r\na\x1b[31m   \x1b[0mb  ");
        let runs: Vec<_> = picture.runs.iter().map(|(row, column, run)| (*row, *column, run.text.as_str())).collect();
        let first = [(0, 0, "one"), (0, 4, "two"), (1, 0, "日"), (1, 2, "x\u{301}"), (1, 4, "é│")];
        assert_eq!(runs, [&first[..], &[(2, 0, "a   b")]].concat());
        assert!(picture.runs[1].2.is_bold && picture.runs[2].2.is_wide);
        assert_eq!(picture.cursor.map(|(row, columns, _)| (row, columns)), Some((2, 7..8)));
    }

    #[test]
    fn colors_are_those_of_the_program() {
        let c = ACCENTS[0].colors(Theme::Dark);
        let picture = picture_of("\x1b[31;44mab\x1b[7mc\x1b[0m\x1b[38;2;1;2;3;48;5;16md");
        let [(_, first, blue), (_, second, red), (_, third, black)] = &picture.grounds[..] else { panic!("grounds") };
        assert_eq!((first, second, third), (&(0..2), &(2..3), &(3..4)));
        assert_eq!((*blue, *red, *black), (c.terminal(4), c.terminal(1), Color::from_rgb8(0, 0, 0)));
        assert_eq!(picture.runs.last().map(|(_, _, run)| run.color), Some([1, 2, 3, 255]));
        assert!(picture_of("plain").grounds.is_empty());
    }

    #[test]
    fn plain_text_can_be_read_on_every_color() {
        let light = |color: Color| color.discard_alpha().relative_luminance() + 0.05;
        let grounds = (40..48).chain(100..108);
        for (ground, text) in grounds.flat_map(|ground| [30, 37, 39, 97].map(|text| (ground, text))) {
            for theme in [Theme::Dark, Theme::Light].into_iter().filter(|_| ground != text + 10) {
                let picture = picture_in(ACCENTS[0].colors(theme), &format!("\x1b[{text};{ground}mx"));
                let [red, green, blue, _] = picture.runs[0].2.color;
                let (one, other) = (light(Color::from_rgb8(red, green, blue)), light(picture.grounds[0].2));
                assert!(one.max(other) / one.min(other) > 4.0, "{text} on {ground}, {theme:?}");
            }
        }
        // What a program hides stays hidden.
        let picture = picture_of("\x1b[30;40mx");
        assert_eq!(picture.runs[0].2.color, Run::new("", picture.grounds[0].2).color);
    }

    #[test]
    fn a_block_fills_its_part_of_the_place() {
        let parts = |letter| block(letter).map(|(parts, _)| parts);
        assert_eq!(parts('█'), Some(vec![Rect::new(0.0, 0.0, 8.0, 8.0)]));
        assert_eq!(parts('▂'), Some(vec![Rect::new(0.0, 6.0, 8.0, 8.0)]));
        assert_eq!(parts('▌'), Some(vec![Rect::new(0.0, 0.0, 4.0, 8.0)]));
        assert_eq!(parts('▚'), Some(vec![Rect::new(0.0, 0.0, 4.0, 4.0), Rect::new(4.0, 4.0, 8.0, 8.0)]));
        assert_eq!((parts('│'), parts('■')), (None, None));
    }

    #[test]
    fn the_mouse_points_at_a_character_or_the_nearest_one() {
        let grid = Term::new(Config::default(), &Size { columns: 20, rows: 3 }, VoidListener);
        let place = |x, y| {
            let (place, side) = place_of(&grid, Point::new(MARGIN.0 + x, MARGIN.1 + y));
            (place.column.0, place.line.0, side)
        };
        assert_eq!(place(17.0, 17.0), (2, 1, Side::Left));
        assert_eq!(place(23.0, 17.0), (2, 1, Side::Right));
        assert_eq!(place(-9.0, -9.0), (0, 0, Side::Left));
        assert_eq!(place(900.0, 900.0), (19, 2, Side::Right));
    }
}
