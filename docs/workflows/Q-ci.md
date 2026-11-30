# 工作流 Q，持续集成

- Status: complete (local validation only; GitHub runner execution untested)
- Branch: `wf/q-ci`
- Baseline: `ebd2c80`
- Scope: CI configuration, dependency licence policy and documentation only; no
  `crates/*/src` or test file was modified.

## Problem

The workspace (`tiangong-docx`, `tiangong-xlsx`, `tiangong-pptx`, 147 tests)
had no automation at all. Everything — formatting, lints, tests, documentation,
the release build, the benchmark target and the dependency licences — was only
ever verified by hand on the maintainer's Windows machine, where builds need a
local MinGW link shim (`RUSTFLAGS='-C link-arg=-L.../target/mingw-shim'`)
because `libgcc`/`libgcc_eh` are missing from the installed toolchain. That shim
is a property of one machine, not of the project, and nothing in the repository
recorded which checks are expected to pass or which dependency licences are
acceptable.

## Approach

One workflow, `.github/workflows/ci.yml`, plus one policy file, `deny.toml`. No
other workflow file was added: the steps are cheap enough to run together, and
splitting them would only multiply checkout/setup cost.

Triggers: `push` and `pull_request`. `permissions: contents: read` for the whole
workflow. `concurrency.group = ${{ github.workflow }}-${{ github.ref }}` with
`cancel-in-progress: true`, so a new push cancels the run of the same ref.

## Jobs and steps

### `check` (matrix: `windows-latest`, `ubuntu-latest`)

Windows is the primary target; Linux runs the identical steps because all three
crates are pure Rust (no `windows`/`winapi` code, no platform-specific
dependencies) and a Linux job keeps the "no OS-specific shortcuts" property
honest. `fail-fast: false`, so a failure on one platform still reports the other.

| Step | Command | Covers |
| --- | --- | --- |
| Checkout | `actions/checkout@v4` | — |
| Toolchain | `dtolnay/rust-toolchain@stable`, `components: rustfmt, clippy` | stable Rust + the two components CI needs |
| Show toolchain | `rustc -V --verbose`, `cargo -V` | makes a runner image change visible in the log |
| Cache | `Swatinem/rust-cache@v2` | `~/.cargo` registry/git + `target/`, keyed on `Cargo.lock` and the toolchain |
| Format | `cargo fmt --all -- --check` | rustfmt on every workspace target |
| Lint | `cargo clippy --workspace --all-targets --locked -- -D warnings` | clippy over lib, bins, tests and benches; any warning fails |
| Test | `cargo test --workspace --locked` | all 147 unit/integration/doc tests, **and** with them the XML parsing checks and the DOCX/XLSX/PPTX sample checks (see below) |
| Docs | `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --locked` | rustdoc builds for the three crates, broken intra-doc links and invalid doc code fail |
| Release | `cargo build --workspace --release --locked` | optimised build of every crate (catches `release`-only issues such as overflow-checks/const eval differences) |
| Benches | `cargo bench --workspace --no-run --locked` | compiles every bench target; `tiangong-docx/benches/editor_perf.rs` has `harness = false` and must still link |

`--locked` everywhere a build happens: if a dependency is added without
committing the updated `Cargo.lock`, CI fails instead of silently resolving a
different graph.

The XML and Office-sample checks are **not** separate steps with invented
scripts — they are ordinary test targets and already run inside the test step:

- strict XML well-formedness is asserted with `roxmltree` (an XML parser
  independent of the crate's own `quick-xml` reader) in
  `crates/tiangong-docx/tests/fidelity.rs`,
  `crates/tiangong-docx/tests/package_fidelity.rs` and the pptx/xlsx tests;
- DOCX/XLSX/PPTX sample packages are generated deterministically in memory
  (`tests/support/office_samples.rs`, `tests/office_samples.rs`) and re-opened,
  so the test step exercises the import/edit/save round trip of a real package
  structure without needing a checked-in binary fixture.

### `licenses` (`ubuntu-latest`)

`EmbarkStudios/cargo-deny-action@v2` with `command: check licenses bans`,
`arguments: --all-features`, `manifest-path: ./Cargo.toml`. The action is a
Docker action that downloads the prebuilt `cargo-deny` binary (0.22.2 at the
time of writing), so it only runs on Linux — one platform is enough because the
dependency graph and the policy are platform independent in practice.

The `advisories` check is deliberately **not** gated: it needs the RustSec
database cloned from GitHub on every run, which is exactly the kind of
network-dependent, externally-mutable input that makes a required check flaky.
`cargo deny check advisories` is still worth running by hand; see
"Known limitations" for what it reports today.

## Licence policy (`deny.toml`)

The allow list was derived from the real lockfile, not from a guess:

```sh
cargo metadata --format-version 1 --all-features --locked
```

which yields these licence expressions across the 51 packages of the graph:

| Identifier | Where it comes from |
| --- | --- |
| `MIT` | `quick-xml`, `zip`, `simd-adler32`, `generic-array`, and the MIT half of the ~30 `MIT OR Apache-2.0` crates |
| `Apache-2.0` | `similar`, `zopfli`, and the Apache-2.0 half of the dual-licensed crates |
| `Apache-2.0 WITH LLVM-exception` | `rustix`, `linux-raw-sys` (`Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT`) |
| `Unicode-3.0` | `unicode-ident` (`(MIT OR Apache-2.0) AND Unicode-3.0` — the `AND` branch is mandatory) |
| `0BSD` | `adler2` (`0BSD OR MIT OR Apache-2.0`) |
| `Zlib` | `miniz_oxide` (`MIT OR Zlib OR Apache-2.0`) |
| `Unlicense` | `memchr` (`Unlicense OR MIT`) |
| `AGPL-3.0-only` | the three workspace crates themselves |

Notes:

- No BSD-2-Clause/BSD-3-Clause crate is in the graph today; the identifier is
  intentionally not allowed, so introducing one is a review decision rather than
  a silent pass. The same holds for ISC and MPL-2.0.
- `r-efi` declares `MIT OR Apache-2.0 OR LGPL-2.1-or-later`; it is reachable only
  from a UEFI target, which is not in the graph, and on any other target its MIT
  alternative satisfies the policy. LGPL is therefore not allowed.
- `version_check` uses the legacy `MIT/Apache-2.0` string; cargo-deny parses it
  as `MIT OR Apache-2.0` and the MIT branch is allowed.
- `confidence-threshold = 0.93`: every crate in the graph declares a
  machine-readable `license` field, so licence-file text detection is only a
  fallback and should be strict.
- `[licenses.private] ignore = false`: the workspace crates are checked like any
  other crate (they are AGPL-3.0-only and allowed explicitly).
- `[bans]`: `wildcards = "deny"` (a `*` requirement makes builds
  unreproducible), `multiple-versions = "warn"` (transitive duplicates are not a
  licence concern and there are none today), `deny`/`skip` are empty.

## Validation performed locally

Commands were run from this worktree on Windows 11, Rust 1.99.0
(`x86_64-pc-windows-gnu`), with
`export RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`
(the same shim the rest of the project uses locally; it is **not** used in CI).

| Command | Result |
| --- | --- |
| `cargo fmt --all -- --check` | exit 0, no diff |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0, `Finished dev profile` |
| `cargo test --workspace` | exit 0, **147 passed / 0 failed** (docx 27 unit + 11 + 1 + 63 + 3 + 14, pptx 15, xlsx 13) |
| `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps` | exit 0, generated `target/doc/tiangong_docx/index.html` |
| `cargo build --workspace --release` | exit 0, `Finished release profile in 24.49s` |
| `cargo bench --workspace --no-run` | exit 0, produced `editor_perf-*.exe` plus one harness per lib |
| `cargo deny check licenses bans` (cargo-deny 0.22.2) | exit 0, `bans ok, licenses ok` (one non-fatal `license-not-encountered` warning for `Apache-2.0 WITH LLVM-exception`, because that expression is only present on Unix targets) |
| `cargo deny --log-level warn --manifest-path ./Cargo.toml --all-features check licenses bans` (the exact argument order the action builds) | exit 0 |
| YAML parse: `python -c "import yaml; yaml.safe_load(open('.github/workflows/ci.yml'))"` (PyYAML 6.0.3) | parses; jobs/steps/permissions/concurrency read back as expected (`on` parses as the boolean key `True`, which is normal PyYAML 1.1 behaviour and not a workflow error) |

`cargo deny` is not installed in this environment and `cargo install cargo-deny`
**fails** here (`lld: error: unable to find library -lgcc_eh`, the same missing-
`libgcc` problem the shim works around), so the official prebuilt
`cargo-deny-0.22.2-x86_64-pc-windows-msvc` binary was downloaded from the
cargo-deny release page and run from `target/` (git-ignored). It is the same
version the CI action downloads, so the policy result is representative.

## Untested

- **Execution on GitHub runners.** No run has happened; the workflow has never
  been pushed and no GitHub-side lint (`actionlint`, the Actions schema) was
  available locally. Only the YAML structure and the underlying `cargo`/`cargo
  deny` commands were validated.
- **The Windows (MSVC) toolchain.** Every local build used the
  `x86_64-pc-windows-gnu` toolchain plus the local link shim. CI uses
  `windows-latest` with the default MSVC toolchain and no shim; that combination
  was not exercised here.
- **Linux.** The `ubuntu-latest` job was not run. The Linux dependency graph
  additionally contains `rustix`/`linux-raw-sys` (via `tempfile`), which were
  never compiled or linted locally; the licence policy covers them, the build
  was not observed.
- **The cache action.** `Swatinem/rust-cache@v2` has not been observed doing a
  cold and a warm run.
- **The `cargo-deny-action` container.** The action itself was not executed; the
  equivalent command line was.

## Known limitations

- **Bench compile only.** `cargo bench --no-run` proves the benchmark target
  still builds and links, nothing more. No benchmark numbers are collected in
  CI: the runner is shared and noisy, and the `editor_perf` harness reads peak
  working set through PowerShell, i.e. it is Windows-only at run time. Numbers
  stay in `docs/workflows/C-editor-perf*.md`.
- **Sample checks are the existing synthetic tests.** "DOCX/XLSX/PPTX sample
  check" means the deterministic in-memory packages built by the test suite.
  There is no Office/LibreOffice/Word/WPS runtime in CI, so no document is ever
  reopened in a real application; that remains the manual script path described
  in `docs/workflows/D-office-acceptance.md`.
- **XML parsing check scope.** It is the well-formedness assertions already in
  the test suite (independent `roxmltree` parse of the produced parts), not a
  schema (ECMA-376 XSD) validation.
- **Advisories are not gated, and they currently fail.** Running
  `cargo deny check advisories` against the RustSec database today reports 8
  vulnerabilities: `RUSTSEC-2026-0194`, `RUSTSEC-2026-0195` in `quick-xml`
  0.37.5, and `RUSTSEC-2026-0367`, `-0368`, `-0369`, `-0429`, `-0545`, `-0548` in
  `zip` 2.6.1 (several concern `extract` to the filesystem, which this workspace
  does not use; the `quick-xml` ones are parser denial-of-service and quadratic
  behaviour). Gating the check while that is true would make `main` red, and
  fixing it means bumping `quick-xml`/`zip`, which is a dependency-workflow
  decision, not a CI change. Turning the check on is the natural follow-up once
  the dependencies move.
- **No MSRV job.** `rust-version = "1.85"` is not verified by a dedicated
  1.85 build; CI tracks stable.
- **Licence check runs on Linux only**, so the Windows-only part of the graph is
  not licence-checked. Every crate involved is also pulled in on Linux except
  `windows-sys`/`windows-link` (MIT OR Apache-2.0, both allowed).
