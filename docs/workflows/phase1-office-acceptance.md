# Phase 1 Office 验收样本库（A5）

- Status: partial —— 样本库与自动检查已落地；每格式 3 份真实 WPS 样本、微软 Office 样本仍未取得
- Branch: `phase1-p0-offline`
- Baseline: `9d734d8`
- Scope: `tests/office-fixtures/**`、`crates/tiangong-session/tests/office_fixtures.rs`、`crates/tiangong-session/Cargo.toml`（仅 dev-dependencies）。不改任何生产解析器。

## Problem

A5 之前，Office 样本散落在工作区之外（`.agents/handoff/a5-samples`，不被版本控制），没有任何注册表记录它们是哪来的、覆盖了什么、字节是否变过。`crates/tiangong-docx/tests/office_samples.rs` 会现场生成合成包并验证保真写回，但那是"我们生成的包"，不能证明第三方应用写出的包也能打开、编辑和保存。

发布计划要求"每格式至少 3 份经许可的真实样本，覆盖 WPS 与 Microsoft Office"，并要求"拿不到真实 Office 文件时先标记缺口，不造成功证据"。因此本轮要做的是**登记与自动校验**，不是补足样本数量：把现有字节固定下来，让每一次改动、丢失和损坏都能在 CI 里失败，并把缺什么写清楚。

## Approach

### 目录与登记表

```
tests/office-fixtures/
  manifest.tsv        # 一行一个包：路径、格式、来源、SHA-256、说明
  README.md           # 来源与缺口（给人看）
  docx/
    tiangong-rich-source.docx
    wps-resaved.docx
```

`manifest.tsv` 用制表符分隔而不是 TOML/JSON：测试要在不引入 `toml`/`serde` 的前提下解析它，五行字段的 TSV 手写解析十行就够，且 diff 可读。`#` 开头为注释，空行忽略。

### 六条自动检查

`crates/tiangong-session/tests/office_fixtures.rs`：

| 检查 | 失败条件 |
| --- | --- |
| `every_registered_fixture_exists_and_matches_its_hash` | 文件缺失，或 SHA-256 与登记值不符 |
| `a_package_dropped_into_the_directory_must_be_registered` | 目录里出现未登记的 `.docx/.xlsx/.pptx` |
| `every_registered_fixture_is_a_well_formed_package` | 缺 `[Content_Types].xml`/`_rels/.rels`/主文档部件；任一 `.xml`/`.rels` 部件不是 UTF-8 或不是良构 XML |
| `the_detected_format_matches_the_registry` | `Session` 判定的格式与登记表不符 |
| `saving_a_fixture_unchanged_reopens_with_the_same_text` | 原样另存后重开，文本变了或格式变了 |
| `a_word_fixture_survives_an_edit_and_save_round_trip` | 在首段末尾插入标记→提交→另存→重开，标记丢失或其它文本被改动 |

XML 良构性用 `roxmltree` 独立校验，不复用被测导入器：让被测代码为自己的输入背书没有意义。

### 哈希是锁定，不是便利

登记表里的 SHA-256 只允许在"换了一个确实不同的样本"时更新，且必须同时在 `tests/office-fixtures/README.md` 记录来源与差异（WPS 重写了哪些部件）。把摘要改成新文件的哈希来让测试变绿，等于抹掉"这个文件变过"这条信息。测试失败信息里直接写了这句规则。

### 来源

| 文件 | 来源 | 内容 |
| --- | --- | --- |
| `docx/tiangong-rich-source.docx` | `crates/tiangong-docx/tests/office_samples.rs` 的 `rich_docx()`，用 `TIANGONG_OFFICE_SAMPLE_DIR` 导出 | 标题、跨多个文本节点的正文、2×2 表格（居中加粗）、内联 PNG、页码字段、修订插入、尾段 |
| `docx/wps-resaved.docx` | 2026-12-02 在有 WPS 的机器上，用 `KWPS.Application` 只读打开上一份包并另存 | 同一正文被 WPS 重写：替换了 styles/theme，新增 endnotes/footnotes/people 部件，表格加上 `w14:paraId` 与 `tblPrEx` 边框 |

两份包的内容都由本项目生成，可以随仓库分发。第二份是唯一由第三方应用写出的字节，它证明导入器与保真写入能处理 WPS 的包，而不是只处理我们自己的输出。

### 缺口的记录方式

`README.md` 的"Gaps"表逐项写明缺什么、为什么缺、后果是什么：本机没有 WPS 安装（只剩注册表残留，且本地安全策略禁止 COM 实例化）、没有微软 Office、两份 DOCX 共享同一份正文因此不构成"3 份样本"。发布说明引用覆盖率时，只能引用这张表里的真实数字。

## Compatibility

- 生产代码零改动：没有修改 `tiangong-docx`/`xlsx`/`pptx`/`session` 的 `src/**`。
- `crates/tiangong-session/Cargo.toml` 只增加 dev-dependencies：`sha2`、`roxmltree`、`unicode-segmentation`。三者此前已在 `Cargo.lock` 中（分别为 `tiangong-docx` 的 dev-dependency 或普通依赖），因此没有新增第三方包，也没有新增许可面。
- 样本以二进制形式进入版本控制（两份合计 22,623 B），不参与构建，只被测试读取。
- CI 无需改动：`cargo test --workspace` 已经会运行这些测试，测试只在仓库副本上读写临时目录，不修改检入的样本。

## Tests

```
cargo test -p tiangong-session --test office_fixtures
running 6 tests ... test result: ok. 6 passed; 0 failed
```

六条检查全部通过，其中两条是在真实 WPS 包上执行的：原样另存重开文本一致；在标题末尾插入 `【A5 编辑】` 后提交、另存、重开，标记存在且其余文本不变。

工作区总数从 395 增至 **436**（A2 新增 35 条，本项新增 6 条）。

## Benchmarks

n/a。测试只读取 22,623 B 的包并在临时目录里做一次另存，耗时在百毫秒级；没有性能结论需要记录。

## Validation

```
cargo test --workspace --locked                        436 passed, 0 failed
cargo clippy --workspace --all-targets --locked -- -D warnings   exit 0
cargo fmt --all -- --check                             exit 0
cargo +1.89.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked   exit 0
sh scripts/check-docs.sh                               35 files, 195 links, 0 broken
```

## Known limitations

- **只有 DOCX 有样本。** XLSX 与 PPTX 各 0 份，自动检查对它们只是空转（登记表没有对应行，检查循环不会执行）。
- **只有 2 份，且同源。** P1 目标"每格式 3 份"未达成；两份 DOCX 的正文相同，覆盖的是"WPS 重写后的包结构"，不是"另一份真实文档"。
- **没有微软 Office。** 反向路径（本应用保存→Word/Excel/PowerPoint 打开）完全没有证据；本机未安装微软 Office，`Word.Application` 的 ProgID 曾被 WPS 占用，不能作为 Word 证据。
- **本机已无 WPS。** 只剩注册表键，`wps.exe` 不存在，且安全策略阻止 COM 实例化；因此无法补采新样本，也无法重跑 `scripts/office/wps-acceptance.ps1`。
- **不验证渲染与交互。** 检查只看包结构、导入模型与文本往返；页面排版、表格边框显示、图片位置、字段结果都需要人工重开。
- **没有负样本。** 损坏包、路径穿越包、超大包由各格式 crate 的 `tests/security.rs` 覆盖，本目录不含恶意样本，避免把攻击载荷放进仓库。
- **覆盖范围靠人工声明。** "表格/图片/字段/修订各一"是写 README 的人根据样本内容声明的，测试没有逐特性断言这些结构存在。要让覆盖率可验证，需要给登记表增加特性列并在检查里断言部件与元素计数。

## Affected files

- `tests/office-fixtures/manifest.tsv`（新增）
- `tests/office-fixtures/README.md`（新增）
- `tests/office-fixtures/docx/tiangong-rich-source.docx`（新增，4,943 B）
- `tests/office-fixtures/docx/wps-resaved.docx`（新增，17,680 B）
- `crates/tiangong-session/tests/office_fixtures.rs`（新增）
- `crates/tiangong-session/Cargo.toml`（dev-dependencies 增加 `sha2`、`roxmltree`、`unicode-segmentation`）
- `docs/README.md`（状态同步）
