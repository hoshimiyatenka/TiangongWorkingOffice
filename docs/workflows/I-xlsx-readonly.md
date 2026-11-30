# Workflow I — XLSX read-only import

- Status: complete
- Branch: `wf/i-xlsx-readonly`
- Baseline: `49f1629`
- Crate: `crates/tiangong-xlsx` (new workspace member)

## Problem

The project had a DOCX import/edit/write pipeline but no spreadsheet entry
point. Opening an XLSX file needs an importer that is independent of any UI,
never writes to the source, and keeps the original package so a later editable
tranche can reuse unmodified parts. The importer must also be honest about the
parts it does not model (drawings, charts, pivot tables, VBA) instead of failing
or silently dropping them.

## Scope

Workflow I delivers a read-only XLSX (SpreadsheetML/OPC) importer:

- workbook and worksheets, in workbook order, with `sheetId`, visibility
  (`visible`, `hidden`, `veryHidden`), worksheet part name and sheet kind;
- cell values: number (with the raw lexical string), shared string, inline
  string, formula string, boolean, error literal and formula-only cells;
- the shared-string table, including rich-text runs concatenated to plain text;
- basic styles: per-cell `cellXfs` index, number-format/font/fill/border ids,
  alignment basics and raw custom number formats;
- merged regions with a range-membership helper;
- column widths, row heights, hidden flags and outline levels;
- frozen panes (`xSplit`/`ySplit`, `topLeftCell`, state);
- formula text captured verbatim, including shared/array/dataTable metadata;
- drawing, chart and image relationships recorded as preserved parts, with
  warnings. Chart contents are never parsed;
- macro-enabled (`.xlsm`) packages are imported read-only with a warning.

No file is written. The package bytes are an in-memory snapshot.

## Public API

Entry points:

- `import_xlsx<R: Read + Seek>(reader) -> Result<ImportedXlsx, XlsxError>`
- `import_xlsx_file(path) -> Result<ImportedXlsx, XlsxError>`

`ImportedXlsx`:

- `package() -> &[u8]` — the exact input bytes, retained for a future fidelity
  writer;
- `workbook() -> &Workbook`, `into_workbook() -> Workbook`;
- `source_path() -> Option<&Path>`;
- `warnings() -> &[XlsxWarning]`;
- `preserved_parts() -> &[PreservedPart]`.

`Workbook`:

- `main_part()`, `sheets()`, `sheet(index)`, `sheet_by_name(name)`, `styles()`.

`Sheet`:

- `name()`, `sheet_id()`, `visibility()`, `part_name()`, `kind()`,
  `worksheet()`, `relationships()`.

`Worksheet`:

- `part_name()`, `dimension()`, `computed_range()`, `cell_count()`, `is_empty()`;
- `cell(row, column)`, `cell_at(address)`, `cells()` (row-major);
- `merged_regions()`, `merge_containing(address)`, `is_merged(address)`;
- `column(column)`, `column_width(column)`, `columns()`;
- `row(row)`, `row_height(row)`, `rows()`;
- `pane()`, `frozen_pane()`.

`Cell`: `address()`, `value()`, `formula()`, `style_index()`.

`CellValue`: `Number { value, raw }`, `SharedString { index, text }`,
`InlineString`, `FormulaString`, `Boolean`, `Error`, `Empty`, `Unknown { raw }`.
`Unknown` is used for values this tranche cannot decode (unknown type, bad
number, ISO date cell, missing shared string) and always comes with a warning.

`Formula`: `text()`, `kind()`, `shared_index()`, `source_range()`, `master()`.

`Styles`: `custom_number_formats()`, `custom_number_format(id)`,
`cell_formats()`, `cell_format(index)`, `number_format_id(index)`.

Addresses: `CellAddress` and `CellRange` parse/format A1 references
(`A1`, `$B$7`, `XFD1048576`, `A1:B2`) and enforce the XLSX grid; ranges
normalize their corners.

Errors: `XlsxError` with `Io`, `InvalidZip`, `InvalidXml { part, reason }`,
`InvalidPackage { part, reason }`, `MissingMainDocumentRelationship`,
`UnsupportedContentType`, `MissingPart { part }`, `UnsupportedFeature`, and
`InvalidCellReference { reference, reason }`. `Display` and
`std::error::Error` are implemented. `UnsupportedFeature` is reserved; the
current importer reports unsupported content as warnings instead of errors.

Warnings: `XlsxWarning::message()`, ordered deterministically per package.

## Part resolution

1. `[Content_Types].xml` is read and parsed (Defaults plus Overrides).
2. `_rels/.rels` must contain exactly one internal `officeDocument`
   relationship (transitional or strict namespace). None means
   `MissingMainDocumentRelationship`; several means `InvalidPackage`.
3. The relationship target is resolved against the package root (absolute
   `/…` targets and `..` segments are normalized; escaping the root is an
   error). The declared content type must be one of the spreadsheet main types
   (`sheet.main+xml`, `sheet.macroEnabled.main+xml`, `template.main+xml`,
   `template.macroEnabled.main+xml`), otherwise `UnsupportedContentType`.
   Macro-enabled and template main types import with a warning.
4. The workbook part is parsed for `<sheets><sheet name sheetId state r:id/>`.
5. Each sheet id is resolved through the workbook relationships part
   (`xl/_rels/workbook.xml.rels` or the equivalent for a custom workbook part
   name) to a worksheet, chartsheet or dialogsheet part. Relative targets are
   resolved against the workbook part directory.
6. Shared strings and styles are resolved by workbook relationship type, with a
   fallback to `xl/sharedStrings.xml` and `xl/styles.xml` when the relationship
   is omitted. A part declared but absent produces a warning; a missing
   worksheet part is `MissingPart`.
7. Each worksheet's own relationships part
   (`xl/worksheets/_rels/sheet1.xml.rels`) is read. Drawing, chart and image
   targets are recorded in `preserved_parts`; a drawing's relationships are
   followed one level to record chart parts. Hyperlinks and other relationships
   are listed on the sheet.

`resolve_part_target` does not percent-decode names; a part name with
percent-encoded characters is used as written.

## Size caps

Caps are enforced twice: against the uncompressed size declared in the ZIP
central directory and against the bytes actually decompressed. Exceeding a cap
returns `InvalidPackage` naming the part.

| Part | Cap |
| --- | --- |
| `[Content_Types].xml` | 1 MiB |
| any `.rels` part | 1 MiB |
| workbook part | 16 MiB |
| shared strings | 64 MiB |
| one worksheet | 128 MiB |
| styles | 16 MiB |

The constants are public in `tiangong_xlsx::limits`.

## Warnings

- chartsheets, dialogsheets and unknown sheet kinds (part preserved, not
  imported);
- drawing/chart/image relationships (parts preserved, contents not parsed);
- macro-enabled main content type and VBA project parts (never executed);
- external-link parts (not resolved);
- pivot-table and pivot-cache parts (not imported);
- shared-formula children (master cell recorded, text not expanded);
- missing/mis-referenced shared strings, undecodable numbers, booleans, ISO
  date cells, unknown cell types;
- malformed cell, dimension, merge, column, row, pane and formula references
  (skipped or ignored, with a warning);
- style indices not declared in the styles part;
- template workbooks and rich-text runs that were flattened to plain text.

## Verified

All tests build synthetic packages in memory with the `zip` crate and literal
XML parts. `crates/tiangong-xlsx/tests/xlsx.rs` has 13 tests and covers:

1. a minimal workbook with shared strings, number/bool/error/inline/formula
   string cells, gaps, out-of-order rows and A1 addresses;
2. multiple sheets, hidden/veryHidden states, workbook order, sheet ids and a
   chartsheet with its warning;
3. shared strings with rich-text runs and phonetic runs concatenated;
4. merged cells, column widths, row heights, hidden/outline rows and a frozen
   pane;
5. formula text, a formula-only cell and shared-formula master resolution;
6. `cellXfs` indices, custom number format, alignment, and cell/row/column style
   precedence;
7. drawing, chart and image relationships, preserved-part records, external
   relationship modes, warning and package-snapshot equality;
8. macro-enabled content type plus VBA, external-link and pivot parts (warnings,
   successful import);
9. malformed packages: not a ZIP, truncated ZIP, missing officeDocument
   relationship, unsupported content type, malformed workbook XML, missing
   worksheet part, missing workbook relationships part, missing content types,
   and an oversized content-types part;
10. malformed cell/range references skipped with warnings, plus inferred cell
    references;
11. a custom workbook part name (`xl/book.xml`) resolved through relationships;
12. file import (`import_xlsx_file`) recording the source path and snapshot;
13. A1 address/range parsing and formatting boundaries (`XFD1048576`,
    `$A$1`, invalid references).

Existing `tiangong-docx` tests remain green (103 passed).

## Untested

- No real Excel or WPS file was opened; there is no Office installation in the
  build environment. Every fixture is synthetic and deliberately small.
- Files produced by other producers (LibreOffice, Google Sheets exports, strict
  OOXML packages) are expected to work but were not exercised.
- No performance or memory benchmark was run for large workbooks; only the
  per-part caps protect the importer.
- Percent-encoded part names, an external workbook relationship, and encrypted
  (CFB/IRM) packages were not exercised. Encrypted packages are not ZIP files
  and therefore fail as `InvalidZip`.

## Known limitations

- Read-only: there is no writer, and `ImportedXlsx` exposes no save method. The
  package snapshot exists so a later tranche can write a fidelity copy.
- Dates are not detected. A date serial stays `CellValue::Number` even when its
  number format is a date format. Formulas are not evaluated.
- Shared formulas are not expanded: a child cell exposes an empty formula text,
  its `si` index and the resolved master cell address, with a warning.
- Rich-text formatting inside shared strings is dropped; only concatenated plain
  text is exposed.
- Drawings, charts and images are preserved and recorded but not parsed. Chart
  sheets and dialog sheets are not imported.
- Cell-level outline information is not exposed (it lives in the cell format,
  not on `<c>`); row and column outline levels are exposed.
- Sheet names are compared case-sensitively; duplicate sheet names are not
  rejected.
- Errors in auxiliary parts (for example a malformed drawing relationships part)
  are warnings, not import failures.

## Parts preserved for a future editable tranche

The snapshot contains every part of the original package. In particular these
are known to be untouched and are candidates for a fidelity writer:

- `[Content_Types].xml`, `_rels/.rels`, every `.rels` part;
- `xl/workbook.xml`, all worksheet, chartsheet and dialogsheet parts;
- `xl/sharedStrings.xml`, `xl/styles.xml`, `xl/theme/`, `xl/calcChain.xml`,
  `docProps/`;
- `xl/drawings/`, `xl/charts/`, `xl/media/`, `xl/pivotTables/`,
  `xl/pivotCache/`, `xl/externalLinks/`, `xl/vbaProject.bin`.

The importer never rewrites the snapshot, so a fidelity write can copy these
parts byte-for-byte.

## Validation

Commands run from the worktree with
`RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`:

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps`
