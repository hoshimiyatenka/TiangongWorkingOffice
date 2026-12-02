# Phase 1 P0 决策记录：状态收敛与 Alpha 范围冻结

- Status: accepted（本记录取代此前文档中"P0 spike 未通过""依赖阻塞"等旧描述）
- Branch: `phase1-p0-offline`
- Baseline: `9c1e5fe`（远端 CI 运行 `46884569047` 全绿）
- Scope: 冻结 `0.1.0-alpha` 的实际功能范围、A1–A6 状态与剩余证据、以及 P0 的通过/条件通过/失败口径。不替代各工作流报告，只收敛结论。

## 1. 结论：条件 P0，进入 P1 应用骨架

ZIP/MSRV/CI 已完成；**当前不能宣布完整 P0 通过**。判定为**条件通过**：允许启动 P1 应用骨架，但下列承诺不得对外宣称：

| 项 | 状态 | 能否对外承诺 |
| --- | --- | --- |
| A1 桌面壳 | 决策层与窗口层均已落地（`tiangong-shell` + `tiangong-app` + `apps/tiangong-desktop`） | 不能承诺真实 IME/DPI/剪贴板体验，直到人工验收 |
| A2 DOCX 结构写回范围 | 已定：不做结构写回 | 只能承诺"现有段落内文本编辑"；换行与字符格式在 adapter 层被显式拒绝 |
| A3 公式引擎 | 语义可行，已接线 | 只能承诺 28 个冻结函数，不能承诺全部公式 |
| A4 PPTX 画布 | 坐标映射与命中已落地 | 无渲染，仍不承诺画布编辑 |
| A5 Office 互通 | DOCX 有 1 份 WPS 写出的真实包通过往返 | 不能承诺 Microsoft Office 兼容；XLSX/PPTX 无真实样本 |
| A6 Windows 打包 | 安装脚本与图标已落地，本机安装/卸载闭环通过 | 不能承诺桌面安装包，直到有 GUI 产物与干净 VM 验收 |

不再投入 ZIP 相关工作；不得把当前 WPS 闭环写成"完整 Office 兼容"。

## 2. 0.1.0-alpha 范围冻结

### 2.1 DOCX

**承诺**：现有段落内的文本编辑（插入、删除、替换）、撤销/重做、保真保存、保存后重开。

**不承诺**：
- 段落拆分/合并的持久化。A2 已把这条边界做成 `tiangong-docx-adapter` 的显式拒绝：插入换行、段首退格、段尾删除、跨段选区替换、空文档插入一律返回 `Refusal`，不进入文档。理由仍是 `render_parts` 只接受段落数量与身份顺序不变；要打开它必须先改保真写入，而不是先放开界面。
- 基础字符格式（粗体、斜体、下划线、字号）写回。`TextRun` 只有文本，`w:rPr` 只能逐字节保留；A2 把四种格式请求统一返回 `Refusal::CharacterFormat`，工具栏因此可以按真实能力置灰，而不是点了没反应。要支持需先给模型增加 run 属性并按原 `w:rPr` 拆分写回。

**不变量**：结构编辑写回失败必须返回 `UnsupportedFidelityEdit`，且源文件字节不变。`Editor` 的 `split_paragraph`/`merge_paragraph` 是**内存操作**，不得当作已持久化能力展示；adapter 的存在就是为了让这一点在按键时就成立，而不是拖到保存时。

证据：`crates/tiangong-docx/src/fidelity.rs` 的 `render_parts` 只接受段落数量与身份顺序不变；[Z](Z-docx-adapter.md) 的 35 条测试逐条断言拒绝后文档、选区与撤销栈不变；见 [G 可编辑范围](../architecture/docx-editable-scope.md) 与 [H 写入策略](H-docx-write-strategy.md)。

### 2.2 XLSX 公式

**函数范围**：从已验证的 39 个函数中冻结 **28 个**首发函数（`tiangong-formula::SUPPORTED_FUNCTIONS`），不承诺全部 39 个。名单由 contract test 锁定在 20–30 区间且必须全是 spike 已验证项；未列入的 11 个（`ROUNDUP`/`ROUNDDOWN`/`SIGN`/`CONCATENATE`/`VLOOKUP`/`INDEX`/`MATCH`/`TEXT`/`VALUE`/`SUMIFS`/`AVERAGEIF`）一律视为"未支持"。

**三种结果状态**（必须显式建模，不得只存一个值）：
- **已计算**：引擎成功求值 → 写入新的缓存 `<v>`。
- **错误**：引擎求值得到错误值（如 `#DIV/0!`、`#NAME?`）→ 写错误缓存并显示该错误。
- **未计算**：不支持的函数、循环引用、超范围公式 → **保留公式文本 `f`、删除陈旧 `<v>`**、界面显示"未计算"。

**关键约束**：
- 只有计算成功才写新缓存值。删除陈旧 `<v>` 是必须的——保留旧缓存会让用户看到过期数字。
- IronCalc 的循环引用返回 `#CIRC!`，与 Excel 行为不同（Excel 显示 0 并弹循环警告）。因此 `#CIRC!` 必须映射为"未计算"，不能当作可写入缓存的错误值。
- 编辑依赖单元格后，受影响公式必须重算或标记未计算，不能沿用旧缓存。

**实现状态**：三态缓存写回已落地在 `crates/tiangong-formula`，入口 `recalculate(&mut EditableWorkbook)`；`#CIRC!` 走"未计算"路径；引擎公式文本不采纳。证据见 [phase1-p0-spikes.md](phase1-p0-spikes.md) 的 A3 小节（39 函数实测、循环引用实测、跨表引用实测）与 [W-a3-formula-adapter.md](W-a3-formula-adapter.md)。

### 2.3 IronCalc 许可

**当前状态：已审查完成，`deny.toml` 无需改动，公式功能可以接线。**

早先的判断是"依赖图新增 `BSL-1.0`（`ryu`），需要把它加进 allowlist"。逐包复核后这条不成立，也没有按"只加白名单就算完成"处理：

- IronCalc 图（`tiangong-xlsx` + `ironcalc 0.9.1`）共 **102 个 package**。唯一带 BSL-1.0 的是 `ryu 1.0.23`，其声明是 **`Apache-2.0 OR BSL-1.0`** 双许可——选 Apache-2.0 分支即可，与项目 `AGPL-3.0-only` 的分发方式兼容。把 `BSL-1.0` 加进 allowlist 反而**扩大**许可面，属于要避免的做法。
- 其余表达式全部落在现有 allowlist 覆盖范围内：`MIT OR Apache-2.0`(67)、`MIT`(13)、`Apache-2.0 OR MIT`(6)、`Unlicense OR MIT`/`Unlicense/MIT`(4)、`Apache-2.0`(2)、`AGPL-3.0-only`(2，本项目自身)、`0BSD OR MIT OR Apache-2.0`(1)、`Zlib OR Apache-2.0 OR MIT`(1)、`MIT OR Zlib OR Apache-2.0`(1)、`CC0-1.0 OR MIT-0 OR Apache-2.0`(1)、`MIT OR Apache-2.0 OR LGPL-2.1-or-later`(1，`r-efi`，仅 UEFI target)、`(MIT OR Apache-2.0) AND Unicode-3.0`(1)、`Zlib`(1)。**无 MPL-2.0、无 BSD、无新增传染面。**
- 直接验证：`cargo deny check licenses` 在 IronCalc 图上返回 `licenses ok`，只有两条无害的 `warning[license-not-encountered]`（`deny.toml:32`/`33` 的 allowlist 条目当前图未用到）。
- 前置依赖已满足：`ironcalc 0.9.1` 要求 `quick-xml ^0.42`，工作区已升到 0.42.0（见 [T2-quickxml-042.md](T2-quickxml-042.md)）；否则进程里会同时存在 0.41 与 0.42 两个 XML 栈。
- 已全部落地：函数名单冻结 28 个（见 [W-a3-formula-adapter.md](W-a3-formula-adapter.md)），三态缓存写回实现完成。仍待办（不阻塞 Shell）：release 构建体积/时间未测、WPS 重开交叉验证未做。

证据：`.agents/probe-a3-integration` 的 `cargo metadata` 逐包判定与 `cargo deny check licenses` 输出。

### 2.4 PPTX 画布

**先冻结坐标映射再看其他**：EMU → 逻辑像素 → 屏幕像素的三级映射必须先定义并有固定样例测试，之后才谈选择、命中测试、旋转、分组、层级。

**已完成**：`crates/tiangong-canvas`（见 [X-canvas-coordinates.md](X-canvas-coordinates.md)）实现前两级——文件空间→幻灯片空间（含组合子空间缩放）、幻灯片空间→逻辑空间（`Viewport` 缩放与逆变换），16 条手算样例覆盖 960 × 540 点定尺、组合 (250,125) → (600,350) 的缩放平移、重叠形状取最上层、共享边界排他、继承几何永不命中。第三级（逻辑→屏幕）明确属于窗口，crate 止于逻辑空间并声明契约。

**仍未做**：静态画布渲染、旋转参与命中、占位符几何从版式解析、多层嵌套组的路径展开。

**不承诺**：渲染与命中测试通过前的任何 PPTX 画布编辑能力。当前命中测试已可用，但**没有渲染**，因此画布编辑仍不承诺。

**已知约束**：占位符没有自己的 `<a:xfrm>`，几何从版式继承——`PptxEditor::set_shape_position/set_size/set_rotation` 对占位符返回 `Unsupported`（实测 `slide 1: shape "2" has no stored transform`）。画布把它报成 `Placement::Inherited`。这条限制必须写进 Alpha 发布说明。

### 2.5 A5 样本

- **P1 目标**：每格式至少 3 个真实 WPS 样本。
- **P3 目标**：每格式至少 10 个，且覆盖 WPS 与 Microsoft Office。
- 当前：登记表中有 2 份 DOCX（1 份合成源包 + 1 份 WPS 重写），均已通过包结构、哈希与"编辑→保存→重开"检查；XLSX/PPTX 在登记表中为 0，此前的 WPS 自产样本没有随仓库保存，本机也已无 WPS，无法重采；无微软 Office 样本。明细见 [AA](phase1-office-acceptance.md)。

## 3. A1–A6 状态、owner 与剩余证据

| 项 | owner | 状态 | 已完成证据 | 剩余证据 |
| --- | --- | --- | --- | --- |
| A1 桌面壳 | A1 | 决策层与窗口层均已落地，待人工验收 | 709 crate 构建成功；窗口截图中文正常（探针）；gpui `EntityInputHandler` 8 方法契约已核对；`crates/tiangong-shell` 25 条 tab/关闭/保存测试通过（见 [Y](Y-shell-commands.md)）；`crates/tiangong-app` 58 条应用层测试 + `apps/tiangong-desktop` 可构建可启动（见 [AC](AC-desktop-app.md)） | 真实微软拼音/搜狗候选窗、焦点往返、剪贴板、DPI 100/150/200 人工验收；换行与滚动；非阻塞对话框；XLSX/PPTX 视图 |
| A2 DOCX 写回 | A2 | 决策层已落地，范围冻结 | `crates/tiangong-docx-adapter`：段落文本视图、字素级光标/选区、8 类命令、能力声明、35 条测试；换行/合并/字符格式显式拒绝并有测试（见 [Z](Z-docx-adapter.md)） | 结构写回（换行、拆分、合并）与字符格式需要格式核心改造；窗口绑定仍缺 |
| A3 XLSX 公式 | A3 | 已接线并交叉验证 | 39 函数验证；许可审查完成（`deny.toml` 无需改动）；28 函数冻结并由 contract test 锁定；三态缓存写回已实现（`tiangong-formula`，354 测试全绿）；WPS 重开交叉验证通过（6 计算 + 1 未支持，`msrv 1.89` CI 全绿） | 增量重算；结构编辑后的引用翻译；微软 Excel 交叉验证 |
| A4 PPTX 画布 | A4 | 坐标映射与命中测试已落地 | `crates/tiangong-canvas` 16 条手算样例；组合子空间缩放解析；占位符报继承几何 | 静态画布渲染；旋转参与命中；版式占位符几何解析；多层组路径 |
| A5 Office 样本 | A5 | 样本库与自动检查已落地 | `tests/office-fixtures` 登记 2 份 DOCX（1 份 WPS 写出）+ SHA-256 + 6 条包结构/往返检查；三向闭环与 WPS COM 重开沿用旧证据（见 [AA](phase1-office-acceptance.md)） | 每格式 3 个（P1）/10 个（P3）样本；微软 Office 样本；图表/SmartArt/样式/批注覆盖；本机已无 WPS，无法补采 |
| A6 打包 | A6 | GUI 安装脚本已落地 | `tiangong-office.iss` + 程序化图标 + 构建包装；本机 ISCC 编译、静默安装、静默卸载全 exit 0，目录/快捷方式/卸载项清理干净（见 [AB](phase1-windows-installer.md)） | GUI 产物；干净 Win11 VM；签名策略；升级/回滚；发布 CI 产物 |

## 4. P0 判定口径

### 通过

同时满足：A1/A3/A6 的可验证部分全部产出证据；A2/A4 样本与边界明确；A5 建立许可合规样本清单；每项有 owner、输入版本、命令或步骤、结果、失败证据与未决风险。

**当前未达成**——A2 范围未定、A3 许可未决、A4 未开始、A6 无 GUI 产物。

### 条件通过（当前判定）

允许启动 P1 应用骨架，但对外声明必须逐项标注"技术可行""未验""未支持"。P0 的剩余项作为 P1 的进入条件继续逼近，不因启动 P1 而视为已通过。

### 失败

任一主路径不可行（GPUI 无法满足 IME/DPI、公式引擎许可不可用且无替代、真实样本暴露大规模兼容问题）时：缩小 Alpha 范围或调整排期。**不得以离线文档/接口草案替代 P0 通过**，也不得用合成测试替代真实 Office 结果。

## 5. 下一步执行顺序

1. **文档状态收敛**（本记录 + 修正 `phase1-desktop-release-plan.md:72`、`phase1-desktop-interface-rfc.md:100`、`docs/README.md:58`）。
2. **范围决策关闭**：DOCX 只承诺现有段落内编辑（已完成）；XLSX 冻结函数名单与三态缓存（已完成）；IronCalc 许可审查（已完成，`deny.toml` 无需改动）；PPTX 坐标映射（已完成，见 [X](X-canvas-coordinates.md)）。
3. **P1 骨架并行启动**：A1 Shell 决策层（已完成，见 [Y](Y-shell-commands.md)）、A2 DOCX adapter 与受限编辑集（已完成，见 [Z](Z-docx-adapter.md)）、A3 公式 adapter 与 contract tests（已完成，见 [W](W-a3-formula-adapter.md)）、A4 静态画布与命中测试（坐标与命中已完成，渲染未做，见 [X](X-canvas-coordinates.md)）、A5 样本采集（登记表与检查已落地，样本数量未达标，见 [AA](phase1-office-acceptance.md)）、A6 GUI 安装脚本（已完成，见 [AB](phase1-windows-installer.md)）。窗口层也已落地（`Ti.UI.1`）：应用状态机 `crates/tiangong-app` + GPUI 窗口 `apps/tiangong-desktop` + 文件对话框，见 [AC](AC-desktop-app.md)；剩余的是 IME/DPI/剪贴板/渲染的人工验收。
4. A0 独占根 `Cargo.toml`、`Cargo.lock`、应用入口与跨模块接口；依赖统一由 A0 合并，其他 agent 不改锁文件。

P1 退出条件见 [phase1-desktop-release-plan.md §4](phase1-desktop-release-plan.md) 与下文：

- GUI 能打开三种格式并显示统一错误。
- `Session` 的打开、保存、另存、dirty、失败重试状态正确。
- DOCX 只暴露已验证可写回的编辑集。
- XLSX 公式状态与缓存规则有自动化测试。
- PPTX 坐标、选择与只读对象有固定样例测试。
- 至少一组每格式真实 WPS 往返样本。
- CI 保持 Windows/Linux、Rust 1.89、licenses、advisories 全绿。

- P1 退出条件里的"GUI 能打开三种格式并显示统一错误""DOCX 只暴露已验证可写回的编辑集"已由 [AC](AC-desktop-app.md) 覆盖；XLSX/PPTX 目前只有占位视图，其编辑退出条件仍未达成。

## 6. Tests / Verified

本轮（A1 窗口层）在根工作区重跑：

- `cargo test --workspace --locked` → **497 passed, 0 failed**（436 + `tiangong-app` 58 + `tiangong-docx-adapter` 3）
- `cargo clippy --workspace --all-targets --locked -- -D warnings` → exit 0
- `cargo fmt --all -- --check` → exit 0
- `cargo +1.89.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked` → exit 0
- `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --locked` → exit 0
- `sh scripts/check-docs.sh` → 0 broken links

窗口工作区（`apps/tiangong-desktop`）：`cargo fmt --check`、`cargo clippy --all-targets -D warnings`、`cargo test`（4 passed）、`cargo build`、`cargo deny check licenses bans`（`bans ok, licenses ok`）全部通过；以一份真实 DOCX 启动进程存活 4 分钟、stdout/stderr 均 0 字节，但**没有截图**。

A2/A5/A6 轮次的记录保留如下（当时数字）：`cargo test` 436 passed（395 + A2 的 35 + A5 的 6）、`check-docs` 35 files / 195 links；Inno Setup 编译与静默安装/卸载全 exit 0（见 [AB](phase1-windows-installer.md)）。

## 7. Benchmarks

n/a — 决策记录，无运行时测量。

## 8. Known limitations

- A1 的真实 IME/DPI/剪贴板验收、A6 的干净 VM 安装无法由本记录替代；窗口层虽已可启动，但没有截图与人眼确认。
- 窗口层只有 DOCX 视图：XLSX/PPTX 打开后显示占位面板并拒绝编辑；文本一段一行、无换行无滚动；对话框阻塞；无撤销合并。
- `gui (windows)` CI job 首次运行未经验证：本机 MSVC 链接被 git-bash 的 `/usr/bin/link` 遮蔽，窗口的 MSVC 链接第一次由 CI 完成。
- XLSX 函数名单已冻结为 28 个并由 contract test 锁定；交叉验证仍只有一份 WPS 工作簿，微软 Excel 未验。
- A2 只覆盖段落内文本编辑；换行、拆分/合并、字符格式被显式拒绝，尚未实现。
- 微软 Office 侧完全没有样本与证据；本机也没有 WPS，无法补采。

## 9. Affected files

- 新增：`docs/workflows/phase1-p0-decisions.md`（本记录）。
- 修改：`docs/workflows/phase1-desktop-release-plan.md`（旧风险条目改为实测状态）。
- 修改：`docs/architecture/phase1-desktop-interface-rfc.md`（P0 spike 状态、已知限制）。
- 修改：`docs/README.md`（advisory/MSRV 旧描述、U 行状态）。
- 修改：`docs/workflows/phase1-p0-gates.md`（指向本决策记录）。
- 后续轮次（A2/A5/A6 落地）修改本记录的：§1 状态表、§2.1 可写范围、§2.5 样本现状、§3 A2/A5/A6 行、§5 第 3 步、§6 测试数字、§8 限制。
- 后续轮次（A1 窗口层落地）修改本记录的：§1 A1 行、§3 A1 行、§5 第 3 步、§5 退出条件附注、§6 测试数字、§8 限制。
