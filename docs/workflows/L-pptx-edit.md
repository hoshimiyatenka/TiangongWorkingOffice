# Workflow L — PPTX fidelity editing

- Status: complete (local validation only; no PowerPoint or WPS file was opened)
- Branch: `wf/l-pptx-edit`
- Baseline: `31ef937` (`integration/phase3-gh`, 287 tests)
- Crate: `crates/tiangong-pptx` (no new dependency; `Cargo.toml` dependency list and `Cargo.lock` are unchanged)

## Problem

The PPTX importer (workflow K) is read-only and the session layer refuses a
presentation save. A user could open a deck and read it, but not change a title,
move a shape, fix the slide order or replace a logo and still get a file that
PowerPoint and WPS open without a repair prompt. The DOCX line already solved
this problem with a fidelity writer: snapshot the package, rewrite only the
parts an edit touched, copy every other part byte for byte. This tranche brings
the same discipline to PresentationML.

## Scope

Delivered:

- text replacement inside shape text runs (`a:t`);
- text-box basic properties through the shape transform: position (`a:off`),
  size (`a:ext`) and rotation (`a:xfrm/@rot`);
- slide delete, reorder and duplicate (an existing slide is duplicated; a blank
  slide or a new layout is **not** supported);
- picture image replacement by replacing the referenced media part's bytes;
- master/layout/theme/notes preservation: those parts are never written and are
  asserted byte-identical after an edit session;
- fidelity save-as (`PptxEditor::package`, `save_to`, `save_to_file`) with an
  atomic file writer;
- read-only handling with `Unsupported` errors and warnings for charts,
  SmartArt, OLE objects, tables, connectors, group transforms, animations and
  transitions.

Not delivered (documented follow-ups):

- a session-layer save path: `tiangong-session` still returns
  `UnsupportedSave` for presentations. The effective edit model a session would
  have to hold (current slide order, pending part edits, undo) is larger than
  this tranche, and `tiangong-docx`/`tiangong-session` are owned by other work.
  The editor is a library type; a session can adopt it additively later.
- creating a new blank slide, editing placeholders, notes text, tables,
  charts, SmartArt, OLE objects, animations and transitions;
- text replacement across run boundaries (see the policy below);
- image transcoding or validation (only a non-empty check);
- writing a `.pptm` VBA project (the macro part is preserved, never edited).

## Public API

```rust
PptxEditor::open(imported: ImportedPptx) -> Result<PptxEditor, PptxEditError>
PptxEditor::open_package<R: Read + Seek>(reader) -> Result<PptxEditor, PptxEditError>
PptxEditor::open_file(path) -> Result<PptxEditor, PptxEditError>
```

Read side: `source() -> &ImportedPptx`, `warnings() -> &[PptxWarning]` (import
warnings plus the editor's read-only scope notice), `slide_count()`,
`slide_part(index) -> Option<&str>`, `shape_ids(slide_index)`,
`shape_editability(slide_index, shape_id) -> ShapeEditability`.

Edits:

```rust
replace_text_in_shape(slide_index, shape_id, search, replacement) -> usize
replace_text_in_slide(slide_index, search, replacement) -> usize
replace_text_in_presentation(search, replacement) -> usize
edit_shape_geometry(slide_index, shape_id, ShapeGeometryEdit) -> ()
set_shape_position(slide_index, shape_id, Point) -> ()
set_shape_size(slide_index, shape_id, Size) -> ()
set_shape_rotation(slide_index, shape_id, rotation: i32) -> ()
delete_slide(index) -> ()
move_slide(from, to) -> ()
duplicate_slide(index) -> usize   // index of the copy
replace_picture_image(slide_index, shape_id, bytes: &[u8]) -> ()
```

Save:

```rust
package() -> Result<Vec<u8>, PptxEditError>
save_to<W: Write>(writer) -> Result<(), PptxEditError>
save_to_file(destination) -> Result<(), PptxEditError>
write_fidelity_copy<W: Write>(writer) -> Result<(), PptxEditError>       // alias
write_fidelity_copy_file(destination) -> Result<(), PptxEditError>      // alias
```

`ShapeGeometryEdit` is a `Copy` builder: `new()`, `with_offset`, `with_extent`,
`with_rotation`, plus accessors. Every operation returns
`Result<_, PptxEditError>`; a refused operation leaves the editor unchanged.

## Save algorithm

1. `package()` opens the retained snapshot and copies every entry with
   `raw_copy_file`, so unchanged entries keep their exact bytes, compression
   method, timestamp, permissions and the archive comment.
2. An entry the editor rewrote is written with its original compression method
   and metadata and its new bytes; a part that still starts with a UTF-8 BOM
   gets its BOM back. Only these parts can ever differ:
   - the presentation part (`p:sldIdLst` only, for delete/reorder/duplicate);
   - its relationship part (delete/duplicate);
   - `[Content_Types].xml` (delete/duplicate);
   - edited slide parts (text, geometry edits — media replacement does not
     touch the slide);
   - duplicated slide parts and their relationship parts;
   - media parts whose bytes were replaced;
   - parts that exist only for a deleted slide (slide, slide rels, notes,
     notes rels) are omitted.
3. Parts added by a duplicate are appended with deflate compression.
4. The built bytes are re-imported through `import_pptx`, so an invalid result
   is an error and never reaches a writer.
5. `save_to_file` builds and verifies in memory, creates a unique temporary
   file (`.tiangong-write-<pid>-<counter>-<nanos>.tmp`) next to the destination,
   writes, flushes, syncs, re-imports it from disk, and renames it over the
   destination. A rename that cannot replace an existing file falls back to a
   backup sibling and restores it on failure; every failure path removes the
   temporary file.

## Text policy

- Only the content of `<a:t>` elements is replaced. Run properties (`a:rPr`),
  paragraph properties (`a:pPr`), line breaks (`a:br`), fields (`a:fld`),
  geometry, drawing markup and every byte outside the replaced text node stay
  as written, including entity spelling in untouched text.
- A match must lie inside **one** `<a:t>`. An occurrence split across two runs
  or two text nodes is not replaced, runs are never merged, and the count
  reports only replacements that happened. This keeps formatting predictable:
  replacing text can never silently move half a word into another run.
- `replace_text_in_slide` and `replace_text_in_presentation` apply the same
  rule per text node and skip non-text shapes; the per-shape entry point refuses
  them with `Unsupported`.
- Replacement text is escaped (`&`, `<`, `>`; quotes are ordinary content) and
  characters XML 1.0 cannot represent are rejected with `InvalidText`.
  An empty search string is rejected; an empty replacement deletes text.

## Geometry policy

- Only `p:sp` (text/autoshape) and `p:pic` (picture) are editable.
- Only `a:off/@x|@y`, `a:ext/@cx|@cy` and `a:xfrm/@rot` are rewritten. If the
  transform, `a:off` or `a:ext` is absent (placeholders inherit geometry), the
  edit is refused instead of inventing coordinates.
- Coordinates are slide EMU for a top-level shape. A shape inside a group is
  refused with `GroupChildGeometry`: its coordinates belong to the group's
  `a:chOff`/`a:chExt` space, and a slide-level offset would silently mean
  something else.
- Group transforms, connectors, graphic frames (tables, charts, SmartArt, OLE)
  and unsupported shape elements are refused with `Unsupported`.
- Negative extents are refused.

## Slide policy

- **Delete** requires at least two slides. The `p:sldId`, presentation
  relationship, slide part, slide relationship part, notes part, notes
  relationship part and the content-type overrides of those parts are removed.
  A slide that any other `.rels` part still references is refused with
  `SlideReferenced`. Media and other parts reachable from the deleted slide are
  left untouched (other slides may share them). Deleting a slide removes its
  notes with it.
- **Reorder** rewrites only the content of `p:sldIdLst`: the existing
  `p:sldId` elements are copied in their original spelling in the new order.
  Presentation relationships, content types and every slide part stay
  byte-identical (asserted by a test).
- **Duplicate** copies the slide part under a new name (`ppt/slides/slideN.xml`
  in the source directory), inserts the copy directly after the source, and
  allocates a new numeric `p:sldId` and a new presentation relationship id.
  Relationship ids inside the copy are renumbered above the source's ids and
  every `r:embed`/`r:id`/`r:link` reference in the copied markup is remapped, so
  no id is shared between the two parts; targets are unchanged, so the copy
  shares the layout and images, and a content-type override resolves the copy
  with the source's content type. The notes-slide, comments and comment-author
  relationships are dropped so two slides never edit the same notes part. A new
  blank slide is not supported.

## Image policy

`replace_picture_image` follows the picture's `r:embed` relationship to its
internal media part, requires an `image` relationship and an existing part, and
replaces only that part's bytes. The slide markup, the relationship and the
drawing effects are untouched, and a shared media part is updated for every
picture that references it. The caller must supply bytes of the same format as
the part's extension (content types are resolved by extension); the only check
is that the payload is non-empty. No decoding, transcoding or dimension check is
performed.

## Read-only structures

Never written: slide masters, slide layouts, themes, notes masters, notes parts
(unless deleted with their slide), charts, SmartArt diagram parts, OLE parts,
media other than replaced bytes, VBA, ink, comments, external links, animations
(`p:timing`) and transitions (`p:transition`). An edit that targets a chart,
SmartArt, OLE object, table or connector shape is refused with
`Unsupported`; slide-level text edits leave `p:timing`/`p:transition` bytes
untouched (asserted by a test). `warnings()` keeps every import warning (for
example "the chart part … is preserved") and adds the editor scope notice.

## Tests

`crates/tiangong-pptx/tests/pptx_edit.rs` (15 tests) and three unit tests in
`src/atomic.rs`:

- text replacement changes one `<a:t>`, keeps `rPr`/`pPr` and every other part
  identical, escapes `&`/`<`/`>` and round-trips quotes;
- the single-`<a:t>` policy: "Hello" split as "Hel"+"lo" is not replaced, runs
  are not merged, a match inside one run is replaced;
- geometry edits change only the transform attributes, re-import geometry
  matches, group children and untracked placeholders are refused;
- delete removes the slide/rels/notes/content-type entries and keeps every
  other part byte-identical; the last slide and a referenced slide are refused;
- reorder changes only `p:sldIdLst` (prefix/suffix bytes, rels and content types
  hashed unchanged);
- duplicate allocates a new part name, new slide id and new relationship id,
  renumbers the copied relationships and remaps their references, inserts after
  the source, does not share notes, and re-imports with the text twice;
- image replacement changes only the media entry, re-import still resolves the
  picture, empty bytes are refused;
- chart/table/picture text edits and chart geometry edits are `Unsupported`;
  import warnings are retained;
- transitions/animations survive a text edit byte for byte;
- a changed part keeps its BOM;
- save-to-file replaces the destination atomically, leaves no `.tiangong-*`
  file, and a missing parent or directory destination leaves the previous bytes
  alone; unit tests inject a failing payload writer and an invalid payload to
  prove destination preservation and temporary-file cleanup;
- master, layout, theme, notes master and notes part hashes are unchanged across
  a session of text + geometry + duplicate + reorder + image + delete; every
  pre-existing `pptx.rs`/`security.rs` test still passes.

## Verified vs untested

Verified locally: `cargo fmt --check`, `cargo clippy --workspace --all-targets
- -D warnings`, `cargo test --workspace`, `RUSTDOCFLAGS=-D warnings cargo doc`,
all on Windows with the repository's mingw shim. Every fixture is a synthetic,
hand-built package; re-importing the saved bytes proves container and XML
validity, not fidelity in a real consumer.

Untested: no PowerPoint or WPS was available on this machine (the build notes
record that Word/WPS automation fails here with `0xFFF40005`), so no real
application opened a saved deck and no real Office-authored sample was used. No
`.pptx` containing charts, SmartArt, OLE, animations, VBA, ink or strict OOXML
was edited end to end. No rendering comparison was made.

## Known limitations

- Saving rewrites the container: parts are byte-identical, the ZIP container is
  not (a save with no edits can produce a different file with identical parts).
- XML digital signatures are copied but not repaired; any rewritten part
  invalidates them.
- Text replacement is not a document-wide find/replace across runs; a phrase
  split by PowerPoint into multiple runs is not found.
- `p:sldIdLst` reordering drops the whitespace between `p:sldId` elements.
- Duplicate drops the notes and comments relationships of the copy; there is no
  blank-slide or layout-selection path.
- Image replacement trusts the caller's format; a PNG written over a JPEG part
  name is not detected.
- Deleting a slide leaves orphaned media and any non-notes parts only it
  referenced (they stay byte-identical, which keeps shared media safe).
- Hot points, comments, ink annotations, custom shows and sections that mention
  a deleted slide id are not rewritten.
