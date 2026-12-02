# Z — A2 DOCX adapter：视图模型、光标与可保存编辑集

- Status: complete（决策与视图层；没有 GUI 绑定）
- Branch: `phase1-p0-offline`
- Baseline: `9d734d8`
- Scope: 新增 `crates/tiangong-docx-adapter`；不改动 `tiangong-docx`、`tiangong-session` 与 `tiangong-shell` 的任何 API。A5 的样本库与 A6 的安装脚本不在本文档范围内。

## Problem

`tiangong-docx` 的 `Editor` 能做的事比保真写回能保存的事多。`split_paragraph` 与 `merge_paragraph` 在内存里正常工作，`replace` 也接受带换行的文本；但 `ImportedDocx::render_parts` 在段落数量或段落身份顺序变化时返回 `UnsupportedFidelityEdit`。一个把每次按键直接转给 `Editor` 的前端，会让用户连续编辑十分钟，直到按保存才发现整篇都写不回去。

同时，`Editor` 不知道光标和选区：它只接受 `TextPosition`/`TextRange`，返回编辑后的选区。`TextPosition` 的偏移单位是**扩展字素簇**，不是字节也不是字符；界面上移动一次方向键、删一个 emoji 或删除带组合符的 `é`，都必须按字素计算。最后，字符格式（粗体、斜体、下划线、字号）属于 `w:rPr`，`TextRun` 只存文本，模型没有地方存放新的格式值。

A2 的目标因此不是"再写一个编辑器"，而是把这三件事做成一个不带 GUI 依赖、可以脱离窗口测试的层：**视图要什么、光标在哪里、哪些编辑真的能保存**。

## Approach

新增 `crates/tiangong-docx-adapter`（workspace 成员，`unsafe_code = "forbid"`）。运行时只依赖 `tiangong-docx` 与 `unicode-segmentation`；后者已经在依赖图里（`tiangong-docx` 用它做字素切分），没有引入新的第三方包。

### 分层与所有权

| 层 | 职责 | 本层是否写盘 |
| --- | --- | --- |
| 窗口层 | 文字整形、绘制、指针命中、IME、对话框 | 否 |
| `tiangong-docx-adapter` | 段落文本视图、光标/选区、命令映射、拒绝语义、能力声明 | 否 |
| `tiangong-docx` | `Document`/`Editor`，字素编辑与撤销栈 | 否 |
| `tiangong-session` | 打开、脏标记、`save`/`save_as`、原子写 | 是 |

adapter 在编辑期间持有**唯一一份活动文档**（`Editor`）。提交由 `DocxAdapter::editor_snapshot()` 克隆一次 `Editor`，再交给 `Session::commit_word_editor`：

```rust
let mut adapter = DocxAdapter::from_editor(session.word_editor().ok_or(..)?);
adapter.execute(EditRequest::InsertText("文本".into()))?;
if session.commit_word_editor(adapter.editor_snapshot()) {
    shell.mark_modified(tab)?; // A1 的脏标记入口
}
```

`commit_word_editor` 消费 `Editor`，所以每次按键都提交等于每次按键清空撤销栈。克隆放在保存边界上，既保住历史，又把每次命令的代价维持在 `Editor` 自己的增量补丁水平。adapter 不依赖 `tiangong-session`：文件、脏标记与保存策略不属于它。往返测试把 session 作为 dev-dependency 引入，契约因此落在该落的地方。

### 可保存编辑集 = 被接受的编辑集

adapter 只接受不会改变段落数量与顺序的编辑。凡是被接受的请求，`flush` 之后一定能通过 `Session::save`；这条不变量由保存往返测试直接断言，而不是靠注释承诺。

| 请求 | 接受条件 | 被接受后的行为 |
| --- | --- | --- |
| `InsertText` | 文本不含 `\n`/`\r`，且选区在同一段内 | 替换选区，光标落在文本之后 |
| `Backspace` | 选区为空时，光标不在段首；跨段选区拒绝 | 删一个字素，或删掉整个选区 |
| `Delete` | 选区为空时，光标不在段尾；跨段选区拒绝 | 删一个字素，或删掉整个选区 |
| `Move` | 目标位置由当前文档算出 | 移动光标或扩展选区，不修改文档 |
| `SetSelection` | 两个端点都在文档内且有序 | 原样采用；视图层用它报告指针与整形结果 |
| `SelectAll` / `SelectParagraph` | 恒可用 | 选中全文 / 当前段 |
| `Undo` / `Redo` | 历史非空 | 文档与选区一起回退或重放 |
| `Format` | 恒拒绝 | 返回 `Refusal::CharacterFormat`，文档不变 |

### 拒绝语义

拒绝是值而不是副作用：`execute` 返回 `Err(Refusal)` 时，文档、撤销栈与选区一律保持原样，测试逐项断言。

| 拒绝 | 触发 | 为什么不能做 |
| --- | --- | --- |
| `LineBreak` | 插入文本含换行 | 换行会增加段落，保真写回要求段落数不变 |
| `ParagraphBoundary` | 段首退格、段尾删除、跨段选区替换、空文档插入 | 都会新增或合并段落 |
| `CharacterFormat` | 粗体/斜体/下划线/字号 | `TextRun` 只存文本，`w:rPr` 只被逐字节保留 |
| `InvalidRange` | 端点越界或逆序 | 视图层给了坏坐标 |
| `Editor` | 编辑器自身的 `EditError`（例如 XML 1.0 不能表示的字符） | 原样上报，不吞掉 |

`Refusal` 实现了 `Display`，文案说明"为什么不能"而不只是"不能"，界面可以直接显示，也不必解析调试字符串。

### 光标与选区

- 偏移单位是扩展字素簇：CJK 一字一步，`e` + 组合重音算一个，`👨‍👩‍👧` 这类 ZWJ 序列算一个。测试逐一覆盖。
- 扩展选区保存 `anchor`（固定端）与 focus（移动端）。`caret()` 返回 focus，而不是 `selection.end()`：向左扩选时 `end` 是锚点，画错位置会让光标停在选区另一端。
- 左/右移动在选区非空且不扩选时先折叠到对应端点，与常见文本控件一致；其它移动从 focus 出发。
- 不提供上/下移动。它们需要换行与文字整形，属于窗口层；窗口算出行内位置后用 `SetSelection` 回报。

### 能力

| 能力 | 值 | 依据 |
| --- | --- | --- |
| `text_edit` | true | `Editor::replace/insert/delete` 与保真写回都已验证 |
| `undo_redo` | true | `Editor` 有撤销栈（`editor.rs` 的唯一实现） |
| `paragraph_breaks` | **false** | `render_parts` 拒绝段落数量变化 |
| `character_format` | **false** | `TextRun` 无 `w:rPr` 字段 |

这与 A1 `tiangong-shell` 的 `Capabilities` 是两层信息：shell 说"Word 有撤销"，adapter 说"Word 有撤销，但没有段落换行和粗体"。工具栏要灰掉的按钮由后者决定。

### 放弃的备选方案

- **adapter 直接持有 `Session`。** 会让一个 DOCX 模块在运行时依赖 xlsx/pptx（`Session` 组合了三种格式），并把保存策略混进视图层。
- **每个命令后提交一次。** `commit_word_editor` 消费 `Editor`，提交后只能从 session 重建，撤销栈归零；等于让"有撤销"变成假话。
- **允许换行、保存时再报错。** 把失败推迟到用户已经改完的时刻，正是 Problem 描述的陷阱。
- **在 adapter 里实现字符格式。** 需要先给 `TextRun` 加属性并按 run 拆分/合并写回，属于 `tiangong-docx` 的结构改造，不是 P1 范围；现在返回显式拒绝，等模型支持后再打开。

## Compatibility

- 新增 crate，`Cargo.toml` 的 `members` 增加一项；`Cargo.lock` 只增加 `tiangong-docx-adapter` 自身。
- 无新增第三方包：`unicode-segmentation 1.12.0` 已由 `tiangong-docx` 引入；dev-dependencies 使用工作区已有的 `tiangong-session`、`tempfile`、`zip`。
- `tiangong-docx`、`tiangong-session`、`tiangong-shell` 的公开 API 未改动；A1 的 shell 不感知 adapter，接线由下一轮集成做。
- `EditCapabilities::word()` 是常量：DOCX 的能力不随文件变化，与 shell 的"按格式派生"一致。
- 保存语义不变：所有写入仍走 `Session::save`/`save_as`，原子写、失败保留原文件、扩展名校验自动继承。

## Tests

`crates/tiangong-docx-adapter/tests/adapter.rs`，35 条，全部走 `execute` 公开命令面。

| 组 | 测试 | 覆盖 |
| --- | --- | --- |
| 视图与插入（5） | `a_new_adapter_puts_the_caret_at_the_start`、`inserting_text_moves_the_caret_after_it`、`inserting_text_replaces_the_selection`、`an_empty_insertion_is_an_unchanged_no_op`、`selection_text_returns_the_covered_text` | 段数、段文本、全文、选区文本、光标落点 |
| 拒绝（8） | `a_paragraph_break_in_inserted_text_is_refused`（`\n`、`a\r\nb`、`\r`）、`replacing_a_selection_that_spans_paragraphs_is_refused`、`deleting_a_selection_that_spans_paragraphs_is_refused`、`backspace_at_a_paragraph_start_is_refused`、`backspace_at_the_document_start_is_a_no_op`、`delete_at_a_paragraph_end_is_refused`、`delete_at_the_document_end_is_a_no_op`、`an_empty_document_refuses_text_edits`，另含上述调用后"无撤销事务"的断言 | 拒绝后文档、选区、历史均不变 |
| 字素与移动（8） | `backspace_deletes_one_grapheme`、`delete_removes_one_grapheme`、`cjk_text_moves_one_grapheme_at_a_time`、`a_combining_mark_is_one_grapheme`、`an_emoji_zwj_sequence_is_one_grapheme`、`left_and_right_cross_paragraph_boundaries`、`paragraph_and_document_motions_stop_at_the_edges`、`left_collapses_an_existing_selection` | 字素簇、跨段移动、边界不越界 |
| 选区锚点（4） | `extending_a_selection_keeps_its_anchor`、`extending_backwards_from_a_caret_keeps_the_anchor`、`moving_backwards_reports_the_moving_end_as_the_caret`、`select_all_and_select_paragraph_cover_the_expected_ranges` | 扩选、回缩、focus 与 anchor 分离 |
| 坐标校验（1） | `set_selection_rejects_positions_outside_the_document` | 三段越界坐标被拒 |
| 历史（3） | `undo_restores_the_text_and_the_selection`、`redo_replays_the_undone_edit`、`a_new_edit_clears_the_redo_branch` | 文本与选区一起回退；新编辑清空 redo |
| 格式与能力（2） | `character_formatting_is_refused_with_the_reason`、`capabilities_do_not_promise_what_the_writer_cannot_save` | 四种格式请求全被拒；能力位与实现一致 |
| 保存往返（4） | `every_accepted_edit_survives_a_save_and_reopen`、`a_refused_edit_never_reaches_the_file`、`committing_an_unchanged_adapter_returns_false`、`the_undo_history_survives_committing` | 真实 DOCX 包：编辑→提交→保真保存→重开；被拒编辑不改文件；无变更时提交返回 false；提交后撤销栈仍在 |

`extending_backwards_from_a_caret_keeps_the_anchor` 在实现过程中抓到过一个真实缺陷：最初的 `motion_target` 从 `selection.end()` 出发，向左扩选一次之后每次"继续向左"都算回同一个位置，选区第二格起不再增长。修复方式是让移动端取 focus，并让 `caret()` 返回 focus。

A5 的样本检查（`crates/tiangong-session/tests/office_fixtures.rs`）另用 WPS 真实写出的 `docx/wps-resaved.docx` 跑一次"打开→编辑→保存→重开"，作为本 adapter 在第三方包上的旁证；详见 [phase1-office-acceptance.md](phase1-office-acceptance.md)。

## Benchmarks

n/a。每次命令的代价由 `Editor` 的增量补丁决定，A2 没有改动这条路径，[C](C-editor-perf.md) 与 [C-remeasured](C-editor-perf-remeasured.md) 的数字仍然适用。唯一新增的开销是提交时的 `Editor::clone`（与文档大小成正比），只在保存边界发生；本轮没有测量它在真实文档上的耗时，P1 接窗口时应与保存耗时一起量。

## Validation

```
cargo test --workspace --locked                        436 passed, 0 failed
cargo clippy --workspace --all-targets --locked -- -D warnings   exit 0
cargo fmt --all -- --check                             exit 0
cargo +1.89.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked   exit 0
sh scripts/check-docs.sh                               35 files, 195 links, 0 broken
```

436 = 395（A1 基线）+ 35（本 crate）。Windows 本地运行需要 `RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'` 前缀。

## Known limitations

- **没有窗口绑定。** adapter 不渲染、不做文字整形、不做命中测试；上/下移动、鼠标点击定位、IME 组合期都由窗口层负责，再用 `SetSelection`/`InsertText` 回报。
- **不能输入换行。** 回车、段首退格、段尾删除都会被拒绝。界面必须把这三条映射为"暂不支持"的反馈，而不是静默吞掉按键。这是 0.1.0-alpha 的发布声明边界，等 `render_parts` 支持段落增删后才能打开。
- **不能改字符格式。** 粗体/斜体/下划线/字号被拒。要支持必须先给 `TextRun` 增加 run 属性并按原 `w:rPr` 拆分写回，属于格式核心的结构改造。
- **提交是克隆。** `editor_snapshot()` 复制整份 `Editor`（含撤销栈）。大文档下保存前的这一次克隆成本未测。
- **没有字符级选区合并。** 相邻两次插入是两条撤销事务，没有做输入合并（typing coalescing）；撤销粒度是"一次命令"。
- **不校验 IME 组合文本。** 组合期的中间串由窗口层暂存，adapter 只看到已提交的文本。

## Affected files

- `crates/tiangong-docx-adapter/Cargo.toml`（新增）
- `crates/tiangong-docx-adapter/src/lib.rs`（新增）
- `crates/tiangong-docx-adapter/tests/adapter.rs`（新增）
- `Cargo.toml`（workspace `members` 增加 `crates/tiangong-docx-adapter`）
- `Cargo.lock`（新增 `tiangong-docx-adapter` 条目）
- `docs/README.md`、`docs/workflows/phase1-p0-decisions.md`、`docs/workflows/phase1-desktop-release-plan.md`（状态同步）
