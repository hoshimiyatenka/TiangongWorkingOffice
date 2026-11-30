# 天工 Office 文档索引与工作流状态

- 基线：`d384c03`（分支 `integration/phase3-gh`）
- 作用：汇总仓库的 crate 结构、工作流 A–S 的实际状态、现有文档入口和验证证据位置。状态只依据本基线已有的代码、文档与提交记录；没有记录的事项标为“未记录”，不推断为已完成。

## 1. 仓库定位

天工 Office 是用 Rust 开发的开源桌面办公套件，目标格式为 DOCX、XLSX 和 PPTX，首发平台为 Windows 11 x64（见[仓库说明](../README.md)）。当前基线交付的是**无界面的文档核心**：DOCX 文本导入/编辑/保真写回，XLSX 与 PPTX 只读导入，文件会话层和命令行前端。桌面界面（GPUI）、数据库、云同步与协作尚未开始。

## 2. Crate 地图

工作区共 5 个成员（`Cargo.toml`，resolver 3，edition 2024，MSRV 1.85）。

| Crate | 职责 | 模块文档 |
| --- | --- | --- |
| `tiangong-docx` | DOCX 文本导入、字素簇编辑与撤销重做、新建最小包导出、保真另存；可编辑范围能力开关 | [docx-editable-scope.md](architecture/docx-editable-scope.md)、[document-model.md](architecture/document-model.md) |
| `tiangong-xlsx` | XLSX 只读导入：工作表、单元格、共享字符串、基础样式、合并区域、冻结窗格；不写文件 | [I-xlsx-readonly.md](workflows/I-xlsx-readonly.md) |
| `tiangong-pptx` | PPTX 只读导入：幻灯片、形状、文本、版式/母版/主题链；不写文件 | [K-pptx-readonly.md](workflows/K-pptx-readonly.md) |
| `tiangong-session` | 格式识别、打开状态、按格式保存策略、最近文件、自动保存接口、占用探测 | [M-session.md](workflows/M-session.md) |
| `tiangong-cli` | `tiangong` 命令行的 `inspect`/`verify`/`hash`/`export`/`replace`/`benchmark`/`validate`/`import` | [N-cli.md](workflows/N-cli.md) |

跨 crate 的 API、格式、保存能力和许可事实见[兼容性矩阵](architecture/compatibility-matrix.md)。

## 3. 工作流状态（A–S）

状态取值：`done` 已完成；`partial` 完成但范围或验证有明确缺口；`pending` 未实现/未开始；`deliberately unsupported` 有意不支持；`in progress` 由其他工作流并行推进。

| 工作流 | 范围 | 状态 | 证据（本基线） |
| --- | --- | --- | --- |
| A–F | DOCX 核心：纯文字导入、编辑与撤销重做、保真另存、OPC 包保真、编辑器性能、Office 样本、文档模型边界 | `done` | 提交 `6cdd285`、`a9725fd`、`f4e94e7`、`89f57f6`、`0fe511c`、`e5a34d9`、`d13dbe5`、`01f8542`、`af6429a`、`df93a54`；报告 [B](workflows/B-package-fidelity.md)、[C](workflows/C-editor-perf.md)（重测见 [C-remeasured](workflows/C-editor-perf-remeasured.md)）、[D](workflows/D-office-acceptance.md)，架构文档 [E](architecture/document-model.md)。A 与 F 没有单独报告（未记录）。 |
| G | DOCX 可编辑范围 12 项与能力开关，分 6 轮落地 | `partial`：第 1–10 项 Editable，第 11–12 项 `deliberately unsupported` | 合并提交 `7360f9e`、`cfca6e1`、`49f1629`、`6662c98`、`43a2a71`、`f5fc46b`；[docx-editable-scope.md](architecture/docx-editable-scope.md) |
| H | DOCX 写入策略：临时文件—校验—替换，失败保留原文件 | `done` | `8964550`；[H-docx-write-strategy.md](workflows/H-docx-write-strategy.md) |
| I | XLSX 只读导入 | `done`（只读范围） | `c624e68`；[I-xlsx-readonly.md](workflows/I-xlsx-readonly.md) |
| J | 本基线未实现的工作流（字母序位于 I 与 K 之间；任务定义未记录） | `pending`：本基线无代码、文档或提交 | 未记录 |
| K | PPTX 只读导入 | `done`（只读范围） | `2a0b483`；[K-pptx-readonly.md](workflows/K-pptx-readonly.md) |
| L | 本基线未实现的工作流（字母序位于 K 之后；任务定义未记录） | `pending`：本基线无代码、文档或提交 | 未记录 |
| M | 格式识别与会话管理 | `done` | `ea4ed9e`；[M-session.md](workflows/M-session.md) |
| N | 命令行与无界面验证前端 | `done`（仅本地验证；无 Office 产物、无 GUI） | `0c414e4`、`358a804`；[N-cli.md](workflows/N-cli.md) |
| O / P | 桌面前端（窗口、输入法、工具栏等） | `pending`：工作区没有 GUI crate | 未记录 |
| Q | 持续集成与依赖许可策略 | `partial`：配置与本地验证完成，GitHub runner 从未执行 | `78abe85`；[Q-ci.md](workflows/Q-ci.md)、[.github/workflows/ci.yml](../.github/workflows/ci.yml)、[deny.toml](../deny.toml) |
| R | 安全加固（其他工作流并行推进） | `in progress`：不属于本基线，本基线没有 R 的文档或提交，不能断言已完成 | 未记录（本分支没有 `docs/workflows/R-security.md`） |
| S | 文档和提交规范（本文档） | `done` | [S-docs-conventions.md](workflows/S-docs-conventions.md)、[docs/README.md](README.md)、[compatibility-matrix.md](architecture/compatibility-matrix.md)、[scripts/check-docs.sh](../scripts/check-docs.sh) |

说明：

- A–F 是 DOCX 核心的连续批次，本基线只留下部分单独的 B/C/D 报告与 E 的架构文档；A 与 F 的原始任务书不在仓库内，故不逐项断言。
- G 的 11–12 项（修订、字段与目录）是**有意不支持**：接受/拒绝修订需要修订栈与结果重排，更新字段/目录需要重算并替换结果 run，都会改变 run 结构，与“段落身份 + 文本槽保真写回”模型不兼容，理由见 [docx-editable-scope.md §4](architecture/docx-editable-scope.md)。
- J/L 与 O/P 没有代码或文档，不能从相邻只读 crate 或前端规划的存在推断为已完成；其任务定义未记录在仓库内。

## 4. 验证证据在哪里

1. **工作流报告**：`docs/workflows/*.md` 的 `Tests`/`Verified`/`Validation` 小节记录该批次的命令与结果；`Benchmarks` 记录性能数据（没有测量时明确写 `n/a` 或“未测”）。
2. **提交记录**：每个实现提交正文末尾有 `Validation:` 行，记录实际执行的 `cargo fmt`/`clippy`/`test`/`doc` 及结果。例如 `358a804` 的 `Validation:` 记录工作区 238 passed；`ea4ed9e` 记录 182 passed（163 + 19）。可用 `git log --grep='^Validation:'` 检索。
3. **可重复检查**：
   - Markdown 相对链接：`sh scripts/check-docs.sh`
   - 代码门禁（Windows 需先 `export RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`）：
     `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps`
   - CI 定义：`.github/workflows/ci.yml`（Windows + Linux；本地 MinGW 垫片不属于 CI）。
4. **真实 Office 验收**：脚本位于 `scripts/office/word-acceptance.ps1` 与 `wps-acceptance.ps1`；本机 COM 自动化返回 `0xFFF40005`，没有可复现的真实 Word/WPS 重开；`6cdd285` 的 Validation 只有一条 WPS 手工重开的文字记录，可脚本化验收仍待外部机器（见 [D-office-acceptance.md](workflows/D-office-acceptance.md)）。

## 5. 文档维护约定

新增或修改工作流文档时，按 [S-docs-conventions.md](workflows/S-docs-conventions.md) 的七个必备小节与提交正文模板执行，并在提交 `Validation:` 中记录检查结果。文档只写实际执行过的结果；未测项标为“未测/未记录”。
