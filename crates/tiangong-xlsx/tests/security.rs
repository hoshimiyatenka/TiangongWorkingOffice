// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Workflow R security tests for the XLSX importer: hostile and damaged
//! packages.
//!
//! Each case builds the container by hand so the defence is exercised through
//! [`import_xlsx`] and not through a private helper. Size limits are described by
//! the ZIP central directory (a "declares 128 MiB" entry carries a few kilobytes
//! of real bytes), while the bomb and entry-count cases use real payloads.
//!
//! See `docs/workflows/R-security.md` for the threat model and the cap table.

use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;

use tiangong_xlsx::{XlsxError, import_xlsx, import_xlsx_file};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const PACKAGE_RELATIONSHIPS_NS: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships";
const CONTENT_TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const SPREADSHEET_NAMESPACE: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const WORKBOOK_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
const WORKSHEET_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
const OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const WORKSHEET_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";

// ---------------------------------------------------------------------------
// Package construction
// ---------------------------------------------------------------------------

fn content_types(parts: &[(&str, &str)]) -> String {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="{CONTENT_TYPES_NS}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>"#
    );
    for (part, content_type) in parts {
        xml.push_str(&format!(
            r#"<Override PartName="/{part}" ContentType="{content_type}"/>"#
        ));
    }
    xml.push_str("</Types>");
    xml
}

fn root_relationships(workbook_target: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="{workbook_target}"/></Relationships>"#
    )
}

fn workbook_relationships(worksheet_target: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId1" Type="{WORKSHEET_RELATIONSHIP}" Target="{worksheet_target}"/></Relationships>"#
    )
}

fn workbook_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{SPREADSHEET_NAMESPACE}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    )
}

fn worksheet_xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="{SPREADSHEET_NAMESPACE}">{body}</worksheet>"#
    )
}

/// A minimal valid package: content types, root relationships, workbook,
/// workbook relationships and one worksheet.
fn base_parts(worksheet: &str) -> Vec<(String, Vec<u8>)> {
    vec![
        (
            "[Content_Types].xml".to_owned(),
            content_types(&[
                ("xl/workbook.xml", WORKBOOK_CONTENT_TYPE),
                ("xl/worksheets/sheet1.xml", WORKSHEET_CONTENT_TYPE),
            ])
            .into_bytes(),
        ),
        (
            "_rels/.rels".to_owned(),
            root_relationships("xl/workbook.xml").into_bytes(),
        ),
        ("xl/workbook.xml".to_owned(), workbook_xml().into_bytes()),
        (
            "xl/_rels/workbook.xml.rels".to_owned(),
            workbook_relationships("worksheets/sheet1.xml").into_bytes(),
        ),
        (
            "xl/worksheets/sheet1.xml".to_owned(),
            worksheet.as_bytes().to_vec(),
        ),
    ]
}

fn zip_parts_with(
    parts: &[(String, Vec<u8>)],
    method: impl Fn(&str) -> CompressionMethod,
) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, contents) in parts {
        let options = SimpleFileOptions::default().compression_method(method(name));
        archive.start_file(name.as_str(), options).unwrap();
        archive.write_all(contents).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

fn zip_parts(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    zip_parts_with(parts, |_| CompressionMethod::Deflated)
}

fn minimal_package(worksheet: &str) -> Vec<u8> {
    zip_parts(&base_parts(worksheet))
}

// ---------------------------------------------------------------------------
// Central-directory patching
// ---------------------------------------------------------------------------

const CENTRAL_HEADER_SIGNATURE: &[u8; 4] = b"PK\x01\x02";
const FLAGS_OFFSET: usize = 8;
const COMPRESSED_SIZE_OFFSET: usize = 20;
const UNCOMPRESSED_SIZE_OFFSET: usize = 24;
const NAME_LENGTH_OFFSET: usize = 28;
const NAME_OFFSET: usize = 46;

fn central_header_offset(package: &[u8], name: &str) -> usize {
    let mut cursor = 0;
    while cursor + NAME_OFFSET <= package.len() {
        let Some(found) = package[cursor..]
            .windows(4)
            .position(|window| window == CENTRAL_HEADER_SIGNATURE)
        else {
            break;
        };
        let header = cursor + found;
        if header + NAME_OFFSET > package.len() {
            break;
        }
        let name_length = u16::from_le_bytes([
            package[header + NAME_LENGTH_OFFSET],
            package[header + NAME_LENGTH_OFFSET + 1],
        ]) as usize;
        let start = header + NAME_OFFSET;
        if start + name_length <= package.len()
            && &package[start..start + name_length] == name.as_bytes()
        {
            return header;
        }
        cursor = header + 4;
    }
    panic!("entry {name:?} is missing from the central directory");
}

fn patch_declared_uncompressed_size(package: &mut [u8], name: &str, declared: u32) {
    let header = central_header_offset(package, name);
    package[header + UNCOMPRESSED_SIZE_OFFSET..header + UNCOMPRESSED_SIZE_OFFSET + 4]
        .copy_from_slice(&declared.to_le_bytes());
}

fn patch_declared_compressed_size(package: &mut [u8], name: &str, declared: u32) {
    let header = central_header_offset(package, name);
    package[header + COMPRESSED_SIZE_OFFSET..header + COMPRESSED_SIZE_OFFSET + 4]
        .copy_from_slice(&declared.to_le_bytes());
}

fn patch_flags(package: &mut [u8], name: &str, flags: u16) {
    let header = central_header_offset(package, name);
    package[header + FLAGS_OFFSET..header + FLAGS_OFFSET + 2].copy_from_slice(&flags.to_le_bytes());
}

/// Replaces every occurrence of `from` with `to`, which must have the same
/// length so the archive stays structurally readable.
fn replace_bytes(package: &mut [u8], from: &[u8], to: &[u8]) {
    assert_eq!(from.len(), to.len(), "the replacement must keep the length");
    let mut cursor = 0;
    while cursor + from.len() <= package.len() {
        let Some(found) = package[cursor..]
            .windows(from.len())
            .position(|window| window == from)
        else {
            break;
        };
        let start = cursor + found;
        package[start..start + to.len()].copy_from_slice(to);
        cursor = start + to.len();
    }
}

/// Returns `<row>` elements totalling about `count` cells of real XML.
fn rows_with_cells(count: usize) -> String {
    let mut body = String::with_capacity(count * 60);
    for index in 0..count {
        body.push_str(&format!(
            r#"<row r="{}"><c r="A{}"><v>{index}</v></c></row>"#,
            index + 1,
            index + 1
        ));
    }
    body
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn import(package: &[u8]) -> Result<tiangong_xlsx::ImportedXlsx, XlsxError> {
    import_xlsx(Cursor::new(package.to_vec()))
}

fn directory_entries(directory: &Path) -> Vec<String> {
    let mut names = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

// ---------------------------------------------------------------------------
// ZIP bombs
// ---------------------------------------------------------------------------

#[test]
fn a_high_ratio_entry_is_rejected_before_it_is_decompressed() {
    let mut parts = base_parts(&worksheet_xml("<sheetData/>"));
    parts.push(("xl/media/bomb.bin".to_owned(), vec![0_u8; 8 * 1024 * 1024]));
    let package = zip_parts(&parts);

    match import(&package).unwrap_err() {
        XlsxError::InvalidPackage { part, reason } => {
            assert_eq!(part, "xl/media/bomb.bin");
            assert!(reason.contains("compression-ratio limit"), "{reason}");
        }
        other => panic!("expected a compression-ratio rejection, got {other:?}"),
    }
}

#[test]
fn too_many_entries_are_rejected() {
    let mut parts = base_parts(&worksheet_xml("<sheetData/>"));
    for index in 0..4094 {
        parts.push((format!("xl/junk/{index}.bin"), vec![b'x'; 4]));
    }
    assert!(parts.len() > 4096, "the fixture must exceed the entry cap");
    let package = zip_parts(&parts);

    match import(&package).unwrap_err() {
        XlsxError::InvalidZip(reason) => assert!(reason.contains("4096-entry limit"), "{reason}"),
        other => panic!("expected an entry-count rejection, got {other:?}"),
    }
}

#[test]
fn a_declared_total_above_the_package_budget_is_rejected() {
    // Eleven entries that each claim 100 MiB: each ratio stays plausible (819:1
    // for 128 KiB of real bytes), so only the 1 GiB total catches the archive.
    let mut parts = base_parts(&worksheet_xml("<sheetData/>"));
    for index in 0..11 {
        parts.push((format!("xl/media/blob{index}.bin"), vec![0_u8; 128 * 1024]));
    }
    let mut package = zip_parts_with(&parts, |_| CompressionMethod::Stored);
    for index in 0..11 {
        patch_declared_uncompressed_size(
            &mut package,
            &format!("xl/media/blob{index}.bin"),
            100 * 1024 * 1024,
        );
    }

    match import(&package).unwrap_err() {
        XlsxError::InvalidZip(reason) => assert!(reason.contains("in total"), "{reason}"),
        other => panic!("expected a total-size rejection, got {other:?}"),
    }
}

/// Duplicate names cannot make an import ambiguous: the `zip` crate collapses
/// them into one entry per name before this importer sees the package.
#[test]
fn duplicate_entry_names_collapse_to_one_entry() {
    let mut parts = base_parts(&worksheet_xml("<sheetData/>"));
    parts.push(("xl/media/image1.png".to_owned(), vec![1, 2, 3]));
    parts.push(("xl/media/image2.png".to_owned(), vec![4, 5, 6]));
    let mut package = zip_parts(&parts);
    replace_bytes(&mut package, b"xl/media/image2.png", b"xl/media/image1.png");

    let imported = import(&package).unwrap();
    assert_eq!(imported.workbook().sheets().len(), 1);

    let mut archive = ZipArchive::new(Cursor::new(imported.package().to_vec())).unwrap();
    let mut names = (0..archive.len())
        .map(|index| {
            archive
                .by_index_raw(index)
                .unwrap()
                .name()
                .unwrap()
                .into_owned()
        })
        .collect::<Vec<_>>();
    let count = names.len();
    names.sort();
    names.dedup();
    assert_eq!(count, names.len(), "the snapshot kept a duplicate name");
}

// ---------------------------------------------------------------------------
// Path traversal
// ---------------------------------------------------------------------------

#[test]
fn relationship_targets_cannot_escape_the_package_or_reach_the_filesystem() {
    let directory = tempfile::tempdir().unwrap();
    let decoy = directory.path().join("evil.xml");
    fs::write(&decoy, worksheet_xml("<sheetData/>")).unwrap();
    let before = directory_entries(directory.path());

    for target in [
        "../../evil.xml",
        "/../evil.xml",
        "../../../../../../etc/passwd",
        r"..\..\evil.xml",
        r"C:\Windows\System32\drivers\etc\hosts",
        r"\\server\share\evil.xml",
    ] {
        let mut parts = base_parts(&worksheet_xml("<sheetData/>"));
        // Replace the workbook relationships so the sheet target points outside
        // the package.
        parts[3].1 = workbook_relationships(target).into_bytes();
        let package = zip_parts(&parts);
        let path = directory.path().join("package.xlsx");
        fs::write(&path, &package).unwrap();

        let error = import_xlsx_file(&path)
            .err()
            .unwrap_or_else(|| panic!("target {target:?} was accepted"));
        assert!(
            matches!(error, XlsxError::InvalidPackage { .. }),
            "target {target:?} produced {error:?}"
        );
        assert!(
            error.to_string().contains("escapes the package root")
                || error
                    .to_string()
                    .contains("invalid internal relationship target"),
            "target {target:?} produced {error}"
        );
        fs::remove_file(&path).unwrap();
    }

    assert_eq!(
        fs::read(&decoy).unwrap(),
        worksheet_xml("<sheetData/>").as_bytes()
    );
    assert_eq!(directory_entries(directory.path()), before);
}

/// An external sheet target is never opened: it fails the import instead of
/// reaching the network or the filesystem.
#[test]
fn an_external_sheet_relationship_is_never_fetched() {
    let rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId1" Type="{WORKSHEET_RELATIONSHIP}" Target="https://example.invalid/sheet.xml" TargetMode="External"/></Relationships>"#
    );
    let mut parts = base_parts(&worksheet_xml("<sheetData/>"));
    parts[3].1 = rels.into_bytes();
    let package = zip_parts(&parts);

    match import(&package).unwrap_err() {
        XlsxError::InvalidPackage { reason, .. } => {
            assert!(reason.contains("outside the package"), "{reason}");
        }
        other => panic!("expected an external-target rejection, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// XML entities and depth
// ---------------------------------------------------------------------------

#[test]
fn doctype_and_entity_declarations_are_rejected() {
    let doctype = r#"<!DOCTYPE worksheet [<!ENTITY bomb "AAAAAAAAAAAAAAAA">]>"#;
    let sheet = format!(
        "{doctype}{}",
        worksheet_xml(r#"<sheetData><row r="1"><c r="A1"><v>&bomb;</v></c></row></sheetData>"#)
    );
    let error = import(&minimal_package(&sheet)).unwrap_err();
    assert!(
        matches!(error, XlsxError::InvalidPackage { .. }),
        "{error:?}"
    );
    assert!(error.to_string().contains("DOCTYPE"), "{error}");

    // The workbook part is checked the same way.
    let mut parts = base_parts(&worksheet_xml("<sheetData/>"));
    let workbook = format!("{doctype}{}", workbook_xml());
    parts[2].1 = workbook.into_bytes();
    let error = import(&zip_parts(&parts)).unwrap_err();
    assert!(
        matches!(error, XlsxError::InvalidPackage { .. }),
        "{error:?}"
    );
    assert!(error.to_string().contains("DOCTYPE"), "{error}");
}

#[test]
fn undeclared_entities_are_rejected_instead_of_expanded() {
    let sheet = worksheet_xml(
        r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>&bomb;</t></is></c></row></sheetData>"#,
    );
    let error = import(&minimal_package(&sheet)).unwrap_err();
    assert!(matches!(error, XlsxError::InvalidXml { .. }), "{error:?}");
}

#[test]
fn a_deeply_nested_part_is_rejected() {
    let mut body = String::from("<sheetData>");
    for _ in 0..300 {
        body.push_str("<custom>");
    }
    for _ in 0..300 {
        body.push_str("</custom>");
    }
    body.push_str("</sheetData>");
    let error = import(&minimal_package(&worksheet_xml(&body))).unwrap_err();
    assert!(
        matches!(error, XlsxError::InvalidPackage { .. }),
        "{error:?}"
    );
    assert!(
        error.to_string().contains("nests deeper than 256"),
        "{error}"
    );
}

/// A start tag with thousands of attributes is rejected.
///
/// `quick-xml` checks attribute names for duplicates with a linear scan per
/// attribute, so an unbounded attribute list is quadratic work on one tag
/// (RUSTSEC-2026-0194). The budget stops the iteration at 1024 attributes.
#[test]
fn an_element_with_too_many_attributes_is_rejected() {
    let mut row = String::from(r#"<row r="1""#);
    for index in 0..5000 {
        row.push_str(&format!(r#" attr{index}="1""#));
    }
    row.push_str("/>");
    let error = import(&minimal_package(&worksheet_xml(&format!(
        "<sheetData>{row}</sheetData>"
    ))))
    .unwrap_err();
    assert!(
        matches!(error, XlsxError::InvalidPackage { .. }),
        "{error:?}"
    );
    assert!(
        error.to_string().contains("more than 1024 attributes"),
        "{error}"
    );
}

// ---------------------------------------------------------------------------
// Oversized parts
// ---------------------------------------------------------------------------

#[test]
fn the_worksheet_cap_is_enforced_at_the_boundary() {
    // About 150 KB of real sheet XML, stored, so a declared size of 128 MiB keeps
    // a plausible compression ratio and reaches the part cap.
    let sheet = worksheet_xml(&format!("<sheetData>{}</sheetData>", rows_with_cells(4000)));
    let mut parts = base_parts(&sheet);
    parts.push(("xl/media/padding.bin".to_owned(), vec![0_u8; 128 * 1024]));
    let mut package = zip_parts_with(&parts, |_| CompressionMethod::Stored);

    // Exactly at the cap: accepted.
    patch_declared_uncompressed_size(&mut package, "xl/worksheets/sheet1.xml", 128 * 1024 * 1024);
    let imported = import(&package).expect("a part declaring exactly its cap must be accepted");
    assert_eq!(
        imported
            .workbook()
            .sheet(0)
            .unwrap()
            .worksheet()
            .unwrap()
            .cells()
            .count(),
        4000
    );

    // One byte over the cap.
    patch_declared_uncompressed_size(
        &mut package,
        "xl/worksheets/sheet1.xml",
        128 * 1024 * 1024 + 1,
    );
    match import(&package).unwrap_err() {
        XlsxError::InvalidPackage { part, reason } => {
            assert_eq!(part, "xl/worksheets/sheet1.xml");
            assert!(
                reason.contains("exceeds the 134217728-byte limit"),
                "{reason}"
            );
        }
        other => panic!("expected a size rejection, got {other:?}"),
    }
}

#[test]
fn the_workbook_cap_is_enforced() {
    // About 40 KB of workbook XML (a padding comment the parser skips), stored, so
    // the declared size reaches the part cap without tripping the ratio guard.
    let mut parts = base_parts(&worksheet_xml("<sheetData/>"));
    let padding = "w".repeat(40 * 1024);
    parts[2].1 = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{SPREADSHEET_NAMESPACE}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><!--{padding}--><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    )
    .into_bytes();
    parts.push(("xl/media/padding.bin".to_owned(), vec![0_u8; 128 * 1024]));
    let mut package = zip_parts_with(&parts, |_| CompressionMethod::Stored);
    patch_declared_uncompressed_size(&mut package, "xl/workbook.xml", 16 * 1024 * 1024 + 1);

    match import(&package).unwrap_err() {
        XlsxError::InvalidPackage { part, reason } => {
            assert_eq!(part, "xl/workbook.xml");
            assert!(reason.contains("16777216-byte limit"), "{reason}");
        }
        other => panic!("expected a size rejection, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Corrupt containers
// ---------------------------------------------------------------------------

#[test]
fn corrupt_containers_are_rejected_without_panicking() {
    let valid = minimal_package(&worksheet_xml("<sheetData/>"));

    for package in [Vec::new(), vec![b'P'], b"not a zip".to_vec()] {
        assert!(
            matches!(import(&package), Err(XlsxError::InvalidZip(_))),
            "package of {} byte(s) imported",
            package.len()
        );
    }

    for numerator in [1_u64, 3, 7, 9] {
        let cut = usize::try_from(valid.len() as u64 * numerator / 10).unwrap();
        assert!(
            import(&valid[..cut]).is_err(),
            "a package truncated at {cut} of {} bytes imported",
            valid.len()
        );
    }

    let mut flipped = valid.clone();
    let offset = central_header_offset(&flipped, "xl/workbook.xml");
    flipped[offset] ^= 0xFF;
    assert!(matches!(import(&flipped), Err(XlsxError::InvalidZip(_))));

    // A smaller declaration cannot smuggle bytes past the real read cap.
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let padding = "x".repeat(1024 * 1024 + 64);
    let oversized = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="{CONTENT_TYPES_NS}"><!--{padding}--></Types>"#
    );
    archive.start_file("[Content_Types].xml", options).unwrap();
    archive.write_all(oversized.as_bytes()).unwrap();
    archive.start_file("_rels/.rels", options).unwrap();
    archive
        .write_all(root_relationships("xl/workbook.xml").as_bytes())
        .unwrap();
    archive.start_file("xl/workbook.xml", options).unwrap();
    archive.write_all(workbook_xml().as_bytes()).unwrap();
    let mut lying = archive.finish().unwrap().into_inner();
    patch_declared_uncompressed_size(&mut lying, "[Content_Types].xml", 8);
    let error = import(&lying).unwrap_err().to_string();
    assert!(
        error.contains("decompressed data exceeds")
            || error.contains("larger than its declared uncompressed size"),
        "{error}"
    );

    // Fewer compressed bytes than the entry holds.
    let mut lying = valid.clone();
    patch_declared_compressed_size(&mut lying, "xl/workbook.xml", 4);
    assert!(import(&lying).is_err(), "a lying compressed size passed");

    // A package that only contains directory entries.
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for name in ["xl/", "xl/worksheets/", "_rels/"] {
        archive
            .add_directory(name, SimpleFileOptions::default())
            .unwrap();
    }
    let directories_only = archive.finish().unwrap().into_inner();
    assert!(import(&directories_only).is_err());
}

#[test]
fn an_encrypted_entry_is_rejected_cleanly() {
    let mut package = minimal_package(&worksheet_xml("<sheetData/>"));
    // Bit 0 of the general-purpose flags marks an encrypted entry.
    patch_flags(&mut package, "xl/worksheets/sheet1.xml", 1);

    let error = import(&package).unwrap_err();
    assert!(
        matches!(
            error,
            XlsxError::InvalidZip(_)
                | XlsxError::InvalidPackage { .. }
                | XlsxError::InvalidXml { .. }
        ),
        "{error:?}"
    );
}

/// A ZIP inside the package is opaque bytes: it is never opened, and the
/// snapshot keeps it byte-identically.
#[test]
fn a_nested_zip_is_treated_as_opaque_bytes() {
    let nested = minimal_package(&worksheet_xml("<sheetData/>"));
    let mut parts = base_parts(&worksheet_xml("<sheetData/>"));
    parts.push(("xl/embeddings/object1.zip".to_owned(), nested.clone()));
    let package = zip_parts(&parts);

    let imported = import(&package).unwrap();
    assert_eq!(imported.workbook().sheets().len(), 1);
    let mut archive = ZipArchive::new(Cursor::new(imported.package().to_vec())).unwrap();
    let mut entry = archive.by_name("xl/embeddings/object1.zip").unwrap();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
    assert_eq!(bytes, nested, "the nested package bytes changed");
}

#[test]
fn malicious_imports_create_and_leave_no_files() {
    let directory = tempfile::tempdir().unwrap();
    let mut hostile = vec![
        minimal_package(&worksheet_xml("<sheetData/>")),
        Vec::new(),
        b"PK\x03\x04broken".to_vec(),
    ];
    let mut bomb = minimal_package(&worksheet_xml("<sheetData/>"));
    patch_declared_uncompressed_size(&mut bomb, "xl/worksheets/sheet1.xml", 128 * 1024 * 1024 + 1);
    hostile.push(bomb);

    for (index, package) in hostile.iter().enumerate() {
        let path = directory.path().join(format!("hostile{index}.xlsx"));
        fs::write(&path, package).unwrap();
        let before = fs::read(&path).unwrap();
        let _ = import_xlsx_file(&path);
        assert_eq!(fs::read(&path).unwrap(), before, "the input was modified");
    }
    assert_eq!(
        directory_entries(directory.path()),
        (0..hostile.len())
            .map(|index| format!("hostile{index}.xlsx"))
            .collect::<Vec<_>>()
    );
}
