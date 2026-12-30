//! The colors, type and measures of the window, and its small controls.
//!
//! A style reads the colors through [`App::colors`], so a change of theme
//! reaches everything that is open without making it anew.

use alacritty_terminal::vte::ansi::NamedColor;
use floem::context::PaintCx;
use floem::kurbo::{ParamCurve, PathSeg, Shape, Stroke};
use floem::prelude::*;
use floem::style::{BoxShadow, Style, TextOverflow};
use floem::taffy::Overflow;
use floem::text::{FONT_CONTEXT, FontWeight, OverflowWrap, WordBreak};
use floem::views::scroll::{ScrollClass, ScrollHandleClass, ScrollTrackClass};
use floem::views::{Canvas, PlaceholderTextClass};
use floem::window::Theme;

use crate::app::App;
use crate::file_icons;
use crate::git::What;

pub const TITLE_BAR: f64 = 46.0;
/// The header of the explorer and the row of tabs.
pub const STRIP: f64 = 40.0;
pub const FOOTER: f64 = 26.0;
/// Around the panes and between them.
pub const GAP: f64 = 8.0;
/// The corners of a pane.
const ROUND: f64 = 12.0;

/// What the packaged font lacks comes from the system's own.
pub const INTERFACE: &str = "eXposition Sans, Segoe UI, Segoe UI Symbol, sans-serif";
pub const CODE: &str = "Cascadia Code, Cascadia Mono, Consolas, monospace";
/// Without ligatures, as each character has a place of its own. The signs that
/// programs like to draw with are only in the font for symbols.
pub const TERMINAL: &str = "Cascadia Mono, Consolas, Segoe UI Symbol, monospace";
/// Characters that take two places. That font has pictures as well, without color.
pub const TERMINAL_WIDE: &str = "Segoe UI Emoji, Cascadia Mono, Consolas, Segoe UI Symbol, monospace";

#[derive(Clone, Copy)]
pub struct Colors {
    pub window: Color,
    pub explorer: Color,
    pub editor: Color,
    /// Menus, dialogs and notices.
    pub raised: Color,
    pub tooltip: Color,
    pub on_tooltip: Color,

    pub text: Color,
    pub muted: Color,
    pub subtle: Color,

    /// Around a pane.
    pub ring: Color,
    /// Below a header.
    pub rule: Color,
    /// Around what is raised.
    pub border: Color,
    /// Around a button, and the grip between two panes.
    pub strong_border: Color,
    pub shadow: Color,

    pub hover: Color,
    pub selected: Color,
    pub focus: Color,
    pub primary: Color,
    pub primary_hover: Color,
    pub on_primary: Color,
    /// The line under a tab, and a grip that is held.
    pub accent: Color,
    pub accent_text: Color,

    pub selection: Color,
    pub current_line: Color,
    pub scrollbar: Color,

    pub good: Color,
    pub warning: Color,
    pub warning_back: Color,
    pub warning_border: Color,
    pub close: Color,

    /// What a terminal calls black, red, green, yellow, blue, magenta, cyan and
    /// white, and then the bright ones.
    ansi: [Color; 16],
}

impl Colors {
    /// One of the 256 colors of a terminal, or of those that come after them.
    pub fn terminal(&self, index: usize) -> Color {
        const TEXT: usize = NamedColor::Foreground as usize;
        const GROUND: usize = NamedColor::Background as usize;
        const DIM: usize = NamedColor::DimBlack as usize;
        const DIM_END: usize = NamedColor::DimWhite as usize;
        let level = |step: usize| if step == 0 { 0 } else { 55 + 40 * step as u8 };
        match index {
            0..16 => self.ansi[index],
            16..232 => {
                let color = index - 16;
                Color::from_rgb8(level(color / 36), level(color / 6 % 6), level(color % 6))
            }
            232..=255 => {
                let gray = 8 + 10 * (index - 232) as u8;
                Color::from_rgb8(gray, gray, gray)
            }
            GROUND => self.editor,
            DIM..=DIM_END => self.ansi[index - DIM].with_alpha(FAINT),
            TEXT.. => self.text,
        }
    }

    /// The letter of a changed file.
    pub fn change(&self, what: What) -> Color {
        match what {
            What::Modified => self.warning,
            What::Added | What::Untracked => self.good,
            What::Deleted | What::Conflict => self.ansi[1],
            What::Renamed => self.ansi[6],
        }
    }

    /// Behind a line that was added or removed.
    pub fn changed_line(&self, is_added: bool) -> Color {
        if is_added { self.good.with_alpha(0.13) } else { self.ansi[1].with_alpha(0.16) }
    }

    /// The same behind text. White is white there, also in the light theme, which
    /// has to darken it as the color of a letter.
    pub fn terminal_ground(&self, index: usize) -> Color {
        match index {
            7 => LIGHT.selected,
            15 => LIGHT.explorer,
            _ => self.terminal(index),
        }
    }

    /// White, black and plain text on one of those. A program cannot know how light
    /// the color is here, so this is what reads best.
    pub fn terminal_text_on(ground: Color) -> Color {
        if ground.discard_alpha().relative_luminance() > 0.19 { LIGHT.text } else { DARK.ansi[15] }
    }
}

/// How much is left of a color that a program wants faint.
pub const FAINT: f32 = 0.6;

const fn rgb(hex: u32) -> Color {
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const fn rgba(hex: u32, alpha: u8) -> Color {
    Color::from_rgba8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, alpha)
}

/// The colors of the first look, Slate Blue. The others start from them.
const DARK: Colors = Colors {
    window: rgb(0x141516),
    explorer: rgb(0x1b1c1f),
    editor: rgb(0x1f2022),
    raised: rgb(0x27282b),
    tooltip: rgb(0x3c3e42),
    on_tooltip: rgb(0xf4f5f5),
    text: rgb(0xe4e5e7),
    muted: rgb(0xabaeb4),
    subtle: rgb(0x969aa1),
    ring: rgba(0xffffff, 12),
    rule: rgb(0x242527),
    border: rgb(0x2d2e31),
    strong_border: rgb(0x737780),
    shadow: rgba(0x000000, 130),
    hover: rgb(0x2b2c2f),
    selected: rgb(0x333438),
    focus: rgb(0x7199d6),
    primary: rgb(0x5974a0),
    primary_hover: rgb(0x536c95),
    on_primary: Color::WHITE,
    accent: rgb(0x7f9fcf),
    accent_text: rgb(0xa4bde1),
    selection: rgb(0x2f4260),
    current_line: rgba(0xffffff, 8),
    scrollbar: rgba(0x969aa1, 77),
    good: rgb(0xb3d495),
    warning: rgb(0xe4cc8b),
    warning_back: rgb(0x2c271c),
    warning_border: rgb(0x554d34),
    close: rgb(0xb42d31),
    ansi: [
        rgb(0x33353a),
        rgb(0xe07b80),
        rgb(0x8fc17a),
        rgb(0xd9b96c),
        rgb(0x79a5e3),
        rgb(0xc590d9),
        rgb(0x68bcc7),
        rgb(0xc9ccd1),
        rgb(0x858a93),
        rgb(0xf0959a),
        rgb(0xb3d495),
        rgb(0xf0d58f),
        rgb(0xa4bde1),
        rgb(0xdcb0ea),
        rgb(0x92d6df),
        rgb(0xf4f5f5),
    ],
};

const LIGHT: Colors = Colors {
    window: rgb(0xe8e9ea),
    explorer: rgb(0xf4f4f5),
    editor: rgb(0xffffff),
    raised: rgb(0xffffff),
    tooltip: rgb(0x1c1e21),
    on_tooltip: rgb(0xf4f5f5),
    text: rgb(0x1c1d20),
    muted: rgb(0x484b52),
    subtle: rgb(0x5b5e66),
    ring: rgba(0x000000, 18),
    rule: rgb(0xe8e8ea),
    border: rgb(0xdadbde),
    strong_border: rgb(0x7e828a),
    shadow: rgba(0x10141c, 48),
    hover: rgb(0xe7e8e9),
    selected: rgb(0xdcdddf),
    focus: rgb(0x3d6fc4),
    primary: rgb(0x46638f),
    primary_hover: rgb(0x3f5a83),
    on_primary: Color::WHITE,
    accent: rgb(0x46638f),
    accent_text: rgb(0x3a5784),
    selection: rgb(0xcfdbec),
    current_line: rgba(0x10141c, 12),
    scrollbar: rgba(0x5b5e66, 82),
    good: rgb(0x30631b),
    warning: rgb(0x725207),
    warning_back: rgb(0xf8f6f2),
    warning_border: rgb(0xe2dbcb),
    close: rgb(0xb03035),
    ansi: [
        rgb(0x1c1d20),
        rgb(0xb03035),
        rgb(0x30631b),
        rgb(0x725207),
        rgb(0x2b5fae),
        rgb(0x8a3a9f),
        rgb(0x11666f),
        rgb(0x5b5e66),
        rgb(0x6e727a),
        rgb(0xc9403f),
        rgb(0x3f7d26),
        rgb(0x8f6a0c),
        rgb(0x3d6fc4),
        rgb(0x9f4fb5),
        rgb(0x1a7c87),
        rgb(0x484b52),
    ],
};

/// The same with another accent: primary, the same under the pointer, what is on it,
/// accent, its text, selection and focus.
const fn accented(colors: Colors, hex: [u32; 7]) -> Colors {
    let [primary, primary_hover, on_primary, accent, accent_text, selection, focus] = hex;
    Colors {
        primary: rgb(primary),
        primary_hover: rgb(primary_hover),
        on_primary: rgb(on_primary),
        accent: rgb(accent),
        accent_text: rgb(accent_text),
        selection: rgb(selection),
        focus: rgb(focus),
        ..colors
    }
}

const VIOLET_DARK: Colors = Colors {
    window: rgb(0x101014),
    explorer: rgb(0x18181f),
    editor: rgb(0x1d1c24),
    raised: rgb(0x26242f),
    tooltip: rgb(0x3d394b),
    text: rgb(0xe9e7f0),
    muted: rgb(0xb0adbb),
    subtle: rgb(0x9c98a8),
    rule: rgb(0x25232d),
    border: rgb(0x312e3c),
    strong_border: rgb(0x787386),
    hover: rgb(0x2d2939),
    selected: rgb(0x353047),
    scrollbar: rgba(0x9c98a8, 77),
    ..accented(DARK, [0x9475eb, 0xa98cf5, 0x101014, 0xb99aff, 0xb99aff, 0x3a2c60, 0xb99aff])
};

const VIOLET_LIGHT: Colors = Colors {
    window: rgb(0xe9e7f0),
    explorer: rgb(0xf4f2f9),
    tooltip: rgb(0x1d1c24),
    text: rgb(0x101014),
    muted: rgb(0x494654),
    subtle: rgb(0x5c5868),
    rule: rgb(0xe9e7f0),
    border: rgb(0xdbd7e6),
    strong_border: rgb(0x807b8e),
    hover: rgb(0xe8e5f2),
    selected: rgb(0xdfd9ee),
    scrollbar: rgba(0x5c5868, 82),
    ..accented(LIGHT, [0x6446ac, 0x52378f, 0xffffff, 0x6446ac, 0x573696, 0xe3d9fc, 0x6446ac])
};

/// A pair of colors, for dark and for light.
pub struct Accent {
    /// Also how it is remembered.
    pub name: &'static str,
    dark: Colors,
    light: Colors,
}

impl Accent {
    pub fn colors(&self, theme: Theme) -> &Colors {
        match theme {
            Theme::Dark => &self.dark,
            Theme::Light => &self.light,
        }
    }

    pub fn named(name: &str) -> Option<&'static Self> {
        ACCENTS.iter().find(|accent| accent.name == name)
    }
}

/// The first is for those who never chose, the second is what there was before.
pub static ACCENTS: [Accent; 6] = [
    Accent { name: "Electric Violet", dark: VIOLET_DARK, light: VIOLET_LIGHT },
    Accent { name: "Slate Blue", dark: DARK, light: LIGHT },
    Accent {
        name: "Cyan",
        dark: accented(DARK, [0x45c5e3, 0x67d9ee, 0x101014, 0x5dd6ed, 0x82e3f2, 0x164558, 0x5dd6ed]),
        light: accented(LIGHT, [0x00677d, 0x005367, 0xffffff, 0x007891, 0x005c70, 0xc4edf6, 0x00708c]),
    },
    Accent {
        name: "Emerald",
        dark: accented(DARK, [0x4dc59a, 0x70d9ab, 0x101014, 0x62d9a9, 0x83e1b9, 0x163f34, 0x63d9ab]),
        light: accented(LIGHT, [0x086747, 0x085339, 0xffffff, 0x087754, 0x075a43, 0xc6efdd, 0x09704b]),
    },
    Accent {
        name: "Amber",
        dark: accented(DARK, [0xf1af4e, 0xf7c26b, 0x101014, 0xf4ba61, 0xf7cc89, 0x513716, 0xf5b75a]),
        light: accented(LIGHT, [0x8e4d09, 0x763c08, 0xffffff, 0x985507, 0x784109, 0xfce4be, 0x955006]),
    },
    Accent {
        name: "Rose",
        dark: accented(DARK, [0xf284ab, 0xf8a2c1, 0x101014, 0xf996b7, 0xffadcb, 0x51283d, 0xff97be]),
        light: accented(LIGHT, [0xa32d5d, 0x88244d, 0xffffff, 0xaf3766, 0x8a244e, 0xfbd5e6, 0xa03261]),
    },
];

pub fn register_fonts() {
    let mut fonts = FONT_CONTEXT.lock();
    for font in [
        include_bytes!("../assets/fonts/eXpositionSans-Regular.ttf").as_slice(),
        include_bytes!("../assets/fonts/eXpositionSans-Medium.ttf").as_slice(),
        include_bytes!("../assets/fonts/eXpositionSans-Semibold.ttf").as_slice(),
    ] {
        fonts.collection.register_fonts(font.to_vec().into(), None);
    }
}

/// What all of the window inherits.
pub fn window(c: &'static Colors) -> Style {
    Style::new()
        // As a shadow it reaches a pixel over the edges. There is nothing below that may shine through there.
        .apply_box_shadows(vec![BoxShadow::new().color(c.window).spread(1.0)])
        .color(c.text)
        .font_family(INTERFACE.to_owned())
        .font_size(13.0)
        .selectable(false)
        .class(LabelClass, |s| s.focus_none())
        .class(PlaceholderTextClass, |s| s.color(c.subtle))
        .class(ScrollClass, |s| s.scrollbar_width(6.0))
        .class(ScrollTrackClass, |s| s.background(Color::TRANSPARENT))
        .class(ScrollHandleClass, |s| s.background(c.scrollbar).border_radius(3.0))
}

/// With room for its [`outline`].
pub fn pane(fill: Color) -> Style {
    Style::new().background(fill).padding(1.0).border_radius(ROUND).min_width(0.0).min_height(0.0)
}

/// The line around a pane. A border looks the same, but takes the graphics card through all that is inside of it as
/// well, each time the window is drawn. So this is its sides and its corners, one by one.
pub fn outline(app: App) -> impl IntoView {
    let paint = move |cx: &mut PaintCx, _| {
        let (color, line) = (app.colors().ring, Stroke::new(1.0));
        let around = cx.layout_rect_local.inset(-0.5).to_rounded_rect(ROUND - 0.5);
        for part in around.path_segments(0.01) {
            match part {
                // A corner has round ends, which are half as long as the line is wide.
                PathSeg::Line(side) if side.length() > 1.0 => {
                    let end = 0.5 / side.length();
                    cx.stroke(&side.subsegment(end..1.0 - end), color, &line);
                }
                PathSeg::Line(_) => {}
                corner => cx.stroke(&corner, color, &line),
            }
        }
    };
    Canvas::new(paint).style(|s| s.absolute().inset(0.0).pointer_events_none())
}

/// Floats above the panes.
pub fn raised(c: &Colors) -> Style {
    let shadow = BoxShadow::new().color(c.shadow).blur_radius(20.0).spread(-6.0).top_offset(6.0).bottom_offset(-6.0);
    Style::new()
        .background(c.raised)
        .border(1.0)
        .border_color(c.border)
        .border_radius(10.0)
        .apply_box_shadows(vec![shadow])
}

pub fn input(c: &Colors) -> Style {
    let focus = c.focus;
    Style::new()
        .height(28.0)
        .padding_horiz(8.0)
        .items_center()
        .background(c.window)
        .border(1.0)
        .border_color(c.border)
        .border_radius(7.0)
        .cursor_color(c.text)
        .set(floem::style::SelectionColor, floem::peniko::Brush::Solid(c.selection))
        .focus(move |s| s.border_color(focus))
}

/// Shows where the keyboard is once it is used to get around.
pub fn focus_ring(c: &Colors) -> Style {
    let color = c.focus;
    Style::new().focus_visible(move |s| s.outline(2.0).outline_color(color))
}

/// A square or a row that can be pressed.
fn pressable(c: &Colors) -> Style {
    let (hover, pressed) = (c.hover, c.selected);
    Style::new()
        .items_center()
        .flex_shrink(0.0)
        .hover(move |s| s.background(hover))
        .active(move |s| s.background(pressed))
        .apply(focus_ring(c))
}

pub fn semibold() -> Style {
    Style::new().font_weight(FontWeight::SEMI_BOLD)
}

/// Text that gives way when there is no room for it.
pub fn shortened() -> Style {
    Style::new().min_width(0.0).text_ellipsis()
}

/// Text that goes on in the next line. A long path has no space to do that at.
pub fn wrapped() -> Style {
    let (overflow_wrap, word_break) = (OverflowWrap::Anywhere, WordBreak::Normal);
    Style::new().min_width(0.0).text_overflow(TextOverflow::Wrap { overflow_wrap, word_break })
}

pub mod icons {
    macro_rules! icons {
        ($($name:ident $file:literal)*) => {
            $(pub const $name: &str = include_str!(concat!("../assets/icons/", $file, ".svg"));)*
        };
    }
    icons! {
        CHECK "check"
        CLOSE "x"
        DOWN "chevron-down"
        DOWN_TO "arrow-down-to-line"
        FILE_ADD "file-plus"
        FOLDER "folder"
        FOLDER_ADD "folder-plus"
        FOLDER_OPEN "folder-open"
        BRANCH "git-branch"
        LINK "link"
        MAXIMIZE "square"
        MINIMIZE "minus"
        MOON "moon"
        MORE "ellipsis"
        PANEL "panel-bottom"
        PLUS "plus"
        REFRESH "refresh-cw"
        REOPEN "history"
        RESTORE "copy"
        RIGHT "chevron-right"
        SEARCH "search"
        SIDEBAR "panel-left"
        SUN "sun"
        TERMINAL "square-terminal"
        UP "chevron-up"
        UP_TO "arrow-up-to-line"
        WARNING "warning"
    }
}

/// An icon in a square of this size, in the color of the text around it unless
/// `color` says otherwise.
pub fn icon(
    app: App,
    svg: impl Fn() -> &'static str + 'static,
    size: f64,
    color: impl Fn(&Colors) -> Color + 'static,
) -> impl IntoView {
    Svg::new(svg).style(move |s| {
        // The picture itself is 24 wide, and a list would scroll to all of it.
        let s = s.size(size, size).flex_shrink(0.0).overflow_x(Overflow::Hidden).overflow_y(Overflow::Hidden);
        s.color(color(app.colors()))
    })
}

/// What kind of file this is, by its name, also after that changes. The picture keeps its
/// own colors, and most are the same in both themes.
pub fn file_icon(app: App, name: impl Fn() -> String + 'static) -> impl IntoView {
    Svg::new(move || file_icons::lookup(&name()).svg(app.theme.get() == Theme::Light))
        .style(|s| s.size(16.0, 16.0).flex_shrink(0.0).overflow_x(Overflow::Hidden).overflow_y(Overflow::Hidden))
}

/// A dot in the color of an accent.
pub fn swatch(app: App, accent: impl Fn() -> &'static Accent + 'static) -> impl IntoView {
    Empty::new().style(move |s| {
        let fill = accent().colors(app.theme.get()).primary;
        s.size(12.0, 12.0).flex_shrink(0.0).border_radius(6.0).background(fill)
    })
}

pub fn tip<T: Into<String>>(
    app: App,
    view: impl IntoView + 'static,
    text: impl Fn() -> T + 'static,
) -> floem::views::Tooltip {
    Tooltip::new(view, move || {
        Label::new(text().into()).style(move |s| {
            let c = app.colors();
            s.background(c.tooltip)
                .color(c.on_tooltip)
                .font_family(INTERFACE.to_owned())
                .font_size(12.0)
                .font_weight(FontWeight::MEDIUM)
                .padding_horiz(8.0)
                .padding_vert(5.0)
                .border_radius(7.0)
        })
    })
}

/// A quiet square with an icon.
pub fn icon_button<T: Into<String>>(
    app: App,
    svg: impl Fn() -> &'static str + 'static,
    name: impl Fn() -> T + Copy + 'static,
    action: impl Fn() + 'static,
) -> impl IntoView {
    quiet_button(app, icon(app, svg, 16.0, |c| c.muted), name, action)
}

/// `name` is its tooltip, and what a screen reader says. The keyboard stays where it
/// was, unless `action` moves it.
pub fn quiet_button<T: Into<String>>(
    app: App,
    sign: impl IntoView + 'static,
    name: impl Fn() -> T + Copy + 'static,
    action: impl Fn() + 'static,
) -> impl IntoView {
    let button = Button::new()
        .children(sign)
        .on_click(move |_| {
            app.return_keyboard();
            action();
        })
        .semantics(move |node| node.set_label(name().into()))
        .style(move |s| s.apply(pressable(app.colors())).size(28.0, 28.0).justify_center().border_radius(7.0));
    tip(app, button, name).style(|s| s.flex_shrink(0.0))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Weight {
    /// The one that most people want.
    Primary,
    Plain,
    /// One in a bar.
    Quiet,
}

pub fn button(app: App, label: impl Into<String>, weight: Weight, action: impl Fn() + 'static) -> Button {
    Button::new()
        .children(Label::new(label.into()).style(|s| s.apply(shortened())))
        .on_click(move |_| action())
        .style(move |s| s.apply(weighty(app.colors(), weight)).max_width_full())
}

/// How a button with words looks, for one whose words or weight change.
pub fn weighty(c: &Colors, weight: Weight) -> Style {
    let s = pressable(c)
        .height(28.0)
        .padding_horiz(10.0)
        .justify_center()
        .border_radius(7.0)
        .font_size(12.5)
        .font_weight(FontWeight::MEDIUM);
    match weight {
        Weight::Primary => s
            .background(c.primary)
            .color(c.on_primary)
            .hover(|s| s.background(c.primary_hover))
            .active(|s| s.background(c.primary_hover)),
        Weight::Plain => s.background(c.raised).border(1.0).border_color(c.strong_border.with_alpha(0.55)),
        Weight::Quiet => s,
    }
}

/// A row that does something, over the whole width of what it is in.
pub fn row_button(app: App, height: f64, action: impl Fn() + 'static) -> Button {
    Button::new().on_click(move |_| action()).style(move |s| {
        let c = app.colors();
        s.apply(pressable(c)).width_full().height(height).padding_horiz(8.0).gap(8.0).border_radius(7.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_can_be_read_in_every_accent() {
        let light = |color: Color| color.discard_alpha().relative_luminance() + 0.05;
        let over = |color: Color, ground: Color| {
            let (part, color, ground) = (color.components[3], color.components, ground.components);
            let mix = |at: usize| color[at] * part + ground[at] * (1.0 - part);
            Color::new([mix(0), mix(1), mix(2), 1.0])
        };
        let contrast = |one: Color, other: Color| light(one).max(light(other)) / light(one).min(light(other));
        for (accent, theme) in ACCENTS.iter().flat_map(|accent| [(accent, Theme::Dark), (accent, Theme::Light)]) {
            let c = accent.colors(theme);
            let grounds = [c.window, c.explorer, c.editor, c.raised, c.hover, c.selected];
            let pairs = grounds.iter().flat_map(|ground| {
                [("text", c.text, 7.0), ("muted", c.muted, 4.5), ("subtle", c.subtle, 4.0), ("focus", c.focus, 3.0)]
                    .map(|(what, color, least)| (what, color, *ground, least))
            });
            let others = [
                ("button", c.on_primary, c.primary, 4.5),
                ("button under the pointer", c.on_primary, c.primary_hover, 4.5),
                ("selection", c.text, c.selection, 7.0),
                ("accent", c.accent, c.editor, 3.0),
                ("tooltip", c.on_tooltip, c.tooltip, 4.5),
                ("trusted", c.good, c.explorer, 4.5),
                ("modified", c.change(What::Modified), c.explorer, 4.5),
                ("deleted", c.change(What::Deleted), c.explorer, 4.5),
                ("renamed", c.change(What::Renamed), c.explorer, 4.5),
                ("added line", c.text, over(c.changed_line(true), c.editor), 7.0),
                ("removed line", c.text, over(c.changed_line(false), c.editor), 7.0),
                ("number of a line", c.subtle, over(c.changed_line(false), c.editor), 3.5),
                ("warning", c.warning, c.warning_back, 4.5),
            ];
            for (what, color, ground, least) in pairs.chain(others) {
                let found = contrast(color, ground);
                assert!(found >= least, "{what} in {} {theme:?}: {found:.2} on {ground:?}", accent.name);
            }
        }
    }

    /// Every color of every look, written down once more. The first of a pair is the dark one.
    #[test]
    fn every_look_keeps_its_colors() {
        const LOOKS: [(&str, [&str; 2]); 6] = [
            (
                "Electric Violet",
                [
                    "101014 18181f 1d1c24 26242f 3d394b f4f5f5 e9e7f0 b0adbb 9c98a8 ffffff0c 25232d 312e3c 787386 2d2939 \
                     353047 b99aff 9475eb a98cf5 101014 b99aff b99aff 3a2c60 ffffff08 9c98a84d b3d495 e4cc8b 2c271c \
                     554d34 b42d31",
                    "e9e7f0 f4f2f9 ffffff ffffff 1d1c24 f4f5f5 101014 494654 5c5868 00000012 e9e7f0 dbd7e6 807b8e e8e5f2 \
                     dfd9ee 6446ac 6446ac 52378f ffffff 6446ac 573696 e3d9fc 10141c0c 5c586852 30631b 725207 f8f6f2 \
                     e2dbcb b03035",
                ],
            ),
            (
                "Slate Blue",
                [
                    "141516 1b1c1f 1f2022 27282b 3c3e42 f4f5f5 e4e5e7 abaeb4 969aa1 ffffff0c 242527 2d2e31 737780 2b2c2f \
                     333438 7199d6 5974a0 536c95 ffffff 7f9fcf a4bde1 2f4260 ffffff08 969aa14d b3d495 e4cc8b 2c271c \
                     554d34 b42d31",
                    "e8e9ea f4f4f5 ffffff ffffff 1c1e21 f4f5f5 1c1d20 484b52 5b5e66 00000012 e8e8ea dadbde 7e828a e7e8e9 \
                     dcdddf 3d6fc4 46638f 3f5a83 ffffff 46638f 3a5784 cfdbec 10141c0c 5b5e6652 30631b 725207 f8f6f2 \
                     e2dbcb b03035",
                ],
            ),
            (
                "Cyan",
                [
                    "141516 1b1c1f 1f2022 27282b 3c3e42 f4f5f5 e4e5e7 abaeb4 969aa1 ffffff0c 242527 2d2e31 737780 2b2c2f \
                     333438 5dd6ed 45c5e3 67d9ee 101014 5dd6ed 82e3f2 164558 ffffff08 969aa14d b3d495 e4cc8b 2c271c \
                     554d34 b42d31",
                    "e8e9ea f4f4f5 ffffff ffffff 1c1e21 f4f5f5 1c1d20 484b52 5b5e66 00000012 e8e8ea dadbde 7e828a e7e8e9 \
                     dcdddf 00708c 00677d 005367 ffffff 007891 005c70 c4edf6 10141c0c 5b5e6652 30631b 725207 f8f6f2 \
                     e2dbcb b03035",
                ],
            ),
            (
                "Emerald",
                [
                    "141516 1b1c1f 1f2022 27282b 3c3e42 f4f5f5 e4e5e7 abaeb4 969aa1 ffffff0c 242527 2d2e31 737780 2b2c2f \
                     333438 63d9ab 4dc59a 70d9ab 101014 62d9a9 83e1b9 163f34 ffffff08 969aa14d b3d495 e4cc8b 2c271c \
                     554d34 b42d31",
                    "e8e9ea f4f4f5 ffffff ffffff 1c1e21 f4f5f5 1c1d20 484b52 5b5e66 00000012 e8e8ea dadbde 7e828a e7e8e9 \
                     dcdddf 09704b 086747 085339 ffffff 087754 075a43 c6efdd 10141c0c 5b5e6652 30631b 725207 f8f6f2 \
                     e2dbcb b03035",
                ],
            ),
            (
                "Amber",
                [
                    "141516 1b1c1f 1f2022 27282b 3c3e42 f4f5f5 e4e5e7 abaeb4 969aa1 ffffff0c 242527 2d2e31 737780 2b2c2f \
                     333438 f5b75a f1af4e f7c26b 101014 f4ba61 f7cc89 513716 ffffff08 969aa14d b3d495 e4cc8b 2c271c \
                     554d34 b42d31",
                    "e8e9ea f4f4f5 ffffff ffffff 1c1e21 f4f5f5 1c1d20 484b52 5b5e66 00000012 e8e8ea dadbde 7e828a e7e8e9 \
                     dcdddf 955006 8e4d09 763c08 ffffff 985507 784109 fce4be 10141c0c 5b5e6652 30631b 725207 f8f6f2 \
                     e2dbcb b03035",
                ],
            ),
            (
                "Rose",
                [
                    "141516 1b1c1f 1f2022 27282b 3c3e42 f4f5f5 e4e5e7 abaeb4 969aa1 ffffff0c 242527 2d2e31 737780 2b2c2f \
                     333438 ff97be f284ab f8a2c1 101014 f996b7 ffadcb 51283d ffffff08 969aa14d b3d495 e4cc8b 2c271c \
                     554d34 b42d31",
                    "e8e9ea f4f4f5 ffffff ffffff 1c1e21 f4f5f5 1c1d20 484b52 5b5e66 00000012 e8e8ea dadbde 7e828a e7e8e9 \
                     dcdddf a03261 a32d5d 88244d ffffff af3766 8a244e fbd5e6 10141c0c 5b5e6652 30631b 725207 f8f6f2 \
                     e2dbcb b03035",
                ],
            ),
        ];
        /// The shadow and the sixteen of a terminal, which no accent changes.
        const OWN: [&str; 2] = [
            "00000082 33353a e07b80 8fc17a d9b96c 79a5e3 c590d9 68bcc7 c9ccd1 858a93 f0959a b3d495 f0d58f a4bde1 \
             dcb0ea 92d6df f4f5f5",
            "10141c30 1c1d20 b03035 30631b 725207 2b5fae 8a3a9f 11666f 5b5e66 6e727a c9403f 3f7d26 8f6a0c 3d6fc4 \
             9f4fb5 1a7c87 484b52",
        ];
        let written = |colors: &[Color]| {
            let written = colors.iter().map(|color| {
                let color = color.to_rgba8();
                let clear = if color.a == 255 { String::new() } else { format!("{:02x}", color.a) };
                format!("{:02x}{:02x}{:02x}{clear}", color.r, color.g, color.b)
            });
            written.collect::<Vec<_>>().join(" ")
        };
        assert_eq!(ACCENTS.each_ref().map(|accent| accent.name), LOOKS.map(|(name, _)| name));
        for (accent, (name, looks)) in ACCENTS.iter().zip(LOOKS) {
            for (theme, look, own) in [(Theme::Dark, looks[0], OWN[0]), (Theme::Light, looks[1], OWN[1])] {
                let c = accent.colors(theme);
                let grounds = [c.window, c.explorer, c.editor, c.raised, c.tooltip, c.on_tooltip];
                let texts = [c.text, c.muted, c.subtle];
                let lines = [c.ring, c.rule, c.border, c.strong_border];
                let marks = [c.hover, c.selected, c.focus];
                let accents = [c.primary, c.primary_hover, c.on_primary, c.accent, c.accent_text, c.selection];
                let others = [c.current_line, c.scrollbar];
                let states = [c.good, c.warning, c.warning_back, c.warning_border, c.close];
                let all = [&grounds[..], &texts, &lines, &marks, &accents, &others, &states].concat();
                assert_eq!(written(&all), look, "{name}, {theme:?}");
                assert_eq!(written(&[&[c.shadow][..], &c.ansi].concat()), own, "{name}, {theme:?}");
            }
        }
    }
}
