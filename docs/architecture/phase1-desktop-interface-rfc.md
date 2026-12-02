# RFC: Phase 1 桌面应用接口骨架

- Status: Draft（讨论用，不是 Rust API 承诺）
- Branch: `phase1-p0-offline`
- Baseline: `9c3cdb5`（`integration/phase3-gh`）
- Scope: 桌面壳与格式模块间的命令/事件、会话边界、错误/能力表示；不新增 crate，不引入 GUI 依赖。

## 1. 背景与目标

仓库现有 `tiangong-session::Session` 已负责打开、脏状态、保存、另存、重载和三格式导入器组合；它不是 UI 控件层，也不定义桌面命令队列。RFC 先规定适配器必须保持的行为，避免格式 agent 分别发明打开/保存/错误状态。

目标：

- Shell 只处理窗口、文件对话框、焦点、快捷键和视图布局。
- 格式 adapter 只处理视图模型与现有格式 crate 的命令映射。
- Session 是打开文件与持久化状态的权威来源。
- 不支持/只读能力要显式呈现，不能静默丢弃文件内容。

非目标：当前不选 GUI 框架、不决定线程模型、不实现完整分页/网格/幻灯片渲染，也不向外部用户承诺稳定 Rust ABI/API。

## 2. 现有接口事实

- `tiangong_session::Session::open(path)` 创建会话；`document()` 暴露 `SessionDocument`；`save()`/`save_as(path)` 持久化；`save_state()` 读取保存结果。
- 格式访问器分别为 `as_word()`、`as_spreadsheet()`/`as_spreadsheet_mut()`、`as_presentation()`/`as_presentation_mut()`。`commit_word_editor(Editor)` 合并 DOCX 编辑器状态。
- DOCX `Editor` 有 `EditCommand`、`apply`、`apply_batch`、`undo`/`redo`；内存段落拆分/合并不等于保真写回支持。保存前可能返回 `UnsupportedFidelityEdit`。
- XLSX 有 `EditableWorkbook`/工作表编辑 API；写入公式时当前丢弃缓存值，公式引用不随行列结构操作翻译。
- PPTX `PptxEditor` 提供限定的形状/幻灯片编辑 API；核心不渲染。
- 因而 RFC 提议 `Session + format adapter`，不再把不存在的 `DocumentSession` 当成现有类型。

## 3. 提议的概念边界（名称待实现时复核）

### 3.1 Shell → Session 命令

| 类别 | 概念操作 | 约束 |
| --- | --- | --- |
| 生命周期 | Open(path)、Close(session id)、Revert(session id) | 打开失败不得创建半有效 tab；关闭 dirty 会话先请求用户决策 |
| 持久化 | Save(session id)、SaveAs(session id, path) | Session 是成功/失败与最终路径的事实来源；失败保留内存修改 |
| 编辑历史 | Undo/Redo(session id) | 不支持的格式/命令由 adapter 禁用或返回有类型的“不支持” |
| 编辑 | FormatCommand(session id, typed command) | 不跨格式传裸 XML；按当前格式 capability 校验 |

### 3.2 Session → Shell 事件/状态快照

Shell 可观察 `SessionId`、格式、路径、dirty/clean、最近保存结果、警告、可用 capability。异步/同步传递方案待 GUI spike 决定；不要在 RFC 阶段假定 `Session` 为 `Send + Sync`。

- `Opened`：会话 ID、格式、路径、导入警告、初始能力。
- `Modified`：dirty 状态及可选的编辑范围/重绘提示。
- `SaveCompleted` / `SaveFailed`：目标路径或可呈现错误；失败不能清掉 dirty 状态。
- `CapabilitiesChanged`：当前文档可编辑操作集合。
- `RecoverableWarning` / `FatalError`：机器可判别错误类别 + 用户可读说明 + 可选恢复命令。

UI 不应只根据扩展名判断格式，也不应自行改变 Session 保存状态。

### 3.3 格式 adapter

待 P0 定稿具体 Rust trait。每种 adapter 负责：构造视图模型、把选择/输入转换为格式命令、提供 capability、返回影响区域/重绘提示；不得自行写包或绕过 Session 保存策略。Adapter 对只读结构和不支持编辑要返回可辨识状态，不用静默 `Ok(())`。

拟议职责：

- DOCX：段落/文本槽视图、选区映射、`EditCommand` 映射、撤销/重做；只有 fidelity writer 接受的编辑才显示为可保存能力。**已落地**：`crates/tiangong-docx-adapter` 实现这一层（`EditRequest`/`Refusal`/`EditCapabilities`，见 [Z](../workflows/Z-docx-adapter.md)）。**窗口层也已落地**：`crates/tiangong-app` 把按键、UTF-16 输入与组合期状态翻译成 `EditRequest`，`apps/tiangong-desktop` 只绘制 `App::view()` 的快照，规则与缺口见 [AC](../workflows/AC-desktop-app.md)。
- XLSX：稀疏单元格视图、选择区域、输入/填充命令、公式计算状态与错误/未计算标记。
- PPTX：画布对象/EMUs 到屏幕坐标的投影、选择和几何命令；核心结构以只读对象呈现。

## 4. 数据与错误不变量

1. 打开/保存/另存统一走 `Session`；界面不得把“已显示”当成“已保存”。
2. 文件格式由 OPC 内容检测；扩展名不符要显示警告，保存时遵从 Session 的扩展名校验。
3. 保存失败时保留 dirty 内容与错误信息，支持用户修复路径后重试。
4. 编辑命令有类型、目标 session 和结果；输入法 composition 未提交时不得提前拆成格式编辑事务。
5. Undo/Redo 的事务边界由格式 editor 定义；全局 UI 只路由，不自行复制文档快照。
6. 能力矩阵由 adapter 声明并由 UI 映射成可用/禁用/只读状态；错误信息不能依赖调试字符串解析。
7. 用户确认关闭/覆盖是 Shell 职责；原子保存与失败保留源文件是 Session/格式 writer 职责。

## 5. XLSX 公式缓存决策记录

- 已定首发函数数目：20–30 个基础函数，名单随 spike 的兼容性样例冻结。
- 提议写回规则：引擎成功求值的公式才写新的缓存值；超范围、错误或循环公式保留公式文本，丢弃不可信的陈旧 `<v>` 并标记“未计算”。编辑依赖单元格后，受影响公式必须重算或失效，不能沿用旧缓存。
- 该提议需 A3 通过可用引擎证明：支持引用/范围、依赖失效、错误值、循环引用、Excel/WPS 重新打开；如果当前核心不能表达缓存状态，需提出最小模型扩展后再动 UI。

## 6. 未决决策（P0 必须关闭）

| 决策 | 当前建议 | 验收证据 |
| --- | --- | --- |
| UI framework | GPUI 0.2.2 已构建通过（709 crate），IME 契约与中文渲染已验证；**窗口层已按此选型落地**（`apps/tiangong-desktop`，独立工作区），继续用 GPUI | 本机窗口构建/启动 4 分钟无 stderr、4 条窗口测试、`gui (windows)` CI job；Win11 真机 IME 候选窗、DPI、剪贴板仍待人工验收 |
| 事件/线程模型 | 用最小同步 adapter 打通；只有窗口卡顿测量证明需要时才异步化 | 输入与滚动响应基准、可取消的文件 I/O 设计 |
| DOCX 可写范围 | 已定：段落内文本编辑；换行、拆分/合并、字符格式由 adapter 显式拒绝 | 支持/拒绝样例、错误 UI、保存失败时源文件哈希不变；[Z](../workflows/Z-docx-adapter.md) 的 35 条测试 |
| XLSX 公式名单/缓存 | 按 §5；函数逐项冻结 | 真实 WPS/Excel 公式样例与计算一致性记录 |
| PPTX 坐标/层级 | 明确 EMU→逻辑像素→屏幕像素映射及旋转/分组策略 | 已知坐标 fixture、命中测试和重开结果 |
| 依赖/打包 | zip 9.0.5 + IronCalc 公式引擎 **已落地**；MSRV 1.89（`statrs 0.19.1` 下限）本机实测通过；安装器已用 Inno Setup 6.7.3 跑通 CLI 闭环 | 1.89 CI、依赖 license/advisory、Win11 VM 安装验收 |

## 7. 版本与兼容性

- 本 RFC 不改变 crate API；概念类型名不是已发布签名。
- `Session`、DOCX/XLSX/PPTX editor 现有行为和限制以各 crate 公共文档为准。
- 未来新增 adapter API 前须先确定所有权、错误枚举、会话 ID 生命周期、线程约束与 undo 事务边界，并为三格式写 contract tests。

## 8. Tests / Verified

- 已核对 `crates/tiangong-session/src/session.rs` 与 `lib.rs` 的真实方法/状态文档。
- 已核对 DOCX `Editor`/fidelity writer、XLSX 公式写入规则、PPTX 导出 API 与渲染边界。
- 此 RFC 本身无代码和运行时测试；实现它的 `crates/tiangong-app` 有 58 条测试（UTF-16 桥、组合期、保存、关闭策略、视图快照、按键表），窗口工作区另有 4 条按键翻译测试，见 [AC](../workflows/AC-desktop-app.md)。
- P0 判定为**条件通过**：A1/A3/A6 本机可验证部分已有证据，A2/A4/A5/A6 仍有未完成项，见 [P0 决策记录](../workflows/phase1-p0-decisions.md)。
- 已按 A3 spike 结果确认：IronCalc 可求值四则/引用/范围/错误/跨表，循环引用返回 `#CIRC!`（与 Excel 不同，须映射为"未计算"）；函数语义可行但许可与缓存模型未落地。

## 9. Benchmarks

n/a — 这是接口骨架，没有运行时实现。P0 UI/公式 spike 需补充可复现的延迟/渲染/重算基线。

## 10. Known limitations

- RFC 尚未批准为稳定 API，具体 enum/trait 的最终形态与异步方案仍可按实现反馈调整；`crates/tiangong-app` 与 `apps/tiangong-desktop` 是它的第一份实现。
- 窗口层已可构建、可启动，但**没有截图与人工验收**：文字渲染、光标位置、输入法候选窗位置、DPI 100/150/200、剪贴板往返都还没被人眼确认。
- 组合期状态在文档之外，提交才写文档；但组合串内部的选区（`new_selected_range`）未绘制，画成一整段下划线、光标在末尾。
- 对话框（打开/另存为/未保存确认）是 `rfd` 的阻塞调用，打开期间窗口不重绘；改非阻塞需要平台回调加一次重画。
- 文本视图一段一行、无软换行、无滚动，超长行被裁掉；上/下移动因此等于段落移动。
- 没有撤销合并：一次字符消息一条撤销事务，连续输入后 `Ctrl+Z` 只退一个字符。
- 公式许可（IronCalc 依赖图的 `BSL-1.0` 等）与缓存三态模型未落地，公式功能暂时只能只读/未计算。
- PPTX 画布坐标映射与命中测试尚未开始；占位符无自有 `<a:xfrm>`，对其设置几何会返回 `Unsupported`。

## 11. Affected files

- 新增：`docs/architecture/phase1-desktop-interface-rfc.md`（本文档）。
- 后续实现轮次修改本文档：§3.3 DOCX 条、§6 UI framework 行、§8 Tests、§10 Known limitations。
