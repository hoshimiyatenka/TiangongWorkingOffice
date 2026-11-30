# Workflow N — command line and headless verification

- Status: complete (local validation only; no Office-produced files, no GUI)
- Branch: `wf/n-cli`
- Baseline: `7f8b34b`
- Crate: `crates/tiangong-cli` (new workspace member) — library `tiangong_cli`,
  binary `tiangong`

## Problem

The three format crates and the session crate are libraries. Everything a
maintainer does to check them — open a package, read the paragraph count, look at
the warnings, compare a digest, save a copy, validate a round trip — is done by
writing a throwaway test. That makes regression runs expensive, gives CI nothing
to call, and leaves no reference for how a future frontend is supposed to drive
the core library.

Workflow N adds one command-line front end over the existing public APIs. It is
deliberately thin: it adds no parser, no writer and no dependency, and every
behaviour it exposes is a behaviour the library already guarantees.

## Scope

In scope:

- `inspect`, `verify`, `hash`, `export`, `replace`, `benchmark`, `validate`,
  `import` — the eight commands the plan names;
- one library entry point, `tiangong_cli::run(&[String]) -> CommandOutcome`,
  holding captured stdout, captured stderr and an exit code, so tests drive the
  commands without spawning a process;
- hand-rolled argument parsing with `--flag value` and `--flag=value`, and a
  per-command flag table;
- an FNV-1a 64 content digest, and a minimal ZIP central-directory reader plus a
  raw DEFLATE decoder for `hash --part`;
- human-readable output, a documented exit-code contract and a command reference.

Out of scope, deliberately:

- any new third-party dependency (no `clap`, `anyhow`, `serde`, no `sha2`);
- any writer for XLSX or PPTX (the importers are read-only);
- a format converter, a batch/scripting language, or a JSON output mode;
- GUI, window, dialog or clipboard behaviour;
- reading or writing files the caller did not name.

## Command surface

Every command works on the local file system only. `tiangong --help` lists the
eight commands, the global options and the exit codes; `tiangong --version`
prints `tiangong <version>` from `env!("CARGO_PKG_VERSION")`.

### `inspect <file>...`

Detects the format and prints one block per file: size, detected family, the
evidence that decided it (extension and content agree, content only, or content
overrides extension), a family-specific summary, and the warning count with one
line per warning.

- DOCX: paragraph count split by location (body, header, footer, footnotes,
  endnotes, comments) and the capability matrix as `name: state` lines.
- XLSX: sheet count, then per sheet the name, `sheetId`, visibility, kind, part
  name dimension and stored cell count.
- PPTX: slide count and size in EMU, then per slide the hidden flag, a recursive
  shape tally and whether notes exist.

A file that cannot be detected or imported prints an `error:` line inside its
block and the run continues. The final line counts the files, and the exit code
is 1 when any file failed.

```text
$ tiangong inspect report.docx
== report.docx ==
size: 952 bytes
format: word-processing document
evidence: extension and content agree
docx: paragraphs=2 (body=2, header=0, footer=0, footnotes=0, endnotes=0, comments=0)
capabilities:
  plain-body-paragraphs: editable
  character-styles: editable
  paragraph-styles: editable
warnings: 0
1 file(s): 1 ok, 0 failed
```

### `verify <file>...`

Opens each file through a session and prints one `PASS`/`FAIL` line plus the
warnings. Opening reads the source and never writes it, so `verify` cannot modify
the documents under test. Exit code 1 when any file failed to import.

```text
$ tiangong verify report.docx broken.xlsx
PASS report.docx (format: word-processing document; warnings: 0; save policy: fidelity copy)
FAIL broken.xlsx (the ZIP container is readable but no OOXML package could be resolved: ...)
2 file(s): 1 passed, 1 failed
```

### `hash <file> [--part <name>]...`

Prints a `fnv1a64` digest of the whole file. With one or more `--part`, prints a
digest per named ZIP part instead, together with its uncompressed size and its
compression method. A missing or unreadable part prints an `error:` line, lists
the parts the package does contain and makes the exit code 1; the other requested
parts are still reported.

```text
$ tiangong hash report.docx
file  fnv1a64:a9a2a841bb2fa645  report.docx  (952 bytes)

$ tiangong hash report.docx --part word/document.xml --part '[Content_Types].xml'
part  fnv1a64:671a420b171eebe3  word/document.xml  (315 bytes, deflated)
part  fnv1a64:c3c1532600018d6d  [Content_Types].xml  (429 bytes, deflated)
```

### `export <input> <output> [--new-docx]`

DOCX only.

- Without `--new-docx`: a **fidelity copy** through
  `ImportedDocx::write_fidelity_copy_file` — the original package is copied and
  only changed text nodes are rewritten.
- With `--new-docx`: a **body-only minimal package** through
  `ImportedDocx::write_as_new_docx`, which drops styles, tables, headers, notes
  and every other part.

The plan's wording ("default `--new-docx`-equivalent … without the flag, a
fidelity copy") is internally inconsistent; this build resolves it the safe way:
the flag selects the lossy body-only export, and the default is the lossless
fidelity copy. Both paths are tested.

For XLSX and PPTX input the command prints `unsupported`, exits 1 and creates
nothing: there is no workbook or presentation writer, and an empty file would be
worse than an error.

### `replace <docx> <output> --find <text> --with <text>`

Replaces every occurrence of `--find` with `--with` and writes a fidelity copy.
Paragraph count, order and identity are untouched: the imported document is
edited in place, so the writer still addresses the original XML. A changed
paragraph's model runs are rebuilt as one run, and the fidelity writer
redistributes the new text across the original text nodes with its diff fallback,
which keeps the run and its properties where the text did not change — including
a replacement that spans two runs.

- `--find` must not be empty.
- Neither text may contain CR or LF: paragraph boundaries are structural edits
  and are out of scope for this command.
- The number of replacements and the number of changed paragraphs are reported.
  Zero matches is a success with a note and an unchanged fidelity copy.

```text
$ tiangong replace report.docx replaced.docx --find Hello --with Hi
replacements: 2 in 2 paragraph(s)
wrote      replaced.docx  (fidelity copy)
```

### `benchmark [--paragraphs N] [--bytes B] [--reps R]`

No files. Builds a synthetic document of `N` paragraphs of `B` ASCII bytes each,
applies a deterministic insert/replace/delete pattern per rep with
`std::time::Instant`, and prints per-operation minimum, mean and maximum wall
time plus the editor's history statistics. Defaults: 50 paragraphs, 64 bytes, 20
reps. Bounds: `N` 1..=100 000, `B` 1..=1 000 000, `R` 1..=10 000.

This is a **smoke benchmark**, not the shipped measurement. It exists so CI can
prove the editor path runs and so the output shape is stable; the performance
numbers of record come from `crates/tiangong-docx/benches/editor_perf.rs`
(workflow C). It reports three numbers over `--reps` operations and makes no
statistical claim.

### `validate <file>`

DOCX: imports, serializes a fidelity copy **into memory** (a `Cursor<Vec<u8>>`,
so no temporary file is created), re-imports the result and compares every
paragraph text with the original. Any failure — serialize, re-import or a text
difference — prints `result     FAIL` and exits 1.

XLSX/PPTX: imports and prints the warnings, then says explicitly that a
round-trip is not applicable because the importer is read-only and there is no
writer. Exit code 0 when the import succeeded; the command never claims a round
trip it cannot perform.

```text
$ tiangong validate replaced.docx
file       replaced.docx
format     word-processing document
import     PASS
warnings   0
serialize  PASS (948 byte fidelity copy in memory)
re-import  PASS
round-trip PASS (2 paragraph(s) identical, 948 byte package)
result     PASS
```

### `import <input> <output>`

Builds a new minimal DOCX whose paragraphs are a text dump of the imported
content, and writes it with `write_new_docx_file`:

- DOCX: the body paragraph texts (body only — headers, footers, notes and
  comments are not included);
- XLSX: `[Sheet] <name>` per sheet, then `<sheet>!<cell>: <value>` per stored
  cell, with a formula rendered as `<value> =<formula text>`;
- PPTX: `[Slide N]` per slide, then the non-empty text paragraphs of every shape
  in z-order, with group children depth-first.

This is a **text export, not a format converter**: styles, tables, images,
numbering and structure are reduced to text or dropped. A legacy binary or
unknown input fails and creates nothing.

## Exit-code contract

| Code | Meaning |
| --- | --- |
| 0 | The command completed its work. A zero-match `replace` and a read-only `validate` are successes. |
| 1 | The command ran and its work failed: unreadable or malformed input, unsupported `export`, failed `validate`, missing part or write error. |
| 2 | The arguments could not be interpreted: no subcommand, unknown subcommand, unknown flag, missing/extra positional or out-of-range `benchmark` value. |

Usage errors go to stderr with the offending synopsis and a pointer to
`--help`. Multi-file commands (`inspect`, `verify`) report every file and exit 1
if any failed; single-file commands stop at the first error.

## Read-only and write guarantees

- `inspect`, `verify`, `hash` and `validate` never write a file. `validate`
  serializes into memory only.
- `export`, `replace` and `import` write exactly the destination they are given,
  through the DOCX writer's atomic strategy: a temporary file next to the
  destination, a structural verification, then a replace. A failure leaves a
  pre-existing destination byte-identical.
- A command that refuses an input (unsupported `export`, rejected `replace`
  arguments, legacy `import`) creates no output at all.

## Digest policy: `fnv1a64`, not SHA-256

`hash` prints **FNV-1a 64-bit** digests, labelled `fnv1a64`, and says so on
every run. It is a fast, deterministic change detector: useful for regression
bytes, useless as a fingerprint against an adversary, because collisions are
constructible.

The plan asked for SHA-256. A cryptographic digest needs a new third-party
dependency (`sha2` is only a dev-dependency of two format crates, and dev
dependencies are not available to a normal dependency), which this workflow
refuses to add. A hand-rolled SHA-256 is worse than an honest label: unvetted
crypto in a CLI is a liability, and the label would still have to be trusted.
Cryptographic hashing is therefore a documented follow-up: add `sha2` to
`tiangong-cli`'s dependencies, keep `fnv1a64` as the cheap comparison and emit
both.

`fnv1a64` was cross-checked against an independent implementation: the digests of
a demo DOCX (built with Python's `zipfile`) and of its `word/document.xml` and
`[Content_Types].xml` parts match Python-computed FNV-1a values exactly.

## Structure

```text
crates/tiangong-cli/
  Cargo.toml          workspace metadata; no third-party dependency
  src/lib.rs          run(), CommandOutcome, dispatch, help text
  src/main.rs         thin wrapper: print the captures, return the exit code
  src/args.rs         hand-rolled parser + per-command flag tables
  src/console.rs      captured stdout/stderr
  src/digest.rs       FNV-1a 64
  src/zipread.rs      EOCD + central directory + local header reader
  src/inflate.rs      raw DEFLATE decoder (stored/fixed/dynamic blocks)
  src/commands/       one module per subcommand
  tests/cli.rs        end-to-end command tests
```

`run` returns a `CommandOutcome` instead of printing, so the integration tests
assert on stdout, stderr and the exit code without spawning the binary. An
argument that is not valid UTF-8 is reported by `main` as a usage error (exit 2)
instead of making `std::env::args` panic, and stream writes are best-effort so a
closed pipe cannot turn a finished command into a panic.

The ZIP reader supports the ordinary non-ZIP64 layout with `stored` and
`deflated` entries. ZIP64 records, encrypted entries and other compression
methods are reported with a clear error and a nonzero exit code rather than being
misread. The DEFLATE decoder is strict: over-subscribed Huffman codes, truncated
streams, references before the start of the output and output longer than the
declared size are all errors, so a wrong digest cannot be produced silently.

## Verified

`crates/tiangong-cli` adds 49 tests: 26 unit tests in the library and 23
end-to-end tests in `tests/cli.rs`. The packages are real: DOCX fixtures are
written by the crate's own writer, XLSX/PPTX fixtures are assembled byte by byte
with the `zip` dev-dependency, and one replace fixture is a hand-written
two-run paragraph.

Unit tests cover: FNV-1a published vectors and change detection; argument
parsing (`--flag value`, `--flag=value`, boolean flags not eating the next
token, `--` terminator, single-dash rejection, unknown flag, duplicate flag,
missing value, a value starting with a dash); console stream separation;
DEFLATE stored/fixed blocks, truncation, bad complement, output cap; ZIP
rejection of non-archives; the replacement function (all occurrences, missing
text, deletion); synthetic benchmark documents and numeric ranges.

End-to-end tests cover:

1. help lists all eight subcommands and exits 0; `--version` prints the crate
   version; `hash --help` prints help;
2. unknown subcommand, no subcommand, too few/too many positionals and an
   unknown flag each exit 2 with a usage line on stderr;
3. `inspect` on DOCX + XLSX + PPTX + a corrupt file reports all four, continues
   after the corrupt one and exits 1; the DOCX capability matrix, the XLSX sheet
   name and cell count, and the PPTX slide size and shape tally all appear;
4. `verify` prints PASS and FAIL, reports the counts and leaves the source bytes
   unchanged;
5. `hash` is deterministic for the whole file and for a part, differs for
   different content, names the missing part with the available parts and exits
   1, and fails on a missing file;
6. `export` writes a fidelity copy and a body-only package that both re-import
   to the original text; XLSX and PPTX export is unsupported and creates no
   file;
7. `replace` rewrites every occurrence in a two-paragraph DOCX, writes a fidelity
   copy, leaves the source untouched, reports zero matches as a success, rejects
   CR/LF and an empty `--find` without creating an output, and replaces text that
   spans two runs while keeping `<w:b/>`;
8. `validate` round-trips a DOCX to PASS, fails a corrupt file at import, and
   reports a read-only format without claiming a round trip;
9. `benchmark --paragraphs 2 --bytes 16 --reps 2` prints the documented shape
   (no timing is asserted) and rejects `--reps 0` as a usage error;
10. `import` dumps DOCX body text, XLSX sheet/cell text and PPTX slide/shape
    text into a re-openable DOCX, and fails a `.doc` or a text file without
    creating an output.

Existing suites stay green: 197 tests before this tranche, 246 after.

## Untested

- No Office-produced file was opened by the CLI tests; the fixtures are
  synthetic. One manual smoke run used a DOCX built by Python's `zipfile`, which
  exercised the ZIP/DEFLATE path against a different producer, but it is not part
  of the test suite.
- No GUI, no file dialog, no clipboard; the binary is headless by design.
- No Windows-specific behaviour is exercised beyond compiling and running on this
  machine; CI (workflow Q) runs the same commands on Windows and Linux.
- `hash --part` is not tested on a ZIP64, encrypted or `zstd`-compressed archive;
  those are rejected paths with unit-level coverage at most.
- The DEFLATE decoder is tested through this crate's own fixtures and the manual
  Python-produced archive; it is not a conformance suite and is not fuzzed.
- Timings from `benchmark` are machine- and build-dependent and no threshold is
  asserted anywhere.
- `replace` is not tested against tracked revisions, fields or drawings; those
  paragraphs are reported as read-only warnings by the import and the replacement
  would still rewrite their visible text, which the format crates cover but the
  CLI does not.

## Known limitations

- Digests are non-cryptographic; see the follow-up above.
- `export` writes DOCX only, and `import` always produces DOCX. There is no XLSX
  or PPTX writer to call.
- `replace` handles one paragraph's text only: a search string may not cross a
  paragraph boundary and may not contain CR/LF. Replacement inside a paragraph
  collapses that paragraph's model runs to one and relies on the fidelity
  writer's diff to place text back into the original nodes.
- `replace` does not report per-paragraph locations or a diff, only counts.
- `validate` compares paragraph text, not styles, package parts or byte
  equality; it validates the fidelity writer, not the whole editable scope.
- `import` drops everything but text, and for a DOCX it reads the body only.
- `hash` reads the whole file into memory (as the format crates themselves do);
  there is no streaming mode for very large files.
- Output is human-readable text only; there is no `--json` mode, no quiet mode
  and no progress reporting.
- ZIP support in `hash --part` is limited to non-ZIP64 archives with stored or
  deflated entries.
- The command names are exactly those in the plan; there are no aliases.

## Validation

Commands run from the worktree with
`RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`:

| Command | Result |
| --- | --- |
| `cargo fmt --all -- --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test --workspace` | 246 passed, 0 failed (197 before this tranche) |
| `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps` | clean |
| `tiangong inspect/verify/hash/export/replace/validate/import/benchmark` on a Python-built DOCX | all commands exit as documented; FNV digests match Python's |
