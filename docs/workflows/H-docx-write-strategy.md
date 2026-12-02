# Workflow H — DOCX write strategy

- Status: complete
- Branch: `wf/h-docx-write-strategy`
- Baseline: `af6429a`
- Crate: `crates/tiangong-docx`

## Problem

The two export paths — a brand-new plain-text package built from the model, and
a fidelity copy that rewrites only changed text nodes of an imported package —
produced correct bytes but shared a weak file strategy:

- both writers used a temporary file plus `persist_noclobber`, so an existing
  destination was refused with `DocxError::TargetExists`. "Save as" over the
  document that was just imported was impossible, even though a fidelity copy is
  rendered from an in-memory package snapshot and never reads the source again;
- the written bytes were never checked before being linked into place: a
  truncated or corrupt payload would have become a valid-looking file;
- there was no single place documenting which failures keep the previous
  destination, and no test proved that a payload failure leaves an existing
  destination byte-identical;
- package-level invariants (content types, relationships, digital signatures)
  were not stated anywhere a caller could find them.

## Approach

### Two payload builders, one file strategy

The in-memory writers stay separate, because the payloads are fundamentally
different:

- `write_new_docx` serializes a fresh minimal package: its own
  `[Content_Types].xml`, a root `_rels/.rels` and `word/document.xml`. It keeps
  no part of an imported package.
- `ImportedDocx::write_fidelity_copy` renders the model back into the source
  main document XML and copies every other part of the source package verbatim,
  so content-type overrides, relationship parts (`_rels/.rels`,
  `word/_rels/document.xml.rels`, …) and all media/styles/theme/settings bytes
  are preserved exactly.

The *file* writers share one private helper, `write_atomic(destination, write)`:

1. `destination_directory` validates the path before anything is created — a
   missing parent directory returns `DocxError::MissingParentDirectory`, a path
   without a file name or an existing directory returns
   `DocxError::InvalidDestination`.
2. `create_temporary_file` creates a sibling temporary file with
   `OpenOptions::new().write(true).create_new(true)`, named
   `.tiangong-<tag>-<pid>-<counter>-<nanos>.tmp`. The pid, a process-wide
   `AtomicU64` counter and wall-clock nanoseconds avoid collisions; create-new
   semantics guarantee that even a colliding name is never reused (the name is
   retried up to 64 times). The file lives in the destination directory, so the
   final move never crosses a volume.
3. The payload builder writes the package into the temporary file. A payload
   error, a write error or a failed `flush`/`sync_all` removes it.
4. The temporary file is re-opened and verified (see below).
5. The verified file is moved over the destination by `replace_destination`.

`write_atomic` is wrapped in a `TemporaryFileGuard` that deletes the temporary
file on every path that does not reach the destination, so no failure mode
leaves it behind.

### What the verification actually checks

`verify_package_file` re-opens the temporary file and asserts:

- the ZIP central directory opens and every entry name is readable, non-empty
  and unique;
- `[Content_Types].xml` and `_rels/.rels` parse with the crate's strict
  package metadata parsers;
- the main document part they resolve to exists, declares
  `application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml`
  and decompresses to non-empty bytes.

The main document XML is **not** parsed again. Verification therefore does not
depend on the importer (no cycle, no second full XML parse on save);
re-importability is proven separately by the integration tests, which run the
public importer over the files both writers produce.

### Replacing the destination

`std::fs::rename` replaces an existing file on Unix (`rename(2)`) and on Windows
(`MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`), so the normal case is a single
atomic rename of a verified file. If the replacement is refused anyway (read-only
or locked destination, a filesystem that does not replace, or a platform where
`rename` does not replace), the fallback is:

1. rename the existing destination to a unique `.tiangong-backup-…` sibling;
2. rename the temporary file into place;
3. delete the backup.

If step 2 fails, the backup is renamed back. Between steps 1 and 2 the
destination does not exist: that is the only non-atomic window in the module,
and it cannot be removed with safe Rust (`ReplaceFileW` needs `unsafe`, which
the crate forbids). Writers inside one process are serialized over this window
by a small `Mutex`; writers in different processes are not coordinated and the
last one to finish wins.

### Same source and destination path

`ImportedDocx` holds the source package bytes in memory. A fidelity save renders
from that snapshot, so writing over the path it was imported from cannot corrupt
the save, and the file is replaced only after the new package verified. Writing
a *new* plain-text package over an imported path is also allowed and simply
discards the original package.

### Failure matrix

| Failure | Temporary file | Existing destination |
| --- | --- | --- |
| Missing destination directory | never created | untouched |
| Invalid destination (no file name, directory) | never created | untouched |
| Fidelity payload rejected (structural edit, foreign model) | never created | untouched |
| Payload validation fails inside the writer (XML-unrepresentable text) | removed | untouched |
| Write / flush / sync error | removed | untouched |
| Verification error on the temporary file | removed | untouched |
| Backup rename fails | removed | untouched |
| Move into place fails after backup rename | removed | restored from backup |
| Backup deletion fails after a successful move | n/a (moved) | replaced; backup may remain |

### Content types, relationships and signatures

- A fidelity copy writes exactly the source package's entry list, so content
  type defaults/overrides and every relationship part are byte-identical. This
  is asserted for both a default and a custom main part name by
  `tests/package_fidelity.rs`.
- The new-DOCX writer emits its own self-consistent `[Content_Types].xml` and
  `_rels/.rels`; re-importing its output is asserted by the new round-trip test.
- OPC XML digital signatures (`_xmlsignatures/…`, `*.sigs`) cover the package
  bytes. A fidelity save copies those parts verbatim but cannot keep the
  signature valid, and this workflow deliberately does **not** attempt to repair
  or re-sign. Import now detects such parts by central-directory name (no
  decompression) and reports a `FidelityWarning`, so the user can be told that
  the signature no longer validates.

## Compatibility

- `write_new_docx`, `write_fidelity_copy`, `write_new_docx_file` and
  `write_fidelity_copy_file` keep their signatures.
- **Behaviour change:** an existing destination is now replaced atomically by
  both file writers; it used to be refused with `DocxError::TargetExists`. The
  variant is kept for source compatibility and is documented as no longer
  produced. This supersedes the sentence in
  [`docs/workflows/B-package-fidelity.md`](B-package-fidelity.md) that says a
  save onto the import path is refused with `TargetExists` (that file belongs to
  workflow B and was intentionally left untouched).
- One variant was added: `DocxError::MissingParentDirectory(PathBuf)`.
  `DocxError::InvalidDestination` now also covers a destination that is an
  existing directory.
- `tempfile` moved from `[dependencies]` to `[dev-dependencies]`: the crate no
  longer uses it at runtime, only the tests do.
- `ImportedDocx::warnings` can now contain one additional message for signed
  packages. The fidelity byte copy is unchanged, so a package without signature
  parts produces exactly the warnings it produced before.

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
| `cargo test --workspace` | 71 passed, 0 failed, 0 ignored (24 lib + 11 `docx` + 1 `editor_docx` + 18 `fidelity` + 3 `office_samples` + 14 `package_fidelity`) |
| `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps` | clean |

New or rewritten coverage:

1. `new_docx_file_output_is_reimportable_and_contains_the_model_text` — writes a
   file, checks the three emitted parts, the escaped text in
   `word/document.xml`, re-imports it with the public importer, and asserts the
   directory holds only the destination.
2. `file_writers_replace_an_existing_destination_without_leaving_temporaries` —
   `write_as_new_docx` over the import path, and a non-DOCX destination replaced
   by a valid package.
3. `a_destination_in_a_missing_directory_is_rejected_and_creates_nothing` — the
   missing directory is reported as `MissingParentDirectory` and a directory
   destination as `InvalidDestination`; nothing is created.
4. `failed_new_docx_write_keeps_the_existing_destination` — XML-unrepresentable
   text fails after the temporary file exists; the previous bytes survive and no
   temporary remains.
5. `concurrent_new_file_writers_leave_one_valid_package` — eight threads write
   the same destination; all succeed, the final file imports, and only one
   directory entry exists (replaces the old single-owner test).
6. `fidelity_save_replaces_an_existing_destination_and_leaves_no_temporary` —
   a stale package at the destination is replaced with a copy that keeps every
   non-main part byte-identical, re-imports with the edit, and leaves no
   temporary/backup file.
7. `fidelity_save_onto_the_import_path_reimports_with_the_edit` — same-path
   save-as: the file changes, every non-main part stays byte-identical, and a
   re-import sees the edit.
8. `failed_fidelity_save_keeps_an_existing_destination_byte_identical` — a
   structural edit (rejected before the temporary file is opened) and an invalid
   text node (rejected inside the writer) both leave the destination
   byte-identical with no temporary file.
9. `fidelity_save_into_a_missing_directory_creates_nothing`.
10. `digital_signature_parts_are_reported_and_copied_verbatim` — the warning is
    present and the signature parts survive byte-for-byte.
11. `import_snapshots_package_bytes_before_the_file_changes_on_disk` was
    rewritten: it still proves the copy comes from the imported snapshot, but it
    now saves onto the import path instead of expecting `TargetExists`.

## Benchmarks

Not run. The change is not on the editing hot path, but it does add one full read
of the written file per save (the verification step) and one `sync_all`. Both are
linear in the output size and far below the cost of building or re-zipping the
package; the crate's benchmark target (`editor_perf`) measures `Editor` calls
only, so it would not observe the difference.

## Known limitations

1. **Non-atomic replacement window.** The fallback (backup rename → move →
   delete backup) leaves a short interval in which the destination name does not
   exist. It is only entered when the platform refuses a direct replace, but it
   is real and cannot be closed without `ReplaceFileW` (`unsafe`). A crash or
   power loss inside it leaves the original bytes at the `.tiangong-backup-…`
   name rather than at the destination.
2. **The fallback path is not exercised on this machine.** Rust's
   `std::fs::rename` passes `MOVEFILE_REPLACE_EXISTING` on Windows, so replacing
   an existing destination took the direct rename path in every test. The backup
   branch is covered by inspection only; a read-only or locked destination makes
   *both* renames fail, so it produces the documented "destination left
   unchanged" error rather than exercising the success path.
3. **Digital signatures are not repaired.** A signed package keeps its signature
   parts but the signature no longer validates after any rewrite. Detecting the
   parts relies on naming (`_xmlsignatures/`, `*.sigs`); a producer using another
   location is not reported.
4. **Backup deletion is best effort.** If the backup cannot be removed after a
   successful move (for example because another process still holds it open),
   the save still reports success and a `.tiangong-backup-…` file stays next to
   the destination.
5. **Verification is structural, not semantic.** It does not parse the main
   document XML, does not check Strict versus Transitional conformance, and does
   not open the result in Word or WPS (Office automation is unavailable here; see
   workflow D). Re-importability is covered by tests only.
6. **Cross-process races are not coordinated.** Two processes saving to the same
   path are last-writer-wins; the lock only serializes writers inside one
   process.
7. **Durability.** The temporary file is `sync_all`-ed before the move, but the
   containing directory is not flushed (std has no portable API), so the rename
   itself is not guaranteed to be durable across a power loss.

## Affected files

- `crates/tiangong-docx/src/docx.rs` — hardened `write_atomic` file strategy,
  destination validation, verification, backup-based replacement, signature-part
  detection at import.
- `crates/tiangong-docx/src/fidelity.rs` — `FidelityWarning::new` is now
  crate-visible so import can report signature parts.
- `crates/tiangong-docx/src/lib.rs` — crate documentation for the two strategies.
- `crates/tiangong-docx/Cargo.toml` — `tempfile` moved to dev-dependencies.
- `crates/tiangong-docx/tests/docx.rs` — new-DOCX file round-trip, replacement,
  missing-directory, failure and concurrency tests.
- `crates/tiangong-docx/tests/package_fidelity.rs` — fidelity replacement,
  same-path save-as, failure matrix, missing-directory and signature tests.
- `docs/workflows/H-docx-write-strategy.md` — this report.
