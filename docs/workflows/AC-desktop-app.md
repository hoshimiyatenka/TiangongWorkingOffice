# AC — 桌面 app crate：应用层状态机与 GPUI 窗口

- Status: complete（窗口层首次落地；IME/DPI/剪贴板与对话框仍有明确缺口）
- Branch: `phase1-p0-offline`
- Baseline: `9a9b49f`
- Scope: 新增 `crates/tiangong-app`（工作区成员，无 GUI 依赖）与 `apps/tiangong-desktop`（独立工作区，GPUI 0.2.2），并给 `tiangong-docx-adapter` 增加一个 `EditRequest::ExtendTo`。不改动 `tiangong-docx`、`tiangong-session`、`tiangong-shell` 的公开 API。

## Problem

到 `9a9b49f` 为止，仓库有四种彼此独立的"半成品"：`Session` 管文件、`Shell` 管标签与关闭策略、`DocxAdapter` 管光标与可保存编辑集、`tiangong-cli` 管命令行。它们全部无 GUI 依赖，也全都没有被任何窗口调用过。剩下的是窗口层，而窗口层要回答的问题和下面三层不一样：

1. **文本输入不是按键。** Windows 上字符通过 `WM_CHAR` 送来，输入法通过 `WM_IME_COMPOSITION` 送来一串不断变化的组合串（`n`→`ni`→`nih`→`nihao`），最终才 `GCS_RESULTSTR` 提交一个字。平台用的是 UTF-16 码元偏移，模型用的是扩展字素簇。
2. **组合期不能写文档。** 每敲一个拼音字母就写一次文档，会得到"一个汉字背后二十条撤销记录"，而且用户取消候选词时那些字符已经进了文档。
3. **窗口不该自己判断能不能改。** 如果窗口直接调 `Editor`，删除跨段选区这一步就会绕过 adapter 的拒绝，把失败推迟到保存时才炸。
4. **这些规则必须能测。** 一个把逻辑写进 `render`/`paint` 的窗口，只能靠人眼验收；而"撤销之后脏标记对不对""拒绝的编辑有没有污染文件"这类问题恰恰是自动化能覆盖的。

所以问题不是"画一个窗口"，而是：**把窗口需要判断的一切搬进一个可以 `cargo test` 的层，让窗口只剩下绘制、按键转发和平台输入契约。**

## Approach

### 分层与所有权

| 层 | Crate | 回答 | 能否脱离窗口测试 |
| --- | --- | --- | --- |
| 文件 | `tiangong-session` | 一个文档：格式、脏标记、保存结果 | 是 |
| 标签 | `tiangong-shell` | 打开了哪些文件、能否关闭、按格式派生能力 | 是 |
| 光标 | `tiangong-docx-adapter` | 光标/选区、可保存编辑集、拒绝语义 | 是 |
| **应用** | `tiangong-app`（新增） | 标签栏内容、文本面板内容、按键翻译、UTF-16 桥、组合期状态 | 是（58 条测试） |
| 窗口 | `apps/tiangong-desktop`（新增） | 绘制、按键转发、`handle_input`、文件对话框 | 否 |

窗口层只有约 900 行，其中没有一个"能不能改"的判断：它调用 `App::command`，模型返回 `Effect`，窗口按 `Effect` 去开对话框或重画。这条边界是这次改动的核心，也是它值得单独写一份报告的原因。

### 为什么窗口是独立工作区

根 `deny.toml` 的许可白名单是逐包枚举出来的，并且明确写着 BSD-2-Clause、BSD-3-Clause、ISC、MPL-2.0 "刻意不在列表里，加进来必须是一次显式复核"。GPUI 0.2.2 在 Windows 目标下的依赖图（`cargo metadata --filter-platform x86_64-pc-windows-gnu`）是 **489 个包**，其中 BSD-3-Clause 8 个、BSD-2-Clause 4 个、ISC 3 个、CC0-1.0 1 个、MPL-2.0 3 个（`dwrote` 是 Windows 文字栈的 DirectWrite 绑定，`cbindgen`/`option-ext` 经全特性解析进入）。

把这套图塞进根工作区会有三个后果：核心 crate 的许可审计面被 GUI 依赖撑开；`cargo test --workspace` 从 3 秒变成需要链接一个 700 包的图形栈；Linux CI 需要 X11/Wayland 系统库。因此窗口单独成一个工作区（`apps/tiangong-desktop/Cargo.toml` 里带 `[workspace]`），拥有自己的 `Cargo.lock`、自己的 `deny.toml`（允许 BSD 系与 MPL-2.0，理由写在文件头）和自己的 CI job（`gui (windows)`，只在 Windows 跑）。

根工作区的许可图与测试面因此**与 `9a9b49f` 完全一致**，唯一变化是多了一个不依赖第三方包的新成员。窗口层用 `cargo deny --manifest-path apps/tiangong-desktop/Cargo.toml --config apps/tiangong-desktop/deny.toml check licenses bans` 单独审计，本机结果 `bans ok, licenses ok`。

### `tiangong-app`：窗口要的东西，全在这里

`App` 持有 `Shell`、活动标签、每个 Word 标签的 `DocxPane`，以及一条 `Notice`（状态栏那一行）。

```rust
pub fn open(&mut self, path: impl AsRef<Path>) -> Result<SessionId, OpenError>;
pub fn command(&mut self, command: Command) -> Effect;
pub fn can(&self, command: Command) -> bool;
pub fn view(&self) -> AppView;   // 拥有全部字符串的快照
```

`Effect` 是模型向窗口求助的唯一通道：`PickOpen`、`PickSaveAs`、`DecideClose` 三种。模型没有对话框，也永远不会有；它只报告"我需要用户回答"，窗口用 `rfd` 回答，再调回 `App::open`/`save_as`/`resolve_close`。

`Command` 是数据而不是闭包：25 个变体（打开/保存/另存/关闭/切标签/重载/撤销/重做/全选/选段/八个光标动作/退格/删除/回车/粗体/斜体/下划线）。`can()` 决定工具栏是否置灰，`command()` 执行。两者共用同一张表，因此"按钮能点但点了没反应"这种不一致在类型层面就写不出来，测试逐条断言。

### UTF-16 桥

`text` 模块把三个坐标系接起来，全部是全域函数（越界一律夹取，不返回错误）：

| 转换 | 函数 | 边界行为 |
| --- | --- | --- |
| 字符串 UTF-16 长度 | `utf16_len` | `中文` 是 2，`😀` 是 2（不是 1 个字符、不是 4 个字节） |
| 字素前缀 → UTF-16 | `grapheme_prefix_utf16` | 超过长度夹到末尾 |
| 字素前缀 → 字节 | `grapheme_prefix_byte` | 渲染器按字节定位光标 |
| UTF-16 → 字素 | `utf16_to_grapheme` | 落在代理对中间时**向下取整到字素起点**，不切开字符 |
| 段落 ↔ 扁平偏移 | `locate` / `offset_of` | 段落分隔符那一个码元算下一段的开头 |
| 区间切片 | `utf16_slice` | 端点夹到字符边界 |

"向下取整"这条是刻意的：`a😀b` 里选中 `2..3` 切开了代理对，模型把它当成整个 emoji 替换，而不是留下半个非法字符。测试 `a_range_inside_a_surrogate_pair_rounds_to_the_character` 断言替换后是 `aZb`。

### 组合期：文本放在文档外面

`DocxPane` 持有 `DocxAdapter` 加一个可选的 `Composition { selection, text }`。组合期间：

- 文档字节、撤销栈、脏标记**一个字都不动**；
- `display()` 返回"文档 + 拼在插入点的组合串"，渲染器画的是这个；
- `marked_utf16()` 返回组合串在显示文本里的区间，渲染器给它加下划线；
- 提交（`replace_text_in_range`）时才把最终文本写进文档，取消（空组合串）则什么都不写。

Windows 的调用序列被逐步对上：`replace_and_mark_text_in_range(None, comp_string, caret)` 是"用新串替换整个组合串"，`replace_text_in_range(None, result)` 是提交，`replace_text_in_range(None, "")`（`WM_IME_COMPOSITION` 的 `lparam == 0`）是"没有组合串"。

最后一条有个坑：按字面语义，"用空串替换选区"会**删掉用户的选区**。Windows 在"当前没有组合"时也会发这条消息，照字面实现会让用户选中一段文字后被一次输入法事件清空。因此空提交被实现为"只清组合状态"：不删任何东西，测试 `an_empty_commit_does_not_delete_the_selection` 断言选区仍在。

### 视图快照

`App::view()` 返回 `AppView { tabs, toolbar, pane, status }`，全部是拥有所有权的 `String`/`Range`。两个理由：

1. 窗口可以在模型的可变借用之外绘制（`render` 里先取快照，再在闭包里改模型）；
2. 测试可以断言"改模型之后，之前取的快照没变"（`the_view_snapshot_owns_its_text`），这条同时证明了没有隐藏的 `Rc` 共享状态。

`ParagraphView` 里的偏移是**段落内字节偏移**，因为整形后的行按字节索引；字素与 UTF-16 的换算在模型里做完了，渲染器不做算术。组合串的下划线也在这里给出（`marked`），渲染器只负责把一段文本拆成 3 个 run。

### 窗口层做了什么

`apps/tiangong-desktop`：

- `Desktop`（一个 GPUI entity）：实现 `Render`、`Focusable`、`EntityInputHandler`。
- `EditorElement`：自定义 `Element`。`paint` 里调用 `window.handle_input(&focus_handle, ElementInputHandler::new(bounds, entity), cx)` —— 这是让字符消息、输入法与候选窗找到模型的唯一入口；同时把整形出来的 `ShapedLine` 与 bounds 回写给 `Desktop`，供点击命中与候选窗定位使用。
- 一行一段、固定行高：`y / LINE_HEIGHT` 就是段号，点击只需一次 `line.index_for_x`。没有实现换行，所以上/下移动等于段落移动，这一点在模型里也是这么写的（`move_vertically`）。
- 按键：`Ctrl+S/Shift+S/O/W/Z/Y/A/B/I/U`、`Ctrl+Home/End`、方向键（`Shift` 扩选）、`Home/End`、`Backspace/Delete/Enter`；`Ctrl+V/C/X` 走剪贴板。按键翻译在 `keys.rs`，把 `Keystroke` 的字符串键名映射成模型的 `KeyPress`，有 4 条测试。
- 对话框：`rfd` 的原生打开/另存为/未保存确认。**都是阻塞调用**，对话框打开期间窗口不重绘。

### 新增 `EditRequest::ExtendTo`

adapter 原本只有 `SetSelection`（整段替换选区，`anchor` 归 `None`）与 `Move`（相对移动，只有左右和段首段尾）。但窗口需要两种"绝对目标"：指针拖选（从按下的点拖到当前点）与上下移动（渲染器知道下一行把光标放在哪）。

用 `SetSelection` 表达会丢掉固定端：拖选第二次报告位置时，`SetSelection` 把上一个终点当成新的锚点，选区会从头开始。因此新增 `ExtendTo(TextPosition)`：保留 `anchor`，只移动 focus。三条测试覆盖扩展、越界拒绝、以及"连续两次扩展方向不变"。

同时修正了 `Motion` 的文档注释：上/下不在这里实现，是因为它们需要整形结果，由窗口用 `ExtendTo`/`SetSelection` 回报绝对位置。

## Compatibility

- 根工作区 `members` 从 9 项变为 10 项；`Cargo.lock` 只增加 `tiangong-app` 自身。
- `tiangong-app` 运行时不引入第三方包：依赖 `tiangong-shell`/`tiangong-docx`/`tiangong-docx-adapter`/`tiangong-session` 与已在图里的 `unicode-segmentation 1.12.0`；dev-dependencies 用工作区已有的 `tempfile`、`zip`。
- `EditRequest` 是公开枚举、非 `#[non_exhaustive]`：新增 `ExtendTo` 对 0.1.0 未发布版本不构成破坏，但下游若有穷尽 `match` 需要加一条分支。
- `tiangong-docx`、`tiangong-session`、`tiangong-shell` 的公开 API 未改动；`Editor` 的行为未改动。
- 保存语义不变：所有写入仍走 `Session::save`/`save_as`。窗口在保存前把面板的 `Editor` 快照提交进 session（`commit_pane`），撤销栈因此保留在 pane 一侧。
- 根 `deny.toml` 未改一个字符；根 CI 的四个 job 的检查内容未变（`check` 的成员列表自动包含新 crate）。

## Tests

### 工作区（根）：497 passed

436（`9a9b49f` 基线）+ 58（`tiangong-app`）+ 3（`tiangong-docx-adapter` 的 `ExtendTo`）。

`crates/tiangong-app/src/text.rs`（10 条）：UTF-16 与字节/字符的差别、国旗序列（1 个字素 4 个码元）、组合符、切片端点、扁平化、分隔符归属、越界夹取、空文档、以及"每个码元偏移落在最近的可写位置"（只有字素边界必须往返成功）。

`crates/tiangong-app/src/keymap.rs`（6 条）：`Ctrl+S/Shift+S/Z/Y/A/O/W`、`Shift` 把移动变成扩选、`Ctrl+Home/End` 到文档两端、`Alt` 留给平台、未映射键不被吞。

`crates/tiangong-app/tests/app.rs`（42 条）：全部通过 `App` 公开命令面驱动真实文件。

| 组 | 数量 | 覆盖 |
| --- | --- | --- |
| 打开与标签 | 6 | Word 建面板；XLSX/PPTX 显示占位且拒绝按键；打开失败不建标签；标签循环与单标签不循环；关闭后焦点转给邻居；空应用的状态与工具栏 |
| 输入与拒绝 | 6 | 插入并置脏；字符消息里的换行被拒且文件不变；回车被拒并说明原因；段首退格被拒；段内退格删一个字素；跨段选区替换被拒 |
| UTF-16 桥 | 4 | 精确替换码元区间；星平面字符；代理对中间取整；选区与反向标记 |
| 组合期 | 6 | 组合期不写文档但可见；每次更新替换上一串；组合期不置脏；提交只写一次；取消不写；组合覆盖选区后提交替换选区；`unmark` 保留字符 |
| 保存 | 5 | 保存写入并清脏；组合后保存只写提交文本（重开验证）；另存为改路径且拒绝异扩展名；保存后撤销栈仍在；重载重建面板并清历史 |
| 关闭策略 | 4 | 修改后关闭先问；保存后关闭写入文件；取消保留编辑；无待决时的关闭回答不做任何事 |
| 视图 | 6 | 工具栏置灰项与提示；状态栏光标与脏标记；跨段选区每行一段高亮；空选区不高亮；快照拥有文本；空应用 |
| 按键 | 3 | 快捷键表到达正确命令；`Ctrl+Z/Y` 走完整链路；工具栏的打开/另存为向窗口要对话框 |

`crates/tiangong-docx-adapter/tests/adapter.rs` 新增 3 条：`extending_to_a_position_keeps_the_anchor_where_it_was`、`extending_past_the_document_is_refused_without_moving_the_selection`、`a_vertical_motion_expressed_as_an_extension_keeps_the_direction`（38 条）。

实现过程中被测试抓到的两个真问题：`locate` 最初在"偏移落在代理对中间"时返回前一个边界导致 `offset_of` 无法往返（改为断言"只有字素边界必须往返、其余只允许向前收敛"）；以及 `a_vertical_motion_expressed_as_an_extension_keeps_the_direction` 里我自己写错的期望值——第二次 `ExtendTo` 应该移动 focus 而不是保持选区，测试按错误期望失败后按真实语义改写。

### 窗口 crate：4 passed

`apps/tiangong-desktop` 的 `keys.rs` 有 4 条测试（命名键、单字符、无法识别的键、三个修饰键齐全时 `Ctrl+Shift+S` 到达 `SaveAs`）。渲染、输入法候选窗、DPI 与指针没有自动化测试：它们需要一个显示设备，本机 CI 也没有。

## Benchmarks

n/a。窗口层没有做性能测量。可以确认的是：

- debug 构建产物 `target/debug/tiangong-office.exe` 约 525 MB（GPUI 的 debug 符号占绝大部分），`cargo build` 在本机增量 6 秒左右、全量约 3 分钟（MinGW GNU + 链接 shim）。
- 每帧 `App::view()` 会克隆全部段落文本；文档在 alpha 范围（数千段）内没有观察到卡顿，但没有量化。滚动、虚拟化与增量整形都还没做。

## Validation

```
cargo test --workspace --locked                                   497 passed, 0 failed
cargo clippy --workspace --all-targets --locked -- -D warnings    exit 0
cargo fmt --all -- --check                                        exit 0
cargo +1.89.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked   exit 0
RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --locked            exit 0
sh scripts/check-docs.sh                                          36 files, 214 links, 0 broken
```

窗口工作区（`apps/tiangong-desktop`，独立 `Cargo.lock`）：

```
cargo fmt --all -- --check                     exit 0
cargo clippy --all-targets --locked -- -D warnings   exit 0
cargo test --locked                            4 passed, 0 failed
cargo build                                    exit 0（MinGW GNU + 链接 shim）
cargo deny --manifest-path ... --config ... check licenses bans    bans ok, licenses ok
```

运行时验证：以 `tests/office-fixtures/docx/tiangong-rich-source.docx` 为参数启动 `tiangong-office.exe`，进程存活 4 分钟，标准输出与标准错误均为 0 字节（窗口创建失败会在 `open_window` 的 `expect` 处 panic）。**没有取得截图**：本机的截图手段（`Add-Type` 与 `Reflection.Assembly::LoadWithPartialName`）都被安全策略拒绝，因此"窗口真的画出了文字"这一条仍属人工验收。

远端验证：`44843a8` 的 CI 六个 job 全绿，含首次运行的 `gui (windows)`（MSVC 链接、4 条测试、GUI 许可检查均通过，16 分 09 秒）。这是这个 crate 第一次在 MSVC 上链接成功。

Windows 本地跑根工作区需要 `RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`。

## Known limitations

- **没有截图与人工验收。** 窗口能否启动、进程是否稳定已经验证，但文字渲染、光标位置、滚动、DPI 缩放、输入法候选窗位置都还没被人眼确认。`bounds_for_range` 返回的是光标框而不是被查询区间的框，候选窗会跟着光标走。
- **对话框是阻塞的。** `rfd` 的原生对话框在 UI 线程上同步等待，打开期间窗口不重绘。非阻塞需要平台回调 + 一次重画，还没做。
- **没有换行与滚动。** 一段一行、超长行被裁掉（`overflow_hidden`），没有横向滚动条，也没有软换行。上/下移动等于段落移动，正是这个渲染假设的直接后果。
- **没有撤销合并。** 每个字符一条撤销事务（`WM_CHAR` 一次一条），连续输入后按 `Ctrl+Z` 只能退一个字符。docx `Editor` 没有 typing coalescing。
- **XLSX/PPTX 只有占位。** 打开、保存、另存为可用，编辑不可用。这是 P1 范围闸门的既定边界。
- **仅 Windows。** 依赖 Windows 的 `WM_CHAR`/`WM_IME_*` 路径与 DirectWrite 字体；Linux/macOS 需要各自的输入后端与平台库，CI 也没配。
- **CI 的 `gui` job 只有一次绿色记录。** 本机只有 MinGW GNU 工具链可用（MSVC 的 `link.exe` 在 git-bash 里被 `/usr/bin/link` 遮蔽），所以这个 crate 的 MSVC 链接第一次是在 runner 上完成的：`44843a8` 的运行 6 个 job 全绿，`gui (windows)` 用时 16 分 09 秒。前两次失败都出在许可步骤的接线而不是代码——`cargo-deny-action` 是 Docker action，Windows runner 拒绝运行；改成本地二进制后，相对 `--manifest-path` 又被工作目录叠成双份。两处修法与日志见 [Q](Q-ci.md)。
- **组合串内的选区未绘制。** `replace_and_mark_text_in_range` 的 `new_selected_range` 被忽略，组合串画成一整段下划线、光标在其末尾。

## Affected files

- `crates/tiangong-app/Cargo.toml`、`src/lib.rs`、`src/text.rs`、`src/pane.rs`、`src/keymap.rs`、`src/notice.rs`、`src/view.rs`、`tests/app.rs`（新增）
- `apps/tiangong-desktop/Cargo.toml`、`Cargo.lock`、`deny.toml`、`src/main.rs`、`src/desktop.rs`、`src/editor.rs`、`src/keys.rs`、`src/dialog.rs`（新增，独立工作区）
- `crates/tiangong-docx-adapter/src/lib.rs`（新增 `EditRequest::ExtendTo` 与 `extend_to`）、`tests/adapter.rs`（+3 条）
- `Cargo.toml`（`members` 增加 `crates/tiangong-app`）、`Cargo.lock`
- `.gitignore`（忽略 `apps/tiangong-desktop/target/`）
- `.github/workflows/ci.yml`（新增 `gui (windows)` job；头部注释由"三个 crate"改为"十个 crate + 独立 GUI 工作区"）
- `docs/README.md`、`docs/architecture/compatibility-matrix.md`、`docs/architecture/phase1-desktop-interface-rfc.md`、`docs/workflows/phase1-p0-decisions.md`、`docs/workflows/phase1-desktop-release-plan.md`、`docs/workflows/Q-ci.md`（状态同步）
