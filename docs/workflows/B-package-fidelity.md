# Workflow B — OPC package-level fidelity

- Status: complete
- Branch: `wf/b-package-fidelity`
- Baseline: `a9725fd`
- Crate: `crates/tiangong-docx`
- Scope: tests and documentation only; no `src` file was modified.

## Problem

Fidelity save-as is only worth its name if the rest of the OPC package survives
it. The existing tests in `crates/tiangong-docx/tests/fidelity.rs` prove that a
few parts (`[Content_Types].xml`, `_rels/.rels`, `word/_rels/document.xml.rels`,
`word/styles.xml`, one PNG) are unchanged and that edited text lands in the
right `<w:t>`. They do not prove the package-level contract:

- there were no header/footer parts, no theme, no `docProps` and no non-image
  media in the fixtures, so a regression that rewrote or dropped those parts
  would not have been noticed;
- the "unchanged parts" assertion lived in the same test as the text-edit
  assertion, so a fixture that silently stopped containing a part family could
  weaken it without failing;
- the ZIP container itself (entry order, per-entry compression method) was never
  inspected;
- main-document resolution through `_rels/.rels` + `[Content_Types].xml` was
  tested for import but never for a *fidelity save* of a custom part name;
- nothing checked that an import is a snapshot of the bytes that were read, or
  that the failure paths leave no output file behind.

## Approach

One new integration test binary, `crates/tiangong-docx/tests/package_fidelity.rs`,
builds a realistic package in memory (13 parts written in a producer-like order:
content types, root relationships, `docProps/core.xml`, `docProps/app.xml`, the
main document, its relationships, styles, theme, settings, header, footer, a PNG
and a JPEG, plus a drawing, a table, a field and an empty paragraph in the body)
and drives the public API only (`import_docx`, `import_docx_file`, `Editor`,
`write_fidelity_copy`, `write_fidelity_copy_file`).

Every fixture asserts its own preconditions (each covered part family is present,
the entry table really mixes stored and deflated entries, the main part really
changed) so a test cannot pass trivially after the fixture drifts.

Coverage map:

1. `every_non_main_part_is_byte_identical_after_a_fidelity_save` — edits one
   paragraph, saves to a file, then compares SHA-256 per part for every entry
   except the main document, asserts the entry list is identical, and asserts an
   explicit list of 12 part names (media, `word/_rels`, styles, theme, settings,
   header, footer, `docProps`, `[Content_Types].xml`, `_rels/.rels`) is present
   in the fixture and unchanged. Also asserts the source file is untouched and
   the copy reopens to the edited text.
2. `only_the_text_node_of_the_edited_paragraph_changes` — an `Editor` replaces
   graphemes `0..8` of the normal paragraph; the output main part must equal the
   source main part with exactly that one text node substituted, the original
   text must be gone, and the heading, drawing, table, field and section
   references must survive verbatim.
3. `custom_main_document_part_name_is_resolved_and_rewritten` — the main part is
   `word/custom/main-document.xml`, referenced from `_rels/.rels` (with a `./`
   prefix, exercising target normalization) and declared by a content-type
   `Override`. The save rewrites that part in place, invents no
   `word/document.xml`, and keeps every other part identical.
   `custom_main_document_part_without_a_content_type_override_is_rejected` shows
   the same package fails with `UnsupportedContentType("application/xml")` when
   the `Override` points elsewhere, because the `xml` default then applies.
4. `zip_entry_order_and_compression_methods_are_preserved` — the fixture stores
   `[Content_Types].xml`, the main part, the theme and the header and deflates
   the rest; after an edit the output must have the same entry order and the
   same `CompressionMethod` per entry, and the main part must really have been
   rewritten in that run.
5. `import_snapshots_package_bytes_before_the_file_changes_on_disk` — imports
   from a file, overwrites that file with a different package, then saves to a
   second path. The copy must reflect the originally imported bytes (and no
   `REPLACED ON DISK` text), every non-main part must still match the original
   hashes, and the source file on disk keeps its new content. The earlier
   "refuse to write onto the import path" rule was superseded by workflow H
   (see [H-docx-write-strategy.md](H-docx-write-strategy.md)): writing onto the
   import path is now allowed and replaces it atomically from the in-memory
   snapshot.
6. `import_error_cases_report_specific_variants_and_create_no_output` — not a
   ZIP (`InvalidZip`), truncated ZIP (`InvalidZip`), no officeDocument
   relationship (`MissingMainDocumentRelationship`), two officeDocument
   relationships (`InvalidPackage` for `_rels/.rels` mentioning "multiple
   officeDocument"), mismatched element nesting in the main XML (`InvalidXml`
   for `word/document.xml`) and an unclosed document (`InvalidPackage`); no file
   is ever created in the working directory.
   `failed_fidelity_writes_create_no_target_file` covers the write side:
   a structural edit (`UnsupportedFidelityEdit`) and XML-unrepresentable text
   (`InvalidText { paragraph: 1, run: 0 }`) both leave neither a target nor a
   temporary file.

## Compatibility

- No public API, error type, or on-disk format changed. Only test and doc files
  were added; `src/` is byte-identical to the baseline.
- New `.rs` file carries the standard 4-line SPDX/Copyright header.
- Tests use `tempfile::tempdir()` and in-memory `Cursor` packages only: no
  desktop paths, no `target/acceptance` dependency, no network.
- `cargo fmt`, `cargo clippy -D warnings` and the rest of the workspace suite
  are unaffected.

## Tests

Required environment (LLVM-MinGW shim for libgcc):

```sh
export RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'
```

Commands and observed results:

| Command | Result |
| --- | --- |
| `cargo fmt --all -- --check` | clean, no diff |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean, no warnings |
| `cargo test --workspace` | 47 passed, 0 failed, 1 ignored (13 lib + 8 `docx` + 1 `editor_docx` + 17 `fidelity` + 8 `package_fidelity`; 1 ignored in `package_fidelity`) |
| `cargo test -p tiangong-docx --test package_fidelity` | 8 passed, 0 failed, 1 ignored in ~0.06 s |
| `cargo test -p tiangong-docx --test package_fidelity -- --ignored` | 1 failed, as documented below (`source_zip_archive_comment_is_preserved`) |

## Benchmarks

n/a — this change adds tests and documentation only and does not touch a code
path on the hot path. The fixture packages are tens of kilobytes and the whole
new binary runs in well under a tenth of a second.

## Known limitations

1. **Dropped ZIP archive comment (real kernel gap, not patched).** Ignored test:
   `source_zip_archive_comment_is_preserved`
   (`#[ignore = "known kernel gap: write_faithful_package never copies the source ZIP archive comment"]`).
   `write_faithful_package` builds a fresh `ZipWriter` and never calls
   `set_comment`, so a source package whose end-of-central-directory record has a
   comment loses it — even when the model is unchanged and the main part is
   raw-copied. Measured on a fixture with a 20-byte comment: source package 908
   bytes, output 888 bytes, output comment empty, while all parts stay
   byte-identical. DOCX consumers ignore the archive comment, so this does not
   affect rendering; it is listed here because "package fidelity" is the claim.
   The test is written as a normal assertion and starts passing once the writer
   copies the comment.
2. Other container metadata (per-entry extra fields such as NTFS timestamps, the
   "version needed" and internal/external attribute bits of the rewritten main
   entry) is regenerated for the main part, because the changed part is written
   with a fresh local header. Entry order, compression method, modification time
   and Unix mode are preserved; the remaining fields are not asserted here
   because the `zip` API used by the crate cannot set them explicitly.
3. Part names are matched case-sensitively, so a producer that writes
   `Word/Document.xml` in the archive while the relationship says
   `word/document.xml` would not be found. Out of scope for this workflow; it is
   an import-resolution question, not a fidelity-save one.
4. These tests verify bytes, not that Word/WPS reopen the result. Office
   automation is unavailable on this machine (see the project memory note), so
   no real-application acceptance was performed.

## Affected files

- `crates/tiangong-docx/tests/package_fidelity.rs` (new, 9 tests: 8 passing,
  1 ignored with the reason above)
- `docs/workflows/B-package-fidelity.md` (new, this report)
