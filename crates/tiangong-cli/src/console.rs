// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Output capture.
//!
//! Every command writes to a [`Console`] instead of the real streams, so
//! [`crate::run`] can return the complete output and an integration test can
//! assert on it without spawning a process. Writing to a `String` cannot fail,
//! so no command can panic on a closed pipe; the binary decides what to do with
//! a failed stream write.

use std::fmt;

use crate::CommandOutcome;

/// Captured standard output and standard error.
#[derive(Debug, Default)]
pub(crate) struct Console {
    stdout: String,
    stderr: String,
}

impl Console {
    /// Creates an empty console.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Writes one line to standard output.
    pub(crate) fn line(&mut self, text: impl fmt::Display) {
        self.stdout.push_str(&text.to_string());
        self.stdout.push('\n');
    }

    /// Writes one empty line to standard output.
    pub(crate) fn blank(&mut self) {
        self.stdout.push('\n');
    }

    /// Writes one line to standard error.
    pub(crate) fn error(&mut self, text: impl fmt::Display) {
        self.stderr.push_str(&text.to_string());
        self.stderr.push('\n');
    }

    /// Finishes the invocation with an exit code.
    pub(crate) fn into_outcome(self, exit_code: i32) -> CommandOutcome {
        CommandOutcome::new(self.stdout, self.stderr, exit_code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_are_kept_separate_and_line_terminated() {
        let mut console = Console::new();
        console.line("out");
        console.error("err");
        console.blank();
        let outcome = console.into_outcome(1);
        assert_eq!(outcome.stdout(), "out\n\n");
        assert_eq!(outcome.stderr(), "err\n");
        assert_eq!(outcome.exit_code(), 1);
        assert!(!outcome.is_success());
    }
}
