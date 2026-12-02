// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! XLSX package import and part resolution.

use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use crate::error::{XlsxError, XlsxWarning};
use crate::limits;
use crate::model::{
    PreservedPart, PreservedPartKind, Sheet, SheetKind, SheetRelationship, SheetRelationshipKind,
    Styles, TargetMode, Workbook,
};
use crate::package::{
    CONTENT_TYPES_PART, ROOT_RELATIONSHIPS_PART, Relationship, open_archive, parse_content_types,
    parse_relationships, read_part_optional, read_part_required, relationship_type_suffix,
    relationships_part_name, resolve_part_target, validate_archive_budget,
};
use crate::shared_strings::{SharedStringTable, parse_shared_strings};
use crate::styles::parse_styles;
use crate::workbook::parse_workbook;
use crate::worksheet::parse_worksheet;

/// OfficeDocument relationship types of transitional and strict OOXML.
const OFFICE_DOCUMENT_RELATIONSHIP_TYPES: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument",
];

/// Main-part content types this importer accepts.
///
/// Templates are accepted like ordinary workbooks; macro-enabled packages are
/// accepted read-only. Anything else is [`XlsxError::UnsupportedContentType`].
pub(crate) const SPREADSHEET_MAIN_CONTENT_TYPES: [&str; 4] = [
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
    "application/vnd.ms-excel.sheet.macroEnabled.main+xml",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.template.main+xml",
    "application/vnd.ms-excel.template.macroEnabled.main+xml",
];

/// Main-part content types that may contain VBA.
const MACRO_MAIN_CONTENT_TYPES: [&str; 2] = [
    "application/vnd.ms-excel.sheet.macroEnabled.main+xml",
    "application/vnd.ms-excel.template.macroEnabled.main+xml",
];

/// An imported XLSX workbook and the original package it came from.
///
/// The package bytes are an in-memory snapshot, so a later tranche can write a
/// fidelity copy without reading the source again. This tranche itself is
/// read-only: no writer is exposed.
///
/// Import resolves the workbook through the root relationship, resolves
/// worksheets through the workbook relationships, and parses only the parts it
/// models (workbook, shared strings, styles and each worksheet). Drawings,
/// charts, images, VBA projects, pivot tables and external links are left
/// untouched in the snapshot and reported through [`ImportedXlsx::warnings`].
#[derive(Debug, Clone)]
pub struct ImportedXlsx {
    package: Vec<u8>,
    source_path: Option<PathBuf>,
    workbook: Workbook,
    preserved_parts: Vec<PreservedPart>,
    warnings: Vec<XlsxWarning>,
}

impl ImportedXlsx {
    /// Returns the original package bytes.
    ///
    /// These are exactly the bytes that were imported, so every part that the
    /// importer did not rewrite is still available for a future fidelity save.
    #[must_use]
    pub fn package(&self) -> &[u8] {
        &self.package
    }

    /// Returns the source path when this value came from [`import_xlsx_file`].
    #[must_use]
    pub fn source_path(&self) -> Option<&Path> {
        self.source_path.as_deref()
    }

    /// Borrows the imported workbook.
    #[must_use]
    pub fn workbook(&self) -> &Workbook {
        &self.workbook
    }

    /// Borrows the imported workbook for editing.
    ///
    /// Only [`EditableWorkbook`](crate::EditableWorkbook) uses this: a caller
    /// that mutates the model outside the editor would bypass the dirty-sheet
    /// tracking that decides which parts a fidelity save rewrites.
    pub(crate) fn workbook_mut(&mut self) -> &mut Workbook {
        &mut self.workbook
    }

    /// Consumes the import and returns its workbook.
    #[must_use]
    pub fn into_workbook(self) -> Workbook {
        self.workbook
    }

    /// Returns the non-fatal warnings, in deterministic import order.
    #[must_use]
    pub fn warnings(&self) -> &[XlsxWarning] {
        &self.warnings
    }

    /// Returns the drawing, chart and image parts referenced by sheets.
    ///
    /// None of these parts is parsed; they are recorded so a caller can tell
    /// the user what is preserved, and so a later fidelity writer knows they
    /// matter.
    #[must_use]
    pub fn preserved_parts(&self) -> &[PreservedPart] {
        &self.preserved_parts
    }
}

/// Imports an XLSX package from any reader.
///
/// The whole package is buffered because the snapshot is retained. Read-only
/// limits apply per part; see the crate documentation of `limits`.
pub fn import_xlsx<R: Read + Seek>(mut reader: R) -> Result<ImportedXlsx, XlsxError> {
    let package = read_bounded(&mut reader)?;
    import_package(package, None)
}

/// Imports an XLSX package from a file.
///
/// The file is opened read-only and never modified.
pub fn import_xlsx_file(path: impl AsRef<Path>) -> Result<ImportedXlsx, XlsxError> {
    let path = path.as_ref();
    // Reject an oversized package from its metadata, before the bytes are read.
    let length = std::fs::metadata(path)?.len();
    if length > limits::MAX_PACKAGE_BYTES {
        return Err(XlsxError::InvalidZip(format!(
            "the package is {length} bytes, above the {}-byte package limit",
            limits::MAX_PACKAGE_BYTES
        )));
    }
    let package = std::fs::read(path)?;
    import_package(package, Some(path.to_path_buf()))
}

/// Buffers a package, refusing to read past [`limits::MAX_PACKAGE_BYTES`].
///
/// The snapshot is retained for a later fidelity save, so the compressed file
/// itself is bounded as well as its declared parts.
fn read_bounded<R: Read>(reader: &mut R) -> Result<Vec<u8>, XlsxError> {
    let mut package = Vec::new();
    reader
        .take(limits::MAX_PACKAGE_BYTES + 1)
        .read_to_end(&mut package)?;
    if package.len() as u64 > limits::MAX_PACKAGE_BYTES {
        return Err(XlsxError::InvalidZip(format!(
            "the package is larger than the {}-byte package limit",
            limits::MAX_PACKAGE_BYTES
        )));
    }
    Ok(package)
}

/// Shared import path for the reader and file entry points.
fn import_package(
    package: Vec<u8>,
    source_path: Option<PathBuf>,
) -> Result<ImportedXlsx, XlsxError> {
    let mut warnings = Vec::new();
    let mut preserved_parts = Vec::new();
    let workbook = {
        let mut archive = open_archive(package.as_slice())?;
        validate_archive_budget(&mut archive)?;
        read_workbook(&mut archive, &mut warnings, &mut preserved_parts)?
    };
    validate_style_indices(&workbook, &mut warnings);
    Ok(ImportedXlsx {
        package,
        source_path,
        workbook,
        preserved_parts,
        warnings,
    })
}

/// Reads and resolves every modelled part of the package.
fn read_workbook<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    warnings: &mut Vec<XlsxWarning>,
    preserved_parts: &mut Vec<PreservedPart>,
) -> Result<Workbook, XlsxError> {
    scan_unsupported_parts(archive, warnings)?;

    let content_types_xml =
        read_part_required(archive, CONTENT_TYPES_PART, limits::CONTENT_TYPES_BYTES)?;
    let content_types = parse_content_types(&content_types_xml)?;

    let root_relationships_xml = read_part_required(
        archive,
        ROOT_RELATIONSHIPS_PART,
        limits::RELATIONSHIPS_BYTES,
    )?;
    let root_relationships = parse_relationships(&root_relationships_xml, ROOT_RELATIONSHIPS_PART)?;
    let mut office_document_targets = root_relationships.iter().filter(|relationship| {
        OFFICE_DOCUMENT_RELATIONSHIP_TYPES.contains(&relationship.relationship_type.as_str())
    });
    let Some(office_document) = office_document_targets.next() else {
        return Err(XlsxError::MissingMainDocumentRelationship);
    };
    if office_document_targets.next().is_some() {
        return Err(XlsxError::InvalidPackage {
            part: ROOT_RELATIONSHIPS_PART.to_owned(),
            reason: "multiple officeDocument relationships are not supported".to_owned(),
        });
    }
    if office_document.target_mode == TargetMode::External {
        return Err(XlsxError::MissingMainDocumentRelationship);
    }
    let main_part = resolve_part_target("", &office_document.target)?;

    let content_type =
        content_types
            .content_type_for(&main_part)
            .ok_or_else(|| XlsxError::InvalidPackage {
                part: CONTENT_TYPES_PART.to_owned(),
                reason: format!("no content type is declared for /{main_part}"),
            })?;
    let content_type = content_type.to_owned();
    if !SPREADSHEET_MAIN_CONTENT_TYPES.contains(&content_type.as_str()) {
        return Err(XlsxError::UnsupportedContentType(content_type));
    }
    if MACRO_MAIN_CONTENT_TYPES.contains(&content_type.as_str()) {
        warnings.push(XlsxWarning::new(format!(
            "the package declares a macro-enabled spreadsheet main part ({content_type}); it is imported read-only and no VBA is executed or parsed"
        )));
    } else if content_type.contains(".template.main+xml") {
        warnings.push(XlsxWarning::new(
            "the package declares a spreadsheet template main part; it was imported like an ordinary workbook",
        ));
    }

    let workbook_xml = read_part_required(archive, &main_part, limits::WORKBOOK_BYTES)?;
    let declarations = parse_workbook(&workbook_xml, &main_part)?;

    let workbook_relationships_part = relationships_part_name(&main_part);
    let workbook_relationships_xml = read_part_optional(
        archive,
        &workbook_relationships_part,
        limits::RELATIONSHIPS_BYTES,
    )?;
    if workbook_relationships_xml.is_none() && !declarations.is_empty() {
        return Err(XlsxError::MissingPart {
            part: workbook_relationships_part,
        });
    }
    let workbook_relationships = match &workbook_relationships_xml {
        Some(xml) => parse_relationships(xml, &workbook_relationships_part)?,
        None => Vec::new(),
    };

    let shared_strings =
        read_shared_strings(archive, &main_part, &workbook_relationships, warnings)?;
    let styles = read_styles(archive, &main_part, &workbook_relationships, warnings)?;

    let mut sheets = Vec::with_capacity(declarations.len());
    for declaration in declarations {
        let relationship = workbook_relationships
            .iter()
            .find(|relationship| relationship.id == declaration.relationship_id)
            .ok_or_else(|| XlsxError::InvalidPackage {
                part: workbook_relationships_part.clone(),
                reason: format!(
                    "sheet {:?} references relationship {} which is not declared",
                    declaration.name, declaration.relationship_id
                ),
            })?;
        if relationship.target_mode == TargetMode::External {
            return Err(XlsxError::InvalidPackage {
                part: workbook_relationships_part.clone(),
                reason: format!(
                    "sheet {:?} points outside the package; external sheet targets are not supported",
                    declaration.name
                ),
            });
        }
        let part_name = resolve_part_target(&main_part, &relationship.target)?;
        let kind = sheet_kind(&relationship.relationship_type);
        let worksheet = match kind {
            SheetKind::Worksheet => {
                let xml = read_part_required(archive, &part_name, limits::WORKSHEET_BYTES)?;
                Some(parse_worksheet(
                    &part_name,
                    &declaration.name,
                    &xml,
                    &shared_strings,
                    warnings,
                )?)
            }
            SheetKind::Chartsheet => {
                warnings.push(XlsxWarning::new(format!(
                    "sheet {:?} is a chartsheet; {part_name} is preserved but its contents are not imported",
                    declaration.name
                )));
                None
            }
            SheetKind::Dialogsheet => {
                warnings.push(XlsxWarning::new(format!(
                    "sheet {:?} is a dialogsheet; {part_name} is preserved but its contents are not imported",
                    declaration.name
                )));
                None
            }
            SheetKind::Other(ref relationship_type) => {
                warnings.push(XlsxWarning::new(format!(
                    "sheet {:?} uses an unsupported relationship type {relationship_type}; {part_name} is preserved but not imported",
                    declaration.name
                )));
                None
            }
        };
        let relationships = read_sheet_relationships(
            archive,
            &part_name,
            &declaration.name,
            warnings,
            preserved_parts,
        )?;
        sheets.push(Sheet::new(
            declaration.name,
            declaration.sheet_id,
            declaration.visibility,
            part_name,
            kind,
            worksheet,
            relationships,
        ));
    }

    Ok(Workbook::new(main_part, sheets, styles))
}

/// Maps a workbook relationship type to a sheet kind.
fn sheet_kind(relationship_type: &str) -> SheetKind {
    match relationship_type_suffix(relationship_type) {
        "worksheet" => SheetKind::Worksheet,
        "chartsheet" => SheetKind::Chartsheet,
        "dialogsheet" => SheetKind::Dialogsheet,
        _ => SheetKind::Other(relationship_type.to_owned()),
    }
}

/// Reads the shared-string table, or an empty table when the package has none.
fn read_shared_strings<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    main_part: &str,
    workbook_relationships: &[Relationship],
    warnings: &mut Vec<XlsxWarning>,
) -> Result<SharedStringTable, XlsxError> {
    let Some((part, xml)) = read_auxiliary_part(
        archive,
        main_part,
        workbook_relationships,
        "sharedStrings",
        "xl/sharedStrings.xml",
        limits::SHARED_STRINGS_BYTES,
        "shared strings",
        warnings,
    )?
    else {
        return Ok(SharedStringTable::default());
    };
    parse_shared_strings(&xml, &part, warnings)
}

/// Reads the styles part, or an empty set when the package has none.
fn read_styles<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    main_part: &str,
    workbook_relationships: &[Relationship],
    warnings: &mut Vec<XlsxWarning>,
) -> Result<Styles, XlsxError> {
    let Some((part, xml)) = read_auxiliary_part(
        archive,
        main_part,
        workbook_relationships,
        "styles",
        "xl/styles.xml",
        limits::STYLES_BYTES,
        "styles",
        warnings,
    )?
    else {
        return Ok(Styles::default());
    };
    parse_styles(&xml, &part, warnings)
}

/// Resolves an optional workbook part by relationship type, with a
/// conventional-name fallback for packages that omit the relationship.
#[allow(clippy::too_many_arguments)]
fn read_auxiliary_part<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    main_part: &str,
    workbook_relationships: &[Relationship],
    relationship_suffix: &str,
    conventional_part: &str,
    maximum_bytes: u64,
    label: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<Option<(String, Vec<u8>)>, XlsxError> {
    let declared = workbook_relationships.iter().find(|relationship| {
        relationship.target_mode == TargetMode::Internal
            && relationship_type_suffix(&relationship.relationship_type) == relationship_suffix
    });
    if let Some(relationship) = declared {
        let part = resolve_part_target(main_part, &relationship.target)?;
        return match read_part_optional(archive, &part, maximum_bytes)? {
            Some(bytes) => Ok(Some((part, bytes))),
            None => {
                warnings.push(XlsxWarning::new(format!(
                    "{part} is declared as the {label} part but does not exist; {label} are unavailable"
                )));
                Ok(None)
            }
        };
    }
    match read_part_optional(archive, conventional_part, maximum_bytes)? {
        Some(bytes) => Ok(Some((conventional_part.to_owned(), bytes))),
        None => Ok(None),
    }
}

/// Reads one sheet's relationships and records preserved drawing/chart/image
/// parts.
fn read_sheet_relationships<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    sheet_part: &str,
    sheet_name: &str,
    warnings: &mut Vec<XlsxWarning>,
    preserved_parts: &mut Vec<PreservedPart>,
) -> Result<Vec<SheetRelationship>, XlsxError> {
    let relationships_part = relationships_part_name(sheet_part);
    let Some(xml) = read_part_optional(archive, &relationships_part, limits::RELATIONSHIPS_BYTES)?
    else {
        return Ok(Vec::new());
    };
    let parsed = parse_relationships(&xml, &relationships_part)?;
    let mut relationships = Vec::with_capacity(parsed.len());
    let mut preserved = 0_usize;
    for relationship in parsed {
        let kind = sheet_relationship_kind(&relationship.relationship_type);
        let target = match relationship.target_mode {
            TargetMode::Internal => resolve_part_target(sheet_part, &relationship.target)?,
            TargetMode::External => relationship.target.clone(),
        };
        if relationship.target_mode == TargetMode::Internal {
            let preserved_kind = match kind {
                SheetRelationshipKind::Drawing => Some(PreservedPartKind::Drawing),
                SheetRelationshipKind::Chart => Some(PreservedPartKind::Chart),
                SheetRelationshipKind::Image => Some(PreservedPartKind::Image),
                SheetRelationshipKind::Hyperlink | SheetRelationshipKind::Other => None,
            };
            if let Some(preserved_kind) = preserved_kind {
                record_preserved(preserved_parts, &target, preserved_kind, sheet_name);
                preserved += 1;
                if preserved_kind == PreservedPartKind::Drawing {
                    preserved += record_drawing_charts(
                        archive,
                        &target,
                        sheet_name,
                        warnings,
                        preserved_parts,
                    );
                }
            }
        }
        relationships.push(SheetRelationship::new(
            relationship.id,
            relationship.relationship_type,
            target,
            relationship.target_mode,
            kind,
        ));
    }
    if preserved > 0 {
        warnings.push(XlsxWarning::new(format!(
            "sheet {sheet_name:?}: {preserved} drawing, chart or image part(s) are preserved; their contents are not parsed"
        )));
    }
    Ok(relationships)
}

/// Follows a drawing's relationships one level to record chart parts.
///
/// Chart contents are never parsed. A malformed drawing relationships part is
/// reported as a warning rather than failing the import, because the drawing
/// itself is preserved either way.
fn record_drawing_charts<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    drawing_part: &str,
    sheet_name: &str,
    warnings: &mut Vec<XlsxWarning>,
    preserved_parts: &mut Vec<PreservedPart>,
) -> usize {
    let relationships_part = relationships_part_name(drawing_part);
    let bytes = match read_part_optional(archive, &relationships_part, limits::RELATIONSHIPS_BYTES)
    {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return 0,
        Err(error) => {
            warnings.push(XlsxWarning::new(format!(
                "{relationships_part} could not be read ({error}); {drawing_part} and its charts are still preserved"
            )));
            return 0;
        }
    };
    let relationships = match parse_relationships(&bytes, &relationships_part) {
        Ok(relationships) => relationships,
        Err(error) => {
            warnings.push(XlsxWarning::new(format!(
                "{relationships_part} could not be parsed ({error}); {drawing_part} and its charts are still preserved"
            )));
            return 0;
        }
    };
    let mut recorded = 0_usize;
    for relationship in relationships {
        if relationship.target_mode != TargetMode::Internal {
            continue;
        }
        if relationship_type_suffix(&relationship.relationship_type) != "chart" {
            continue;
        }
        match resolve_part_target(drawing_part, &relationship.target) {
            Ok(chart_part) => {
                record_preserved(
                    preserved_parts,
                    &chart_part,
                    PreservedPartKind::Chart,
                    sheet_name,
                );
                recorded += 1;
            }
            Err(error) => warnings.push(XlsxWarning::new(format!(
                "{relationships_part}: the chart target {:?} could not be resolved: {error}",
                relationship.target
            ))),
        }
    }
    recorded
}

/// Adds a preserved part unless the same part was already recorded.
fn record_preserved(
    preserved_parts: &mut Vec<PreservedPart>,
    part: &str,
    kind: PreservedPartKind,
    sheet_name: &str,
) {
    if preserved_parts
        .iter()
        .any(|existing| existing.part() == part)
    {
        return;
    }
    preserved_parts.push(PreservedPart::new(
        part.to_owned(),
        kind,
        Some(sheet_name.to_owned()),
    ));
}

/// Maps a sheet relationship type to its role.
fn sheet_relationship_kind(relationship_type: &str) -> SheetRelationshipKind {
    match relationship_type_suffix(relationship_type) {
        "drawing" => SheetRelationshipKind::Drawing,
        "chart" => SheetRelationshipKind::Chart,
        "image" => SheetRelationshipKind::Image,
        "hyperlink" => SheetRelationshipKind::Hyperlink,
        _ => SheetRelationshipKind::Other,
    }
}

/// Warns about package parts this tranche does not model.
///
/// Only central-directory names are inspected, so nothing is decompressed and
/// these features never fail an import.
fn scan_unsupported_parts<R: Read + Seek>(
    archive: &zip::ZipArchive<R>,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<(), XlsxError> {
    let mut vba_parts = Vec::new();
    let mut external_link_parts = Vec::new();
    let mut pivot_parts = Vec::new();
    for name in archive.file_names() {
        let name = name.map_err(|error| XlsxError::InvalidZip(error.to_string()))?;
        let lower = name.to_ascii_lowercase();
        if lower.contains("vbaproject") {
            vba_parts.push(name.to_string());
        } else if lower.starts_with("xl/externallinks/") {
            external_link_parts.push(name.to_string());
        } else if lower.starts_with("xl/pivottables/") || lower.starts_with("xl/pivotcache/") {
            pivot_parts.push(name.to_string());
        }
    }
    if let Some(first) = vba_parts.first() {
        warnings.push(XlsxWarning::new(format!(
            "{} VBA project part(s) are present, starting with {first}; they are preserved but never parsed or executed",
            vba_parts.len()
        )));
    }
    if let Some(first) = external_link_parts.first() {
        warnings.push(XlsxWarning::new(format!(
            "{} external-link part(s) are present, starting with {first}; the links are preserved but not resolved",
            external_link_parts.len()
        )));
    }
    if let Some(first) = pivot_parts.first() {
        warnings.push(XlsxWarning::new(format!(
            "{} pivot-table or pivot-cache part(s) are present, starting with {first}; they are preserved but not imported",
            pivot_parts.len()
        )));
    }
    Ok(())
}

/// Reports style indices that do not exist in the styles part.
fn validate_style_indices(workbook: &Workbook, warnings: &mut Vec<XlsxWarning>) {
    let declared = workbook.styles().cell_formats().len();
    let mut invalid = 0_usize;
    for sheet in workbook.sheets() {
        let Some(worksheet) = sheet.worksheet() else {
            continue;
        };
        invalid += worksheet
            .cells()
            .filter(|cell| {
                cell.style_index().is_some_and(|index| {
                    usize::try_from(index).map_or(true, |index| index >= declared)
                })
            })
            .count();
    }
    if invalid > 0 {
        warnings.push(XlsxWarning::new(format!(
            "{invalid} cell(s) reference a style index that is not declared in xl/styles.xml; their cell format is unavailable"
        )));
    }
}
