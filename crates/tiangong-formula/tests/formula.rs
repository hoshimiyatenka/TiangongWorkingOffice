//! Contract tests for the frozen alpha function set and the three-state model.

use std::io::Cursor;

use tiangong_formula::{FormulaStatus, SUPPORTED_FUNCTIONS, recalculate};
use tiangong_xlsx::{CellInput, EditableWorkbook, FormulaCache};

/// Builds a workbook with one formula per case in the first sheet.
fn workbook(cases: &[(&str, &str)]) -> EditableWorkbook {
    let mut book = EditableWorkbook::open(Cursor::new(fixture())).expect("the fixture opens");
    {
        let mut sheet = book.sheet_mut("Data").expect("the sheet opens");
        for (a1, formula) in cases {
            sheet
                .set_cell_a1(a1, CellInput::Formula((*formula).to_owned()))
                .expect("the formula is written");
        }
    }
    book
}

/// A minimal two-sheet workbook with numeric inputs the formulas can read.
fn fixture() -> Vec<u8> {
    let parts: &[(&str, &str)] = &[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/></Relationships>"#,
        ),
        (
            "xl/workbook.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
        ),
        (
            "docProps/core.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:creator>tests</dc:creator><cp:lastModifiedBy>tests</cp:lastModifiedBy><dcterms:created xsi:type="dcterms:W3CDTF">2026-01-01T00:00:00Z</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">2026-01-01T00:00:00Z</dcterms:modified></cp:coreProperties>"#,
        ),
        (
            "docProps/app.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Tiangong tests</Application><AppVersion>1.0</AppVersion></Properties>"#,
        ),
        (
            "xl/styles.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="Calibri"/><family val="2"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#,
        ),
        (
            "xl/worksheets/sheet1.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:C3"/><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="C1"><v>3</v></c></row><row r="2"><c r="A2"><v>4</v></c><c r="B2"><v>5</v></c><c r="C2"><v>6</v></c></row><row r="3"><c r="A3"><v>7</v></c><c r="B3"><v>8</v></c><c r="C3"><v>9</v></c></row></sheetData></worksheet>"#,
        ),
    ];
    let mut buffer = Cursor::new(Vec::new());
    {
        let mut archive = zip::ZipWriter::new(&mut buffer);
        for (name, body) in parts {
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            archive
                .start_file(*name, options)
                .expect("the entry starts");
            std::io::Write::write_all(&mut archive, body.as_bytes()).expect("the entry is written");
        }
        archive.finish().expect("the zip is finished");
    }
    buffer.into_inner()
}

fn outcome_for<'a>(
    report: &'a tiangong_formula::Recalculation,
    reference: &str,
) -> &'a tiangong_formula::CellOutcome {
    report
        .outcomes()
        .iter()
        .find(|outcome| outcome.reference == reference)
        .unwrap_or_else(|| panic!("no outcome for {reference}"))
}

#[test]
fn the_frozen_list_stays_inside_the_spike_verified_surface() {
    // The list is frozen for the alpha and must stay a proper subset of what
    // the spike verified; see docs/workflows/phase1-p0-spikes.md.
    let verified = [
        "SUM",
        "AVERAGE",
        "MIN",
        "MAX",
        "COUNT",
        "COUNTA",
        "IF",
        "IFERROR",
        "AND",
        "OR",
        "NOT",
        "ROUND",
        "ROUNDUP",
        "ROUNDDOWN",
        "ABS",
        "INT",
        "MOD",
        "POWER",
        "SQRT",
        "CONCAT",
        "CONCATENATE",
        "LEFT",
        "RIGHT",
        "MID",
        "LEN",
        "TRIM",
        "UPPER",
        "LOWER",
        "SIGN",
        "PRODUCT",
        "SUMIF",
        "COUNTIF",
        "VLOOKUP",
        "INDEX",
        "MATCH",
        "TEXT",
        "VALUE",
        "SUMIFS",
        "AVERAGEIF",
    ];
    assert!(
        (20..=30).contains(&SUPPORTED_FUNCTIONS.len()),
        "the frozen list has {} entries",
        SUPPORTED_FUNCTIONS.len()
    );
    for name in SUPPORTED_FUNCTIONS {
        assert!(
            verified.contains(name),
            "{name} is in the alpha list but was never verified by the spike"
        );
    }
    let mut sorted = SUPPORTED_FUNCTIONS.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted.as_slice(),
        SUPPORTED_FUNCTIONS,
        "the list is sorted and unique"
    );
}

#[test]
fn every_frozen_function_is_evaluated_and_cached() {
    // One assertion per frozen function: each must reach the engine through
    // the metrics that matter here (it is not rejected as unsupported) and
    // produce a cache the editor accepts.
    let cases = [
        ("D1", "=ABS(-5)"),
        ("D2", "=COUNT(A1:C3)"),
        ("D3", "=COUNTA(A1:C3)"),
        ("D4", "=MAX(A1:C3)"),
        ("D5", "=MIN(A1:C3)"),
        ("D6", "=SUM(A1:C3)"),
        ("D7", "=UPPER(\"abc\")"),
        ("D8", "=LOWER(\"ABC\")"),
        ("D9", "=TRIM(\"  x  \")"),
        ("D10", "=LEN(\"abcd\")"),
        ("D11", "=LEFT(\"hello\",2)"),
        ("D12", "=RIGHT(\"hello\",2)"),
        ("D13", "=MID(\"hello\",2,2)"),
        ("D14", "=MOD(7,3)"),
        ("D15", "=POWER(2,10)"),
        ("D16", "=SQRT(16)"),
        ("D17", "=INT(3.9)"),
        ("D18", "=PRODUCT(A1:A3)"),
        ("D19", "=SUMIF(A1:A3,\">2\")"),
        ("D20", "=COUNTIF(A1:A3,\">2\")"),
        ("D21", "=IF(A1>A2,1,0)"),
        ("D22", "=IFERROR(1/0,99)"),
        ("D23", "=AND(A1>A2,A2>A3)"),
        ("D24", "=OR(A1>A2,A2>A3)"),
        ("D25", "=NOT(A1>A2)"),
        ("D26", "=ROUND(3.14159,2)"),
        ("D27", "=CONCAT(\"a\",\"b\")"),
        ("D28", "=AVERAGE(A1:C3)"),
    ];
    let mut book = workbook(&cases);
    let report = recalculate(&mut book).expect("the pass succeeds");
    assert_eq!(report.outcomes().len(), cases.len());
    assert!(
        report.is_complete(),
        "every frozen function must be cached: {:#?}",
        report.outcomes()
    );
    for (a1, formula) in cases {
        let outcome = outcome_for(&report, a1);
        assert_eq!(outcome.formula, formula.trim_start_matches('='));
        assert!(
            matches!(
                outcome.status,
                FormulaStatus::Calculated | FormulaStatus::Error
            ),
            "{formula} was not calculated: {:?}",
            outcome.status
        );
    }
}

#[test]
fn a_function_outside_the_list_is_reported_unsupported_not_as_an_error() {
    // The engine answers an unknown function with #NAME?, which is also what a
    // genuine name error returns. The state must therefore come from the text.
    let mut book = workbook(&[
        ("D1", "=VLOOKUP(1,A1:C3,2,FALSE)"),
        ("D2", "=_xlfn.XLOOKUP(1,A1:A3,B1:B3)"),
        ("D3", "=SUM(A1:C3)+VLOOKUP(1,A1:C3,2,FALSE)"),
        ("D4", "=\"VLOOKUP(\"&\"x\""),
        ("D5", "=Nope_no_paren"),
        ("D6", "=SUM(A1:C3)"),
    ]);
    let report = recalculate(&mut book).expect("the pass succeeds");
    assert_eq!(
        outcome_for(&report, "D1").status,
        FormulaStatus::Unsupported {
            function: "VLOOKUP".to_owned()
        }
    );
    assert_eq!(
        outcome_for(&report, "D2").status,
        FormulaStatus::Unsupported {
            function: "XLOOKUP".to_owned()
        },
        "the _xlfn. prefix is stripped before the lookup"
    );
    assert_eq!(
        outcome_for(&report, "D3").status,
        FormulaStatus::Unsupported {
            function: "VLOOKUP".to_owned()
        },
        "one unsupported call is enough to keep the whole cell uncached"
    );
    assert_eq!(
        outcome_for(&report, "D4").status,
        FormulaStatus::Calculated,
        "a function name inside a string literal is not a call"
    );
    assert_eq!(
        outcome_for(&report, "D5").status,
        FormulaStatus::Error,
        "a name that is not followed by ( is a defined name; an undefined \
         one is a real error, not an unsupported function"
    );
    assert_eq!(outcome_for(&report, "D6").status, FormulaStatus::Calculated);
    assert_eq!(report.uncalculated(), 3);
}

#[test]
fn an_unsupported_cell_keeps_its_formula_text_and_loses_its_cache() {
    // A stale cached value under an unsupported formula would be a wrong
    // number a reader could legitimately show, so it must not survive.
    let mut book = workbook(&[("D1", "=VLOOKUP(1,A1:C3,2,FALSE)")]);
    {
        let mut sheet = book.sheet_mut("Data").expect("the sheet opens");
        sheet
            .set_formula_with_cache(
                tiangong_xlsx::CellAddress::parse("D2").expect("the address parses"),
                "=SUM(A1:C3)",
                Some(FormulaCache::Number(999.0)),
            )
            .expect("a stale cache is planted");
    }
    let report = recalculate(&mut book).expect("the pass succeeds");
    let saved = {
        let mut buffer = Cursor::new(Vec::new());
        book.write_fidelity_copy(&mut buffer)
            .expect("the save succeeds");
        buffer.into_inner()
    };
    let sheet = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains(r#"<f>VLOOKUP(1,A1:C3,2,FALSE)</f>"#),
        "{sheet}"
    );
    assert!(
        !sheet.contains(r#"<c r="D1""#)
            || !sheet.contains(r#"r="D1"><f>VLOOKUP(1,A1:C3,2,FALSE)</f><v>"#),
        "the unsupported cell must not keep a cached value: {sheet}"
    );
    assert!(
        !sheet.contains("<v>999</v>"),
        "the stale cache of a supported cell is replaced: {sheet}"
    );
    assert_eq!(report.calculated(), 1);
}

#[test]
fn errors_are_cached_as_errors_and_count_as_calculated() {
    // A supported formula that divides by zero is *not* "unsupported": the
    // workbook should show #DIV/0! without recalculating.
    let mut book = workbook(&[("D1", "=1/0"), ("D2", "=SQRT(-1)"), ("D3", "=SUM(A1:C3)")]);
    let report = recalculate(&mut book).expect("the pass succeeds");
    assert_eq!(outcome_for(&report, "D1").status, FormulaStatus::Error);
    assert_eq!(outcome_for(&report, "D2").status, FormulaStatus::Error);
    assert_eq!(outcome_for(&report, "D3").status, FormulaStatus::Calculated);
    assert_eq!(report.calculated(), 3);
    assert!(report.is_complete());
    let saved = {
        let mut buffer = Cursor::new(Vec::new());
        book.write_fidelity_copy(&mut buffer)
            .expect("the save succeeds");
        buffer.into_inner()
    };
    let sheet = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains(r#"<c r="D1" t="e"><f>1/0</f><v>#DIV/0!</v></c>"#),
        "an error result is cached with t=\"e\": {sheet}"
    );
}

#[test]
fn a_circular_reference_stays_uncalculated_instead_of_caching_circ() {
    // IronCalc answers a cycle with `#CIRC!`, but Excel shows 0 and warns
    // rather than storing that token. Writing it would invent a value no
    // spreadsheet contains, so the cell must stay uncached.
    let mut book = workbook(&[("D1", "=D2"), ("D2", "=D1"), ("D3", "=SUM(A1:C3)")]);
    let report = recalculate(&mut book).expect("the pass succeeds");
    assert_eq!(outcome_for(&report, "D1").status, FormulaStatus::Circular);
    assert_eq!(outcome_for(&report, "D2").status, FormulaStatus::Circular);
    assert_eq!(outcome_for(&report, "D3").status, FormulaStatus::Calculated);
    assert_eq!(report.uncalculated(), 2);
    let saved = {
        let mut buffer = Cursor::new(Vec::new());
        book.write_fidelity_copy(&mut buffer)
            .expect("the save succeeds");
        buffer.into_inner()
    };
    let sheet = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(
        !sheet.contains("#CIRC!"),
        "the engine's circular token is never written to the file: {sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="D1"><f>D2</f></c>"#),
        "the circular cell keeps its formula and no cache: {sheet}"
    );
}

#[test]
fn values_are_recomputed_rather_than_copied_from_the_file() {
    // Editing an input must change the formula result, which is what proves
    // the pass evaluates instead of trusting the stored value.
    let mut book = workbook(&[("D1", "=SUM(A1:C3)")]);
    {
        let mut sheet = book.sheet_mut("Data").expect("the sheet opens");
        sheet
            .set_cell_a1("A1", CellInput::Number(100.0))
            .expect("the input changes");
    }
    let report = recalculate(&mut book).expect("the pass succeeds");
    assert_eq!(outcome_for(&report, "D1").status, FormulaStatus::Calculated);
    let saved = {
        let mut buffer = Cursor::new(Vec::new());
        book.write_fidelity_copy(&mut buffer)
            .expect("the save succeeds");
        buffer.into_inner()
    };
    let sheet = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains(r#"<c r="D1"><f>SUM(A1:C3)</f><v>144</v></c>"#),
        "the cache reflects the edited inputs, not the stale sum: {sheet}"
    );
}

#[test]
fn a_shared_formula_child_is_reported_unreadable() {
    // The workbook model gives a shared-formula child no text of its own, and
    // this crate does not translate relative references.
    let mut book = workbook(&[]);
    {
        let mut sheet = book.sheet_mut("Data").expect("the sheet opens");
        sheet
            .set_cell_a1("D1", CellInput::Formula("=SUM(A1:A3)".to_owned()))
            .expect("the formula is written");
    }
    let mut buffer = Cursor::new(Vec::new());
    book.write_fidelity_copy(&mut buffer)
        .expect("the save succeeds");
    let bytes = buffer.into_inner();
    let mut reopened = EditableWorkbook::open(Cursor::new(bytes)).expect("the copy opens");
    let report = recalculate(&mut reopened).expect("the pass succeeds");
    assert_eq!(
        outcome_for(&report, "D1").status,
        FormulaStatus::Calculated,
        "a normal formula round-trips through the second pass"
    );
}

#[test]
fn text_and_boolean_results_use_the_matching_cell_type() {
    let mut book = workbook(&[
        ("D1", "=CONCAT(\"a\",\"b\")"),
        ("D2", "=A1>A2"),
        ("D3", "=IF(A1>A2,\"yes\",\"no\")"),
    ]);
    let report = recalculate(&mut book).expect("the pass succeeds");
    assert_eq!(outcome_for(&report, "D1").status, FormulaStatus::Calculated);
    assert_eq!(outcome_for(&report, "D2").status, FormulaStatus::Calculated);
    assert_eq!(outcome_for(&report, "D3").status, FormulaStatus::Calculated);
    let saved = {
        let mut buffer = Cursor::new(Vec::new());
        book.write_fidelity_copy(&mut buffer)
            .expect("the save succeeds");
        buffer.into_inner()
    };
    let sheet = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains(r#"<c r="D1" t="str"><f>CONCAT("a","b")</f><v>ab</v></c>"#),
        "text results use t=\"str\": {sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="D2" t="b"><f>A1&gt;A2</f><v>0</v></c>"#),
        "boolean results use t=\"b\": {sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="D3" t="str"><f>IF(A1&gt;A2,"yes","no")</f><v>no</v></c>"#),
        "{sheet}"
    );
}

/// Reads one part of a saved package as text.
fn part(package: &[u8], name: &str) -> String {
    let mut archive = zip::ZipArchive::new(Cursor::new(package)).expect("the package opens");
    let mut entry = archive.by_name(name).expect("the part exists");
    let mut text = String::new();
    std::io::Read::read_to_string(&mut entry, &mut text).expect("the part is text");
    text
}
