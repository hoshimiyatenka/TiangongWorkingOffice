// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Workflow R security tests: hostile and damaged packages.
//!
//! Every case here builds the container by hand, so the defence is exercised
//! through the public importer and not through a private helper. The packages
//! are deliberately cheap: a bomb is described by the ZIP central directory, so
//! a "declared 100 MiB" entry carries a few kilobytes of real bytes. Two cases
//! use genuinely compressed payloads (a high-ratio bomb entry and a 4097-entry
//! archive) and stay in the low megabytes.
//!
//! See `docs/workflows/R-security.md` for the threat model and the cap table.

use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;

use tiangong_docx::{DocxError, import_docx, import_docx_file};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const PACKAGE_RELATIONSHIPS_NS: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships";
const CONTENT_TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const MAIN_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const HEADER_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml";
const OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const HEADER_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header";

// ---------------------------------------------------------------------------
// Package construction
// ---------------------------------------------------------------------------

fn document_xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W_NS}"><w:body>{body}<w:sectPr><w:headerReference w:type="default" r:id="rId1" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"/></w:sectPr></w:body></w:document>"#
    )
}

fn content_types(extra: &[(&str, &str)]) -> String {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="{CONTENT_TYPES_NS}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{MAIN_CONTENT_TYPE}"/>"#
    );
    for (part, content_type) in extra {
        xml.push_str(&format!(
            r#"<Override PartName="/{part}" ContentType="{content_type}"/>"#
        ));
    }
    xml.push_str("</Types>");
    xml
}

fn root_relationships() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="word/document.xml"/></Relationships>"#
    )
}

/// The main part's relationship part, with one header relationship.
fn main_relationships(header_target: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId1" Type="{HEADER_RELATIONSHIP}" Target="{header_target}"/></Relationships>"#
    )
}

fn header_xml(text: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="{W_NS}"><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:hdr>"#
    )
}

/// The four parts of a minimal valid package. `main_rels` is `None` when the
/// package should not resolve a header at all.
fn base_parts(main_document: &str, main_rels: Option<&str>) -> Vec<(String, Vec<u8>)> {
    let mut parts = vec![
        (
            "[Content_Types].xml".to_owned(),
            content_types(&[("word/header1.xml", HEADER_CONTENT_TYPE)]).into_bytes(),
        ),
        ("_rels/.rels".to_owned(), root_relationships().into_bytes()),
        (
            "word/document.xml".to_owned(),
            main_document.as_bytes().to_vec(),
        ),
    ];
    if let Some(rels) = main_rels {
        parts.push((
            "word/_rels/document.xml.rels".to_owned(),
            rels.as_bytes().to_vec(),
        ));
    }
    parts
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

/// A minimal valid package with a body paragraph and no header reference.
fn minimal_package(body: &str) -> Vec<u8> {
    zip_parts(&base_parts(&document_xml(body), None))
}

// ---------------------------------------------------------------------------
// Central-directory patching
//
// A host that lies about a size, a ratio or a flag is exactly what a malicious
// archive does, so the tests patch the central directory instead of writing the
// enormous payload the header claims.
// ---------------------------------------------------------------------------

const CENTRAL_HEADER_SIGNATURE: &[u8; 4] = b"PK\x01\x02";
const FLAGS_OFFSET: usize = 8;
const COMPRESSED_SIZE_OFFSET: usize = 20;
const UNCOMPRESSED_SIZE_OFFSET: usize = 24;
const NAME_LENGTH_OFFSET: usize = 28;
const NAME_OFFSET: usize = 46;

/// Returns the byte offset of the central directory header of `name`.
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

/// Returns a body with `count` one-text-paragraph elements.
///
/// The size controls are exercised with real payloads: an entry that declares
/// 64 MiB but holds 350 compressed bytes would be a bomb and is rejected by the
/// ratio guard, so these fixtures carry a realistic amount of XML that is stored
/// without compression.
fn body_with_paragraphs(count: usize) -> String {
    let mut body = String::with_capacity(count * 40);
    for _ in 0..count {
        body.push_str("<w:p><w:r><w:t>padding paragraph</w:t></w:r></w:p>");
    }
    body
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn import(package: &[u8]) -> Result<tiangong_docx::ImportedDocx, DocxError> {
    import_docx(Cursor::new(package.to_vec()))
}

fn directory_entries(directory: &Path) -> Vec<String> {
    let mut names = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn reason(error: &DocxError) -> String {
    error.to_string()
}

// ---------------------------------------------------------------------------
// ZIP bombs
// ---------------------------------------------------------------------------

/// A single entry that expands about 1028:1 is refused from the central
/// directory alone.
#[test]
fn a_high_ratio_entry_is_rejected_before_it_is_decompressed() {
    // 8 MiB of zero bytes deflates to a few kilobytes, which is the shape of a
    // classic ZIP bomb. The entry is not referenced by any part, so only the
    // container budget can catch it.
    let mut parts = base_parts(&document_xml("<w:p><w:r><w:t>body</w:t></w:r></w:p>"), None);
    parts.push((
        "word/media/bomb.bin".to_owned(),
        vec![0_u8; 8 * 1024 * 1024],
    ));
    let package = zip_parts(&parts);

    match import(&package).unwrap_err() {
        DocxError::InvalidPackage { part, reason } => {
            assert_eq!(part, "word/media/bomb.bin");
            assert!(reason.contains("compression-ratio limit"), "{reason}");
        }
        other => panic!("expected a compression-ratio rejection, got {other:?}"),
    }
}

#[test]
fn too_many_entries_are_rejected() {
    let mut parts = base_parts(&document_xml("<w:p><w:r><w:t>body</w:t></w:r></w:p>"), None);
    for index in 0..4094 {
        parts.push((format!("word/junk/{index}.bin"), vec![b'x'; 4]));
    }
    assert!(parts.len() > 4096, "the fixture must exceed the entry cap");
    let package = zip_parts(&parts);

    let error = import(&package).unwrap_err();
    assert!(matches!(error, DocxError::InvalidZip(_)), "{error:?}");
    assert!(reason(&error).contains("4096-entry limit"), "{error}");
}

#[test]
fn a_declared_total_above_the_package_budget_is_rejected() {
    // Six entries that each claim 100 MiB: the per-entry ratio stays plausible
    // (819:1 for 128 KiB of real bytes), so only the 512 MiB total catches it.
    let mut parts = base_parts(&document_xml("<w:p><w:r><w:t>body</w:t></w:r></w:p>"), None);
    for index in 0..6 {
        parts.push((
            format!("word/media/blob{index}.bin"),
            vec![0_u8; 128 * 1024],
        ));
    }
    let mut package = zip_parts_with(&parts, |_| CompressionMethod::Stored);
    for index in 0..6 {
        patch_declared_uncompressed_size(
            &mut package,
            &format!("word/media/blob{index}.bin"),
            100 * 1024 * 1024,
        );
    }

    let error = import(&package).unwrap_err();
    assert!(matches!(error, DocxError::InvalidZip(_)), "{error:?}");
    assert!(reason(&error).contains("in total"), "{error}");
}

/// Duplicate entry names cannot make an import ambiguous: the `zip` crate
/// collapses them into one entry per name before this importer sees the package,
/// so the import succeeds deterministically and a fidelity save writes a package
/// with unique names.
#[test]
fn duplicate_entry_names_collapse_to_one_entry_deterministically() {
    let mut parts = base_parts(&document_xml("<w:p><w:r><w:t>body</w:t></w:r></w:p>"), None);
    parts.push(("word/media/image1.png".to_owned(), vec![1, 2, 3]));
    parts.push(("word/media/image2.png".to_owned(), vec![4, 5, 6]));
    let mut package = zip_parts(&parts);
    // The ZIP writer refuses to produce duplicate names, so the second entry is
    // renamed in place. Both names have the same length, so the local header and
    // the central directory stay consistent and only the name collides.
    replace_bytes(
        &mut package,
        b"word/media/image2.png",
        b"word/media/image1.png",
    );

    let imported = import(&package).unwrap();
    assert_eq!(imported.document().paragraphs().len(), 1);

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let saved = output.into_inner();
    let mut archive = ZipArchive::new(Cursor::new(saved)).unwrap();
    let names = (0..archive.len())
        .map(|index| {
            archive
                .by_index_raw(index)
                .unwrap()
                .name()
                .unwrap()
                .into_owned()
        })
        .collect::<Vec<_>>();
    let mut unique = names.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(names, unique, "a fidelity save kept a duplicate name");
}

// ---------------------------------------------------------------------------
// Path traversal and external references
// ---------------------------------------------------------------------------

/// Relationship targets that try to leave the package are rejected or warned
/// about, and nothing outside the package is ever opened.
#[test]
fn relationship_targets_cannot_escape_the_package_or_reach_the_filesystem() {
    let directory = tempfile::tempdir().unwrap();
    let decoy = directory.path().join("evil.xml");
    fs::write(&decoy, header_xml("DECOY HEADER")).unwrap();
    let before = directory_entries(directory.path());

    for target in [
        "../../evil.xml",
        "/../evil.xml",
        "../../../../../../etc/passwd",
        r"..\..\evil.xml",
        r"C:\Windows\System32\drivers\etc\hosts",
        r"\\server\share\evil.xml",
        "word/../../evil.xml",
    ] {
        let package = zip_parts(&base_parts(
            &document_xml("<w:p><w:r><w:t>body</w:t></w:r></w:p>"),
            Some(&main_relationships(target)),
        ));
        let path = directory.path().join("package.docx");
        fs::write(&path, &package).unwrap();

        let imported = import_docx_file(&path).unwrap_or_else(|error| {
            panic!("target {target:?} should stay inside the package: {error}")
        });
        let texts = imported
            .document()
            .paragraphs()
            .iter()
            .flat_map(|paragraph| paragraph.runs())
            .map(|run| run.text().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(texts, ["body"], "target {target:?} imported extra text");
        assert!(
            !imported
                .warnings()
                .iter()
                .any(|warning| warning.message().contains("DECOY")),
            "target {target:?} resolved a file outside the package"
        );
        let messages = imported
            .warnings()
            .iter()
            .map(|warning| warning.message())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            messages.contains("could not be resolved")
                || messages.contains("is not usable")
                || messages.contains("points at the main document part"),
            "target {target:?} produced no diagnostic: {messages}"
        );

        fs::remove_file(&path).unwrap();
    }

    assert_eq!(
        fs::read(&decoy).unwrap(),
        header_xml("DECOY HEADER").as_bytes()
    );
    assert_eq!(directory_entries(directory.path()), before);
}

/// A header relationship that declares itself external is never fetched.
#[test]
fn an_external_header_relationship_is_not_fetched() {
    let rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId1" Type="{HEADER_RELATIONSHIP}" Target="https://example.invalid/header.xml" TargetMode="External"/></Relationships>"#
    );
    let package = zip_parts(&base_parts(
        &document_xml("<w:p><w:r><w:t>body</w:t></w:r></w:p>"),
        Some(&rels),
    ));

    let imported = import(&package).unwrap();
    assert_eq!(imported.document().paragraphs().len(), 1);
    assert!(
        imported
            .warnings()
            .iter()
            .any(|warning| warning.message().contains("external target")),
        "{:?}",
        imported
            .warnings()
            .iter()
            .map(|warning| warning.message())
            .collect::<Vec<_>>()
    );
}

// ---------------------------------------------------------------------------
// XML entities and depth
// ---------------------------------------------------------------------------

#[test]
fn doctype_and_entity_declarations_are_rejected() {
    let bomb = r#"<!DOCTYPE w:document [<!ENTITY bomb "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA">]>"#;
    let main = format!(
        "{bomb}{}",
        document_xml("<w:p><w:r><w:t>&bomb;</w:t></w:r></w:p>")
    );
    let error = import(&zip_parts(&base_parts(&main, None))).unwrap_err();
    assert!(
        matches!(error, DocxError::InvalidPackage { .. }),
        "{error:?}"
    );
    assert!(reason(&error).contains("DOCTYPE"), "{error}");

    // The same declaration in a header part is downgraded to a warning, because
    // a header that cannot be imported never fails the import.
    let mut parts = base_parts(
        &document_xml("<w:p><w:r><w:t>body</w:t></w:r></w:p>"),
        Some(&main_relationships("header1.xml")),
    );
    parts.push((
        "word/header1.xml".to_owned(),
        format!(
            r#"<!DOCTYPE w:hdr [<!ENTITY leaked "AAAA">]><w:hdr xmlns:w="{W_NS}"><w:p><w:r><w:t>&leaked;</w:t></w:r></w:p></w:hdr>"#
        )
        .into_bytes(),
    ));
    let imported = import(&zip_parts(&parts)).unwrap();
    assert!(
        imported
            .warnings()
            .iter()
            .any(|warning| warning.message().contains("header1.xml")),
        "{:?}",
        imported
            .warnings()
            .iter()
            .map(|warning| warning.message())
            .collect::<Vec<_>>()
    );
}

/// An undeclared entity is an XML error, never silently expanded.
#[test]
fn undeclared_entities_are_rejected_instead_of_expanded() {
    let main = document_xml("<w:p><w:r><w:t>&bomb;</w:t></w:r></w:p>");
    let error = import(&zip_parts(&base_parts(&main, None))).unwrap_err();
    assert!(matches!(error, DocxError::InvalidXml { .. }), "{error:?}");
}

#[test]
fn a_deeply_nested_part_is_rejected() {
    let mut body = String::from("<w:p>");
    for _ in 0..300 {
        body.push_str("<w:smartTag>");
    }
    for _ in 0..300 {
        body.push_str("</w:smartTag>");
    }
    body.push_str("</w:p>");
    let main = document_xml(&body);

    let error = import(&zip_parts(&base_parts(&main, None))).unwrap_err();
    assert!(
        matches!(error, DocxError::InvalidPackage { .. }),
        "{error:?}"
    );
    assert!(reason(&error).contains("nests deeper than 256"), "{error}");
}

/// A start tag with thousands of attributes is rejected.
///
/// `quick-xml` checks attribute names for duplicates with a linear scan per
/// attribute, so an unbounded attribute list is quadratic work on one tag
/// (RUSTSEC-2026-0194). The budget stops the iteration at 1024 attributes.
#[test]
fn an_element_with_too_many_attributes_is_rejected() {
    let mut paragraph = String::from("<w:p");
    for index in 0..5000 {
        paragraph.push_str(&format!(r#" w:attr{index}="1""#));
    }
    paragraph.push('/');
    paragraph.push('>');
    let error = import(&zip_parts(&base_parts(&document_xml(&paragraph), None))).unwrap_err();
    assert!(
        matches!(error, DocxError::InvalidPackage { .. }),
        "{error:?}"
    );
    assert!(
        reason(&error).contains("more than 1024 attributes"),
        "{error}"
    );
}

// ---------------------------------------------------------------------------
// Oversized parts and text
// ---------------------------------------------------------------------------

/// A main document that declares one byte more than its 64 MiB cap is refused
/// with the documented error, and the comparison is strict: a part that declares
/// exactly the cap is not refused by the size guard.
#[test]
fn the_main_document_cap_is_enforced_at_the_boundary() {
    // About 110 KB of real XML, stored, so a declared size of 64 MiB keeps a
    // plausible compression ratio and reaches the part cap instead of the ratio
    // guard.
    let body = body_with_paragraphs(3000);
    let mut parts = base_parts(&document_xml(&body), None);
    parts.push(("word/media/padding.bin".to_owned(), vec![0_u8; 128 * 1024]));
    let mut package = zip_parts_with(&parts, |_| CompressionMethod::Stored);

    // Exactly at the cap: the size guard does not fire and the document imports.
    patch_declared_uncompressed_size(&mut package, "word/document.xml", 64 * 1024 * 1024);
    let imported = import(&package).expect("a part declaring exactly its cap must be accepted");
    assert_eq!(imported.document().paragraphs().len(), 3000);

    // One byte over the cap.
    patch_declared_uncompressed_size(&mut package, "word/document.xml", 64 * 1024 * 1024 + 1);
    let error = import(&package).unwrap_err();
    assert!(
        matches!(error, DocxError::InvalidPackage { .. }),
        "{error:?}"
    );
    assert!(
        reason(&error).contains("exceeds the 67108864-byte limit"),
        "{error}"
    );
}

/// A header part over its own cap fails that part only: the import succeeds and
/// the header stays read-only with a warning that names the limit.
#[test]
fn an_oversized_header_part_is_preserved_read_only_with_a_warning() {
    let mut parts = base_parts(
        &document_xml("<w:p><w:r><w:t>body</w:t></w:r></w:p>"),
        Some(&main_relationships("header1.xml")),
    );
    // About 74 KB of real header XML, stored, so the declared size can exceed the
    // 16 MiB cap without tripping the compression-ratio guard.
    let header = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="{W_NS}">{}</w:hdr>"#,
        body_with_paragraphs(2000)
    );
    parts.push(("word/header1.xml".to_owned(), header.into_bytes()));
    parts.push(("word/media/padding.bin".to_owned(), vec![0_u8; 128 * 1024]));
    let mut package = zip_parts_with(&parts, |_| CompressionMethod::Stored);
    patch_declared_uncompressed_size(&mut package, "word/header1.xml", 16 * 1024 * 1024 + 1);

    let imported = import(&package).unwrap();
    let paragraph_texts = imported
        .document()
        .paragraphs()
        .iter()
        .flat_map(|paragraph| paragraph.runs())
        .map(|run| run.text().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        paragraph_texts,
        ["body"],
        "the oversized header was imported"
    );
    let messages = imported
        .warnings()
        .iter()
        .map(|warning| warning.message())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(messages.contains("16777216-byte limit"), "{messages}");
}

// ---------------------------------------------------------------------------
// Corrupt containers
// ---------------------------------------------------------------------------

#[test]
fn corrupt_containers_are_rejected_without_panicking() {
    let valid = minimal_package("<w:p><w:r><w:t>body</w:t></w:r></w:p>");

    // A zero-byte file, a single byte and a plain-text file are not ZIPs.
    for package in [Vec::new(), vec![b'P'], b"not a zip".to_vec()] {
        assert!(
            matches!(import(&package), Err(DocxError::InvalidZip(_))),
            "package of {} byte(s) imported",
            package.len()
        );
    }

    // Truncation at several points: the central directory, the local headers and
    // the payload all disappear in turn.
    for numerator in [1_u64, 3, 7, 9] {
        let cut = usize::try_from(valid.len() as u64 * numerator / 10).unwrap();
        assert!(
            matches!(import(&valid[..cut]), Err(DocxError::InvalidZip(_))),
            "a package truncated at {cut} of {} bytes imported",
            valid.len()
        );
    }

    // A flipped central-directory signature.
    let mut flipped = valid.clone();
    let offset = central_header_offset(&flipped, "word/document.xml");
    flipped[offset] ^= 0xFF;
    assert!(matches!(import(&flipped), Err(DocxError::InvalidZip(_))));

    // A central directory that claims a smaller payload than the entry holds: the
    // declaration cannot be used to smuggle bytes past the caps, because the
    // number of bytes actually decompressed is capped as well.
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    // A 1 MiB + 64 byte content-types part: well above the 1 MiB cap, and its
    // ratio stays below the bomb threshold because the payload repeats.
    let padding = "x".repeat(1024 * 1024 + 64);
    let oversized = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="{CONTENT_TYPES_NS}"><!--{padding}--></Types>"#
    );
    archive.start_file("[Content_Types].xml", options).unwrap();
    archive.write_all(oversized.as_bytes()).unwrap();
    archive.start_file("_rels/.rels", options).unwrap();
    archive.write_all(root_relationships().as_bytes()).unwrap();
    archive.start_file("word/document.xml", options).unwrap();
    archive
        .write_all(document_xml("<w:p/>").as_bytes())
        .unwrap();
    let mut lying = archive.finish().unwrap().into_inner();
    // Declare 8 bytes for a 1 MiB part, so only the real read can reject it.
    patch_declared_uncompressed_size(&mut lying, "[Content_Types].xml", 8);
    let error = import(&lying).unwrap_err();
    let message = reason(&error);
    assert!(
        message.contains("decompressed data exceeds")
            || message.contains("larger than its declared uncompressed size"),
        "{error}"
    );

    // A central directory that claims fewer compressed bytes than the entry
    // holds.
    let mut lying = valid.clone();
    patch_declared_compressed_size(&mut lying, "word/document.xml", 4);
    assert!(import(&lying).is_err(), "a lying compressed size passed");

    // A package that only contains directory entries.
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for name in ["word/", "word/media/", "_rels/"] {
        archive
            .add_directory(name, SimpleFileOptions::default())
            .unwrap();
    }
    let directories_only = archive.finish().unwrap().into_inner();
    assert!(matches!(
        import(&directories_only),
        Err(DocxError::InvalidPackage { .. })
    ));
}

#[test]
fn an_encrypted_entry_is_rejected_cleanly() {
    let mut package = minimal_package("<w:p><w:r><w:t>body</w:t></w:r></w:p>");
    // Bit 0 of the general-purpose flags marks an encrypted entry.
    patch_flags(&mut package, "word/document.xml", 1);

    let error = import(&package).unwrap_err();
    assert!(
        matches!(
            error,
            DocxError::InvalidZip(_) | DocxError::InvalidPackage { .. }
        ),
        "{error:?}"
    );
}

/// A ZIP inside the package is opaque bytes: it is never opened, and a fidelity
/// save copies it verbatim.
#[test]
fn a_nested_zip_is_treated_as_opaque_bytes() {
    let nested = minimal_package("<w:p><w:r><w:t>inner</w:t></w:r></w:p>");
    let mut parts = base_parts(
        &document_xml("<w:p><w:r><w:t>outer</w:t></w:r></w:p>"),
        None,
    );
    parts.push(("word/embeddings/object1.zip".to_owned(), nested.clone()));
    let package = zip_parts(&parts);

    let imported = import(&package).unwrap();
    let texts = imported
        .document()
        .paragraphs()
        .iter()
        .flat_map(|paragraph| paragraph.runs())
        .map(|run| run.text().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(texts, ["outer"], "the nested package was imported");

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let saved = output.into_inner();
    let mut archive = ZipArchive::new(Cursor::new(saved)).unwrap();
    let mut entry = archive.by_name("word/embeddings/object1.zip").unwrap();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
    assert_eq!(bytes, nested, "the nested package bytes changed");
}

/// Importing hostile packages leaves nothing behind: importers never create a
/// temporary file, and a failed import never touches the input.
#[test]
fn malicious_imports_create_and_leave_no_files() {
    let directory = tempfile::tempdir().unwrap();
    let mut hostile = vec![
        minimal_package("<w:p><w:r><w:t>body</w:t></w:r></w:p>"),
        Vec::new(),
        b"PK\x03\x04broken".to_vec(),
    ];
    let mut bomb = minimal_package("<w:p><w:r><w:t>body</w:t></w:r></w:p>");
    patch_declared_uncompressed_size(&mut bomb, "word/document.xml", 64 * 1024 * 1024 + 1);
    hostile.push(bomb);

    for (index, package) in hostile.iter().enumerate() {
        let path = directory.path().join(format!("hostile{index}.docx"));
        fs::write(&path, package).unwrap();
        let before = fs::read(&path).unwrap();
        let _ = import_docx_file(&path);
        assert_eq!(fs::read(&path).unwrap(), before, "the input was modified");
    }
    assert_eq!(
        directory_entries(directory.path()),
        (0..hostile.len())
            .map(|index| format!("hostile{index}.docx"))
            .collect::<Vec<_>>()
    );
}
