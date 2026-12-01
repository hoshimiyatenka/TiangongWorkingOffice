// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Format detection from a path extension and from package content.

use std::fmt;
use std::io::Cursor;
use std::path::Path;

use tiangong_docx::{DocxError, ImportedDocx, import_docx};
use tiangong_pptx::{ImportedPptx, PptxError, import_pptx};
use tiangong_xlsx::{ImportedXlsx, XlsxError, import_xlsx};

use crate::error::FormatDetectError;

/// The document family a session holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DocumentFormat {
    /// Word processing (`.docx`, `.docm`).
    Word,
    /// Spreadsheet (`.xlsx`, `.xlsm`).
    Spreadsheet,
    /// Presentation (`.pptx`, `.pptm`).
    Presentation,
}

impl DocumentFormat {
    /// Returns the conventional extension of this family without the dot.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Word => "docx",
            Self::Spreadsheet => "xlsx",
            Self::Presentation => "pptx",
        }
    }

    /// Returns a prose name for this family.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Word => "word-processing document",
            Self::Spreadsheet => "spreadsheet",
            Self::Presentation => "presentation",
        }
    }

    /// Returns whether this tranche can write this family.
    ///
    /// All three families have a fidelity writer: DOCX through the import, XLSX
    /// through [`tiangong_xlsx::EditableWorkbook`] and PPTX through
    /// [`tiangong_pptx::PptxEditor`]. The method is kept because a caller
    /// chooses a save policy with it, and because a future read-only family must
    /// not be silently assumed writable.
    #[must_use]
    pub const fn is_writable(self) -> bool {
        true
    }

    /// Maps an OOXML file extension to its family, case-insensitively.
    ///
    /// The leading dot is optional. Only the extensions of this tranche are
    /// recognized: `docx`, `docm`, `xlsx`, `xlsm`, `pptx` and `pptm`. A legacy
    /// binary extension returns `None`; see [`LegacyFormat::from_extension`].
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        let extension = extension.strip_prefix('.').unwrap_or(extension);
        if extension.eq_ignore_ascii_case("docx") || extension.eq_ignore_ascii_case("docm") {
            Some(Self::Word)
        } else if extension.eq_ignore_ascii_case("xlsx") || extension.eq_ignore_ascii_case("xlsm") {
            Some(Self::Spreadsheet)
        } else if extension.eq_ignore_ascii_case("pptx") || extension.eq_ignore_ascii_case("pptm") {
            Some(Self::Presentation)
        } else {
            None
        }
    }
}

impl fmt::Display for DocumentFormat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.display_name())
    }
}

/// The legacy binary Office families that this crate refuses.
///
/// `.doc`, `.dot`, `.xls`, `.xlt`, `.ppt` and `.pot` files are OLE compound
/// files. They are not OPC packages and are out of scope for every importer in
/// this workspace, so they are reported before the file is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LegacyFormat {
    /// A binary Word 97-2003 document or template.
    Word,
    /// A binary Excel 97-2003 workbook or template.
    Spreadsheet,
    /// A binary PowerPoint 97-2003 presentation or template.
    Presentation,
}

impl LegacyFormat {
    /// Maps a legacy binary extension to its family, case-insensitively.
    ///
    /// The leading dot is optional.
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        let extension = extension.strip_prefix('.').unwrap_or(extension);
        if extension.eq_ignore_ascii_case("doc") || extension.eq_ignore_ascii_case("dot") {
            Some(Self::Word)
        } else if extension.eq_ignore_ascii_case("xls") || extension.eq_ignore_ascii_case("xlt") {
            Some(Self::Spreadsheet)
        } else if extension.eq_ignore_ascii_case("ppt") || extension.eq_ignore_ascii_case("pot") {
            Some(Self::Presentation)
        } else {
            None
        }
    }

    /// Returns a prose name for this legacy family.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Word => "binary Word 97-2003 document",
            Self::Spreadsheet => "binary Excel 97-2003 workbook",
            Self::Presentation => "binary PowerPoint 97-2003 presentation",
        }
    }
}

impl fmt::Display for LegacyFormat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.display_name())
    }
}

/// Where a detected format came from.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FormatEvidence {
    /// The extension and the package content name the same family.
    ExtensionAndContent,
    /// Only the package content decided: the path had no extension, or an
    /// extension this crate does not map.
    ContentOnly,
    /// The extension and the package content disagree; the content won.
    ContentOverridesExtension {
        /// The extension as it appears on the path, lowercased.
        extension: String,
        /// The family that extension names.
        extension_format: DocumentFormat,
    },
}

impl FormatEvidence {
    /// Returns whether the extension disagreed with the package content.
    #[must_use]
    pub fn is_mismatch(&self) -> bool {
        matches!(self, Self::ContentOverridesExtension { .. })
    }

    /// Returns the extension that disagreed, if any.
    #[must_use]
    pub fn extension(&self) -> Option<&str> {
        match self {
            Self::ContentOverridesExtension { extension, .. } => Some(extension),
            Self::ExtensionAndContent | Self::ContentOnly => None,
        }
    }

    /// Returns the family the disagreeing extension named, if any.
    #[must_use]
    pub fn extension_format(&self) -> Option<DocumentFormat> {
        match self {
            Self::ContentOverridesExtension {
                extension_format, ..
            } => Some(*extension_format),
            Self::ExtensionAndContent | Self::ContentOnly => None,
        }
    }
}

impl fmt::Display for FormatEvidence {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ExtensionAndContent => formatter.write_str("extension and content agree"),
            Self::ContentOnly => formatter.write_str("content only"),
            Self::ContentOverridesExtension {
                extension,
                extension_format,
            } => write!(
                formatter,
                "the .{extension} extension names a {extension_format} but the content is authoritative"
            ),
        }
    }
}

/// The format detected for one path or byte slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedFormat {
    format: DocumentFormat,
    evidence: FormatEvidence,
}

impl DetectedFormat {
    fn new(format: DocumentFormat, evidence: FormatEvidence) -> Self {
        Self { format, evidence }
    }

    /// Combines a detected family with the extension of the path it came from.
    pub(crate) fn with_extension(format: DocumentFormat, extension: Option<&str>) -> Self {
        Self::new(format, evidence_for(format, extension))
    }

    /// Returns the detected family.
    #[must_use]
    pub fn format(&self) -> DocumentFormat {
        self.format
    }

    /// Returns the evidence that decided the family.
    #[must_use]
    pub fn evidence(&self) -> &FormatEvidence {
        &self.evidence
    }

    /// Returns whether the path extension disagreed with the package content.
    #[must_use]
    pub fn is_mismatch(&self) -> bool {
        self.evidence.is_mismatch()
    }
}

impl fmt::Display for DetectedFormat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} ({})", self.format, self.evidence)
    }
}

/// Detects the format of a file.
///
/// A legacy binary extension is rejected before the file is read. Otherwise the
/// bytes are read once and the main part's content type decides, as described in
/// the crate documentation. A missing or unreadable file is
/// [`FormatDetectError::Io`]; a file whose extension is `.docx` but whose
/// content is not a readable OPC package is a content error, not an extension
/// error, because the content is authoritative.
pub fn detect_format(path: impl AsRef<Path>) -> Result<DetectedFormat, FormatDetectError> {
    let path = path.as_ref();
    let extension = extension_of(path);
    if let Some((format, extension)) = legacy_of(extension.as_deref()) {
        return Err(FormatDetectError::LegacyFormat { format, extension });
    }
    let bytes = std::fs::read(path)?;
    let observed = observe(&bytes)?;
    Ok(DetectedFormat::with_extension(
        observed.format,
        extension.as_deref(),
    ))
}

/// Detects the format of a complete file image held in memory.
///
/// There is no path, so the content alone decides and the evidence is
/// [`FormatEvidence::ContentOnly`]. Empty input is
/// [`FormatDetectError::EmptySource`].
pub fn detect_format_bytes(bytes: &[u8]) -> Result<DetectedFormat, FormatDetectError> {
    let observed = observe(bytes)?;
    Ok(DetectedFormat::new(
        observed.format,
        FormatEvidence::ContentOnly,
    ))
}

/// Lowercases the extension of a path, if it has one.
pub(crate) fn extension_of(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
}

/// Returns the legacy family of an extension, with the extension itself.
pub(crate) fn legacy_of(extension: Option<&str>) -> Option<(LegacyFormat, String)> {
    let extension = extension?;
    let format = LegacyFormat::from_extension(extension)?;
    Some((format, extension.to_owned()))
}

fn evidence_for(format: DocumentFormat, extension: Option<&str>) -> FormatEvidence {
    let Some(raw) = extension else {
        return FormatEvidence::ContentOnly;
    };
    match DocumentFormat::from_extension(raw) {
        Some(extension_format) if extension_format == format => FormatEvidence::ExtensionAndContent,
        Some(extension_format) => FormatEvidence::ContentOverridesExtension {
            extension: raw.to_owned(),
            extension_format,
        },
        None => FormatEvidence::ContentOnly,
    }
}

/// The result of asking the format importers what a package contains.
///
/// `document` is `Some` when an importer accepted the package during the probe,
/// so the caller can reuse the import instead of parsing the same bytes twice.
pub(crate) struct Observation {
    pub(crate) format: DocumentFormat,
    pub(crate) document: Option<ImportedDocument>,
}

/// One family's import, exactly as the probe produced it.
///
/// This stays private to the crate because a session wraps every variant in its
/// editable type; the enum exists only to carry the probe result to
/// [`crate::Session::open`] without a second read of the file.
pub(crate) enum ImportedDocument {
    Word(ImportedDocx),
    Spreadsheet(Box<ImportedXlsx>),
    Presentation(Box<ImportedPptx>),
}

/// Classifies a package by asking the three importers in a fixed order.
///
/// Each importer rejects a package of another family with
/// `UnsupportedContentType(main_part_content_type)`, which is the authoritative
/// answer this function needs, so the probe costs one content-types and one
/// relationships part for a foreign package.
pub(crate) fn observe(bytes: &[u8]) -> Result<Observation, FormatDetectError> {
    if bytes.is_empty() {
        return Err(FormatDetectError::EmptySource);
    }
    if !looks_like_zip(bytes) {
        return Err(FormatDetectError::NotAnOoxmlPackage);
    }

    // The first failure is kept and reported: all three importers read the same
    // package metadata, so a broken metadata part fails identically in each, and
    // the first message is as informative as any later one.
    let first_failure = match import_docx(Cursor::new(bytes)) {
        Ok(document) => {
            return Ok(Observation {
                format: DocumentFormat::Word,
                document: Some(ImportedDocument::Word(document)),
            });
        }
        Err(DocxError::UnsupportedContentType(content_type)) => {
            return classify(&content_type);
        }
        Err(error) => error.to_string(),
    };
    match import_xlsx(Cursor::new(bytes)) {
        Ok(workbook) => {
            return Ok(Observation {
                format: DocumentFormat::Spreadsheet,
                document: Some(ImportedDocument::Spreadsheet(Box::new(workbook))),
            });
        }
        Err(XlsxError::UnsupportedContentType(content_type)) => {
            return classify(&content_type);
        }
        Err(_) => {}
    }
    match import_pptx(Cursor::new(bytes)) {
        Ok(presentation) => {
            return Ok(Observation {
                format: DocumentFormat::Presentation,
                document: Some(ImportedDocument::Presentation(Box::new(presentation))),
            });
        }
        Err(PptxError::UnsupportedContentType(content_type)) => {
            return classify(&content_type);
        }
        Err(_) => {}
    }
    Err(FormatDetectError::CorruptPackage {
        reason: first_failure,
    })
}

/// Maps an authoritative main-part content type to a family.
fn classify(content_type: &str) -> Result<Observation, FormatDetectError> {
    match family_of(content_type) {
        Some(format) => Ok(Observation {
            format,
            document: None,
        }),
        None => Err(FormatDetectError::UnknownContentType {
            content_type: content_type.to_owned(),
        }),
    }
}

/// Maps a main-part content type to a document family.
///
/// The match is on the family marker rather than an exhaustive list, so
/// transitional, strict, template, slideshow and macro-enabled variants of a
/// family are all recognized. Whether a specific variant can be imported is a
/// separate question answered by the importer, which is why macro-enabled word
/// documents and binary workbooks are detected as their family and then fail to
/// import.
fn family_of(content_type: &str) -> Option<DocumentFormat> {
    if content_type.contains("wordprocessingml") || content_type.contains("ms-word") {
        Some(DocumentFormat::Word)
    } else if content_type.contains("spreadsheetml") || content_type.contains("ms-excel") {
        Some(DocumentFormat::Spreadsheet)
    } else if content_type.contains("presentationml") || content_type.contains("ms-powerpoint") {
        Some(DocumentFormat::Presentation)
    } else {
        None
    }
}

/// Returns whether the input starts with a ZIP signature.
///
/// A plain or legacy binary file is rejected here with a clear message instead
/// of surfacing a ZIP parser error, and an empty archive (`PK\x05\x06`) still
/// reaches the importers so they report the missing metadata.
fn looks_like_zip(bytes: &[u8]) -> bool {
    matches!(
        bytes.first_chunk::<4>(),
        Some([b'P', b'K', 0x03, 0x04] | [b'P', b'K', 0x05, 0x06] | [b'P', b'K', 0x07, 0x08])
    )
}
