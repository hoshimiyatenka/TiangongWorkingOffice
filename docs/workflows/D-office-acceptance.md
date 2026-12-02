# D - Office acceptance samples and external reopen

## Problem

The DOCX kernel needs reproducible evidence that a fidelity save keeps a rich
document intact, but the repository previously had only hand-written in-memory
fixtures and a one-off example. There was no single sample that combined a
heading style, bold text, an inline image, a 2x2 table, a field and a tracked
revision, and no reusable check that the saved main document is strict XML while
every other package part is byte-identical. Manual Word/WPS acceptance also
depended on ad-hoc paths.

This host can run the WPS Writer side only. Real Microsoft Word reopen is still
**PENDING on another machine**; the 2026-12-02 local rerun is recorded at the
end of this file.

## Approach

### Deterministic sample generator

`crates/tiangong-docx/tests/support/office_samples.rs` builds two packages in
memory:

- `rich_docx()` - a transitional WordprocessingML package with a `Heading1`
  paragraph, bold coloured text, a 32x32 generated PNG inserted as a
  `wp:inline` drawing, a bordered 2x2 table, a `PAGE` field with
  begin/separate/end markers, a tracked `w:ins` revision, plus styles,
  settings, font table, core properties and extended properties parts.
- `malformed_docx()` - a readable OPC ZIP whose `word/document.xml` is missing
  the closing `w:document` element. It is intentionally invalid only at the XML
  layer.

Generation is deterministic: ZIP entry order, permissions and timestamp
(`2026-01-01T00:00:00`) are fixed, deflate level is fixed, and the PNG is
written from a fixed checkerboard using stored deflate blocks with computed
CRC-32 and Adler-32 values. No binary fixture is committed. The generator writes
only to a test temporary directory unless `TIANGONG_OFFICE_SAMPLE_DIR` is set.

### Integration test

`crates/tiangong-docx/tests/office_samples.rs` writes the samples to a
temporary directory, imports the rich sample, replaces the middle text run of
the ordinary paragraph through `Editor`, and writes a fidelity copy. It asserts:

1. **Strict XML well-formedness** of `word/document.xml` with `roxmltree`, an XML
   parser independent of the crate's `quick-xml` reader. The root must be
   `w:document` in the WordprocessingML namespace.
2. **Successful re-import** with the expected editable paragraphs.
3. **Edited text present, original absent**, and the edited run keeps its bold
   formatting. The saved main part must equal the source main part with only the
   edited text node replaced.
4. **Structure preserved**: identical counts for tables, rows, cells, drawings,
   `a:blip` images, field characters, field instructions and tracked
   insertions; all table texts, the field instruction and the revision text are
   still present.
5. **All non-main parts SHA-256 identical**, with the same entry order, and the
   main part hash changed.

It also verifies generator determinism and that the malformed sample is a
readable ZIP but fails import with `DocxError::InvalidPackage` without writing an
output file. The PNG test checks the signature, IHDR dimensions, 8-bit RGBA
depth and IEND marker.

### Manual acceptance scripts

`scripts/office/word-acceptance.ps1` and
`scripts/office/wps-acceptance.ps1` are standalone UTF-8-with-BOM PowerShell
scripts. Both take mandatory `-InputPath` and `-OutputPath`, open the input
read-only, report application version, text/count metrics and SHA-256 values,
save a new copy, and optionally check expected/forbidden text and minimum table,
inline-shape, field and revision counts. They never modify the input and refuse
to overwrite the output unless `-Force` is passed. The WPS script defaults to
the `KWPS.Application` ProgID and accepts `-ProgId`; it does not silently fall
back to Word.

## Compatibility

- The sample is transitional OOXML (Word 2007+ / WPS Writer compatible in
  principle): content types, package relationships, main document, styles,
  settings, font table and document properties are all declared consistently.
- The fidelity copy preserves every non-main part byte-for-byte before any
  Office application touches the file. Opening and re-saving in Word or WPS will
  rewrite the package; do not expect the Office-resaved copy to be byte-identical
  to the fidelity output.
- Word rendering, repair prompts and cross-application reopen are **not verified
  on this host**; WPS Writer reopen was verified on 2026-12-02 (see the rerun
  section at the end of this file).
- The malformed sample is a negative fixture only. Never use it for Office
  acceptance.

## Tests

Run on this host with the required linker shim:

```sh
export RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Result: formatting and Clippy clean; `cargo test --workspace` passed 42 tests
(13 library unit tests, 8 `docx.rs`, 1 `editor_docx.rs`, 17 `fidelity.rs`,
3 `office_samples.rs`), 0 failed, plus 0 doc-tests.

Both PowerShell scripts were checked with the PowerShell language parser
(`System.Management.Automation.Language.Parser`); they contain no syntax errors
and keep their UTF-8 BOM. The 2026-12-02 rerun at the end of this file is the
first successful execution of both scripts on this host; before it, the
`0xFFF40005` note described a script defect that also masked the absence of a
real Microsoft Word.

The Office samples can be exported for manual use without changing the test:

```powershell
$env:RUSTFLAGS = '-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'
$env:TIANGONG_OFFICE_SAMPLE_DIR = 'C:\office-acceptance'
cargo test -p tiangong-docx --test office_samples rich_sample -- --nocapture
```

The test writes and prints the SHA-256 of:

- `tiangong-office-rich-source.docx`
- `tiangong-office-rich-edited.docx`
- `tiangong-office-malformed.docx`

## Benchmarks

n/a. This change adds test-only sample generation, a test asset generator and
manual scripts. It does not alter import, edit or save hot paths, so no
performance comparison applies.

## Known limitations

> This machine has no Microsoft Word installed, and `Word.Application` is claimed
> by WPS, so `scripts/office/word-acceptance.ps1` cannot produce Word evidence
> here: its `progId`/`applicationPath` point at WPS. The earlier
> `COMException 0xFFF40005` note was a script defect plus the missing Word
> implementation, not an Office rejection of a valid document. Microsoft Word
> reopen is still **PENDING on another machine**.

The internal evidence above proves package structure, XML well-formedness,
re-import and part preservation, but it does not prove that Word or WPS accepts
the file. A machine with working Office COM automation (or a person using the
desktop UI) must still perform the steps below and record the result.

Other limitations:

- The sample is synthetic, not produced by Word. It deliberately exercises the
  structures the kernel preserves, but it is not a substitute for a corpus of
  real Word/WPS documents.
- Drawing, field and tracked-revision paragraphs are read-only and reported as
  warnings. The test edits only an ordinary paragraph.
- ZIP byte determinism is tied to the locked `zip` crate version and fixed
  inputs. A dependency upgrade may change compressed bytes even though the
  in-test determinism assertion still passes for that build.
- The inline PNG uses stored deflate blocks. It is valid but larger than a
  production image.
- The scripts depend on installed Office COM automation. They report the exact
  HRESULT instead of retrying or falling back to another application.

### Exact manual steps (run on a machine with working Word/WPS)

1. Produce the samples with the `TIANGONG_OFFICE_SAMPLE_DIR` command above, or
   copy the three generated `.docx` files from the build machine.
2. In Microsoft Word, manually open
   `tiangong-office-rich-source.docx` first. Confirm it opens without a repair
   or "unreadable content" dialog. This is the control file.
3. Run the Word script on the edited file:

   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\office\word-acceptance.ps1 `
     -InputPath C:\office-acceptance\tiangong-office-rich-edited.docx `
     -OutputPath C:\office-acceptance\word-resaved.docx `
     -ExpectedText '这里是已经修改后的正文。' `
     -ForbiddenText '需要修改' `
     -MinimumTables 1 -MinimumInlineShapes 1 -MinimumFields 1 -MinimumRevisions 1
   ```

4. Run the same check with WPS Writer:

   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\office\wps-acceptance.ps1 `
     -InputPath C:\office-acceptance\tiangong-office-rich-edited.docx `
     -OutputPath C:\office-acceptance\wps-resaved.docx `
     -ExpectedText '这里是已经修改后的正文。' `
     -ForbiddenText '需要修改' `
     -MinimumTables 1 -MinimumInlineShapes 1 -MinimumFields 1 -MinimumRevisions 1
   ```

   If WPS exposes a different automation ProgID, pass `-ProgId` explicitly and
   record the value. Do not use `Word.Application` unless it is known to be
   served by WPS.

   If the Chinese literals on the command line arrive as mojibake (Windows
   PowerShell 5.1 reads the file and console with a legacy code page), build
   the expected text from code points instead:

   ```powershell
   $expected = -join ([char]0x8FD9,[char]0x91CC,[char]0x662F,[char]0x5DF2,
     [char]0x7ECF,[char]0x4FEE,[char]0x6539,[char]0x540E,[char]0x7684,
     [char]0x6B63,[char]0x6587,[char]0x3002)
   $forbidden = -join ([char]0x9700,[char]0x8981,[char]0x4FEE,[char]0x6539)
   ```

   Then pass `-ExpectedText $expected -ForbiddenText $forbidden`. The
   2026-12-02 run below used this form.

5. Open `word-resaved.docx` in WPS and `wps-resaved.docx` in Word to check
   cross-application reopen.
6. Save the script JSON output and screenshots with the report/PR evidence.

### What to verify

- No repair prompt in either application for the source, edited or resaved file.
- The first paragraph uses the **Heading 1** style (visible in the style box or
  navigation pane).
- The ordinary paragraph reads `这里是已经修改后的正文。`; the bold red fragment
  `已经修改后` is still bold/red, and `需要修改` is absent.
- The 32x32 blue checkerboard PNG is visible and not a placeholder/red X.
- The 2x2 table has borders and the four cell texts from the sample.
- The page-number field displays a result (press `Ctrl+A`, `F9` to update fields
  if needed), and the tracked insertion is visible with **All Markup** enabled.
- The script reports `checksPassed: true`, tables/inline shapes/fields/revisions
  at least 1, and a non-empty output SHA-256.
- Record the application name/version and the exact JSON for each application.
  WPS Writer is already recorded below; Microsoft Word is still pending, so mark
  that half of the result as pending until it has been done on a host with real
  Word.

## Affected files

- `crates/tiangong-docx/Cargo.toml` - adds `roxmltree` as a dev-dependency for
  independent strict XML well-formedness checks.
- `Cargo.lock` - locks `roxmltree` 0.21.2.
- `crates/tiangong-docx/tests/support/office_samples.rs` - deterministic rich
  and malformed DOCX generators.
- `crates/tiangong-docx/tests/office_samples.rs` - new acceptance test for XML,
  re-import, text, structure, part hashes and optional sample export.
- `scripts/office/word-acceptance.ps1` - parameterized Word COM acceptance.
- `scripts/office/wps-acceptance.ps1` - parameterized WPS Writer COM
  acceptance.
- `docs/workflows/D-office-acceptance.md` - this report.

## 2026-12-02 本机验收重测（WPS 单侧通过，Word 仍待外部机器）

### 结论

本机现在可以完成 WPS 一侧的脚本化重开验收，**Microsoft Word 仍无法验证**：
本机没有安装 Microsoft Word，`Word.Application` 这个 ProgID 被 WPS Office
注册并接管。

证据（同一 COM 对象的 `Name` / `Path`）：

| ProgID | `Name` | `Path` |
| --- | --- | --- |
| `Word.Application` | `Microsoft Word` | `D:\Applications\Regarding Work and learning\WPS Office\12.1.0.29690\office6` |
| `KWPS.Application` | `Microsoft Word` | 同上（`12.1.0.29690\office6`） |

即两个 ProgID 都落到同一个 WPS 进程，`Name` 返回 `Microsoft Word`、
`Version` 返回 `12.0`，是 WPS 为兼容性伪装的返回值。因此
`word-acceptance.ps1` 的通过结果**不能**当作 Microsoft Word 的验收记录。
两个脚本现在都输出 `applicationPath`，把这一事实写进证据 JSON，避免误读。

### 之前 `0xFFF40005` 的真实原因

早先记录为“本机 COM 打开失败”，实际是本机没有任何 Word 实现可用；
WPS 侧的直接打开本身是成功的。这次同时发现并修复了脚本自身的缺陷：
`SaveAs2` 之后文档仍然开着，输出文件被独占锁定，脚本紧接着对输出做
SHA-256 就报 `cannot be read ... because it is being used by another process`。
修复方式是在保存成功后先 `Close(0)` 并释放文档对象，再计算输出哈希。

### 本次实测输出

样本由 `cargo test -p tiangong-docx --test office_samples rich_sample` 用
`TIANGONG_OFFICE_SAMPLE_DIR` 导出：`tiangong-office-rich-source.docx`、
`tiangong-office-rich-edited.docx`、`tiangong-office-malformed.docx`。
输入 `tiangong-office-rich-edited.docx` 的 SHA-256 为
`ff81912107e74bdf567f966262173bdc8044db12c61468f28113ad68c84c6d65`。

| 脚本 | `checksPassed` | tables | inlineShapes | fields | revisions | textLength | `textSha256` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `word-acceptance.ps1` | `true` | 1 | 1 | 1 | 1 | 96 | `0198bafc22d0cd7e73d5456b4c4548591cd8fcc5e0d26d1bf7de13e00ce4db5a` |
| `wps-acceptance.ps1` | `true` | 1 | 1 | 1 | 1 | 96 | `0198bafc22d0cd7e73d5456b4c4548591cd8fcc5e0d26d1bf7de13e00ce4db5a` |

两个脚本的 `ExpectedText`（`这里是已经修改后的正文。`）命中，
`ForbiddenText`（`需要修改`）缺失，样式、表格、图片、域和修订计数都保留。
WPS 重新保存后的输出哈希每次运行都不同（ZIP 时间戳与压缩差异），
因此**不**把输出哈希作为通过条件，只记录实际值。

### 仍然待办

- Microsoft Word 本机没有安装，Word 侧的验收仍需一台装有 Word 的机器，
  或人工在 Word 桌面端执行[上面的手工步骤](#exact-manual-steps-run-on-a-machine-with-working-wordwps)。
- 跨应用重开（Word 存、WPS 开；WPS 存、Word 开）只完成了 WPS 存 →
  WPS 开，另一半无法在本机执行。
- XLSX/PPTX 没有对应的验收脚本，本次未覆盖。
- 本机 PowerShell 使用 Windows PowerShell 5.1 的默认编码读取脚本内的中文
  参数时会乱码，实测用 `[char]0xNNNN` 拼接参数才稳定；这一点已写入下方
  运行说明，避免复现时把编码问题误判为文档问题。

