# T：quick-xml 0.37.5 → 0.41.0 升级

- Status: `done`（代码完成并通过门禁；`Cargo.lock` 解析为 `quick-xml 0.41.0`）
- Branch: `wf-dep-quickxml-041`
- Baseline: `052c257`（`integration/phase3-gh`，337 个测试通过）
- Scope: 三个 crate 的 `quick-xml` 声明、`Cargo.lock`、四个 crate的解析代码、六条新回归测试、相关文档。`zip` 未改动，MSRV 仍为 1.85。

## Problem

`docs/workflows/dependency-upgrade-assessment.md` §4.1 已在 `d85c94c` 上测绘过这次升级：15 处编译错误（10 处 `E0004`、5 处 `E0599`）加 9 处弃用警告。该测绘同时给出一个关键判断：**0.41 把实体引用从 `Text` 事件里拆了出去**，只补一个空分支会改变文本解码语义。本次升级就是把这条判断落到代码，并用测试钉死。

`Cargo.lock` 在本轮开始时解析为 `quick-xml 0.37.5`，命中 `RUSTSEC-2026-0194`（重复属性检查 O(N²)）与 `RUSTSEC-2026-0195`（`NsReader` 无界命名空间分配）。0.41.0 同时清除这两条，且 `rust-version = 1.79`，不抬高工作区的 1.85。

## 语义变化（本次真正的风险点）

quick-xml 0.41 起，`Text` 事件**不再包含 `&`**：`&amp;`、`&#65;`、`&#x42;` 都作为独立的 `Event::GeneralRef(BytesRef)` 发出，文本被切成 `[text][ref][text]`。由此产生两个必做动作：

1. 每个 `match` 必须处理 `Event::GeneralRef`。空处理会**静默丢字符**，这比编译错误更危险，因为测试若只断言"能导入"是查不出来的。
2. `BytesText::unescape()` 已移除，只剩 `decode()`（不解析实体）。所以 `decode()` 只能用于解析纯文本，实体必须交给新的 `decode_ref`。

## Cargo.toml 改动

`crates/tiangong-docx/Cargo.toml`、`crates/tiangong-pptx/Cargo.toml`、`crates/tiangong-xlsx/Cargo.toml` 的 `quick-xml = "0.37.2"` 改为 `"0.41.0"`；`Cargo.lock` 由 `cargo update -p quick-xml --precise 0.41.0` 生成（`0.37.5` → `0.41.0`，checksum `e660451e55124f798a69a5af3f49ccfbefbd41910eefd25caf2393e1f3473ec1`）。`zip` 保持 `2.6.1`，`roxmltree` 保持 `0.21.2`。

## 代码改动

`decode_text` 从 `text.unescape()` 换成 `text.decode()`，三个 crate 各一份，并在每个 crate 新增 `decode_ref`：

- `crates/tiangong-docx/src/docx.rs`：`fn decode_ref(reference: &BytesRef<'_>, part: &str) -> Result<String, DocxError>`，字符引用走 `resolve_char_ref()`，命名引用只接受 `quick_xml::escape::resolve_xml_entity` 的五个预定义实体，其余返回 `DocxError::InvalidXml { reason: "unrecognized entity `<name>`" }`。
- `crates/tiangong-docx/src/fidelity.rs`：同名 `decode_ref`（无 `part` 参数，固定 `PART`），由新增的 `on_ref` 接到 `push_text`。
- `crates/tiangong-pptx/src/xml.rs`：`pub(crate) fn decode_ref`，`parse_tree` 的文本分支新增 `Event::GeneralRef` 臂。
- `crates/tiangong-pptx/src/raw.rs`：新增 `Event::GeneralRef` 臂，调用 `super::xml::decode_ref`；注释说明**只存解析后的字符**，原始 `&...;` 拼写仍留在源字节里，所以保真写入仍能逐字节复制。
- `crates/tiangong-xlsx/src/xml.rs`：`pub(crate) fn decode_ref`；`shared_strings.rs` 的 `capture_text` 分支、`package.rs` 的两处严格校验、`worksheet.rs` 的新 `handle_ref` 都接上。
- `styles.rs` / `workbook.rs` 的忽略列表加入 `Event::GeneralRef(_)`：这两个解析器丢弃文本，实体同样不需要解析，但必须显式列出，否则非穷尽 match 直接编译失败。

属性 API：9 处 `Attribute::unescape_value()` 换成 `Attribute::normalized_value(quick_xml::XmlVersion::Implicit1_0)`。这不是换名——0.41 把属性值规范化按 XML 1.0 / 1.1 分开，`Implicit1_0` 与被替换方法的语义一致（无声明时按 1.0）。

## 解析预算未被绕过

升级没有放松任何预算，反而因为 `Text` 拆分更需要保留：

| 预算 | 位置 | 值 |
| --- | --- | --- |
| 属性数 | `crates/tiangong-docx/src/docx.rs:119`、`crates/tiangong-pptx/src/lib.rs:160`、`crates/tiangong-xlsx/src/lib.rs:170` | 1024 |
| 嵌套深度 | `crates/tiangong-docx/src/fidelity.rs:113`、`crates/tiangong-pptx/src/lib.rs:150`、`crates/tiangong-xlsx/src/lib.rs:162` | 256 |
| 元素数 | `crates/tiangong-pptx/src/lib.rs:152` | 1 000 000 |

这些检查点全部保留在原位（`docx.rs` 2745、`fidelity.rs` 2440、`raw.rs` 325/399/475、`xml.rs` 250/259/291、`xlsx/src/xml.rs` 189/208）。

## Tests

新增 6 条回归测试，覆盖"实体被拆成独立事件"这件事：

| 测试 | 文件 | 断言 |
| --- | --- | --- |
| `predefined_and_character_references_resolve_to_text` | `crates/tiangong-docx/tests/docx.rs` | `<w:t>a&amp;b&lt;c&gt;d&quot;e&apos;f</w:t>` 还原为 `a&b<c>d"e'f`；`&#65;&#x42;&#x43;` 还原为 `ABC` |
| `an_unknown_reference_is_still_rejected_after_the_split` | 同上 | `&unknown;` 仍报 `InvalidXml`，消息含 `unrecognized entity` |
| `entity_references_in_cell_text_resolve` | `crates/tiangong-xlsx/tests/xlsx.rs` | inlineStr 单元格 `a&amp;b&lt;c&gt;` → `a&b<c>`，`&#65;&#x42;` → `AB` |
| `an_unknown_reference_in_a_cell_is_rejected` | 同上 | 未声明实体报 `InvalidXml` |
| `entity_references_in_run_text_resolve` | `crates/tiangong-pptx/tests/pptx.rs` | 一个 run 的 `a&amp;b&lt;c&gt;` 仍是**单个** run，文本 `a&b<c>`；`&#65;&#x42;` → `AB` |
| `an_unknown_reference_in_a_run_is_rejected` | 同上 | 未声明实体报 `InvalidXml` |

保留既有实体测试：`crates/tiangong-docx/tests/security.rs`、`crates/tiangong-xlsx/tests/security.rs`、`crates/tiangong-pptx/tests/security.rs` 的 `doctype_and_entity_declarations_are_rejected` 与 `undeclared_entities_are_rejected_instead_of_expanded` 全部仍绿，说明 DOCTYPE/实体声明仍被拒绝、未声明实体仍未静默展开。

## Validation

窗口：Windows 本机，`rustc 1.99.0 (b940084d7 2026-09-28)` 作为 stable；MSRV 检查用 `1.85.0-x86_64-pc-windows-gnu`。

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 全量测试 | `cargo test --workspace --locked`（`RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`，`CARGO_TARGET_DIR=target/wt-qx041`） | **343 passed, 0 failed**（基线 337 + 新增 6） |
| 静态检查 | `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0 |
| 格式 | `cargo fmt --all -- --check` | exit 0 |
| MSRV | `cargo +1.85.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked` | exit 0（`Finished dev profile`） |
| 锁定版本 | `Cargo.lock` | `quick-xml 0.41.0`、`zip 2.6.1`、`roxmltree 0.21.2` |
| 依赖公告 | CI `advisories` job（运行 `46838132028`） | 只剩 `zip` 的 6 条；`RUSTSEC-2026-0194`/`-0195` 已消失 |

`cargo deny check advisories` 未在本机执行：本机没有 `cargo-deny`（`error: no such command: deny`）。CI 侧由新加的非阻塞 `advisories` job 补上，本分支上的实际结果是**只剩 6 条，全部属于 `zip 2.6.1`**（`RUSTSEC-2026-0367`、`-0368`、`-0369`、`-0429`、`-0545`、`-0548`）；`quick-xml` 的 `-0194`、`-0195` 已消失。证据：运行 `46838132028`（`check`、`msrv`、`licenses` 全绿，`advisories` 非阻塞绿）。把 advisories 设为必过仍取决于 `zip` 是否升级。

- Linux 与 `msrv` job 的实际结论以 `integration/phase3-gh` 上本提交的 CI 回执为准；本机只有 Windows 与 1.85 gnu 两条字节证据。
- `cargo +1.85.0`（不带 target 后缀）会解析到 host 命名的 `1.85.0-x86_64-pc-windows-msvc` 工具链，缺 `link.exe`，报 `linker link.exe not found`；必须写全 `1.85.0-x86_64-pc-windows-gnu`。这与 `docs/workflows/Q-ci.md` 记录的老问题一致。

## Benchmarks

n/a。`decode_text` 换 `decode()` 省掉了原先的实体扫描，`Event::GeneralRef` 分支只在文档真的含实体时才进入；两者都不改变热路径的复杂度，不重跑 `C-editor-perf-remeasured.md` 的基准。

## Known limitations

- **实体被拆分后文本槽的合并顺序**依赖调用方把 `Text` 与 `GeneralRef` 追加到同一个缓冲。三种格式都有这条测试，但只覆盖 `&amp;`/`&#65;` 这两类，没有为混合 CDATA 与实体的极端文档建用例。
- **未声明实体在宽容器里的处理不一致**：`styles.rs` / `workbook.rs` 丢弃文本时也丢弃 `GeneralRef`（不报错），与严格容器（`package.rs`、`docx.rs` 的 content-types / `.rels`）会报错的行为不同。这是既有设计（宽容容器不因边角内容失败），本次没有改变它。
- **`normalized_value` 的版本参数是硬编码 `Implicit1_0`**：本仓库的 OOXML 部件都不带 `<?xml version="1.1"?>`，因此等价；若将来要支持 XML 1.1，需要按 `Reader` 的声明传参。

## Affected files

- `Cargo.lock`、`crates/tiangong-docx/Cargo.toml`、`crates/tiangong-pptx/Cargo.toml`、`crates/tiangong-xlsx/Cargo.toml`
- `crates/tiangong-docx/src/docx.rs`、`crates/tiangong-docx/src/fidelity.rs`
- `crates/tiangong-pptx/src/xml.rs`、`crates/tiangong-pptx/src/raw.rs`
- `crates/tiangong-xlsx/src/xml.rs`、`package.rs`、`shared_strings.rs`、`styles.rs`、`workbook.rs`、`worksheet.rs`
- `crates/tiangong-docx/tests/docx.rs`、`crates/tiangong-xlsx/tests/xlsx.rs`、`crates/tiangong-pptx/tests/pptx.rs`
- `docs/architecture/compatibility-matrix.md`、`docs/workflows/Q-ci.md`、`docs/workflows/R-security.md`
