# Workflow K — PPTX read-only import and fidelity

- Status: complete (read-only tranche)
- Branch: `wf/k-pptx-readonly`
- Baseline: `a923f5f`
- Crate: `crates/tiangong-pptx` (new workspace member)

## Problem

The project could import, edit and fidelity-write DOCX, and import XLSX
read-only, but had no presentation entry point. Opening a `.pptx` needs an
importer that is independent of any UI, never writes to the source and keeps
the original package so a later editable tranche can reuse unmodified parts.
It must also be honest about everything it does not model (pictures, charts,
SmartArt, OLE objects, media, VBA, comments) instead of failing or silently
dropping it.

## Scope

Workflow K delivers a read-only PPTX (PresentationML/OPC) importer:

- the presentation part, slide size (`p:sldSz`, EMU), slide order from
  `p:sldIdLst`, the slide masters, the notes master and the presentation theme;
- slides with their hidden flag (`p:sld/@show="0"`), z-ordered shapes, notes
  and relationships;
- shapes: text boxes/autoshapes (`p:sp`) with id, name, placeholder type and
  index, preset geometry, transform and text body; pictures (`p:pic`) with the
  blip relationship id and resolved media part; groups (`p:grpSp`) with nested
  children; graphic frames (`p:graphicFrame`) classified as chart, table,
  SmartArt or OLE object with their relationship id and target part; any other
  shape as an unsupported marker with id, name and geometry;
- text bodies: paragraphs with level and alignment, runs with bold, italic,
  size (hundredths of a point), color and Latin typeface; `<a:br>` line breaks
  and `<a:fld>` fields;
- the slide → layout → master → theme chain per slide, the master background,
  and the theme color scheme and major/minor Latin typefaces;
- notes: speaker text from the notes body placeholder, slide-number
  placeholders flagged instead of imported, notes-master relationship recorded;
- preserved parts for everything unmodelled, with deterministic warnings.

No file is written. The package bytes are an in-memory snapshot.

## Public API

Entry points:

- `import_pptx<R: Read + Seek>(reader) -> Result<ImportedPptx, PptxError>`
- `import_pptx_file(path) -> Result<ImportedPptx, PptxError>`

`ImportedPptx`:

- `package() -> &[u8]` — the exact input bytes, retained for a future fidelity
  writer;
- `presentation() -> &Presentation`, `into_presentation() -> Presentation`;
- `source_path() -> Option<&Path>`;
- `warnings() -> &[PptxWarning]`;
- `preserved_parts() -> &[PreservedPart]`.

`Presentation`: `main_part()`, `slide_size()`, `slides()`, `slide(index)`,
`masters()`, `notes_master()`, `theme()`, `relationships()`.

`Slide`: `index()` (zero-based presentation order), `part_name()`, `name()`,
`hidden()`, `shapes()`, `notes()`, `relationships()`, `layout()`,
`layout_part()`, `master_part()`, `text()`.

`Shape` is an enum with `AutoShape(AutoShape)`, `Picture(Picture)`,
`Group(GroupShape)`, `GraphicFrame(GraphicFrame)` and
`Unsupported(UnsupportedShape)`. Common accessors: `common()`, `id()`,
`name()`, `placeholder()`, `transform()`, `kind()`, `text_body()`.

- `AutoShape`: `preset()`, `text()`.
- `Picture`: `blip_relationship_id()`, `media_part()`.
- `GroupShape`: `children()`.
- `GraphicFrame`: `kind() -> &GraphicFrameKind`, `uri()`,
  `relationship_id()`, `target_part()`.
- `UnsupportedShape`: `element()` (qualified element name as written).

`ShapeCommon`: `id()`, `name()`, `placeholder()`, `transform()`.

`Transform`: `offset()`, `extent()`, `rotation()` (1/60000 degree), plus `x()`,
`y()`, `width()`, `height()`. `Emu` is a newtype over `i64`.

`TextBody`: `paragraphs()`, `is_empty()`, `text()`. `Paragraph`: `level()`,
`alignment()`, `runs()`, `text()`. `Run`: `kind()`, `text()`, `properties()`.
`RunProperties`: `bold()`, `italic()`, `size()`, `color()`, `font()`.

`Notes`: `part_name()`, `paragraphs()`, `text()`, `has_slide_number()`,
`relationships()`.

`LayoutRef`: `part_name()`, `name()`, `master_part()`, `theme_part()`.
`MasterRef`: `part_name()`, `name()`, `theme_part()`, `layout_parts()`,
`background()`. `NotesMasterRef`: `part_name()`, `name()`, `theme_part()`.

`Theme`: `part_name()`, `name()`, `colors()`, `major_font_latin()`,
`minor_font_latin()`. `ThemeColors`: `entries()`, `get(slot)`.

`PptxRelationship`: `id()`, `relationship_type()`, `target()`,
`target_mode()`, `kind() -> &PptxRelationshipKind`.

`PreservedPart`: `part()`, `kind() -> &PreservedPartKind`, `scope()`.

Errors: `PptxError` with `Io`, `InvalidZip`, `InvalidXml { part, reason }`,
`InvalidPackage { part, reason }`, `MissingMainDocumentRelationship`,
`UnsupportedContentType`, `MissingPart { part }`,
`InvalidShapeGeometry { part, reason }` and `UnsupportedFeature`. `Display` and
`std::error::Error` are implemented. `UnsupportedFeature` is reserved; the
current importer reports unsupported content as warnings instead of errors.

Warnings: `PptxWarning::message()`, ordered deterministically per package.

## Part resolution

1. `[Content_Types].xml` is read and parsed (Defaults plus Overrides).
2. `_rels/.rels` must contain exactly one internal `officeDocument`
   relationship (transitional or strict namespace). None means
   `MissingMainDocumentRelationship`; several means `InvalidPackage`.
3. The target is resolved against the package root (absolute `/…` targets and
   `..` segments are normalized; escaping the root is an error). The declared
   content type must be a presentation main type (`presentation.main+xml`,
   `presentation.macroEnabled.main+xml`, `template.main+xml`,
   `template.macroEnabled.main+xml`, `slideshow.main+xml`,
   `slideshow.macroEnabled.main+xml`), otherwise `UnsupportedContentType`.
   Macro-enabled, template and slideshow main types import with a warning.
4. The presentation part is parsed for `p:sldSz`, `p:sldIdLst`,
   `p:sldMasterIdLst` and `p:notesMasterIdLst`. Every `r:id` is resolved
   through the presentation relationships part derived from the main part name
   (`ppt/_rels/presentation.xml.rels`, or `custom/_rels/pres.xml.rels`).
   A missing relationships part while slides are declared is `MissingPart`; a
   declared slide id with no relationship is `InvalidPackage`.
5. Each slide is read from its resolved part. Its own relationships part
   (derived from the slide part name) supplies the layout, notes slide and
   preserved media/chart/diagram/OLE relationships.
6. A layout is read for `p:cSld/@name`; its relationships part supplies the
   master part. The master's relationships supply its theme and layout parts.
   A layout that is declared but absent produces a warning and no chain, not an
   error (documented choice: the slide content is still readable).
7. Themes and notes masters are resolved by relationship type, never by name.
8. A missing slide part is `MissingPart`. Optional parts (notes, layouts,
   masters, themes) that are missing or malformed are warnings.

`resolve_part_target` does not percent-decode names; a part name with
percent-encoded characters is used as written.

## Text and geometry conventions

- `<a:br>` becomes a run of `RunKind::LineBreak` whose text is `"\n"`, so
  concatenating run texts (or calling `Paragraph::text`) reproduces the visible
  paragraph text.
- `<a:fld>` becomes `RunKind::Field { field_type }` with its current `a:t`
  text; fields are not recomputed.
- Groups are **not flattened**: `GroupShape::children()` keeps the nested
  shapes with their own transforms. Flattening would require converting
  coordinates through `a:chOff`/`a:chExt`, which is an editing operation.
- An unsupported shape keeps its element marker, id, name and transform, and
  produces a warning. No raw XML byte range is kept: parsing is tree based, so
  a range would be an approximation, and the package snapshot already holds the
  exact bytes. A future editing tranche can re-read the element by id.
- Malformed geometry (`a:off`/`a:ext` that is present but not an integer, or a
  negative extent) fails with `InvalidShapeGeometry` rather than silently
  moving the shape. Absent geometry is not an error: placeholders legitimately
  inherit it.
- Text size is exposed in hundredths of a point (`sz="1800"` is 18 pt), exactly
  as DrawingML stores it.

## Size caps

Caps are enforced twice: against the uncompressed size declared in the ZIP
central directory and against the bytes actually decompressed. Exceeding a cap
returns `InvalidPackage` naming the part. Preserved media is never
decompressed; a declared size above the media guidance only produces a
warning.

| Part | Cap |
| --- | --- |
| `[Content_Types].xml` | 1 MiB |
| any `.rels` part | 1 MiB |
| presentation part | 16 MiB |
| one slide | 64 MiB |
| one slide layout | 64 MiB |
| one slide master | 64 MiB |
| one notes slide | 64 MiB |
| notes master | 64 MiB |
| one theme | 16 MiB |
| one preserved media part | 256 MiB (declared size, warning only) |

XML parsing is additionally bounded: at most 256 levels of nesting and
1,000,000 elements per part, no DOCTYPE and no processing instructions. The
constants are public in `tiangong_pptx::limits`.

## Warnings

- macro-enabled presentation main types and VBA project parts (never executed);
- embedded OLE object, ink, comment and external-link parts (preserved, not
  imported or resolved);
- pictures and slide media/chart/diagram/OLE relationships (parts preserved,
  contents not parsed), including the first preserved part name;
- chart, table, SmartArt and OLE graphic frames (preserved, not parsed);
- unsupported shape elements such as connectors and `mc:AlternateContent`;
- a shape that references an undeclared relationship;
- notes parts that are missing or malformed, and notes slide-number
  placeholders (flagged, not imported as speaker text);
- layouts, masters and themes that are declared but missing or malformed;
- a slide size that is not a pair of integers;
- presentation template/slideshow main types imported as ordinary
  presentations;
- slide transitions and animations (inline XML, preserved but not imported);
- preserved media declared above the 256 MiB guidance.

## Verified

All tests build synthetic packages in memory with the `zip` crate and literal
XML parts. `crates/tiangong-pptx/tests/pptx.rs` has 15 tests and covers:

1. a minimal presentation: slide size, one text box with two paragraphs and
   three runs (bold/italic/size/color/font), alignment, level, line break,
   position/size and text round-trip;
2. multiple slides in presentation order, a hidden slide, and z-order of
   shapes;
3. a picture resolving `r:embed` to `ppt/media/image1.png`, the recorded
   relationships and preserved part, its warning, and snapshot equality;
4. a group with two children kept nested, with group and child transforms;
5. a chart graphic frame recorded as preserved with its relationship target and
   warning; the chart part is deliberately invalid XML and is never parsed;
6. a notes slide with speaker text, a flagged slide-number placeholder, the
   notes-master relationship, and the presentation notes master plus its theme;
7. the slide → layout → master → theme chain, master background, theme colors
   (`dk1`, `dk2`, `accent1`, `accent6`, 12 slots) and major/minor fonts;
8. custom presentation, slide, layout and master part names resolved through
   relationships;
9. malformed packages: not a ZIP, truncated ZIP, missing `officeDocument`,
   non-presentation root, truncated presentation XML, missing slide part,
   missing presentation relationships, oversized `[Content_Types].xml`, a
   missing layout part (warning, no chain) and invalid shape geometry;
10. macro-enabled content type plus VBA, embedded OLE, ink, comment and
    external-link parts, and a video relationship, all warned and preserved;
11. an unsupported connector shape and a table graphic frame, both preserved
    with markers and warnings;
12. byte-identical package snapshot verified with SHA-256;
13. file import recording the source path and keeping the snapshot;
14. well-formedness of every synthetic XML fixture with `roxmltree`, plus the
    relationships-part naming rule;
15. a slide with `p:transition` and `p:timing`, preserved with a warning.

Existing workspace tests remain green: 132 before this branch, 147 after
(`tiangong-docx` 119, `tiangong-pptx` 15, `tiangong-xlsx` 13).

## Untested

- No real PowerPoint, WPS or LibreOffice file was opened; there is no Office
  installation in the build environment. Every fixture is synthetic and
  deliberately small.
- Files produced by other producers (Keynote exports, Google Slides exports,
  strict OOXML packages) are expected to work but were not exercised.
- No performance or memory benchmark was run; only the per-part caps and the
  XML depth/element bounds protect the importer.
- Percent-encoded part names, external slide targets and encrypted packages
  were not exercised. Encrypted packages are not ZIP files and fail as
  `InvalidZip`.
- SmartArt, OLE object and ink relationships are exercised through package
  parts and relationship types, but no SmartArt XML was parsed (by design).

## Known limitations

- Read-only: there is no writer and `ImportedPptx` exposes no save method. The
  snapshot exists so a later tranche can write a fidelity copy.
- Only the DrawingML basics are decoded. Theme fill/effect/format schemes,
  colors transformed by `a:lumMod`/`a:tint`, text bullets, line and fill
  styles, animations and transitions stay in the snapshot.
- Theme colors are exposed as text slots; no color math or theme resolution is
  performed on run colors (a `schemeClr` run color is a reference, not an RGB
  value).
- Layout and master shapes are not imported; only their names, backgrounds,
  relationship lists and theme part are exposed.
- Table cells, chart data and SmartArt text are not imported.
- Notes text comes from the notes body placeholder only; other notes shapes
  (slide number, header/footer, date) are flagged or ignored.
- Slide numbers, fields and `<a:fld>` values are not recomputed.
- Externally linked images (`r:link` instead of `r:embed`) are not resolved; the
  picture is still imported and its relationship is listed.
- Hidden slides are imported normally and only flagged; they are never skipped.
- Comments are only found by package part scan (`ppt/comments/`,
  `commentAuthors.xml`); comment text is not parsed.

## Preservation guarantees for a future fidelity/editing tranche

`ImportedPptx::package()` is byte-identical to the input, verified with
SHA-256. In particular these parts are never rewritten and are candidates for a
fidelity writer:

- `[Content_Types].xml`, `_rels/.rels`, every `.rels` part;
- the presentation part, all slide, layout, master and notes parts;
- `ppt/theme/`, `ppt/media/`, `ppt/charts/`, `ppt/diagrams/`,
  `ppt/embeddings/`, `ppt/ink/`, `ppt/comments/`, `ppt/commentAuthors.xml`,
  `ppt/externalLinks/`, `ppt/vbaProject.bin`;
- `docProps/` and every other part in the archive.

Because the importer never mutates the snapshot, a fidelity write can copy
these parts byte for byte, which is what "未支持对象原样保留" requires.

## Validation

Commands run from the worktree with
`RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`:

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps`
