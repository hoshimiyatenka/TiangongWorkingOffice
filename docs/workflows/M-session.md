# Workflow M — format detection and session management

- Status: complete
- Branch: `wf/m-session`
- Baseline: `43a2a71`
- Extended by: `wf/backend-session-save` — editable XLSX/PPTX sessions, save and
  revert for all three families
- Crate: `crates/tiangong-session` (new workspace member)

## Problem

The three format crates each open their own format and stop there. A frontend
still has to decide what a file is, remember which file is open, track whether it
was edited, choose a save strategy per format, keep a recent-file list, schedule
autosave and guess whether a document is held by another program. Every one of
those decisions needs the same information — file identity, format family and
document state — and doing it per frontend means it will be done differently in
each one.

Workflow M puts that boundary in one crate that composes the existing format
crates and adds no parser, no writer and no dependency.

## Scope

In scope:

- format detection from the extension and from the package content, with an
  explicit policy for a disagreement;
- an open session per file, with typed access to the editable document of every
  family;
- document state (`Clean`/`Modified`) and save state (`NotSaved`/`Saved`/`Failed`);
- save, save-as, minimal-body export and revert, with a documented policy per
  format;
- failure recovery: no half-open session, no lost edit, retryable save;
- an in-memory recent-file list;
- an autosave interface the frontend schedules;
- a best-effort lock probe.

Out of scope, deliberately:

- a new XLSX or PPTX writer inside this crate: the session delegates to the
  fidelity writers of `tiangong-xlsx` and `tiangong-pptx`;
- a format converter: `save_as_new_docx` stays a DOCX-only body export and never
  turns a workbook or a deck into a DOCX;
- any UI, window, dialog or file picker;
- persistence of the recent-file list, settings or recovery files beyond the
  paths the caller passes in;
- databases, network synchronisation, cloud documents and file sharing;
- the crate split into `tiangong-core` / `tiangong-editor` / `tiangong-package`
  / `tiangong-bench` / `tiangong-cli` (see below).

## Public API

Format detection:

- `DocumentFormat { Word, Spreadsheet, Presentation }` with `extension()`,
  `display_name()`, `is_writable()` and `from_extension()`;
- `LegacyFormat { Word, Spreadsheet, Presentation }` with `from_extension()`;
- `detect_format(path) -> Result<DetectedFormat, FormatDetectError>`;
- `detect_format_bytes(bytes) -> Result<DetectedFormat, FormatDetectError>`;
- `DetectedFormat`: `format()`, `evidence()`, `is_mismatch()`;
- `FormatEvidence { ExtensionAndContent, ContentOnly,
  ContentOverridesExtension { extension, extension_format } }` with
  `is_mismatch()`, `extension()`, `extension_format()`.

Session:

- `Session::open(path) -> Result<Session, SessionError>`;
- `detected()`, `format()`, `path()`, `document()`, `warnings()`;
- `as_word()`, `into_word()`, `into_document()`;
- `as_spreadsheet()`, `as_spreadsheet_mut()`, `as_presentation()`,
  `as_presentation_mut()`;
- `state()`, `is_modified()`, `mark_modified()`, `mark_saved()`, `save_state()`;
- `word_editor() -> Option<Editor>`, `commit_word_editor(editor) -> bool`;
- `save()`, `save_as(path)`, `save_as_new_docx(path)`, `revert()`;
- `apply_autosave(decision) -> Result<AutosaveOutcome, SessionError>`.

State and documents:

- `SessionDocument { Word(ImportedDocx), Spreadsheet(EditableWorkbook),
  Presentation(PptxEditor) }` with `format()`, `as_*()`, `as_*_mut()`,
  `into_*()` and `warnings()`;
- `DocumentState { Clean, Modified }` with `is_modified()`, `is_clean()`;
- `SaveState { NotSaved, Saved { at }, Failed { message } }` with `is_saved()`,
  `saved_at()`, `failure()`.

Recent files:

- `RecentFiles::new(capacity)`, `add(path)`, `list()`, `remove(path)`, `clear()`,
  `len()`, `is_empty()`, `capacity()`, `Default` (10 entries);
- `DEFAULT_RECENT_FILES_CAPACITY`.

Autosave:

- `trait AutoSaveHook { fn on_tick(&mut self, session: &Session) ->
  AutosaveDecision; }`;
- `AutosaveDecision { Skip, Save, SaveTo(PathBuf) }`;
- `AutosaveOutcome { Skipped, Saved { path, in_place } }`;
- `AutosavePolicy::new(interval)`, `without_modification_check()`, `interval()`,
  `checks_modification()`, `should_autosave(session, elapsed)`, `Default`
  (60 s).

Lock probe:

- `probe_writable(path) -> LockProbe`, `LockProbe { Writable, ReadOnly,
  PossiblyLocked }` with `is_writable()`, `may_be_locked()`.

Errors and warnings:

- `SessionError { Io, Detect, Import { format, source: FormatError }, Save {
  format, path, source }, UnsupportedSave { format, reason },
  ExtensionMismatch { session, path, extension } }`;
- `FormatDetectError { Io, EmptySource, NotAnOoxmlPackage, LegacyFormat {
  format, extension }, CorruptPackage { reason }, UnknownContentType {
  content_type } }`;
- `FormatError { Word(DocxError), Spreadsheet(XlsxError),
  Presentation(PptxError), PresentationEdit(PptxEditError) }` with `format()`;
- `SessionWarning` with `format()`, `message()`;
- every error implements `Display` and `std::error::Error`, and `source()`
  exposes the format crate's typed error.

## Compatibility

This tranche is a deliberate breaking change for `tiangong-session` 0.1, taken
before any frontend released against it:

- `SessionDocument::Spreadsheet` now holds `EditableWorkbook` and
  `Presentation` holds `PptxEditor`, because a session that kept the read-only
  imports would have nowhere to put an edit that a later save must write.
  `as_spreadsheet()` and `as_presentation()` therefore return the editable types.
  A reader keeps the same calls for a workbook (`as_spreadsheet().workbook()`);
  a presentation reader moves from `as_presentation().presentation()` to
  `as_presentation().source().presentation()`, because the editor keeps its edits
  as patched XML next to the untouched import.
- `SessionDocument` no longer implements `Clone`, because `EditableWorkbook` does
  not; the session never cloned it.
- `FormatError` gains `PresentationEdit(PptxEditError)` for the editor's own
  failures, which have no `PptxError` equivalent.
- `DocumentFormat::is_writable()` returns `true` for all three families, and
  `revert()` no longer returns `UnsupportedSave` for a non-word session.
- A failed `revert()` on a deleted source path is now `SessionError::Io`
  (`NotFound`) instead of the importer's wrapped error, because `revert()` runs
  the same open pipeline as `Session::open`.

The rationale is that 0.1 has no released consumer, and the alternative — a
parallel editable document plus a snapshot — would have made every save choose
between two sources of truth.

## Format detection policy

The extension is a hint; the package content decides. The authoritative value is
the content type `[Content_Types].xml` declares for the part that `_rels/.rels`
names as `officeDocument`, which is exactly what each format importer already
resolves.

| Extension | Hint |
| --- | --- |
| `.docx`, `.docm` | word |
| `.xlsx`, `.xlsm` | spreadsheet |
| `.pptx`, `.pptm` | presentation |
| `.doc`, `.dot`, `.xls`, `.xlt`, `.ppt`, `.pot` | legacy binary, rejected before the file is read |
| anything else, or none | none |

Detection results:

1. extension and content agree → `ExtensionAndContent`;
2. no mapped extension → `ContentOnly`;
3. extension and content disagree → `ContentOverridesExtension`, the content
   wins, and `Session::warnings()` reports the disagreement first.

Why the content wins rather than an error: an OPC package is self-describing, so
the content type is the file's own claim about itself, while a name is often an
artifact of saving, downloading or renaming. Refusing a readable document over its
name would hide content the user can see in Explorer. The mismatch is never
silent: it is structured evidence on the session and a warning string. Converting
or renaming the file is a frontend decision this crate does not take.

Two consequences are documented rather than hidden:

- A `.docx` that contains a spreadsheet opens as a spreadsheet session. Its
  in-place save is refused with `ExtensionMismatch`, so nothing is written under
  the word name; `save_as` under an `.xlsx` name writes it.
- A word package under a spreadsheet name opens as a word session, but an
  in-place save is refused with `ExtensionMismatch`: writing a DOCX package under
  a name that says "spreadsheet" would be a lie on disk. `save_as` under a
  matching name is the remedy, and the mismatch warning says so before the user
  tries.

Saving is therefore stricter than opening. The destination check looks only at
the extension: a known OOXML extension of another family, or a legacy binary
extension, is refused; an unknown or absent extension is accepted, because backup
suffixes and scratch names are the caller's business.

Legacy extensions are rejected before the file is read, so a `.doc` file reports
`LegacyFormat` even when it is missing or unreadable: the extension alone proves
the file is outside this workspace's scope. `.dot`, `.xlt` and `.pot` are the same
binary formats and are handled identically.

Detection reports the document *family*, not importability. `application/vnd.ms-word.document.macroEnabled.main+xml`
(macro-enabled `.docm`) is detected as the word family, but the docx importer only
accepts the plain document content type, so `Session::open` fails with
`SessionError::Import`. Binary `.xlsb` workbooks are likewise detected as the
spreadsheet family and then rejected by the xlsx importer. Detection never claims
a file can be edited.

How content is inspected: `tiangong-session` asks the three importers in a fixed
order (word, spreadsheet, presentation). Each rejects a foreign package with
`UnsupportedContentType(main_part_content_type)` after reading only
`[Content_Types].xml` and `_rels/.rels`, which is the answer detection needs. A
package that one importer accepts is reused, so a normal open parses the file once.
The crate therefore needs no ZIP or XML dependency of its own, and the workspace
keeps exactly one OPC reader per family, with its documented size caps.

## State machine

```text
Session::open
      │
      ▼
Clean / NotSaved ──────────────► (a failed open creates no session at all)
      │      ▲
      │      └── save() / save_as() / mark_saved() ──► clean, Saved { at }
      │
      │ edit (word_editor + commit_word_editor,
      │       as_spreadsheet_mut / as_presentation_mut + mark_modified)
      ▼
Modified / NotSaved
      │
      ├── save() fails ────────────► Modified / Failed { message } (retryable)
      ├── apply_autosave(SaveTo) ──► Modified / unchanged (recovery copy)
      └── revert() ────────────────► Clean / NotSaved (every family)
```

- `DocumentState` is explicit. It is set by `mark_modified()` or
  `commit_word_editor()`, never inferred from the model, because only the caller
  knows whether its own edit path was a user edit or a background refresh. An
  edit through `as_spreadsheet_mut()` or `as_presentation_mut()` is visible to
  the next save immediately, but the session stays `Clean` until the caller says
  otherwise.
- `commit_word_editor()` compares the editor's document with the session's and
  returns `false` without touching the state when the text is identical, so an
  edit that was undone does not leave a session looking dirty.
- `SaveState` tracks write attempts only: an edit never changes it, and a refused
  save (`ExtensionMismatch`) is not a failed attempt.
- `Session::word_editor()` hands out an editor over a copy. Nothing is committed
  until `commit_word_editor`, so a cancelled edit needs no rollback. The
  spreadsheet and presentation accessors edit the session's own value, so their
  rollback is `revert()`.
- `revert()` reloads from the session path and returns the session to the
  freshly-opened state: clean, and `SaveState::NotSaved`. A failed reload leaves
  the in-memory document and both state values untouched.

## Save policy per format

| Operation | Word | Spreadsheet | Presentation |
| --- | --- | --- | --- |
| `save()` | fidelity copy to the session path; refuses a path whose extension names another family; cleans, records `Saved` | same, via `EditableWorkbook::write_fidelity_copy_file` | same, via `PptxEditor::write_fidelity_copy_file` |
| `save_as(path)` | fidelity copy; adopts the path on success; refuses a foreign or legacy extension | same | same |
| `save_as_new_docx(path)` | new minimal body-only package; lossy export; no state change | `UnsupportedSave`, destination not touched | `UnsupportedSave`, destination not touched |
| `revert()` | re-imports the session path | re-imports the session path | re-imports the session path |
| autosave `Save` | same as `save()` | same as `save()` | same as `save()` |
| autosave `SaveTo(path)` | fidelity copy to `path`; state unchanged | same | same |

Every fidelity writer shares one strategy: it copies the original package and
rewrites only the parts an edit touched (DOCX text nodes, XLSX cells and
structural parts, PPTX slide and presentation parts), serializes into a unique
temporary file next to the destination, re-opens and verifies it, and only then
moves it over the destination with a backup fallback. A failed save therefore
leaves the previous file byte-identical, and saving over the path the document was
imported from is safe because the package is held in memory.

The session feeds the import that detection already performed into the editable
type, so opening parses the file once. XLSX uses
`EditableWorkbook::from_import`; PPTX uses `PptxEditor::open` on the import's
package snapshot, because the PPTX crate exposes no from-import constructor and
this tranche does not add one. The PPTX editor's warnings — the import warnings
plus its documented read-only-scope notice — are what `Session::warnings()`
reports for a presentation.

`save_as_new_docx` is a different payload on the same file strategy. It is an
export: the minimal package drops styles, tables, headers, footers and notes, so it
is not a save of the session's fidelity data. It deliberately does not change the
path, `DocumentState` or `SaveState`, and a failure is returned to the caller
without being recorded as a save failure. A spreadsheet or presentation session
returns `UnsupportedSave { format, reason }` before the destination is touched:
converting a workbook or deck to a body-only DOCX is not a behaviour this crate
has.

Destination checking applies to `save()` (the session path), `save_as` and
`save_as_new_docx`: a destination whose extension maps to another family or to a
legacy binary format is refused with `ExtensionMismatch` before anything is
written. An unknown or absent extension is accepted.

## Failure recovery

- `Session::open` returns a `Result`, so a failed open leaves no session, no state
  and no file (the importers open the file read-only).
- A failed save keeps the modified document in memory, records
  `SaveState::Failed { message }` with the writer's message, and does not clear
  `DocumentState::Modified`. After the cause is removed — a missing directory
  created, a holder released — the same `save()` succeeds and the document becomes
  clean. This is exercised for DOCX and XLSX.
- A failed `revert` leaves the session's document and state untouched. A deleted
  source is reported as `SessionError::Io` with `NotFound`.
- The format writers' atomic replace is the guarantee behind "the previous file
  was left unchanged"; this crate delegates to it and does not implement a second
  writer.

## Recent files

`RecentFiles` is an in-memory, most-recent-first list. Entries are stored exactly
as added (the path the user opened) and deduplicated by canonical path when the
file system can canonicalize both sides; a path that no longer exists is compared
verbatim. `add` moves an existing entry to the front, `remove` drops every entry
naming the file, `clear` empties the list, and entries beyond the capacity are
dropped from the end. A capacity of zero keeps nothing.

It is not persisted. A persisted list needs an application-data location, a format
version, escaping rules for paths that contain newlines and an atomic rewrite — all
of which belong to the frontend that knows where its app data lives. A frontend
stores `list()` and replays `add()` at startup; this crate does not silently own a
file in the user's profile.

## Autosave interface

`AutoSaveHook` is a trait the frontend implements; `AutosavePolicy` is a
ready-made interval-plus-modified rule; `Session::apply_autosave` executes the
decision and validates it against the format.

There is no background thread, no timer loop and no file watcher in the library.
Scheduling belongs to the frontend because it owns the event loop, the UI freeze
policy and the crash-recovery story, and because a library thread would outlive
whatever window started it.

`AutosaveDecision::SaveTo(path)` is the recovery-copy path: it writes a fidelity
copy to the given file and leaves the source file, the modified flag and the save
state alone, so a recovery write can never make a session look saved. A failed
recovery write is still recorded as `SaveState::Failed`, because it is a failed
write attempt.

## Lock probe

`probe_writable` reads the metadata and then opens the file for writing **without**
truncating, creating or modifying anything, then drops the handle.

- `Writable`: the open succeeded.
- `ReadOnly`: the path is a directory, or the read-only attribute is set.
- `PossiblyLocked`: the path exists with no read-only attribute but the write open
  failed.

Limits, all documented on the type:

- Safe Rust cannot request a Win32 share mode or an advisory lock, so a sharing
  violation and an access-control denial are indistinguishable; both are reported
  `PossiblyLocked`.
- A path that does not exist is reported `Writable`: no lock can exist on a name
  with no entry, and proving directory writability would need a create/delete side
  effect. A missing directory still fails at save time with the writer's own
  `MissingParentDirectory`.
- The probe is a snapshot; the window between probe and write (TOCTOU) is
  unavoidable, and the writer's atomic replace is the real protection.
- Measured, not assumed: a file that carries the read-only attribute is reported
  `ReadOnly` but **can still be saved**, because the writer renames the destination
  aside. The probe is a warning for the user, not an enforcement. A test pins this
  behaviour so a change is noticed rather than assumed.
- A file held with share mode 0 by another process is reported `PossiblyLocked`,
  and `save()` then fails with `SessionError::Save` and leaves the previous bytes
  intact. This is tested on Windows.

## Deferred crate split

The workflow plan sketches `tiangong-core`, `tiangong-editor`, `tiangong-package`,
`tiangong-bench` and `tiangong-cli`. This tranche does not perform that split:

- the three format crates are green, documented and each owns a clear OPC
  boundary; moving their modules would change no behaviour while moving every
  test, benchmark and document that references them;
- a split is only reviewable when its consumer exists. This crate is that
  consumer: it defines the boundary the split needs (file identity, format,
  document state, save policy) and every later `tiangong-core`/`tiangong-cli`
  caller will go through it;
- performing a large mechanical move in the same commit as a new behaviour makes
  both harder to review and impossible to bisect.

The split therefore remains a mechanical refactor behind this API, to be done in
its own change once the editor and CLI tranches need it. Database and network
synchronisation also remain deferred; sessions use the local file system only.

## Verified

`crates/tiangong-session/tests/session.rs` has 24 tests. Packages are built in the
test binary from literal XML with the `zip` dev-dependency, because the format
crates' own package builders are private to their test binaries. Covered:

1. extension and content agree for all three families, case-insensitive
   extension, family helpers, and `is_writable()` true for every family;
2. a spreadsheet under a `.docx` name is detected from content, reports
   `ContentOverridesExtension`, and its session warns with the exact extension;
   the reverse case (a word package under a `.xlsx` name) opens as word, refuses
   an in-place save with `ExtensionMismatch`, records no failed attempt and saves
   under a new matching name; byte-only detection reports `ContentOnly`;
3. `.doc`/`.dot`/`.xls`/`.ppt` are rejected as `LegacyFormat` with the right
   family, including a file that does not exist, because the extension decides
   before I/O;
4. empty input, plain text, a ZIP without package metadata, a package with an
   unknown main content type, and a missing file each produce their own error;
5. every family is detected from bytes alone, including a macro-enabled word
   package, which is detected but cannot be imported;
6. all three families open, with typed accessors, cross-format accessors
   returning `None`, initial `Clean`/`NotSaved`, and `into_document`/`into_*`;
7. a broken document part reports `SessionError::Import` with the importer as
   `source()` and leaves the file unchanged; a `.docm` is detected as word and
   then rejected by the importer;
8. word edit → commit → modified → fidelity save → re-open shows the new text;
   an uncommitted editor leaves the session clean; committing an unchanged
   document is not a modification; a spreadsheet session has no word editor;
9. `save_as` adopts the new path, leaves the original unchanged, refuses a
   foreign and a legacy extension without creating the destination, and accepts
   a bare name;
10. the minimal-body export writes a re-openable package and leaves the session
    modified, on its original path, with `NotSaved`;
11. a save into a missing directory fails, records `Failed`, keeps the edit and
    the source bytes, and succeeds after the directory is created;
12. a spreadsheet session edits a cell through `as_spreadsheet_mut`, stays clean
    until `mark_modified`, saves to the source path, re-opens with the edited
    value, and `save_as` adopts a copy without touching the source while a
    foreign extension is refused;
13. a failed spreadsheet save into a missing directory records `Failed`, keeps
    the bytes of the source and the edit in memory, and succeeds after the
    directory is created;
14. a presentation session replaces a shape's text, saves, re-opens with the new
    text and one slide, and `save_as` writes a copy;
15. `save_as_new_docx` is word-only: a spreadsheet or presentation session gets
    `UnsupportedSave` and creates no destination;
16. `revert` discards spreadsheet and presentation edits, and a failed revert
    on a deleted source reports `Io` and keeps both the edits and the modified
    flag;
17. `revert` restores the opened word text, then the last saved text after a
    save, and a failed reload leaves the in-memory document and state alone;
18. recent-file ordering, move-to-front dedupe across path spellings, capacity
    truncation, remove-twice, clear, zero capacity and the default capacity;
19. autosave policy against elapsed time and modification for word and
    spreadsheet sessions, `Skip`, a recovery copy that changes nothing, and a hook
    driving an in-place save;
20. `probe_writable` on a writable file, a directory, a read-only file and a
    missing path, without modifying what it inspects;
21. a read-only attribute is advisory: the probe says `ReadOnly`, the save
    succeeds, the attribute is gone afterwards and no temporary or backup file is
    left;
22. a Windows share-mode-0 holder: probe says `PossiblyLocked`, `save()` fails and
    the previous bytes survive, then the retry succeeds after the holder is
    released;
23. the synthetic packages themselves import with the expected cell text, sheet
    name, one slide and the slide's shape text.

`mark_modified`/`mark_saved` are also exercised for a spreadsheet session.

The workspace had 332 tests at this tranche's base; after it the workspace has
337. No existing format-crate test changed.

## Untested

- No GUI, no window, no file dialog, no drag-and-drop and no clipboard; this
  crate has no UI.
- No real Office producer file was opened. Every package is synthetic and minimal;
  the format crates' own acceptance suites cover real-file parsing.
- Spreadsheet and presentation saves are exercised on synthetic packages only:
  that the writer's round trip is faithful for real files is the format crates'
  test scope, not this crate's.
- The presentation editor is not exercised beyond one shape-text replacement. The
  editor keeps its edits as patched XML beside the import, so a caller that reads
  `as_presentation().source()` sees the file the session opened, not the pending
  edit; the tests read the built package instead.
- Autosave scheduling is not exercised: only the policy predicate and one applied
  decision per kind, because the timer belongs to the frontend.
- The lock probe under a real Word/WPS lock was not exercised; the sharing-violation
  case uses `share_mode(0)` from the test, and the Office installation on this
  machine fails to automate (0xFFF40005).
- Non-Windows lock behaviour and ACL denials were not exercised. A denied ACL is
  reported `PossiblyLocked`.
- Recent-file persistence is not implemented, so nothing is tested.
- The two API examples in the rustdoc output are `text` blocks, not compiled
  doctests. Doctest linking uses `RUSTDOCFLAGS`, so on this Windows toolchain the
  mingw shim that the build needs would have to be repeated there; the workspace
  keeps zero doctests rather than a second, divergent set of build flags.
- No benchmark: the session adds one import per open and no per-edit work, and the
  format crates' measurements (C, H) still describe the cost.

## Known limitations

- Saving is fidelity-only: the session writes what the format crates can rewrite
  and adds no new content. `save_as_new_docx` remains a DOCX-only lossy export;
  there is no "convert this workbook to DOCX" path.
- `DocumentState` is only as accurate as the caller: an edit made through
  `as_spreadsheet_mut()` or `as_presentation_mut()` is not marked modified by the
  session. An edit applied to a word editor that is never committed is invisible
  by design.
- `warnings()` rebuilds the list on every call; it allocates, and it is not a
  cached snapshot. A presentation's list includes the PPTX editor's read-only
  scope notice, so it is longer than the importer's list.
- The destination check inspects only the extension. A file whose content
  disagrees with its new name can be replaced, because the extension is not
  re-sniffed.
- A document opened from a path whose extension names another family cannot be
  saved in place: `save()` refuses with `ExtensionMismatch` and only `save_as`
  under a matching name can write it. The session keeps the opened path until
  such a save-as succeeds.
- `revert()` re-imports the whole file through `Session::open`, including format
  detection; there is no conflict detection, no file timestamp comparison and no
  "changed on disk" warning. A deleted source is reported as `Io`.
- No merge, no recovery-file discovery, no crash-recovery startup path, no undo
  across a save, and no session serialisation.
- The presentation editor holds edits as patched XML; `as_presentation().source()`
  is the opened import, so a reader that wants pending edits must read the built
  package.
- The recent-file list keeps at most one path per canonical file but cannot tell
  two different files with the same name apart in an UI listing beyond the path
  shown.
- `ExtensionMismatch` is the only destination validation; an empty path, a path to
  a directory and a missing parent are reported by the format writer as its own
  error, wrapped in `SessionError::Save`.

## Validation

Commands run from the worktree with
`RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`:

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps`
