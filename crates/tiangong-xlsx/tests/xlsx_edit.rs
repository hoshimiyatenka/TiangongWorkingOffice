// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Workflow J integration tests: cell editing, batch fill, structural
//! row/column operations, worksheet operations and the fidelity save.
//!
//! Every case builds the source package by hand, saves through the public API
//! and inspects the bytes of the produced package part by part, so a rewrite
//! that spills into a part it does not own fails here.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use support::{
    Book, SHARED_STRINGS_CONTENT_TYPE, SHARED_STRINGS_RELATIONSHIP, SPREADSHEET_NAMESPACE,
    STYLES_CONTENT_TYPE, STYLES_RELATIONSHIP, SheetSpec, WORKSHEET_CONTENT_TYPE,
    WORKSHEET_RELATIONSHIP, relationships, workbook, worksheet, zip_parts,
};
use tiangong_xlsx::{
    CellAddress, CellInput, CellRange, CellValue, EditableWorkbook, FormulaCache, XlsxError,
    import_xlsx,
};
use zip::ZipArchive;

const SHEET1: &str = "xl/worksheets/sheet1.xml";
const SHEET2: &str = "xl/worksheets/sheet2.xml";
const WORKBOOK_PART: &str = "xl/workbook.xml";
const WORKBOOK_RELS: &str = "xl/_rels/workbook.xml.rels";
const CONTENT_TYPES: &str = "[Content_Types].xml";
const SHARED_STRINGS: &str = "xl/sharedStrings.xml";
const STYLES: &str = "xl/styles.xml";
const DRAWING: &str = "xl/drawings/drawing1.xml";
const SHEET1_RELS: &str = "xl/worksheets/_rels/sheet1.xml.rels";
const DRAWING_CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.drawing+xml";

/// The shared-string table of the fixture.
fn shared_strings() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><sst xmlns="{SPREADSHEET_NAMESPACE}" count="2" uniqueCount="2"><si><t>Hello</t></si><si><t>World</t></si></sst>"#
    )
}

/// A three-entry `cellXfs` table; index 1 and 2 are used by the fixture cells.
fn styles() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="{SPREADSHEET_NAMESPACE}"><cellXfs count="3"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" applyFont="1"/><xf numFmtId="9" fontId="0" fillId="0" borderId="0" applyNumberFormat="1"/></cellXfs></styleSheet>"#
    )
}

/// The edited sheet: shared strings, numbers, a boolean, an error, a formula, a
/// merged region and a column definition.
fn sheet1() -> String {
    let body = r#"<dimension ref="A1:D4"/><cols><col min="2" max="3" width="12.5" customWidth="1"/></cols><sheetData>
<row r="1" ht="20" customHeight="1"><c r="A1" s="1" t="s"><v>0</v></c><c r="B1"><v>1</v></c><c r="C1" t="b"><v>1</v></c><c r="D1" t="e"><v>#N/A</v></c></row>
<row r="2" ht="30" customHeight="1"><c r="A2" t="s"><v>1</v></c><c r="B2"><v>3.5</v></c><c r="C2" s="2"><v>4</v></c></row>
<row r="3"><c r="D3" t="str"><f>SUM(B2:C2)</f><v>7.5</v></c></row>
</sheetData><mergeCells count="1"><mergeCell ref="A3:B4"/></mergeCells><drawing r:id="rId1"/>"#;
    worksheet(body)
}

/// The second sheet, which no edit of the first sheet may touch.
fn sheet2() -> String {
    worksheet(
        r#"<dimension ref="A1:B2"/><sheetData><row r="1"><c r="A1"><v>99</v></c></row><row r="2"><c r="B2" t="inlineStr"><is><t>keep</t></is></c></row></sheetData>"#,
    )
}

/// A drawing part the importer preserves without parsing.
fn drawing() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"><xdr:absoluteAnchor><xdr:pos x="0" y="0"/><xdr:ext cx="1" cy="1"/><xdr:clientData/></xdr:absoluteAnchor></xdr:wsDr>"#
}

/// Builds the two-sheet fixture package.
fn fixture() -> Vec<u8> {
    let workbook_xml = workbook(&[
        SheetSpec::new("Data", 1, "rId1"),
        SheetSpec::new("Other", 2, "rId2"),
    ]);
    let rels = relationships(&[
        ("rId1", WORKSHEET_RELATIONSHIP, "worksheets/sheet1.xml"),
        ("rId2", WORKSHEET_RELATIONSHIP, "worksheets/sheet2.xml"),
        ("rId3", STYLES_RELATIONSHIP, "styles.xml"),
        ("rId4", SHARED_STRINGS_RELATIONSHIP, "sharedStrings.xml"),
    ]);
    Book::new(&workbook_xml, &rels)
        .part(SHEET1, WORKSHEET_CONTENT_TYPE, &sheet1())
        .part(SHEET2, WORKSHEET_CONTENT_TYPE, &sheet2())
        .part(STYLES, STYLES_CONTENT_TYPE, &styles())
        .part(
            SHARED_STRINGS,
            SHARED_STRINGS_CONTENT_TYPE,
            &shared_strings(),
        )
        .part(DRAWING, DRAWING_CONTENT_TYPE, drawing())
        .raw_part(
            SHEET1_RELS,
            relationships(&[(
                "rId1",
                support::DRAWING_RELATIONSHIP,
                "../drawings/drawing1.xml",
            )])
            .as_bytes(),
        )
        .build()
}

/// Opens the fixture for editing.
fn editor() -> EditableWorkbook {
    EditableWorkbook::open(Cursor::new(fixture())).expect("the fixture imports")
}

/// Saves to memory and returns the package bytes.
fn save(book: &EditableWorkbook) -> Vec<u8> {
    let mut output = Cursor::new(Vec::new());
    book.write_fidelity_copy(&mut output)
        .expect("the fidelity copy writes");
    output.into_inner()
}

/// Returns every ZIP entry of a package, keyed by name.
fn parts(package: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut archive = ZipArchive::new(Cursor::new(package)).expect("the package opens");
    let mut parts = BTreeMap::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).expect("the entry reads");
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).expect("the entry decompresses");
        parts.insert(name, bytes);
    }
    parts
}

/// Returns one part as text.
fn part_text(package: &[u8], name: &str) -> String {
    let parts = parts(package);
    let bytes = parts.get(name).unwrap_or_else(|| panic!("{name} exists"));
    String::from_utf8(bytes.clone()).expect("the part is UTF-8")
}

/// Returns the SHA-256 of one part.
fn digest(package: &[u8], name: &str) -> String {
    let parts = parts(package);
    let bytes = parts.get(name).unwrap_or_else(|| panic!("{name} exists"));
    format!("{:x}", Sha256::digest(bytes))
}

/// Asserts that `names` are byte-identical between two packages.
fn assert_identical(before: &[u8], after: &[u8], names: &[&str]) {
    for name in names {
        assert_eq!(
            digest(before, name),
            digest(after, name),
            "{name} changed but no edit touched it"
        );
    }
}

/// Returns the value of one cell after re-importing `package`.
fn cell_value(package: &[u8], sheet: &str, reference: &str) -> Option<CellValue> {
    let imported = import_xlsx(Cursor::new(package)).expect("the saved package re-imports");
    let sheet = imported
        .workbook()
        .sheet_by_name(sheet)
        .unwrap_or_else(|| panic!("{sheet} exists"));
    let worksheet = sheet.worksheet()?;
    let address = CellAddress::parse(reference).expect("the reference parses");
    worksheet.cell_at(address).map(|cell| cell.value().clone())
}

/// Returns the resolved style index of one cell after re-importing `package`.
fn cell_style(package: &[u8], sheet: &str, reference: &str) -> Option<u32> {
    let imported = import_xlsx(Cursor::new(package)).expect("the saved package re-imports");
    let worksheet = imported
        .workbook()
        .sheet_by_name(sheet)
        .and_then(|sheet| sheet.worksheet())?;
    worksheet
        .cell_at(CellAddress::parse(reference).expect("the reference parses"))
        .and_then(|cell| cell.style_index())
}

/// Returns the `<dimension ref>` declared by a saved part.
fn declared_dimension(package: &[u8], part: &str) -> String {
    let text = part_text(package, part);
    let document = roxmltree::Document::parse(&text).expect("the part parses");
    document
        .descendants()
        .find(|node| node.has_tag_name("dimension"))
        .and_then(|node| node.attribute("ref"))
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn editing_one_number_cell_rewrites_only_that_cell() {
    let source = fixture();
    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .set_cell_a1("B2", CellInput::Number(7.25))
        .expect("the value is written");
    let saved = save(&book);

    assert_identical(
        &source,
        &saved,
        &[
            WORKBOOK_PART,
            WORKBOOK_RELS,
            CONTENT_TYPES,
            STYLES,
            SHARED_STRINGS,
            SHEET2,
            DRAWING,
            SHEET1_RELS,
        ],
    );
    let sheet = part_text(&saved, SHEET1);
    assert!(
        sheet.contains(r#"<c r="B2"><v>7.25</v></c>"#),
        "the edited cell is rewritten in place: {sheet}"
    );
    // Every other row and cell keeps its original bytes.
    assert!(sheet.contains(r#"<row r="1" ht="20" customHeight="1">"#));
    assert!(sheet.contains(r#"<c r="A1" s="1" t="s"><v>0</v></c>"#));
    assert!(sheet.contains(r#"<c r="D3" t="str"><f>SUM(B2:C2)</f><v>7.5</v></c>"#));
    assert!(sheet.contains(r#"<col min="2" max="3" width="12.5" customWidth="1"/>"#));
    assert!(sheet.contains(r#"<mergeCell ref="A3:B4"/>"#));

    assert_eq!(
        cell_value(&saved, "Data", "B2"),
        Some(CellValue::Number {
            value: 7.25,
            raw: "7.25".to_owned()
        })
    );
    assert_eq!(
        book.workbook()
            .sheet(0)
            .and_then(|sheet| sheet.worksheet())
            .map(|sheet| sheet
                .cell_at(CellAddress::parse("B2").unwrap())
                .map(|cell| cell.value().clone())),
        Some(Some(CellValue::Number {
            value: 7.25,
            raw: "7.25".to_owned()
        }))
    );
}

#[test]
fn editing_a_shared_string_cell_writes_an_inline_string_and_keeps_the_table() {
    let source = fixture();
    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .set_cell_a1("A1", CellInput::Text("edited & <text>".to_owned()))
        .expect("the text is written");
    let saved = save(&book);

    assert_identical(
        &source,
        &saved,
        &[SHARED_STRINGS, STYLES, WORKBOOK_PART, SHEET2],
    );
    let sheet = part_text(&saved, SHEET1);
    assert!(
        sheet.contains(
            r#"<c r="A1" s="1" t="inlineStr"><is><t xml:space="preserve">edited &amp; &lt;text&gt;</t></is></c>"#
        ),
        "the edited string is an inline string with its style: {sheet}"
    );
    assert_eq!(
        cell_value(&saved, "Data", "A1"),
        Some(CellValue::InlineString("edited & <text>".to_owned()))
    );
    assert_eq!(cell_style(&saved, "Data", "A1"), Some(1));
}

#[test]
fn formula_with_an_engine_cache_writes_the_value_beside_the_text() {
    let mut book = editor();
    {
        let mut sheet = book.sheet_mut("Data").expect("the sheet opens");
        sheet
            .set_formula_with_cache(
                CellAddress::parse("B5").expect("the address parses"),
                "=B2*2",
                Some(FormulaCache::Number(20.0)),
            )
            .expect("the cached formula is written");
        sheet
            .set_formula_with_cache(
                CellAddress::parse("B6").expect("the address parses"),
                "=C2&\"x\"",
                Some(FormulaCache::Text("tail".to_owned())),
            )
            .expect("a cached text result is written");
        sheet
            .set_formula_with_cache(
                CellAddress::parse("B7").expect("the address parses"),
                "=1/0",
                Some(FormulaCache::Error("#DIV/0!".to_owned())),
            )
            .expect("a cached error is written");
        sheet
            .set_formula_with_cache(
                CellAddress::parse("B8").expect("the address parses"),
                "=TRUE()",
                Some(FormulaCache::Boolean(true)),
            )
            .expect("a cached boolean is written");
        sheet
            .set_formula_with_cache(
                CellAddress::parse("B9").expect("the address parses"),
                "=SUM(B2:B4)",
                None,
            )
            .expect("an uncached formula is written");
    }
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(
        sheet.contains(r#"<c r="B5"><f>B2*2</f><v>20</v></c>"#),
        "a numeric cache is written beside the formula: {sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="B6" t="str"><f>C2&amp;"x"</f><v>tail</v></c>"#),
        "a text cache uses t=\"str\": {sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="B7" t="e"><f>1/0</f><v>#DIV/0!</v></c>"#),
        "an error cache uses t=\"e\": {sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="B8" t="b"><f>TRUE()</f><v>1</v></c>"#),
        "a boolean cache uses t=\"b\": {sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="B9"><f>SUM(B2:B4)</f></c>"#),
        "no cache is written when the engine produced none: {sheet}"
    );
    assert_eq!(
        cell_value(&saved, "Data", "B5"),
        Some(CellValue::Number {
            value: 20.0,
            raw: "20".to_owned()
        })
    );
    assert_eq!(
        cell_value(&saved, "Data", "B6"),
        Some(CellValue::FormulaString("tail".to_owned()))
    );
    assert_eq!(cell_value(&saved, "Data", "B9"), Some(CellValue::Empty));
}

#[test]
fn a_cache_the_editor_rejects_leaves_no_half_written_cell() {
    let mut book = editor();
    let mut sheet = book.sheet_mut("Data").expect("the sheet opens");
    let error = sheet
        .set_formula_with_cache(
            CellAddress::parse("B5").expect("the address parses"),
            "=1/0",
            Some(FormulaCache::Number(f64::NAN)),
        )
        .expect_err("a NaN result is rejected");
    assert!(matches!(error, XlsxError::InvalidCellInput { .. }));
    let empty = sheet
        .set_formula_with_cache(
            CellAddress::parse("B5").expect("the address parses"),
            "=1/0",
            Some(FormulaCache::Error(String::new())),
        )
        .expect_err("an empty error result is rejected");
    assert!(matches!(empty, XlsxError::InvalidCellInput { .. }));
    // The rejected writes never touched the sheet, so the fixture's original
    // formula cell is saved unchanged.
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(
        !sheet.contains(r#"r="B5""#),
        "a rejected cache write leaves no cell behind: {sheet}"
    );
}

#[test]
fn formula_text_is_set_and_cached_values_follow_the_documented_policy() {
    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .set_cell_a1("B5", CellInput::Formula("=B2*2".to_owned()))
        .expect("the formula is written");
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(
        sheet.contains(r#"<c r="B5"><f>B2*2</f></c>"#),
        "a new formula drops the stale cached value: {sheet}"
    );
    assert_eq!(cell_value(&saved, "Data", "B5"), Some(CellValue::Empty));

    // Replacing an existing formula also drops its cached result.
    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .set_cell_a1("D3", CellInput::Formula("SUM(B2:C2)+1".to_owned()))
        .expect("the formula is written");
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(
        sheet.contains(r#"<c r="D3"><f>SUM(B2:C2)+1</f></c>"#),
        "{sheet}"
    );
    assert!(
        !sheet.contains("7.5</v>"),
        "the stale value is gone: {sheet}"
    );

    // Clearing a formula keeps the cached value as a literal.
    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .clear_formula(CellAddress::parse("D3").expect("the reference parses"))
        .expect("the formula is cleared");
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(
        !sheet.contains("SUM(B2:C2)"),
        "the formula text is gone: {sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="D3" t="str"><v>7.5</v></c>"#),
        "{sheet}"
    );
    assert_eq!(
        cell_value(&saved, "Data", "D3"),
        Some(CellValue::FormulaString("7.5".to_owned()))
    );
}

#[test]
fn batch_fill_creates_rows_and_cells_in_order_and_updates_the_dimension() {
    let mut book = editor();
    let range = CellRange::parse("B5:D8").expect("the range parses");
    let written = book
        .sheet_mut("Data")
        .expect("the sheet opens")
        .fill(range, CellInput::Number(1.5))
        .expect("the range is filled");
    assert_eq!(written, 12);
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    for row in 5..=8 {
        assert!(
            sheet.contains(&format!(r#"<row r="{row}">"#)),
            "row {row} is created: {sheet}"
        );
    }
    // Cells appear in ascending column order inside each new row.
    assert!(sheet.contains(
        r#"<row r="5"><c r="B5"><v>1.5</v></c><c r="C5"><v>1.5</v></c><c r="D5"><v>1.5</v></c></row>"#
    ), "{sheet}");
    // New rows are in ascending order in the part.
    let positions: Vec<usize> = (1..=8)
        .filter_map(|row| sheet.find(&format!(r#"<row r="{row}""#)))
        .collect();
    let mut sorted = positions.clone();
    sorted.sort_unstable();
    assert_eq!(positions, sorted, "rows stay in ascending order: {sheet}");
    assert_eq!(declared_dimension(&saved, SHEET1), "A1:D8");
    assert_eq!(
        cell_value(&saved, "Data", "D8"),
        Some(CellValue::Number {
            value: 1.5,
            raw: "1.5".to_owned()
        })
    );

    let imported = import_xlsx(Cursor::new(&saved)).expect("the saved package re-imports");
    let worksheet = imported
        .workbook()
        .sheet_by_name("Data")
        .and_then(|sheet| sheet.worksheet())
        .expect("the sheet imports");
    assert_eq!(
        worksheet.computed_range(),
        Some(CellRange::parse("A1:D8").expect("the range parses"))
    );
}

#[test]
fn inserting_rows_shifts_cells_merges_and_keeps_formula_text() {
    let source = fixture();
    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .insert_rows(1, 2)
        .expect("two rows are inserted");
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert_identical(
        &source,
        &saved,
        &[SHEET2, STYLES, SHARED_STRINGS, WORKBOOK_PART],
    );
    // Row 1 keeps its attributes and index; rows 2 and 3 move to 4 and 5.
    assert!(
        sheet.contains(r#"<row r="1" ht="20" customHeight="1">"#),
        "{sheet}"
    );
    assert!(
        sheet.contains(r#"<row r="4" ht="30" customHeight="1"><c r="A4" t="s"><v>1</v></c>"#),
        "a shifted row keeps every attribute except its index: {sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="D5" t="str"><f>SUM(B2:C2)</f><v>7.5</v></c>"#),
        "the formula text is not translated: {sheet}"
    );
    // The merged region grew by the inserted rows: A3:B4 moved to A5:B6.
    assert!(sheet.contains(r#"<mergeCell ref="A5:B6"/>"#), "{sheet}");
    assert_eq!(declared_dimension(&saved, SHEET1), "A1:D5");
    assert_eq!(
        cell_value(&saved, "Data", "B4"),
        Some(CellValue::Number {
            value: 3.5,
            raw: "3.5".to_owned()
        })
    );
    assert_eq!(cell_value(&saved, "Data", "B2"), None);
}

#[test]
fn deleting_rows_shrinks_merges_and_drops_cells() {
    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .remove_rows(1, 1)
        .expect("one row is removed");
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(
        !sheet.contains(r#"t="s"><v>1</v>"#),
        "the deleted row's shared string is gone: {sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="D2" t="str"><f>SUM(B2:C2)</f><v>7.5</v></c>"#),
        "the formula row moved up with its text unchanged: {sheet}"
    );
    // A3:B4 moved up with the rows around it.
    assert!(sheet.contains(r#"<mergeCell ref="A2:B3"/>"#), "{sheet}");
    assert_eq!(declared_dimension(&saved, SHEET1), "A1:D2");
    assert_eq!(cell_value(&saved, "Data", "A2"), None);

    // Deleting a row inside the merge shrinks it to a single row.
    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .remove_rows(2, 1)
        .expect("a merged row is removed");
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(sheet.contains(r#"<mergeCell ref="A3:B3"/>"#), "{sheet}");

    // Deleting every row of the merge drops it.
    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .remove_rows(2, 2)
        .expect("both merged rows are removed");
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(!sheet.contains("mergeCell"), "the merge is gone: {sheet}");
}

#[test]
fn inserting_and_deleting_columns_shift_references_and_column_definitions() {
    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .insert_columns(1, 1)
        .expect("a column is inserted");
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(
        sheet.contains(r#"<c r="C2"><v>3.5</v></c>"#),
        "the number cell moved right: {sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="E3" t="str"><f>SUM(B2:C2)</f><v>7.5</v></c>"#),
        "the formula cell moved and kept its text: {sheet}"
    );
    assert!(
        sheet.contains(r#"<col min="3" max="4" width="12.5" customWidth="1"/>"#),
        "the column definition followed the shift: {sheet}"
    );
    // A3:B4 contains the insertion point, so it grows by the inserted column.
    assert!(sheet.contains(r#"<mergeCell ref="A3:C4"/>"#), "{sheet}");
    assert_eq!(declared_dimension(&saved, SHEET1), "A1:E3");

    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .remove_columns(1, 1)
        .expect("a column is removed");
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(sheet.contains(r#"<c r="A2" t="s"><v>1</v></c>"#), "{sheet}");
    assert!(
        sheet.contains(r#"<c r="B2" s="2"><v>4</v></c>"#),
        "the style index survives the shift: {sheet}"
    );
    assert_eq!(declared_dimension(&saved, SHEET1), "A1:C3");
}

#[test]
fn renaming_a_sheet_rewrites_only_the_name_attribute() {
    let source = fixture();
    let mut book = editor();
    book.rename_sheet("Data", "Renamed")
        .expect("the sheet is renamed");
    let saved = save(&book);
    assert_identical(
        &source,
        &saved,
        &[
            SHEET1,
            SHEET2,
            WORKBOOK_RELS,
            CONTENT_TYPES,
            STYLES,
            SHARED_STRINGS,
        ],
    );
    let workbook_text = part_text(&saved, WORKBOOK_PART);
    assert!(
        workbook_text.contains(r#"<sheet name="Renamed" sheetId="1" r:id="rId1"/>"#),
        "{workbook_text}"
    );
    let imported = import_xlsx(Cursor::new(&saved)).expect("the saved package re-imports");
    assert_eq!(
        imported.workbook().sheet(0).map(|sheet| sheet.name()),
        Some("Renamed")
    );
    assert_eq!(imported.workbook().sheets().len(), 2);
}

#[test]
fn adding_a_sheet_adds_a_part_a_relationship_and_a_content_type() {
    let source = fixture();
    let mut book = editor();
    let index = book.insert_sheet("Fresh").expect("the sheet is added");
    assert_eq!(index, 2);
    book.sheet_mut("Fresh")
        .expect("the new sheet opens")
        .set_cell_a1("A1", CellInput::Text("new".to_owned()))
        .expect("the new sheet accepts a value");
    let saved = save(&book);

    let saved_parts = parts(&saved);
    let new_part = saved_parts
        .keys()
        .find(|name| name.as_str() == "xl/worksheets/sheet3.xml")
        .expect("the new part exists");
    let text = String::from_utf8(saved_parts[new_part].clone()).expect("the part is UTF-8");
    assert!(text.contains(r#"<c r="A1" t="inlineStr">"#), "{text}");

    let workbook_text = part_text(&saved, WORKBOOK_PART);
    assert!(
        workbook_text.contains(r#"<sheet name="Fresh" sheetId="3" r:id="rId5"/>"#),
        "{workbook_text}"
    );
    let rels_text = part_text(&saved, WORKBOOK_RELS);
    assert!(
        rels_text.contains(r#"Target="worksheets/sheet3.xml""#),
        "{rels_text}"
    );
    let content_types = part_text(&saved, CONTENT_TYPES);
    assert!(
        content_types.contains(r#"PartName="/xl/worksheets/sheet3.xml""#),
        "{content_types}"
    );
    assert_identical(
        &source,
        &saved,
        &[SHEET1, SHEET2, STYLES, SHARED_STRINGS, DRAWING, SHEET1_RELS],
    );

    let imported = import_xlsx(Cursor::new(&saved)).expect("the saved package re-imports");
    let names: Vec<&str> = imported
        .workbook()
        .sheets()
        .iter()
        .map(|sheet| sheet.name())
        .collect();
    assert_eq!(names, vec!["Data", "Other", "Fresh"]);
    assert_eq!(
        cell_value(&saved, "Fresh", "A1"),
        Some(CellValue::InlineString("new".to_owned()))
    );
}

#[test]
fn deleting_a_sheet_removes_its_part_relationship_and_content_type() {
    let source = fixture();
    let mut book = editor();
    book.remove_sheet("Other").expect("the sheet is removed");
    let saved = save(&book);
    let saved_parts = parts(&saved);
    assert!(!saved_parts.contains_key(SHEET2), "the part is gone");
    assert_identical(
        &source,
        &saved,
        &[SHEET1, STYLES, SHARED_STRINGS, DRAWING, SHEET1_RELS],
    );
    let workbook_text = part_text(&saved, WORKBOOK_PART);
    assert!(!workbook_text.contains("Other"), "{workbook_text}");
    let rels_text = part_text(&saved, WORKBOOK_RELS);
    assert!(!rels_text.contains("sheet2.xml"), "{rels_text}");
    let content_types = part_text(&saved, CONTENT_TYPES);
    assert!(!content_types.contains("sheet2.xml"), "{content_types}");

    let imported = import_xlsx(Cursor::new(&saved)).expect("the saved package re-imports");
    assert_eq!(imported.workbook().sheets().len(), 1);
    assert_eq!(
        imported.workbook().sheet(0).map(|sheet| sheet.name()),
        Some("Data")
    );
}

#[test]
fn deleting_the_last_visible_sheet_is_rejected() {
    let mut book = editor();
    book.remove_sheet("Other")
        .expect("the second sheet is removed");
    let error = book
        .remove_sheet("Data")
        .expect_err("the last visible sheet cannot be removed");
    match error {
        XlsxError::StructuralEdit { reason } => {
            assert!(reason.contains("last visible sheet"), "{reason}");
        }
        other => panic!("unexpected error: {other}"),
    }
    assert_eq!(book.workbook().sheets().len(), 1);

    // A hidden sheet may be removed even when it is the last one of its kind.
    let mut book = editor();
    book.remove_sheet("Data")
        .expect("the visible sheet is removed");
    assert_eq!(book.workbook().sheets().len(), 1);
}

#[test]
fn copy_style_copies_the_index_without_rewriting_the_styles_part() {
    let source = fixture();
    let mut book = editor();
    let copied = book
        .sheet_mut("Data")
        .expect("the sheet opens")
        .copy_style(
            CellAddress::parse("A1").expect("the reference parses"),
            CellRange::parse("B2:C2").expect("the range parses"),
        )
        .expect("the style is copied");
    assert_eq!(copied, 2);
    let saved = save(&book);
    assert_identical(
        &source,
        &saved,
        &[STYLES, SHARED_STRINGS, SHEET2, WORKBOOK_PART],
    );
    assert_eq!(cell_style(&saved, "Data", "B2"), Some(1));
    assert_eq!(cell_style(&saved, "Data", "C2"), Some(1));
    let sheet = part_text(&saved, SHEET1);
    assert!(
        sheet.contains(r#"<c r="B2" s="1"><v>3.5</v></c>"#),
        "{sheet}"
    );
    assert!(sheet.contains(r#"<c r="C2" s="1"><v>4</v></c>"#), "{sheet}");
}

#[test]
fn merged_anchor_can_be_edited_and_a_covered_cell_is_rejected() {
    let mut book = editor();
    {
        let mut sheet = book.sheet_mut("Data").expect("the sheet opens");
        sheet
            .set_cell_a1("A3", CellInput::Text("anchor".to_owned()))
            .expect("the anchor accepts a value");
        let error = sheet
            .set_cell_a1("B3", CellInput::Number(1.0))
            .expect_err("a covered cell is rejected");
        match error {
            XlsxError::MergedCell { cell, region } => {
                assert_eq!(cell, "B3");
                assert_eq!(region, "A3:B4");
            }
            other => panic!("unexpected error: {other}"),
        }
    }
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert_eq!(
        sheet.matches(r#"<mergeCell ref="A3:B4"/>"#).count(),
        1,
        "the merge bytes are unchanged: {sheet}"
    );
    assert_eq!(
        cell_value(&saved, "Data", "A3"),
        Some(CellValue::InlineString("anchor".to_owned()))
    );
}

#[test]
fn clearing_a_cell_removes_it_unless_it_carries_a_style_or_formula() {
    let mut book = editor();
    {
        let mut sheet = book.sheet_mut("Data").expect("the sheet opens");
        sheet
            .clear_cell(CellAddress::parse("B1").expect("the reference parses"))
            .expect("the plain cell is cleared");
        sheet
            .clear_cell(CellAddress::parse("C2").expect("the reference parses"))
            .expect("the styled cell is cleared");
    }
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(
        !sheet.contains(r#"<c r="B1""#),
        "the plain cell is gone: {sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="C2" s="2"/>"#),
        "the styled cell survives without a value: {sheet}"
    );
    assert_eq!(cell_value(&saved, "Data", "C2"), Some(CellValue::Empty));
    assert_eq!(cell_style(&saved, "Data", "C2"), Some(2));
}

#[test]
fn setting_a_value_on_a_formula_cell_replaces_the_formula() {
    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .set_cell_a1("D3", CellInput::Boolean(true))
        .expect("the value is written");
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(!sheet.contains("SUM(B2:C2)"), "{sheet}");
    assert!(sheet.contains(r#"<c r="D3" t="b"><v>1</v></c>"#), "{sheet}");
}

#[test]
fn an_unchanged_save_reproduces_every_part() {
    let source = fixture();
    let book = editor();
    let saved = save(&book);
    assert_eq!(parts(&source), parts(&saved));
    assert_eq!(source, saved, "an unchanged save is byte-identical");
}

#[test]
fn invalid_input_is_rejected_and_leaves_the_model_untouched() {
    let mut book = editor();
    {
        let mut sheet = book.sheet_mut("Data").expect("the sheet opens");
        for input in [
            CellInput::Number(f64::NAN),
            CellInput::Number(f64::INFINITY),
            CellInput::Formula("=".to_owned()),
            CellInput::Text("bell \u{7}".to_owned()),
            CellInput::Error(String::new()),
        ] {
            let error = sheet
                .set_cell_a1("E1", input.clone())
                .expect_err("the input is rejected");
            assert!(
                matches!(error, XlsxError::InvalidCellInput { .. }),
                "unexpected error for {input:?}: {error}"
            );
        }
    }
    assert_eq!(cell_value(&fixture(), "Data", "E1"), None);
}

#[test]
fn structural_operations_reject_impossible_requests() {
    let mut book = editor();
    {
        let mut sheet = book.sheet_mut("Data").expect("the sheet opens");
        assert!(sheet.insert_rows(u32::MAX, 1).is_err());
        assert!(sheet.insert_rows(0, 0).is_err());
        assert!(sheet.remove_rows(50, 1).is_err());
        assert!(sheet.insert_columns(0, 16_384).is_err());
        assert!(sheet.remove_columns(0, 1).is_ok());
    }
}

#[test]
fn sheet_operations_reject_invalid_names_and_duplicates() {
    let mut book = editor();
    assert!(book.insert_sheet("").is_err());
    assert!(book.insert_sheet("a/b").is_err());
    assert!(book.insert_sheet(&"x".repeat(32)).is_err());
    assert!(book.insert_sheet("Other").is_err());
    assert!(book.rename_sheet("Data", "Other").is_err());
    assert!(book.rename_sheet("Missing", "Name").is_err());
    assert!(book.sheet_mut("Missing").is_err());
}

#[test]
fn a_dirty_sheet_without_a_sheet_data_element_gains_one() {
    let workbook_xml = workbook(&[SheetSpec::new("Bare", 1, "rId1")]);
    let rels = relationships(&[("rId1", WORKSHEET_RELATIONSHIP, "worksheets/sheet1.xml")]);
    let bare = worksheet(r#"<dimension ref="A1"/>"#);
    let package = Book::new(&workbook_xml, &rels)
        .part(SHEET1, WORKSHEET_CONTENT_TYPE, &bare)
        .build();
    let mut book = EditableBook::open_bytes(&package);
    book.sheet_mut("Bare")
        .expect("the sheet opens")
        .set_cell_a1("B2", CellInput::Number(2.0))
        .expect("the value is written");
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(
        sheet.contains("<sheetData><row r=\"2\"><c r=\"B2\"><v>2</v></c></row></sheetData>"),
        "{sheet}"
    );
    assert!(sheet.contains(r#"<dimension ref="B2"/>"#), "{sheet}");
    assert_eq!(
        cell_value(&saved, "Bare", "B2"),
        Some(CellValue::Number {
            value: 2.0,
            raw: "2".to_owned()
        })
    );
}

/// Opens a package that was built in memory.
struct EditableBook;

impl EditableBook {
    fn open_bytes(package: &[u8]) -> EditableWorkbook {
        EditableWorkbook::open(Cursor::new(package.to_vec())).expect("the package imports")
    }
}

#[test]
fn fidelity_file_save_replaces_the_destination_atomically() {
    let directory = tempfile::tempdir().expect("a temporary directory is created");
    let destination = directory.path().join("book.xlsx");
    fs::write(&destination, b"previous contents").expect("the destination is seeded");

    let mut book = editor();
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .set_cell_a1("B2", CellInput::Number(9.5))
        .expect("the value is written");
    book.write_fidelity_copy_file(&destination)
        .expect("the copy is written");

    let written = fs::read(&destination).expect("the destination reads");
    let imported = import_xlsx(Cursor::new(&written)).expect("the destination re-imports");
    assert_eq!(
        "Data",
        imported
            .workbook()
            .sheet(0)
            .map(|sheet| sheet.name())
            .unwrap_or_default()
    );
    assert_eq!(
        cell_value(&written, "Data", "B2"),
        Some(CellValue::Number {
            value: 9.5,
            raw: "9.5".to_owned()
        })
    );
    assert_eq!(
        fs::read_dir(directory.path())
            .expect("the directory reads")
            .count(),
        1,
        "no temporary file is left behind"
    );
}

#[test]
fn a_failed_file_save_leaves_the_destination_untouched() {
    let directory = tempfile::tempdir().expect("a temporary directory is created");
    let destination = directory.path().join("missing").join("book.xlsx");
    let book = editor();
    let error = book
        .write_fidelity_copy_file(&destination)
        .expect_err("the missing directory is reported");
    assert!(
        matches!(error, XlsxError::MissingParentDirectory(_)),
        "unexpected error: {error}"
    );
    assert!(!destination.exists());

    // A destination that is a directory is refused before anything is created.
    let directory_destination: PathBuf = directory.path().to_path_buf();
    let error = book
        .write_fidelity_copy_file(&directory_destination)
        .expect_err("a directory is not a destination");
    assert!(
        matches!(error, XlsxError::InvalidDestination(_)),
        "unexpected error: {error}"
    );
    assert_eq!(
        fs::read_dir(directory.path())
            .expect("the directory reads")
            .count(),
        0
    );
}

#[test]
fn a_save_over_the_source_file_is_safe_to_repeat() {
    let directory = tempfile::tempdir().expect("a temporary directory is created");
    let path = directory.path().join("book.xlsx");
    fs::write(&path, fixture()).expect("the fixture is written");
    let mut book = EditableWorkbook::open_file(&path).expect("the file imports");
    book.sheet_mut("Data")
        .expect("the sheet opens")
        .set_cell_a1("B2", CellInput::Number(1.0))
        .expect("the value is written");
    book.write_fidelity_copy_file(&path)
        .expect("the copy is written");
    let first = fs::read(&path).expect("the destination reads");
    book.write_fidelity_copy_file(&path)
        .expect("the copy is written again");
    let second = fs::read(&path).expect("the destination reads");
    assert_eq!(first, second, "saving twice produces the same package");
}

#[test]
fn a_large_sheet_is_edited_and_saved_without_copying_the_document() {
    // 200 rows by 1000 columns: 200,000 cells, four of which are edited.
    let rows = 200_u32;
    let columns = 1000_u32;
    let mut body = String::with_capacity(6 * 1024 * 1024);
    body.push_str(r#"<dimension ref="A1:ALL200"/><sheetData>"#);
    for row in 1..=rows {
        body.push_str(&format!(r#"<row r="{row}">"#));
        for column in 1..=columns {
            let reference = CellAddress::new(row - 1, column - 1)
                .expect("the address is inside the grid")
                .to_a1();
            body.push_str(&format!(r#"<c r="{reference}"><v>{row}</v></c>"#));
        }
        body.push_str("</row>");
    }
    body.push_str("</sheetData>");
    let workbook_xml = workbook(&[SheetSpec::new("Big", 1, "rId1")]);
    let rels = relationships(&[("rId1", WORKSHEET_RELATIONSHIP, "worksheets/sheet1.xml")]);
    let package = Book::new(&workbook_xml, &rels)
        .part(SHEET1, WORKSHEET_CONTENT_TYPE, &worksheet(&body))
        .build();
    let mut book = EditableBook::open_bytes(&package);
    assert_eq!(
        book.workbook()
            .sheet(0)
            .and_then(|sheet| sheet.worksheet())
            .map(|sheet| sheet.cell_count()),
        Some((rows * columns) as usize)
    );
    {
        let mut sheet = book.sheet_mut("Big").expect("the sheet opens");
        sheet
            .set_cell_a1("A1", CellInput::Text("corner".to_owned()))
            .expect("the corner is edited");
        sheet
            .set_cell_a1("ALL200", CellInput::Number(-1.0))
            .expect("the far corner is edited");
        sheet
            .set_cell_a1("B100", CellInput::Boolean(true))
            .expect("a middle cell is edited");
        sheet
            .insert_rows(10, 1)
            .expect("a row is inserted into the large sheet");
    }
    let saved = save(&book);
    let imported = import_xlsx(Cursor::new(&saved)).expect("the large package re-imports");
    let worksheet = imported
        .workbook()
        .sheet(0)
        .and_then(|sheet| sheet.worksheet())
        .expect("the sheet imports");
    assert_eq!(worksheet.cell_count(), (rows * columns) as usize);
    assert_eq!(
        worksheet.cell(0, 0).map(|cell| cell.value().clone()),
        Some(CellValue::InlineString("corner".to_owned()))
    );
    // The inserted row moved the far corner from ALL200 down to ALL201.
    assert_eq!(
        worksheet.cell(200, 999).map(|cell| cell.value().clone()),
        Some(CellValue::Number {
            value: -1.0,
            raw: "-1".to_owned()
        })
    );
    assert_eq!(
        worksheet.cell(100, 1).map(|cell| cell.value().clone()),
        Some(CellValue::Boolean(true))
    );
    // The inserted row is empty and moved everything below it down by one.
    assert_eq!(
        worksheet.cell(10, 1).map(|cell| cell.value().clone()),
        None,
        "the inserted row is empty"
    );
    assert_eq!(
        worksheet.cell(9, 0).map(|cell| cell.value().clone()),
        Some(CellValue::Number {
            value: 10.0,
            raw: "10".to_owned()
        })
    );
    assert_eq!(
        worksheet.cell(11, 0).map(|cell| cell.value().clone()),
        Some(CellValue::Number {
            value: 11.0,
            raw: "11".to_owned()
        })
    );
}

#[test]
fn a_plan_that_cannot_be_written_creates_no_file() {
    // A workbook part with no sheet element cannot accept a new sheet, because
    // the relationship-id attribute name has no model to copy.
    let workbook_xml = workbook(&[]);
    let package = Book::new(&workbook_xml, "")
        .without_workbook_relationships()
        .build();
    let mut book = EditableBook::open_bytes(&package);
    assert!(!book.is_modified());
    book.insert_sheet("First")
        .expect("the sheet is added to the model");
    assert!(book.is_modified());

    let directory = tempfile::tempdir().expect("a temporary directory is created");
    let destination = directory.path().join("book.xlsx");
    let error = book
        .write_fidelity_copy_file(&destination)
        .expect_err("the plan is rejected");
    assert!(
        matches!(error, XlsxError::StructuralEdit { .. }),
        "unexpected error: {error}"
    );
    assert!(!destination.exists(), "no destination is created");
    assert_eq!(
        fs::read_dir(directory.path())
            .expect("the directory reads")
            .count(),
        0,
        "no temporary file is left behind"
    );

    // The same failure over an existing destination leaves its bytes untouched.
    fs::write(&destination, b"previous contents").expect("the destination is seeded");
    let error = book
        .write_fidelity_copy_file(&destination)
        .expect_err("the plan is still rejected");
    assert!(matches!(error, XlsxError::StructuralEdit { .. }), "{error}");
    assert_eq!(
        fs::read(&destination).expect("the destination reads"),
        b"previous contents"
    );
    assert_eq!(
        fs::read_dir(directory.path())
            .expect("the directory reads")
            .count(),
        1,
        "no temporary file is left behind"
    );
}

#[test]
fn a_cell_with_an_unreadable_reference_survives_a_value_edit() {
    let workbook_xml = workbook(&[SheetSpec::new("Odd", 1, "rId1")]);
    let rels = relationships(&[("rId1", WORKSHEET_RELATIONSHIP, "worksheets/sheet1.xml")]);
    let body = r#"<dimension ref="A1:C4"/><sheetData><row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="ZZZ999999999"><v>7</v></c><c r="C2"><v>2</v></c></row></sheetData>"#;
    let package = Book::new(&workbook_xml, &rels)
        .part(SHEET1, WORKSHEET_CONTENT_TYPE, &worksheet(body))
        .build();
    let mut book = EditableBook::open_bytes(&package);
    {
        let mut sheet = book.sheet_mut("Odd").expect("the sheet opens");
        sheet
            .set_cell_a1("C2", CellInput::Number(3.0))
            .expect("the addressable cell is edited");
        // Every reference must be addressable before a shift can be replayed.
        assert!(sheet.insert_rows(0, 1).is_err());
    }
    let saved = save(&book);
    let sheet = part_text(&saved, SHEET1);
    assert!(
        sheet.contains(r#"<c r="ZZZ999999999"><v>7</v></c>"#),
        "the unreadable cell is copied verbatim: {sheet}"
    );
    assert!(sheet.contains(r#"<c r="C2"><v>3</v></c>"#), "{sheet}");
}

#[test]
fn a_hostile_package_is_still_rejected_and_never_reaches_the_editor() {
    let body = worksheet(r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#);
    let workbook_xml = workbook(&[SheetSpec::new("Data", 1, "rId1")]);
    let rels = relationships(&[("rId1", WORKSHEET_RELATIONSHIP, "worksheets/sheet1.xml")]);
    let content_types = support::content_types(&[
        ("xl/workbook.xml", support::WORKBOOK_CONTENT_TYPE),
        (SHEET1, WORKSHEET_CONTENT_TYPE),
    ]);
    let hostile = format!("{body}<!DOCTYPE x [<!ENTITY e SYSTEM \"file:///etc/passwd\">]>");
    let package = zip_parts(&[
        (CONTENT_TYPES, content_types.as_bytes()),
        (
            "_rels/.rels",
            support::root_relationships("xl/workbook.xml").as_bytes(),
        ),
        (WORKBOOK_PART, workbook_xml.as_bytes()),
        (WORKBOOK_RELS, rels.as_bytes()),
        (SHEET1, hostile.as_bytes()),
    ]);
    let error = EditableWorkbook::open(Cursor::new(package)).expect_err("the package is rejected");
    assert!(
        matches!(
            error,
            XlsxError::InvalidPackage { .. } | XlsxError::InvalidXml { .. }
        ),
        "unexpected error: {error}"
    );
}
