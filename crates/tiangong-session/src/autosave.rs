// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! The autosave interface: a hook the frontend drives, and a ready-made policy.
//!
//! This crate schedules nothing. No thread, timer or file watcher is started;
//! the frontend owns the tick, calls [`AutoSaveHook::on_tick`], and hands the
//! returned [`AutosaveDecision`] to [`crate::Session::apply_autosave`].

use std::path::PathBuf;
use std::time::Duration;

use crate::session::Session;

/// What a frontend does when its autosave timer fires.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AutosaveDecision {
    /// Do nothing this tick.
    Skip,
    /// Save in place, exactly like [`Session::save`].
    ///
    /// This replaces the user's file, so it is only appropriate when the
    /// frontend treats in-place autosave as the user's choice.
    Save,
    /// Write a fidelity recovery copy to this path.
    ///
    /// The source file, the modified flag and the save state are left alone, so
    /// a crash leaves the user's own file untouched and the recovery copy is
    /// recovered from deliberately. See [`crate::Session::apply_autosave`].
    SaveTo(PathBuf),
}

/// A frontend-implemented autosave policy.
///
/// The implementation inspects the session — typically `is_modified()`,
/// `save_state()` and the elapsed time it tracks itself — and returns what to do.
/// A decision is a suggestion: [`crate::Session::apply_autosave`] validates it and
/// reports the result, so a hook cannot silently save a family without a writer.
pub trait AutoSaveHook {
    /// Called on each frontend tick.
    fn on_tick(&mut self, session: &Session) -> AutosaveDecision;
}

/// What one applied autosave decision did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AutosaveOutcome {
    /// The decision was [`AutosaveDecision::Skip`].
    Skipped,
    /// A file was written.
    Saved {
        /// The path that was written.
        path: PathBuf,
        /// `true` for an in-place save, `false` for a recovery copy.
        in_place: bool,
    },
}

/// An interval-plus-modification autosave rule.
///
/// This is the simple policy most frontends want, offered so it does not have to
/// be reimplemented: a format is autosaved only when the document is modified and
/// the interval has elapsed. It tracks no time itself; the caller passes the
/// elapsed time since its last autosave attempt, because the caller owns the
/// clock.
///
/// ```text
/// use std::time::Duration;
/// use tiangong_session::AutosavePolicy;
///
/// let policy = AutosavePolicy::new(Duration::from_secs(60));
/// assert_eq!(policy.interval(), Duration::from_secs(60));
/// assert!(policy.checks_modification());
/// assert!(!policy.without_modification_check().checks_modification());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutosavePolicy {
    interval: Duration,
    only_when_modified: bool,
}

impl AutosavePolicy {
    /// Creates a policy that fires every `interval` while the document is
    /// modified.
    ///
    /// An interval of zero fires on every tick, which is only sensible in tests.
    #[must_use]
    pub const fn new(interval: Duration) -> Self {
        Self {
            interval,
            only_when_modified: true,
        }
    }

    /// Fires whether or not the document is modified.
    ///
    /// Used by a frontend that autosaves unconditionally to a recovery copy.
    #[must_use]
    pub const fn without_modification_check(mut self) -> Self {
        self.only_when_modified = false;
        self
    }

    /// Returns the configured interval.
    #[must_use]
    pub const fn interval(&self) -> Duration {
        self.interval
    }

    /// Returns whether the modification check is enabled.
    #[must_use]
    pub const fn checks_modification(&self) -> bool {
        self.only_when_modified
    }

    /// Returns whether an autosave should happen now.
    ///
    /// True when the elapsed time is at least the interval, the session's format
    /// has a writer (all three families do in this build), and — unless the
    /// check is disabled — the document is modified.
    #[must_use]
    pub fn should_autosave(&self, session: &Session, elapsed: Duration) -> bool {
        elapsed >= self.interval
            && session.format().is_writable()
            && (!self.only_when_modified || session.is_modified())
    }
}

impl Default for AutosavePolicy {
    /// Returns a policy that fires after one minute.
    fn default() -> Self {
        Self::new(Duration::from_secs(60))
    }
}
