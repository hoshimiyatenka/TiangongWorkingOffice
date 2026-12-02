# 依赖升级评估：zip 9 与 quick-xml 0.41

- Status: 历史评估已完成；当前实施状态见[ZIP 9.0.5 迁移报告](zip-9-migration.md)。本文其余评估数字与结论对应当时记录的基线。
- Branch: `wf/dep-upgrade-assessment`
- Baseline: `d85c94c`（`integration/phase3-gh`，332 个测试通过）
- Scope: 只新增本文档。`Cargo.toml`、`Cargo.lock` 与所有 crate 源码/测试均未改动，最终提交后工作区仍解析为 `zip 2.6.1`、`quick-xml 0.37.5`。
- 前置记录: 见 [Q-ci.md](Q-ci.md) 与 [R-security.md](R-security.md)。Q 记录 8 条 RustSec 公告，R 做了可达性分析并给出“有网后如何评估”的后续步骤；本文档就是那次后续的实测结果。

## Problem

`Cargo.lock` 当前解析为 `zip 2.6.1` 与 `quick-xml 0.37.5`，两者命中 8 条 RustSec 公告（RUSTSEC-2026-0367/0368/0369/0429/0545/0548 与 0194/0195）。Q 与 R 只能离线阅读本机公告库，无法确认：升级到修复版本后，公开 API 到底改了什么、工作区要改多少处、是否需要抬高 MSRV、传递依赖图是否变化。本文档用真实试验回答这些问题，给出可执行的影响清单与建议，但**不在本次提交里执行升级**。

## 1. 公告清单与可达性

解析版本：`zip 2.6.1`、`quick-xml 0.37.5`（读取自本基线 `Cargo.lock`）。修复版本来自本机 RustSec 快照 `~/.cargo/advisory-dbs/advisory-db-3157b0e258782691/crates/{zip,quick-xml}/*.md`（各文件 `[versions].patched`）。

| 公告 | crate | 受影响版本 | 修复版本 | 代码路径 | 本仓库是否可达 | 证据 |
| --- | --- | --- | --- | --- | --- | --- |
| RUSTSEC-2026-0367 | zip | `< 9.0.0` | `>= 9.0.0` | extract 时保留 SUID/SGID 位 | **否** | 全仓库无 `.extract(`；`grep -rnE '\.extract\(' crates/*/src` 无结果 |
| RUSTSEC-2026-0368 | zip | `< 9.0.0` | `>= 9.0.0` | extract 时创建指向目标目录外的符号链接 | **否** | 同上；无 `symlink`/`is_symlink` 调用 |
| RUSTSEC-2026-0369 | zip | `< 9.0.0` | `>= 9.0.0` | 通过符号链接应用 Unix 权限 | **否** | 同上；无权限/符号链接 API |
| RUSTSEC-2026-0429 | zip | `< 9.0.0` | `>= 9.0.0` | extract 符号链接目标按声明大小无界分配 | **否** | 同上；只做内存读取，不落盘 |
| RUSTSEC-2026-0545 | zip | `< 9.0.0`（`< 0.6.0` 不受影响） | `>= 9.0.0` | AES/HMAC 认证码校验缺失 | **否** | `aes-crypto` 特性关闭：清单为 `default-features = false, features = ["deflate"]`（如 `crates/tiangong-docx/Cargo.toml:17`）；加密条目直接报错 |
| RUSTSEC-2026-0548 | zip | `< 9.0.5` | `>= 9.0.5` | `ZipStreamReader` 用本地文件头名字提取，可与中央目录不一致 | **否** | 无 `ZipStreamReader`/`read_zipfile_from_stream`；按中央目录名 `by_name`/`by_index_raw` 读入内存（`docx.rs:2154`、`xlsx/package.rs:109`、`pptx/package.rs:104`） |
| RUSTSEC-2026-0194 | quick-xml | `< 0.41.0` | `>= 0.41.0` | 重复属性检查 O(N²)（默认 `with_checks(true)`） | **部分**：确实开启重复检查，但有 1024 属性预算兜底 | 预算常量与截断：`docx.rs:119`+`docx.rs:2722-2727`、`fidelity.rs:2427-2434`；`xlsx/lib.rs:170`+`xlsx/xml.rs:60,93,161`；`pptx/lib.rs:160`+`pptx/raw.rs:466-473`、`pptx/xml.rs:275` |
| RUSTSEC-2026-0195 | quick-xml | `< 0.41.0` | `>= 0.41.0` | `NsReader` 无界命名空间分配 | **否** | 全仓库无 `NsReader`；三 crate 均用普通 `Reader`（`fidelity.rs:548`、`xlsx/worksheet.rs`、`pptx/xml.rs:135`、`pptx/raw.rs:312`） |

结论：6 条 zip 公告全部位于 extract/AES/符号链接/流式提取路径，本仓库只用“中央目录名 → 内存缓冲”的只读/回写方式，均不可达；quick-xml 的 0195 不可达，0194 已被 R 的属性预算实质缓解（但仍是 mitigation，不是 fix）。

## 2. 目标版本与判定依据

| crate | 当前 | 最新 | 最小修复版 | 判定方式 | 来源 |
| --- | --- | --- | --- | --- | --- |
| zip | 2.6.1 | **9.9.0** | **9.0.5** | `cargo info zip` 得 latest 9.9.0；公告库 `patched` 取并集，0548 要求 `>= 9.0.5`，其余 `>= 9.0.0` | crates.io / docs.rs：<https://crates.io/crates/zip>、<https://docs.rs/zip>；0548 见 <https://github.com/zip-rs/zip2/security/advisories/GHSA-m665-v7pm-7grj> |
| quick-xml | 0.37.5 | **0.42.0** | **0.41.0** | `cargo info quick-xml` 得 latest 0.42.0；0194/0195 均 `patched >= 0.41.0` | crates.io / docs.rs：<https://crates.io/crates/quick-xml>、<https://docs.rs/quick-xml>；0194 见 <https://github.com/tafia/quick-xml/issues/969>，0195 见 <https://github.com/tafia/quick-xml/issues/970> |

`cargo info` 同时读取到各版本的 MSRV（`rust-version`），这是本次评估的关键约束，因为工作区声明 `rust-version = "1.85"`（根 `Cargo.toml`）：

| 版本 | rust-version | 相对工作区 1.85 |
| --- | --- | --- |
| zip 9.0.0 / 9.0.5 | 1.88 | **必须抬高 MSRV** |
| zip 9.9.0 | 1.89 | 必须抬高 MSRV |
| quick-xml 0.41.0 | 1.79 | 兼容，无需改动 |
| quick-xml 0.42.0 | 1.86 | 需抬高 MSRV |

由此得出两个重要结论：

1. **quick-xml 的安全修复可在不抬高 MSRV 的前提下完成**（目标 `0.41.x`）；而 `0.42.0` 会把 MSRV 抬到 1.86，且在 0.41 的基础上引入更多破坏（见 §4），因此评估目标是 `0.41.0` 而非 latest。
2. **zip 的任何修复版本（≥ 9.0.0）都把 MSRV 抬到至少 1.88**。本机工具链是 1.99，所以能编译；但工作区声明的 `rust-version = "1.85"` 会被违反，必须在升级时同步修改，并复测 1.88 工具链（CI 当前只跟 stable，不校验 1.85）。

## 3. 是否 semver 破坏

- zip `2.6.1 → 9.0.5`：跨 2 个大版本（2→9），是**破坏性**变更。
- quick-xml `0.37.5 → 0.41.0`：`0.x` 版本按约定 minor 即破坏，**破坏性**变更。

两者都远不是“改个行号”的补丁升级，§4 的实测也证实了这一点。

## 4. 试验结果（实际执行的命令）

所有试验都在本工作树内临时修改 `crates/*/Cargo.toml` 的声明版本并 `cargo update --precise`，随后跑 `cargo check --workspace --all-targets`。环境：Windows 11，`x86_64-pc-windows-gnu`，rustc/cargo 1.99.0。

> 说明：任务假设“`cargo check` 不链接、无需垫片”，但 `--all-targets` 会编译 `tempfile` 的 `getrandom` 构建脚本，构建脚本需要链接，第一次 `cargo check` 直接以 `lld: unable to find library -lgcc` 失败。因此**所有 check 都导出了** `RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`。

更新命令（逐一、再合并）：

```
cargo update -p quick-xml --precise 0.41.0
cargo update -p zip --precise 9.0.5
cargo update -p quick-xml --precise 0.42.0      # latest 组合对照
cargo update -p zip --precise 9.9.0             # latest 组合对照
```

（`cargo update --precise` 首次可能先解析到 latest，再执行一次才精确降/升到目标；lock 已用 `grep` 复核。）

### 4.1 quick-xml 0.41.0 单独

`cargo check` 结果：**15 处错误**（docx 5、pptx 3、xlsx 7），另有 `Attribute::unescape_value` 弃用警告。

| 错误码 | 数量 | 变化 | 位置（file:line） |
| --- | --- | --- | --- |
| E0004 非穷尽 match，缺 `Event::GeneralRef(_)` | 10 | 0.41 新增 `Event::GeneralRef(BytesRef)`，实体引用不再混在文本里 | `docx.rs:2007,2229`、`fidelity.rs:1340`；`pptx/xml.rs:142`；`xlsx/package.rs:240,395`、`shared_strings.rs:59`、`styles.rs:49`、`workbook.rs:43`、`worksheet.rs:106` |
| E0599 `BytesText::unescape` 已移除 | 5 | 0.41 删除该方法；文本解码/实体处理改为 `decode()` + 显式处理 `GeneralRef`（`quick_xml::escape::unescape` 仍在） | `docx.rs:2765`、`fidelity.rs:1691`；`pptx/raw.rs:352`、`pptx/xml.rs:323`；`xlsx/xml.rs:117` |
| 警告 `Attribute::unescape_value` 弃用 | — | 建议改用 `normalized_value()` | 文档/pptx/xlsx 读取属性的各处 |

### 4.2 zip 9.0.5 单独

`cargo check` 结果：**39 处错误**（docx 8、pptx 17、xlsx 14）。核心变化是文件名从 `&str` 变为 `Result`：

- `ZipFile::name()` 由 `&str` 改为 `ZipResult<Cow<'_, str>>`（zip 9.0.5 `src/read/zipfile.rs:83`）。
- `ZipArchive::file_names()` 由 `Iterator<Item=&str>` 改为 `impl Iterator<Item = ZipResult<Cow<'_, str>>>`（`src/read/zip_archive.rs:468`）。
- `ZipWriter::start_file<S: ToString, …>`（`src/write.rs:973`）：把上面拿到的 `Result` 直接传入即不满足 `ToString`。

| 错误码 | 数量 | 变化 |
| --- | --- | --- |
| E0277 | 16 | `Result<Cow<str>, ZipError>` 不实现 `ToString`/`Display`；`ZipError: Ord`/`Borrow` 不满足（用于 `BTreeMap::get`、`BTreeSet::collect`） |
| E0308 | 7 | `name()` 结果（`Result`）直接当 `String`/`&str` 用 |
| E0599 | 15 | `Result` 上调用 `as_str`/`is_empty`/`to_ascii_lowercase`/`collect` 等 |
| E0631 | 4 | `file_names().map(str::to_owned)` 签名不匹配（item 变为 `Result`） |
| E0369 | 1 | `==` 比较 `Result` 与 `&str` |

未产生错误的 API：`SimpleFileOptions`/`CompressionMethod`、`raw_copy_file`、`by_index_raw`、`by_name`、`comment()`/`set_raw_comment`、`finish`、`ZipArchive::new` 签名均未变；这些读写路径无需改动。

### 4.3 组合试验：推荐目标（zip 9.0.5 + quick-xml 0.41.0）

两个 crates 的错误**互相独立、可相加**：docx 8+5=13、pptx 17+3=20、xlsx 14+7=21，合计 **54 处唯一错误位置**（每个 lib 与其 test 目标共用同一源码，故按位置去重）。错误码分布：E0004 10、E0277 16、E0308 7、E0369 1、E0599 16、E0631 4。

按文件统计唯一错误位置：

| 文件 | 处数 |
| --- | --- |
| `crates/tiangong-docx/src/docx.rs` | 11 |
| `crates/tiangong-docx/src/fidelity.rs` | 2 |
| `crates/tiangong-pptx/src/editor.rs` | 11 |
| `crates/tiangong-pptx/src/import.rs` | 4 |
| `crates/tiangong-pptx/src/package.rs` | 2 |
| `crates/tiangong-pptx/src/raw.rs` | 1 |
| `crates/tiangong-pptx/src/xml.rs` | 2 |
| `crates/tiangong-xlsx/src/edit.rs` | 2 |
| `crates/tiangong-xlsx/src/import.rs` | 4 |
| `crates/tiangong-xlsx/src/package.rs` | 4 |
| `crates/tiangong-xlsx/src/save.rs` | 6 |
| `crates/tiangong-xlsx/src/shared_strings.rs` | 1 |
| `crates/tiangong-xlsx/src/styles.rs` | 1 |
| `crates/tiangong-xlsx/src/workbook.rs` | 1 |
| `crates/tiangong-xlsx/src/worksheet.rs` | 1 |
| `crates/tiangong-xlsx/src/xml.rs` | 1 |

### 4.4 对照：latest（zip 9.9.0 + quick-xml 0.42.0）

错误面更大：docx 27、pptx 25、xlsx 33（lib 计数）。除 §4.1/§4.2 之外，0.42.0 还引入：

- `BytesCData::iter()` 被移除（`docx.rs:2322,2450`、`xlsx/package.rs:278,414`）→ E0599；
- `BytesCData::decode()` 被移除（`fidelity.rs:1696`）→ E0599；
- `QName::as_ref()` / `AttributeKey::as_ref()` 返回 `&str`（而非 `&[u8]`），导致大量 `std::str::from_utf8(x.as_ref())` 变成 E0308（如 `fidelity.rs:556,585,612`、`pptx/xml.rs:264,290,336`、`xlsx/xml.rs:67,100,127`）。

因此从影响面看，quick-xml 应锁定 **0.41.x**；latest `0.42.0` 既抬高 MSRV 又增加迁移量，不建议作为首个目标。

## 5. 适配方案

### zip（目标 9.0.5）

1. 所有 `file.name()` 调用点（`docx.rs:944,1005,1016,2104-2133`；`pptx/package.rs:63,74`、`import.rs:955,1001-1007`、`editor.rs:1065,1068`；`xlsx/package.rs:68,79`、`import.rs:601-624`、`edit.rs:549`）用 `?`/`match` 解包 `Result<Cow<str>>`，失败映射到既有 `InvalidZip`/`InvalidPackage`，不新增错误变体。
2. `file_names()` 的 3 个收集点（`docx.rs:2102`、`pptx/editor.rs:219`、`xlsx/edit.rs:549`）改为 `collect::<Result<Vec<_>,_>>()?` 或逐项解包。
3. `start_file` 的三个调用点（`docx.rs:959`、`xlsx/save.rs:520`、`pptx/editor.rs:1081`）先得到 `Cow<str>` 再传入（`ToString` 已满足，无需改 API）。
4. `SimpleFileOptions`/`raw_copy_file`/`comment`/`by_name`/`by_index_raw` 不改。
5. 传递依赖图变化：DEFLATE 后端由 `miniz_oxide` 换成 `zlib-rs`；新增 `typed-path`（MIT OR Apache-2.0）、`zlib-rs`（Zlib）、`nix 0.31.4`（MIT，unix-only）、`cfg_aliases`（MIT）；移除 `miniz_oxide`/`adler2`/`arbitrary`/`derive_arbitrary`/`crossbeam-utils`。上述许可均在现有 `deny.toml` 允许列表内，但升级后必须重跑 `cargo deny check licenses bans advisories`。
6. MSRV：根 `Cargo.toml` 的 `rust-version` 必须 `1.85 → >= 1.88`（选 9.9.0 则 `>= 1.89`），并补一次 1.88 工具链构建验证。

### quick-xml（目标 0.41.0）

1. 在 10 处 `match` 增加 `Event::GeneralRef(_)` 分支：需要把 `&entity;` 与相邻 `Text` 拼接后再解码，否则会静默丢失实体内容（影响 DOCX/XLSX/PPTX 文本保真）。
2. 5 处 `BytesText::unescape()` 改为 `decode()`（或 reader 的 XML 内容解码）并对 `GeneralRef` 走 `quick_xml::escape::unescape`。
3. 把 `Attribute::unescape_value()` 换成 `normalized_value()`，消除弃用警告。
4. 无需改 `Reader`/`buffer_position`/`read_event(_into)`/`Writer` 等其余用法。

### 实施顺序（建议）

1. **先 quick-xml 0.41.0**：15 处、不抬高 MSRV、语义变化集中且可用测试兜底（R 的 49 个安全测试 + 各格式样本测试）。
2. **再 zip 9.0.5**：39 处、机械改动为主（`Result` 解包），但需同步抬高 MSRV 与复核 `deny.toml`/传递依赖。
3. 每个 crate 一个独立提交，逐步跑 `fmt → clippy → test → doc →（可选）bench --no-run`，并重跑 docx/xlsx/pptx 的 `tests/security.rs`。

### 风险

- **中高（zip）**：错误位置多（39），且引入 MSRV 与压缩后端变化；但改动机械、可被现有测试充分覆盖。
- **中（quick-xml）**：错误少（15），但 `GeneralRef` 是新事件模型，**若只加空分支会改变文本解码语义**，需专门用例覆盖实体（`&amp;` 等）保真。
- 两者都未触及公开错误类型与 `limits` 数值，R 的验收口径（cap 与错误变体）可原样复用。

## 6. 结论与建议

**建议：分两步、稍后升级，不在本批次执行。** 先做 `quick-xml 0.37.5 → 0.41.0`（低 MSRV 风险，收益是真正修掉 0194，并可去掉属性预算这一 mitigation），再做 `zip 2.6.1 → 9.0.5`（需同时抬高 MSRV 到 1.88 并复核许可/后端）。

权衡：6 条 zip 公告在本仓库均不可达、quick-xml 0195 不可达、0194 已被属性预算缓解，**当前的确定性风险很低**；立即全量升级的主要成本是 zip 的 MSRV 例外与 54 处适配。若近期没有“通过 `cargo deny check advisories` 门禁”或“对外承诺 MSRV 1.85 不变”的需求，按上表顺序在独立工作流中完成更稳妥。

## 7. 兼容性

| 维度 | 现状（本文提交后） | 升级后（若采纳） |
| --- | --- | --- |
| 解析版本 | `zip 2.6.1`、`quick-xml 0.37.5` | `zip 9.0.5`、`quick-xml 0.41.0` |
| 公开错误类型 | 不变 | 不变（zip 解包错误映射到现有变体） |
| 文件格式/写回 | 不变 | 不变（`raw_copy_file` 保真路径未变；DEFLATE 输出由后端决定，可能字节不同但可读） |
| MSRV | 1.85 | ≥ 1.88（zip 约束） |
| `deny.toml` | 允许 MIT/Apache-2.0/Zlib 等 | 新依赖落在允许列表内，需重跑确认 |

**明确声明：本次提交只新增本文档，工作区仍停留在 `zip 2.6.1` 与 `quick-xml 0.37.5`；`Cargo.toml`、`Cargo.lock` 与所有源码均未改动。**

## 8. 影响文件

- 新增：`docs/workflows/dependency-upgrade-assessment.md`（本文档）。
- 修改/删除：无。试验期间的 `Cargo.toml`/`Cargo.lock` 改动已用 `git checkout --` 全部还原（见 §9）。

## 9. 验证（实际执行的命令与结果）

```
# 基线确认
git log --oneline -1                        # d85c94c
git reset --hard d85c94c && git checkout -b wf/dep-upgrade-assessment

# 版本/公告取证
cargo info zip                              # latest 9.9.0
cargo info zip@9.0.5                        # rust-version 1.88
cargo info quick-xml                        # latest 0.42.0
cargo info quick-xml@0.41.0                 # rust-version 1.79
cat ~/.cargo/advisory-dbs/.../crates/zip/*.md   # patched 版本

# 试验（逐 crate、再组合；均带 RUSTFLAGS 垫片）
cargo update -p quick-xml --precise 0.41.0 && cargo check --workspace --all-targets
cargo update -p zip --precise 9.0.5        && cargo check --workspace --all-targets
cargo update -p quick-xml --precise 0.42.0 && cargo update -p zip --precise 9.9.0 \
  && cargo check --workspace --all-targets
# 结果：15 / 39 / 54（推荐目标）/ 85（latest）处错误，详见 §4

# 还原实验
git checkout -- Cargo.toml Cargo.lock crates/*/Cargo.toml
grep -A1 'name = "zip"' Cargo.lock          # 2.6.1
grep -A1 'name = "quick-xml"' Cargo.lock    # 0.37.5

# 基线门禁（带垫片；doc 另需 RUSTDOCFLAGS）
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps
```

（门禁的确切通过数在提交前以实际输出为准；本文件只记录可复核的命令。）
