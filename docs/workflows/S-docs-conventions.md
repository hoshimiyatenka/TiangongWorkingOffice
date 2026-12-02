# Workflow S — 文档和提交规范

- Status: complete（文档与规范；未改动 crate 源码与测试）
- Branch: `wf/s-docs`
- Baseline: `d384c03`（`integration/phase3-gh`）
- Scope: `docs/README.md`、`docs/architecture/compatibility-matrix.md`、本文档、根 `README.md` 的文档入口与能力摘要、`scripts/check-docs.sh`。

## Problem

工作流各批次在本基线留下了 10 份报告（B/C/C-remeasured/D/H/I/K/M/N/Q），但文档结构不统一：早期文档（B/C/D/H）有完整的问题、做法、兼容性、测试、基准、限制与文件列表；后续只读与基础设施文档（I/K/M/N/Q）改用 `Scope`/`Verified`/`Validation` 等另一套小节，缺少兼容性矩阵和影响文件列表。仓库也没有统一的文档索引，读者无法从一处判断某个工作流是已完成、部分完成还是未实现；提交正文虽已实际采用 `Problem/Approach/Compatibility/Tests/Benchmarks/Known limitations` 模板，但 `CONTRIBUTING.md` 只写了“变更原因、主要做法、影响 + Validation”，没有把这六个标签写成硬性要求。

## Approach

1. 新增[文档索引与工作流状态](../README.md)：crate 地图、A–S 状态表、验证证据位置。状态只取本基线的代码、文档与提交，缺证据的 A/F/J/L/O/P 明确标为未记录/未实现。
2. 新增[兼容性矩阵](../architecture/compatibility-matrix.md)：逐 crate 的公开 API 面、格式、写回能力、DOCX 12 项可编辑范围摘要、MSRV/依赖/许可事实和跨 crate 限制。
3. 用本文档定义七个必备小节，并对 `docs/workflows/*.md` 与 `docs/architecture/*.md` 做逐项审计（§2）。缺失项如实记为“缺失”，不回填历史文档。
4. 把提交正文模板写成可执行约定（§3），引用 `CONTRIBUTING.md` 与一条真实提交，不复制其全部内容。
5. 新增 `scripts/check-docs.sh`，检查 `README.md` 与 `docs/**/*.md` 的相对链接，避免索引腐化。

不改动 crate 源码、测试、`CONTRIBUTING.md` 或历史工作流报告；发现的历史文档缺口只记录在 §2。

## 1. 七个必备小节

每个工作流文档必须包含下表小节。标题可用中文或仓库既有的英文写法（括号内为可接受的等价标题），内容要求一致。

| # | 小节 | 必须回答的问题 |
| --- | --- | --- |
| 1 | 变更说明（Problem / Scope） | 改了什么、为什么改、影响哪些格式或 crate、不在范围内的是什么。 |
| 2 | 设计决策（Approach） | 采用的做法、关键不变量、放弃的备选方案及其原因。不能只贴代码或文件清单。 |
| 3 | 测试结果（Tests / Verified） | 实际执行的命令、通过/失败/ignored 数量、测试覆盖的行为；未执行的检查说明原因。 |
| 4 | 性能结果（Benchmarks） | 可复核的数字、测量方法、机器与环境、样本与重复次数；没有测量时写明 `n/a` 或“未测”及原因，不能省略。 |
| 5 | 已知限制（Known limitations / Untested） | 未实现、未验证、有损或有时序缺口的点；不得用“后续优化”掩盖当前缺口。 |
| 6 | 兼容性矩阵（Compatibility） | 公开 API、错误类型、文件格式、保存行为的变化；破坏性变更与迁移办法；最好以表格列出 crate/格式/能力。 |
| 7 | 影响文件列表（Affected files） | 新增、修改、删除的每个文件，以及测试/基准/脚本/文档各自的位置。 |

通用要求：

- 数字只写实际测到的结果，注明来源（命令、提交、日志）；无法复核的写成“未记录”。
- 真实 Office 验收必须区分“合成包测试通过”与“Word/WPS 重开通过”。
- 文档内相对链接必须能被 `scripts/check-docs.sh` 解析。
- 完成后更新 `docs/README.md` 的状态表。

## 2. 现有文档逐项审计

图例：`✓` 有对应小节；`△` 有相关内容但形式不同或不成体系；`—` 缺失（未记录）。审计对象是本基线 `d384c03` 的现有文档；S 新增的 `docs/README.md` 与 `compatibility-matrix.md` 是本次交付，不参与“历史文档是否合规”的统计。

| 文档 | 变更说明 | 设计决策 | 测试结果 | 性能结果 | 已知限制 | 兼容性矩阵 | 影响文件列表 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| [B-package-fidelity.md](B-package-fidelity.md) | ✓ Problem | ✓ Approach | ✓ Tests | ✓ Benchmarks 记 `n/a` 与理由 | ✓ | ✓ Compatibility（条目式） | ✓ |
| [C-editor-perf.md](C-editor-perf.md) | ✓ Problem | ✓ Approach | ✓ Tests | ✓ Benchmarks（含方法/环境/6 张表） | ✓ | ✓ Compatibility（条目式） | ✓ |
| [C-editor-perf-remeasured.md](C-editor-perf-remeasured.md) | ✓ Problem | ✓ Approach | ✓ Tests | ✓ Benchmarks | ✓ | — | ✓ |
| [D-office-acceptance.md](D-office-acceptance.md) | ✓ Problem | ✓ Approach | ✓ Tests | ✓ Benchmarks 记 `n/a` 与理由 | ✓ | ✓ Compatibility（条目式） | ✓ |
| [H-docx-write-strategy.md](H-docx-write-strategy.md) | ✓ Problem | ✓ Approach | ✓ Tests | ✓ Benchmarks 明确“未运行”与理由 | ✓ | ✓ Compatibility（条目式，含行为变更） | ✓ |
| [I-xlsx-readonly.md](I-xlsx-readonly.md) | ✓ Problem/Scope | △ 设计散见 Scope/Public API/Part resolution，无独立小节 | ✓ Verified | —（Untested 明确未做大表基准） | ✓ | — | — |
| [K-pptx-readonly.md](K-pptx-readonly.md) | ✓ Problem/Scope | △ 同上 | ✓ Verified | — | ✓ | — | — |
| [M-session.md](M-session.md) | ✓ Problem/Scope | △ 同上 | ✓ Verified | — | ✓ | — | — |
| [N-cli.md](N-cli.md) | ✓ Problem/Scope | △ 子命令契约清楚，但无设计取舍小节 | ✓ Verified | —（`benchmark` 只描述冒烟工具，无结果） | ✓ | — | — |
| [Q-ci.md](Q-ci.md) | ✓ Problem | ✓ Approach | ✓ Validation performed locally + Untested | —（明确声明 CI 不收集数字） | ✓ | — | — |
| [document-model.md](../architecture/document-model.md) | △ 引言是“作用”，非变更说明 | ✓ §1–§8 | ✓ §9 | — | △ §10 是“非目标”，非运行限制 | △ “变更影响”一段，非矩阵 | — |
| [docx-editable-scope.md](../architecture/docx-editable-scope.md) | ✓ 状态/基线/作用 + §4 各轮 | ✓ §1/§3/§4 | ✓ §5（合成测试与真实样本边界） | —（仅 §6 提到多一次 O(n) 解析，无测量） | ✓ §6 | △ §2 是范围矩阵，公开面兼容性只有一段 | — |

缺失项的准确记录：

- **性能结果缺失**：I、K、M、N、Q 与两份架构文档没有独立的性能小节或数字。I/K 在 `Untested` 中明确“没有为大文件做基准”；Q 明确 CI 不收集基准数字；M 说明性能结论沿用 C/H。这些是范围声明，不构成测量结果。
- **兼容性矩阵缺失**：I、K、M、N、Q 没有 Compatibility 小节；C 的重测补丁（C-editor-perf-remeasured）也省略了该节。它们的公开 API 与“不写文件”结论散落在 `Public API`/`Known limitations`，读者需要自己拼合；`compatibility-matrix.md` 是本基线首次把全部 5 个 crate 的 API、格式与写回能力集中成表。
- **影响文件列表缺失**：I、K、M、N、Q 与两份架构文档没有逐文件列表。可从对应提交的 diff 还原，但文档本身未记录。
- **设计决策形式不一**：I/K/M/N 用 `Scope`+`Public API`+`Part resolution` 表达设计，信息量足够但没有“取舍/备选方案”小节；B/C/D/H 的 `Approach` 是标准形态。
- **早期报告已覆盖但后续丢失**：B/C/D/H 七个栏目齐全（兼容性为条目式），说明缺口出现在 C 的重测文档与 I 之后，而不是全仓库从未建立规范。

## 3. 提交消息规范

### 3.1 `CONTRIBUTING.md` 的规定（摘要）

- 采用 Conventional Commits 1.0.0，标题形如 `<type>(<scope>)[!]: <summary>`；`type`/`scope` 小写，英文冒号后一个空格，整行不超过 72 个 Unicode 码点，摘要以动作开头、末尾不加句号。`!` 只用于破坏性变更。
- `feat`、`fix`、`perf`、`refactor`、`revert` 与所有破坏性变更必须有正文，交代变更原因、主要做法和影响。
- 每个提交必须有 `Validation:` 行，记录实际执行的命令/手动检查及结果；无法执行的检查说明范围、原因与替代验证。
- 关联记录用 `Refs:`；破坏性变更同时使用标题 `!` 与 `BREAKING CHANGE:` 尾注；撤销用 `Reverts:`。
- 合并入主分支时（含 squash merge）最终提交消息也必须符合上述要求。

### 3.2 本规范补充的正文模板

`CONTRIBUTING.md` 要求“原因/做法/影响”，但没有逐字列出六个标签；仓库的实际提交已经稳定采用下列模板（见 `0c414e4`、`358a804`、`ea4ed9e`、`01f8542`）。工作流 S 将其固定为要求：

```text
<type>(<scope>): <summary>

Problem:
Approach:
Compatibility:
Tests:
Benchmarks:
Known limitations:

Validation: <命令与结果>
Refs: <可选>
```

- 六个标签各占一行（可续行），顺序固定；没有基准时写 `Benchmarks: n/a` 并给理由，不能省略。
- `Validation:` 必须写实际命令与结果（通过/失败/数量）；仅写“已测试”不算记录。

### 3.3 真实提交示例

`358a804`（`refactor(cli): read hash --part entries through the shared zip crate`）：

```text
refactor(cli): read hash --part entries through the shared zip crate

Problem: the CLI carried a hand-written ZIP central-directory reader and raw DEFLATE decoder (~700 lines) solely for hash --part, duplicating input parsing that the format crates already delegate to the zip crate and adding an untested attack surface to a CI verification tool.
Approach: depend on the same zip 2.2.2 the workspace already uses and read named parts with ZipArchive; delete src/zipread.rs and src/inflate.rs and update the command documentation.
Compatibility: no new third-party package (zip is already in Cargo.lock); command output and exit codes unchanged.
Tests: CLI 41 passed (was 49; the deleted decoder unit tests are gone), workspace 238 passed, 0 failed.
Benchmarks: n/a.
Known limitations: the FNV-1a digest remains non-cryptographic by design until a SHA-256 dependency is approved.

Validation: cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace (238 passed, 0 ignored); cargo doc --workspace --no-deps (RUSTDOCFLAGS=-D warnings).
```

### 3.4 已记录的偏差（本次不修改 `CONTRIBUTING.md`）

- **作用域取值**：`CONTRIBUTING.md` 的作用域表是 `desktop`/`core`/`word`/`sheet`/`slides`/`ooxml`/`bench`/`repo`，实际提交大量使用 crate 名作用域：`docx`（如 `46ecec6`）、`xlsx`（`c624e68`）、`pptx`（`2a0b483`）、`session`（`ea4ed9e`）、`cli`（`0c414e4`、`358a804`）。本文档记录差异，是否扩充作用域表由维护者决定。
- **正文标签**：六个标签是仓库惯例而非 `CONTRIBUTING.md` 原文；本文档把它们提升为规范，`CONTRIBUTING.md` 仍是权威来源。
- **合并提交**：`merge wf/...` 提交没有正文与 `Validation:`；规范针对可合入主分支的改动提交，合并提交按仓库既有习惯处理。

## 4. 新工作流文档检查清单

- [ ] 标题、状态、分支、基线、crate 范围齐全。
- [ ] 七个必备小节齐全（或对不适用的小节写明 `n/a` 与理由）：变更说明、设计决策、测试结果、性能结果、已知限制、兼容性矩阵、影响文件列表。
- [ ] 测试结果含实际命令、通过/失败/ignored 数量与执行环境（含 Windows 链接垫片要求）。
- [ ] 性能数字可复核：方法、机器、样本、重复次数；未测就写未测。
- [ ] 兼容性矩阵列出公开 API/错误类型/格式/保存行为变化；破坏性变更给出迁移办法。
- [ ] 影响文件列表覆盖新增、修改、删除的每个文件，并区分源码/测试/基准/脚本/文档。
- [ ] 真实 Office 结论区分“合成包测试”与“Word/WPS 重开”；未执行就写“未执行”。
- [ ] 相对链接通过 `sh scripts/check-docs.sh`。
- [ ] `docs/README.md` 的工作流状态表已更新（状态、证据提交/文档）。
- [ ] 提交正文使用 `Problem/Approach/Compatibility/Tests/Benchmarks/Known limitations` + `Validation:`，`Validation:` 记录实际命令与结果。
- [ ] 新增 `.rs` 文件保留 4 行 SPDX/版权头（本文档未新增 `.rs`）。

## Compatibility

- 纯文档与脚本改动：没有 crate 源码、测试或公开 API 变化；工作区测试数量保持 238。
- `README.md` 只新增“文档”小节与能力摘要，不移除既有内容、不改变链接目标。
- 没有修改 `CONTRIBUTING.md`、历史工作流报告或 `docs/workflows/R-security.md`（后者属于并行工作流，本分支不创建）。
- 新增的 `scripts/check-docs.sh` 是 POSIX sh，在 Git Bash 与 Linux CI 上可运行；不参与 `cargo` 构建。

## Tests

```sh
sh scripts/check-docs.sh
export RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps
```

| 检查 | 结果 |
| --- | --- |
| `sh scripts/check-docs.sh` | 16 个文件、86 条相对链接、0 条断链 |
| `cargo fmt --all -- --check` | 通过（无输出） |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过（无警告） |
| `cargo test --workspace` | 238 passed、0 failed、0 ignored（18+23+27+11+1+94+3+14+15+19+13） |
| `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps` | 通过 |

以上结果同时记录在本提交的 `Validation:` 行；链接检查只在文档改动后重新运行。

## Benchmarks

n/a — 文档、索引与链接检查脚本不触及导入、编辑、保存或启动路径；没有可比较的性能变化。

## Known limitations

- 本规范只覆盖工作流文档与提交消息；PR 模板、Issue 模板、CHANGELOG 不在本次范围。
- 历史文档（I/K/M/N/Q 与两份架构文档）的缺失小节只记录、不回填；它们的结论仍是各自提交时的真实记录。
- `scripts/check-docs.sh` 只检查相对文件链接是否存在，不检查锚点、图片、外部 URL 或链接文字与目标是否匹配。
- 作用域差异（§3.4）未在 `CONTRIBUTING.md` 中修正，后续提交仍可能出现 `docx`/`cli` 等未列出的作用域。
- 本工作流没有执行真实 Office 验收，也没有修改或重新测量任何性能数字。

## Affected files

- `docs/README.md`（新增）：crate 地图、A–S 状态表、验证证据入口。
- `docs/architecture/compatibility-matrix.md`（新增）：逐 crate API/格式/写回矩阵、DOCX 12 项摘要、MSRV/依赖/许可与跨 crate 限制。
- `docs/workflows/S-docs-conventions.md`（新增）：本文档。
- `README.md`（修改）：新增“文档”小节与能力摘要。
- `scripts/check-docs.sh`（新增）：Markdown 相对链接检查。
