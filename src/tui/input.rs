//! Translate host events into bytes for the selected program's terminal.
use crossterm::event::{
    KeyCode as K, KeyEvent, KeyModifiers as M, MouseButton, MouseEvent, MouseEventKind as Mouse,
};
use vt100::{MouseProtocolEncoding, MouseProtocolMode, Screen};

#[derive(Default)]
pub(super) struct Keyboard {
    parser: vte::Parser,
    flags: Flags,
}

#[derive(Default)]
struct Flags {
    current: u16,
    stack: Vec<u16>,
}

impl vte::Perform for Flags {
    fn csi_dispatch(&mut self, params: &vte::Params, intermediates: &[u8], _: bool, action: char) {
        if action != 'u' {
            return;
        }
        let mut args = params.iter().filter_map(|p| p.first().copied());
        let value = args.next().unwrap_or(0);
        match intermediates {
            b">" => {
                if self.stack.len() == 16 {
                    self.stack.remove(0);
                }
                self.stack.push(self.current);
                self.current = value;
            }
            b"<" => {
                for _ in 0..value.clamp(1, 17) {
                    self.current = self.stack.pop().unwrap_or(0);
                }
            }
            b"=" => {
                self.current = match args.next() {
                    Some(2) => self.current | value,
                    Some(3) => self.current & !value,
                    _ => value,
                }
            }
            _ => {}
        }
    }
}

impl Keyboard {
    pub fn process(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.parser.advance(&mut self.flags, *byte);
        }
    }

    pub fn encode(&self, key: KeyEvent, screen: &Screen) -> Vec<u8> {
        let mods = key.modifiers;
        let modifier = 1
            + u16::from(mods.contains(M::SHIFT))
            + 2 * u16::from(mods.contains(M::ALT))
            + 4 * u16::from(mods.contains(M::CONTROL))
            + 8 * u16::from(mods.contains(M::SUPER))
            + 16 * u16::from(mods.contains(M::HYPER))
            + 32 * u16::from(mods.contains(M::META));
        let kitty = self.flags.current != 0;
        let all = self.flags.current & 8 != 0;
        let csi_u = |code: u32| format!("\x1b[{code};{modifier}u").into_bytes();
        let functional = match key.code {
            K::Up => Some((1, 'A')),
            K::Down => Some((1, 'B')),
            K::Right => Some((1, 'C')),
            K::Left => Some((1, 'D')),
            K::Home => Some((1, 'H')),
            K::End => Some((1, 'F')),
            K::Insert => Some((2, '~')),
            K::Delete => Some((3, '~')),
            K::PageUp => Some((5, '~')),
            K::PageDown => Some((6, '~')),
            K::F(3) if kitty => Some((13, '~')),
            K::F(n @ 1..=4) => Some((1, char::from(b'P' + n - 1))),
            K::F(n @ 5..=12) => Some(([15, 17, 18, 19, 20, 21, 23, 24][usize::from(n - 5)], '~')),
            _ => None,
        };
        if let Some((number, end)) = functional {
            return if modifier != 1 {
                format!("\x1b[{number};{modifier}{end}")
            } else if end == '~' {
                format!("\x1b[{number}~")
            } else if !kitty && (screen.application_cursor() || matches!(key.code, K::F(_))) {
                format!("\x1bO{end}")
            } else {
                format!("\x1b[{end}")
            }
            .into_bytes();
        }
        let ctrl = mods.contains(M::CONTROL);
        let code = match key.code {
            K::Char(c) if all || (kitty && !(mods - M::SHIFT).is_empty()) => {
                return csi_u(c.to_ascii_lowercase() as u32);
            }
            K::Char(c) if ctrl => match c.to_ascii_uppercase() {
                ' ' | '@' | '2' => 0,
                c @ 'A'..='_' => c as u8 - b'@',
                '/' => 31,
                '~' => 30,
                '3'..='7' => c as u8 - b'3' + 27,
                '8' | '?' => 127,
                _ => return csi_u(c as u32),
            },
            K::Char(c) => {
                let mut text = String::new();
                if mods.contains(M::ALT) {
                    text.push('\x1b');
                }
                text.push(c);
                return text.into_bytes();
            }
            K::Enter => 13,
            K::Tab | K::BackTab => 9,
            K::Esc => 27,
            K::Backspace => 127,
            K::Null => 0,
            K::F(n @ 13..=35) => return csi_u(57363 + u32::from(n)),
            K::CapsLock => return csi_u(57358),
            K::ScrollLock => return csi_u(57359),
            K::NumLock => return csi_u(57360),
            K::PrintScreen => return csi_u(57361),
            K::Pause => return csi_u(57362),
            K::Menu => return csi_u(57363),
            K::KeypadBegin => return format!("\x1b[1;{modifier}E").into_bytes(),
            K::Media(m) => return csi_u(57428 + m as u32),
            K::Modifier(m) if all => return csi_u(57441 + m as u32),
            _ => return Vec::new(),
        };
        if key.code == K::BackTab && !kitty && (mods - M::SHIFT).is_empty() {
            return b"\x1b[Z".to_vec();
        }
        if !matches!(key.code, K::Char(_))
            && (all
                || (kitty && key.code == K::Esc)
                || !(mods - M::ALT).is_empty()
                || (kitty && modifier > 1))
        {
            return csi_u(u32::from(code));
        }
        let mut bytes = Vec::new();
        if mods.contains(M::ALT) {
            bytes.push(27);
        }
        bytes.push(code);
        bytes
    }
}

pub(super) fn paste(text: &str, screen: &Screen) -> Vec<u8> {
    if screen.bracketed_paste() {
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.as_bytes().to_vec()
    }
}

pub(super) fn mouse(event: MouseEvent, col: u16, row: u16, screen: &Screen) -> Option<Vec<u8>> {
    let mode = screen.mouse_protocol_mode();
    if mode == MouseProtocolMode::None {
        return None;
    }
    let button = |b| match b {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    };
    let mut code = match event.kind {
        Mouse::Down(b) => button(b),
        Mouse::Up(b) if mode != MouseProtocolMode::Press => button(b),
        Mouse::Drag(b)
            if matches!(
                mode,
                MouseProtocolMode::ButtonMotion | MouseProtocolMode::AnyMotion
            ) =>
        {
            32 + button(b)
        }
        Mouse::Moved if mode == MouseProtocolMode::AnyMotion => 35,
        Mouse::ScrollUp => 64,
        Mouse::ScrollDown => 65,
        Mouse::ScrollLeft => 66,
        Mouse::ScrollRight => 67,
        _ => return None,
    };
    let release = matches!(event.kind, Mouse::Up(_));
    let encoding = screen.mouse_protocol_encoding();
    if release && encoding != MouseProtocolEncoding::Sgr {
        code = 3;
    }
    code += 4 * u8::from(event.modifiers.contains(M::SHIFT))
        + 8 * u8::from(event.modifiers.contains(M::ALT))
        + 16 * u8::from(event.modifiers.contains(M::CONTROL));
    if encoding == MouseProtocolEncoding::Sgr {
        let end = if release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{col};{row}{end}").into_bytes());
    }
    let mut bytes = b"\x1b[M".to_vec();
    bytes.push(code + 32);
    for n in [col, row] {
        let n = u32::from(n) + 32;
        if encoding == MouseProtocolEncoding::Utf8 {
            bytes.extend_from_slice(char::from_u32(n)?.encode_utf8(&mut [0; 4]).as_bytes());
        } else {
            bytes.push(u8::try_from(n).ok()?);
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_negotiates_cursor_paste_and_keyboard_modes() {
        let mut terminal = vt100::Parser::new(10, 20, 0);
        let mut keyboard = Keyboard::default();
        terminal.process(b"\x1b[?1h\x1b[?2004h");
        let screen = terminal.screen();
        assert_eq!(keyboard.encode(K::Left.into(), screen), b"\x1bOD");
        assert_eq!(paste("a\nb", screen), b"\x1b[200~a\nb\x1b[201~");
        let ctrl_c = KeyEvent::new(K::Char('c'), M::CONTROL);
        assert_eq!(keyboard.encode(ctrl_c, screen), b"\x03");
        // hc paints may split an escape sequence across DATA frames.
        keyboard.process(b"\x1b[>");
        keyboard.process(b"1u");
        assert_eq!(keyboard.encode(ctrl_c, screen), b"\x1b[99;5u");
        assert_eq!(keyboard.encode(K::F(3).into(), screen), b"\x1b[13~");
        assert_eq!(
            keyboard.encode(KeyEvent::new(K::Left, M::ALT), screen),
            b"\x1b[1;3D"
        );
        keyboard.process(b"\x1b[<u");
        assert_eq!(keyboard.encode(ctrl_c, screen), b"\x03");
    }
}
