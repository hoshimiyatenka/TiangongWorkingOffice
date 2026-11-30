# 工作流 R，安全和鲁棒性

- Status: complete (local validation only; no network, no dependency change)
- Branch: `wf/r-security`
- Baseline: `f5fc46b` (`integration/phase3-gh`, 178 tests)
- Crates: `tiangong-docx`, `tiangong-xlsx`, `tiangong-pptx`
- New dependencies: none. `Cargo.toml` and `Cargo.lock` are unchanged.

## Problem

The three importers were written for well-formed Office packages. Their
behaviour on hostile input had never been audited, so the following questions
had no answer in code or in a test:

- what happens to a ZIP bomb, an archive with a million tiny entries, or an
  entry that lies about its size;
- how deep an XML part may nest, and whether `quick-xml` can be made to expand
  an entity or fetch an external reference;
- whether a relationship `Target` such as `../../evil.xml` can reach the
  filesystem;
- whether a damaged package (truncated, corrupt central directory, zero bytes,
  directory-only, encrypted entry) produces an error or a panic;
- whether the per-part size caps are enforced at their boundary, and whether a
  part that is merely under a cap can still exhaust memory or CPU.

The audit found per-part caps in all three crates (docx in `docx.rs`, xlsx and
pptx in their `limits` modules) and a DOCTYPE rejection plus depth/element caps
in pptx, but **no container-level budget at all** (entry count, total declared
size, compression ratio, package size), **no XML depth cap** in docx or xlsx,
and **no test** for any of the above.

## Threat model

Assets: the caller's process (memory, CPU, filesystem) and the integrity of the
files the user opens and saves. The importer itself has no secrets and no
network.

Attacker: whoever produced the `.docx`/`.xlsx`/`.pptx` the user opens — a
downloaded file, a mail attachment, a file shared by a colleague. The attacker
chooses every byte of the container and of the XML parts, including the ZIP
central directory, local headers, entry names and sizes.

Attack surface: the four public entry points (`import_*`, `import_*_file`), the
two docx write entry points (`write_new_docx_file`,
`ImportedDocx::write_fidelity_copy_file`) and, through them, `zip` 2.6.1 and
`quick-xml` 0.37.5.

Non-goals, stated explicitly:

- **No extraction.** Nothing in this workspace writes a package entry to a path
  chosen by the package. The only file the importers open is the path the caller
  passed; the only files the writers create are their own temporary files
  (`.tiangong-write-<pid>-<counter>-<nanos>.tmp`) and the destination.
- **No decryption.** An encrypted entry is an archive error, not a password
  prompt.
- **No signature validation.** XML digital signatures are copied, and their
  invalidation is reported as a warning (workflow G), not verified.
- **No XSD validation.** Parsing is well-formedness plus the crate's own
  grammar; a structurally valid but semantically odd part is preserved or
  downgraded to a warning, not repaired.

## Defenses

### 1. Container budget, enforced before any part is decompressed

`validate_archive_budget` walks the ZIP central directory with
`by_index_raw(index)` and reads only `name()`, `size()` and `compressed_size()`.
It never decompresses. It rejects:

| Check | docx | xlsx | pptx |
| --- | --- | --- | --- |
| entries (`archive.len()`) | 4096 | 4096 | 4096 |
| sum of declared uncompressed bytes | 512 MiB | 1 GiB | 1 GiB |
| declared/compressed ratio of one entry | 1000:1 above 1 MiB | 1000:1 above 1 MiB | 1000:1 above 1 MiB |
| empty entry name | yes | yes | yes |
| package file size (`import_*_file`, and `read_bounded` for `import_*`) | 512 MiB | 1 GiB | 1 GiB |

Rationale for the totals: a DOCX is XML plus already-compressed media, so 512 MiB
is far above any document the importer could hold in memory twice (package
snapshot plus decompressed part) and far below a useful bomb. A workbook and a
deck may legitimately carry more: several 128 MiB worksheets, or embedded media
whose per-part guidance is 256 MiB, so their total is 1 GiB. The ratio cap sits
just under the DEFLATE maximum of about 1032:1, which no real part approaches
(XML text measures 5:1 to 350:1 in this repository's tests, media is about 1:1),
and the 1 MiB floor keeps small parts that compress extremely well out of the
check. A ratio violation names the entry as `InvalidPackage { part, reason }`;
the other container violations are `InvalidZip`.

Every one of these checks is a property of the declaration, so a lying
declaration is still caught: the per-part caps compare the declared size and
then count the bytes actually decompressed, stopping one byte past the cap.

### 2. Per-part caps (unchanged, now tested at the boundary)

Each cap applies twice: `entry.size() > cap` fails before reading, and the read
is `take(cap + 1)` so a part whose real size contradicts its declaration cannot
exceed the cap either. The comparison is strict (`>`), so a part that declares
exactly its cap is accepted.

| Part | docx | xlsx | pptx |
| --- | --- | --- | --- |
| content types | 1 MiB | 1 MiB | 1 MiB |
| any `.rels` | 1 MiB | 1 MiB | 1 MiB |
| main part | 64 MiB (`word/document.xml`) | 16 MiB (workbook) | 16 MiB (presentation) |
| worksheet / slide | — | 128 MiB | 64 MiB |
| layout / master | — | — | 64 MiB each |
| notes / notes master | footnotes, endnotes 16 MiB each | — | 64 MiB each |
| comments | 16 MiB | — | — |
| header / footer | 16 MiB each | — | — |
| shared strings / styles / theme | — | 64 MiB / 16 MiB / — | 16 MiB (theme) |

docx caps are constants in `crates/tiangong-docx/src/docx.rs`; the xlsx and pptx
caps are the documented `limits` modules (`crates/tiangong-xlsx/src/lib.rs`,
`crates/tiangong-pptx/src/lib.rs`). A cap violation of a fatal part is
`InvalidPackage { part, reason }`; for optional parts (header, footer, notes,
comments, layout, master, notes master, theme) docx and pptx downgrade it to a
warning and keep the part read-only or unparsed.

### 3. XML discipline

| Control | docx | xlsx | pptx |
| --- | --- | --- | --- |
| DOCTYPE / internal entity declaration rejected | yes (`fidelity.rs`, plus content types and `.rels`) | yes (every parser) | yes (`xml.rs::parse_tree`) |
| processing instruction rejected | content types and `.rels`; the WordprocessingML parser ignores `PI` (it carries no content and cannot declare entities) | yes | yes |
| undeclared entity reference | error (`InvalidXml`) — `quick-xml` is used with `from_reader` + `read_event`, which never expands a DTD; only the five predefined entities and numeric references are resolved | error | error |
| nesting depth | 256 (`fidelity::MAX_XML_DEPTH`) | 256 (`limits::MAX_XML_DEPTH`, enforced in all six parsers) | 256 (`limits::MAX_XML_DEPTH`) |
| element count | not capped (bounded by the 64 MiB part cap and the model grammar) | not capped (bounded by the part caps) | 1 000 000 (`limits::MAX_XML_ELEMENTS`) |
| attributes per element | 1024 (`docx::MAX_XML_ATTRIBUTES`) | 1024 (`limits::MAX_XML_ATTRIBUTES`) | 1024 (`limits::MAX_XML_ATTRIBUTES`) |

The attribute budget is a mitigation for RUSTSEC-2026-0194 (see below):
`quick-xml`'s duplicate-attribute check is O(N²) in the attribute count, so the
iteration is abandoned as soon as 1024 attributes were yielded, which bounds one
start tag to about half a million byte comparisons instead of hours of CPU.

`quick-xml`'s `NsReader` (RUSTSEC-2026-0195) is not used anywhere; all three
crates use the plain `Reader`, so the unbounded namespace resolver is not
reachable.

### 4. Path traversal and external references

Relationship targets are never treated as paths. Each crate resolves a target to
a **package-internal part name**:

- `tiangong-docx`: `resolve_relationship_target` (relative or `/`-absolute),
  plus `normalize_uri_path` for `[Content_Types].xml` `PartName` values and the
  root `officeDocument` target;
- `tiangong-xlsx` / `tiangong-pptx`: `resolve_part_target`.

Rejected in every crate: a target that leaves the package root (`..`), a
backslash separator (so `..\..\evil.xml` and `C:\...` never become a Windows
path), a query string or a fragment, and an empty or root-only target. A target
such as `C:/evil.xml` is *not* rejected but normalizes to the package-internal
name `word/C:/evil.xml`, which does not exist, so the part is reported missing.
Percent-encoding is not decoded, and because no filesystem call is derived from a
target it cannot become traversal anyway.

`TargetMode="External"` is never fetched. A sheet or slide relationship that is
external fails the import (a slide or sheet is required content); other external
targets — a header, a footer, a notes part, a comments part, an image, a
hyperlink, a video — are recorded or warned about and never opened. The importers
perform no network I/O at all; there is no HTTP client in the dependency graph.

### 5. Temporary files and atomic writes (workflow H, re-verified)

`write_atomic` creates `.tiangong-write-<pid>-<counter>-<nanos>.tmp` **in the
destination directory** with create-new semantics, writes, flushes, syncs,
re-opens and verifies the package, and only then renames it over the
destination; every failure path removes the temporary file and restores a backup.
`verify_package_file` now runs the same container budget, so a payload that this
crate writes must stay inside the caps it is willing to read back. Workflow H's
tests already cover success, payload failure, missing directory, concurrent
writers and same-path replacement; workflow R adds no writer change and reuses
them unchanged.

### 6. Corrupt containers

A package that is not a readable ZIP, is truncated, has a damaged central
directory, declares a smaller size than it holds, has 0 bytes, contains only
directory entries or has an encrypted entry produces an error variant
(`InvalidZip`, `InvalidPackage`, `InvalidXml` or `MissingPart`); no code path
panics, loops or blocks. The tests cover each shape deterministically.

## What the tests cover

New files: `crates/tiangong-docx/tests/security.rs` (16 tests),
`crates/tiangong-xlsx/tests/security.rs` (17), `crates/tiangong-pptx/tests/security.rs`
(16). Hostile packages are built by hand; a size that must be enormous is
described in the central directory (the package carries a few kilobytes of real
bytes, and the patch is applied to the header in the test itself), while the
ratio, entry-count and "lying declaration" cases use real payloads.

| Case | docx | xlsx | pptx | What it proves |
| --- | --- | --- | --- | --- |
| high-ratio entry (8 MiB of zeros, about 1028:1) | yes | yes | yes | a real bomb is refused from the central directory, with the entry name |
| 4097+ entries (over the 4096-entry cap) | yes | yes | yes | the entry cap fires before any part is read |
| declared total over budget (6×100 MiB / 11×100 MiB) | yes | yes | yes | the total cap catches many plausible-looking entries |
| duplicate entry names | yes | yes | yes | the `zip` crate collapses them first, the import is deterministic and no duplicate survives into a snapshot |
| `../../evil.xml`, `/../evil.xml`, `../../../../etc/passwd`, `..\..\evil.xml`, `C:\...`, `\\server\...` as a relationship target | yes | yes | yes | the target is rejected as an escape/invalid target, a decoy file outside the package is never read, and the import leaves no file behind |
| external relationship target | header | sheet | slide, image | never fetched; slides and sheets fail, other kinds are recorded |
| DOCTYPE + `<!ENTITY ...>` in the main part and in a second part | main, header | worksheet, workbook | slide, presentation | rejected (`InvalidPackage` mentions DOCTYPE), never expanded; a header/optional part downgrades to a warning |
| undeclared `&bomb;` | yes | yes | yes | `InvalidXml`; `quick-xml` does not expand it |
| 300-deep nesting | yes | yes | yes | `nests deeper than 256` |
| 5000 attributes on one tag | yes | yes | yes | `more than 1024 attributes` (RUSTSEC-2026-0194 mitigation) |
| part at its cap and one byte over | main doc (64 MiB) | worksheet (128 MiB), workbook (16 MiB) | slide (64 MiB), presentation (16 MiB) | the comparison is strict and the documented message names the cap |
| optional part over its cap | header (16 MiB) | — | — | downgraded to a warning, the part stays read-only |
| 0 bytes, 1 byte, plain text, truncated at 10/30/70/90 %, flipped central-directory signature, lying uncompressed size, lying compressed size, directory-only package | yes | yes | yes | every shape is an error, never a panic |
| lying *smaller* size on a 1 MiB part | yes | yes | yes | the actual decompressed size is capped, so a lie cannot smuggle bytes |
| encrypted entry | yes | yes | yes | a clean archive error |
| ZIP inside the package | yes | yes | yes | treated as opaque bytes, never opened, byte-identical afterwards |
| import of hostile packages from files | yes | yes | yes | input unmodified and no temporary file created |

## Validation (commands actually run)

```
RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'
cargo fmt --all -- --check                                  # clean
cargo clippy --workspace --all-targets -- -D warnings       # clean
cargo test --workspace                                      # 227 passed, 0 failed
cargo doc --workspace --no-deps                             # RUSTDOCFLAGS=-D warnings, clean
```

Test counts: 178 at the baseline (unchanged, same expected results) plus 49 new
security tests (16 docx, 17 xlsx, 16 pptx) = 227. No existing test was modified.

## Dependency advisories: follow-up, not a blind upgrade

Resolved versions, read from `Cargo.lock` of this worktree:

| Crate | Resolved | Needed by |
| --- | --- | --- |
| `zip` | 2.6.1 | all three crates (`default-features = false, features = ["deflate"]`) |
| `quick-xml` | 0.37.5 | all three crates |
| `miniz_oxide` / `flate2` | 0.9.1 / 1.1.11 | `zip` DEFLATE backend |

`cargo-deny` and `cargo-audit` are not installed in this environment and there is
no network, so no advisory scan was executed here. The audit database snapshot
already on this machine (`~/.cargo/advisory-dbs/advisory-db-3157b0e258782691`)
was read directly instead. It reports **8 advisories** matching the resolved
versions — which matches the count recorded when workflow Q was written:

| Advisory | Crate | Patched in | Affected code path | Reachable here? |
| --- | --- | --- | --- | --- |
| RUSTSEC-2026-0367 | zip | ≥ 9.0.0 | suid/sgid permission handling on extract | No: nothing is extracted |
| RUSTSEC-2026-0368 | zip | ≥ 9.0.0 | symlink creation on extract | No: nothing is extracted |
| RUSTSEC-2026-0369 | zip | ≥ 9.0.0 | symlink permissions on extract | No: nothing is extracted |
| RUSTSEC-2026-0429 | zip | ≥ 9.0.0 | unbounded allocation in extract of symlink chains | No: nothing is extracted |
| RUSTSEC-2026-0545 | zip | ≥ 9.0.0 | AES/HMAC authentication | No: the `aes-crypto` feature is off and encrypted entries are rejected |
| RUSTSEC-2026-0548 | zip | ≥ 9.0.5 | local-header name differs from the central directory | No file is written under an entry name; parts are read into memory by central-directory name and capped by actual bytes. `validate_header_consistency` does not exist in 2.6.1 |
| RUSTSEC-2026-0194 | quick-xml | ≥ 0.41.0 | quadratic duplicate-attribute check | **Partially**: we do use `with_checks(true)`; mitigated by the 1024-attribute budget (see above) |
| RUSTSEC-2026-0195 | quick-xml | ≥ 0.41.0 | unbounded namespace allocation in `NsReader` | No: `NsReader` is not used |

Also in the same snapshot but *not* matching 2.6.1: RUSTSEC-2025-0168
(patched ≥ 2.3.0), RUSTSEC-2026-0546 (`unaffected < 7.2.0`), RUSTSEC-2026-0547
(`unaffected < 5.1.0`).

**Not fixed here, deliberately.** Reaching the patched versions means
`zip` 2.6.1 → ≥ 9.0.5 (two major versions) and `quick-xml` 0.37.5 → ≥ 0.41.0,
both of which are outside the "no new dependencies, no blind bump" constraint of
this tranche and cannot be evaluated offline: the API changes, the transitive
graph (a newer `zip` may pull different compression backends or licence
identifiers, which `deny.toml` enumerates exactly), and the Windows link shim all
have to be checked by a run that has network access. The follow-up is:

1. with network, run `cargo update -p zip --precise <latest 9.x>` and
   `cargo update -p quick-xml --precise <latest 0.41+>` on a scratch branch;
2. re-run `cargo deny check licenses bans advisories`, then `fmt`, `clippy`,
   `test`, `doc` and the 49 security tests — the caps and error variants in this
   tranche are the acceptance criteria the new versions must still satisfy;
3. if a bump changes the public error shape or the `limits` values, treat it as a
   separate workflow, not as a silent dependency update.

Until then the 8 advisories are accepted, with the reachability analysis above
and the attribute budget as the only mitigations that were actually needed.

## Remaining risks

- **Not streaming.** The whole package is buffered (it is the fidelity snapshot)
  and each parsed part is decompressed into one contiguous buffer. The caps bound
  this: at most 512 MiB (docx) or 1 GiB (xlsx/pptx) of declared payload, at most
  64/128 MiB for the largest single part. Peak memory is roughly package +
  largest part + model, so a package at the cap is still heavy; a streaming
  importer would lower that, and is out of scope here.
- **Oversized text is bounded only by its part cap.** There is no separate
  per-string limit, so one paragraph or one cell may hold up to the part cap
  (64 MiB in the docx main part, 128 MiB in a worksheet). A document that needs a
  smaller per-text limit must enforce it above the importer; the tests verify the
  part-cap boundary, not a per-string boundary.
- **CPU is bounded, not scheduled.** Depth, element count and attribute budgets
  bound the per-tag work; they do not bound the total parse time of a 64 MiB part
  (or 128 MiB for a worksheet), and there is no wall-clock timeout. A caller that
  needs one must supply it — the import is a synchronous function.
- **Package-size cap is not covered by a test.** Exercising it needs a fixture
  over 512 MiB (docx) or 1 GiB (xlsx/pptx), which is too heavy for the suite; the
  code path is the metadata check in `import_*_file` and `read_bounded` in
  `import_*`.
- **Duplicate entry names are collapsed by `zip` before this crate sees them**
  (one entry per name; the map keeps the last value). An import is therefore
  deterministic, but a fidelity save of such a package writes only the reachable
  entry, so the duplicate is dropped. This is documented rather than rejected,
  because 2.6.1 offers no API to observe the duplicates.
- **Percent-encoding in targets is not decoded**, so `%2e%2e/evil.xml` is not
  treated as traversal. That is safe here (nothing touches the filesystem), but a
  future writer that materializes parts by name must decode and re-check.
- **Attribute budget is a mitigation, not a fix** for RUSTSEC-2026-0194: a part
  with 1024 attributes on many tags still costs quadratic work per tag. Upgrading
  `quick-xml` to ≥ 0.41.0 removes the issue entirely (see the follow-up above).
- **No decryption, no signature verification, no XSD validation.** A package that
  relies on any of them imports with a warning or an error, never with a silent
  repair.
- **pptx preserves media without decompressing it**; its declared size is only
  compared against the 256 MiB guidance. A preserved part that lies about its size
  is harmless because it is never read, but the snapshot still holds the bytes.
