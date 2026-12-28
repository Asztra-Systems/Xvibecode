//! What keys, the mouse and the clipboard are to a shell: the sequences that xterm
//! sends for them, which every terminal program knows.

use alacritty_terminal::term::TermMode;
use floem::prelude::*;

/// What a key sends. Nothing for one that is not for the shell.
pub fn key(pressed: &KeyboardEvent, mode: TermMode) -> Option<Vec<u8>> {
    let held = pressed.modifiers;
    let (shift, alt, control) = (held.shift(), held.alt(), held.ctrl());
    if held.meta() {
        return None;
    }
    let number = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(control);
    let escaped = |text: &[u8]| Some(if alt { [b"\x1b", text].concat() } else { text.to_vec() });
    let letter = |letter: char| {
        Some(match number {
            1 if mode.contains(TermMode::APP_CURSOR) || "PQRS".contains(letter) => format!("\x1bO{letter}"),
            1 => format!("\x1b[{letter}"),
            _ => format!("\x1b[1;{number}{letter}"),
        })
    };
    let tilde = |key: u8| Some(if number == 1 { format!("\x1b[{key}~") } else { format!("\x1b[{key};{number}~") });
    let named = match &pressed.key {
        Key::Character(text) if control => return escaped(&[control_code(text, pressed.code)?]),
        Key::Character(text) => return escaped(text.as_bytes()),
        Key::Named(named) => named,
    };
    let text = match named {
        // It closes the window.
        NamedKey::F4 if alt => None,
        NamedKey::Enter if shift && !alt && !control => return Some(new_line(mode).into()),
        NamedKey::Enter => return escaped(b"\r"),
        NamedKey::Tab if shift => Some("\x1b[Z".into()),
        NamedKey::Tab => return escaped(b"\t"),
        NamedKey::Backspace => return escaped(if control { b"\x08" } else { b"\x7f" }),
        NamedKey::Escape => return escaped(b"\x1b"),
        NamedKey::ArrowUp => letter('A'),
        NamedKey::ArrowDown => letter('B'),
        NamedKey::ArrowRight => letter('C'),
        NamedKey::ArrowLeft => letter('D'),
        NamedKey::End => letter('F'),
        NamedKey::Home => letter('H'),
        NamedKey::Insert => tilde(2),
        NamedKey::Delete => tilde(3),
        NamedKey::PageUp => tilde(5),
        NamedKey::PageDown => tilde(6),
        NamedKey::F1 => letter('P'),
        NamedKey::F2 => letter('Q'),
        NamedKey::F3 => letter('R'),
        NamedKey::F4 => letter('S'),
        NamedKey::F5 => tilde(15),
        NamedKey::F6 => tilde(17),
        NamedKey::F7 => tilde(18),
        NamedKey::F8 => tilde(19),
        NamedKey::F9 => tilde(20),
        NamedKey::F10 => tilde(21),
        NamedKey::F11 => tilde(23),
        NamedKey::F12 => tilde(24),
        _ => None,
    };
    text.map(String::into_bytes)
}

/// What Shift+Enter sends. Xterm has nothing of its own for it, and it matters: it
/// starts a new line in a prompt that Enter would send.
fn new_line(mode: TermMode) -> &'static str {
    // Command line agents read the sequences of a terminal themselves and take
    // Alt+Enter for it. This is what they ask for. An editor asks for it as well, on
    // a screen of its own, and would take the first half for Escape.
    let is_agent = mode.contains(TermMode::BRACKETED_PASTE | TermMode::FOCUS_IN_OUT);
    if is_agent && !mode.contains(TermMode::ALT_SCREEN) {
        "\x1b\r"
    } else if cfg!(windows) {
        // The key itself, as the console of Windows understands it.
        "\x1b[13;28;13;1;16;1_"
    } else {
        "\r"
    }
}

/// The character that Ctrl makes of a key.
fn control_code(text: &str, code: Code) -> Option<u8> {
    let typed = text.bytes().next().filter(|_| text.len() == 1);
    // A layout without Latin letters still has their keys.
    let letter = typed.or_else(|| code.to_string().strip_prefix("Key")?.bytes().next())?;
    Some(match letter.to_ascii_lowercase() {
        letter @ b'a'..=b'z' => letter & 0x1f,
        b' ' | b'@' | b'2' => 0x00,
        b'[' | b'3' => 0x1b,
        b'\\' | b'4' => 0x1c,
        b']' | b'5' => 0x1d,
        b'^' | b'6' => 0x1e,
        b'_' | b'/' | b'-' | b'7' => 0x1f,
        b'?' | b'8' => 0x7f,
        _ => return None,
    })
}

/// What pasted text sends. A line break is an Enter, and other control characters
/// have no business in it: they could end the paste early and give commands.
pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    let text: String = text.chars().filter(|letter| !letter.is_control() || matches!(letter, '\r' | '\t')).collect();
    if mode.contains(TermMode::BRACKETED_PASTE) {
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.into_bytes()
    }
}

/// The buttons of a mouse as xterm counts them.
pub const LEFT: u8 = 0;
pub const NO_BUTTON: u8 = 3;
pub const MOVED: u8 = 32;
pub const WHEEL_UP: u8 = 64;
pub const WHEEL_DOWN: u8 = 65;

/// What the mouse sends to a program that asked for it.
pub fn mouse(button: u8, is_down: bool, at: (usize, usize), held: Modifiers, mode: TermMode) -> Vec<u8> {
    let button = button + 4 * u8::from(held.shift()) + 8 * u8::from(held.alt()) + 16 * u8::from(held.ctrl());
    let (column, row) = (at.0 + 1, at.1 + 1);
    if mode.contains(TermMode::SGR_MOUSE) {
        return format!("\x1b[<{button};{column};{row}{}", if is_down { 'M' } else { 'm' }).into_bytes();
    }
    let button = if is_down { button } else { button | NO_BUTTON };
    // The old way has no room for more.
    let place = |place: usize| u8::try_from(place + 32).ok();
    match (place(column), place(row)) {
        (Some(column), Some(row)) => vec![0x1b, b'[', b'M', button + 32, column, row],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers::empty();
    const CONTROL: Modifiers = Modifiers::CONTROL;
    const ALT: Modifiers = Modifiers::ALT;
    const SHIFT: Modifiers = Modifiers::SHIFT;

    fn sent(key: Key, modifiers: Modifiers, mode: TermMode) -> Option<String> {
        let pressed = KeyboardEvent { key, modifiers, ..Default::default() };
        super::key(&pressed, mode).map(|bytes| String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn keys_send_what_xterm_sends() {
        let character = |text: &str, held| sent(Key::Character(text.into()), held, TermMode::NONE);
        assert_eq!(character("é", NONE).unwrap(), "é");
        assert_eq!(character("C", CONTROL | SHIFT).unwrap(), "\x03");
        assert_eq!(character("c", CONTROL).unwrap(), "\x03");
        assert_eq!(character("[", CONTROL).unwrap(), "\x1b");
        assert_eq!(character(" ", CONTROL).unwrap(), "\0");
        assert_eq!(character("b", ALT).unwrap(), "\x1bb");
        assert_eq!(character("b", ALT | CONTROL).unwrap(), "\x1b\x02");
        assert_eq!(character("c", Modifiers::META), None);
        let named = |key, held| sent(Key::Named(key), held, TermMode::NONE);
        assert_eq!(named(NamedKey::Enter, NONE).unwrap(), "\r");
        assert_eq!(named(NamedKey::Enter, ALT).unwrap(), "\x1b\r");
        assert_eq!(named(NamedKey::Tab, SHIFT).unwrap(), "\x1b[Z");
        assert_eq!(named(NamedKey::Backspace, NONE).unwrap(), "\x7f");
        assert_eq!(named(NamedKey::Backspace, CONTROL).unwrap(), "\x08");
        assert_eq!(named(NamedKey::ArrowLeft, CONTROL).unwrap(), "\x1b[1;5D");
        assert_eq!(named(NamedKey::Delete, NONE).unwrap(), "\x1b[3~");
        assert_eq!(named(NamedKey::F1, NONE).unwrap(), "\x1bOP");
        assert_eq!(named(NamedKey::F5, SHIFT).unwrap(), "\x1b[15;2~");
        assert_eq!(named(NamedKey::F4, ALT), None);
        assert_eq!(named(NamedKey::Shift, SHIFT), None);
    }

    #[test]
    fn shift_and_enter_start_a_line_where_enter_would_send_the_prompt() {
        let sent = |mode| sent(Key::Named(NamedKey::Enter), SHIFT, mode).unwrap();
        let agent = TermMode::BRACKETED_PASTE | TermMode::FOCUS_IN_OUT;
        assert_eq!(sent(agent), "\x1b\r");
        let console = if cfg!(windows) { "\x1b[13;28;13;1;16;1_" } else { "\r" };
        for other in [TermMode::NONE, TermMode::BRACKETED_PASTE, agent | TermMode::ALT_SCREEN] {
            assert_eq!(sent(other), console);
        }
    }

    #[test]
    fn arrows_follow_the_mode_of_the_program() {
        let up = |mode| sent(Key::Named(NamedKey::ArrowUp), NONE, mode).unwrap();
        assert_eq!(up(TermMode::NONE), "\x1b[A");
        assert_eq!(up(TermMode::APP_CURSOR), "\x1bOA");
    }

    #[test]
    fn ctrl_works_on_a_layout_without_latin_letters() {
        let pressed = KeyboardEvent {
            key: Key::Character("с".into()),
            code: Code::KeyC,
            modifiers: CONTROL,
            ..Default::default()
        };
        assert_eq!(key(&pressed, TermMode::NONE).unwrap(), b"\x03");
    }

    #[test]
    fn pasted_text_cannot_give_commands() {
        let text = "one\r\ntwo\nthree\t\x1b[201~\x03 é";
        assert_eq!(paste(text, TermMode::NONE), "one\rtwo\rthree\t[201~ é".as_bytes());
        assert_eq!(paste(text, TermMode::BRACKETED_PASTE), "\x1b[200~one\rtwo\rthree\t[201~ é\x1b[201~".as_bytes());
    }

    #[test]
    fn the_mouse_is_reported_in_the_form_the_program_asked_for() {
        let sgr = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(mouse(LEFT, true, (0, 4), NONE, sgr), b"\x1b[<0;1;5M");
        assert_eq!(mouse(LEFT, false, (0, 4), CONTROL, sgr), b"\x1b[<16;1;5m");
        assert_eq!(mouse(WHEEL_DOWN, true, (299, 0), NONE, sgr), b"\x1b[<65;300;1M");
        assert_eq!(mouse(LEFT, true, (0, 0), NONE, TermMode::MOUSE_REPORT_CLICK), b"\x1b[M\x20\x21\x21");
        assert_eq!(mouse(LEFT, false, (0, 0), NONE, TermMode::MOUSE_REPORT_CLICK), b"\x1b[M\x23\x21\x21");
        assert_eq!(mouse(LEFT, true, (299, 0), NONE, TermMode::MOUSE_REPORT_CLICK), b"");
    }
}
