# Phase 1 P0 闸门工作流

- Status: in progress（**判定为条件通过**，范围与剩余证据已冻结在 [phase1-p0-decisions.md](phase1-p0-decisions.md)；spike 执行记录见 [phase1-p0-spikes.md](phase1-p0-spikes.md)）
- Branch: `phase1-p0-offline`
- Baseline: `aee81b9`（远端 CI 全绿）
- Scope: P0 预检、范围决策、接口骨架和六项 spike 验收定义；实际的 A1/A3/A5/A6 spike 结果单独记录在 `phase1-p0-spikes.md`。

## Problem / Scope

P0 需要验证桌面 GUI、公式计算、Office 互通和 Windows 安装。当前开发机无法从 crates.io 获取新依赖，且没有打包工具；直接把“今天可开始 spike”写成事实会造成错误排期。本工作流先完成可离线工作，逐项记录阻塞与恢复条件。

## 当前前置条件

| 项目 | 状态与证据 | 影响 |
| --- | --- | --- |
| crates.io | 已恢复：`cargo search gpui` 返回 `gpui = "0.2.2"`，`cargo info gpui` 成功下载；`curl https://crates.io/api/v1/crates/gpui` 返回 403 属 API 限流，不影响 registry | GUI 与公式 crate 可获取，A1/A3 spike 已执行 |
| 本地 crate 缓存 | 611 个 crate 的快照已过期；本次 A1 探针解析到 709 个 crate、A3 探针 90 个，均在线拉取成功 | 依赖不再是阻塞项 |
| Rust 工具链 | 本机已装 1.89 GNU 与 stable；`cargo +1.89.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked` 通过 | 无（本机可复现） |
| 打包工具 | Inno Setup 6.7.3 已装（`C:\Users\Administrator\AppData\Local\Programs\Inno Setup 6\ISCC.exe`）；`makensis`、`signtool`、`wix` 仍不在 PATH | A6 安装器可构建并已跑通安装/卸载；签名仍缺 |
| ZIP | workspace 已锁 `zip 9.0.5`，远端 advisory 扫描 `advisories ok` | ZIP 不再是阻塞项 |

以上为 2026-12-02 晚会话实测；详细的 spike 命令、版本、哈希与失败边界见 [phase1-p0-spikes.md](phase1-p0-spikes.md)。

## 已锁定决策

- XLSX 首版限定为 20–30 个基础函数，不承诺完整 Excel 公式兼容。
- ZIP 升级目标为 `9.0.5`，接受其 MSRV 下限并将工作区声明升至 Rust `1.88`；A3 接入 IronCalc 后再升至 `1.89`（`statrs 0.19.1` 的硬下限）；与 P0 离线工作并行。
- 未支持公式保留公式文本，并在应用中标为未计算；缓存值写回规则需与计算器语义共同定稿。建议：只有本应用重新计算得到的有效结果才写缓存；未计算公式保留原公式、丢弃可能陈旧的 `<v>`，并请求 Excel/WPS 打开时重算。此规则需覆盖依赖变化、错误值与循环引用测试。

## 六项 spike 与验收

| ID | 工作 | 现在可做 | 完成验收（网络/工具恢复后） |
| --- | --- | --- | --- |
| A1 桌面壳/GPUI | 记录依赖阻塞，维护最小窗口测试矩阵 | 冻结设备、输入法、DPI、键盘/焦点与剪贴板场景 | 干净 Windows 11 x64 构建启动；中文 IME 组合输入、选择/复制粘贴、焦点往返、DPI 缩放及打开/保存对话框逐项通过并附录屏/日志 |
| A2 DOCX 写回 | 用现有核心核对结构编辑与保真闸门 | 覆盖拆分、合并、撤销/重做、同数段落身份变化；定义第一版可写回编辑集 | 写回支持的编辑样本能在 WPS Writer 与 Word 重开；被拒编辑返回明确错误且原文件字节不变；不把 in-memory split/merge 当作已支持持久化 |
| A3 XLSX 公式 | 形成候选引擎、许可/MSRV/体积/语法对比；无需先装引擎 | 定义 20–30 函数候选、运算符、依赖图、错误值和缓存决策 | 引擎可离线/可重复构建；算术、引用、范围、支持函数、循环与错误样例通过；支持公式缓存为新计算值，未支持公式保留公式文本、无陈旧缓存并标未计算；WPS/Excel 重开一致 |
| A4 PPTX 画布 | 梳理现有 `PptxEditor` API 与 EMU 坐标边界 | 记录选择、层级、只读对象及命中测试输入输出契约 | Windows 画布能绘制真实样本；选中/移动/缩放/文本编辑/替图坐标正确；只读对象不被破坏，保存后 WPS/PowerPoint 重开 |
| A5 Office 样本 | 可离线建立来源登记表、许可字段、验收模板 | 为 DOCX/XLSX/PPTX 各列出至少 10 个 WPS/Office 来源样本的取得人、版本、许可与覆盖维度 | 样本可合法留存/分发或有外部验收步骤；记录原件哈希、打开/编辑/保存链路、WPS 与 Microsoft Office 重开结果；缺样本明确列为发布缺口 |
| A6 Windows 打包 | 定义候选安装格式、工具链来源与干净 VM 步骤 | 记录缺失命令和可用 GitHub runner；不在本机假报安装器通过 | 在干净 Win11 VM 安装、启动、打开/保存样例、卸载、升级/回滚通过；产物来源、签名策略、版本、日志位置可追溯 |

### P0 退出条件

- A1、A3、A6 的阻塞解除，至少完成可复现技术 spike；A2/A4 样本验证覆盖明确；A5 建立许可合规样本清单。
- 决定 XLSX 缓存与未计算标记规则，并将其写入接口 RFC 与兼容性说明。
- 每项有 owner、输入版本/工具、命令或手工步骤、结果、失败证据与未决风险。
- 任一主路径不可行时，缩小 Alpha 范围或调整排期；不能以离线文档/接口草案替代 P0 通过。

## Approach

先做不需要新增 crate 的范围与接口工作，再做已缓存依赖允许的 ZIP 迁移；网络恢复后按 A1/A3/A6 的依赖顺序执行真实 spike。所有 spike 使用独立分支或 worktree；共用清单由集成负责人维护。离线完成项和待外部环境项分别登记，避免将计划状态误报为通过。

接口草案见 [桌面接口 RFC](../architecture/phase1-desktop-interface-rfc.md)；总排期见 [第一阶段桌面发布计划](phase1-desktop-release-plan.md)。

## Compatibility

- 本工作流只添加决策/验收文档，不改变现有 Rust API、格式或文件保存行为。
- 已确认的 DOCX 行为边界：`Editor` 支持内存段落结构编辑；`FaithfulSource::render_parts` 仅接受导入段落数量及身份顺序不变，超出时返回 `DocxError::UnsupportedFidelityEdit`。
- 已确认的 XLSX 行为边界：写公式时移除已有缓存值；公式文本不随行列插入/删除翻译。
- DOCX/XLSX/PPTX UI 与缓存规则均未实现。

## Tests / Verified

| 检查 | 结果 |
| --- | --- |
| 代码 API 核对 | 已读 `crates/tiangong-docx/src/editor.rs`、`fidelity.rs`、`docx.rs`、`crates/tiangong-xlsx/src/edit.rs`、`crates/tiangong-pptx/src/lib.rs`、`crates/tiangong-session/src/lib.rs` |
| crate 与工具链可用性 | Inno Setup 6.7.3 已装；`rustup toolchain list` 已有 1.89 GNU；见上文表 |
| A1 GPUI 窗口 | 已执行：709 crate 构建通过，窗口 `hasWindow=True`，中文标题与占位文字渲染正确，8 条组合输入单测通过 |
| A3 公式语义 | 已执行：`ironcalc 0.9.1` 算术/引用/范围/IF/`#DIV/0!`/`#NAME?`/依赖重算全部符合预期 |
| A5 样本 | 已执行：3 个合成 DOCX 样本落盘并记录哈希；真实样本仍只有 1 个 WPS 往返 |
| A6 打包 | 已执行：Inno Setup 编译、静默安装、运行 CLI、静默卸载全部 exit 0 |
| Rust 1.89 验证 | 本机安装 1.89 GNU 并通过 `check --workspace --all-targets --locked` |
| Office 互通 | 仅 WPS 侧 DOCX 往返；Word 与 XLSX/PPTX 真实样本未执行 |

详细命令与输出见 [phase1-p0-spikes.md](phase1-p0-spikes.md)。

## Benchmarks

n/a — 本工作流记录阶段门槛与接口，不含运行时实现；桌面响应与公式性能须在对应 spike 使用固定样例测量。

## Known limitations

- 这份工作流不是 P0 通过证明；A1/A3/A6 只证明了技术可行，产品实现尚未开始。
- A3 的 20–30 函数名单、公式缓存语义与引擎仍需用具体样例和授权许可作最终确认；引入 `ironcalc` 前需把 `BSL-1.0` 加入 `deny.toml`。
- Office 真实样本严重不足（DOCX 1 个 WPS 往返、XLSX/PPTX 0 个），干净 Win11 VM 与真实 Word 未执行。
- 安装包未签名，SmartScreen 与升级/回滚路径未验证。
- zip 6 条旧 advisories 已由 `zip 9.0.5` 清除，远端 advisory job 报 `advisories ok`。

## Affected files

- 新增：`docs/workflows/phase1-p0-gates.md`（本工作流）。
- 新增：`docs/architecture/phase1-desktop-interface-rfc.md`（接口骨架）。
- 修改：`docs/workflows/phase1-desktop-release-plan.md`（纠正 API 描述与 P0 前提）。
- 修改：`docs/README.md`（索引状态及入口）。
