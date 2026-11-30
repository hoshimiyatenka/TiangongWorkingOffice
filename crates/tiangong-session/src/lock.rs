// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Best-effort detection of a file that another program may hold.
//!
//! Safe Rust can open a file with the standard sharing defaults but cannot ask
//! for a specific Win32 share mode or an advisory lock, so this module can only
//! probe. It is not a lock: another process can take the file between the probe
//! and the write, and the DOCX writer's own atomic replace is what protects the
//! destination.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;

/// The result of probing whether a path can be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LockProbe {
    /// The path exists and opening it for writing succeeded, so it is not
    /// read-only and no other process is holding it incompatibly.
    Writable,
    /// The path is a directory, or its read-only attribute is set.
    ///
    /// A directory is reported here because it is never a valid document
    /// destination; the DOCX writer rejects it separately.
    ///
    /// This is a warning for the user, not an enforcement: the writer replaces a
    /// destination by renaming it aside and moving the verified temporary file
    /// into place, which a read-only attribute does not prevent. A session whose
    /// document is read-only can therefore still save, and
    /// [`crate::Session::save`] is the only place where that outcome is decided.
    ReadOnly,
    /// The path exists with no read-only attribute but opening it for writing
    /// failed.
    ///
    /// This is what a document held by another program looks like, and also what
    /// an access-control denial looks like: safe Rust cannot tell the two apart
    /// without Win32 security APIs, so the conservative label is used.
    PossiblyLocked,
}

impl LockProbe {
    /// Returns whether the probe found the path writable.
    #[must_use]
    pub const fn is_writable(self) -> bool {
        matches!(self, Self::Writable)
    }

    /// Returns whether the probe found an existing file that may be held by
    /// another program.
    #[must_use]
    pub const fn may_be_locked(self) -> bool {
        matches!(self, Self::PossiblyLocked)
    }
}

/// Probes whether `path` can be written.
///
/// The probe reads the metadata, rejects a directory and a read-only attribute,
/// and then opens the file for writing **without** truncation, creating or
/// modifying anything. The opened handle is dropped immediately.
///
/// Documented limits:
///
/// - A path that does not exist is reported [`LockProbe::Writable`]: no file lock
///   can exist on a name with no entry. Whether the directory allows creating it
///   is not probed, because proving that needs a create/delete side effect.
/// - A sharing violation and an access-control denial are both reported
///   [`LockProbe::PossiblyLocked`] unless the read-only attribute is set.
/// - The result is a snapshot. A window between the probe and the write always
///   remains (TOCTOU); the DOCX writer's atomic replace is the real guarantee that
///   a failed save does not damage the previous file.
/// - Opening for writing can itself be refused by a file the current process is
///   already holding; the probe does not exempt its own process.
pub fn probe_writable(path: impl AsRef<Path>) -> LockProbe {
    let path = path.as_ref();
    match fs::metadata(path) {
        Ok(metadata) => {
            if metadata.is_dir() || metadata.permissions().readonly() {
                return LockProbe::ReadOnly;
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return LockProbe::Writable,
        Err(_) => return LockProbe::PossiblyLocked,
    }
    match OpenOptions::new().write(true).open(path) {
        Ok(file) => {
            drop(file);
            LockProbe::Writable
        }
        Err(_) => {
            // Re-read the attribute: the failure may be a read-only file that the
            // first check saw as writable, or a lock that changed the attribute.
            if fs::metadata(path).is_ok_and(|metadata| metadata.permissions().readonly()) {
                LockProbe::ReadOnly
            } else {
                LockProbe::PossiblyLocked
            }
        }
    }
}
