# T2 — quick-xml 0.41.0 → 0.42.0 升级（为接入 IronCalc）

- Status: `done`（代码完成，本地门禁全绿；尚未推送）
- Branch: `phase1-p0-offline`
- Baseline: `7c885aa`
- Scope: 三个 crate 的 `quick-xml` 声明、XML 辅助函数、`Cargo.lock`；IronCalc 许可审查结论。

## Problem

A3 的公式引擎候选是 `ironcalc 0.9.1`，它硬性要求 `quick-xml ^0.42`（`ironcalc-0.9.1/Cargo.toml:112-113`）。工作区三个 crate 之前锁定 `quick-xml = "0.41.0"`，`cargo update -p quick-xml --precise 0.42.0` 直接失败：

```
error: failed to select a version for the requirement `quick-xml = "^0.41.0"`
required by package `tiangong-docx v0.1.0`
candidate versions found which didn't match: 0.42.0
```

因此接入公式引擎的前置条件是先把工作区推到 0.42。0.42 的 `rust-version = 1.86`，**不抬高**工作区已定的 1.88，所以这次升级不牵动 MSRV、CI 工具链或 `deny.toml` 的版本假设。

## Approach

### 1. 破坏面的真实形态

在 `7c885aa` 上把三个 `Cargo.toml` 改成 `"0.42.0"` 再 `cargo check --workspace --all-targets --locked`，得到 **48 个 error 块 / 52 个唯一位置**，分五类：

| 错误 | 数量 | 根因 |
| --- | --- | --- |
| `E0308` 期望 `&[u8]` 得到 `&str` | 34 | 0.42 起 `BytesStart`/`QName`/`BytesText`/`BytesCData`/`BytesRef` 都实现 `AsRef<str>`（内部存的是 `Cow<str>`），不再有 `&[u8]` 视图 |
| `E0599` 无 `decode()` | 11 | `decode()` 被移除：内容在解析阶段就已是 `&str`，只剩 EOL 规范化 |
| `E0599` 无 `iter()` | 5 | `BytesCData::iter()` 移除，`CData` 也不再是字节切片 |
| `E0277` `str` 不能和 `[u8]` 比较 | 2 | 属性名侧同上 |
| — | — | 合计 52 |

与 0.41 的 15 处相比，这次是**纯类型面迁移**，语义面（`GeneralRef` 拆分、实体解析）在 0.41 那轮已经做完，0.42 没有再加新的语义陷阱。这个判断是本次能够机械迁移的依据。

### 2. 迁移规则

六个替换，全部保持原有安全属性（不接受未声明实体、保留解析预算）：

1. `std::str::from_utf8(x.as_ref())` → 直接 `x.as_ref()`。原来的 UTF-8 校验在 0.42 里由 `&str` 类型本身保证，错误分支随之消失（不是放宽校验）。
2. `text.decode()` → `text.xml10_content()`。两者语义对齐：0.41 的 `decode_cow` 只解码不做 EOL 规范化，而 0.42 的读取路径已经按 XML 1.0 做了 EOL 规范化（`reader/state.rs` 的 `emit_text` 只做 `wrap`）。`xml10_content()` 保留同一条规范化路径，不额外改写内容。
3. `cdata.decode()` / `std::str::from_utf8(cdata.as_ref())` → `cdata.xml10_content()`。
4. `cdata.iter().all(u8::is_ascii_whitespace)` → `cdata.as_ref().bytes().all(|byte| byte.is_ascii_whitespace())`。判定的是"这个 CDATA 是否全空白"，语义不变。
5. `reference.decode()` → `reference.as_ref()`，再交给 `quick_xml::escape::resolve_xml_entity`。命名实体白名单仍是那五个预定义实体，其余仍报 `InvalidXml { reason: "unrecognized entity `<name>`" }`。
6. 属性 API 的 `name: &[u8]` 参数改成 `name: &str`，`b"Id"` 字面量改 `"Id"`。`normalized_value(XmlVersion::Implicit1_0)` 保持不变——0.41 那轮已经把 `unescape_value()` 换掉了，0.42 没有回退。

**未改的部分**：`MAX_XML_ATTRIBUTES = 1024` 属性预算、`MAX_XML_DEPTH = 256` 深度上限、`MAX_XML_ELEMENTS = 1_000_000` 元素上限全部原样保留，`with_checks(true)` 也没有关掉。`RUSTSEC-2026-0194` 的 O(N²) 路径因此仍被预算截断，不只是靠版本修复。

### 3. IronCalc 许可审查（原本的阻塞项）

之前的判断是"依赖图新增 `BSL-1.0`（`ryu`），`deny.toml` 需要补 BSL-1.0"。实测推翻了这条，也正好符合"不能只把 BSL 加进 allowlist 就算完成"的要求。

对 `.agents/probe-a3-integration`（依赖 `tiangong-xlsx` + `ironcalc 0.9.1`）跑 `cargo metadata` 再逐包判定，**102 个 package**、89 个依赖的许可分布：

| 许可表达式 | 数量 | 现有 `deny.toml` allowlist 是否已覆盖 |
| --- | --- | --- |
| `MIT OR Apache-2.0` | 67 | 是（两条分支都在） |
| `MIT` | 13 | 是 |
| `Apache-2.0 OR MIT` | 6 | 是 |
| `Unlicense OR MIT` / `Unlicense/MIT` | 4 | 是（`Unlicense` 已在） |
| `Apache-2.0` | 2 | 是 |
| `AGPL-3.0-only` | 2 | 是（本项目自身） |
| `0BSD OR MIT OR Apache-2.0` | 1 | 是（MIT 分支） |
| `Zlib OR Apache-2.0 OR MIT` | 1 | 是 |
| `MIT OR Zlib OR Apache-2.0` | 1 | 是 |
| `CC0-1.0 OR MIT-0 OR Apache-2.0` | 1 | 是（Apache 分支） |
| `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | 1 | 是（MIT/Apache 分支，`r-efi`） |
| `Apache-2.0 OR BSL-1.0` | 1 | **是**（`ryu 1.0.23`，Apache 分支） |
| `(MIT OR Apache-2.0) AND Unicode-3.0` | 1 | 是（两半都在） |
| `Zlib` | 1 | 是 |

结论：**`BSL-1.0` 不需要加进 `deny.toml`**。`ryu` 是 `Apache-2.0 OR BSL-1.0` 双许可，cargo-deny 和分发法律面都可以只走 Apache-2.0 分支；把 BSL 加进 allowlist 反而扩大了许可面，属于本次明确避免的"只加白名单就算完成"。

用 `cargo deny check licenses` 直接验证（沿用工作区 `deny.toml`，未改动）：`licenses ok`，只有两条无害的 `warning[license-not-encountered]`（`deny.toml:32` 的 `Apache-2.0 WITH LLVM-exception`、`deny.toml:33` 的 `Unicode-3.0`，allowlist 里有但当前图未用到）。

**同时发现**：probe 的依赖图里 `quick-xml` 会同时出现 0.41.0（来自 `tiangong-xlsx`）和 0.42.0（来自 `ironcalc`），`zip` 出现 2.6.1 与 9.9.0。这不是工作区的状态（工作区升级后只剩 0.42.0 和 9.0.5），但说明**接线时必须让工作区先升到 0.42**，否则进程里会同时存在两个 XML 解析栈，`deny.toml` 的 `multiple-versions = "warn"` 也会报。本次升级把这个隐患消掉了。

## Compatibility

| 项目 | 变化 |
| --- | --- |
| `quick-xml` 锁定版本 | `0.41.0` → `0.42.0`（checksum `41b1177fdf999d2321d3fb46ff47159d9c1fb9ad66a4879f8c50a0b504615e9b`） |
| `quick-xml` MSRV | 1.86，低于工作区 1.88，无影响 |
| 工作区 MSRV | 不变（1.88） |
| 三 crate 公开 API | 无变化：改动的都是 `pub(crate)` 辅助函数或私有函数签名 |
| XML 实体行为 | 不变：五个预定义实体照旧解析，其余仍拒绝 |
| 解析预算 | 不变：1024 属性 / 256 深度 / 1 000 000 元素 |
| `zip` | 不变（9.0.5），未被本提交触碰 |

## Tests

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 工作区测试 | `cargo test --workspace --locked` | **343 passed, 0 failed**（与 0.41 基线一致，无回归） |
| 实体引用回归（docx） | `cargo test --workspace --locked -- entity` | `predefined_and_character_references_resolve_to_text`、`an_unknown_reference_is_still_rejected_after_the_split` 通过 |
| 实体引用回归（xlsx） | 同上 | `entity_references_in_cell_text_resolve`、`an_unknown_reference_in_a_cell_is_rejected` 通过 |
| 实体引用回归（pptx） | 同上 | `entity_references_in_run_text_resolve` 通过 |
| Clippy | `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0 |
| 格式 | `cargo fmt --all -- --check` | exit 0 |
| MSRV 编译 | `cargo +1.88.0-x86_64-pc-windows-gnu test --workspace --locked --no-run` | exit 0 |
| 许可与 bans | `cargo deny check licenses bans` | `bans ok, licenses ok` |
| 公告库 | `cargo deny check advisories` | `advisories ok`（本机 RustSec 数据库已可用） |
| IronCalc 真实文件集成 | `.agents/probe-a3-integration` | 用 WPS 自产 `wps-authored.xlsx` 加载：18 个单元格、5 条公式、**0 处不一致** |

## Benchmarks

n/a。这次是类型面迁移，不改解析路径的结构；解析复杂度与预算截断点都未动。性能数字沿用 [C-editor-perf-remeasured.md](C-editor-perf-remeasured.md)。

## Known limitations

- IronCalc 的单元格坐标是 **1-based**（`get_formatted_cell_value(sheet, row: i32, column: i32)`），而 `tiangong-xlsx` 的 `CellAddress::row()/column()` 是 **0-based**。写入接线时这个 +1 必须显式处理，第一次探针就是因为漏了它而错位。
- IronCalc 的循环引用返回 `#CIRC!`（Excel 显示 0 并弹循环警告），必须映射为"未计算"，不能当作可写缓存的错误值——见 [phase1-p0-decisions.md](phase1-p0-decisions.md) §2.2。
- `ironcalc 0.9.1` 会拉入 `statrs 0.19.1`、`chrono-tz 0.10.4`、`bitcode 0.6.9`、`regex 1.13.2`，release 构建体积与时间尚未测量。P1 接线前需要补一次 release 构建计时。
- 本次升级尚未推送远端，也就还没有 Linux 与 MSRV CI 的回执；本地只有 Windows GNU 工具链的结果。

## Affected files

- `crates/tiangong-docx/Cargo.toml`、`crates/tiangong-pptx/Cargo.toml`、`crates/tiangong-xlsx/Cargo.toml`：`quick-xml` 声明改 `"0.42.0"`。
- `Cargo.lock`：`quick-xml` 0.41.0 → 0.42.0。
- `crates/tiangong-docx/src/docx.rs`：`local_name_in`/`local_name` 收 `&str`；属性辅助函数收 `&str`；`decode_text` 用 `xml10_content`；`decode_ref` 用 `as_ref()`；CDATA 空白检查改 `bytes()`。
- `crates/tiangong-docx/src/fidelity.rs`：四处名称/属性读取去掉 `from_utf8`；`on_text`/`on_cdata` 用 `xml10_content`；`decode_ref` 用 `as_ref()`。
- `crates/tiangong-pptx/src/raw.rs`：`Text`/`CData` 解码；元素名读取。
- `crates/tiangong-pptx/src/xml.rs`：`Node::from_element` 名称与属性；`decode_text`/`decode_ref`/`decode_cdata`。
- `crates/tiangong-xlsx/src/xml.rs`：`split_qualified_name`/`local_name` 收 `&str`；`optional_attribute`/`required_attribute` 收 `&str`；`decode_text`/`decode_ref`/`decode_cdata`。
- `crates/tiangong-xlsx/src/package.rs`、`workbook.rs`、`worksheet.rs`、`styles.rs`、`shared_strings.rs`：调用点改 `&str` 与字符串字面量；CDATA 空白检查；告警文案不再 `from_utf8_lossy`。
- `docs/workflows/T2-quickxml-042.md`（本文件）。
- `docs/workflows/phase1-p0-decisions.md` §2.3：许可结论改为"已审查、无需改动 allowlist"。
- `docs/architecture/compatibility-matrix.md`、`docs/README.md`：依赖版本与状态行。
