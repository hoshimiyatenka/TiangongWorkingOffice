# Y — Shell 命令与视图状态（A1）

## Problem

`docs/architecture/phase1-desktop-interface-rfc.md` 把 Shell 的职责定为"窗口、文件对话框、焦点、快捷键和视图布局"，而 `Session` 是打开文件与持久化状态的权威。RFC 同时要求：打开失败不得创建半有效 tab、关闭 dirty 会话必须先请求用户决策、保存失败必须保留 dirty 内容、不支持的能力要显式呈现。

这些规则在本轮之前只存在于文档里。`tiangong-session` 提供单个文档的 `open`/`save`/`save_as`/`revert`/`mark_modified`，但没有人负责"第 1 个 tab 和第 2 个 tab"、谁分配身份、关闭时问不问、问完之后怎么落、以及某个格式到底有没有 undo。把这些规则塞进 GUI 事件回调会同时失去可测性——每次验证都要开窗口——并且会让每个格式 agent 各自发明一套关闭语义。

## Approach

新增 `crates/tiangong-shell`，一个**不含 GUI 依赖**的 crate，把 Shell 的决策层做成纯 Rust 状态机。

### 分层

| 层 | 职责 | 本轮是否实现 |
| --- | --- | --- |
| 窗口 / 文件对话框 / 绘制 | 用户看到的一切 | 否（GPUI 探针已验证窗口与中文渲染，见 A1 门禁） |
| `tiangong-shell` | tab 集合、身份、能力、关闭策略、事件 | 是 |
| `tiangong-session` | 单文档打开、dirty、保存、另存、重载 | 已存在 |
| 格式 crate | 编辑命令与保真写入 | 已存在 |

crate 不写任何包：所有落盘都经 `Session::save` / `Session::save_as`，因此原子保存、失败保留原文件、扩展名校验这些既有保证自动继承。

### 身份

`SessionId` 单调分配、关闭后不复用。这样"拿着旧身份来关闭"会得到 `ShellError::UnknownSession`，而不是误伤一个同名的新 tab。`SessionId::new` 公开，因为身份必须能跨越无法携带 `Shell` 的边界（比如 UI 消息队列）；伪造的数字不构威胁，它要么指向某个开着的 tab，要么被拒绝。

### 关闭策略

`Shell::close` 只回答三种结果：

- 干净 tab → `Closed`，立即移除；
- 有未保存编辑 → `NeedsDecision`，tab 保持打开；
- 身份不存在 → `UnknownSession` 错误。

`Shell::resolve_close` 接受三种答复：`Discard`（不写任何东西直接关）、`Save`（先保存，成功才关；失败则 tab 留下、编辑保留、事件记 `SaveFailed`）、`Cancel`（保持打开）。`Discard` 之所以必须由调用方显式给出，是因为它是唯一会丢内容的路径。

### 能力

`Capabilities` 按格式派生，不按文件：

| 格式 | edit | undo_redo | save | save_as | revert |
| --- | --- | --- | --- | --- | --- |
| Word | true | **true** | true | true | true |
| Spreadsheet | true | **false** | true | true | true |
| Presentation | true | **false** | true | true | true |

依据是实测：`grep 'pub fn undo'` 在 `tiangong-docx/src/editor.rs:640` 命中，在 `tiangong-xlsx`、`tiangong-pptx` 中零命中。给工作簿显示 Undo 按钮等于承诺一个不存在的操作。

`DocumentFormat` 是 `#[non_exhaustive]`，匹配需要通配臂；当前检测只产出三族，若将来出现第四族，通配臂给的是**全 false**——"实现不了"而不是"大概能编辑"。

### 事件

`ShellEvent` 每类事件只带一个事实（`Opened`/`Modified`/`SaveCompleted`/`SaveFailed`/`Closed`/`OpenFailed`），UI 从 tab 列表整体重绘，而不是靠增量事件重建状态。`events()` **每次命令前清空**：一次命令报告正好那一次的变化，调用方不会看到上一轮残留。

## Compatibility

- 不新增第三方依赖。`tiangong-shell` 只依赖工作区的 `tiangong-session`；测试用 `tempfile` 与 `zip`。
- 不改动 `tiangong-session` 与三个格式 crate 的任何 API。
- `Shell::open` 失败时不写 recent 列表：记录一个打不开的路径会让用户反复点到坏文件。

## Tests

`crates/tiangong-shell/tests/shell.rs`，25 条，全部走公开命令面并断言 tab 列表与事件：

| 测试 | 验证 |
| --- | --- |
| `opening_a_word_document_creates_a_tab_and_reports_it` | tab 数量、格式、标题、`NotSaved`、`Opened` 事件字段 |
| `a_path_that_is_not_a_package_fails_and_creates_no_tab` | `NotAPackage`、无 tab、recent 为空、`OpenFailed` 事件 |
| `a_legacy_binary_extension_is_refused_before_the_file_is_read` | 包内容合法但扩展名 `.doc` → `LegacyFormat` |
| `a_missing_file_fails_as_an_io_problem` | `Io`、无 tab |
| `identities_are_never_reused_after_a_tab_closes` | 关掉 1 号后新 tab 不复用 1 号，旧身份仍无效 |
| `opening_the_same_file_twice_creates_two_tabs_and_one_recent_entry` | 两个独立 session，recent 去重为 1 |
| `capabilities_match_what_each_format_editor_actually_has` | Word 有 undo，XLSX/PPTX 没有 |
| `a_tab_reports_the_capabilities_of_its_format` | 打开 xlsx/pptx 各自的 `Capabilities` |
| `a_clean_tab_closes_without_asking` | `Closed` + 移除 + 事件 |
| `a_modified_tab_does_not_close_until_the_caller_decides` | `NeedsDecision`，tab 仍在 |
| `discarding_unsaved_edits_closes_the_tab_and_writes_nothing` | 文件字节不变 |
| `cancelling_a_close_keeps_the_tab_and_its_edits` | `Cancelled`，仍 dirty |
| `answering_save_writes_the_file_and_then_closes` | 两事件：`SaveCompleted` + `Closed`；重开干净 |
| `a_failed_save_during_close_keeps_the_tab_open_and_dirty` | word 包存成 `.xlsx` → `SaveFailed`，tab 留、dirty 留、消息含 xlsx/extension |
| `a_close_request_for_an_unknown_identity_is_an_error` | `UnknownSession`，tab 数不变 |
| `saving_a_tab_reports_the_path_and_clears_the_dirty_flag` | 事件路径、`in_place=true` |
| `save_as_adopts_the_new_path_and_updates_the_title_and_recent_list` | 路径、标题、recent 首位、`in_place=false` |
| `a_refused_save_as_keeps_the_old_path` | 旧路径不变、recent 不含被拒目标 |
| `a_save_through_an_unknown_identity_is_an_error_and_writes_nothing` | 拒绝且无事件 |
| `marking_a_tab_modified_reports_the_new_dirty_state` | `Modified` 事件 |
| `reverting_discards_the_edits_in_memory_without_writing_the_file` | 文件字节不变、回到 `NotSaved` |
| `reverting_a_deleted_file_fails_and_keeps_the_tab` | 失败后仍 dirty |
| `every_command_replaces_the_event_list_rather_than_appending` | 每次命令后 `events().len() == 1` |
| `an_event_names_the_tab_it_is_about_or_names_none` | `OpenFailed` 的 `session()` 为 `None` |
| `a_session_identity_displays_as_a_tab_number` | `get()` 与 `Display` |

## Benchmarks

n/a。命令是 O(tab 数) 的线性查找，tab 数是个位数；没有性能问题需要测量。

## Validation

```
cargo test --workspace --locked            -> 395 passed, 0 failed（370 + 25）
cargo clippy --workspace --all-targets --locked -- -D warnings -> exit 0
cargo fmt --all -- --check                 -> exit 0
cargo +1.89.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked -> exit 0
sh scripts/check-docs.sh                   -> 32 files, 159 relative links, 0 broken
```

## Known limitations

- **没有 GUI 绑定。** crate 是纯状态机。A1 仍缺真实窗口下的 IME 候选窗、焦点往返、DPI 100/150/200、剪贴板和渲染人工验收，这些不能由本 crate 替代。
- **没有文件对话框。** `open` 接受路径；"选择文件"由 UI 层调用平台对话框后传进来。
- **没有 autosave 调度。** `tiangong-session` 提供 `apply_autosave`，但由谁触发、什么时候触发属于窗口层。
- **关闭 dirty tab 时不会自动保存副本。** 恢复副本走 `save_as` + `revert`，本轮没有把它接成"关闭时自动备份"。
- **recent 列表只在内存里。** 持久化到磁盘的格式与位置尚未定义。
- **一次只报告一个命令的事件。** 如果 UI 需要把"关闭时的保存 + 关闭"合成一个动画，得自己合并两条事件。

## Affected files

- `crates/tiangong-shell/Cargo.toml`（新增）
- `crates/tiangong-shell/src/lib.rs`（新增，约 560 行）
- `crates/tiangong-shell/tests/shell.rs`（新增，约 700 行）
- `Cargo.toml`（workspace members 增加 `crates/tiangong-shell`）
- `Cargo.lock`（新增 `tiangong-shell` 条目）
