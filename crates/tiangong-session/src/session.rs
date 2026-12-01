// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! One open document: identity, document, modification and save state.

use std::fmt;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tiangong_docx::{Editor, ImportedDocx, import_docx};
use tiangong_pptx::{PptxEditError, PptxEditor, import_pptx};
use tiangong_xlsx::{EditableWorkbook, import_xlsx};

use crate::autosave::{AutosaveDecision, AutosaveOutcome};
use crate::detect::{
    DetectedFormat, DocumentFormat, FormatEvidence, ImportedDocument, LegacyFormat, extension_of,
    legacy_of, observe,
};
use crate::document::{DocumentState, SaveState, SessionDocument};
use crate::error::{FormatDetectError, FormatError, SessionError, SessionWarning};

/// One open document and everything the frontend needs to show it.
///
/// A session owns the imported document, the detected format, the source path
/// and the two state values. See the crate documentation for the state machine,
/// the save policy per format and the failure-recovery rules.
pub struct Session {
    document: SessionDocument,
    detected: DetectedFormat,
    path: PathBuf,
    state: DocumentState,
    save_state: SaveState,
}

impl fmt::Debug for Session {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Session")
            .field("format", &self.detected.format())
            .field("path", &self.path)
            .field("state", &self.state)
            .field("save_state", &self.save_state)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Opens a file and detects its format from the package content.
    ///
    /// A legacy binary extension (`.doc`, `.xls`, `.ppt` and their templates) is
    /// rejected before the file is read. Otherwise the file is read once: the
    /// content decides the format, and when it disagrees with the extension the
    /// content wins and the session reports a
    /// [`SessionWarning`] from [`Session::warnings`]. See
    /// [`Session::detected`].
    ///
    /// On failure no session exists, so no state can leak: the caller keeps
    /// whatever it had before.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SessionError> {
        let path = path.as_ref();
        let extension = extension_of(path);
        if let Some((format, extension)) = legacy_of(extension.as_deref()) {
            return Err(SessionError::Detect(FormatDetectError::LegacyFormat {
                format,
                extension,
            }));
        }
        let bytes = fs::read(path)?;
        let observed = observe(&bytes).map_err(SessionError::Detect)?;
        let format = observed.format;
        let document = match observed.document {
            Some(imported) => document_from_import(imported)?,
            None => import_bytes(format, &bytes)?,
        };
        Ok(Self {
            document,
            detected: DetectedFormat::with_extension(format, extension.as_deref()),
            path: path.to_path_buf(),
            state: DocumentState::Clean,
            save_state: SaveState::NotSaved,
        })
    }

    /// Returns the detected format, including the evidence that decided it.
    #[must_use]
    pub fn detected(&self) -> &DetectedFormat {
        &self.detected
    }

    /// Returns the detected document family.
    #[must_use]
    pub fn format(&self) -> DocumentFormat {
        self.detected.format()
    }

    /// Returns the path this session saves to and reverts from.
    ///
    /// It is the path [`Session::open`] was given, or the path of a successful
    /// [`Session::save_as`]. It is the authority for file identity: a session
    /// imports the bytes it already read for detection, so the wrapped import's
    /// own `source_path()` is `None`.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Borrows the imported document.
    #[must_use]
    pub fn document(&self) -> &SessionDocument {
        &self.document
    }

    /// Consumes the session and returns the imported document.
    #[must_use]
    pub fn into_document(self) -> SessionDocument {
        self.document
    }

    /// Consumes the session and returns the DOCX import, if it holds one.
    #[must_use]
    pub fn into_word(self) -> Option<ImportedDocx> {
        self.document.into_word()
    }

    /// Borrows the DOCX import, if this is a word session.
    #[must_use]
    pub fn as_word(&self) -> Option<&ImportedDocx> {
        self.document.as_word()
    }

    /// Borrows the XLSX workbook, if this is a spreadsheet session.
    ///
    /// The workbook is the editable one: [`EditableWorkbook::workbook`] is the
    /// read-only model, and [`Session::as_spreadsheet_mut`] is how a caller
    /// edits it before saving.
    #[must_use]
    pub fn as_spreadsheet(&self) -> Option<&EditableWorkbook> {
        self.document.as_spreadsheet()
    }

    /// Borrows the XLSX workbook for editing, if this is a spreadsheet session.
    ///
    /// The session does not mark itself modified: call
    /// [`Session::mark_modified`] once the edit is done, then [`Session::save`].
    /// The edit lives in the session's workbook, so the next save writes it.
    pub fn as_spreadsheet_mut(&mut self) -> Option<&mut EditableWorkbook> {
        self.document.as_spreadsheet_mut()
    }

    /// Borrows the PPTX presentation, if this is a presentation session.
    ///
    /// The presentation is the editable editor: [`PptxEditor::source`] is the
    /// import, and [`Session::as_presentation_mut`] is how a caller edits it
    /// before saving.
    #[must_use]
    pub fn as_presentation(&self) -> Option<&PptxEditor> {
        self.document.as_presentation()
    }

    /// Borrows the PPTX presentation for editing, if this is a presentation
    /// session.
    ///
    /// The session does not mark itself modified: call
    /// [`Session::mark_modified`] once the edit is done, then [`Session::save`].
    pub fn as_presentation_mut(&mut self) -> Option<&mut PptxEditor> {
        self.document.as_presentation_mut()
    }

    /// Returns the unified warnings of this session.
    ///
    /// The list starts with the extension/content disagreement, when there is
    /// one, and continues with the warnings the current document retains. A
    /// spreadsheet session reports the import warnings of its workbook; a
    /// presentation session reports the import warnings of its editor plus the
    /// editor's read-only-scope notice. It is rebuilt on every call.
    #[must_use]
    pub fn warnings(&self) -> Vec<SessionWarning> {
        let mut warnings = Vec::new();
        if let FormatEvidence::ContentOverridesExtension {
            extension,
            extension_format,
        } = self.detected.evidence()
        {
            warnings.push(SessionWarning::new(
                self.format(),
                format!(
                    "the file extension is .{extension}, which names a {extension_format}, but the package contains a {}; the package content decides the format, so this session holds a {}, and saving in place is refused because the name contradicts the content (save as under a matching name instead)",
                    self.format().display_name(),
                    self.format().display_name()
                ),
            ));
        }
        warnings.extend(self.document.warnings());
        warnings
    }

    /// Returns whether the document has unsaved edits.
    #[must_use]
    pub fn state(&self) -> DocumentState {
        self.state
    }

    /// Returns whether the document has unsaved edits.
    #[must_use]
    pub fn is_modified(&self) -> bool {
        self.state.is_modified()
    }

    /// Marks the document as modified after an edit.
    ///
    /// This does not change [`Session::save_state`]: an edit is not a save
    /// attempt. It is a no-op when the document is already modified.
    pub fn mark_modified(&mut self) {
        self.state = DocumentState::Modified;
    }

    /// Records that the current document is on disk.
    ///
    /// This is for a caller that saved the file through another path; it clears
    /// the modified flag and records [`SaveState::Saved`] at the current time. A
    /// session's own writes go through [`Session::save`] and
    /// [`Session::save_as`], which do the same on success.
    pub fn mark_saved(&mut self) {
        self.state = DocumentState::Clean;
        self.save_state = SaveState::Saved {
            at: SystemTime::now(),
        };
    }

    /// Returns what the last save attempt did.
    #[must_use]
    pub fn save_state(&self) -> &SaveState {
        &self.save_state
    }

    /// Returns an [`Editor`] over a copy of the word document, if this is a word
    /// session.
    ///
    /// The editor works on its own copy. Hand it to
    /// [`Session::commit_word_editor`] when the edits are done; until then the
    /// session's document, state and save state are unchanged, so a cancelled
    /// edit needs no rollback.
    #[must_use]
    pub fn word_editor(&self) -> Option<Editor> {
        self.document
            .as_word()
            .map(|document| Editor::new(document.document().clone()))
    }

    /// Replaces the word document with the editor's document.
    ///
    /// Returns `true` when the text changed, that is when the session now holds a
    /// different document and has been marked modified. Returns `false` when the
    /// editor's document is identical to the session's — for example an edit that
    /// was undone — and when the session is not a word session.
    ///
    /// The paragraph identities and order are preserved by [`Editor`], which is
    /// what fidelity save validates before writing.
    pub fn commit_word_editor(&mut self, editor: Editor) -> bool {
        let document = editor.into_document();
        let changed = match &self.document {
            SessionDocument::Word(current) => current.document() != &document,
            _ => return false,
        };
        if !changed {
            return false;
        }
        if let SessionDocument::Word(current) = &mut self.document {
            current.replace_document(document);
        }
        self.mark_modified();
        true
    }

    /// Saves to the source path with the format's fidelity writer.
    ///
    /// The DOCX, XLSX and PPTX writers share one strategy: the payload is built
    /// from the in-memory snapshot and edit trail, written to a temporary file
    /// next to the destination, verified and only then moved over the
    /// destination. A failure therefore leaves the previous file byte-identical
    /// and a retry is safe. On success the document becomes clean and
    /// [`SaveState::Saved`] is recorded.
    ///
    /// The session path is validated like a save-as destination: when its
    /// extension names another Office family — a word document opened from
    /// `report.xlsx`, which detection allowed because the content is
    /// authoritative — the save is refused with
    /// [`SessionError::ExtensionMismatch`] rather than writing a package under a
    /// name that contradicts it. [`Session::save_as`] with a matching name is the
    /// remedy, and [`Session::warnings`] says so up front.
    pub fn save(&mut self) -> Result<(), SessionError> {
        let destination = self.path.clone();
        self.save_fidelity(destination, true)
    }

    /// Saves to `path` and adopts it as the session's path on success.
    ///
    /// The write is the same fidelity save as [`Session::save`]. A destination
    /// whose extension names another Office family — or a legacy binary format —
    /// is refused with [`SessionError::ExtensionMismatch`] before anything is
    /// written; a path without an extension, or with an extension this crate does
    /// not map, is accepted.
    pub fn save_as(&mut self, path: impl AsRef<Path>) -> Result<(), SessionError> {
        self.save_fidelity(path.as_ref().to_path_buf(), true)
    }

    /// Writes the word document as a new minimal body-only DOCX package.
    ///
    /// This is a lossy export, not a fidelity save: it creates a new package that
    /// contains only the body paragraphs and their text, so styles, tables,
    /// headers, footers, notes and every other part of the original are dropped.
    /// Use [`Session::save`] or [`Session::save_as`] to keep them.
    ///
    /// The export does not change the session's path, document state or save
    /// state, because the session's fidelity snapshot still describes the
    /// original package; the `&self` receiver enforces that. A failure is
    /// reported to the caller and recorded nowhere else.
    ///
    /// Only a word session has this export. A spreadsheet or presentation
    /// session returns [`SessionError::UnsupportedSave`] before the destination
    /// is touched: a body-only DOCX of a workbook or deck would be a format
    /// conversion this crate does not perform.
    pub fn save_as_new_docx(&self, path: impl AsRef<Path>) -> Result<(), SessionError> {
        let destination = path.as_ref();
        let document = match &self.document {
            SessionDocument::Word(document) => document,
            _ => return Err(unsupported_new_docx(self.format())),
        };
        self.check_destination(destination)?;
        document
            .write_as_new_docx(destination)
            .map_err(|error| SessionError::Save {
                format: DocumentFormat::Word,
                path: destination.to_path_buf(),
                source: FormatError::Word(error),
            })
    }

    /// Reloads the document from the session's source path.
    ///
    /// The document is imported afresh from [`Session::path`] with no reliance
    /// on the in-memory edit trail, so every unsaved edit is discarded and the
    /// session returns to the freshly opened state: clean, with
    /// [`SaveState::NotSaved`]. Word, spreadsheet and presentation sessions all
    /// reload through the same open pipeline, including format detection.
    ///
    /// A failed reload — the source path was deleted, or no longer holds a
    /// readable package — leaves the current document and both state values
    /// untouched, so the caller keeps its edits and can retry or save elsewhere.
    pub fn revert(&mut self) -> Result<(), SessionError> {
        let reloaded = Self::open(&self.path)?;
        self.document = reloaded.document;
        self.detected = reloaded.detected;
        self.state = DocumentState::Clean;
        self.save_state = SaveState::NotSaved;
        Ok(())
    }

    /// Executes an autosave decision.
    ///
    /// [`AutosaveDecision::Skip`] does nothing. [`AutosaveDecision::Save`] is
    /// [`Session::save`]. [`AutosaveDecision::SaveTo`] writes a fidelity recovery
    /// copy to the given path and leaves the source file, the document state and
    /// the save state alone on success, so a recovery file can never make the
    /// session look saved. A failed write records [`SaveState::Failed`].
    ///
    /// The caller owns the schedule; this method performs one decision.
    pub fn apply_autosave(
        &mut self,
        decision: AutosaveDecision,
    ) -> Result<AutosaveOutcome, SessionError> {
        match decision {
            AutosaveDecision::Skip => Ok(AutosaveOutcome::Skipped),
            AutosaveDecision::Save => {
                self.save()?;
                Ok(AutosaveOutcome::Saved {
                    path: self.path.clone(),
                    in_place: true,
                })
            }
            AutosaveDecision::SaveTo(path) => {
                self.save_fidelity(path.clone(), false)?;
                Ok(AutosaveOutcome::Saved {
                    path,
                    in_place: false,
                })
            }
        }
    }

    /// Writes the fidelity copy and applies the state transitions.
    ///
    /// The format decides the writer: [`ImportedDocx`],
    /// [`EditableWorkbook`] and [`PptxEditor`] each expose the same atomic
    /// `write_fidelity_copy_file`. `adopt` selects save semantics: `true` for
    /// [`Session::save`] and [`Session::save_as`], which move the source path,
    /// clear the modified flag and record [`SaveState::Saved`]; `false` for a
    /// recovery copy, which changes nothing on success. Every failure records
    /// [`SaveState::Failed`] and leaves the destination untouched, because every
    /// writer is atomic.
    fn save_fidelity(&mut self, destination: PathBuf, adopt: bool) -> Result<(), SessionError> {
        self.check_destination(&destination)?;
        let format = self.format();
        let result = match &self.document {
            SessionDocument::Word(document) => document
                .write_fidelity_copy_file(&destination)
                .map_err(FormatError::Word),
            SessionDocument::Spreadsheet(workbook) => workbook
                .write_fidelity_copy_file(&destination)
                .map_err(FormatError::Spreadsheet),
            SessionDocument::Presentation(presentation) => presentation
                .write_fidelity_copy_file(&destination)
                .map_err(FormatError::PresentationEdit),
        };
        match result {
            Ok(()) => {
                if adopt {
                    self.path = destination;
                    self.state = DocumentState::Clean;
                    self.save_state = SaveState::Saved {
                        at: SystemTime::now(),
                    };
                }
                Ok(())
            }
            Err(error) => {
                self.save_state = SaveState::Failed {
                    message: error.to_string(),
                };
                Err(SessionError::Save {
                    format,
                    path: destination,
                    source: error,
                })
            }
        }
    }

    /// Rejects a destination whose extension names another Office format.
    ///
    /// The check is deliberately narrow: a known OOXML extension of another
    /// family, or a legacy binary extension, is refused; an unknown or absent
    /// extension is accepted, because backup suffixes and scratch names are the
    /// caller's business. Only the extension is inspected, so a file whose
    /// content disagrees can still be overwritten; the byte-level guarantee is
    /// the writer's.
    fn check_destination(&self, destination: &Path) -> Result<(), SessionError> {
        let Some(extension) = extension_of(destination) else {
            return Ok(());
        };
        let mismatch = match DocumentFormat::from_extension(&extension) {
            Some(format) => format != self.format(),
            None => LegacyFormat::from_extension(&extension).is_some(),
        };
        if mismatch {
            return Err(SessionError::ExtensionMismatch {
                session: self.format(),
                path: destination.to_path_buf(),
                extension,
            });
        }
        Ok(())
    }
}

/// Wraps an import the detection probe already produced, without a second read.
///
/// The DOCX import is its own editable type. The other two crates separate a
/// read-only import from an editor, so the import is handed to the editor here:
/// [`EditableWorkbook::from_import`] takes ownership without copying, and the
/// presentation editor is built from the import's package snapshot.
fn document_from_import(imported: ImportedDocument) -> Result<SessionDocument, SessionError> {
    match imported {
        ImportedDocument::Word(document) => Ok(SessionDocument::Word(document)),
        ImportedDocument::Spreadsheet(workbook) => Ok(SessionDocument::Spreadsheet(
            EditableWorkbook::from_import(*workbook),
        )),
        ImportedDocument::Presentation(presentation) => editor_from_import(*presentation),
    }
}

/// Builds the editable presentation over an already imported package.
fn editor_from_import(
    imported: tiangong_pptx::ImportedPptx,
) -> Result<SessionDocument, SessionError> {
    PptxEditor::open(imported)
        .map(SessionDocument::Presentation)
        .map_err(|error: PptxEditError| SessionError::Import {
            format: DocumentFormat::Presentation,
            source: FormatError::PresentationEdit(error),
        })
}

/// Imports already-read bytes for a family detected without an accepted import.
fn import_bytes(format: DocumentFormat, bytes: &[u8]) -> Result<SessionDocument, SessionError> {
    match format {
        DocumentFormat::Word => import_docx(Cursor::new(bytes))
            .map(SessionDocument::Word)
            .map_err(|error| SessionError::Import {
                format,
                source: FormatError::Word(error),
            }),
        DocumentFormat::Spreadsheet => import_xlsx(Cursor::new(bytes))
            .map(|workbook| SessionDocument::Spreadsheet(EditableWorkbook::from_import(workbook)))
            .map_err(|error| SessionError::Import {
                format,
                source: FormatError::Spreadsheet(error),
            }),
        DocumentFormat::Presentation => import_pptx(Cursor::new(bytes))
            .map_err(|error| SessionError::Import {
                format,
                source: FormatError::Presentation(error),
            })
            .and_then(editor_from_import),
    }
}

/// The error for a new-DOCX export from a non-word session.
fn unsupported_new_docx(format: DocumentFormat) -> SessionError {
    let reason = match format {
        DocumentFormat::Word => {
            "the word document has a body-only export, so this error is not produced for it"
        }
        DocumentFormat::Spreadsheet => {
            "a new body-only DOCX can only be written from a word-processing session; save this spreadsheet with save() or save_as() to keep its own package, or export it as XLSX"
        }
        DocumentFormat::Presentation => {
            "a new body-only DOCX can only be written from a word-processing session; save this presentation with save() or save_as() to keep its own package, or export it as PPTX"
        }
    };
    SessionError::UnsupportedSave {
        format,
        reason: reason.to_owned(),
    }
}
