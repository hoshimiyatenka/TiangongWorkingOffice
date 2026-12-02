//! Key presses as commands, with no window toolkit in sight.
//!
//! The window reports a key press as a modifier mask and a key name — `ctrl`,
//! `shift`, `alt` plus `s`, `left`, `f1` — and this module turns that into one
//! [`Command`]. Doing it here rather than inside the window means the map is
//! tested: a shortcut that reaches the wrong command is a unit test failure, not
//! something to discover by clicking.
//!
//! Typed characters are **not** commands. They arrive as committed text through
//! the platform's character messages, not as key presses, which is why there is
//! no "insert `a`" shortcut: a `C` with an IME active is not the letter `C`.

use crate::Command;

/// The keys the shell gives a meaning to.
///
/// Everything else — function keys, the numeric pad, keys that only produce a
/// character — is [`Key::Other`] and maps to no command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// The left arrow key.
    Left,
    /// The right arrow key.
    Right,
    /// The up arrow key.
    Up,
    /// The down arrow key.
    Down,
    /// The home key.
    Home,
    /// The end key.
    End,
    /// The backspace key.
    Backspace,
    /// The delete key.
    Delete,
    /// The enter key.
    Enter,
    /// The tab key.
    Tab,
    /// The escape key.
    Escape,
    /// A character key, lowercased, as in `ctrl` + `s`.
    Character(char),
    /// Any other key.
    Other,
}

/// One key press: which key, with which modifiers held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPress {
    /// The control key.
    pub ctrl: bool,
    /// The shift key.
    pub shift: bool,
    /// The alt key.
    pub alt: bool,
    /// The key itself.
    pub key: Key,
}

impl KeyPress {
    /// Creates a press with no modifiers.
    #[must_use]
    pub const fn new(key: Key) -> Self {
        Self {
            ctrl: false,
            shift: false,
            alt: false,
            key,
        }
    }

    /// Returns the press with control held.
    #[must_use]
    pub const fn with_ctrl(mut self) -> Self {
        self.ctrl = true;
        self
    }

    /// Returns the press with shift held.
    #[must_use]
    pub const fn with_shift(mut self) -> Self {
        self.shift = true;
        self
    }
}

/// The command a key press produces, if it has one.
///
/// Control chords come first so that `ctrl` + `a` is select-all even while the
/// shift key is down for another reason. Arrow and editing keys follow, where
/// shift only selects. `alt` is reserved for future menu accelerators and
/// currently maps to nothing, so a combination the shell does not know falls
/// through to the platform instead of being swallowed.
#[must_use]
pub fn command_for(press: KeyPress) -> Option<Command> {
    if press.alt {
        return None;
    }
    if press.ctrl {
        let command = match press.key {
            Key::Character('s') => {
                if press.shift {
                    Command::SaveAs
                } else {
                    Command::Save
                }
            }
            Key::Character('o') => Command::Open,
            Key::Character('w') => Command::CloseTab,
            Key::Character('z') => {
                if press.shift {
                    Command::Redo
                } else {
                    Command::Undo
                }
            }
            Key::Character('y') => Command::Redo,
            Key::Character('a') => Command::SelectAll,
            Key::Home => Command::DocumentStart {
                extend: press.shift,
            },
            Key::End => Command::DocumentEnd {
                extend: press.shift,
            },
            Key::Tab => Command::NextTab,
            Key::Character('b') => Command::Bold,
            Key::Character('i') => Command::Italic,
            Key::Character('u') => Command::Underline,
            _ => return None,
        };
        return Some(command);
    }
    let extend = press.shift;
    let command = match press.key {
        Key::Left => Command::Left { extend },
        Key::Right => Command::Right { extend },
        Key::Up => Command::Up { extend },
        Key::Down => Command::Down { extend },
        Key::Home => Command::ParagraphStart { extend },
        Key::End => Command::ParagraphEnd { extend },
        Key::Backspace => Command::Backspace,
        Key::Delete => Command::Delete,
        Key::Enter => Command::Enter,
        Key::Tab => Command::NextTab,
        Key::Character(',') => Command::SelectParagraph,
        _ => return None,
    };
    Some(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(ctrl: bool, shift: bool, key: Key) -> KeyPress {
        KeyPress {
            ctrl,
            shift,
            alt: false,
            key,
        }
    }

    #[test]
    fn control_chords_map_to_file_and_history_commands() {
        assert_eq!(
            command_for(KeyPress::new(Key::Character('s')).with_ctrl()),
            Some(Command::Save)
        );
        assert_eq!(
            command_for(KeyPress::new(Key::Character('s')).with_ctrl().with_shift()),
            Some(Command::SaveAs)
        );
        assert_eq!(
            command_for(KeyPress::new(Key::Character('z')).with_ctrl()),
            Some(Command::Undo)
        );
        // Both control-y and control-shift-z redo, as in the word processor
        // this shell is modelled on.
        assert_eq!(
            command_for(KeyPress::new(Key::Character('y')).with_ctrl()),
            Some(Command::Redo)
        );
        assert_eq!(
            command_for(KeyPress::new(Key::Character('z')).with_ctrl().with_shift()),
            Some(Command::Redo)
        );
    }

    #[test]
    fn shift_turns_a_caret_motion_into_a_selection() {
        assert_eq!(
            command_for(KeyPress::new(Key::Left)),
            Some(Command::Left { extend: false })
        );
        assert_eq!(
            command_for(KeyPress::new(Key::Left).with_shift()),
            Some(Command::Left { extend: true })
        );
        assert_eq!(
            command_for(KeyPress::new(Key::Up).with_shift()),
            Some(Command::Up { extend: true })
        );
    }

    #[test]
    fn control_home_and_control_end_reach_the_document_ends() {
        assert_eq!(
            command_for(chord(true, false, Key::Home)),
            Some(Command::DocumentStart { extend: false })
        );
        assert_eq!(
            command_for(chord(true, true, Key::End)),
            Some(Command::DocumentEnd { extend: true })
        );
        assert_eq!(
            command_for(KeyPress::new(Key::Home)),
            Some(Command::ParagraphStart { extend: false })
        );
    }

    #[test]
    fn alt_is_left_to_the_platform() {
        assert_eq!(
            command_for(KeyPress {
                ctrl: true,
                shift: false,
                alt: true,
                key: Key::Character('s'),
            }),
            None
        );
    }

    #[test]
    fn an_unmapped_key_is_not_swallowed() {
        assert_eq!(command_for(KeyPress::new(Key::Other)), None);
        assert_eq!(command_for(KeyPress::new(Key::Escape)), None);
        assert_eq!(
            command_for(KeyPress::new(Key::Character('q')).with_ctrl()),
            None
        );
    }

    #[test]
    fn the_formatting_keys_are_mapped_so_the_refusal_is_explainable() {
        // The document model cannot store a format, but the shortcut still has
        // to reach something that can say why.
        assert_eq!(
            command_for(KeyPress::new(Key::Character('b')).with_ctrl()),
            Some(Command::Bold)
        );
    }
}
