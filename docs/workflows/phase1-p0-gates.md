# Phase 1 P0 闸门工作流

- Status: in progress（离线范围冻结可推进；在线技术 spike 受本机网络/工具限制）
- Branch: `phase1-p0-offline`
- Baseline: `9c3cdb5`（`integration/phase3-gh`）
- Scope: P0 预检、范围决策、接口骨架和六项 spike 验收定义；不包含 GUI/公式 crate 安装，也不伪称 spike 已通过。

## Problem / Scope

P0 需要验证桌面 GUI、公式计算、Office 互通和 Windows 安装。当前开发机无法从 crates.io 获取新依赖，且没有打包工具；直接把“今天可开始 spike”写成事实会造成错误排期。本工作流先完成可离线工作，逐项记录阻塞与恢复条件。

## 当前前置条件

| 项目 | 状态与证据 | 影响 |
| --- | --- | --- |
| crates.io | 用户于 2026-12-02 实测 `cargo search gpui` 与 `curl https://crates.io/api/v1/crates/gpui` 均因 `schannel: failed to receive handshake` 失败；GitHub API 可达 | crates.io 新 crate 获取被阻塞；GitHub 可达不代表 crate registry 可达 |
| 本地 crate 缓存 | 用户清点 611 个 crate；无 GPUI、winit、egui、wgpu、slint、iced、rhai、evalexpr 等 GUI/公式 crate | GPUI 与公式引擎的真实依赖构建 spike 暂停 |
| Rust 工具链 | 本机 `rustup toolchain list` 仅见 stable 与 1.85 的 Windows GNU/MSVC 工具链；zip 9.0.5 缓存元数据声明 `rust-version = 1.88` | 依赖适配可在 stable 上继续；本机 MSRV 1.88 实测暂不可做，必须由安装 1.88 的环境/CI 验证 |
| 打包工具 | 用户核对 `iscc`、`wix`、`makensis`、`signtool` 均不在 PATH；本机复查未发现这些命令 | 本机安装器构建/签名 spike 暂停；可先定义包格式和 VM 验收脚本 |
| ZIP | `zip-9.0.5` 位于本机 Cargo registry cache | 不依赖 crates.io，可开始 ZIP 迁移；迁移不代表 GUI spike 已解除阻塞 |

以上网络失败和缓存盘点为用户提供的 2026-12-02 现场证据；工具链、zip 源码缓存为本轮本机复查。恢复网络/工具后须重新核对状态，不沿用旧阻塞标记。

## 已锁定决策

- XLSX 首版限定为 20–30 个基础函数，不承诺完整 Excel 公式兼容。
- ZIP 升级目标为 `9.0.5`，接受其 MSRV 下限并将工作区声明升至 Rust `1.88`；与 P0 离线工作并行。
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
| crate 与工具链可用性 | 已核对 zip 9.0.5 缓存、`rustup toolchain list`、安装器命令；结果如上 |
| crates.io 请求 | 本工作流未重试联网；引用用户提供的失败输出，防止对已知故障重复发请求 |
| Windows GUI/安装 spike | 未执行：依赖未缓存、registry TLS 失败、安装器命令缺失 |
| Rust 1.88 验证 | 未执行：本机未安装该 toolchain，留待可联网环境/CI |
| Office 互通 | 未执行：无 GUI spike/真实样本验收证据 |

## Benchmarks

n/a — 本工作流记录阶段门槛与接口，不含运行时实现；桌面响应与公式性能须在对应 spike 使用固定样例测量。

## Known limitations

- 这份工作流不是 P0 通过证明；阻塞状态会随网络、toolchain、安装器变化而变。
- A3 的 20–30 函数名单、公式缓存语义与引擎仍需用具体样例和授权许可作最终确认。
- Office 样本许可、Windows 干净 VM 与真实 WPS/Office 结果尚无记录。
- zip 升级需另行代码适配与测试；本文件不把 6 条 advisories 视为已修复。

## Affected files

- 新增：`docs/workflows/phase1-p0-gates.md`（本工作流）。
- 新增：`docs/architecture/phase1-desktop-interface-rfc.md`（接口骨架）。
- 修改：`docs/workflows/phase1-desktop-release-plan.md`（纠正 API 描述与 P0 前提）。
- 修改：`docs/README.md`（索引状态及入口）。
