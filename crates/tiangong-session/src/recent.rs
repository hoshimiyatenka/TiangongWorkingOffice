// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! An in-memory most-recent-first list of files.
//!
//! The list is not persisted: this crate does not choose an application data
//! directory, and a persisted list needs stable escaping rules, a format version
//! and an atomic rewrite that only the frontend can place correctly. A frontend
//! that wants persistence writes [`RecentFiles::list`] in its own format and
//! rebuilds the list with [`RecentFiles::add`] on startup, which keeps this crate
//! honest about what it owns.

use std::fs;
use std::path::{Path, PathBuf};

/// The default number of retained paths.
pub const DEFAULT_RECENT_FILES_CAPACITY: usize = 10;

/// A most-recent-first list of file paths, deduplicated by canonical path.
///
/// Entries are stored exactly as they were added, so the list shows the path the
/// user opened. Two paths that name the same file are one entry when the file
/// system can canonicalize both; a path that no longer exists is compared
/// verbatim.
///
/// ```text
/// use tiangong_session::RecentFiles;
///
/// let mut recent = RecentFiles::new(3);
/// recent.add("report.docx");
/// recent.add("budget.xlsx");
/// assert_eq!(recent.list().len(), 2);
/// recent.add("report.docx");
/// assert_eq!(recent.list()[0], std::path::Path::new("report.docx"));
/// assert_eq!(recent.list().len(), 2, "a repeated file is moved, not duplicated");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentFiles {
    capacity: usize,
    entries: Vec<PathBuf>,
}

impl RecentFiles {
    /// Creates a list that keeps at most `capacity` paths.
    ///
    /// A capacity of zero keeps nothing: [`RecentFiles::add`] is then a no-op.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: Vec::new(),
        }
    }

    /// Returns the capacity of this list.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Returns the retained paths, most recent first.
    #[must_use]
    pub fn list(&self) -> &[PathBuf] {
        &self.entries
    }

    /// Returns the number of retained paths.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the list is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Records a path as the most recent entry.
    ///
    /// An existing entry that names the same file is moved to the front instead
    /// of being duplicated, and entries beyond the capacity are dropped from the
    /// end. The path is stored as given; nothing is read or verified.
    pub fn add(&mut self, path: impl AsRef<Path>) {
        if self.capacity == 0 {
            return;
        }
        let path = path.as_ref().to_path_buf();
        if let Some(index) = self
            .entries
            .iter()
            .position(|entry| names_the_same_file(entry, &path))
        {
            self.entries.remove(index);
        }
        self.entries.insert(0, path);
        self.entries.truncate(self.capacity);
    }

    /// Removes every entry that names the given file.
    ///
    /// Returns whether anything was removed.
    pub fn remove(&mut self, path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();
        let before = self.entries.len();
        self.entries
            .retain(|entry| !names_the_same_file(entry, path));
        self.entries.len() != before
    }

    /// Removes every entry.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

impl Default for RecentFiles {
    /// Returns an empty list with [`DEFAULT_RECENT_FILES_CAPACITY`] entries.
    fn default() -> Self {
        Self::new(DEFAULT_RECENT_FILES_CAPACITY)
    }
}

/// Returns whether two paths name the same file.
///
/// Canonicalization is best effort: on Windows it resolves drive-relative and
/// `..` segments and returns a verbatim path, which is a usable comparison key
/// but not something to show. When either side cannot be canonicalized — the file
/// was deleted, or the path is not on this machine — the paths are compared
/// verbatim, which can then keep two spellings of a missing file.
fn names_the_same_file(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}
