use floem::prelude::*;

/// The colors that mean the same in every program, for one theme and one accent. A program
/// has its own beside them.
#[derive(Clone, Copy)]
pub struct Palette {
    /// Behind the panes, and in a field to write in.
    pub window: Color,
    /// A pane beside the work area, such as a list of files.
    pub side_pane: Color,
    /// A pane of the work area.
    pub pane: Color,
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
    /// Below what is raised. Here programs differ, so one with another shadow sets its own, as
    /// in `Palette { shadow, ..DARK }`.
    pub shadow: Color,
    /// Around a button, and the grip between two panes.
    pub strong_border: Color,

    /// Under the pointer.
    pub hover: Color,
    /// A row that is chosen, and what is pressed.
    pub selected: Color,
    /// Around what has the keyboard.
    pub focus: Color,
    /// The button that most people want.
    pub primary: Color,
    pub primary_hover: Color,
    pub on_primary: Color,
    /// The line under a tab, and a grip that is held.
    pub accent_line: Color,
    pub accent_text: Color,

    /// Behind selected text.
    pub selection: Color,
    pub current_line: Color,
    pub scrollbar: Color,

    pub good: Color,
    pub warning: Color,
    pub warning_back: Color,
    pub warning_border: Color,
    /// The button that closes the window, under the pointer.
    pub close: Color,
}

pub const fn rgb(hex: u32) -> Color {
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const fn rgba(hex: u32, alpha: u8) -> Color {
    Color::from_rgba8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, alpha)
}

pub static DARK: Palette = Palette {
    window: rgb(0x141516),
    side_pane: rgb(0x1b1c1f),
    pane: rgb(0x1f2022),
    raised: rgb(0x27282b),
    tooltip: rgb(0x3c3e42),
    on_tooltip: rgb(0xf4f5f5),
    text: rgb(0xe4e5e7),
    muted: rgb(0xabaeb4),
    subtle: rgb(0x969aa1),
    ring: rgba(0xffffff, 12),
    rule: rgb(0x242527),
    border: rgb(0x2d2e31),
    shadow: rgba(0x000000, 130),
    strong_border: rgb(0x737780),
    hover: rgb(0x2b2c2f),
    selected: rgb(0x333438),
    focus: rgb(0x7199d6),
    primary: rgb(0x5974a0),
    primary_hover: rgb(0x536c95),
    on_primary: Color::WHITE,
    accent_line: rgb(0x7f9fcf),
    accent_text: rgb(0xa4bde1),
    selection: rgb(0x2f4260),
    current_line: rgba(0xffffff, 8),
    scrollbar: rgba(0x969aa1, 77),
    good: rgb(0xb3d495),
    warning: rgb(0xe4cc8b),
    warning_back: rgb(0x2c271c),
    warning_border: rgb(0x554d34),
    close: rgb(0xb42d31),
};

pub static LIGHT: Palette = Palette {
    window: rgb(0xe8e9ea),
    side_pane: rgb(0xf4f4f5),
    pane: rgb(0xffffff),
    raised: rgb(0xffffff),
    tooltip: rgb(0x1c1e21),
    on_tooltip: rgb(0xf4f5f5),
    text: rgb(0x1c1d20),
    muted: rgb(0x484b52),
    subtle: rgb(0x5b5e66),
    ring: rgba(0x000000, 18),
    rule: rgb(0xe8e8ea),
    border: rgb(0xdadbde),
    shadow: rgba(0x10141c, 48),
    strong_border: rgb(0x7e828a),
    hover: rgb(0xe7e8e9),
    selected: rgb(0xdcdddf),
    focus: rgb(0x3d6fc4),
    primary: rgb(0x46638f),
    primary_hover: rgb(0x3f5a83),
    on_primary: Color::WHITE,
    accent_line: rgb(0x46638f),
    accent_text: rgb(0x3a5784),
    selection: rgb(0xcfdbec),
    current_line: rgba(0x10141c, 12),
    scrollbar: rgba(0x5b5e66, 82),
    good: rgb(0x30631b),
    warning: rgb(0x725207),
    warning_back: rgb(0xf8f6f2),
    warning_border: rgb(0xe2dbcb),
    close: rgb(0xb03035),
};

thread_local! {
    // It belongs to no view, so that it outlives every one.
    static PALETTE: RwSignal<&'static Palette> = Scope::new().create_rw_signal(&DARK);
}

/// The colors in use. Read inside of a style or while painting, they follow a change by
/// themselves, and nothing is made anew.
pub fn palette() -> &'static Palette {
    PALETTE.with(|palette| palette.get())
}

pub fn set_palette(palette: &'static Palette) {
    PALETTE.with(|now| now.set(palette));
}

#[cfg(test)]
mod tests {
    use floem::headless::HeadlessHarness;
    use floem::peniko::Brush;
    use floem::style::Background;

    use super::*;

    #[test]
    fn what_is_open_follows_a_change_of_the_palette() {
        let mut window =
            HeadlessHarness::open(|_| Empty::new().style(|s| s.background(palette().window)), (100.0, 100.0));
        let view = window.root_id().children()[0];
        for (colors, name) in [(&LIGHT, "light"), (&DARK, "dark"), (&LIGHT, "light again")] {
            set_palette(colors);
            window.settle().unwrap();
            assert_eq!(window.computed_style(view).get(Background), Some(Brush::Solid(colors.window)), "{name}");
        }
    }
}
