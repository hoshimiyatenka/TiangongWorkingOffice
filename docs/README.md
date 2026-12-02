# 天工 Office 文档索引与工作流状态

- 基线：`9a9b49f`（分支 `phase1-p0-offline`；其后的文档与 P1 证据提交逐项记录在下方状态表）
- 作用：汇总仓库的 crate 结构、工作流 A–AB 的实际状态、现有文档入口和验证证据位置。状态只依据本基线已有的代码、文档与提交记录；没有记录的事项标为“未记录”，不推断为已完成。

## 1. 仓库定位

天工 Office 是用 Rust 开发的开源桌面办公套件，目标格式为 DOCX、XLSX 和 PPTX，首发平台为 Windows 11 x64（见[仓库说明](../README.md)）。当前基线交付的是**文档核心 + 最小桌面窗口**：DOCX 文本导入/编辑/保真写回，XLSX 与 PPTX 导入、编辑与保真写回（含明确的结构编辑边界），文件会话层、命令行前端，以及一个不含业务判断的 GPUI 窗口——它只负责绘制、按键转发和平台输入契约，所有能改/不能改的判断都在无 GUI 的 `tiangong-app` 里。XLSX/PPTX 在该窗口里只有占位视图；排版渲染、数据库、云同步与协作尚未开始。

## 2. Crate 地图

工作区共 10 个成员（`Cargo.toml`，resolver 3，edition 2024，MSRV 1.89）。桌面窗口 `apps/tiangong-desktop` **不在**工作区内：它依赖 GPUI 与 `rfd`，拥有独立的 `Cargo.lock` 与 `deny.toml`，理由见 [AC](workflows/AC-desktop-app.md)。

| Crate | 职责 | 模块文档 |
| --- | --- | --- |
| `tiangong-docx` | DOCX 文本导入、字素簇编辑与撤销重做、新建最小包导出、保真另存；可编辑范围能力开关 | [docx-editable-scope.md](architecture/docx-editable-scope.md)、[document-model.md](architecture/document-model.md) |
| `tiangong-docx-adapter` | DOCX 视图模型与命令适配：段落文本、光标与选区、可保存编辑集、拒绝语义、能力声明；不含 GUI 依赖 | [Z-docx-adapter.md](workflows/Z-docx-adapter.md) |
| `tiangong-xlsx` | XLSX 导入、单元格与范围编辑、行列与工作表操作、保真另存；共享字符串、样式、合并区域与公式保留 | [I-xlsx-readonly.md](workflows/I-xlsx-readonly.md)、[J-xlsx-edit.md](workflows/J-xlsx-edit.md) |
| `tiangong-formula` | XLSX 公式求值与三态缓存写回：28 个冻结函数、`#CIRC!` 与不支持公式不写入缓存 | [W-a3-formula-adapter.md](workflows/W-a3-formula-adapter.md) |
| `tiangong-pptx` | PPTX 导入、文本替换、形状几何、幻灯片增删排序、图片替换与保真另存；图表/动画保持只读 | [K-pptx-readonly.md](workflows/K-pptx-readonly.md)、[L-pptx-edit.md](workflows/L-pptx-edit.md) |
| `tiangong-canvas` | PPTX 画布坐标：EMU → 幻灯片空间 → 逻辑空间，命中测试与组合子空间缩放 | [X-canvas-coordinates.md](workflows/X-canvas-coordinates.md) |
| `tiangong-session` | 格式识别、打开/修改/保存状态、DOCX/XLSX/PPTX 三格式保真保存与另存、恢复、最近文件、自动保存接口、占用探测 | [M-session.md](workflows/M-session.md) |
| `tiangong-shell` | 无 GUI 的 Shell 决策层：tab 身份、能力、关闭策略、保存结果与事件 | [Y-shell-commands.md](workflows/Y-shell-commands.md) |
| `tiangong-app` | 无 GUI 的应用层：标签栏与文本面板的视图快照、UTF-16 与字素坐标桥、输入法组合期状态、按键表、命令与 `Effect` | [AC-desktop-app.md](workflows/AC-desktop-app.md) |
| `tiangong-cli` | `tiangong` 命令行的 `inspect`/`verify`/`hash`/`export`/`replace`/`benchmark`/`validate`/`import`；`export` 支持三种格式，`validate` 三格式内存往返 | [N-cli.md](workflows/N-cli.md) |

工作区外还有一个可执行前端：`apps/tiangong-desktop`（二进制 `tiangong-office`，独立工作区），GPUI 窗口，标签栏/工具栏/文本面板/状态栏 + 原生文件对话框；渲染与 IME 仍属人工验收项，见 [AC](workflows/AC-desktop-app.md)。

Office 验收样本登记在 `tests/office-fixtures/manifest.tsv`，覆盖与缺口见 [phase1-office-acceptance.md](workflows/phase1-office-acceptance.md)。

跨 crate 的 API、格式、保存能力和许可事实见[兼容性矩阵](architecture/compatibility-matrix.md)。

## 3. 工作流状态（A–AB）

状态取值：`done` 已完成；`partial` 完成但范围或验证有明确缺口；`pending` 未实现/未开始；`deliberately unsupported` 有意不支持；`in progress` 由其他工作流并行推进。

| 工作流 | 范围 | 状态 | 证据（本基线） |
| --- | --- | --- | --- |
| A–F | DOCX 核心：纯文字导入、编辑与撤销重做、保真另存、OPC 包保真、编辑器性能、Office 样本、文档模型边界 | `done` | 提交 `6cdd285`、`a9725fd`、`f4e94e7`、`89f57f6`、`0fe511c`、`e5a34d9`、`d13dbe5`、`01f8542`、`af6429a`、`df93a54`；性能复测见 `9e2e975`；报告 [B](workflows/B-package-fidelity.md)、[C](workflows/C-editor-perf.md)（重测见 [C-remeasured](workflows/C-editor-perf-remeasured.md)）、[D](workflows/D-office-acceptance.md)，架构文档 [E](architecture/document-model.md)。A 与 F 没有单独报告（未记录）。 |
| G | DOCX 可编辑范围 12 项与能力开关，分 6 轮落地 | `partial`：第 1–10 项 Editable，第 11–12 项 `deliberately unsupported` | 合并提交 `7360f9e`、`cfca6e1`、`49f1629`、`6662c98`、`43a2a71`、`f5fc46b`；[docx-editable-scope.md](architecture/docx-editable-scope.md) |
| H | DOCX 写入策略：临时文件—校验—替换，失败保留原文件 | `done` | `8964550`；[H-docx-write-strategy.md](workflows/H-docx-write-strategy.md) |
| I | XLSX 只读导入 | `done`（只读范围） | `c624e68`；[I-xlsx-readonly.md](workflows/I-xlsx-readonly.md) |
| J | XLSX 编辑：单元格/批量填充、行列增删、工作表增删改名、公式与样式保留、合并区域、保真另存、增量内存 | `done` | `b2f6580`；[J-xlsx-edit.md](workflows/J-xlsx-edit.md) |
| K | PPTX 只读导入 | `done`（只读范围） | `2a0b483`；[K-pptx-readonly.md](workflows/K-pptx-readonly.md) |
| L | PPTX 编辑：文本替换、形状几何、幻灯片增删排序、图片替换、保真另存 | `done` | `ffaba58`；[L-pptx-edit.md](workflows/L-pptx-edit.md) |
| M | 格式识别与会话管理 | `done` | `ea4ed9e`，三格式保存接线 `82a55b2`；[M-session.md](workflows/M-session.md) |
| N | 命令行与无界面验证前端 | `done`（仅本地验证；无 Office 产物、无 GUI） | `0c414e4`、`358a804`，三格式导出/校验 `82a55b2`；[N-cli.md](workflows/N-cli.md) |
| O / P | 桌面前端（窗口、输入法、工具栏等） | `partial`：窗口、工具栏与输入绑定已落地（`apps/tiangong-desktop`）；XLSX/PPTX 视图、换行与滚动、IME/DPI 人工验收未做 | [AC](workflows/AC-desktop-app.md) |
| Q | 持续集成与依赖许可策略 | `done`：Windows/Linux、Rust 1.89 MSRV、licenses/bans 与非阻塞 advisories 均已在 `aee81b9` 远端通过 | `78abe85`、`af36c34`、`8069b4a`、`7f50027`；[Q-ci.md](workflows/Q-ci.md)、[.github/workflows/ci.yml](../.github/workflows/ci.yml)、[deny.toml](../deny.toml) |
| R | 安全与鲁棒性：容器预算、XML 深度/属性、路径穿越、恶意压缩包、损坏包恢复 | `done` | `cc1df5e`；[R-security.md](workflows/R-security.md) |
| S | 文档和提交规范（本文档） | `done` | `fb015ea`；[S-docs-conventions.md](workflows/S-docs-conventions.md)、[docs/README.md](README.md)、[compatibility-matrix.md](architecture/compatibility-matrix.md)、[scripts/check-docs.sh](../scripts/check-docs.sh) |
| T | quick-xml 0.41.0 升级（不清 `zip`、不抬 MSRV） | `done` | [T-quickxml-041.md](workflows/T-quickxml-041.md) |
| T2 | quick-xml 0.42.0 升级（接入 IronCalc 的前置；含许可审查） | `done` | [T2-quickxml-042.md](workflows/T2-quickxml-042.md) |
| U | 第一阶段桌面基础可用版发布计划 | `in progress`：P0 **条件通过**；P1 决策层已推进（A1 Shell、A2 adapter、A5 样本库、A6 安装脚本），窗口层与三格式 GUI 模块未开始 | [phase1-desktop-release-plan.md](workflows/phase1-desktop-release-plan.md)、[phase1-p0-decisions.md](workflows/phase1-p0-decisions.md)、[phase1-p0-gates.md](workflows/phase1-p0-gates.md)、[phase1-p0-spikes.md](workflows/phase1-p0-spikes.md)、[phase1-desktop-interface-rfc.md](architecture/phase1-desktop-interface-rfc.md) |
| V | ZIP 9.0.5 安全修复与 MSRV 1.88 迁移 | `done`：`aee81b9` 上 343 测试、1.88 MSRV、licenses 与 `advisories ok` 全部通过 | [zip-9-migration.md](workflows/zip-9-migration.md)、[dependency-upgrade-assessment.md](workflows/dependency-upgrade-assessment.md) |
| W | A3 XLSX 公式 adapter：28 个函数冻结、三态缓存写回、`#CIRC!` 不落盘 | `done`：354 测试时为基线、clippy/fmt/deny 全绿 | [W-a3-formula-adapter.md](workflows/W-a3-formula-adapter.md) |
| X | A4 PPTX 画布：EMU → 逻辑点三级映射、命中测试、组合子空间 | `done`（映射与命中；旋转不参与命中、占位符几何不解析） | 16 条手算样例；[X-canvas-coordinates.md](workflows/X-canvas-coordinates.md) |
| Y | A1 Shell 决策层：tab 身份、能力、关闭策略、事件 | `done`（无 GUI 绑定；窗口/对话框/IME 人工验收仍未做） | 25 条命令面测试；[Y-shell-commands.md](workflows/Y-shell-commands.md) |
| Z | A2 DOCX adapter：段落视图、光标/选区、可保存编辑集、拒绝语义、能力声明 | `done`（无 GUI 绑定；换行与字符格式显式拒绝） | 35 条命令面测试；[Z-docx-adapter.md](workflows/Z-docx-adapter.md) |
| AA | A5 Office 样本库：登记表、SHA-256 锁定、包结构与往返检查 | `partial`：DOCX 2 份（1 份由 WPS 写出）；XLSX/PPTX 与微软 Office 为 0 | 6 条检查；[phase1-office-acceptance.md](workflows/phase1-office-acceptance.md) |
| AB | A6 Windows 安装包：GUI Inno Setup 脚本、程序化图标、构建包装 | `partial`：本机编译与静默安装/卸载闭环通过；无 GUI 产物、无干净 VM、未签名 | [phase1-windows-installer.md](workflows/phase1-windows-installer.md) |
| AC | 窗口层：`tiangong-app` 应用层（58 条测试）+ `apps/tiangong-desktop` GPUI 窗口 + `EditRequest::ExtendTo` | `partial`：窗口可启动、可打开/编辑/保存 DOCX；无截图与人工验收，XLSX/PPTX 仅占位，无换行/滚动，对话框阻塞 | 58 + 3 条测试；`gui (windows)` CI job；[AC-desktop-app.md](workflows/AC-desktop-app.md) |

说明：

- A–F 是 DOCX 核心的连续批次，本基线只留下部分单独的 B/C/D 报告与 E 的架构文档；A 与 F 的原始任务书不在仓库内，故不逐项断言。
- G 的 11–12 项（修订、字段与目录）是**有意不支持**：接受/拒绝修订需要修订栈与结果重排，更新字段/目录需要重算并替换结果 run，都会改变 run 结构，与“段落身份 + 文本槽保真写回”模型不兼容，理由见 [docx-editable-scope.md §4](architecture/docx-editable-scope.md)。
- O/P 没有代码或文档，不能由前端规划的存在推断为已完成；其任务定义未记录在仓库内。J/L 的结构编辑边界（XLSX 公式引用不随行列平移、PPTX 图表/动画只读等）见各自报告，不在此重复。
- 当前集成基线的工作区测试：`cargo test --workspace --locked` 为 **497 passed**（337 为 quick-xml 升级前基线；343 之后 A3 新增 9 条 contract tests 与 2 条缓存回归到 354；A4 新增 16 条坐标映射与命中测试到 370；A1 Shell 新增 25 条命令面测试到 395；A2 DOCX adapter 新增 35 条到 430；A5 样本库新增 6 条到 436；AC 的应用层新增 58 条、adapter 的 `ExtendTo` 新增 3 条到 497），由本轮实际重跑确认，详见各工作流报告与提交 `Validation:` 行。窗口工作区另有 4 条测试，不计入该数字（它不属于根工作区）。

### 集成交付证据（第二轮审核后）

- **S1 会话保存接线**：`82a55b2`。`Session` 覆盖 DOCX/XLSX/PPTX 的保存、另存与恢复；CLI `export` 三格式、`validate` 三格式内存往返。
- **依赖迁移**：[dependency-upgrade-assessment.md](workflows/dependency-upgrade-assessment.md) 是早期评估；quick-xml 已到 0.42.0（[T](workflows/T-quickxml-041.md)、[T2](workflows/T2-quickxml-042.md)），ZIP 9.0.5 迁移见 [V](workflows/zip-9-migration.md)。原 ZIP 名称 API 编译错误已完成适配；本地测试、Clippy、文档、release 与 bench 编译均通过。
- **依赖公告**：历史运行 `46841837319` 在 `zip 2.6.1` 上报告 6 条公告；锁文件已切换到 `zip 9.0.5`，`9c1e5fe` 的 CI 运行 `46884569047` 的 advisories job 报 `advisories ok`，已无 `RUSTSEC-2026-*` 命中。
- **性能复测**：`9e2e975` 在 [C-editor-perf-remeasured.md](workflows/C-editor-perf-remeasured.md) 追加 G/J/L 与会话接线后的复测。
- **MSRV CI**：`msrv` job 由 1.85.0 → 1.88.0 → **1.89.0**。1.88 的三次运行（`aee81b9`、`a16939b`、`9c1e5fe`）曾全绿；接入 IronCalc 后发现 `statrs 0.19.1` 要求 rustc 1.89，故本轮推到 1.89，本机已装 1.89 并实测 `cargo +1.89.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked` 通过。
- **CI 远端结果**：提交 `7f50027` 的 Windows/Linux `check`、`msrv` 与 `dependency licenses` 四个 job 全部通过。此前 `9e2e975`/`cf4c9b6` 因 Linux 上的未使用导入失败（`8069b4a` 修复），`8069b4a` 因内部路径依赖未声明版本触发 cargo-deny wildcard 失败（`7f50027` 修复）。细节见 [Q-ci.md](workflows/Q-ci.md#github-runner-results)。
- **第二轮集成审核**：[phase3-integration-review.md](workflows/phase3-integration-review.md)。PR #1（`integration/phase3-gh` → `main`）已创建并处于 `MERGEABLE` / `CLEAN`；`main` 合并等待审查决定。
- **远端状态**：`origin/integration/phase3-gh` 与本地同步（记录时为 `7f50027`，本索引提交随后推送）；`origin/main` 仍为 `6cdd285`，本地 `main` 为 `a9725fd`（本地领先 1 个提交，本轮未合并、未推送 `main`）。

## 4. 验证证据在哪里

1. **工作流报告**：`docs/workflows/*.md` 的 `Tests`/`Verified`/`Validation` 小节记录该批次的命令与结果；`Benchmarks` 记录性能数据（没有测量时明确写 `n/a` 或“未测”）。
2. **提交记录**：每个实现提交正文末尾有 `Validation:` 行，记录实际执行的 `cargo fmt`/`clippy`/`test`/`doc` 及结果。例如 `358a804` 的 `Validation:` 记录工作区 238 passed；`ea4ed9e` 记录 182 passed（163 + 19）。可用 `git log --grep='^Validation:'` 检索。
3. **可重复检查**：
   - Markdown 相对链接：`sh scripts/check-docs.sh`（本次 35 个文件、195 条链接、0 断链；数量随文档增删变化）
   - 代码门禁（Windows 需先 `export RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`）：
     `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps`
   - CI 定义：`.github/workflows/ci.yml`（Windows + Linux；本地 MinGW 垫片不属于 CI）。
4. **真实 Office 验收**：手工脚本位于 `scripts/office/word-acceptance.ps1` 与 `wps-acceptance.ps1`；可执行的样本登记与包结构/往返检查在 `tests/office-fixtures/manifest.tsv` 与 `crates/tiangong-session/tests/office_fixtures.rs`（见 [phase1-office-acceptance.md](workflows/phase1-office-acceptance.md)）。WPS 侧曾于 2026-12-02 脚本化通过（`checksPassed: true`），但本机现已无 WPS，无法复跑；本机也未安装 Microsoft Word，`Word.Application` 曾由 WPS 注册，因此 Word 侧重开仍待外部机器（见 [D-office-acceptance.md](workflows/D-office-acceptance.md)）。

## 5. 文档维护约定

新增或修改工作流文档时，按 [S-docs-conventions.md](workflows/S-docs-conventions.md) 的七个必备小节与提交正文模板执行，并在提交 `Validation:` 中记录检查结果。文档只写实际执行过的结果；未测项标为“未测/未记录”。
