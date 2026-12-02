//! Key strokes as the model's key presses, with no window in the way.
//!
//! The window toolkit reports a key as a lowercase name plus a modifier mask
//! (`ctrl` + `s`, `left`, `enter`). [`tiangong_app::command_for`] turns a press
//! into a command; this module only translates the vocabulary, so the mapping
//! that decides what a shortcut does stays testable without a window.

use gpui::Keystroke;
use tiangong_app::{Key, KeyPress};

/// Translates one key stroke into the model's key press.
#[must_use]
pub fn press_from(keystroke: &Keystroke) -> KeyPress {
    KeyPress {
        ctrl: keystroke.modifiers.control,
        shift: keystroke.modifiers.shift,
        alt: keystroke.modifiers.alt,
        key: key_from(&keystroke.key),
    }
}

/// Translates a key name into a [`Key`].
///
/// A single character becomes [`Key::Character`] so that `ctrl` + `s` can be
/// matched; anything longer that is not one of the named keys is
/// [`Key::Other`], which maps to no command and is left to the platform.
#[must_use]
pub fn key_from(key: &str) -> Key {
    let lowered = key.to_ascii_lowercase();
    match lowered.as_str() {
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "enter" => Key::Enter,
        "tab" => Key::Tab,
        "escape" => Key::Escape,
        _ => {
            let mut characters = lowered.chars();
            match (characters.next(), characters.next()) {
                (Some(character), None) => Key::Character(character),
                _ => Key::Other,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_keys_keep_their_meaning() {
        assert_eq!(key_from("left"), Key::Left);
        assert_eq!(key_from("Backspace"), Key::Backspace);
        assert_eq!(key_from("enter"), Key::Enter);
        assert_eq!(key_from("Delete"), Key::Delete);
    }

    #[test]
    fn a_single_character_is_a_character_key() {
        assert_eq!(key_from("s"), Key::Character('s'));
        assert_eq!(key_from("S"), Key::Character('s'));
        assert_eq!(key_from("中"), Key::Character('中'));
    }

    #[test]
    fn anything_else_is_left_to_the_platform() {
        assert_eq!(key_from("f5"), Key::Other);
        assert_eq!(key_from(""), Key::Other);
    }

    #[test]
    fn the_press_carries_every_modifier() {
        let keystroke = Keystroke {
            modifiers: gpui::Modifiers {
                control: true,
                shift: true,
                alt: false,
                ..Default::default()
            },
            key: "S".to_owned(),
            key_char: Some("S".to_owned()),
        };
        let press = press_from(&keystroke);
        assert!(press.ctrl && press.shift && !press.alt);
        assert_eq!(press.key, Key::Character('s'));
        assert_eq!(
            tiangong_app::command_for(press),
            Some(tiangong_app::Command::SaveAs)
        );
    }
}
