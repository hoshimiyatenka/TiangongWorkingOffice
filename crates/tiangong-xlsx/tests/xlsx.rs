// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Deterministic synthetic-package tests for the read-only XLSX importer.

mod support;

use std::io::Cursor;

use support::{
    Book, CHART_RELATIONSHIP, CHARTSHEET_CONTENT_TYPE, CHARTSHEET_RELATIONSHIP,
    DRAWING_RELATIONSHIP, IMAGE_RELATIONSHIP, MACRO_WORKBOOK_CONTENT_TYPE,
    SHARED_STRINGS_CONTENT_TYPE, SHARED_STRINGS_RELATIONSHIP, SPREADSHEET_NAMESPACE,
    STYLES_CONTENT_TYPE, STYLES_RELATIONSHIP, SheetSpec, WORKBOOK_CONTENT_TYPE,
    WORKSHEET_CONTENT_TYPE, WORKSHEET_RELATIONSHIP, content_types, relationships,
    relationships_part_name, relationships_with_modes, root_relationships, workbook, worksheet,
    zip_parts,
};
use tiangong_xlsx::{
    CellAddress, CellRange, CellValue, FormulaKind, ImportedXlsx, PaneState, PreservedPartKind,
    SheetKind, SheetRelationshipKind, SheetVisibility, XlsxError, import_xlsx, import_xlsx_file,
};

/// Imports a built package.
fn import(package: &[u8]) -> ImportedXlsx {
    import_xlsx(Cursor::new(package)).expect("the synthetic package imports")
}

/// A package with one worksheet named `Data` in `xl/worksheets/sheet1.xml`.
fn single_sheet_book(sheet_xml: &str) -> Book {
    let workbook_xml = workbook(&[SheetSpec::new("Data", 1, "rId1")]);
    let rels = relationships(&[(
        // worksheet part
        "rId1",
        WORKSHEET_RELATIONSHIP,
        "worksheets/sheet1.xml",
    )]);
    Book::new(&workbook_xml, &rels).part(
        "xl/worksheets/sheet1.xml",
        WORKSHEET_CONTENT_TYPE,
        sheet_xml,
    )
}

/// Entity references in cell text resolve to their characters.
///
/// quick-xml 0.41 reports each reference as its own `Event::GeneralRef`, so the
/// importer has to stitch the surrounding text around it. Both the predefined
/// spelling and a character reference are covered.
#[test]
fn entity_references_in_cell_text_resolve() {
    let rows = r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>a&amp;b&lt;c&gt;</t></is></c><c r="B1" t="inlineStr"><is><t>&#65;&#x42;</t></is></c></row></sheetData>"#;
    let sheet_xml = worksheet(&format!(r#"<dimension ref="A1:B1"/>{rows}"#));
    let imported = import(&single_sheet_book(&sheet_xml).build());
    let worksheet = imported.workbook().sheet(0).unwrap().worksheet().unwrap();

    assert_eq!(
        worksheet.cell(0, 0).unwrap().value(),
        &CellValue::InlineString("a&b<c>".to_owned())
    );
    assert_eq!(
        worksheet.cell(0, 1).unwrap().value(),
        &CellValue::InlineString("AB".to_owned())
    );
}

/// An undeclared entity stays an error rather than being dropped.
#[test]
fn an_unknown_reference_in_a_cell_is_rejected() {
    let rows = r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>a&unknown;b</t></is></c></row></sheetData>"#;
    let sheet_xml = worksheet(&format!(r#"<dimension ref="A1"/>{rows}"#));
    let error = import_xlsx(Cursor::new(single_sheet_book(&sheet_xml).build())).unwrap_err();
    assert!(matches!(error, XlsxError::InvalidXml { .. }), "{error:?}");
    assert!(error.to_string().contains("unrecognized entity"), "{error}");
}

#[test]
fn minimal_workbook_decodes_cell_types_gaps_and_out_of_order_rows() {
    let rows = r#"<sheetData>
        <row r="4"><c r="D4" t="str"><f>CONCAT(B2,"!")</f><v>computed</v></c></row>
        <row r="2"><c r="B2"><v>3.5</v></c><c r="C2" t="b"><v>1</v></c><c r="D2" t="e"><v>#DIV/0!</v></c></row>
        <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="b"><v>0</v></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>inline 文本</t></is></c><c r="C3" t="s"><v>1</v></c></row>
    </sheetData>"#;
    let sheet_xml = worksheet(&format!(r#"<dimension ref="A1:D4"/>{rows}"#));
    let shared_strings = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><sst xmlns="{SPREADSHEET_NAMESPACE}" count="2" uniqueCount="2"><si><t>Hello</t></si><si><t>World</t></si></sst>"#
    );
    let workbook_xml = workbook(&[SheetSpec::new("Data", 1, "rId1")]);
    let rels = relationships(&[
        ("rId1", WORKSHEET_RELATIONSHIP, "worksheets/sheet1.xml"),
        ("rId2", SHARED_STRINGS_RELATIONSHIP, "sharedStrings.xml"),
    ]);
    let package = Book::new(&workbook_xml, &rels)
        .part(
            "xl/worksheets/sheet1.xml",
            WORKSHEET_CONTENT_TYPE,
            &sheet_xml,
        )
        .part(
            "xl/sharedStrings.xml",
            SHARED_STRINGS_CONTENT_TYPE,
            &shared_strings,
        )
        .build();
    let imported = import(&package);
    let sheet = imported.workbook().sheet(0).unwrap();
    assert_eq!(sheet.name(), "Data");
    assert_eq!(sheet.sheet_id(), 1);
    let worksheet = sheet.worksheet().unwrap();

    assert_eq!(
        worksheet.dimension(),
        Some(CellRange::parse("A1:D4").unwrap())
    );
    assert_eq!(
        worksheet.computed_range(),
        Some(CellRange::parse("A1:D4").unwrap())
    );
    assert_eq!(worksheet.cell_count(), 8);
    // Gaps are not materialised.
    assert!(worksheet.cell(3, 0).is_none());
    assert!(worksheet.cell(0, 2).is_none());

    assert_eq!(
        worksheet.cell(0, 0).unwrap().value(),
        &CellValue::SharedString {
            index: 0,
            text: "Hello".to_owned()
        }
    );
    assert_eq!(
        worksheet.cell(0, 1).unwrap().value(),
        &CellValue::Boolean(false)
    );
    assert_eq!(
        worksheet.cell(1, 1).unwrap().value(),
        &CellValue::Number {
            value: 3.5,
            raw: "3.5".to_owned()
        }
    );
    assert_eq!(
        worksheet.cell(1, 2).unwrap().value(),
        &CellValue::Boolean(true)
    );
    assert_eq!(
        worksheet.cell(1, 3).unwrap().value(),
        &CellValue::Error("#DIV/0!".to_owned())
    );
    assert_eq!(
        worksheet.cell(2, 0).unwrap().value(),
        &CellValue::InlineString("inline 文本".to_owned())
    );
    assert_eq!(
        worksheet.cell(2, 2).unwrap().value(),
        &CellValue::SharedString {
            index: 1,
            text: "World".to_owned()
        }
    );
    let computed = worksheet.cell(3, 3).unwrap();
    assert_eq!(
        computed.value(),
        &CellValue::FormulaString("computed".to_owned())
    );
    assert_eq!(computed.formula().unwrap().text(), r#"CONCAT(B2,"!")"#);
    assert_eq!(computed.formula().unwrap().kind(), FormulaKind::Normal);
    assert_eq!(computed.address().to_a1(), "D4");

    // Row-major iteration is the spreadsheet order, not the file order.
    let addresses: Vec<String> = worksheet
        .cells()
        .map(|cell| cell.address().to_a1())
        .collect();
    assert_eq!(addresses, ["A1", "B1", "B2", "C2", "D2", "A3", "C3", "D4"]);
    assert!(imported.warnings().is_empty(), "{:?}", imported.warnings());
}

#[test]
fn sheets_keep_order_visibility_and_kind() {
    let workbook_xml = workbook(&[
        SheetSpec::new("Main", 7, "rId1"),
        SheetSpec {
            name: "Secret",
            id: 3,
            state: Some("hidden"),
            relationship_id: "rId2",
        },
        SheetSpec {
            name: "Deep",
            id: 9,
            state: Some("veryHidden"),
            relationship_id: "rId3",
        },
        SheetSpec::new("Chart", 4, "rId4"),
    ]);
    let rels = relationships(&[
        ("rId1", WORKSHEET_RELATIONSHIP, "worksheets/sheet1.xml"),
        ("rId2", WORKSHEET_RELATIONSHIP, "worksheets/sheet2.xml"),
        ("rId3", WORKSHEET_RELATIONSHIP, "worksheets/sheet3.xml"),
        ("rId4", CHARTSHEET_RELATIONSHIP, "chartsheets/sheet1.xml"),
    ]);
    let empty_sheet = worksheet("<sheetData/>");
    let package = Book::new(&workbook_xml, &rels)
        .part(
            "xl/worksheets/sheet1.xml",
            WORKSHEET_CONTENT_TYPE,
            &empty_sheet,
        )
        .part(
            "xl/worksheets/sheet2.xml",
            WORKSHEET_CONTENT_TYPE,
            &empty_sheet,
        )
        .part(
            "xl/worksheets/sheet3.xml",
            WORKSHEET_CONTENT_TYPE,
            &empty_sheet,
        )
        .part(
            "xl/chartsheets/sheet1.xml",
            CHARTSHEET_CONTENT_TYPE,
            r#"<?xml version="1.0" encoding="UTF-8"?><chartsheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"/>"#,
        )
        .build();
    let imported = import(&package);
    let sheets = imported.workbook().sheets();
    assert_eq!(sheets.len(), 4);
    assert_eq!(
        sheets.iter().map(|sheet| sheet.name()).collect::<Vec<_>>(),
        ["Main", "Secret", "Deep", "Chart"]
    );
    assert_eq!(sheets[0].visibility(), SheetVisibility::Visible);
    assert_eq!(sheets[1].visibility(), SheetVisibility::Hidden);
    assert_eq!(sheets[2].visibility(), SheetVisibility::VeryHidden);
    assert_eq!(sheets[0].sheet_id(), 7);
    assert_eq!(sheets[1].sheet_id(), 3);
    assert_eq!(sheets[0].part_name(), "xl/worksheets/sheet1.xml");
    assert_eq!(sheets[3].part_name(), "xl/chartsheets/sheet1.xml");
    assert_eq!(*sheets[3].kind(), SheetKind::Chartsheet);
    assert!(sheets[3].worksheet().is_none());
    assert!(sheets[0].worksheet().is_some());
    assert_eq!(
        imported
            .workbook()
            .sheet_by_name("Deep")
            .unwrap()
            .sheet_id(),
        9
    );
    assert!(imported.workbook().sheet(4).is_none());
    assert!(
        imported
            .warnings()
            .iter()
            .any(|warning| warning.message().contains("chartsheet")),
        "{:?}",
        imported.warnings()
    );
}

#[test]
fn shared_string_rich_text_runs_are_concatenated() {
    let shared_strings = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><sst xmlns="{SPREADSHEET_NAMESPACE}">
            <si><r><rPr><b/></rPr><t>Bold</t></r><r><t xml:space="preserve"> and </t></r><r><t>plain</t></r><rPh><t>ignored</t></rPh></si>
            <si><t>simple</t></si>
        </sst>"#
    );
    let sheet_xml = worksheet(
        r#"<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row></sheetData>"#,
    );
    let package = single_sheet_book(&sheet_xml)
        .part(
            "xl/sharedStrings.xml",
            SHARED_STRINGS_CONTENT_TYPE,
            &shared_strings,
        )
        .build();
    let imported = import(&package);
    let worksheet = imported.workbook().sheet(0).unwrap().worksheet().unwrap();
    assert_eq!(
        worksheet.cell(0, 0).unwrap().value(),
        &CellValue::SharedString {
            index: 0,
            text: "Bold and plain".to_owned()
        }
    );
    assert_eq!(
        worksheet.cell(0, 1).unwrap().value(),
        &CellValue::SharedString {
            index: 1,
            text: "simple".to_owned()
        }
    );
    assert!(
        imported
            .warnings()
            .iter()
            .any(|warning| warning.message().contains("rich-text")),
        "{:?}",
        imported.warnings()
    );
}

#[test]
fn merged_cells_column_widths_row_heights_and_frozen_pane() {
    let sheet_xml = worksheet(
        r#"<dimension ref="A1:F10"/>
        <sheetViews><sheetView tabSelected="1" workbookViewId="0"><pane xSplit="1" ySplit="2" topLeftCell="B3" activePane="bottomRight" state="frozen"/></sheetView></sheetViews>
        <cols><col min="1" max="2" width="12.5" customWidth="1"/><col min="4" max="4" width="20"/></cols>
        <sheetData>
          <row r="1" ht="25" customHeight="1"><c r="A1" t="inlineStr"><is><t>anchor</t></is></c></row>
          <row r="2"/>
          <row r="3" hidden="1" outlineLevel="2"/>
        </sheetData>
        <mergeCells count="1"><mergeCell ref="A1:B2"/></mergeCells>"#,
    );
    let package = single_sheet_book(&sheet_xml).build();
    let imported = import(&package);
    let worksheet = imported.workbook().sheet(0).unwrap().worksheet().unwrap();

    assert_eq!(worksheet.merged_regions().len(), 1);
    let merged = worksheet.merged_regions()[0];
    assert_eq!(merged.to_a1(), "A1:B2");
    assert!(worksheet.is_merged(CellAddress::new(0, 0).unwrap()));
    assert!(worksheet.is_merged(CellAddress::new(1, 1).unwrap()));
    assert!(!worksheet.is_merged(CellAddress::new(0, 2).unwrap()));
    assert_eq!(
        worksheet
            .merge_containing(CellAddress::new(1, 0).unwrap())
            .unwrap()
            .to_a1(),
        "A1:B2"
    );

    assert_eq!(worksheet.column_width(0), Some(12.5));
    assert_eq!(worksheet.column_width(1), Some(12.5));
    assert_eq!(worksheet.column_width(2), None);
    assert_eq!(worksheet.column_width(3), Some(20.0));
    assert!(worksheet.column(0).unwrap().custom_width());
    assert!(!worksheet.column(3).unwrap().custom_width());
    assert_eq!(worksheet.columns().count(), 3);

    assert_eq!(worksheet.row_height(0), Some(25.0));
    assert!(worksheet.row(0).unwrap().custom_height());
    assert!(worksheet.row(2).unwrap().hidden());
    assert_eq!(worksheet.row(2).unwrap().outline_level(), 2);

    let pane = worksheet.frozen_pane().unwrap();
    assert_eq!(pane.frozen_columns(), 1);
    assert_eq!(pane.frozen_rows(), 2);
    assert_eq!(pane.top_left_cell(), Some(CellAddress::new(2, 1).unwrap()));
    assert_eq!(pane.state(), PaneState::Frozen);
    assert!(pane.is_frozen());
}

#[test]
fn formulas_are_captured_and_formula_only_cells_have_no_value() {
    let sheet_xml = worksheet(
        r#"<sheetData>
          <row r="1"><c r="A1"><f>SUM(B1:B3)</f></c></row>
          <row r="2"><c r="A2"><f>1+1</f><v>2</v></c></row>
          <row r="3"><c r="A3"><f t="shared" ref="A3:A4" si="0">B3*2</f><v>10</v></c></row>
          <row r="4"><c r="A4"><f t="shared" si="0"/></c></row>
        </sheetData>"#,
    );
    let imported = import(&single_sheet_book(&sheet_xml).build());
    let worksheet = imported.workbook().sheet(0).unwrap().worksheet().unwrap();

    let only_formula = worksheet.cell(0, 0).unwrap();
    assert_eq!(only_formula.value(), &CellValue::Empty);
    assert_eq!(only_formula.formula().unwrap().text(), "SUM(B1:B3)");
    assert_eq!(only_formula.formula().unwrap().kind(), FormulaKind::Normal);

    let value_formula = worksheet.cell(1, 0).unwrap();
    assert_eq!(
        value_formula.value(),
        &CellValue::Number {
            value: 2.0,
            raw: "2".to_owned()
        }
    );
    assert_eq!(value_formula.formula().unwrap().text(), "1+1");

    let master = worksheet.cell(2, 0).unwrap().formula().unwrap();
    assert_eq!(master.kind(), FormulaKind::Shared);
    assert_eq!(master.text(), "B3*2");
    assert_eq!(master.shared_index(), Some(0));
    assert_eq!(
        master.source_range(),
        Some(CellRange::parse("A3:A4").unwrap())
    );
    assert_eq!(master.master(), None);

    let child = worksheet.cell(3, 0).unwrap().formula().unwrap();
    assert_eq!(child.kind(), FormulaKind::Shared);
    assert_eq!(child.text(), "");
    assert_eq!(child.shared_index(), Some(0));
    assert_eq!(child.master(), Some(CellAddress::new(2, 0).unwrap()));
    assert!(
        imported
            .warnings()
            .iter()
            .any(|warning| warning.message().contains("shared-formula")),
        "{:?}",
        imported.warnings()
    );
}

#[test]
fn styles_expose_cell_formats_and_custom_number_formats() {
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="{SPREADSHEET_NAMESPACE}">
          <numFmts count="1"><numFmt numFmtId="164" formatCode="yyyy&quot;年&quot;m&quot;月&quot;d&quot;日&quot;"/></numFmts>
          <fonts count="3"><font/><font/><font/></fonts>
          <fills count="4"><fill/><fill/><fill/><fill/></fills>
          <borders count="2"><border/><border/></borders>
          <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
          <cellXfs count="2">
            <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
            <xf numFmtId="164" fontId="2" fillId="3" borderId="1" xfId="0" applyNumberFormat="1"><alignment horizontal="center" vertical="top" wrapText="1" textRotation="45"/></xf>
          </cellXfs>
        </styleSheet>"#
    );
    let sheet_xml = worksheet(
        r#"<cols><col min="3" max="3" style="1"/></cols><sheetData>
          <row r="1"><c r="A1" s="1"><v>45292</v></c><c r="C1"><v>7</v></c></row>
          <row r="2" s="1"><c r="A2"><v>1</v></c></row>
        </sheetData>"#,
    );
    let package = single_sheet_book(&sheet_xml)
        .part("xl/styles.xml", STYLES_CONTENT_TYPE, &styles)
        .build();
    let imported = import(&package);
    let workbook = imported.workbook();
    assert_eq!(workbook.styles().cell_formats().len(), 2);
    let format = workbook.styles().cell_format(1).unwrap();
    assert_eq!(format.num_fmt_id(), 164);
    assert_eq!(format.font_id(), 2);
    assert_eq!(format.fill_id(), 3);
    assert_eq!(format.border_id(), 1);
    assert_eq!(
        workbook.styles().custom_number_format(164),
        Some(r#"yyyy"年"m"月"d"日""#)
    );
    let alignment = format.alignment().unwrap();
    assert_eq!(alignment.horizontal(), Some("center"));
    assert_eq!(alignment.vertical(), Some("top"));
    assert_eq!(alignment.wrap_text(), Some(true));
    assert_eq!(alignment.text_rotation(), Some(45));

    let worksheet = workbook.sheet(0).unwrap().worksheet().unwrap();
    assert_eq!(worksheet.cell(0, 0).unwrap().style_index(), Some(1));
    assert!(
        matches!(
            worksheet.cell(0, 0).unwrap().value(),
            CellValue::Number { .. }
        ),
        "a date serial stays numeric; date detection is out of scope"
    );
    // Column style applies when the cell has none.
    assert_eq!(worksheet.cell(0, 2).unwrap().style_index(), Some(1));
    // Row style applies when the cell and column have none.
    assert_eq!(worksheet.cell(1, 0).unwrap().style_index(), Some(1));
    assert!(
        imported
            .warnings()
            .iter()
            .all(|warning| !warning.message().contains("style index")),
        "{:?}",
        imported.warnings()
    );
}

#[test]
fn drawings_charts_and_images_are_recorded_preserved_and_the_snapshot_is_kept() {
    let sheet_rels = relationships_with_modes(&[
        (
            "rId1",
            DRAWING_RELATIONSHIP,
            "../drawings/drawing1.xml",
            None,
        ),
        ("rId2", IMAGE_RELATIONSHIP, "../media/image1.png", None),
        (
            "rId3",
            "http://example.invalid/relationships/note",
            "https://example.invalid",
            Some("External"),
        ),
    ]);
    let drawing_rels = relationships(&[("rId1", CHART_RELATIONSHIP, "../charts/chart1.xml")]);
    let drawing = r#"<?xml version="1.0" encoding="UTF-8"?><xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"/>"#;
    let sheet_xml = worksheet(r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#);
    let package = single_sheet_book(&sheet_xml)
        .raw_part(
            &relationships_part_name("xl/worksheets/sheet1.xml"),
            sheet_rels.as_bytes(),
        )
        .raw_part("xl/drawings/drawing1.xml", drawing.as_bytes())
        .raw_part(
            &relationships_part_name("xl/drawings/drawing1.xml"),
            drawing_rels.as_bytes(),
        )
        .raw_part("xl/charts/chart1.xml", b"<chart/>")
        .raw_part("xl/media/image1.png", b"\x89PNG\r\n\x1a\n")
        .build();
    let imported = import(&package);
    assert_eq!(imported.package(), package.as_slice());

    let sheet = imported.workbook().sheet(0).unwrap();
    let relationships = sheet.relationships();
    assert_eq!(relationships.len(), 3);
    let drawing = relationships
        .iter()
        .find(|relationship| relationship.kind() == &SheetRelationshipKind::Drawing)
        .unwrap();
    assert_eq!(drawing.target(), "xl/drawings/drawing1.xml");
    assert_eq!(drawing.relationship_type(), DRAWING_RELATIONSHIP);
    let image = relationships
        .iter()
        .find(|relationship| relationship.kind() == &SheetRelationshipKind::Image)
        .unwrap();
    assert_eq!(image.target(), "xl/media/image1.png");
    let external = relationships.last().unwrap();
    assert_eq!(
        external.kind(),
        &SheetRelationshipKind::Other,
        "unknown relationship types are preserved as Other"
    );
    assert!(matches!(
        external.target_mode(),
        tiangong_xlsx::TargetMode::External
    ));

    let preserved = imported.preserved_parts();
    assert!(
        preserved
            .iter()
            .any(|part| part.part() == "xl/drawings/drawing1.xml"
                && part.kind() == PreservedPartKind::Drawing)
    );
    assert!(preserved.iter().any(
        |part| part.part() == "xl/charts/chart1.xml" && part.kind() == PreservedPartKind::Chart
    ));
    assert!(preserved.iter().any(
        |part| part.part() == "xl/media/image1.png" && part.kind() == PreservedPartKind::Image
    ));
    assert!(
        imported
            .warnings()
            .iter()
            .any(|warning| warning.message().contains("preserved")),
        "{:?}",
        imported.warnings()
    );
    // The chart part is not parsed: its deliberately invalid XML never reaches
    // an XML parser, which this successful import proves.
}

#[test]
fn macro_enabled_and_unsupported_parts_are_warned_but_imported() {
    let sheet_xml = worksheet(r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#);
    let package = single_sheet_book(&sheet_xml)
        .main_content_type(MACRO_WORKBOOK_CONTENT_TYPE)
        .raw_part("xl/vbaProject.bin", b"not really VBA")
        .raw_part("xl/externalLinks/externalLink1.xml", b"<externalLink/>")
        .raw_part("xl/pivotTables/pivotTable1.xml", b"<pivotTable/>")
        .raw_part("xl/pivotCache/pivotCacheDefinition1.xml", b"<pivotCache/>")
        .build();
    let imported = import(&package);
    let messages: Vec<&str> = imported
        .warnings()
        .iter()
        .map(|warning| warning.message())
        .collect();
    assert!(
        messages
            .iter()
            .any(|message| message.contains("macro-enabled")),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("VBA project")),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("external-link")),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("pivot-table")),
        "{messages:?}"
    );
    assert_eq!(
        imported
            .workbook()
            .sheet(0)
            .unwrap()
            .worksheet()
            .unwrap()
            .cell(0, 0)
            .unwrap()
            .value()
            .as_number(),
        Some(1.0)
    );
}

#[test]
fn malformed_packages_are_reported_with_specific_errors() {
    let not_a_zip = b"this is not a zip archive".to_vec();
    assert!(matches!(
        import_xlsx(Cursor::new(not_a_zip)).unwrap_err(),
        XlsxError::InvalidZip(_)
    ));

    let valid = single_sheet_book(&worksheet("<sheetData/>")).build();
    let truncated = valid[..valid.len() / 2].to_vec();
    assert!(
        matches!(
            import_xlsx(Cursor::new(truncated)).unwrap_err(),
            XlsxError::InvalidZip(_)
        ),
        "a truncated archive must fail as a ZIP error"
    );

    let workbook_xml = workbook(&[SheetSpec::new("Data", 1, "rId1")]);
    let root_without_workbook = relationships(&[("rId1", STYLES_RELATIONSHIP, "xl/styles.xml")]);
    let package = zip_parts(&[
        (
            "[Content_Types].xml",
            content_types(&[("xl/workbook.xml", WORKBOOK_CONTENT_TYPE)]).as_bytes(),
        ),
        ("_rels/.rels", root_without_workbook.as_bytes()),
        ("xl/workbook.xml", workbook_xml.as_bytes()),
    ]);
    assert!(matches!(
        import_xlsx(Cursor::new(package)).unwrap_err(),
        XlsxError::MissingMainDocumentRelationship
    ));

    let package = single_sheet_book(&worksheet("<sheetData/>"))
        .main_content_type(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
        )
        .build();
    assert!(matches!(
        import_xlsx(Cursor::new(package)).unwrap_err(),
        XlsxError::UnsupportedContentType(_)
    ));

    let rels = relationships(&[("rId1", WORKSHEET_RELATIONSHIP, "worksheets/sheet1.xml")]);
    let package = Book::new("<workbook><sheets>", &rels).build();
    assert!(matches!(
        import_xlsx(Cursor::new(package)).unwrap_err(),
        XlsxError::InvalidXml { .. }
    ));

    // The workbook relationships point at a worksheet part that is absent.
    let package = Book::new(&workbook_xml, &rels).build();
    match import_xlsx(Cursor::new(package)).unwrap_err() {
        XlsxError::MissingPart { part } => {
            assert_eq!(part, "xl/worksheets/sheet1.xml");
        }
        other => panic!("expected MissingPart, got {other}"),
    }

    // The workbook relationships part itself is missing.
    let package = Book::new(&workbook_xml, &rels)
        .without_workbook_relationships()
        .build();
    match import_xlsx(Cursor::new(package)).unwrap_err() {
        XlsxError::MissingPart { part } => {
            assert_eq!(part, "xl/_rels/workbook.xml.rels");
        }
        other => panic!("expected MissingPart, got {other}"),
    }

    // No content-types declaration at all.
    let package = zip_parts(&[
        (
            "_rels/.rels",
            root_relationships("xl/workbook.xml").as_bytes(),
        ),
        ("xl/workbook.xml", workbook_xml.as_bytes()),
    ]);
    match import_xlsx(Cursor::new(package)).unwrap_err() {
        XlsxError::MissingPart { part } => assert_eq!(part, "[Content_Types].xml"),
        other => panic!("expected MissingPart, got {other}"),
    }

    // A part over the 1 MiB content-types cap fails before parsing.
    let padding = "x".repeat(1024 * 1024 + 64);
    let oversized_content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><!--{padding}--></Types>"#
    );
    let package = zip_parts(&[
        ("[Content_Types].xml", oversized_content_types.as_bytes()),
        (
            "_rels/.rels",
            root_relationships("xl/workbook.xml").as_bytes(),
        ),
        ("xl/workbook.xml", workbook_xml.as_bytes()),
    ]);
    match import_xlsx(Cursor::new(package)).unwrap_err() {
        XlsxError::InvalidPackage { part, reason } => {
            assert_eq!(part, "[Content_Types].xml");
            assert!(reason.contains("limit"), "{reason}");
        }
        other => panic!("expected InvalidPackage, got {other}"),
    }
}

#[test]
fn malformed_cell_and_range_references_are_skipped_with_warnings() {
    let sheet_xml = worksheet(
        r#"<dimension ref="A1:B2:C3"/>
        <sheetData><row r="1">
          <c r="A0"><v>1</v></c>
          <c r="A1:B2"><v>2</v></c>
          <c r="AAAA1"><v>3</v></c>
          <c r="B1"><v>4</v></c>
          <c><v>5</v></c>
        </row></sheetData>
        <mergeCells><mergeCell ref="broken"/></mergeCells>"#,
    );
    let imported = import(&single_sheet_book(&sheet_xml).build());
    let worksheet = imported.workbook().sheet(0).unwrap().worksheet().unwrap();
    assert_eq!(worksheet.dimension(), None);
    assert!(worksheet.merged_regions().is_empty());
    assert_eq!(worksheet.cell_count(), 2);
    assert_eq!(
        worksheet.cell(0, 1).unwrap().value(),
        &CellValue::Number {
            value: 4.0,
            raw: "4".to_owned()
        }
    );
    // A cell without `r` is inferred from the previous column.
    assert_eq!(
        worksheet.cell(0, 2).unwrap().value(),
        &CellValue::Number {
            value: 5.0,
            raw: "5".to_owned()
        }
    );
    let messages: Vec<&str> = imported
        .warnings()
        .iter()
        .map(|warning| warning.message())
        .collect();
    assert!(
        messages
            .iter()
            .any(|message| message.contains("dimension reference")),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("unusable reference")),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("merged range")),
        "{messages:?}"
    );
}

#[test]
fn custom_workbook_part_name_is_resolved_through_relationships() {
    let workbook_xml = workbook(&[SheetSpec::new("Data", 1, "rId1")]);
    let rels = relationships(&[("rId1", WORKSHEET_RELATIONSHIP, "worksheets/sheet1.xml")]);
    let sheet_xml = worksheet(r#"<sheetData><row r="1"><c r="A1"><v>42</v></c></row></sheetData>"#);
    let package = Book::new(&workbook_xml, &rels)
        .main_part("xl/book.xml")
        .part(
            "xl/worksheets/sheet1.xml",
            WORKSHEET_CONTENT_TYPE,
            &sheet_xml,
        )
        .build();
    let imported = import(&package);
    assert_eq!(imported.workbook().main_part(), "xl/book.xml");
    let sheet = imported.workbook().sheet(0).unwrap();
    assert_eq!(sheet.part_name(), "xl/worksheets/sheet1.xml");
    assert_eq!(
        sheet
            .worksheet()
            .unwrap()
            .cell(0, 0)
            .unwrap()
            .value()
            .as_number(),
        Some(42.0)
    );
}

#[test]
fn file_import_records_source_path_and_keeps_the_snapshot() {
    let package = single_sheet_book(&worksheet("<sheetData/>")).build();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sample.xlsx");
    std::fs::write(&path, &package).unwrap();
    let imported = import_xlsx_file(&path).unwrap();
    assert_eq!(imported.source_path(), Some(path.as_path()));
    assert_eq!(imported.package(), package.as_slice());
    assert_eq!(imported.workbook().sheet(0).unwrap().name(), "Data");
    // The source file was only read.
    assert_eq!(std::fs::read(&path).unwrap(), package);
}

#[test]
fn a1_references_and_ranges_parse_and_format() {
    assert_eq!(
        CellAddress::parse("A1").unwrap(),
        CellAddress::new(0, 0).unwrap()
    );
    assert_eq!(CellAddress::parse("$B$7").unwrap().to_a1(), "B7");
    assert_eq!(
        CellAddress::parse("xfd1048576").unwrap().to_a1(),
        "XFD1048576"
    );
    assert_eq!(
        CellAddress::parse("XFD1048576").unwrap(),
        CellAddress::new(1_048_575, 16_383).unwrap()
    );
    for rejected in ["", "A0", "A01", "AAAA1", "XFE1", "1A", "A1:B2", "A-1"] {
        assert!(
            CellAddress::parse(rejected).is_err(),
            "{rejected:?} must be rejected"
        );
    }
    assert_eq!(CellAddress::new(1_048_576, 0), None);
    assert_eq!(CellAddress::new(0, 16_384), None);

    let range = CellRange::parse("b2:a1").unwrap();
    assert_eq!(range.to_a1(), "A1:B2");
    assert_eq!(range.row_count(), 2);
    assert_eq!(range.column_count(), 2);
    assert!(range.contains(CellAddress::new(0, 1).unwrap()));
    assert!(!range.contains(CellAddress::new(2, 0).unwrap()));
    assert_eq!(CellRange::parse("C3").unwrap().to_a1(), "C3");
    assert!(CellRange::parse("C3").unwrap().is_single_cell());
    for rejected in ["A1:B2:C3", "A1:", ":B2", "A0:B2"] {
        assert!(
            CellRange::parse(rejected).is_err(),
            "{rejected:?} must be rejected"
        );
    }
}
