//! One line of feedback, and what kind of feedback it is.
//!
//! A refusal is not a failure: the file is fine, the request was not something
//! this build can store. Keeping the two apart is what lets the status bar style
//! them differently and what keeps a test from passing on "an error was shown"
//! when the answer should have been "nothing happened, and here is why".

use std::fmt;

/// What the status bar has to say about the last command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Notice {
    /// Nothing worth showing.
    #[default]
    None,
    /// A command succeeded, or a file opened.
    Info(String),
    /// The model refused a request it cannot store. Nothing changed.
    Refused(String),
    /// An open, save or reload failed. The tab keeps its edits.
    Failed(String),
    /// A tab has unsaved edits and is waiting for discard/save/cancel.
    Decision(String),
}

impl Notice {
    /// Returns the text to show, when there is one.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::Info(text) | Self::Refused(text) | Self::Failed(text) | Self::Decision(text) => {
                Some(text)
            }
        }
    }

    /// Returns whether the notice reports a problem rather than a success.
    #[must_use]
    pub const fn is_problem(&self) -> bool {
        matches!(self, Self::Refused(_) | Self::Failed(_) | Self::Decision(_))
    }

    /// Returns whether a close is waiting for an answer.
    #[must_use]
    pub const fn needs_decision(&self) -> bool {
        matches!(self, Self::Decision(_))
    }
}

impl fmt::Display for Notice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.text().unwrap_or(""))
    }
}
