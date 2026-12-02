// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Workflow R security tests for the PPTX importer: hostile and damaged
//! packages.
//!
//! Each case builds the container by hand so the defence is exercised through
//! [`import_pptx`] and not through a private helper. Size limits are described by
//! the ZIP central directory (a "declares 64 MiB" entry carries a few kilobytes
//! of real bytes), while the bomb and entry-count cases use real payloads.
//!
//! See `docs/workflows/R-security.md` for the threat model and the cap table.

use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;

use tiangong_pptx::{PptxError, import_pptx, import_pptx_file};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const PRESENTATION_NAMESPACE: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const DRAWING_NAMESPACE: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const RELATIONSHIP_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE_RELATIONSHIPS_NS: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships";
const CONTENT_TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const PRESENTATION_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
const SLIDE_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
const OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const SLIDE_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";
const IMAGE_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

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

fn root_relationships(presentation_target: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="{presentation_target}"/></Relationships>"#
    )
}

fn presentation_relationships(slide_target: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId2" Type="{SLIDE_RELATIONSHIP}" Target="{slide_target}"/></Relationships>"#
    )
}

fn presentation_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentation xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000" type="screen16x9"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#
    )
}

fn slide_xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{body}</p:spTree></p:cSld></p:sld>"#
    )
}

/// A minimal valid deck: content types, root relationships, presentation,
/// presentation relationships, one slide and the slide relationships.
fn base_parts(slide: &str, slide_relationship: Option<&str>) -> Vec<(String, Vec<u8>)> {
    let mut parts = vec![
        (
            "[Content_Types].xml".to_owned(),
            content_types(&[
                ("ppt/presentation.xml", PRESENTATION_CONTENT_TYPE),
                ("ppt/slides/slide1.xml", SLIDE_CONTENT_TYPE),
            ])
            .into_bytes(),
        ),
        (
            "_rels/.rels".to_owned(),
            root_relationships("ppt/presentation.xml").into_bytes(),
        ),
        (
            "ppt/presentation.xml".to_owned(),
            presentation_xml().into_bytes(),
        ),
        (
            "ppt/_rels/presentation.xml.rels".to_owned(),
            presentation_relationships("slides/slide1.xml").into_bytes(),
        ),
        (
            "ppt/slides/slide1.xml".to_owned(),
            slide.as_bytes().to_vec(),
        ),
    ];
    if let Some(rels) = slide_relationship {
        parts.push((
            "ppt/slides/_rels/slide1.xml.rels".to_owned(),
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

fn minimal_package(slide: &str) -> Vec<u8> {
    zip_parts(&base_parts(slide, None))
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

/// Returns about `count` text boxes of real slide XML.
fn shapes_with_text(count: usize) -> String {
    let mut shapes = String::with_capacity(count * 300);
    for index in 0..count {
        shapes.push_str(&format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{}" name="Shape {}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US"/><a:t>Slide text {index}</a:t></a:r></a:p></p:txBody></p:sp>"#,
            index + 2,
            index + 2
        ));
    }
    shapes
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn import(package: &[u8]) -> Result<tiangong_pptx::ImportedPptx, PptxError> {
    import_pptx(Cursor::new(package.to_vec()))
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
    let mut parts = base_parts(&slide_xml(""), None);
    parts.push(("ppt/media/bomb.bin".to_owned(), vec![0_u8; 8 * 1024 * 1024]));
    let package = zip_parts(&parts);

    match import(&package).unwrap_err() {
        PptxError::InvalidPackage { part, reason } => {
            assert_eq!(part, "ppt/media/bomb.bin");
            assert!(reason.contains("compression-ratio limit"), "{reason}");
        }
        other => panic!("expected a compression-ratio rejection, got {other:?}"),
    }
}

#[test]
fn too_many_entries_are_rejected() {
    let mut parts = base_parts(&slide_xml(""), None);
    for index in 0..4094 {
        parts.push((format!("ppt/junk/{index}.bin"), vec![b'x'; 4]));
    }
    assert!(parts.len() > 4096, "the fixture must exceed the entry cap");
    let package = zip_parts(&parts);

    match import(&package).unwrap_err() {
        PptxError::InvalidZip(reason) => assert!(reason.contains("4096-entry limit"), "{reason}"),
        other => panic!("expected an entry-count rejection, got {other:?}"),
    }
}

#[test]
fn a_declared_total_above_the_package_budget_is_rejected() {
    // Eleven entries that each claim 100 MiB: each ratio stays plausible (819:1
    // for 128 KiB of real bytes), so only the 1 GiB total catches the archive.
    let mut parts = base_parts(&slide_xml(""), None);
    for index in 0..11 {
        parts.push((format!("ppt/media/blob{index}.bin"), vec![0_u8; 128 * 1024]));
    }
    let mut package = zip_parts_with(&parts, |_| CompressionMethod::Stored);
    for index in 0..11 {
        patch_declared_uncompressed_size(
            &mut package,
            &format!("ppt/media/blob{index}.bin"),
            100 * 1024 * 1024,
        );
    }

    match import(&package).unwrap_err() {
        PptxError::InvalidZip(reason) => assert!(reason.contains("in total"), "{reason}"),
        other => panic!("expected a total-size rejection, got {other:?}"),
    }
}

/// Duplicate names cannot make an import ambiguous: the `zip` crate collapses
/// them into one entry per name before this importer sees the package.
#[test]
fn duplicate_entry_names_collapse_to_one_entry() {
    let mut parts = base_parts(&slide_xml(""), None);
    parts.push(("ppt/media/image1.png".to_owned(), vec![1, 2, 3]));
    parts.push(("ppt/media/image2.png".to_owned(), vec![4, 5, 6]));
    let mut package = zip_parts(&parts);
    replace_bytes(
        &mut package,
        b"ppt/media/image2.png",
        b"ppt/media/image1.png",
    );

    let imported = import(&package).unwrap();
    assert_eq!(imported.presentation().slides().len(), 1);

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
// Path traversal and external references
// ---------------------------------------------------------------------------

#[test]
fn relationship_targets_cannot_escape_the_package_or_reach_the_filesystem() {
    let directory = tempfile::tempdir().unwrap();
    let decoy = directory.path().join("evil.xml");
    fs::write(&decoy, slide_xml("")).unwrap();
    let before = directory_entries(directory.path());

    for target in [
        "../../evil.xml",
        "/../evil.xml",
        "../../../../../../etc/passwd",
        r"..\..\evil.xml",
        r"C:\Windows\System32\drivers\etc\hosts",
        r"\\server\share\evil.xml",
    ] {
        let mut parts = base_parts(&slide_xml(""), None);
        // Repoint the presentation's slide relationship outside the package.
        parts[3].1 = presentation_relationships(target).into_bytes();
        let package = zip_parts(&parts);
        let path = directory.path().join("package.pptx");
        fs::write(&path, &package).unwrap();

        let error = import_pptx_file(&path)
            .err()
            .unwrap_or_else(|| panic!("target {target:?} was accepted"));
        assert!(
            matches!(error, PptxError::InvalidPackage { .. }),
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

    assert_eq!(fs::read(&decoy).unwrap(), slide_xml("").as_bytes());
    assert_eq!(directory_entries(directory.path()), before);
}

/// An external slide relationship is never fetched: it fails the import instead
/// of reaching the network or the filesystem.
#[test]
fn an_external_slide_relationship_is_never_fetched() {
    let rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId2" Type="{SLIDE_RELATIONSHIP}" Target="https://example.invalid/slide.xml" TargetMode="External"/></Relationships>"#
    );
    let mut parts = base_parts(&slide_xml(""), None);
    parts[3].1 = rels.into_bytes();
    let package = zip_parts(&parts);

    match import(&package).unwrap_err() {
        PptxError::InvalidPackage { reason, .. } => {
            assert!(reason.contains("outside the package"), "{reason}");
        }
        other => panic!("expected an external-target rejection, got {other:?}"),
    }
}

/// An external image relationship is recorded as external and never opened.
#[test]
fn an_external_image_relationship_is_recorded_but_not_opened() {
    let rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId5" Type="{IMAGE_RELATIONSHIP}" Target="https://example.invalid/picture.png" TargetMode="External"/></Relationships>"#
    );
    let shape = r#"<p:pic><p:nvPicPr><p:cNvPr id="2" name="Picture"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId5"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr/></p:pic>"#;
    let package = zip_parts(&base_parts(&slide_xml(shape), Some(&rels)));

    let imported = import(&package).unwrap();
    assert!(
        imported
            .preserved_parts()
            .iter()
            .all(|part| !part.part().starts_with("http")),
        "an external target became a preserved part"
    );
}

// ---------------------------------------------------------------------------
// XML entities and depth
// ---------------------------------------------------------------------------

#[test]
fn doctype_and_entity_declarations_are_rejected() {
    let doctype = r#"<!DOCTYPE p:sld [<!ENTITY bomb "AAAAAAAAAAAAAAAA">]>"#;
    let slide = format!("{doctype}{}", slide_xml(""));

    let error = import(&minimal_package(&slide)).unwrap_err();
    assert!(
        matches!(error, PptxError::InvalidPackage { .. }),
        "{error:?}"
    );
    assert!(error.to_string().contains("DOCTYPE"), "{error}");

    // The presentation part is checked the same way.
    let mut parts = base_parts(&slide_xml(""), None);
    parts[2].1 = format!("{doctype}{}", presentation_xml()).into_bytes();
    let error = import(&zip_parts(&parts)).unwrap_err();
    assert!(
        matches!(error, PptxError::InvalidPackage { .. }),
        "{error:?}"
    );
    assert!(error.to_string().contains("DOCTYPE"), "{error}");
}

#[test]
fn undeclared_entities_are_rejected_instead_of_expanded() {
    let shape = r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Shape"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>&bomb;</a:t></a:r></a:p></p:txBody></p:sp>"#;
    let error = import(&minimal_package(&slide_xml(shape))).unwrap_err();
    assert!(matches!(error, PptxError::InvalidXml { .. }), "{error:?}");
}

#[test]
fn a_deeply_nested_part_is_rejected() {
    let mut body = String::new();
    for _ in 0..300 {
        body.push_str("<p:grpSp>");
    }
    for _ in 0..300 {
        body.push_str("</p:grpSp>");
    }
    let error = import(&minimal_package(&slide_xml(&body))).unwrap_err();
    assert!(
        matches!(error, PptxError::InvalidPackage { .. }),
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
    let mut paragraph = String::from("<a:p");
    for index in 0..5000 {
        paragraph.push_str(&format!(r#" a:attr{index}="1""#));
    }
    paragraph.push_str("/>");
    let shape = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Shape"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{paragraph}</p:txBody></p:sp>"#
    );
    let error = import(&minimal_package(&slide_xml(&shape))).unwrap_err();
    assert!(
        matches!(error, PptxError::InvalidPackage { .. }),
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
fn the_slide_cap_is_enforced_at_the_boundary() {
    // About 200 KB of real slide XML, stored, so a declared size of 64 MiB keeps a
    // plausible compression ratio and reaches the part cap.
    let slide = slide_xml(&shapes_with_text(700));
    let mut parts = base_parts(&slide, None);
    parts.push(("ppt/media/padding.bin".to_owned(), vec![0_u8; 128 * 1024]));
    let mut package = zip_parts_with(&parts, |_| CompressionMethod::Stored);

    // Exactly at the cap: accepted.
    patch_declared_uncompressed_size(&mut package, "ppt/slides/slide1.xml", 64 * 1024 * 1024);
    let imported = import(&package).expect("a part declaring exactly its cap must be accepted");
    assert_eq!(imported.presentation().slides().len(), 1);

    // One byte over the cap.
    patch_declared_uncompressed_size(&mut package, "ppt/slides/slide1.xml", 64 * 1024 * 1024 + 1);
    match import(&package).unwrap_err() {
        PptxError::InvalidPackage { part, reason } => {
            assert_eq!(part, "ppt/slides/slide1.xml");
            assert!(
                reason.contains("exceeds the 67108864-byte limit"),
                "{reason}"
            );
        }
        other => panic!("expected a size rejection, got {other:?}"),
    }
}

#[test]
fn the_presentation_cap_is_enforced() {
    let mut parts = base_parts(&slide_xml(""), None);
    // About 40 KB of presentation XML (a padding comment the parser skips),
    // stored, so the declared size reaches the cap without tripping the ratio
    // guard.
    let padding = "w".repeat(40 * 1024);
    parts[2].1 = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentation xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><!--{padding}--><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000" type="screen16x9"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#
    )
    .into_bytes();
    parts.push(("ppt/media/padding.bin".to_owned(), vec![0_u8; 128 * 1024]));
    let mut package = zip_parts_with(&parts, |_| CompressionMethod::Stored);
    patch_declared_uncompressed_size(&mut package, "ppt/presentation.xml", 16 * 1024 * 1024 + 1);

    match import(&package).unwrap_err() {
        PptxError::InvalidPackage { part, reason } => {
            assert_eq!(part, "ppt/presentation.xml");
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
    let valid = minimal_package(&slide_xml(""));

    for package in [Vec::new(), vec![b'P'], b"not a zip".to_vec()] {
        assert!(
            matches!(import(&package), Err(PptxError::InvalidZip(_))),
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
    let offset = central_header_offset(&flipped, "ppt/presentation.xml");
    flipped[offset] ^= 0xFF;
    assert!(matches!(import(&flipped), Err(PptxError::InvalidZip(_))));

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
        .write_all(root_relationships("ppt/presentation.xml").as_bytes())
        .unwrap();
    archive.start_file("ppt/presentation.xml", options).unwrap();
    archive.write_all(presentation_xml().as_bytes()).unwrap();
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
    patch_declared_compressed_size(&mut lying, "ppt/presentation.xml", 4);
    assert!(import(&lying).is_err(), "a lying compressed size passed");

    // A package that only contains directory entries.
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for name in ["ppt/", "ppt/slides/", "_rels/"] {
        archive
            .add_directory(name, SimpleFileOptions::default())
            .unwrap();
    }
    let directories_only = archive.finish().unwrap().into_inner();
    assert!(import(&directories_only).is_err());
}

#[test]
fn an_encrypted_entry_is_rejected_cleanly() {
    let mut package = minimal_package(&slide_xml(""));
    // Bit 0 of the general-purpose flags marks an encrypted entry.
    patch_flags(&mut package, "ppt/slides/slide1.xml", 1);

    let error = import(&package).unwrap_err();
    assert!(
        matches!(
            error,
            PptxError::InvalidZip(_)
                | PptxError::InvalidPackage { .. }
                | PptxError::InvalidXml { .. }
        ),
        "{error:?}"
    );
}

/// A ZIP inside the package is opaque bytes: it is never opened, and the
/// snapshot keeps it byte-identically.
#[test]
fn a_nested_zip_is_treated_as_opaque_bytes() {
    let nested = minimal_package(&slide_xml(""));
    let mut parts = base_parts(&slide_xml(""), None);
    parts.push(("ppt/embeddings/object1.zip".to_owned(), nested.clone()));
    let package = zip_parts(&parts);

    let imported = import(&package).unwrap();
    assert_eq!(imported.presentation().slides().len(), 1);
    let mut archive = ZipArchive::new(Cursor::new(imported.package().to_vec())).unwrap();
    let mut entry = archive.by_name("ppt/embeddings/object1.zip").unwrap();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
    assert_eq!(bytes, nested, "the nested package bytes changed");
}

#[test]
fn malicious_imports_create_and_leave_no_files() {
    let directory = tempfile::tempdir().unwrap();
    let mut hostile = vec![
        minimal_package(&slide_xml("")),
        Vec::new(),
        b"PK\x03\x04broken".to_vec(),
    ];
    let mut bomb = minimal_package(&slide_xml(""));
    patch_declared_uncompressed_size(&mut bomb, "ppt/slides/slide1.xml", 64 * 1024 * 1024 + 1);
    hostile.push(bomb);

    for (index, package) in hostile.iter().enumerate() {
        let path = directory.path().join(format!("hostile{index}.pptx"));
        fs::write(&path, package).unwrap();
        let before = fs::read(&path).unwrap();
        let _ = import_pptx_file(&path);
        assert_eq!(fs::read(&path).unwrap(), before, "the input was modified");
    }
    assert_eq!(
        directory_entries(directory.path()),
        (0..hostile.len())
            .map(|index| format!("hostile{index}.pptx"))
            .collect::<Vec<_>>()
    );
}
