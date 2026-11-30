// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! The hardened file-write strategy of the fidelity save.
//!
//! A fidelity copy is rendered in memory first, so a refused edit never touches
//! the filesystem. Writing the copy to a path follows the same discipline as the
//! DOCX writer, crate-locally:
//!
//! 1. The destination's directory is resolved and must exist.
//! 2. A uniquely named temporary file is created there with create-new
//!    semantics, so it never crosses a volume when it is moved.
//! 3. The payload is written, flushed and synced.
//! 4. The temporary file is re-opened and re-imported, which catches truncated
//!    or structurally invalid output instead of trusting the writer.
//! 5. The verified file is moved over the destination, atomically where the
//!    platform replaces an existing file, with a backup-based fallback.
//!
//! Every failure path removes the temporary file and, when a backup was taken,
//! restores it, so a pre-existing destination keeps its bytes.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::edit_error::PptxEditError;
use crate::import::import_pptx_file;

/// How often a unique temporary file name is tried before giving up.
const TEMPORARY_FILE_ATTEMPTS: u32 = 64;

/// Distinguishes temporary files created by this process. It is combined with
/// the process id and wall-clock nanoseconds, and every file is created with
/// create-new semantics, so neither a second process nor a leftover file can
/// share a name.
static TEMPORARY_COUNTER: AtomicU64 = AtomicU64::new(0);
/// Serializes the replace step inside one process. Writers in different
/// processes are not coordinated, and the last one to finish wins.
static REPLACE_LOCK: Mutex<()> = Mutex::new(());

/// Writes `payload` to `destination`, replacing it atomically.
pub(crate) fn write_atomic(destination: &Path, payload: &[u8]) -> Result<(), PptxEditError> {
    write_atomic_with(destination, |file| {
        file.write_all(payload)?;
        Ok(())
    })
}

/// Runs the file strategy with a caller-supplied payload writer.
fn write_atomic_with<F>(destination: &Path, write: F) -> Result<(), PptxEditError>
where
    F: FnOnce(&mut File) -> Result<(), PptxEditError>,
{
    let directory = destination_directory(destination)?;
    let (temporary_path, mut file) = create_temporary_file(&directory)?;
    let mut temporary = TemporaryFileGuard::new(temporary_path);
    write(&mut file)?;
    file.flush()?;
    file.sync_all()?;
    drop(file);
    verify_package_file(temporary.path())?;
    replace_destination(temporary.path(), destination)?;
    temporary.disarm();
    Ok(())
}

/// Resolves and validates the directory a destination is written into.
fn destination_directory(destination: &Path) -> Result<PathBuf, PptxEditError> {
    if destination.file_name().is_none_or(|name| name.is_empty()) || destination.is_dir() {
        return Err(PptxEditError::InvalidDestination(destination.to_path_buf()));
    }
    let directory = parent_directory(destination);
    if !directory.is_dir() {
        return Err(PptxEditError::MissingParentDirectory(directory));
    }
    Ok(directory)
}

/// Returns the directory that holds `destination`, defaulting to the current
/// directory for a bare file name.
fn parent_directory(destination: &Path) -> PathBuf {
    destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// Creates a new, uniquely named file in `directory`.
fn create_temporary_file(directory: &Path) -> Result<(PathBuf, File), PptxEditError> {
    for _ in 0..TEMPORARY_FILE_ATTEMPTS {
        let path = directory.join(temporary_name("write"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(PptxEditError::Io(error)),
        }
    }
    Err(PptxEditError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not create a unique temporary file next to the destination",
    )))
}

fn temporary_name(tag: &str) -> String {
    let counter = TEMPORARY_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!(
        ".tiangong-{tag}-{}-{counter}-{nanos}.tmp",
        std::process::id()
    )
}

/// Removes the temporary file on every path that does not reach the
/// destination. Removal is best effort: the original error is the one the
/// caller needs, and a leftover temporary file never shadows the destination.
struct TemporaryFileGuard {
    path: PathBuf,
    remove_on_drop: bool,
}

impl TemporaryFileGuard {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            remove_on_drop: true,
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    /// Keeps the file, which by then has been moved over the destination.
    fn disarm(&mut self) {
        self.remove_on_drop = false;
    }
}

impl Drop for TemporaryFileGuard {
    fn drop(&mut self) {
        if self.remove_on_drop {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Re-opens `path` and checks that it is a structurally valid PPTX package.
///
/// The public importer is used, so the written file must stay inside the same
/// container and XML budgets the importer is willing to read back. Re-importing
/// the temporary file also proves the payload is not truncated.
fn verify_package_file(path: &Path) -> Result<(), PptxEditError> {
    import_pptx_file(path)
        .map(|_| ())
        .map_err(PptxEditError::from)
}

/// Moves a verified temporary file over `destination`.
///
/// `std::fs::rename` already replaces an existing file on Unix (`rename(2)`) and
/// on Windows (`MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`), and that path is
/// atomic. If the system still refuses the replacement (a read-only or locked
/// destination, a filesystem that does not replace on this platform), the
/// existing destination is renamed to a unique backup sibling, the temporary
/// file is moved into place and the backup is deleted. Between those two
/// renames the destination does not exist: that is the only non-atomic window in
/// this module, and it cannot be removed with safe Rust because `ReplaceFileW`
/// requires `unsafe`.
fn replace_destination(temporary: &Path, destination: &Path) -> Result<(), PptxEditError> {
    let _serialized = REPLACE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match fs::rename(temporary, destination) {
        Ok(()) => Ok(()),
        Err(error) => {
            if destination.exists() {
                replace_with_backup(temporary, destination)
            } else {
                Err(PptxEditError::Io(error))
            }
        }
    }
}

fn replace_with_backup(temporary: &Path, destination: &Path) -> Result<(), PptxEditError> {
    let backup = parent_directory(destination).join(temporary_name("backup"));
    fs::rename(destination, &backup).map_err(|error| {
        PptxEditError::Io(io::Error::new(
            error.kind(),
            format!(
                "the existing destination {} could not be moved aside: {error}; it was left unchanged",
                destination.display()
            ),
        ))
    })?;

    match fs::rename(temporary, destination) {
        Ok(()) => {
            // Best effort: a backup that cannot be deleted leaves the
            // destination valid, so it is not reported as a failure.
            let _ = fs::remove_file(&backup);
            Ok(())
        }
        Err(move_error) => match fs::rename(&backup, destination) {
            Ok(()) => Err(PptxEditError::Io(io::Error::new(
                move_error.kind(),
                format!(
                    "moving the verified temporary file over {} failed: {move_error}; the original destination was restored",
                    destination.display()
                ),
            ))),
            Err(restore_error) => Err(PptxEditError::Io(io::Error::new(
                move_error.kind(),
                format!(
                    "moving the verified temporary file over {} failed: {move_error}; restoring the original also failed: {restore_error}; the original bytes are preserved at {}",
                    destination.display(),
                    backup.display()
                ),
            ))),
        },
    }
}

#[cfg(test)]
mod tests {
    // SPDX-License-Identifier: AGPL-3.0-only
    // Copyright (C) 2026 hoshimiyatenka
    //
    // This file is part of Tiangong Office. See LICENSE and
    // LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

    use super::{temporary_name, write_atomic_with};
    use crate::edit_error::PptxEditError;
    use std::path::Path;

    /// Returns the names of the temporary files a directory still holds.
    fn temporary_entries(directory: &Path) -> Vec<String> {
        let mut names = std::fs::read_dir(directory)
            .expect("the directory is readable")
            .map(|entry| {
                entry
                    .expect("the entry is readable")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name.starts_with(".tiangong-"))
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    #[test]
    fn a_failed_payload_write_keeps_the_destination_and_removes_the_temporary_file() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let destination = directory.path().join("deck.pptx");
        std::fs::write(&destination, b"previous bytes").expect("the destination is written");

        let error = write_atomic_with(&destination, |_| {
            Err(PptxEditError::InvalidText {
                reason: "injected failure".to_owned(),
            })
        })
        .expect_err("the write fails");
        assert!(matches!(error, PptxEditError::InvalidText { .. }));
        assert_eq!(
            std::fs::read(&destination).expect("the destination is readable"),
            b"previous bytes",
            "a failed write leaves the destination untouched"
        );
        assert!(
            temporary_entries(directory.path()).is_empty(),
            "a failed write removes its temporary file"
        );
    }

    #[test]
    fn an_invalid_payload_is_verified_before_replacing_the_destination() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let destination = directory.path().join("deck.pptx");
        std::fs::write(&destination, b"previous bytes").expect("the destination is written");

        // The bytes are written successfully but are not a PPTX package, so the
        // verification step must fail before the destination is replaced.
        let error = write_atomic_with(&destination, |file| {
            std::io::Write::write_all(file, b"not a package")?;
            Ok(())
        })
        .expect_err("the payload does not verify");
        assert!(
            matches!(
                error,
                PptxEditError::InvalidZip(_) | PptxEditError::Package(_)
            ),
            "verification reports the invalid container: {error}"
        );
        assert_eq!(
            std::fs::read(&destination).expect("the destination is readable"),
            b"previous bytes"
        );
        assert!(temporary_entries(directory.path()).is_empty());
    }

    #[test]
    fn temporary_names_are_unique() {
        assert_ne!(temporary_name("write"), temporary_name("write"));
    }
}
