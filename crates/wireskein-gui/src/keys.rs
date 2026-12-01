//! Keys as the core names them: egui's key events turned into `KeyChord`s ("Ctrl+Shift+P", "ArrowLeft", "F3", a
//! character for a printable key), which the session's keymap turns into commands.

use eframe::egui::{Key, Modifiers};
use wireskein_view::KeyChord;

/// The core's name of a key (the web's names), None for one the keymap does not take.
pub fn key_name(k: Key) -> Option<&'static str> {
    use Key as K;
    Some(match k {
        K::ArrowLeft => "ArrowLeft",
        K::ArrowRight => "ArrowRight",
        K::ArrowUp => "ArrowUp",
        K::ArrowDown => "ArrowDown",
        K::PageUp => "PageUp",
        K::PageDown => "PageDown",
        K::Home => "Home",
        K::End => "End",
        K::Escape => "Escape",
        K::Backspace => "Backspace",
        K::Delete => "Delete",
        K::Enter => "Enter",
        K::Tab => "Tab",
        K::Space => "Space",
        K::Insert => "Insert",
        K::Equals => "=",
        K::Plus => "+",
        K::Minus => "-",
        K::OpenBracket => "[",
        K::CloseBracket => "]",
        K::Questionmark => "?",
        K::Slash => "/",
        K::Backslash => "\\",
        K::Comma => ",",
        K::Period => ".",
        K::Semicolon => ";",
        K::Colon => ":",
        K::Quote => "'",
        K::Backtick => "`",
        K::Num0 => "0",
        K::Num1 => "1",
        K::Num2 => "2",
        K::Num3 => "3",
        K::Num4 => "4",
        K::Num5 => "5",
        K::Num6 => "6",
        K::Num7 => "7",
        K::Num8 => "8",
        K::Num9 => "9",
        K::A => "A",
        K::B => "B",
        K::C => "C",
        K::D => "D",
        K::E => "E",
        K::F => "F",
        K::G => "G",
        K::H => "H",
        K::I => "I",
        K::J => "J",
        K::K => "K",
        K::L => "L",
        K::M => "M",
        K::N => "N",
        K::O => "O",
        K::P => "P",
        K::Q => "Q",
        K::R => "R",
        K::S => "S",
        K::T => "T",
        K::U => "U",
        K::V => "V",
        K::W => "W",
        K::X => "X",
        K::Y => "Y",
        K::Z => "Z",
        K::F1 => "F1",
        K::F2 => "F2",
        K::F3 => "F3",
        K::F4 => "F4",
        K::F5 => "F5",
        K::F6 => "F6",
        K::F7 => "F7",
        K::F8 => "F8",
        K::F9 => "F9",
        K::F10 => "F10",
        K::F11 => "F11",
        K::F12 => "F12",
        _ => return None,
    })
}

/// The chords a key press may mean, in the order to try them: as pressed, then (for a symbol typed with Shift, as
/// "?" or "+" on many layouts) without the Shift.
pub fn chords(k: Key, m: Modifiers) -> Vec<KeyChord> {
    let Some(name) = key_name(k) else { return vec![] };
    let mut c = KeyChord::new(name);
    c.ctrl = m.command || m.ctrl;
    c.shift = m.shift;
    c.alt = m.alt;
    let mut out = vec![c.clone()];
    let symbol = name.chars().count() == 1 && !name.chars().all(|ch| ch.is_ascii_alphanumeric());
    if symbol && c.shift {
        c.shift = false;
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_as_the_core_names_them() {
        let c = &chords(Key::P, Modifiers::COMMAND | Modifiers::SHIFT)[0];
        assert_eq!(c.to_string(), "Ctrl+Shift+P");
        let q = chords(Key::Questionmark, Modifiers::SHIFT);
        assert_eq!(q[1].to_string(), "?");
        assert_eq!(chords(Key::ArrowLeft, Modifiers::NONE)[0], KeyChord::new("ArrowLeft"));
    }
}
