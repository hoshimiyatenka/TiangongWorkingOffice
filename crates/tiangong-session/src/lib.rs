// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! UI-independent document sessions for Tiangong Office.
//!
//! A session is one open file: the imported document, the format it was
//! detected as, its source path, whether it is modified, and what the last
//! save attempt did. This crate composes [`tiangong_docx`],
//! [`tiangong_xlsx`] and [`tiangong_pptx`]; it adds no parser and no file
//! format of its own.
//!
//! # Format detection
//!
//! [`DocumentFormat`] is one of three families: word processing, spreadsheet
//! and presentation. [`detect_format`] looks at a path and
//! [`detect_format_bytes`] at bytes alone.
//!
//! The file extension is a hint; the package content decides. The main part's
//! content type — the value `[Content_Types].xml` declares for the part that
//! `_rels/.rels` names — is authoritative, because an OPC package describes
//! itself. A `.docx` that contains a spreadsheet is therefore opened as a
//! spreadsheet, and the disagreement is reported as
//! [`FormatEvidence::ContentOverridesExtension`] and as a
//! [`SessionWarning`] on the session. Refusing a mislabelled file would hide a
//! readable document; converting or renaming it is a frontend decision.
//!
//! The content type is obtained by asking the three format importers, which
//! already resolve `_rels/.rels` and `[Content_Types].xml` with their documented
//! size caps. An importer that rejects the package because the main part
//! belongs to another family returns that content type, which is then mapped to
//! a [`DocumentFormat`]. This keeps one OPC reader in the workspace and means
//! this crate needs no ZIP or XML dependency.
//!
//! Saving is stricter than opening. A destination — including the session's own
//! path — whose extension names another family, or a legacy binary format, is
//! refused with [`SessionError::ExtensionMismatch`], so a mislabelled file opens
//! and can be inspected, but it must be saved under a name that matches its
//! content. The mismatch warning says so before the user tries.
//!
//! Extensions `.doc`, `.xls` and `.ppt` (and their `.dot`/`.xlt`/`.pot`
//! templates) name the legacy binary formats. They are rejected up front with
//! [`FormatDetectError::LegacyFormat`] without reading the file: those formats
//! are OLE compound files, not OPC packages, and parsing them is out of scope.
//!
//! Detection reports the document *family*. A package that belongs to a family
//! but uses a main-part content type outside the read-only importer's scope —
//! binary `.xlsb` workbooks, macro-enabled `.docm` word documents — is detected
//! as that family and then fails to import with
//! [`SessionError::Import`]. Detection never claims that a file can be edited.
//!
//! # Session state
//!
//! [`Session`] holds a [`SessionDocument`] and two independent state values:
//!
//! - [`DocumentState`] is `Clean` or `Modified`. It is *not* inferred from the
//!   model: the caller calls [`Session::mark_modified`] after an edit, or uses
//!   [`Session::commit_word_editor`], which compares the editor's document with
//!   the session's and marks the session modified only when the text changed.
//! - [`SaveState`] is `NotSaved`, `Saved { at }` or `Failed { message }`. It is
//!   updated by [`Session::save`], [`Session::save_as`], [`Session::mark_saved`],
//!   [`Session::revert`] and autosave copies; never by an edit.
//!
//! ```text
//! open ──► Clean / NotSaved
//!   │            ▲
//!   │ edit       │ save(), save_as(), mark_saved()
//!   ▼            │
//! Modified ──────┘        save failure: Modified / Failed { message }
//!   │
//!   └── revert() ──► Clean / NotSaved (reloaded from the source path)
//! ```
//!
//! # Save policy per format
//!
//! All three families are editable and all three save with the same discipline.
//!
//! - Word: [`Session::save`] and [`Session::save_as`] write a fidelity copy
//!   with [`tiangong_docx::ImportedDocx::write_fidelity_copy_file`].
//!   [`Session::save_as_new_docx`] writes the minimal body-only package with
//!   [`tiangong_docx::ImportedDocx::write_as_new_docx`]; it is a lossy export
//!   and leaves the path, the document state and the save state untouched.
//! - Spreadsheet: [`SessionDocument::Spreadsheet`] holds an
//!   [`tiangong_xlsx::EditableWorkbook`]. Edits through
//!   [`Session::as_spreadsheet_mut`] stay in the session, and `save`/`save_as`
//!   write them with
//!   [`tiangong_xlsx::EditableWorkbook::write_fidelity_copy_file`].
//! - Presentation: [`SessionDocument::Presentation`] holds a
//!   [`tiangong_pptx::PptxEditor`]. Edits through
//!   [`Session::as_presentation_mut`] stay in the session, and `save`/`save_as`
//!   write them with
//!   [`tiangong_pptx::PptxEditor::write_fidelity_copy_file`].
//!
//! Each writer serializes into a unique temporary file next to the destination,
//! verifies the container and only then replaces the destination, so a failed
//! save leaves the previous file byte-identical and saving over the path the
//! document was imported from is safe. `save_as` adopts the new path on success.
//! Only [`Session::save_as_new_docx`] is word-only; the other families return
//! [`SessionError::UnsupportedSave`] for it.
//!
//! [`Session::revert`] reloads the document from its source path for every
//! family: the fresh import discards the in-memory edit trail, and a failed
//! reload leaves the session untouched.
//!
//! # Failure recovery
//!
//! [`Session::open`] returns a [`Result`], so a failed open leaves no session
//! behind. A failed save keeps the modified document in memory, records
//! [`SaveState::Failed`] with the writer's message, and can be retried — after
//! the cause is fixed, a second [`Session::save`] succeeds and the document
//! becomes clean. A failed [`Session::revert`] leaves the session's document and
//! state untouched.
//!
//! # Recent files and autosave
//!
//! [`RecentFiles`] is an in-memory most-recent-first list; this crate does not
//! choose an application data directory, so persisting it is the frontend's job.
//!
//! Autosave is an interface, not a service: [`AutoSaveHook`] lets a frontend
//! decide on each of its own ticks, [`AutosavePolicy`] is a ready-made
//! interval-plus-modified rule, and [`Session::apply_autosave`] executes the
//! decision, including writing a recovery copy that leaves the source file and
//! the session state alone. This crate starts no thread and owns no timer;
//! scheduling belongs to the frontend.
//!
//! # Lock detection
//!
//! [`probe_writable`] is a best-effort probe, not a lock: it reads the file's
//! read-only attribute and tries to open it for writing without truncation.
//! Safe Rust cannot request Win32 share modes or advisory locks, so the probe
//! cannot distinguish a sharing violation from an access-control denial, and
//! the result can be stale as soon as it is returned. See [`LockProbe`].
//!
//! The probe is advisory in both directions. A file held by another program is
//! reported [`LockProbe::PossiblyLocked`] and the save fails with
//! [`SessionError::Save`]; a file that merely carries the read-only attribute is
//! reported [`LockProbe::ReadOnly`] but can still be saved, because the DOCX
//! writer replaces the destination by renaming it aside and does not need the
//! destination to be writable. A frontend should offer the attribute as a
//! confirmation, not as a wall.
//!
//! # Deferred crate split
//!
//! The workflow plan sketches a split into `tiangong-core`, `tiangong-editor`,
//! `tiangong-package`, `tiangong-bench` and `tiangong-cli`. This tranche
//! deliberately does not perform it: the three format crates are green and
//! documented, and moving their code would change no behaviour while making
//! every existing test and benchmark move. The session boundary delivered here
//! is what the planned split needs — a single place that owns file identity,
//! document state and save policy — so the split can be performed later as a
//! mechanical move behind this API. Database and network synchronisation remain
//! deferred as well; sessions use the local file system only.
//!
//! # Guarantees
//!
//! No `unsafe`, no panics on input, and no third-party dependency. Every public
//! entry point returns a result or a documented state; malformed files produce
//! typed errors from the format crates.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod autosave;
mod detect;
mod document;
mod error;
mod lock;
mod recent;
mod session;

pub use autosave::{AutoSaveHook, AutosaveDecision, AutosaveOutcome, AutosavePolicy};
pub use detect::{
    DetectedFormat, DocumentFormat, FormatEvidence, LegacyFormat, detect_format,
    detect_format_bytes,
};
pub use document::{DocumentState, SaveState, SessionDocument};
pub use error::{FormatDetectError, FormatError, SessionError, SessionWarning};
pub use lock::{LockProbe, probe_writable};
pub use recent::{DEFAULT_RECENT_FILES_CAPACITY, RecentFiles};
pub use session::Session;
