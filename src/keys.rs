//! Touches du clavier → octets qu'un terminal enverrait au programme (mode terminal de la TUI).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Octets à écrire sur l'entrée du PTY pour `key`, ou `None` si la touche n'a pas
/// d'équivalent terminal. `application_cursor` : le programme a demandé les flèches en mode
/// application (`ESC O A` au lieu de `ESC [ A`), comme le font `less` ou `vim`.
pub fn encode(key: KeyEvent, application_cursor: bool) -> Option<Vec<u8>> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    // Paramètre xterm des touches modifiées : 1 + shift(1) + alt(2) + ctrl(4).
    let modifier = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);

    let mut bytes = match key.code {
        KeyCode::Char(c) if ctrl => vec![control(c)?],
        KeyCode::Char(c) => c.to_string().into_bytes(),
        KeyCode::Enter => vec![b'\r'],
        KeyCode::Tab => vec![b'\t'],
        KeyCode::BackTab => return Some(b"\x1b[Z".to_vec()),
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Esc => vec![0x1b],
        KeyCode::Up => cursor(b'A', modifier, application_cursor),
        KeyCode::Down => cursor(b'B', modifier, application_cursor),
        KeyCode::Right => cursor(b'C', modifier, application_cursor),
        KeyCode::Left => cursor(b'D', modifier, application_cursor),
        KeyCode::Home => cursor(b'H', modifier, application_cursor),
        KeyCode::End => cursor(b'F', modifier, application_cursor),
        KeyCode::Insert => tilde(2, modifier),
        KeyCode::Delete => tilde(3, modifier),
        KeyCode::PageUp => tilde(5, modifier),
        KeyCode::PageDown => tilde(6, modifier),
        KeyCode::F(n @ 1..=4) => {
            let letter = b'P' + (n - 1);
            if modifier == 1 {
                vec![0x1b, b'O', letter]
            } else {
                format!("\x1b[1;{modifier}{}", letter as char).into_bytes()
            }
        }
        KeyCode::F(n @ 5..=12) => {
            let code = [15, 17, 18, 19, 20, 21, 23, 24][usize::from(n - 5)];
            tilde(code, modifier)
        }
        _ => return None,
    };
    // Alt devant un caractère : préfixe Échap (les séquences modifiées portent déjà `modifier`).
    if alt
        && matches!(
            key.code,
            KeyCode::Char(_) | KeyCode::Enter | KeyCode::Backspace
        )
    {
        bytes.insert(0, 0x1b);
    }
    Some(bytes)
}

/// Ctrl+] : la touche qui sort de l'onglet Terminal. Selon le terminal, crossterm la décode en
/// `]` ou en `5` (l'octet 0x1D), toujours avec Ctrl.
pub fn is_leave(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char(']' | '5'))
}

/// `Ctrl+lettre` et les quelques autres codes de contrôle ; `None` pour le reste.
fn control(c: char) -> Option<u8> {
    match c.to_ascii_lowercase() {
        l @ 'a'..='z' => Some(l as u8 - b'a' + 1),
        '@' | ' ' | '2' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '7' | '/' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

fn cursor(letter: u8, modifier: u8, application: bool) -> Vec<u8> {
    if modifier > 1 {
        format!("\x1b[1;{modifier}{}", letter as char).into_bytes()
    } else if application {
        vec![0x1b, b'O', letter]
    } else {
        vec![0x1b, b'[', letter]
    }
}

fn tilde(code: u8, modifier: u8) -> Vec<u8> {
    if modifier > 1 {
        format!("\x1b[{code};{modifier}~").into_bytes()
    } else {
        format!("\x1b[{code}~").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    fn bytes(code: KeyCode, modifiers: KeyModifiers) -> Vec<u8> {
        encode(key(code, modifiers), false).unwrap()
    }

    #[test]
    fn text_and_basic_keys() {
        let none = KeyModifiers::NONE;
        assert_eq!(bytes(KeyCode::Char('a'), none), b"a");
        assert_eq!(bytes(KeyCode::Char('é'), none), "é".as_bytes());
        assert_eq!(bytes(KeyCode::Char('A'), KeyModifiers::SHIFT), b"A");
        assert_eq!(bytes(KeyCode::Enter, none), b"\r");
        assert_eq!(bytes(KeyCode::Tab, none), b"\t");
        assert_eq!(bytes(KeyCode::BackTab, KeyModifiers::SHIFT), b"\x1b[Z");
        assert_eq!(bytes(KeyCode::Backspace, none), [0x7f]);
        assert_eq!(bytes(KeyCode::Esc, none), [0x1b]);
    }

    #[test]
    fn control_and_alt() {
        let ctrl = KeyModifiers::CONTROL;
        assert_eq!(bytes(KeyCode::Char('c'), ctrl), [3]);
        assert_eq!(bytes(KeyCode::Char('d'), ctrl), [4]);
        assert_eq!(bytes(KeyCode::Char('Z'), ctrl), [26]);
        assert_eq!(bytes(KeyCode::Char('['), ctrl), [0x1b]);
        assert_eq!(bytes(KeyCode::Char(' '), ctrl), [0]);
        assert_eq!(encode(key(KeyCode::Char('é'), ctrl), false), None);
        assert_eq!(bytes(KeyCode::Char('x'), KeyModifiers::ALT), b"\x1bx");
        assert_eq!(
            bytes(KeyCode::Char('b'), ctrl | KeyModifiers::ALT),
            [0x1b, 2]
        );
    }

    #[test]
    fn ctrl_right_bracket_leaves_however_it_is_decoded() {
        let ctrl = KeyModifiers::CONTROL;
        assert!(is_leave(key(KeyCode::Char(']'), ctrl)));
        assert!(is_leave(key(KeyCode::Char('5'), ctrl))); // what crossterm gives for byte 0x1D
        assert!(!is_leave(key(KeyCode::Char(']'), KeyModifiers::NONE)));
        assert!(!is_leave(key(KeyCode::Char('5'), KeyModifiers::NONE)));
        assert!(!is_leave(key(KeyCode::Char('c'), ctrl)));
    }

    #[test]
    fn arrows_follow_the_application_mode_and_modifiers() {
        let none = KeyModifiers::NONE;
        assert_eq!(bytes(KeyCode::Up, none), b"\x1b[A");
        assert_eq!(encode(key(KeyCode::Up, none), true).unwrap(), b"\x1bOA");
        assert_eq!(encode(key(KeyCode::Home, none), true).unwrap(), b"\x1bOH");
        assert_eq!(bytes(KeyCode::Right, KeyModifiers::CONTROL), b"\x1b[1;5C");
        assert_eq!(bytes(KeyCode::Left, KeyModifiers::SHIFT), b"\x1b[1;2D");
        // Modifiée, la flèche ne change pas avec le mode application.
        assert_eq!(
            encode(key(KeyCode::Down, KeyModifiers::ALT), true).unwrap(),
            b"\x1b[1;3B"
        );
    }

    #[test]
    fn navigation_and_function_keys() {
        let none = KeyModifiers::NONE;
        assert_eq!(bytes(KeyCode::Delete, none), b"\x1b[3~");
        assert_eq!(bytes(KeyCode::PageUp, none), b"\x1b[5~");
        assert_eq!(
            bytes(KeyCode::PageDown, KeyModifiers::CONTROL),
            b"\x1b[6;5~"
        );
        assert_eq!(bytes(KeyCode::F(1), none), b"\x1bOP");
        assert_eq!(bytes(KeyCode::F(4), none), b"\x1bOS");
        assert_eq!(bytes(KeyCode::F(5), none), b"\x1b[15~");
        assert_eq!(bytes(KeyCode::F(12), none), b"\x1b[24~");
        assert_eq!(bytes(KeyCode::F(2), KeyModifiers::SHIFT), b"\x1b[1;2Q");
        assert_eq!(encode(key(KeyCode::F(13), none), false), None);
        assert_eq!(encode(key(KeyCode::CapsLock, none), false), None);
    }
}
