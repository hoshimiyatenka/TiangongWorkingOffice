# 工作流 Q，持续集成

- Status: complete (local validation and GitHub runner execution verified; see
  "GitHub runner results")
- Branch: `wf/q-ci`
- Baseline: `ebd2c80`；runner 结果记录于 `integration/phase3-gh` 的 `7f50027`
- MSRV job: added on `wf/ci-msrv` (baseline `d85c94c`); see "Jobs and steps"
  and the separate validation subsection below.
- `gui` job: added with the desktop window workspace (`apps/tiangong-desktop`);
  see the `gui` subsection. First runner result: everything green except the
  licence step, which used a Docker action on a Windows runner; the second run
  then failed on a path that the job's working directory had doubled. Both are
  fixed (native `cargo-deny` binary, absolute paths).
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

Jobs: `check` (the stable matrix), `gui` (the desktop window's separate
workspace, Windows only), `msrv` (the declared 1.89 minimum), `advisories`
(non-blocking) and `licenses` (cargo-deny). They are independent, so a failure in
one still reports the result of the others.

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

### `gui` (`windows-latest`)

`apps/tiangong-desktop` is a workspace of its own (`[workspace]` in its
`Cargo.toml`), with its own `Cargo.lock` and its own `deny.toml`. It cannot be a
member of the root workspace: GPUI's dependency graph on
`x86_64-pc-windows-gnu` is **489 packages** and carries BSD-2-Clause,
BSD-3-Clause, ISC, CC0-1.0 and MPL-2.0, none of which the root policy allows on
purpose. Adding them to the root allow list would widen the licence surface of
every core crate; putting the window in the root workspace would also turn a
3-second `cargo test --workspace` into linking a 700-package graphics stack.

So this job exists for that workspace alone. Every step runs with
`working-directory: apps/tiangong-desktop`, so the GUI `Cargo.lock` and
`deny.toml` are the ones in force.

| Step | Command | Covers |
| --- | --- | --- |
| Checkout | `actions/checkout@v4` | — |
| Toolchain | `dtolnay/rust-toolchain@stable`, `components: rustfmt, clippy` | same stable toolchain as `check` |
| Cache | `Swatinem/rust-cache@v2` with `shared-key: gui` and `workspaces: apps/tiangong-desktop -> target` | a cache of its own; the root lockfile is unrelated |
| Format | `cargo fmt --all -- --check` | the GUI workspace only |
| Lint | `cargo clippy --all-targets --locked -- -D warnings` | no `--workspace` here, because this workspace has exactly one member and `--all-targets` is what matters (GPUI's own lints are not in scope) |
| Test | `cargo test --locked` | the four key-translation tests; rendering, IME and dialogs need a display and are manual acceptance items |
| Release build | `cargo build --release --locked` | proves the window **links**, which `cargo check` does not — the first MSVC link of this crate happens on the runner, because the development machine's git-bash shadows MSVC's `link.exe` with the Unix `link` |
| Licences | `taiki-e/install-action@v2` (`cargo-deny@0.22.2`), then `cargo deny --all-features --manifest-path ${{ github.workspace }}/apps/tiangong-desktop/Cargo.toml --config ${{ github.workspace }}/apps/tiangong-desktop/deny.toml check licenses bans` | the GUI policy; both paths are absolute so the working directory cannot shadow them, and `--config` means the root `deny.toml` can never be picked up by accident |

The licences step does **not** use `EmbarkStudios/cargo-deny-action@v2` like the
root `licenses` job does: that action is a Docker action, and GitHub refuses to
run one on `windows-latest` (`Container action is only supported on Linux`). The
first run of this job failed on exactly that line, after `fmt`, `clippy`, `test`
and the release link had all passed.

The second run got further and failed differently:
`--manifest-path must point to a Cargo.toml file`, exit 1. The step inherits
`working-directory: apps/tiangong-desktop`, so the repo-relative manifest path
resolved to `apps/tiangong-desktop/apps/tiangong-desktop/Cargo.toml`. Both paths
are now written from `${{ github.workspace }}`, which is correct whether or not a
working directory is set. That exact command form was run locally from the GUI
workspace against a real `cargo-deny 0.22.2` binary and returned
`bans ok, licenses ok`.

Windows only: 0.1.0-alpha targets Windows alone, the input path implemented is
`WM_CHAR`/`WM_IME_COMPOSITION` plus DirectWrite, and a Linux job would need
X11/Wayland system libraries the runner does not ship.

First green run: `44843a8`, six jobs, `gui (windows)` 16m09s wall
(`19:57:53`–`20:14:02` UTC), the other five 20–155 s. Earlier attempts on the
same job failed twice on the licence step — once because the action is a
container action, once because the working directory doubled a relative
`--manifest-path` — and never on the crate.

The GUI `deny.toml` differs from the root one only in its allow list: it adds
BSD-2-Clause, BSD-3-Clause, ISC, CC0-1.0, MPL-2.0 and NCSA. The MPL-2.0 entry is
the one worth recording: it arrives through `dwrote` (DirectWrite bindings),
`cbindgen` and `option-ext`, MPL-2.0 §3.3 permits distributing a larger work that
combines MPL-covered files with AGPL-3.0-only files, and the MPL files are
unmodified dependencies rather than files this project edits.

### `msrv` (`ubuntu-latest`)

`rust-version = "1.85"` in the workspace `Cargo.toml` is a promise, and a
promise that no stable-toolchain job can keep: stable accepts every feature 1.85
has, so it can never fail when the code starts using something newer. This job
pins the exact minimum and builds against it.

Linux is enough for this purpose. The MSRV is a property of the language and
standard-library surface the code uses, not of the operating system: if a
construct needs 1.86, it fails to compile on `ubuntu-latest` just as it would on
Windows. A second MSRV platform would double the wall time for almost nothing:
the workspace contains exactly two `#[cfg(windows)]` items — the peak-working-set
reader in `tiangong-docx/benches/editor_perf.rs` and one test in
`tiangong-session/tests/session.rs` — and both are gated items rather than
type-defining code, so everything else compiles identically on either OS. The
honest trade-off is that those two items are not type-checked by this job; see
"Known limitations".

| Step | Command | Covers |
| --- | --- | --- |
| Checkout | `actions/checkout@v4` | — |
| Toolchain | `dtolnay/rust-toolchain@1.85.0` | exactly 1.85.0, pinned; **not** `stable` |
| Show toolchain | `rustc -V --verbose`, `cargo -V` | proves in the log that the run really used 1.85.0 |
| Cache | `Swatinem/rust-cache@v2` with `shared-key: msrv-1.85.0` | a cache of its own, so artifacts built by the newer stable compiler in `check` are never reused |
| MSRV check | `cargo check --workspace --all-targets --locked` | type-checks libs, bins, tests, benches and examples against 1.85.0 |

`timeout-minutes: 30` is a generous ceiling rather than a tight budget: the
point is to fail a hung or pathologically slow job well before GitHub's default
six-hour limit, not to constrain a normal run.

Why `cargo check --all-targets --locked` and not something heavier:

- **`cargo check` does not link the workspace crates.** The MSRV question is
  "does this source compile with 1.85", and linking final binaries adds a
  toolchain/linker dependency without changing the answer. (`cargo check` still
  compiles and links build scripts and proc macros, because it has to run them;
  on a normal Linux runner the C linker is present, so no shim is needed there.
  On the Windows development machine it is needed even for `check` — see the
  validation subsection.)
- **`--all-targets`** is the part that makes the signal meaningful. A plain
  `cargo check` only covers the lib/bins and would miss a test, bench or example
  that uses a 1.86 API; `--all-targets` pulls libs, bins, tests, benches and
  examples into the same compilation, so the whole workspace is type-checked at
  the minimum version.
- **`--locked`** keeps `Cargo.lock` authoritative, so the MSRV run resolves the
  same graph as every other job instead of silently picking a newer dependency.

### `licenses` (`ubuntu-latest`)

`EmbarkStudios/cargo-deny-action@v2` with `command: check licenses bans`,
`arguments: --all-features`, `manifest-path: ./Cargo.toml`. The action is a
Docker action that downloads the prebuilt `cargo-deny` binary (0.22.2 at the
time of writing), so it only runs on Linux — one platform is enough because the
dependency graph and the policy are platform independent in practice.

### `advisories` (`ubuntu-latest`, non-blocking)

`EmbarkStudios/cargo-deny-action@v2` with `command: check advisories`,
`arguments: --all-features`, `manifest-path: ./Cargo.toml`, and
`continue-on-error: true`. It needs the RustSec database cloned from GitHub on
every run, so it is not a required check yet: leaving it blocking while `zip`
2.6.1 is still in the lockfile would make every run red for a known,
already-planned dependency change. The job exists so the count is visible on
each run; flipping `continue-on-error` to `false` is the follow-up once `zip`
moves to 9.x.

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
  a silent pass. The same holds for ISC and MPL-2.0. The desktop window's
  workspace is where that review happened: see `gui` above.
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
  licence concern and there are none today), `deny`/`skip` are empty. A
  path-only internal dependency (`{ path = "../tiangong-docx" }`) is a wildcard
  requirement and fails this check, so the CLI and session manifests declare
  `version = "0.1.0"` alongside the path.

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

### `msrv` job, verified for this change

The table above records the original Q validation. The MSRV job was added later
and checked separately:

| Command | Result |
| --- | --- |
| `rustup toolchain list` before | only `stable-*`; no 1.85 |
| `rustup toolchain install 1.85.0-x86_64-pc-windows-gnu --profile minimal` | installed, `rustc 1.85.0 (4d91de4e4 2025-02-17)` |
| `cargo +1.85.0 check --workspace --all-targets --locked`, `RUSTFLAGS=''` | **failed**, but not on the workspace: the gnu build scripts could not link (`lld: error: unable to find library -lgcc_eh`), this machine's missing-`libgcc` problem, not a 1.85 problem |
| `cargo +1.85.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked` with the local shim | **exit 0**, `Finished dev profile`; all five crates (`tiangong-docx`, `-xlsx`, `-pptx`, `-session`, `-cli`) type-checked as 1.85 |
| `cargo +1.85.0 …` resolving to the host-named toolchain, i.e. `1.85.0-x86_64-pc-windows-msvc` | failed, because this machine has no MSVC `link.exe` (the `link` on `PATH` is the Unix utility). Not an MSRV signal. |
| `python -c "import yaml;yaml.safe_load(open('.github/workflows/ci.yml',encoding='utf-8'))"` | `YAML_OK`, with the new `msrv` job present |

Two things worth recording about that run:

- **`cargo check` does not link the workspace crates, but it does compile and
  link build scripts and proc macros**, and those need the shim on this machine.
  The shim is therefore a local, machine-specific requirement for *every* cargo
  command here, `check` included; the CI job needs none of it, because a normal
  Linux runner has a C linker and a complete `libgcc`. The MSRV surface itself
  is what the job proves, and that part passed.
- The stable gates were re-run for this change and stayed green: `cargo fmt --all
  -- --check` (exit 0), `cargo clippy --workspace --all-targets --locked -- -D
  warnings` (exit 0), `cargo test --workspace --locked` (exit 0, **332 passed /
  0 failed**, up from the 147 above because `tiangong-session`/`tiangong-cli` and
  their tests have landed since the original Q baseline), `RUSTDOCFLAGS='-D
  warnings' cargo doc --workspace --no-deps --locked` (exit 0).

## GitHub runner results

The workflow now runs on GitHub Actions for every push to
`integration/phase3-gh`. The final run, on `7f50027` (2026-12-01
14:53:27–14:55:30 UTC, 2m03s wall), passed all four jobs:

| Job | Result | Wall time |
| --- | --- | --- |
| `check (ubuntu-latest)` | success | 53s |
| `check (windows-latest)` | success | 2m01s |
| `msrv (Rust 1.85.0)` | success | 22s |
| `dependency licenses` | success | 23s |

Run: <https://github.com/hoshimiyatenka/TiangongWorkingOffice/actions/runs/46672592017>

Two failures preceded that run; both were configuration problems, both fixed:

1. `9e2e975` and `cf4c9b6`: `check (ubuntu-latest)` rejected
   `crates/tiangong-docx/benches/editor_perf.rs` with `unused import:
   std::process::Command` (`-D unused-imports` implied by `-D warnings`). The
   import existed only for the `#[cfg(windows)]` peak-working-set helper, so it
   is now the fully qualified path inside that helper (`8069b4a`).
2. `8069b4a`: every job passed except `dependency licenses`. `cargo-deny`
   rejects wildcard requirements, and a path-only internal dependency
   (`tiangong-docx = { path = "..." }`) carries an implicit `*` version. The CLI
   and session manifests now declare `version = "0.1.0"` alongside the path
   (`7f50027`); `Cargo.lock` is unchanged.

The second failure was reproduced locally with the same prebuilt
`cargo-deny 0.22.2` binary. After the fix it reports `bans ok, licenses ok`,
with only the non-fatal `license-not-encountered` warning for
`Apache-2.0 WITH LLVM-exception` (that expression is absent from the Windows
graph; the Linux job warns but does not fail).

Notes on what the green run proves and does not prove:

- The **Windows MSVC** toolchain, the **Linux** dependency graph
  (`rustix`/`linux-raw-sys` via `tempfile`), the **MSRV job on
  `ubuntu-latest`** and the **`cargo-deny-action` container** are now
  exercised for the first time, closing the corresponding gaps listed in the
  original Q report.
- The test step passed on both platforms, but its count is not parsed from the
  runner log. The workspace count recorded in the index (337) comes from the
  local rerun before this documentation commit.
- The `msrv` job remains a type-check, not a test run; benchmark numbers are
  still not collected on the shared runner (see "Known limitations").
- One non-fatal annotation remains: `actions/checkout@v4` targets Node.js 20,
  which GitHub currently force-runs on Node.js 24. It does not affect results
  and should be revisited when the action is upgraded.

## Previously untested, now verified on runners

The following gaps from the original report were closed by the runs above:

- GitHub runner execution of the whole workflow (`check` on both platforms).
- The Windows (MSVC) toolchain with no local link shim, plus the two
  `#[cfg(windows)]` items the Linux jobs skip.
- The Linux build and dependency graph.
- The `msrv` job with `dtolnay/rust-toolchain@1.85.0` and its own cache key.
- The `cargo-deny-action` container and the `--all-features` policy check.

Still not verified by design: benchmark numbers (not collected), real
Office/WPS reopening (external machine, see
[D-office-acceptance.md](D-office-acceptance.md)), and a cold-cache
observation of `Swatinem/rust-cache@v2` (the green run reused a warm cache).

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
- **Advisories run as a non-blocking job.** `advisories` runs
  `cargo deny check advisories` against the RustSec database with
  `continue-on-error: true` on the scan step, so every run publishes the current
  count without making `main` red. Before the quick-xml upgrade the scan
  reported 8 vulnerabilities: `RUSTSEC-2026-0194`, `RUSTSEC-2026-0195` in
  `quick-xml` 0.37.5, and `RUSTSEC-2026-0367`, `-0368`, `-0369`, `-0429`,
  `-0545`, `-0548` in `zip` 2.6.1. After `quick-xml` moved to 0.41.0 (PR #2)
  the scan on the integration head reports **6, all in `zip` 2.6.1**: several
  concern `extract` to the filesystem, which this workspace does not use. The
  six remain until `zip` moves to 9.x, which needs an MSRV change from 1.85 to
  1.88. Dropping `continue-on-error` is the follow-up once `zip` moves.
- **MSRV is a compile check, not a test run.** The `msrv` job now proves the
  workspace type-checks against 1.85.0; it does not execute the test suite on
  1.85. The tests run on stable in `check`. A second test job on the minimum
  toolchain was judged not worth the wall time: the tests exercise library
  behaviour rather than compiler features, and a 1.85-only behavioural
  difference is far less likely than a compile break, which the `msrv` job does
  catch.
- **Two `#[cfg(windows)]` items are not MSRV-checked.** The Linux `msrv` job
  never compiles the peak-working-set reader in
  `tiangong-docx/benches/editor_perf.rs` or the Windows-only test in
  `tiangong-session/tests/session.rs`. They are compiled on stable by the Windows
  `check` job, so a break there is still caught — just not at 1.85. Adding a
  Windows MSRV job for two gated items was not judged worth a third runner
  allocation.
- **Licence check runs on Linux only**, so the Windows-only part of the graph is
  not licence-checked. Every crate involved is also pulled in on Linux except
  `windows-sys`/`windows-link` (MIT OR Apache-2.0, both allowed).
