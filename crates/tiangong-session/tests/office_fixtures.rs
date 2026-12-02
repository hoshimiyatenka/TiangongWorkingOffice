//! Workflow A5: the checked-in Office fixture registry.
//!
//! The registry is `tests/office-fixtures/manifest.tsv`. These tests fail when
//! a listed file is missing or changed, when a package is dropped into the
//! directory without a row, when a part is not well-formed XML, when the
//! detected format disagrees with the registry, or when a save-and-reopen trip
//! changes the document text.
//!
//! They are a registry check, not an Office acceptance test. Reopening a file
//! in Word, WPS or PowerPoint cannot run here; see
//! `tests/office-fixtures/README.md` for what is missing and why.

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tiangong_docx::TextPosition;
use tiangong_session::{DocumentFormat, Session};
use unicode_segmentation::UnicodeSegmentation;
use zip::ZipArchive;

const MANIFEST: &str = include_str!("../../../tests/office-fixtures/manifest.tsv");

/// One registered package.
#[derive(Debug)]
struct Fixture {
    relative: PathBuf,
    format: DocumentFormat,
    origin: String,
    sha256: String,
}

impl Fixture {
    fn path(&self) -> PathBuf {
        fixtures_root().join(&self.relative)
    }
}

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("office-fixtures")
}

fn fixtures() -> Vec<Fixture> {
    let mut fixtures = Vec::new();
    for line in MANIFEST.trim_start_matches('\u{feff}').lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let columns = line.split('\t').collect::<Vec<_>>();
        assert_eq!(
            columns.len(),
            5,
            "a manifest row has five tab-separated columns: {line}"
        );
        let format = match columns[1] {
            "word" => DocumentFormat::Word,
            "spreadsheet" => DocumentFormat::Spreadsheet,
            "presentation" => DocumentFormat::Presentation,
            other => panic!("unknown format in the fixture registry: {other}"),
        };
        fixtures.push(Fixture {
            relative: PathBuf::from(columns[0]),
            format,
            origin: columns[2].to_owned(),
            sha256: columns[3].to_owned(),
        });
    }
    assert!(!fixtures.is_empty(), "the fixture registry is empty");
    let unique = fixtures
        .iter()
        .map(|fixture| fixture.relative.clone())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        unique.len(),
        fixtures.len(),
        "a fixture is registered twice"
    );
    fixtures
}

/// Recursively collects package files, following the registry's extensions.
fn collect_packages(directory: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_packages(&path, found);
        } else if matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("docx" | "xlsx" | "pptx")
        ) {
            found.push(path);
        }
    }
}

fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Returns the package part that carries the document body for `format`.
fn main_part(format: DocumentFormat) -> &'static str {
    match format {
        DocumentFormat::Word => "word/document.xml",
        DocumentFormat::Spreadsheet => "xl/workbook.xml",
        DocumentFormat::Presentation => "ppt/presentation.xml",
        _ => panic!("the registry has no main part for an unknown format"),
    }
}

/// Returns the model text of a word session, paragraphs joined by newlines.
fn word_text(session: &Session) -> String {
    let document = session
        .as_word()
        .expect("the session is a word session")
        .document();
    document
        .paragraphs()
        .iter()
        .map(|paragraph| {
            paragraph
                .runs()
                .iter()
                .map(tiangong_docx::TextRun::text)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn every_registered_fixture_exists_and_matches_its_hash() {
    for fixture in fixtures() {
        let path = fixture.path();
        let bytes = fs::read(&path).unwrap_or_else(|error| {
            panic!("{} is registered but unreadable: {error}", path.display())
        });
        assert_eq!(
            hex_digest(&bytes),
            fixture.sha256,
            "{} changed since it was registered (origin: {}); record the change in README.md instead of editing the digest",
            path.display(),
            fixture.origin
        );
    }
}

#[test]
fn a_package_dropped_into_the_directory_must_be_registered() {
    let registered = fixtures()
        .iter()
        .map(Fixture::path)
        .collect::<BTreeSet<_>>();
    let mut found = Vec::new();
    collect_packages(&fixtures_root(), &mut found);
    for path in found {
        assert!(
            registered.contains(&path),
            "{} is a package in the fixture directory but has no manifest row",
            path.display()
        );
    }
}

#[test]
fn every_registered_fixture_is_a_well_formed_package() {
    for fixture in fixtures() {
        let path = fixture.path();
        let file = fs::File::open(&path).expect("the fixture opens");
        let mut archive = ZipArchive::new(file)
            .unwrap_or_else(|error| panic!("{} is not a ZIP package: {error}", path.display()));
        let mut names = Vec::new();
        for index in 0..archive.len() {
            let entry = archive.by_index(index).expect("the entry is readable");
            names.push(
                entry
                    .name()
                    .expect("the entry name is readable")
                    .to_string(),
            );
        }
        for required in [
            "[Content_Types].xml",
            "_rels/.rels",
            main_part(fixture.format),
        ] {
            assert!(
                names.iter().any(|name| name == required),
                "{} has no {required}",
                path.display()
            );
        }
        for name in &names {
            if !(name.ends_with(".xml") || name.ends_with(".rels")) {
                continue;
            }
            let mut text = String::new();
            archive
                .by_name(name)
                .expect("the entry is readable")
                .read_to_string(&mut text)
                .unwrap_or_else(|error| {
                    panic!("{name} in {} is not UTF-8: {error}", path.display())
                });
            let text = text.trim_start_matches('\u{feff}');
            roxmltree::Document::parse(text).unwrap_or_else(|error| {
                panic!(
                    "{name} in {} is not well-formed XML: {error}",
                    path.display()
                )
            });
        }
    }
}

#[test]
fn the_detected_format_matches_the_registry() {
    for fixture in fixtures() {
        let session = Session::open(fixture.path()).expect("the fixture opens");
        assert_eq!(
            session.format(),
            fixture.format,
            "{} is registered as {:?}",
            fixture.path().display(),
            fixture.format
        );
    }
}

#[test]
fn saving_a_fixture_unchanged_reopens_with_the_same_text() {
    for fixture in fixtures() {
        let mut session = Session::open(fixture.path()).expect("the fixture opens");
        let original = word_text(&session);
        let directory = TempDir::new().expect("a temporary directory is created");
        let destination = directory.path().join(
            fixture
                .relative
                .file_name()
                .expect("the fixture has a name"),
        );
        session
            .save_as(&destination)
            .expect("the fidelity save succeeds");

        let reopened = Session::open(&destination).expect("the saved package reopens");
        assert_eq!(reopened.format(), fixture.format);
        assert_eq!(
            word_text(&reopened),
            original,
            "{} changed its text across an unchanged save",
            fixture.path().display()
        );
    }
}

#[test]
fn a_word_fixture_survives_an_edit_and_save_round_trip() {
    for fixture in fixtures() {
        if fixture.format != DocumentFormat::Word {
            continue;
        }
        let mut session = Session::open(fixture.path()).expect("the fixture opens");
        let mut editor = session
            .word_editor()
            .expect("the session is a word session");
        let title = editor
            .document()
            .paragraphs()
            .first()
            .map(|paragraph| {
                paragraph
                    .runs()
                    .iter()
                    .map(tiangong_docx::TextRun::text)
                    .collect::<String>()
            })
            .expect("the fixture has at least one paragraph");
        let end = title.graphemes(true).count();
        let marker = "【A5 编辑】";
        editor
            .insert(TextPosition::new(0, end), marker)
            .expect("the caret sits at the end of the first paragraph");
        assert!(
            session.commit_word_editor(editor),
            "the edit changes the document"
        );

        let directory = TempDir::new().expect("a temporary directory is created");
        let destination = directory.path().join(
            fixture
                .relative
                .file_name()
                .expect("the fixture has a name"),
        );
        session
            .save_as(&destination)
            .expect("the fidelity save succeeds");

        let reopened = Session::open(&destination).expect("the saved package reopens");
        let text = word_text(&reopened);
        assert!(
            text.contains(marker),
            "{} lost the inserted text",
            fixture.path().display()
        );
        assert_eq!(
            text,
            word_text(&session),
            "the save changed something besides the edit"
        );
    }
}
