# 文档模型边界与不变量（工作流 E）

- 状态：Phase 2 稳定化
- 基线：`df93a54`（Phase 1 已完成，52 项测试通过、0 ignored）
- 作用：明确 `Document` / `Paragraph` / `TextRun` / `ParagraphId` 的职责，区分用户可见内容与内部元数据，统一坐标与空结构语义，为后续 DOCX 扩展、XLSX/PPTX 复用和前端接入提供稳定边界。

## 1. 职责划分

| 类型 | 职责 | 用户可见 | 说明 |
| --- | --- | --- | --- |
| `Document` | 有序段落集合，导入/编辑/导出的单位 | 是 | 只保存 `Vec<Paragraph>`；不持有全局格式或包信息 |
| `Paragraph` | 有序 `TextRun` 集合 + 内部元数据 | 是 | 内容 = runs 的顺序与文本 |
| `TextRun` | 同一来源格式跨度下的连续文本 | 是 | run 边界跨导入/编辑/导出保留，承载格式归属 |
| `ParagraphId` | 导入来源绑定的段落身份 | 否 | crate 内部；用于检测重排/替换，不进入内容比较 |
| `slot_bounds` | 段内文本按原始 `<w:t>` 切分的字节边界 | 否 | crate 内部；供保真写回，不影响内容比较 |

段落顺序由 `Vec` 顺序决定；`ParagraphId` 不是排序键，也不是前端可依赖的编号。

## 2. 元数据与用户可见内容

- `Paragraph` 的 `PartialEq` 只比较 `runs`；`Document` 的 `PartialEq` 只比较段落序列。`id` 与 `slot_bounds` 不参与相等性，因此“同一可见内容”的普通段落与导入段落相等。
- 内部元数据只能由 crate 构造器设置：公开的 `Paragraph::from_runs`、`Paragraph::new`、`Document::from_paragraphs` 产生的段落不带 `id` 或 `slot_bounds`。
- 公开面不再导出 `ParagraphId`，`Paragraph::id()` 与 `slot_bounds` 仅在 crate 内可见，普通编辑调用者无法读取或伪造身份。
- 序列化规则：
  - 新建 DOCX（`write_new_docx`）只读取 `runs`，忽略全部元数据。
  - 保真另存（fidelity save）依赖 `id` 与 `slot_bounds`；缺失或结构变化时明确拒绝，而不是猜测。

## 3. 坐标统一

- 对外编辑坐标用 `TextPosition`：段落索引 + **扩展字形簇（grapheme cluster）** 偏移；`TextRange` 为半开区间 `[start, end)`。
- 字节偏移是内部实现细节：`Editor` 在替换时解析为字节范围，`slot_bounds` 也是字节边界。二者不得暴露为公共编辑坐标。
- 字形与字节换算只在 crate 内进行；跨 run 的字形按整段文本切分，不按 run 局部索引。
- 规则：任何公共 API 若需要位置，一律使用 `TextPosition`/`TextRange`；不得新增以字节为单位的公共参数。

## 4. 空段落与空 run

- “无 run 的空段落”（`Paragraph::new()`）与“含一个空文本 run 的段落”（`from_runs([TextRun::new("")])`）是**不同的 run 结构**；相等性按 run 结构比较，因此二者不相等。
- 解析器只从非空 `<w:t>` 文本生成 run，不会产生空 run；`push_empty_paragraph` 生成无 run 段落。
- 只关心文本的调用者应自行拼接 run 文本比较；需要保真格式的路径依赖 run 结构，不能用文本相等替代。
- 保真写回对空段落按需生成 run（`xml:space="preserve"`）；对空 run 保持原始 `<w:t></w:t>` 形态。

## 5. 格式属性的扩展方式

- 当前 `TextRun` 只含 `text`；格式保存在原始 XML 中，由 `slot_bounds` 映射回原 `<w:t>` 保留。
- 未来加入字符/段落样式时，格式信息应作为 `TextRun`（或旁路表）的**附属元数据**：
  - 不改变“文本串联 = 段落可见文本”的约束；
  - 不参与纯文本相等性判断，除非显式请求格式感知比较；
  - 不破坏既有 `slot_bounds` 映射（新增格式不改变原文本节点切分）。
- 未实现的格式不得让段落进入可编辑状态后丢失原 XML；复杂结构继续只读并给警告。

## 6. 复制、比较、序列化规则

- `Clone` 保留全部元数据（编辑器撤销、保真写回需要）。
- `PartialEq` 只反映用户可见内容（runs）；元数据不干扰内容比较。
- `Default`：`Document`/`Paragraph`/`TextRun` 为空；`ParagraphId` 不实现 `Default`（身份必须来自导入）。
- 新建导出与保真导出是两条独立路径：前者从内容重建最小包，后者在原始包上只改允许的文本节点。

## 7. 为未来结构预留的边界

- 表格、图片、批注、脚注、公式、字段、修订**不拍平**进纯文本 `Paragraph` 模型：它们作为保真块按原字节保留，并产生 `FidelityWarning`。
- 未来的可编辑扩展（如表格文本、页眉页脚、脚注尾注）应引入独立的块级类型与能力开关，而不是向 `Paragraph` 塞入异构内容；普通正文段落继续是唯一默认可编辑块。第 3 轮表格文本、第 4 轮页眉页脚文本与第 5 轮脚注尾注文本都遵守这条：单元格段落、页眉/页脚段落与注释段落仍是普通 `Paragraph`（文本串联语义不变），"来自哪个部件/哪条注释"只作为导入侧附加元数据 `ImportedDocx::paragraph_locations()` 存在，`Paragraph`/`Document` 的字段、相等性与编辑器 API 均未改变。
- 当前只承诺“保留 + 警告”，不承诺编辑；这为后续能力开关留下稳定接口。

## 8. 复用与前端边界

- `Document`/`Paragraph`/`TextRun` 是格式无关的文本原语，可供 DOCX、XLSX 单元格文本、PPTX 文本框复用。
- `Editor` 与 `TextPosition`/`TextRange` 是无界面核心；前端只依赖这些公开类型，不接触 `ParagraphId`/`slot_bounds`。
- 任何格式模块都不得让内部身份元数据出现在前端可见接口中。

## 9. 不变量与验证

已加入 `document.rs` 单元测试：

- `paragraph_equality_ignores_identity_and_slot_bounds`
- `document_equality_ignores_metadata`
- `public_constructors_produce_no_metadata`
- `empty_paragraph_and_explicit_empty_run_are_distinct_run_structures`
- `paragraph_identity_is_bound_to_import_and_index`

这些测试锁定“内容比较不受元数据干扰”“公开构造器不产生元数据”“身份与导入绑定”三条边界。

## 10. 非目标（本轮不实现）

- 富格式模型、表格/图片/批注模型、任意元数据序列化。
- 以字节为单位的公共坐标。
- 把身份信息暴露给前端或普通编辑调用者。

## 变更影响

- 公开面移除 `ParagraphId` 导出，`Paragraph::id()` 收为 crate 内部；这是有意的内部元数据封存，仓库内无外部使用者。
- 无行为变化；保真与编辑路径的现有测试全部保持通过。
