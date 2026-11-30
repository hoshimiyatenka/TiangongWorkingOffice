# Workflow J — XLSX editing

- Status: complete (library); session integration is a follow-up
- Branch: `wf/j-xlsx-edit`
- Baseline: `31ef937` (branch `integration/phase3-gh`)
- Crate: `crates/tiangong-xlsx`

## Problem

Workflow I delivered a read-only XLSX importer: the package snapshot, the sparse
cell model, merges, styles, formulas and preserved parts, plus the container
budget the security tranche added. What was missing is the write side — the
spreadsheet half of the "open, edit, lose nothing" promise the DOCX workflow
already keeps. A user must be able to change a cell, fill a range, move rows and
columns, add or delete a worksheet, and save a file whose untouched parts are
byte-identical to the original, without a spreadsheet application in the loop.

## Scope

Workflow J adds an editable workbook on top of the existing import:

- cell editing for numbers, text, booleans, error literals, formulas and blanks;
- batch fill of a rectangular range;
- row and column insertion and deletion;
- worksheet add, rename and delete;
- formula preservation (text and cached-value policy, both explicit);
- style copy between cells;
- merged-region aware editing;
- fidelity save-as, in memory and to an atomically replaced file;
- a memory design that keeps the sparse cell store and never clones the
  document.

Out of scope, and documented as limitations below: formula reference
translation, style *definition* editing, defined names / print areas / chart
references following a rename, drawing removal on sheet delete, and session (the
`tiangong-session` crate) integration.

## Public API

```rust
pub enum CellInput { Number(f64), Text(String), Boolean(bool), Error(String), Formula(String), Blank }

pub struct EditableWorkbook { /* … */ }
impl EditableWorkbook {
    pub fn open<R: Read + Seek>(reader: R) -> Result<Self, XlsxError>;
    pub fn open_file(path: impl AsRef<Path>) -> Result<Self, XlsxError>;
    pub fn from_import(imported: ImportedXlsx) -> Self;

    pub fn workbook(&self) -> &Workbook;          // the read-only model
    pub fn package(&self) -> &[u8];               // the original snapshot
    pub fn warnings(&self) -> &[XlsxWarning];
    pub fn source_path(&self) -> Option<&Path>;
    pub fn sheets(&self) -> &[Sheet];
    pub fn sheet_index(&self, name: &str) -> Option<usize>;
    pub fn is_modified(&self) -> bool;

    pub fn sheet_mut(&mut self, name: &str) -> Result<EditableWorksheet<'_>, XlsxError>;
    pub fn insert_sheet(&mut self, name: &str) -> Result<usize, XlsxError>;
    pub fn rename_sheet(&mut self, name: &str, new_name: &str) -> Result<(), XlsxError>;
    pub fn remove_sheet(&mut self, name: &str) -> Result<(), XlsxError>;

    pub fn write_fidelity_copy<W: Write + Seek>(&self, writer: W) -> Result<(), XlsxError>;
    pub fn write_fidelity_copy_file(&self, destination: impl AsRef<Path>) -> Result<(), XlsxError>;
}

pub struct EditableWorksheet<'a> { /* … */ }
impl EditableWorksheet<'_> {
    pub fn part_name(&self) -> &str;
    pub fn worksheet(&self) -> &Worksheet;
    pub fn dimension(&self) -> CellRange;   // the `<dimension>` a save writes

    pub fn set_cell(&mut self, address: CellAddress, input: CellInput) -> Result<(), XlsxError>;
    pub fn set_cell_a1(&mut self, reference: &str, input: CellInput) -> Result<(), XlsxError>;
    pub fn clear_cell(&mut self, address: CellAddress) -> Result<(), XlsxError>;
    pub fn set_formula(&mut self, address: CellAddress, text: &str) -> Result<(), XlsxError>;
    pub fn clear_formula(&mut self, address: CellAddress) -> Result<(), XlsxError>;
    pub fn fill(&mut self, range: CellRange, input: CellInput) -> Result<usize, XlsxError>;
    pub fn copy_style(&mut self, source: CellAddress, target: CellRange) -> Result<usize, XlsxError>;

    pub fn insert_rows(&mut self, at: u32, count: u32) -> Result<(), XlsxError>;
    pub fn remove_rows(&mut self, at: u32, count: u32) -> Result<(), XlsxError>;
    pub fn insert_columns(&mut self, at: u32, count: u32) -> Result<(), XlsxError>;
    pub fn remove_columns(&mut self, at: u32, count: u32) -> Result<(), XlsxError>;
    pub fn merged_regions(&self) -> &[CellRange];
}

pub fn validate_sheet_name(name: &str) -> Result<(), XlsxError>;
```

`EditableWorksheet` borrows the worksheet *and* its pending-edit record, so an
edit cannot bypass the record that tells the save what to rewrite. The read-only
API is unchanged: `import_xlsx`, `ImportedXlsx` and `Workbook` behave exactly as
before, and every accessor of `EditableWorkbook::workbook()` returns the edited
model.

New error variants: `InvalidCellInput`, `MergedCell { cell, region }`,
`StructuralEdit { reason }`, `InvalidDestination`, `MissingParentDirectory`.

### Model invariants

- `Cell::style_index` stays the *resolved* index (cell `s`, else row `s`, else
  column `style`). A re-rendered cell writes it explicitly, so an edit never
  changes appearance.
- A cell left with no value, no formula and no style is removed from the model
  and from the part.
- The imported `<dimension>` declaration is dropped from the model on the first
  edit; `Worksheet::computed_range()` and `EditableWorksheet::dimension()` are
  authoritative afterwards.
- A save never mutates the model, so calling `write_fidelity_copy` twice
  produces the same bytes.

## Save algorithm

`write_fidelity_copy[_file]` builds a `PackagePlan` and then copies the archive
entry by entry (`save.rs::write_package`):

1. **Plan.** The package snapshot is re-opened. The content types, the root
   relationships, the workbook part and the workbook relationships are read
   through the same per-part caps as the import. Each declared `<sheet>` is
   resolved to its package part through its relationship, so the model and the
   part are matched by part name, not by position.
2. **Worksheet parts.** For every part with pending edits the original part is
   decompressed once, indexed (see below), rendered as a patch of its own bytes,
   and put into the rewrite set. The byte order mark, if the original had one, is
   restored on write.
3. **Workbook structure.** When the sheet set changed, the workbook part, its
   relationships part and `[Content_Types].xml` are rewritten by targeted
   patches (see "Structural operations"). A plan that changes no sheet leaves all
   three alone.
4. **Write.** Every entry the plan does not mention is `raw_copy_file`-d, which
   preserves compressed bytes, compression method, timestamp and permissions. A
   rewritten part is written with its original method, timestamp and mode. New
   parts are appended with DEFLATE and mode `0644`. Removed parts are skipped.
   The archive comment is copied. An unchanged save is therefore byte-identical
   at the container level (`an_unchanged_save_reproduces_every_part`).
5. **File path.** `write_fidelity_copy_file` renders the plan *before* touching
   the filesystem (a rejected edit never creates a file), then writes into a
   unique `.tiangong-write-*.tmp` file in the destination's directory with
   create-new semantics, flushes and syncs it, re-opens it and verifies it as a
   package (container budget, content types, root relationships, workbook part
   parse, every declared sheet part exists and has a content type), and finally
   moves it over the destination. `fs::rename` replaces atomically; if the
   platform refuses, the old destination is moved to a backup sibling, the
   temporary file takes its place and the backup is deleted, and a failed move
   restores the backup. Every failure removes the temporary file. This is the
   same strategy `tiangong-docx` uses, cloned crate-locally instead of shared.

### Per-part rendering

`patch.rs` recognises exact byte spans with `raw_xml::walk`, a small scanner
that only understands what the importer already accepted (no DOCTYPE, balanced
tags, bounded depth). For one worksheet part it records:

- the root start tag end and the root end tag start;
- the direct children (name and span), the `<dimension>`, `<sheetData>`,
  `<mergeCells>`, `<cols>` elements;
- every `<row>`: span, start tag end, end tag start, self-closing flag, and its
  cells in document order;
- every `<c>`: span, start tag end and address (from `r`, or inferred from the
  previous cell of the row, matching the importer);
- every `<mergeCell>` reference and every `<col>` `min`/`max`.

Rendering then emits, in order:

- **`<dimension>`**: replaced with `<dimension ref="…"/>` for the bounding box
  of the model, or inserted at the position `CT_Worksheet` requires when the
  part had none.
- **`<sheetData>` body**: original rows are walked in document order. A row in
  which nothing changed is copied verbatim. A row that contains an edit, a
  cleared cell, a moved cell or a new row index is rebuilt: the original start
  tag (with only its `r` rewritten), the original bytes of every untouched cell,
  the rendered bytes of every edited cell, all sorted by column, then the
  original end tag. The whitespace between rows is copied from the original. New
  rows are created as `<row r="N">` and placed in ascending order when the
  original rows are ascending (a part with out-of-order rows gets them appended
  at the end, which is legal). The `<sheetData>` element itself is created only
  if the part had none, at the schema position `CT_Worksheet` requires.
- **`<cols>`**: only when a column operation happened; `min`/`max` follow the
  shift, an entry that loses all its columns is dropped and an empty container
  is removed.
- **`<mergeCells>`**: only when a structural operation changed the merge list;
  compared first, so a row insertion below every merge leaves the merge bytes
  untouched.

Everything before, between and after those spans is copied verbatim, so a save
that edits one cell rewrites one `<c>` element and nothing else.

### Cell rewrite rules

| Input | Written as | Notes |
| --- | --- | --- |
| `Number(v)` | `<c r="A1"><v>v</v></c>` | `v` is the shortest round-trip decimal of a finite `f64`; `-0.0` becomes `0` |
| `Text(s)` | `t="inlineStr"` + `<is><t xml:space="preserve">s</t></is>` | sharedStrings.xml is never rewritten |
| `Boolean(b)` | `t="b"` + `<v>1|0</v>` | |
| `Error(s)` | `t="e"` + `<v>s</v>` | |
| `Formula(f)` | `<f>f</f>` and **no** `<v>` | any leading `=` is stripped |
| `Blank` | no `<v>`/`<is>` | a formula and a style are kept |

- The cell's own `s` attribute is replaced by the model's resolved style index;
  every attribute this crate does not own (`cm`, `vm`, `ph`, producer
  extensions) is copied from the original start tag. `r`, `s` and `t` are the
  only attributes the writer owns.
- A cell that keeps an undecodable value (`CellValue::Unknown`) keeps its
  original `t` attribute, so clearing a formula cannot change how the cached
  value is read.
- Re-rendering a value whose cell was only style-copied keeps its exact
  semantics: a shared string stays `t="s"` with its index (never a new table
  entry), a formula string stays `t="str"`.
- Setting a value on a cell that has a formula removes the formula, which is what
  typing into a cell does in a spreadsheet. `CellInput::Blank` is the exception:
  it clears only the value.

### Cached-value policy (explicit)

Writing a formula **drops** any cached `<v>` and the `t` attribute. Justification:

- a cached value that no longer matches the formula would be displayed as a
  wrong number by every reader that trusts the cache;
- computing the formula is out of scope (this crate has no calculation engine),
  so fabricating a value is not possible;
- a cell that has `<f>` but no `<v>` is legal, and spreadsheet applications
  recalculate such cells when the file is opened.

Clearing a formula (`clear_formula`) keeps the cached value as a literal, which
is the "formula to value" behaviour and never loses information. `calcChain.xml`
is copied unchanged; it is a hint, and a stale chain is ignored or rebuilt.

## Structural operations

### Rows and columns

`insert_rows(at, count)`, `remove_rows(at, count)`, `insert_columns`,
`remove_columns` operate on 0-based indices and are validated against the grid
(`1_048_576` rows, `16_384` columns): an operation that would move content past
the grid edge, or a deletion where nothing exists, is rejected with
`StructuralEdit`.

Each operation does three things:

1. shifts the model (cells, row metadata, column metadata) in memory;
2. adjusts merged regions by `adjust_span`: a region entirely on one side moves;
   a region that contains an insertion point **grows** to keep all its cells; a
   region that contains deleted indices **shrinks**, and is dropped when nothing
   is left (this matches how a spreadsheet behaves, and a split is never
   produced);
3. records the operation, so the writer replays it over its span index: rows and
   cells below the operation get their `r` rewritten (their other attributes and
   their child bytes are untouched), deleted rows vanish, `<col>` bounds follow,
   and the `<mergeCells>` block is rewritten from the model.

**Formulas are preserved verbatim and never translated.** A formula in a row
that moves keeps its text, so `SUM(B2:C2)` still points at `B2:C2` after the
cells it referred to have moved. This is deliberate — translating references
correctly needs a full parser and a defined-name scope model — and it is a
limitation, not a silent corruption: the text is never rewritten. Callers that
need reference-following must rewrite formulas themselves after the operation.

The frozen pane (`<pane topLeftCell>`), conditional formatting ranges, data
validations, autofilters and table ranges are not adjusted and are copied
verbatim.

### Worksheets

- **Rename** rewrites only the `name` attribute of the `<sheet>` element. The
  part, its relationship and its content type are untouched. Defined names,
  print areas, chart series and formulas that mention the old name are **not**
  rewritten.
- **Delete** removes the `<sheet>` element, its workbook relationship, its
  content-type override, the worksheet part and the part's `.rels` part.
  Deleting the last *visible* sheet is rejected. Drawing, chart and image parts
  that only the deleted sheet referenced are left in the package (orphaned but
  legal); relationships that another part holds to the deleted sheet are not
  repaired.
- **Add** appends a sheet at the end of workbook order and creates a minimal
  worksheet part at the first free `xl/worksheets/sheetN.xml` in the directory
  of the existing worksheets, a new relationship id (`rIdN`) and target, a new
  `sheetId` (`max + 1`) and a content-type override. `bookViews`/`activeTab` are
  not adjusted, so a caller that wants the new sheet to be active must handle
  that itself. Adding a sheet needs the workbook to already declare at least one
  sheet, because the relationship-id attribute name (`r:id`) is copied from an
  existing declaration, and needs an existing workbook relationships part.
- Sheet names are validated: non-empty, at most 31 characters, and no
  `: \ / ? * [ ] '`, control character or `NUL`.

All structural sheet changes are computed at save time by comparing the model
with the workbook part, so the plan is idempotent and a caller cannot leave
`[Content_Types].xml` and the workbook out of step.

## Merged regions

- Writing to a region's anchor cell works.
- Writing to a covered, non-anchor cell fails with `MergedCell { cell, region }`.
  A batch fill that covers a merge therefore has to target the anchor.
- A save without a structural operation never touches the `<mergeCells>` bytes.
- A structural operation rewrites the block from the model, with a `count`
  attribute matching the number of entries.

## Styles

`copy_style(source, target)` copies the source cell's **resolved** style index to
every cell of `target`. The styles part is never rewritten: the index already
exists in `cellXfs`. A new cell with no style is written without an `s`
attribute, which is index 0 (the default `xf`) — the "default 0" rule. When the
source cell has no style the target loses its `s` attribute, which does not
defeat a row or column style. Editing style *definitions* (fonts, fills,
borders, `numFmts`) is out of scope and the styles part is copied verbatim.

## Memory design

- The model stays the sparse `BTreeMap<CellAddress, Cell>`; no second copy of
  the worksheet is kept.
- Edit state per sheet is a set of touched addresses, a set of removed
  addresses and a list of row/column operations. Filling a 3×4 range records 12
  addresses; it does not copy the sheet.
- A save decompresses only the parts it rewrites. Unchanged parts are
  raw-copied, never decompressed, and the whole package is never re-serialised.
- The byte-span index is built for one dirty worksheet part at a time and
  dropped as soon as that part is written, so peak additional memory is
  proportional to *one* part, not to the workbook. The index stores ~12 bytes
  per cell and is capped at 4,000,000 cells per part (beyond that the save
  refuses with a clear error instead of exhausting memory).
- `a_large_sheet_is_edited_and_saved_without_copying_the_document` builds
  200 × 1000 = 200,000 cells, edits three cells, inserts a row, saves and
  re-imports, asserting the values and that the cell count is unchanged. It runs
  in about a second on the development machine and holds no document clone to
  measure, because the design has none — the test proves the incremental path
  (index + patch) is correct at that size rather than asserting a memory figure.

## Verified

All of the following run in `cargo test -p tiangong-xlsx` (56 tests: 13 security,
16 import, 27 editing). The editing cases are in `tests/xlsx_edit.rs`:

- one number cell edited → only that `<c>` changes; workbook, workbook rels,
  content types, styles, shared strings and the second sheet are byte-identical
  (SHA-256 compared), untouched rows keep their attributes and bytes;
- a shared-string cell edited → inline string with the same `s`, sharedStrings
  byte-identical;
- formulas set and cleared → cached-value policy observed both ways;
- batch fill of a 3×4 range at `B5:D8` → rows created in ascending order, cells
  in column order, `<dimension ref="A1:D8"/>`, values re-imported;
- row insert/delete and column insert/delete → references shifted, row
  attributes kept, merge grown/shrunk/dropped, `<col>` bounds shifted, formula
  text unchanged, the other sheet untouched;
- rename / add / delete → only the workbook part, its rels and the content types
  change, other parts identical, re-import sees the new sheet set, deleting the
  last visible sheet is rejected;
- style copy across cells → `s` changes, styles part identical;
- merged anchor edit works, a covered cell is rejected with a structured error,
  merge bytes unchanged;
- clearing a plain cell removes it, clearing a styled cell keeps it;
- invalid inputs (NaN, infinity, empty formula, control characters, empty error)
  are rejected and leave the model untouched; impossible structural operations
  and invalid sheet names are rejected;
- a sheet part without `<sheetData>` gains one at the correct position;
- the file save replaces an existing destination, leaves no temporary file,
  re-imports, refuses a missing parent directory and a directory destination
  without creating anything, and saving twice over the source produces the same
  bytes;
- 200 × 1000 cells edited, saved and re-imported;
- a cell whose reference cannot be read is copied verbatim by a value edit, and a
  row/column shift on that sheet is rejected;
- a save whose plan cannot be written (a new sheet in a workbook that declares no
  sheet element) is rejected before any file or temporary file is created.
- a package with a DOCTYPE (the hostile case from workflow R) is still rejected
  before an `EditableWorkbook` exists.

## Not verified (no Office here)

- No file produced by this workflow has been opened in Excel, WPS or LibreOffice.
  The machine has no Office installation and the automation host reported
  `0xFFF40005` in earlier workflows, so visual fidelity, recalculation of the
  dropped caches and "does Excel accept the rewritten part" are unverified. The
  output is verified structurally: it re-imports through this crate, and the
  file path re-verifies the container, content types, relationships and the
  existence of every declared sheet part.
- No round-trip against a real-world workbook (producer-specific attributes,
  `extLst` children, strict OOXML) was performed; the synthetic fixtures cover
  the shapes the importer models.
- Formula recalculation and `calcChain.xml` repair are untested because they are
  not implemented.

## Known limitations

- Formula references are never translated by row/column operations.
- Renaming a sheet does not rewrite defined names, print areas, chart series or
  formulas that mention it.
- Deleting a sheet leaves orphaned drawing/chart/image parts in the package.
- Frozen panes, conditional formatting, data validations, autofilter and table
  ranges are not shifted by row/column operations.
- Adding a sheet does not update `bookViews`/`activeTab`, and requires an
  existing workbook relationships part and at least one existing sheet.
- Style definitions cannot be edited; only existing `cellXfs` indices can be
  copied.
- A worksheet part with more than 4,000,000 cells is refused by the save. A
  sheet with a row or cell reference that cannot be read (`Worksheet::has_unreadable_references`)
  refuses row/column operations, because those cells have no address to shift;
  their bytes are still copied verbatim by a value-only save.
- `tiangong-session` still reports `UnsupportedSave` for a spreadsheet: wiring
  the editor into a session needs a new session document variant and an edit
  commit path, which is a follow-up rather than an additive change. The library
  API above is what that follow-up will call.
- XML digital signatures are copied but not repaired: any rewrite invalidates
  them.
