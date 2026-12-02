// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Writing a fidelity copy of a package.
//!
//! The package writer copies the original ZIP entry by entry and replaces only
//! the parts a change needs. An unchanged save is byte-identical at the
//! container level; a changed part keeps its compression method, timestamp and
//! permissions, so the only difference is the element the edit rewrote.
//!
//! The file path uses the strategy the DOCX writer established: a uniquely named
//! temporary file next to the destination, flushed and synced, verified as an
//! XLSX package, then moved over the destination. Every failure removes the
//! temporary file, and a pre-existing destination keeps its bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::edit::EditableWorkbook;
use crate::error::XlsxError;
use crate::import::SPREADSHEET_MAIN_CONTENT_TYPES;
use crate::limits;
use crate::package::{
    CONTENT_TYPES_PART, ROOT_RELATIONSHIPS_PART, Relationship, open_archive, parse_content_types,
    parse_relationships, read_part_optional, read_part_required, relationship_type_suffix,
    relationships_part_name, resolve_part_target, validate_archive_budget,
};
use crate::patch::{
    NEW_WORKSHEET_CONTENT_TYPE, Patch, apply_patches, render_generated_worksheet, render_override,
    render_relationship, render_sheet_element, render_worksheet_part, scan_flat_part,
    scan_workbook_part,
};
use crate::raw_xml::{Span, replace_attribute};
use crate::workbook::parse_workbook;

/// UTF-8 byte order mark.
const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Times a temporary file name is regenerated before the write is refused.
const TEMPORARY_FILE_ATTEMPTS: usize = 16;
/// Counter mixed into temporary file names.
static TEMPORARY_COUNTER: AtomicU64 = AtomicU64::new(0);
/// Serializes the fallback replacement path across threads.
static REPLACE_LOCK: Mutex<()> = Mutex::new(());

/// The parts one save rewrites, adds and removes.
#[derive(Debug, Default)]
pub(crate) struct PackagePlan {
    /// Rewritten parts, keyed by part name.
    pub(crate) rewrites: BTreeMap<String, Vec<u8>>,
    /// New parts, appended at the end of the archive.
    pub(crate) additions: Vec<(String, Vec<u8>)>,
    /// Parts to leave out of the copy.
    pub(crate) removals: BTreeSet<String>,
}

/// Collects every part a save has to write for `book`.
pub(crate) fn plan_fidelity_copy(book: &EditableWorkbook) -> Result<PackagePlan, XlsxError> {
    let workbook = book.workbook();
    let main_part = workbook.main_part().to_owned();
    let rels_part = relationships_part_name(&main_part);
    let mut archive = open_archive(book.package())?;

    let content_types_xml = read_part_required(
        &mut archive,
        CONTENT_TYPES_PART,
        limits::CONTENT_TYPES_BYTES,
    )?;
    let workbook_xml = read_part_required(&mut archive, &main_part, limits::WORKBOOK_BYTES)?;
    let rels_xml = read_part_optional(&mut archive, &rels_part, limits::RELATIONSHIPS_BYTES)?;

    let workbook_part = scan_workbook_part(&main_part, &workbook_xml)?;
    let relationships_part = match &rels_xml {
        Some(xml) => Some(scan_flat_part(
            &rels_part,
            xml,
            &["Relationship"],
            &["Id", "Type", "Target", "TargetMode"],
        )?),
        None => None,
    };
    let content_types_part = scan_flat_part(
        CONTENT_TYPES_PART,
        &content_types_xml,
        &["Override"],
        &["PartName", "ContentType"],
    )?;

    let mut plan = PackagePlan::default();

    // Resolve every declared sheet to its package part, so the model and the
    // part can be matched by identity rather than by position.
    let mut declared: Vec<(String, usize)> = Vec::with_capacity(workbook_part.sheets.len());
    for (index, sheet) in workbook_part.sheets.iter().enumerate() {
        let Some(relationship_id) = sheet.relationship_id.as_deref() else {
            return Err(XlsxError::InvalidPackage {
                part: main_part.clone(),
                reason: format!(
                    "sheet {:?} has no officeDocument relationship id",
                    sheet.name
                ),
            });
        };
        let Some(relationship) = relationships_part.as_ref().and_then(|relationships| {
            relationships.children.iter().find(|child| {
                child
                    .attributes
                    .get("Id")
                    .is_some_and(|id| id == relationship_id)
            })
        }) else {
            return Err(XlsxError::InvalidPackage {
                part: rels_part.clone(),
                reason: format!(
                    "sheet {:?} references relationship {relationship_id} which is not declared",
                    sheet.name
                ),
            });
        };
        let Some(target) = relationship.attributes.get("Target") else {
            return Err(XlsxError::InvalidPackage {
                part: rels_part.clone(),
                reason: format!("relationship {relationship_id} has no target"),
            });
        };
        let part = resolve_part_target(&main_part, target)?;
        declared.push((part, index));
    }
    let declared_by_part: BTreeMap<&str, usize> = declared
        .iter()
        .map(|(part, index)| (part.as_str(), *index))
        .collect();
    let model_parts: BTreeSet<String> = workbook
        .sheets()
        .iter()
        .map(|sheet| sheet.part_name().to_owned())
        .collect();

    let mut workbook_patches: Vec<Patch> = Vec::new();
    let mut rels_patches: Vec<Patch> = Vec::new();
    let mut content_type_patches: Vec<Patch> = Vec::new();

    // Deleted sheets: their `<sheet>` element, their relationship, their
    // content-type override and their parts.
    let mut removed_relationship_ids: BTreeSet<String> = BTreeSet::new();
    for (part, index) in &declared {
        if model_parts.contains(part) {
            continue;
        }
        let Some(sheet) = workbook_part.sheets.get(*index) else {
            continue;
        };
        workbook_patches.push(Patch::remove(sheet.span));
        if let Some(relationship_id) = &sheet.relationship_id {
            removed_relationship_ids.insert(relationship_id.clone());
        }
        if let Some(relationships) = &relationships_part
            && let Some(relationship) = relationships.children.iter().find(|child| {
                child
                    .attributes
                    .get("Id")
                    .is_some_and(|id| id == sheet.relationship_id.as_deref().unwrap_or_default())
            })
        {
            rels_patches.push(Patch::remove(relationship.span));
        }
        if let Some(override_entry) = content_types_part.children.iter().find(|child| {
            child
                .attributes
                .get("PartName")
                .is_some_and(|name| name == &format!("/{part}"))
        }) {
            content_type_patches.push(Patch::remove(override_entry.span));
        }
        plan.removals.insert(part.clone());
        plan.removals.insert(relationships_part_name(part));
    }

    // Renamed sheets: only the `name` attribute of the element changes.
    for (part, index) in &declared {
        let Some(sheet) = workbook_part.sheets.get(*index) else {
            continue;
        };
        let Some(model_sheet) = workbook
            .sheets()
            .iter()
            .find(|sheet| sheet.part_name() == *part)
        else {
            continue;
        };
        if sheet.name == model_sheet.name() {
            continue;
        }
        let raw_tag = workbook_xml
            .get(sheet.span.start..sheet.start_tag_end)
            .unwrap_or_default();
        let replacement = replace_attribute(raw_tag, "name", model_sheet.name(), &main_part)?;
        workbook_patches.push(Patch::replace(
            Span {
                start: sheet.span.start,
                end: sheet.start_tag_end,
            },
            replacement,
        ));
    }

    // Added sheets: a generated worksheet part, a relationship, a `<sheet>`
    // element and a content-type override.
    let mut used_relationship_ids: BTreeSet<String> = relationships_part
        .as_ref()
        .map(|relationships| {
            relationships
                .children
                .iter()
                .filter_map(|child| child.attributes.get("Id").cloned())
                .collect()
        })
        .unwrap_or_default();
    for removed in &removed_relationship_ids {
        used_relationship_ids.remove(removed);
    }
    let relationship_attribute = workbook_part
        .sheets
        .iter()
        .find_map(|sheet| sheet.relationship_attribute.clone());
    let sheet_prefix = workbook_part
        .sheets
        .first()
        .map(|sheet| sheet.prefix.clone())
        .unwrap_or_else(|| workbook_part.root_prefix.clone());
    let sheets_insert = workbook_part
        .sheets_container
        .map(|span| end_tag_offset(&workbook_xml, span.end))
        .unwrap_or(workbook_part.root_end_tag_start);
    let additions = workbook
        .sheets()
        .iter()
        .filter(|sheet| !declared_by_part.contains_key(sheet.part_name()))
        .count();
    if additions > 0 {
        if workbook_part.root_self_closing || workbook_part.sheets_container_self_closing {
            return Err(XlsxError::StructuralEdit {
                reason: format!(
                    "cannot add a sheet to {main_part}: the workbook part writes its sheet list as an empty element"
                ),
            });
        }
        if relationships_part
            .as_ref()
            .is_some_and(|rels| rels.root_self_closing)
            || content_types_part.root_self_closing
        {
            return Err(XlsxError::StructuralEdit {
                reason: format!(
                    "cannot add a sheet: {rels_part} or {CONTENT_TYPES_PART} writes an empty root element"
                ),
            });
        }
        let Some(relationship_attribute) = relationship_attribute else {
            return Err(XlsxError::StructuralEdit {
                reason: format!(
                    "cannot add a sheet to {main_part}: the workbook part declares no existing sheet element to model the relationship id on"
                ),
            });
        };
        for sheet in workbook
            .sheets()
            .iter()
            .filter(|sheet| !declared_by_part.contains_key(sheet.part_name()))
        {
            let relationship_id = next_relationship_id(&used_relationship_ids)?;
            used_relationship_ids.insert(relationship_id.clone());
            let sheet_id = sheet.sheet_id();
            if sheet_id == 0 {
                return Err(XlsxError::StructuralEdit {
                    reason: "the workbook has no free sheetId left".to_owned(),
                });
            }
            let Some(worksheet) = sheet.worksheet() else {
                return Err(XlsxError::StructuralEdit {
                    reason: format!(
                        "sheet {:?} is not a grid worksheet and cannot be written as one",
                        sheet.name()
                    ),
                });
            };
            let part_xml = render_generated_worksheet(sheet.part_name(), worksheet)?;
            plan.additions
                .push((sheet.part_name().to_owned(), part_xml));
            workbook_patches.push(Patch::insert(
                sheets_insert,
                render_sheet_element(
                    &sheet_prefix,
                    sheet.name(),
                    sheet_id,
                    &relationship_attribute,
                    &relationship_id,
                ),
            ));
            let rels_prefix = relationships_part
                .as_ref()
                .map(|relationships| relationships.root_prefix.clone())
                .unwrap_or_default();
            let rels_insert = relationships_part
                .as_ref()
                .map(|relationships| relationships.root_end_tag_start)
                .unwrap_or_default();
            if rels_xml.is_none() {
                return Err(XlsxError::StructuralEdit {
                    reason: format!(
                        "cannot add a sheet: {rels_part} does not exist and creating it is not supported"
                    ),
                });
            }
            rels_patches.push(Patch::insert(
                rels_insert,
                render_relationship(
                    &rels_prefix,
                    &relationship_id,
                    WORKSHEET_RELATIONSHIP_TYPE,
                    &relative_target(&main_part, sheet.part_name()),
                ),
            ));
            content_type_patches.push(Patch::insert(
                content_types_part.root_end_tag_start,
                render_override(
                    &content_types_part.root_prefix,
                    sheet.part_name(),
                    NEW_WORKSHEET_CONTENT_TYPE,
                ),
            ));
        }
    }

    // Edited worksheet parts.
    for (part, edit) in book.edited_parts() {
        if !declared_by_part.contains_key(part) {
            // A part this save creates is generated from the model instead.
            continue;
        }
        let Some(model_sheet) = workbook
            .sheets()
            .iter()
            .find(|sheet| sheet.part_name() == part)
        else {
            continue;
        };
        let Some(worksheet) = model_sheet.worksheet() else {
            continue;
        };
        let Some(raw) = read_raw_part(&mut archive, part, limits::WORKSHEET_BYTES)? else {
            return Err(XlsxError::MissingPart {
                part: part.to_owned(),
            });
        };
        let (bom, xml) = split_bom(&raw);
        let rendered = render_worksheet_part(part, xml, worksheet, edit)?;
        let mut payload = Vec::with_capacity(rendered.len() + BOM.len());
        if bom {
            payload.extend_from_slice(&BOM);
        }
        payload.extend_from_slice(&rendered);
        plan.rewrites.insert(part.to_owned(), payload);
    }

    if !workbook_patches.is_empty() {
        let rendered = apply_patches(&workbook_xml, &main_part, workbook_patches)?;
        plan.rewrites.insert(main_part.clone(), rendered);
    }
    if !rels_patches.is_empty() {
        let Some(xml) = &rels_xml else {
            return Err(XlsxError::StructuralEdit {
                reason: format!("{rels_part} is missing, so its relationships cannot be rewritten"),
            });
        };
        plan.rewrites.insert(
            rels_part.clone(),
            apply_patches(xml, &rels_part, rels_patches)?,
        );
    }
    if !content_type_patches.is_empty() {
        plan.rewrites.insert(
            CONTENT_TYPES_PART.to_owned(),
            apply_patches(&content_types_xml, CONTENT_TYPES_PART, content_type_patches)?,
        );
    }
    Ok(plan)
}

/// The worksheet relationship type a new sheet declares.
const WORKSHEET_RELATIONSHIP_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";

/// Returns the offset where the end tag of the element ending at `end` begins.
fn end_tag_offset(xml: &[u8], end: usize) -> usize {
    xml.get(..end)
        .and_then(|prefix| prefix.iter().rposition(|byte| *byte == b'<'))
        .unwrap_or(end)
}

/// Returns the first free `rIdN` identifier.
fn next_relationship_id(used: &BTreeSet<String>) -> Result<String, XlsxError> {
    for number in 1..=u32::from(u16::MAX) {
        let candidate = format!("rId{number}");
        if !used.contains(&candidate) {
            return Ok(candidate);
        }
    }
    Err(XlsxError::StructuralEdit {
        reason: "the workbook part has no free relationship id".to_owned(),
    })
}

/// Returns the relationship target of `part` relative to the workbook part's
/// directory.
fn relative_target(main_part: &str, part: &str) -> String {
    let directory = match main_part.rsplit_once('/') {
        Some((directory, _)) => directory,
        None => "",
    };
    match part.strip_prefix(directory) {
        Some(rest) => rest.trim_start_matches('/').to_owned(),
        None => format!("/{part}"),
    }
}

/// Reads a part without stripping a byte order mark.
fn read_raw_part<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    maximum_bytes: u64,
) -> Result<Option<Vec<u8>>, XlsxError> {
    let mut entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(XlsxError::InvalidZip(error.to_string())),
    };
    if entry.size() > maximum_bytes {
        return Err(XlsxError::InvalidPackage {
            part: name.to_owned(),
            reason: format!(
                "uncompressed size {} exceeds the {maximum_bytes}-byte limit",
                entry.size()
            ),
        });
    }
    let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
    entry
        .by_ref()
        .take(maximum_bytes + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > maximum_bytes {
        return Err(XlsxError::InvalidPackage {
            part: name.to_owned(),
            reason: format!("decompressed data exceeds the {maximum_bytes}-byte limit"),
        });
    }
    Ok(Some(bytes))
}

/// Splits a leading byte order mark off a part.
fn split_bom(bytes: &[u8]) -> (bool, &[u8]) {
    match bytes.strip_prefix(&BOM) {
        Some(rest) => (true, rest),
        None => (false, bytes),
    }
}

/// Writes the package described by `plan`.
///
/// Every entry the plan does not mention is raw-copied, so an unchanged save is
/// byte-identical at the container level and a rewritten part keeps its
/// compression method, timestamp and permissions.
pub(crate) fn write_package<W: Write + Seek>(
    source: &[u8],
    plan: &PackagePlan,
    writer: W,
) -> Result<(), XlsxError> {
    let mut archive = ZipArchive::new(Cursor::new(source))
        .map_err(|error| XlsxError::InvalidZip(error.to_string()))?;
    let comment = archive.comment().to_vec();
    let mut zip = ZipWriter::new(writer);
    zip.set_raw_comment(comment.into_boxed_slice())
        .map_err(|error| XlsxError::InvalidZip(error.to_string()))?;
    let mut written: BTreeSet<String> = BTreeSet::new();
    for index in 0..archive.len() {
        let file = archive
            .by_index_raw(index)
            .map_err(|error| XlsxError::InvalidZip(error.to_string()))?;
        let name = file
            .name()
            .map_err(|error| XlsxError::InvalidZip(error.to_string()))?
            .into_owned();
        if plan.removals.contains(&name) {
            continue;
        }
        written.insert(name.clone());
        let Some(payload) = plan.rewrites.get(&name) else {
            zip.raw_copy_file(file)
                .map_err(|error| XlsxError::InvalidZip(error.to_string()))?;
            continue;
        };
        let method = file.compression();
        let modified = file.last_modified();
        let mode = file.unix_mode().unwrap_or(0o644);
        drop(file);
        let mut options = SimpleFileOptions::default()
            .compression_method(method)
            .unix_permissions(mode);
        if let Some(modified) = modified {
            options = options.last_modified_time(modified);
        }
        zip.start_file(name, options)
            .map_err(|error| XlsxError::InvalidZip(error.to_string()))?;
        zip.write_all(payload)?;
    }
    for (name, payload) in &plan.additions {
        if written.contains(name) {
            return Err(XlsxError::InvalidPackage {
                part: name.clone(),
                reason: "the part already exists in the package".to_owned(),
            });
        }
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .unix_permissions(0o644);
        zip.start_file(name.clone(), options)
            .map_err(|error| XlsxError::InvalidZip(error.to_string()))?;
        zip.write_all(payload)?;
    }
    zip.finish()
        .map_err(|error| XlsxError::InvalidZip(error.to_string()))?;
    Ok(())
}

/// Runs the hardened file-write strategy shared by every export path.
///
/// 1. The destination's directory must exist; nothing is created otherwise.
/// 2. A uniquely named temporary file is created next to the destination with
///    create-new semantics.
/// 3. `write` serializes the package into it; any error removes the file.
/// 4. The temporary file is re-opened and verified as an XLSX package.
/// 5. The verified file is moved over the destination, atomically where the
///    platform replaces an existing file.
///
/// Every failure path removes the temporary file and restores a backup, so a
/// pre-existing destination keeps its bytes.
pub(crate) fn write_atomic<F>(destination: &Path, write: F) -> Result<(), XlsxError>
where
    F: FnOnce(&mut File) -> Result<(), XlsxError>,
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
fn destination_directory(destination: &Path) -> Result<PathBuf, XlsxError> {
    if destination.file_name().is_none_or(|name| name.is_empty()) || destination.is_dir() {
        return Err(XlsxError::InvalidDestination(destination.to_path_buf()));
    }
    let directory = parent_directory(destination);
    if !directory.is_dir() {
        return Err(XlsxError::MissingParentDirectory(directory));
    }
    Ok(directory)
}

/// Returns the directory that holds `destination`.
fn parent_directory(destination: &Path) -> PathBuf {
    destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// Creates a new, uniquely named file in `directory`.
fn create_temporary_file(directory: &Path) -> Result<(PathBuf, File), XlsxError> {
    for _ in 0..TEMPORARY_FILE_ATTEMPTS {
        let path = directory.join(temporary_name("write"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(XlsxError::Io(error)),
        }
    }
    Err(XlsxError::Io(io::Error::new(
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
/// destination.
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

/// Re-opens `path` and checks that it is a structurally valid XLSX package.
///
/// The container budget, the content types, the root relationships, the main
/// workbook part, the workbook relationships and the existence of every
/// declared sheet part are checked. The worksheet XML is not parsed again:
/// re-importability is proven by the integration tests, which run the public
/// importer over the files both writers produce.
fn verify_package_file(path: &Path) -> Result<(), XlsxError> {
    let mut archive = ZipArchive::new(File::open(path)?)
        .map_err(|error| XlsxError::InvalidZip(error.to_string()))?;
    validate_archive_budget(&mut archive)?;
    let content_types_xml = read_part_required(
        &mut archive,
        CONTENT_TYPES_PART,
        limits::CONTENT_TYPES_BYTES,
    )?;
    let content_types = parse_content_types(&content_types_xml)?;
    let root_relationships_xml = read_part_required(
        &mut archive,
        ROOT_RELATIONSHIPS_PART,
        limits::RELATIONSHIPS_BYTES,
    )?;
    let root_relationships = parse_relationships(&root_relationships_xml, ROOT_RELATIONSHIPS_PART)?;
    let main_part = find_main_document_part(&root_relationships)?;
    let content_type =
        content_types
            .content_type_for(&main_part)
            .ok_or_else(|| XlsxError::InvalidPackage {
                part: CONTENT_TYPES_PART.to_owned(),
                reason: format!("no content type is declared for /{main_part}"),
            })?;
    if !SPREADSHEET_MAIN_CONTENT_TYPES.contains(&content_type) {
        return Err(XlsxError::UnsupportedContentType(content_type.to_owned()));
    }
    let workbook_xml = read_part_required(&mut archive, &main_part, limits::WORKBOOK_BYTES)?;
    if workbook_xml.is_empty() {
        return Err(XlsxError::InvalidPackage {
            part: main_part,
            reason: "the written workbook part is empty".to_owned(),
        });
    }
    let declarations = parse_workbook(&workbook_xml, &main_part)?;
    let rels_part = relationships_part_name(&main_part);
    let rels_xml = read_part_optional(&mut archive, &rels_part, limits::RELATIONSHIPS_BYTES)?;
    if rels_xml.is_none() && !declarations.is_empty() {
        return Err(XlsxError::MissingPart { part: rels_part });
    }
    let relationships = match &rels_xml {
        Some(xml) => parse_relationships(xml, &rels_part)?,
        None => Vec::new(),
    };
    for declaration in &declarations {
        let Some(relationship) = relationships
            .iter()
            .find(|relationship| relationship.id == declaration.relationship_id)
        else {
            return Err(XlsxError::InvalidPackage {
                part: rels_part.clone(),
                reason: format!(
                    "the written workbook declares sheet {:?} pointing at relationship {} which is not declared",
                    declaration.name, declaration.relationship_id
                ),
            });
        };
        let part = resolve_part_target(&main_part, &relationship.target)?;
        if archive.by_name(&part).is_err() {
            return Err(XlsxError::MissingPart { part });
        }
        if content_types.content_type_for(&part).is_none() {
            return Err(XlsxError::InvalidPackage {
                part: CONTENT_TYPES_PART.to_owned(),
                reason: format!("no content type is declared for /{part}"),
            });
        }
    }
    Ok(())
}

/// Resolves the workbook part from the root relationships.
fn find_main_document_part(relationships: &[Relationship]) -> Result<String, XlsxError> {
    let mut office_documents = relationships.iter().filter(|relationship| {
        relationship_type_suffix(&relationship.relationship_type) == "officeDocument"
    });
    let Some(relationship) = office_documents.next() else {
        return Err(XlsxError::MissingMainDocumentRelationship);
    };
    resolve_part_target("", &relationship.target)
}

/// Moves a verified temporary file over `destination`.
///
/// `std::fs::rename` replaces an existing file atomically on Unix and on
/// Windows. When the platform still refuses, the destination is moved to a
/// unique backup, the temporary file is moved into place and the backup is
/// deleted; between those two renames the destination does not exist, which is
/// the only non-atomic window and cannot be removed without `unsafe`.
fn replace_destination(temporary: &Path, destination: &Path) -> Result<(), XlsxError> {
    let _serialized = REPLACE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match fs::rename(temporary, destination) {
        Ok(()) => Ok(()),
        Err(error) => {
            if destination.exists() {
                replace_with_backup(temporary, destination)
            } else {
                Err(XlsxError::Io(error))
            }
        }
    }
}

fn replace_with_backup(temporary: &Path, destination: &Path) -> Result<(), XlsxError> {
    let backup = parent_directory(destination).join(temporary_name("backup"));
    fs::rename(destination, &backup).map_err(|error| {
        XlsxError::Io(io::Error::new(
            error.kind(),
            format!(
                "the existing destination {} could not be moved aside: {error}; it was left unchanged",
                destination.display()
            ),
        ))
    })?;
    match fs::rename(temporary, destination) {
        Ok(()) => {
            let _ = fs::remove_file(&backup);
            Ok(())
        }
        Err(move_error) => match fs::rename(&backup, destination) {
            Ok(()) => Err(XlsxError::Io(io::Error::new(
                move_error.kind(),
                format!(
                    "moving the verified temporary file over {} failed: {move_error}; the original destination was restored",
                    destination.display()
                ),
            ))),
            Err(restore_error) => Err(XlsxError::Io(io::Error::new(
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
