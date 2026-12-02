// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Structured editable-scope capabilities for imported DOCX packages.
//!
//! Workflow G opens the editable DOCX scope one step at a time. Every optional
//! structure has a stable [`CapabilityId`], a [`CapabilityState`] and a
//! human-readable message, so callers can see what an import may edit without
//! parsing [`FidelityWarning`] strings.
//!
//! The three base structures — plain body paragraphs, character styles and
//! paragraph styles — are always reported as [`CapabilityState::Editable`].
//! Optional structures are reported only when the imported package contains
//! them; hyperlink text, bookmark-adjacent text, simple list text (tranche 2),
//! table cell paragraph text (tranche 3), header/footer paragraph text
//! (tranche 4), note paragraph text (tranche 5) and comment paragraph text
//! (tranche 6) are also `Editable` now, while their markup stays preserved
//! byte-for-byte. Header/footer text, note text and comment text are the
//! structures whose state is decided per import: their static default is the
//! read-only or unsupported state a package gets when no referenced part could
//! be imported, and the import overrides it.
//!
//! [`FidelityWarning`]: crate::FidelityWarning

use std::fmt;

/// Stable identifier for one row of the DOCX editable-scope matrix.
///
/// The variants follow the workflow order: ordinary body paragraphs first,
/// then hyperlinks, bookmarks, lists, tables, headers and footers, notes,
/// comments, tracked revisions and fields. Drawings and equations are the
/// complex structures that have their own switch but are not numbered in the
/// workflow list.
///
/// The enum is non-exhaustive because later tranches add variants; existing
/// variants keep their meaning and never change state silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum CapabilityId {
    /// Ordinary body paragraphs and their text runs.
    PlainBodyParagraphs,
    /// Run properties (`w:rPr`), including `w:rStyle`.
    CharacterStyles,
    /// Paragraph properties (`w:pPr`), including `w:pStyle`.
    ParagraphStyles,
    /// `w:hyperlink` elements inside body paragraphs.
    Hyperlinks,
    /// `w:bookmarkStart` and `w:bookmarkEnd` markers.
    Bookmarks,
    /// Numbered or bulleted paragraphs (`w:numPr` in `w:pPr`).
    SimpleLists,
    /// `w:tbl` tables and their cell text.
    Tables,
    /// Header and footer parts (`word/header*.xml`, `word/footer*.xml`).
    HeaderFooterText,
    /// Footnote and endnote parts and their references.
    FootnotesEndnotes,
    /// Comment anchors, comment references and the comments part.
    Comments,
    /// Tracked insertions, deletions and property changes.
    TrackedRevisions,
    /// Fields and tables of contents (`w:fldSimple`, `w:fldChar`,
    /// `w:instrText`).
    Fields,
    /// Drawings, pictures and embedded objects.
    Drawings,
    /// Equations (`m:oMath`, `m:oMathPara`).
    Equations,
}

/// How far the current build opens one structure for editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CapabilityState {
    /// The structure's text can be edited through the document model and
    /// written back by fidelity save.
    Editable,
    /// The structure is copied verbatim and is never modified. Text that merely
    /// coexists with it in the same paragraph stays editable.
    PreservedReadOnly,
    /// The structure keeps its containing paragraph out of the editable model.
    /// Such paragraphs are preserved verbatim; editing them would need a later
    /// tranche.
    Unsupported,
}

impl CapabilityState {
    /// Returns `true` only for [`CapabilityState::Editable`].
    #[must_use]
    pub const fn is_editable(self) -> bool {
        matches!(self, Self::Editable)
    }
}

/// One structure detected in an imported package, with its openness state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capability {
    id: CapabilityId,
    state: CapabilityState,
    message: String,
}

impl Capability {
    /// Returns the stable structure identifier.
    #[must_use]
    pub const fn id(&self) -> CapabilityId {
        self.id
    }

    /// Returns how far this build opens the structure for editing.
    #[must_use]
    pub const fn state(&self) -> CapabilityState {
        self.state
    }

    /// Returns a human-readable description of the edit and write-back rule.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    pub(crate) fn from_id(id: CapabilityId) -> Self {
        Self {
            id,
            state: id.state(),
            message: id.message().to_owned(),
        }
    }

    /// Builds a capability whose state and message depend on what the import
    /// actually achieved.
    ///
    /// Header and footer text is the first structure whose state is decided per
    /// import: it is `Editable` only when at least one referenced part was
    /// imported, and `PreservedReadOnly` otherwise.
    pub(crate) fn with_state(
        id: CapabilityId,
        state: CapabilityState,
        message: impl Into<String>,
    ) -> Self {
        Self {
            id,
            state,
            message: message.into(),
        }
    }
}

impl CapabilityId {
    /// Returns `true` when a paragraph containing this structure may stay
    /// editable, because the structure itself is preserved in place.
    ///
    /// This is the gate the fidelity parser uses: only `Unsupported`
    /// structures force their host paragraph out of the editable model.
    pub(crate) const fn allows_coexistence(self) -> bool {
        !matches!(self.state(), CapabilityState::Unsupported)
    }

    pub(crate) const fn state(self) -> CapabilityState {
        match self {
            Self::PlainBodyParagraphs
            | Self::CharacterStyles
            | Self::ParagraphStyles
            | Self::Hyperlinks
            | Self::Bookmarks
            | Self::SimpleLists
            | Self::Tables => CapabilityState::Editable,
            // Header/footer and comment text are decided per import: the default
            // here is the state a package gets when no referenced part could be
            // imported, and the import overrides it when one could. Notes use
            // the same rule with an `Unsupported` default, which is what keeps
            // note references out of the editable model when the notes part
            // could not be imported.
            Self::HeaderFooterText | Self::Comments => CapabilityState::PreservedReadOnly,
            Self::FootnotesEndnotes
            | Self::TrackedRevisions
            | Self::Fields
            | Self::Drawings
            | Self::Equations => CapabilityState::Unsupported,
        }
    }

    pub(crate) const fn message(self) -> &'static str {
        match self {
            Self::PlainBodyParagraphs => {
                "ordinary body paragraphs are editable; fidelity save rewrites only their text nodes"
            }
            Self::CharacterStyles => {
                "run properties (w:rPr: bold, italic, colour, size, fonts, rStyle) are preserved byte-for-byte around edited text"
            }
            Self::ParagraphStyles => {
                "paragraph properties (w:pPr: pStyle, spacing, alignment, run defaults) are preserved byte-for-byte around edited text"
            }
            Self::Hyperlinks => {
                "hyperlink text is editable; the w:hyperlink element and its attributes (r:id, w:anchor, w:history) are preserved byte-for-byte and link targets cannot be changed"
            }
            Self::Bookmarks => {
                "bookmark markers (w:bookmarkStart/w:bookmarkEnd) are preserved byte-for-byte; text inside and around them is editable, but bookmark names and ids cannot be renamed or reassigned"
            }
            Self::SimpleLists => {
                "list numbering (w:numPr) is preserved byte-for-byte and list paragraph text is editable; list levels, numbering definitions and adding or removing list paragraphs are not supported"
            }
            Self::Tables => {
                "table cell paragraph text is editable, one model paragraph per cell paragraph; table markup, merges, widths, row and column structure, borders, shading and shadows are preserved byte-for-byte, and adding or removing rows or columns, changing merges, widths or borders and editing table styles are not supported"
            }
            Self::HeaderFooterText => {
                "header and footer paragraph text is editable, one model paragraph per header or footer paragraph; each referenced part is rewritten in place and its markup, the content types and the relationship parts are preserved byte-for-byte, and adding or removing headers or footers, changing which part a section references and switching \u{201c}different first page\u{201d} or odd/even settings are not supported"
            }
            Self::FootnotesEndnotes => {
                "footnote and endnote parts and references are preserved verbatim; note text is only editable when a referenced notes part is imported, otherwise a paragraph with a note reference is not editable; adding or removing notes and changing numbering are not supported"
            }
            Self::Comments => {
                "comment anchors (w:commentRangeStart/w:commentRangeEnd), comment references and the comments part are preserved verbatim; comment text is editable only when the comments part is imported, otherwise a paragraph with a comment reference is not editable; adding or removing comments, repointing references and editing comment metadata are not supported"
            }
            Self::TrackedRevisions => {
                "tracked revisions are preserved verbatim; a paragraph containing revision markup is not editable"
            }
            Self::Fields => {
                "fields and tables of contents (w:fldSimple, w:fldChar, w:instrText) are preserved verbatim; a paragraph containing them is not editable"
            }
            Self::Drawings => {
                "drawings and embedded images are preserved verbatim; a paragraph containing them is not editable"
            }
            Self::Equations => {
                "equations (m:oMath) are preserved verbatim; a paragraph containing them is not editable"
            }
        }
    }
}

impl fmt::Display for CapabilityId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let slug = match self {
            Self::PlainBodyParagraphs => "plain-body-paragraphs",
            Self::CharacterStyles => "character-styles",
            Self::ParagraphStyles => "paragraph-styles",
            Self::Hyperlinks => "hyperlinks",
            Self::Bookmarks => "bookmarks",
            Self::SimpleLists => "simple-lists",
            Self::Tables => "tables",
            Self::HeaderFooterText => "header-footer-text",
            Self::FootnotesEndnotes => "footnotes-endnotes",
            Self::Comments => "comments",
            Self::TrackedRevisions => "tracked-revisions",
            Self::Fields => "fields",
            Self::Drawings => "drawings",
            Self::Equations => "equations",
        };
        formatter.write_str(slug)
    }
}

/// Orders capabilities by [`CapabilityId`] and drops duplicates, so the public
/// list is deterministic regardless of the detection order.
pub(crate) fn normalize(mut capabilities: Vec<Capability>) -> Vec<Capability> {
    capabilities.sort_by_key(Capability::id);
    capabilities.dedup_by_key(|capability| capability.id());
    capabilities
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_identifier_has_a_state_and_a_message() {
        for id in [
            CapabilityId::PlainBodyParagraphs,
            CapabilityId::CharacterStyles,
            CapabilityId::ParagraphStyles,
            CapabilityId::Hyperlinks,
            CapabilityId::Bookmarks,
            CapabilityId::SimpleLists,
            CapabilityId::Tables,
            CapabilityId::HeaderFooterText,
            CapabilityId::FootnotesEndnotes,
            CapabilityId::Comments,
            CapabilityId::TrackedRevisions,
            CapabilityId::Fields,
            CapabilityId::Drawings,
            CapabilityId::Equations,
        ] {
            let capability = Capability::from_id(id);
            assert_eq!(capability.id(), id);
            assert_eq!(capability.state(), id.state());
            assert!(!capability.message().is_empty(), "{id:?}");
            assert!(!id.to_string().is_empty(), "{id:?}");
        }
    }

    #[test]
    fn open_scope_is_editable_and_remaining_scope_is_not() {
        for id in [
            CapabilityId::PlainBodyParagraphs,
            CapabilityId::CharacterStyles,
            CapabilityId::ParagraphStyles,
            CapabilityId::Hyperlinks,
            CapabilityId::Bookmarks,
            CapabilityId::SimpleLists,
            CapabilityId::Tables,
        ] {
            assert_eq!(id.state(), CapabilityState::Editable, "{id:?}");
            assert!(id.state().is_editable(), "{id:?}");
            assert!(id.allows_coexistence(), "{id:?}");
        }
        // Header and footer text reports its generic read-only state; the import
        // promotes it to Editable when a referenced part was imported.
        assert_eq!(
            CapabilityId::HeaderFooterText.state(),
            CapabilityState::PreservedReadOnly
        );
        assert_eq!(
            Capability::with_state(
                CapabilityId::HeaderFooterText,
                CapabilityState::Editable,
                "editable",
            )
            .state(),
            CapabilityState::Editable
        );
        for id in [
            CapabilityId::HeaderFooterText,
            CapabilityId::FootnotesEndnotes,
            CapabilityId::Comments,
            CapabilityId::TrackedRevisions,
            CapabilityId::Fields,
            CapabilityId::Drawings,
            CapabilityId::Equations,
        ] {
            assert!(!id.state().is_editable(), "{id:?}");
        }
        assert!(CapabilityState::Editable.is_editable());
    }

    #[test]
    fn normalization_sorts_by_identifier_and_removes_duplicates() {
        let capabilities = normalize(vec![
            Capability::from_id(CapabilityId::Drawings),
            Capability::from_id(CapabilityId::PlainBodyParagraphs),
            Capability::from_id(CapabilityId::Drawings),
            Capability::from_id(CapabilityId::Bookmarks),
        ]);
        assert_eq!(
            capabilities.iter().map(Capability::id).collect::<Vec<_>>(),
            [
                CapabilityId::PlainBodyParagraphs,
                CapabilityId::Bookmarks,
                CapabilityId::Drawings
            ]
        );
    }
}
