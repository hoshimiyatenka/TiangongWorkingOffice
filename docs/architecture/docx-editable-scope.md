# DOCX 可编辑范围与能力开关（工作流 G）

- 状态：第 1 轮（tranche 1）完成，范围项 1–3 已实现，4–12 仅完成结构检测
- 基线：`af6429a`（feat(editor): apply edits as data commands and atomic batches）
- Crate：`crates/tiangong-docx`
- 作用：定义 DOCX 可编辑范围的 12 项矩阵、能力开关（capability）公开 API、保真写回门禁，并明确本轮已实现与后续计划的边界。

## 1. 能力开关模型

工作流 G 要求"复杂结构采用独立能力开关逐步开放，避免进入可编辑状态后破坏原始 XML"。本轮引入三个公开类型（`src/capability.rs`）：

| 类型 | 职责 |
| --- | --- |
| `CapabilityId` | 稳定的结构标识枚举（非穷尽，后续轮次只新增变体，既有变体语义不变） |
| `CapabilityState` | `Editable` / `PreservedReadOnly` / `Unsupported` |
| `Capability` | 一次导入中某结构的 `id()`、`state()` 与人类可读的 `message()` |

公开 API（均为附加，不改变既有签名）：

- `ImportedDocx::capabilities() -> &[Capability]`：按 `CapabilityId` 排序、去重、结果确定；
- `ImportedDocx::capability(id: CapabilityId) -> Option<&Capability>`：查询单个结构；
- `CapabilityState::is_editable()`：唯一的"可编辑"判定。

状态语义：

- **Editable**：结构内的文本可经文档模型编辑，并由保真写回落到原始 `<w:t>`。
- **PreservedReadOnly**：结构本身永不修改、逐字节保留；同一段落中与之共存的普通文本仍可编辑（书签、批注锚点、超链接、列表编号）。
- **Unsupported**：结构使所在段落不进入可编辑模型，整段逐字节保留；要编辑需后续轮次的能力开关（字段、修订、图片、公式、脚注引用）。

已实现的 1–3 项始终以 `Editable` 报告；可选结构仅在包内出现时报告一次，未出现则不出现（`capability(id)` 返回 `None`）。

`FidelityWarning` 保持原样：能力开关是附加的结构化视图，不替换也不减少既有警告。检测在两处进行，共用同一判定：

1. 主文档 XML 扫描（`fidelity.rs` 的解析器，记录元素类型并决定段落是否可编辑）；
2. 包级部件（`docx.rs` 读取 `[Content_Types].xml` 的 `Override` 并校验 ZIP 实体存在）：页眉、页脚、脚注、尾注、批注。

## 2. 12 项范围矩阵

"警告文本"列写出当前 `FidelityWarning` 的实际形态；标"—"表示当前不产生警告（结构就地保留、不隐藏内容），这是既有行为，本轮未改变。

| # | 项 | 状态 | 导入模型 | 编辑规则 | 保真写回规则 | 不支持场景 | 警告文本 | 本轮 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 普通正文段落 | Editable | 每段一个 `Paragraph`，`w:r/w:t` 文本按 run 收集 | 字形簇坐标编辑；段落顺序/身份不可变 | 只重写变化的 `<w:t>`，其余字节原样复制 | 增删/重排/替换段落；XML 1.0 无法表示的字符 | — | 已实现 |
| 2 | 基础字符样式 | Editable | 不进入模型；`slot_bounds` 把文本映射回原 `<w:t>` | 文本编辑不触碰 `w:rPr` | `w:rPr`（`rStyle`、粗斜体、颜色、字号、字体）逐字节保留；新增文本并入相邻原始文本节点并沿用其 `rPr` | 在模型中新增独立格式 run（当前模型无格式，只能继承相邻节点格式） | — | 已实现 |
| 3 | 段落样式 | Editable | 不进入模型；`w:pPr` 由段落模板覆盖 | 文本编辑不触碰 `w:pPr` | `w:pPr`（`pStyle`、`spacing`、`jc`、段级 `rPr` 默认值）逐字节保留 | 修改样式本身（`styles.xml`）不属于写回范围 | — | 已实现 |
| 4 | 超链接 | PreservedReadOnly | `w:hyperlink` 标记不进入文本模型；同段落普通 run 照常可编辑 | 只编辑链接前后的普通文本；链接文本暂不可编辑 | 整个 `w:hyperlink` 子树逐字节复制，槽位只覆盖可编辑 run 的 `<w:t>` | 编辑链接文本、修改 `r:id`/`w:anchor`、拆分或合并链接 | — | 仅检测 |
| 5 | 书签 | PreservedReadOnly | `bookmarkStart`/`bookmarkEnd` 作为段落或 run 内的不透明标记，不产生文本 | 标记之间的普通文本可编辑 | 标记逐字节复制，位置不变 | 新增/删除/重命名书签，或依赖书签的交叉引用 | — | 仅检测 |
| 6 | 简单列表 | PreservedReadOnly | `w:pPr/w:numPr` 不进入模型，段落文本正常进入 | 段落文本可编辑 | `numPr` 与 `numbering.xml` 均逐字节保留 | 增删列表层级、修改编号定义、把段落移入/移出列表 | — | 仅检测 |
| 7 | 表格文本 | PreservedReadOnly | 表格整体不进入模型（`w:tbl` 作为不透明块） | 表格内文本不可编辑 | 整个 `w:tbl` 逐字节复制 | 任何单元格文本编辑、增删行列 | — | 仅检测 |
| 8 | 页眉页脚文本 | PreservedReadOnly | 独立部件（`word/header*.xml`、`word/footer*.xml`）不导入 | 不可编辑 | 部件原样复制；`sectPr` 中的 `headerReference`/`footerReference` 保留 | 编辑页眉页脚文本或切换"首页不同/奇偶页" | — | 仅检测 |
| 9 | 脚注和尾注 | Unsupported | 含 `footnoteReference`/`endnoteReference` 的段落不进入模型；脚注/尾注部件不导入 | 引用所在段落整段不可编辑 | 引用段落与部件逐字节保留 | 编辑脚注/尾注文本、增删注释 | `body paragraph N contains a note reference (<w:footnoteReference>); it is preserved unchanged and is not editable` | 仅检测 |
| 10 | 批注 | PreservedReadOnly | `commentRangeStart`/`commentRangeEnd`/`commentReference` 为不透明标记；批注部件不导入 | 被批注的普通文本可编辑 | 锚点、引用与 `comments.xml` 逐字节保留 | 新增/回复/删除批注，编辑批注正文 | — | 仅检测 |
| 11 | 修订模式 | Unsupported | 含 `w:ins`/`w:del`/`moveFrom`/`moveTo`/`*PrChange` 等的段落不进入模型 | 整段不可编辑 | 修订标记逐字节保留 | 接受/拒绝修订、以修订模式编辑、显示/隐藏修订 | `body paragraph N contains a tracked revision (<w:ins>); it is preserved unchanged and is not editable` | 仅检测 |
| 12 | 字段和目录 | Unsupported | 含 `w:fldSimple`/`w:fldChar`/`w:instrText` 的段落不进入模型 | 整段不可编辑 | 字段指令与结果逐字节保留 | 更新字段、生成/更新目录、编辑 `TOC` 结果 | `body paragraph N contains a field (<w:fldChar>); it is preserved unchanged and is not editable` | 仅检测 |
| 附 | 图片/绘图/嵌入对象 | Unsupported | 含 `w:drawing`/`w:pict`/`w:object` 的段落不进入模型 | 整段不可编辑 | 整个绘图子树与媒体部件逐字节保留 | 插入/替换/裁剪图片、编辑文本框 | `body paragraph N contains a drawing or embedded object (<w:drawing>); it is preserved unchanged and is not editable` | 仅检测 |
| 附 | 公式 | Unsupported | 含 `m:oMath`/`m:oMathPara` 的段落不进入模型 | 整段不可编辑 | OMML 子树逐字节保留 | 编辑或新建公式 | `body paragraph N contains non-Word markup (<oMath>); it is preserved unchanged and is not editable` | 仅检测 |

未知正文块（非 `w:p`/`w:tbl`/`w:sectPr`）仍产生既有警告：
`body block <name> is preserved unchanged and is not editable`。

## 3. 能力开关如何约束保真写回

1. **不可编辑区永不进入模型。** 解析器只为一个"全部内联内容都是可编辑 run 文本"的段落创建 `ParagraphTemplate`；不透明段落（字段、修订、图片、公式、注释引用）留在模板之间的字节间隙里，保存时原样复制。
2. **模型只能改文本。** 保真写回逐段校验段落数与 `ParagraphId` 身份；数量或身份不符（新增、删除、重排、外部替换）一律返回 `DocxError::UnsupportedFidelityEdit`，绝不猜测原始位置。
3. **需要编辑只读结构 = 结构编辑 = 显式拒绝。** 由于这些段落不在模型中，任何"编辑它们"的意图只能通过改变模型结构表达，从而命中上述拒绝路径；不存在绕过能力开关去改写原始 XML 的 API。
4. **共存不变量由能力表判定。** 解析器对段落内的书签、批注锚点与超链接调用 `CapabilityId::allows_coexistence()`：只有 `Unsupported` 会排除段落，`Editable`/`PreservedReadOnly` 允许共存。这些标记不占用文本槽（`slot_bounds` 只划分可编辑 `<w:t>`），文本编辑只重写槽位，标记字节不变；新增文本按槽位归属并入相邻原始文本节点，因此不会丢失 `w:rPr`/`w:pPr`。

本轮据此把超链接从"整段不可编辑"调整为"标记只读、周边文本可编辑"，以满足"文本与结构共存仍可编辑"的不变量；链接文本本身仍按第 4 项保持只读。后续把某一项从 `Unsupported` 提升为可编辑时，只需扩展能力状态与文本建模，共存判定无需再改。

## 4. 本轮已实现与后续计划

- **已实现（本轮）**：第 1 项普通正文段落；第 2 项基础字符样式；第 3 项段落样式；以及第 4–12 项与图片、公式的**结构检测与能力开关**（只读保留，不给编辑）。
- **计划（后续轮次）**：4 超链接文本 → 5 书签 → 6 简单列表 → 7 表格文本 → 8 页眉页脚文本 → 9 脚注尾注 → 10 批注 → 11 修订模式（接受/拒绝）→ 12 字段与目录。每项按工作流要求补齐：导入模型 / 编辑规则 / 保真写回规则 / 不支持场景 / 警告信息 / 合成测试 / 真实 Office 样本 / 部件哈希检查。

公开面兼容性：`Capability`、`CapabilityId`、`CapabilityState` 为新增导出，`CapabilityId`/`CapabilityState` 标记 `#[non_exhaustive]`，后续新增变体不破坏调用方；既有类型、错误变体与 `FidelityWarning` 未改动。

## 5. 合成测试与真实 Office 样本

- 合成测试位于 `crates/tiangong-docx/tests/fidelity.rs`，复用其中的确定性包构建器（`build_package_with_parts` 可声明页眉/页脚/脚注/尾注/批注部件），覆盖：默认能力列表、14 种结构的能力检测、超链接与书签共存文本编辑、修订段落只读与拒绝、字符/段落样式字节保留、追加模型 run 时的 `rPr` 保留、非主部件 SHA-256 一致与"仅预期文本节点变化"。
- 真实 Office 样本方向：测试同时导入 `tests/support/office_samples.rs` 的确定性 `rich_docx()`（含标题样式、表格、图片、PAGE 字段、修订插入），断言其能力状态，无需真实 Word/WPS 文件。需要人工验证时设置 `TIANGONG_OFFICE_SAMPLE_DIR` 导出样本，按 `scripts/office/word-acceptance.ps1` / `wps-acceptance.ps1` 执行；Office 验收仍为外部步骤。

## 6. 已知限制

- 超链接文本不可编辑；跨超链接删除会把链接两侧的可编辑文本合并，链接文本仍保留在文档中（第 4 项开放后消除）。
- 能力检测依赖 `[Content_Types].xml` 的 `Override`：仅靠 `Default` 扩展名映射声明、或声明了 `Override` 但 ZIP 中缺少实体的部件不会被报告。
- 表格、页眉页脚、书签、超链接、列表、批注当前就地保留但不产生 `FidelityWarning`（保持既有行为；能力开关是新的查询入口）。
- 修订只检测，不提供接受/拒绝、不提供修订模式编辑。
- 能力列表是导入时快照，保真另存不会改写它；后续轮次扩展能力时需要重新导入或引入新的迁移语义。
