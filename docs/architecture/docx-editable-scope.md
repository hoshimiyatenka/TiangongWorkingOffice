# DOCX 可编辑范围与能力开关（工作流 G）

- 状态：第 4 轮（tranche 4）完成，范围项 4–8（超链接文本、书签、简单列表、表格文本、页眉页脚文本）已开放为 Editable，9–12 仍仅做结构检测
- 基线：`49f1629`（merge wf/g3-docx-table-text；第 3 轮开放表格单元格文本）
- 分支：`wf/g4-docx-header-footer`
- Crate：`crates/tiangong-docx`
- 作用：定义 DOCX 可编辑范围的 12 项矩阵、能力开关（capability）公开 API、保真写回门禁，并明确四轮已实现与后续计划的边界。

## 1. 能力开关模型

工作流 G 要求"复杂结构采用独立能力开关逐步开放，避免进入可编辑状态后破坏原始 XML"。第 1 轮引入三个公开类型（`src/capability.rs`）：

| 类型 | 职责 |
| --- | --- |
| `CapabilityId` | 稳定的结构标识枚举（非穷尽，后续轮次只新增变体，既有变体语义不变） |
| `CapabilityState` | `Editable` / `PreservedReadOnly` / `Unsupported` |
| `Capability` | 一次导入中某结构的 `id()`、`state()` 与人类可读的 `message()` |

公开 API（均为附加，不改变既有签名）：

- `ImportedDocx::capabilities() -> &[Capability]`：按 `CapabilityId` 排序、去重、结果确定；
- `ImportedDocx::capability(id: CapabilityId) -> Option<&Capability>`：查询单个结构；
- `CapabilityState::is_editable()`：唯一的"可编辑"判定。

第 4 轮新增（`src/docx.rs`）：

- `HeaderFooterKind`（`Default` / `First` / `Even`，非穷尽）：某个部件是节的哪一类页眉/页脚；
- `ParagraphLocation`（`Body` / `Header { part, kind }` / `Footer { part, kind }`，非穷尽）：一个模型段落位于哪个部件，`part` 为 ZIP 内的部件名（如 `word/header1.xml`）；
- `ImportedDocx::paragraph_locations() -> &[ParagraphLocation]`：与 `document().paragraphs()` 逐项对齐的导入时快照。

`Paragraph` 的相等性、`ParagraphId` 身份、编辑器 API 均未改变；部件信息只存在于上述附加元数据中。

状态语义：

- **Editable**：结构内的文本可经文档模型编辑，并由保真写回落到原始 `<w:t>`。第 1–3 项，以及第 2 轮开放的超链接文本、书签旁文本、简单列表文本、第 3 轮开放的表格单元格段落文本、第 4 轮开放的页眉页脚段落文本都属于此类。
- **PreservedReadOnly**：结构本身永不修改、逐字节保留；同一段落中与之共存的普通文本仍可编辑（批注锚点）。页眉页脚只在"没有任何被引用部件成功导入"时保持此状态。
- **Unsupported**：结构使所在段落不进入可编辑模型，整段逐字节保留；要编辑需后续轮次的能力开关（字段、修订、图片、公式、脚注引用）。

第 1–3 项始终以 `Editable` 报告；可选结构仅在包内出现时报告一次，未出现则不出现（`capability(id)` 返回 `None`）。页眉页脚是第一个"状态按导入结果决定"的结构：`CapabilityId::state()` 给出的是无部件导入时的默认值（`PreservedReadOnly`），导入层在至少一个被引用部件成功导入时用 `Editable` 覆盖，并在消息中说明原因。

`FidelityWarning` 保持原样：能力开关是附加的结构化视图，不替换也不减少既有警告。检测在三处进行，共用同一判定：

1. 主文档 XML 扫描（`fidelity.rs` 的解析器，记录元素类型并决定段落是否可编辑），同时记录 `w:sectPr` 中的 `w:headerReference`/`w:footerReference`（`r:id` + `w:type`）；
2. 主部件的关系部件（`word/_rels/document.xml.rels`，路径按主部件名推导）：解析 `Relationship` 的 Id/Type/Target/TargetMode，把引用解析到包内部件；
3. 包级部件（`docx.rs` 读取 `[Content_Types].xml` 的 `Override` 并校验 ZIP 实体存在）：页眉、页脚、脚注、尾注、批注。

## 2. 12 项范围矩阵

"警告文本"列写出当前 `FidelityWarning` 的实际形态；标"—"表示当前不产生警告（结构就地保留、不隐藏内容），这是既有行为，本轮未改变。

| # | 项 | 状态 | 导入模型 | 编辑规则 | 保真写回规则 | 不支持场景 | 警告文本 | 本轮 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 普通正文段落 | Editable | 每段一个 `Paragraph`，`w:r/w:t` 文本按 run 收集 | 字形簇坐标编辑；段落顺序/身份不可变 | 只重写变化的 `<w:t>`，其余字节原样复制 | 增删/重排/替换段落；XML 1.0 无法表示的字符 | — | 已实现 |
| 2 | 基础字符样式 | Editable | 不进入模型；`slot_bounds` 把文本映射回原 `<w:t>` | 文本编辑不触碰 `w:rPr` | `w:rPr`（`rStyle`、粗斜体、颜色、字号、字体）逐字节保留；新增文本并入相邻原始文本节点并沿用其 `rPr` | 在模型中新增独立格式 run（当前模型无格式，只能继承相邻节点格式） | — | 已实现 |
| 3 | 段落样式 | Editable | 不进入模型；`w:pPr` 由段落模板覆盖 | 文本编辑不触碰 `w:pPr` | `w:pPr`（`pStyle`、`spacing`、`jc`、段级 `rPr` 默认值）逐字节保留 | 修改样式本身（`styles.xml`）不属于写回范围 | — | 已实现 |
| 4 | 超链接 | Editable | `w:hyperlink` 作为**透明容器**：元素标签与属性（`r:id`、`w:anchor`、`w:history`）不占用任何文本槽，内部 run 按普通 run 进入模型，链接文本计入段落纯文本 | 链接内文本、链接前后文本、跨链接边界的替换都可编辑；边界光标归属"从该偏移开始的文本槽"：链接左边界输入落在链接内，右边界输入落在链接后的普通 run；删除全部链接文本保留空 `w:hyperlink`（不移除元素） | 只重写变化的 `<w:t>`；`<w:hyperlink ...>` 开闭标签与全部属性逐字节不变，其余部件（含 `word/_rels/document.xml.rels`）SHA-256 不变 | 修改链接目标/`r:id`/`w:anchor`，新增超链接，链接内的域，链接内的结构性编辑（在链接中新建段落）；链接内含 drawing/field/smartTag 时整段不进入模型 | 链接内含不支持结构时沿用段落警告（如 `contains a drawing or embedded object ...`） | 已实现 |
| 5 | 书签 | Editable | `bookmarkStart`/`bookmarkEnd` 作为段落或 run 内的不透明标记，不产生文本；标记之间与两侧文本全部进入段落 | 标记前、标记内、标记后、跨标记边界删除、标记位于同一段被编辑文本的两个 run 之间均可编辑 | 标记逐字节复制，位置与 id 顺序不变（含 id 重排顺序使用） | 新增/删除/重命名书签，依赖书签的交叉引用（名称与 id 只读） | — | 已实现 |
| 6 | 简单列表 | Editable | `w:pPr/w:numPr` 不进入模型，段落文本正常进入 | 列表段落文本可编辑 | `numPr` 与 `numbering.xml` 逐字节保留，部件哈希不变 | 修改列表层级/编号定义、把段落移入或移出列表、增删列表段落（结构性编辑被段落计数校验拒绝） | — | 已实现 |
| 7 | 表格文本 | Editable | `w:tbl`/`w:tr`/`w:tc` 作为**透明容器**：只有单元格里的 `w:p` 成为模型段落（一个单元格段落 = 一个模型段落），按文档顺序编号；`w:tblPr`、`w:tblGrid`（含 `w:gridCol`）、`w:trPr`、`w:tcPr`（宽度、合并、边框、底纹、阴影）为不透明标记，不占用任何文本槽 | 单元格段落文本按其文档顺序索引编辑；段内 `w:pPr`/`w:rPr` 由段落模板覆盖，编辑不触碰 | 只重写变化的 `<w:t>`；表格、行、单元格的开闭标签与上述属性组逐字节复制（模板区间严格嵌套在表格字节内，游标只复制间隙），未变化的单元格段落原样输出 | 增删行列、修改宽度/边框/合并/表格样式；表格级不可遍历标记（`w:sdt`、`w:customXml`、`w:altChunk`、非 Word 命名空间元素）使**整张表**退出模型；单元格段落内含字段/图片/修订/注释引用/公式/`w:sdt` 时该段退出模型、其余单元格仍可编辑 | 单元格段落级沿用既有段落警告（如 `table cell paragraph N contains a field (<w:fldChar>) ...`）；表格级为 `table N contains a content control (<w:sdt>); the whole table is preserved unchanged and is not editable` | 已实现 |
| 8 | 页眉页脚文本 | Editable（至少一个被引用部件成功导入）/ PreservedReadOnly（其余情况） | 在主部件关系部件中按 `r:id` 解析每个 `w:sectPr/w:headerReference`/`w:footerReference`，Target 相对主部件目录解析（支持 `/word/header1.xml` 绝对形式与 `../` 相对形式）；`w:hdr`/`w:ftr` 根与 `w:body` 一样作为**块容器**，每个页眉/页脚段落 = 一个模型段落，`w:pPr`/`w:rPr`、表格与超链接规则完全复用正文解析器；段落追加在全部正文段落之后：先是按引用顺序的页眉部件，再是按引用顺序的页脚部件，共享部件只导入一次 | 页眉/页脚段落按模型索引编辑；`paragraph_locations()` 标明每段属于哪个部件；结构与正文同一套校验 | 按部件分组渲染：只有发生变化的段落所在部件被重写，且只改 `<w:t>`；未变化的部件（含主文档）逐字节 raw copy，BOM 按部件保留；内容类型与关系部件永不重写；共享部件只写一次 | 新增/删除/继承页眉页脚，切换"首页不同/奇偶页"，改动节的引用关系（属于结构编辑，被段落计数/身份校验或能力开关拒绝）；引用解析不到内部部件；页眉/页脚内含 `w:altChunk` 或非 Word 根元素；外部（`TargetMode="External"`）目标 | 无法解析时：`the header reference rId3 has no relationship in /word/_rels/document.xml.rels; that header is preserved unchanged and is not editable`；部件不可用时：`header part /word/header1.xml could not be imported: ...; it is preserved unchanged and is not editable`；只读兜底：`the package declares or references header or footer parts, but none of them could be imported for editing; ...`；段落级沿用既有措辞（`header paragraph N contains a field ...`） | 已实现 |
| 9 | 脚注和尾注 | Unsupported | 含 `footnoteReference`/`endnoteReference` 的段落不进入模型；脚注/尾注部件不导入 | 引用所在段落整段不可编辑 | 引用段落与部件逐字节保留 | 编辑脚注/尾注文本、增删注释 | `body paragraph N contains a note reference (<w:footnoteReference>); it is preserved unchanged and is not editable` | 仅检测 |
| 10 | 批注 | PreservedReadOnly | `commentRangeStart`/`commentRangeEnd`/`commentReference` 为不透明标记；批注部件不导入 | 被批注的普通文本可编辑 | 锚点、引用与 `comments.xml` 逐字节保留 | 新增/回复/删除批注，编辑批注正文 | — | 仅检测 |
| 11 | 修订模式 | Unsupported | 含 `w:ins`/`w:del`/`moveFrom`/`moveTo`/`*PrChange` 等的段落不进入模型 | 整段不可编辑 | 修订标记逐字节保留 | 接受/拒绝修订、以修订模式编辑、显示/隐藏修订 | `body paragraph N contains a tracked revision (<w:ins>); it is preserved unchanged and is not editable` | 仅检测 |
| 12 | 字段和目录 | Unsupported | 含 `w:fldSimple`/`w:fldChar`/`w:instrText` 的段落不进入模型 | 整段不可编辑 | 字段指令与结果逐字节保留 | 更新字段、生成/更新目录、编辑 `TOC` 结果 | `body paragraph N contains a field (<w:fldChar>); it is preserved unchanged and is not editable` | 仅检测 |
| 附 | 图片/绘图/嵌入对象 | Unsupported | 含 `w:drawing`/`w:pict`/`w:object` 的段落不进入模型 | 整段不可编辑 | 整个绘图子树与媒体部件逐字节保留 | 插入/替换/裁剪图片、编辑文本框 | `body paragraph N contains a drawing or embedded object (<w:drawing>); it is preserved unchanged and is not editable` | 仅检测 |
| 附 | 公式 | Unsupported | 含 `m:oMath`/`m:oMathPara` 的段落不进入模型 | 整段不可编辑 | OMML 子树逐字节保留 | 编辑或新建公式 | `body paragraph N contains non-Word markup (<oMath>); it is preserved unchanged and is not editable` | 仅检测 |

未知正文块（非 `w:p`/`w:tbl`/`w:sectPr`）仍产生既有警告：
`body block <name> is preserved unchanged and is not editable`。
页眉/页脚部件中的未知块使用同一措辞，只把主语换成部件角色：
`header block <name> is preserved unchanged and is not editable`（或 `footer block`）。
第 8 项段落级警告同样按部件换主语：`header paragraph N contains a field (<w:fldChar>) ...`，
正文仍是 `body paragraph N ...`。

## 3. 能力开关如何约束保真写回

1. **不可编辑区永不进入模型。** 解析器只为一个"全部内联内容都是可编辑 run 文本或透明容器（`w:hyperlink`）内文本"的段落创建 `ParagraphTemplate`；不透明段落（字段、修订、图片、公式、注释引用，以及链接内含这些结构的段落、被表格级不可遍历标记保护的整张表）留在模板之间的字节间隙里，保存时原样复制。
2. **模型只能改文本。** 保真写回逐段校验段落数与 `ParagraphId` 身份；数量或身份不符（新增、删除、重排、外部替换）一律返回 `DocxError::UnsupportedFidelityEdit`，绝不猜测原始位置。增删表格行列、单元格段落、页眉或页脚段落同样命中这条校验。校验是全局的（跨全部部件），因此重排"正文段落"与"页眉段落"也会被拒绝。
3. **需要编辑只读结构 = 结构编辑 = 显式拒绝。** 由于这些段落不在模型中，任何"编辑它们"的意图只能通过改变模型结构表达，从而命中上述拒绝路径；不存在绕过能力开关去改写原始 XML 的 API。
4. **共存不变量由能力表判定。** 解析器对段落内的书签、批注锚点调用 `CapabilityId::allows_coexistence()`：只有 `Unsupported` 会排除段落，`Editable`/`PreservedReadOnly` 允许共存。这些标记不占用文本槽（`slot_bounds` 只划分可编辑 `<w:t>`），文本编辑只重写槽位，标记字节不变；新增文本按槽位归属并入相邻原始文本节点，因此不会丢失 `w:rPr`/`w:pPr`。
5. **超链接是透明容器而不是不透明标记。** 第 2 轮把 `w:hyperlink` 解析为 `Node::Transparent`：其子节点按"段落子节点"的规则处理，`w:r`/`w:t` 成为普通文本槽；链接标签本身只出现在槽间字节里，因此永远不会被重写。链接内出现不支持的元素（drawing、field、smartTag、非 Word 命名空间、嵌套段落）时仍走 `mark_not_editable`，整段逐字节保留并产生警告。
6. **表格结构是透明容器，单元格段落是普通段落。** 第 3 轮把 `w:tbl` 解析为 `Node::Table`（持有 `TableFrame` 快照：表格开始时的模型段落数与模板数），把 `w:tr`/`w:tc` 解析为 `Node::TableGroup`（纯标记、无状态）。二者只在"表格子节点"规则下派发：`w:p` → 普通 `Node::Paragraph`（`in_table = true`，警告措辞为 `table cell paragraph N`），嵌套 `w:tbl` → 新的 `TableFrame`（递归支持嵌套表格），`w:tblPr`/`w:tblGrid`/`w:tblPrEx`/`w:trPr`/`w:tcPr` 与 range 标记 → 不透明。因此单元格段落的模板区间严格嵌套在表格字节之内，模板之间仍严格递增、互不重叠，`render_parts` 的游标只复制表格字节并在 `<w:t>` 处落笔。
7. **表格级不可遍历标记回滚整张表。** `w:sdt`、`w:customXml`、`w:altChunk`、块级 `w:hyperlink` 或非 Word 命名空间元素出现在表格结构层时，解析器把该 `TableFrame` 标记为 poisoned，按快照截断模型段落与模板（已收集的单元格段落全部丢弃），并产生 `table N contains ...; the whole table is preserved unchanged and is not editable`。之后的表格子节点一律按不透明处理，不再产生段落，也不会错位。poisoned 只作用于最内层仍可遍历的表格，外层表格的其他单元格保持可编辑。
8. **页眉/页脚部件是"第二个块容器"。** 第 4 轮把同一个解析器参数化：主部件只接受 `w:document` 根（内含唯一 `w:body`），页眉/页脚部件接受 `w:hdr`/`w:ftr` 根（根元素本身就是块容器）或 `w:document`。`Parent::Body` 的派发规则（`w:p`、`w:tbl`、`w:sectPr`、未知块警告）被逐字复用，因此页眉里的表格、超链接、书签与"段落退出模型"的判定与正文完全一致，警告措辞按部件换成 `header/footer paragraph N`。每个 `ParagraphTemplate` 记录它来自哪个部件（`part` 索引），字节区间只在该部件的 XML 内有意义；段落身份 `ParagraphId` 用全局（跨部件）模板序号，因此编辑器与既有校验无需改动。
9. **按部件分组渲染，未变化部件逐字节保留。** `render_parts` 先用一份全局段落计数与身份校验（顺序、身份、部件内区间递增），再把每个段落的文本写回它所属部件的输出缓冲区，最后为每个部件补齐尾部字节。只有渲染结果与原字节不同的部件才进入重写集合，其余条目（包括未变化的主部件与页眉/页脚部件）走 `raw_copy_file`，BOM 标志按部件保存与恢复；`[Content_Types].xml` 与所有 `.rels` 永不进入重写集合。共享部件（被多个节引用或经多个关系指向同一 Target）只导入一次、只写一次，因为部件名去重发生在导入阶段。
10. **引用解析失败只降级、不失败。** 关系部件缺失或无法解析、`r:id` 找不到关系、关系类型与页眉/页脚不符、`TargetMode="External"`、Target 逃出包根或部件缺失、部件根不是 `w:hdr`/`w:ftr`/`w:document`、部件 XML 畸形 —— 全部转成 `FidelityWarning` 并让该部件保持只读；主文档解析失败仍按既有语义直接报错。只有至少一个部件成功导入时 `HeaderFooterText` 才是 `Editable`。

第 1 轮把超链接从"整段不可编辑"调整为"标记只读、周边文本可编辑"；第 2 轮进一步把链接文本纳入模型，但链接元素与其属性仍只读；第 3 轮用同样的"透明容器 + 不透明属性组"模式把单元格段落纳入模型，表格结构字节仍只读；第 4 轮把"块容器"抽象参数化，让页眉/页脚部件复用同一解析器，并把渲染从"一个主部件"扩展为"按部件分组、未变化部件逐字节 raw copy"。后续把某一项从 `Unsupported` 提升为可编辑时，只需扩展能力状态与文本建模，共存判定无需再改。

## 4. 各轮已实现与后续计划

- **第 1 轮（tranche 1）**：第 1 项普通正文段落；第 2 项基础字符样式；第 3 项段落样式；以及第 4–12 项与图片、公式的**结构检测与能力开关**（只读保留，不给编辑）。
- **第 2 轮（tranche 2）**：第 4 项超链接文本（透明容器，链接目标只读）；第 5 项书签（标记逐字节保留，名称/id 不可改）；第 6 项简单列表（`numPr` 与 `numbering.xml` 逐字节保留）。三项的能力状态提升为 `Editable`。
- **第 3 轮（tranche 3）**：第 7 项表格文本。`w:tbl`/`w:tr`/`w:tc` 成为透明结构容器，单元格段落按文档顺序进入模型；第 7 项能力状态提升为 `Editable`，消息说明"单元格段落文本可编辑，表格标记/合并/宽度/行列结构/边框/底纹/阴影逐字节保留，表格结构调整不支持"。工作流 H 的 `write_atomic` 文件写入路径未改动。
- **第 4 轮（tranche 4）**：第 8 项页眉页脚文本。新增关系部件解析与 Target 解析、`w:hdr`/`w:ftr` 根支持、按部件分组渲染；页眉/页脚段落追加在正文之后，`paragraph_locations()` 暴露每段所属部件；第 8 项在至少一个被引用部件成功导入时提升为 `Editable`，否则保持 `PreservedReadOnly` 并给出原因警告。工作流 H 的 `write_atomic` 文件写入路径未改动。
- **计划（后续轮次）**：9 脚注尾注 → 10 批注 → 11 修订模式（接受/拒绝）→ 12 字段与目录。每项按工作流要求补齐：导入模型 / 编辑规则 / 保真写回规则 / 不支持场景 / 警告信息 / 合成测试 / 真实 Office 样本 / 部件哈希检查。

公开面兼容性：`Capability`、`CapabilityId`、`CapabilityState` 为第 1 轮新增导出，`CapabilityId`/`CapabilityState` 标记 `#[non_exhaustive]`，后续新增变体不破坏调用方；第 4 轮新增 `HeaderFooterKind`、`ParagraphLocation` 与 `ImportedDocx::paragraph_locations()`（均为附加，新类型标记 `#[non_exhaustive]`），既有类型、错误变体、`FidelityWarning` 与全部既有签名未改动；`DocxError` 只新增 crate 内部的 `with_part` 辅助方法。

## 5. 合成测试与真实 Office 样本

- 合成测试位于 `crates/tiangong-docx/tests/fidelity.rs`，复用其中的确定性包构建器（`build_package_with_parts` 可声明页眉/页脚/脚注/尾注/批注/编号部件，第 4 轮新增 `build_header_footer_package` 生成带 `w:sectPr` 引用、关系部件条目与部件实体的包），覆盖：默认能力列表、14 种结构的能力检测、超链接与书签共存文本编辑、修订段落只读与拒绝、字符/段落样式字节保留、追加模型 run 时的 `rPr` 保留、非主部件 SHA-256 一致与"仅预期文本节点变化"。
- 第 2 轮新增：链接内/前/后编辑与跨边界替换、边界光标归属、删除全部链接文本保留空 `w:hyperlink`、`r:id` 与 `w:anchor` 两种链接的属性字节一致、书签前/内/后与跨标记删除、run 内标记与 id 复用顺序、列表段落文本编辑保留 `numPr` 与 `numbering.xml` 哈希、链接内 drawing/field 使整段不进入模型且结构性编辑被拒绝、以及 4–6 项状态为 `Editable` 且其余状态不变。
- 第 3 轮新增（`tests/fidelity.rs` 末尾"table cell text"小节）：2×2 表格单元格编辑（仅该 `<w:t>` 变化、`tblPr`/`tblGrid`/`trPr`/`tcPr`/`gridCol` 逐字节保留、重新导入得到 4 个单元格段落）；正文—表格—正文交错的文档顺序与中间单元格编辑；`gridSpan`+`vMerge` 合并单元格编辑（含 continuation 单元格的空 `<w:p/>` 原样保留）；嵌套表格递归编辑；单元格段落含字段时整段只读且同表另一单元格可编辑（警告 `table cell paragraph 1 contains a field ...`）；表格级 `w:sdt` 使整张表保留并给出 `table N contains a content control ...` 警告；新增单元格段落/重排单元格段落被 `UnsupportedFidelityEdit` 拒绝且不产生输出文件；表格包未改动保存全部件字节一致；表格段落内 `Editor` 撤销/重做后写回文本正确。
- 第 4 轮新增（`tests/fidelity.rs` 末尾"header and footer text"小节）：页眉编辑只改该部件的预期 `<w:t>`，主文档/其他页眉/页脚/`.rels`/`[Content_Types].xml` 的 SHA-256 不变，重新导入得到新页眉文本且正文不变；页脚编辑（保留 `w:pPr`）；同一节引用 default/first/even 三个页眉时的导入顺序与 `kind`；同一部件被两个节引用时只导入一次、只写一次（共享/链接页眉）；正文与页眉同一次保存（各部件只改预期文本节点）；含页眉页脚的包未改动保存时全部件字节一致；页眉段含字段时该段只读（警告 `header paragraph 1 contains a field ...`）而同部件另一段仍可编辑、字段指令字节不变；引用无法解析时导入成功、能力为 `PreservedReadOnly`、有警告、正文照常编辑保存；外来根（`w:altChunk`）部件整体只读且有警告；`paragraph_locations()` 与段落数对齐并正确区分正文/表格/页眉/页脚；页眉段落内 `Editor` 撤销/重做后写回文本正确；页眉内表格单元格文本可编辑且表格结构字节保留；页眉部件的 UTF-8 BOM 在重写后保留；自定义主部件名（`word/custom/main-document.xml`）通过自己的 `word/custom/_rels/main-document.xml.rels` 与相对 Target 解析页眉。`tests/package_fidelity.rs` 的旧"页眉页脚只读"期望已更新为"正文之后追加页眉页脚段落"。
- 真实 Office 样本方向：测试同时导入 `tests/support/office_samples.rs` 的确定性 `rich_docx()`（含标题样式、2×2 表格、图片、PAGE 字段、修订插入），断言其能力状态并断言 4 个单元格段落按文档顺序进入模型，无需真实 Word/WPS 文件。需要人工验证时设置 `TIANGONG_OFFICE_SAMPLE_DIR` 导出样本，按 `scripts/office/word-acceptance.ps1` / `wps-acceptance.ps1` 执行；Office 验收仍为外部步骤。**第 4 轮的页眉页脚路径只用合成包验证过，未在真实 Word/WPS 生成的包上验证。**

## 6. 已知限制

- 超链接只开放文本：不能修改 `r:id`/`w:anchor`/`w:history`，不能新增超链接，不能在链接内插入段落或域；删除全部链接文本会留下空 `w:hyperlink` 元素（这是保留链接标记的代价，Word 打开时表现为零宽链接）。
- 边界光标归属固定为"从该偏移开始的槽"：链接左边界输入进入链接，右边界输入落到链接后的普通 run；编辑器暂不提供"贴到哪一侧"的显式选择。
- 书签只能编辑其周围与内部文本，名称与 id 只读；重命名或重新编号需要后续轮次。
- 简单列表只能编辑段落文本；层级、编号定义以及增删列表段落都属于结构编辑，被段落计数/身份校验拒绝。
- 表格只开放单元格段落文本：一个单元格段落对应一个模型段落，段落顺序即文档顺序；增删行列、修改宽度/边框/合并/表格样式都属于结构编辑，被段落计数/身份校验拒绝。合并单元格（`gridSpan`、`vMerge` continuation）可以编辑其中的非空文本，合并标记逐字节保留，但 continuation 单元格里的空段落也是模型段落，编辑它会在该空 `<w:p/>` 内生成新 run。
- 嵌套表格递归支持，但一个单元格里"表格 + 表格后段落"的段落顺序由文档顺序决定，编辑器不提供表格网格导航；表格级不可遍历标记（`w:sdt`、`w:customXml`、`w:altChunk`、非 Word 命名空间元素）会使整张表退出模型，即使是仅包裹一行的内容控件。
- 页眉页脚只开放已有部件的文本：新增/删除页眉页脚、切换"首页不同/奇偶页"、改变节引用哪个部件都属于结构编辑（新增/删除段落会命中段落计数校验；改引用需要改写 `sectPr` 与关系部件，当前没有 API 能表达）。"页眉不同/链接到前一节"这类关系本身只读。
- 页眉页脚部件只在 `w:sectPr` 引用了它时才导入：包内存在但未被引用（或引用的关系/部件缺失）的部件不产生段落，`HeaderFooterText` 保持 `PreservedReadOnly` 并给出警告。没有被任何实现使用的属性（`w:type` 之外）不读取。
- `w:type` 相同的部件若被多个节以不同 `kind` 引用，`paragraph_locations()` 报告第一次引用的 `kind`。
- `write_as_new_docx` / `write_new_docx_file` 从模型新建最小包，会把模型里的页眉/页脚段落当作普通正文段落写入新的 `word/document.xml`（新包没有页眉页脚部件）。要保留页眉页脚必须用保真另存。
- 能力检测依赖 `[Content_Types].xml` 的 `Override`：仅靠 `Default` 扩展名映射声明、或声明了 `Override` 但 ZIP 中缺少实体的部件不会被报告。
- 批注、书签、超链接、列表、表格当前就地保留但不产生 `FidelityWarning`（保持既有行为；能力开关是新的查询入口）；只有表格级不可遍历标记、单元格段落内与页眉页脚段落内的不支持结构会产生警告。
- 修订只检测，不提供接受/拒绝、不提供修订模式编辑。
- 能力列表是导入时快照，保真另存不会改写它；后续轮次扩展能力时需要重新导入或引入新的迁移语义。
