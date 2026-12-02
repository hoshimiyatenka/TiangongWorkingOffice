# DOCX 可编辑范围与能力开关（工作流 G）

- 状态：第 6 轮（tranche 6）完成，范围项 4–10（超链接文本、书签、简单列表、表格文本、页眉页脚文本、脚注尾注文本、批注文本）已开放为 Editable，11–12 仍仅做结构检测
- 基线：`43a2a71`（merge integration/phase3-gh；第 5 轮开放脚注尾注文本）
- 分支：`wf/g6-docx-comments`
- Crate：`crates/tiangong-docx`
- 作用：定义 DOCX 可编辑范围的 12 项矩阵、能力开关（capability）公开 API、保真写回门禁，并明确各轮已实现与后续计划的边界。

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

第 5 轮新增（同为附加）：

- `ParagraphLocation::Footnote { part, id }` / `ParagraphLocation::Endnote { part, id }`：一个模型段落属于哪个注释部件、哪一条注释（`id` 为 `w:footnote`/`w:endnote` 的 `w:id` 原文，如 `"1"`）。变体追加在既有变体之后，枚举仍为非穷尽；
- 段落顺序因此固定为：全部正文段落 → 页眉部件（按引用顺序）→ 页脚部件（按引用顺序）→ 脚注部件 → 尾注部件。

第 6 轮新增（同为附加）：

- `ParagraphLocation::Comment { part, id }`：一个模型段落属于哪个批注部件、哪一条批注（`id` 为 `w:comment` 的 `w:id` 原文，如 `"0"`）。变体追加在既有变体之后，枚举仍为非穷尽；
- 段落顺序扩展为：全部正文段落 → 页眉部件（按引用顺序）→ 页脚部件（按引用顺序）→ 脚注部件 → 尾注部件 → 批注部件（按部件内文档顺序）。批注部件在正文之后、且只在正文确实引用批注时才导入。

`Paragraph` 的相等性、`ParagraphId` 身份、编辑器 API 均未改变；部件信息只存在于上述附加元数据中。

状态语义：

- **Editable**：结构内的文本可经文档模型编辑，并由保真写回落到原始 `<w:t>`。第 1–3 项，以及第 2 轮开放的超链接文本、书签旁文本、简单列表文本、第 3 轮开放的表格单元格段落文本、第 4 轮开放的页眉页脚段落文本、第 5 轮开放的注释段落文本、第 6 轮开放的批注段落文本都属于此类。
- **PreservedReadOnly**：结构本身永不修改、逐字节保留；同一段落中与之共存的普通文本仍可编辑（批注锚点）。页眉页脚与批注只在"没有任何被引用部件成功导入"时保持此状态。
- **Unsupported**：结构使所在段落不进入可编辑模型，整段逐字节保留；要编辑需后续轮次的能力开关（字段、修订、图片、公式），或在注释部件无法导入时描述注释引用。

第 1–3 项始终以 `Editable` 报告；可选结构仅在包内出现时报告一次，未出现则不出现（`capability(id)` 返回 `None`）。页眉页脚、脚注尾注与批注是"状态按导入结果决定"的结构：`CapabilityId::state()` 给出的是无部件导入时的默认值（页眉页脚与批注 `PreservedReadOnly`，脚注尾注 `Unsupported`），导入层在部件成功导入时用 `Editable` 覆盖，并在消息中说明原因。

`FidelityWarning` 保持原样：能力开关是附加的结构化视图，不替换也不减少既有警告。检测在三处进行，共用同一判定：

1. 主文档 XML 扫描（`fidelity.rs` 的解析器，记录元素类型并决定段落是否可编辑），同时记录 `w:sectPr` 中的 `w:headerReference`/`w:footerReference`（`r:id` + `w:type`）；
2. 主文档注释与批注引用预扫描（`scan_note_references` 与 `scan_comment_references`，只读元素局部名与 `id` 属性）：得到被引用的脚注/尾注 id 集合与"正文是否引用了批注"，决定是否尝试导入注释/批注部件；
3. 主部件的关系部件（`word/_rels/document.xml.rels`，路径按主部件名推导）：解析 `Relationship` 的 Id/Type/Target/TargetMode，把页眉/页脚引用与注释/批注关系解析到包内部件；关系部件只读一次、按需告警；
4. 包级部件（`docx.rs` 读取 `[Content_Types].xml` 的 `Override` 并校验 ZIP 实体存在）：页眉、页脚、脚注、尾注、批注。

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
| 9 | 脚注和尾注 | Editable（至少一个被引用的注释部件成功导入）/ Unsupported（其余情况，与第 4 轮前一致） | 主文档预扫描 `w:footnoteReference`/`w:endnoteReference` 的 id；只有正文确实引用某类注释时才尝试导入对应部件（`w:footnotes`/`w:endnotes`，经主部件关系部件按关系 Type 解析，支持 transitional/strict 命名空间与自定义部件名）；`w:footnotes`/`w:endnotes` 根是**块容器**，其中每个 `w:footnote`/`w:endnote` 又是**透明块容器**（与表格框架同构）：其内部 `w:p` 成为模型段落、`w:tbl` 走共享表格规则，`w:pPr`/`w:rPr`/超链接/书签规则完全复用；分隔符注（`w:type="separator"`、`"continuationSeparator"`、`"continuationNotice"` 及约定 id -1/0）不是注释正文，不进入模型、逐字节保留；注释内的引用标记 `w:footnoteRef`/`w:endnoteRef` 为共存内联标记，其旁文本照常可编辑 | 注释段落按模型索引编辑（追加在正文/页眉/页脚段落之后）；`paragraph_locations()` 给出 `Footnote`/`Endnote` 与部件名、注释 id；引用所在正文段落在对应部件导入后仍可编辑：`w:footnoteReference`/`w:endnoteReference` 作为共存标记逐字节保留（含 `w:customMarkFollows`、run 属性），不贡献文本 | 按部件分组渲染：只有发生变化的段落所在部件被重写，且只改 `<w:t>`；未变化的注释部件、正文、页眉页脚、关系部件与内容类型逐字节 raw copy（BOM 按部件保留）；注释 id、分隔符注、编号设置（`settings.xml`/`w:sectPr` 的 `w:footnotePr`/`w:endnotePr`）永不重写 | 增删注释或注释段落、改变编号格式/起始编号/编号方式（结构性编辑被段落计数/身份校验拒绝，其余没有 API 能表达）；注释部件缺失/无法解析/关系指向外部或不属于包内；注释部件根不是对应 `w:footnotes`/`w:endnotes`；注释内含 `w:sdt`/`w:customXml`/`w:altChunk`/块级修订时整条注退出模型；注释段落内含字段/图片/修订/公式时该段退出模型、同部件其他段仍可编辑 | 无法导入时：`footnote part /word/footnotes.xml is not usable (...); it is preserved unchanged and is not editable`、`the main document references footnotes but /word/_rels/document.xml.rels has no footnotes relationship; footnote text is preserved unchanged and is not editable`、`footnote part /word/footnotes.xml could not be imported: ...`；未导入时引用段落仍报 `body paragraph N contains a note reference (<w:footnoteReference>); it is preserved unchanged and is not editable`；注释级别 `footnote 1 contains a content control (<w:sdt>); the whole footnote is preserved unchanged and is not editable`；注释段落级 `footnote paragraph N contains a field (<w:fldChar>) ...` | 已实现 |
| 10 | 批注 | Editable（正文引用了批注且批注部件成功导入）/ PreservedReadOnly（其余情况） | 正文预扫描 `w:commentRangeStart`/`w:commentRangeEnd`/`w:commentReference` 的存在性；只有正文确实引用批注时才尝试导入 `word/comments.xml`（部件名可自定义，经主部件关系部件按关系 Type 解析，支持 transitional/strict 命名空间）；`w:comments` 根是**块容器**，其中每个 `w:comment` 又是**透明块容器**（与注释/表格框架同构）：其 `w:p` 成为模型段落、`w:tbl` 走共享表格规则；`w:comment` 的 `w:id`/`w:author`/`w:date`/`w:initials` 全部留在模板间的字节间隙里，不进入模型 | 批注段落按模型索引编辑（追加在正文/页眉/页脚/脚注/尾注段落之后，按部件内文档顺序）；`paragraph_locations()` 给出 `Comment` 与部件名、批注 id；引用所在正文段落在批注部件导入后仍可编辑：`w:commentReference` 作为 run 级共存标记逐字节保留（含 `w:customMarkFollows` 与 run 属性），不贡献文本；`w:commentRangeStart`/`w:commentRangeEnd` 始终作为共存锚点，可跨 run、跨段落 | 按部件分组渲染：只有发生变化的段落所在部件被重写，且只改 `<w:t>`；未变化的批注部件、正文、页眉页脚、注释、关系部件与内容类型逐字节 raw copy（BOM 按部件保留）；批注 id、作者/日期/缩写、锚点与引用永不重写 | 增删批注或批注段落、重新指向锚点/引用、编辑批注元数据（结构性编辑被段落计数/身份校验拒绝，其余没有 API 能表达）；批注部件缺失/无法解析/关系指向外部或不属于包内；批注部件根不是 `w:comments`；单条批注内含 `w:sdt`/`w:customXml`/`w:altChunk`/块级修订时整条批注退出模型；批注段落内含字段/图片/修订/公式/注释引用时该段退出模型、同部件其他段仍可编辑 | 无法导入时：`comments part /word/comments.xml is not usable (...); it is preserved unchanged and is not editable`、`the main document references comments but /word/_rels/document.xml.rels has no comments relationship; comment text is preserved unchanged and is not editable`、`comments part /word/comments.xml could not be imported: ...`；未导入时引用段落仍报 `body paragraph N contains a comment reference (<w:commentReference>); it is preserved unchanged and is not editable`；能力只读兜底警告 `the package references comments but no referenced comments part could be imported for editing; ...`；批注级别 `comment 0 contains a content control (<w:sdt>); the whole comment is preserved unchanged and is not editable`；批注段落级 `comment paragraph N contains a field (<w:fldChar>) ...` | 已实现 |
| 11 | 修订模式 | Unsupported | 含 `w:ins`/`w:del`/`moveFrom`/`moveTo`/`*PrChange` 等的段落不进入模型 | 整段不可编辑 | 修订标记逐字节保留 | 接受/拒绝修订、以修订模式编辑、显示/隐藏修订 | `body paragraph N contains a tracked revision (<w:ins>); it is preserved unchanged and is not editable` | 仅检测 |
| 12 | 字段和目录 | Unsupported | 含 `w:fldSimple`/`w:fldChar`/`w:instrText` 的段落不进入模型 | 整段不可编辑 | 字段指令与结果逐字节保留 | 更新字段、生成/更新目录、编辑 `TOC` 结果 | `body paragraph N contains a field (<w:fldChar>); it is preserved unchanged and is not editable` | 仅检测 |
| 附 | 图片/绘图/嵌入对象 | Unsupported | 含 `w:drawing`/`w:pict`/`w:object` 的段落不进入模型 | 整段不可编辑 | 整个绘图子树与媒体部件逐字节保留 | 插入/替换/裁剪图片、编辑文本框 | `body paragraph N contains a drawing or embedded object (<w:drawing>); it is preserved unchanged and is not editable` | 仅检测 |
| 附 | 公式 | Unsupported | 含 `m:oMath`/`m:oMathPara` 的段落不进入模型 | 整段不可编辑 | OMML 子树逐字节保留 | 编辑或新建公式 | `body paragraph N contains non-Word markup (<oMath>); it is preserved unchanged and is not editable` | 仅检测 |

未知正文块（非 `w:p`/`w:tbl`/`w:sectPr`）仍产生既有警告：
`body block <name> is preserved unchanged and is not editable`。
页眉/页脚部件中的未知块使用同一措辞，只把主语换成部件角色：
`header block <name> is preserved unchanged and is not editable`（或 `footer block`）。
注释部件中的未知块同样换主语：`footnote block <name> ...`（或 `endnote block`），批注部件为 `comment block <name> ...`。
第 8 项段落级警告同样按部件换主语：`header paragraph N contains a field (<w:fldChar>) ...`，
第 9 项为 `footnote paragraph N ...` / `endnote paragraph N ...`，
第 10 项为 `comment paragraph N ...`，
正文仍是 `body paragraph N ...`。

## 3. 能力开关如何约束保真写回

1. **不可编辑区永不进入模型。** 解析器只为一个"全部内联内容都是可编辑 run 文本或透明容器（`w:hyperlink`）内文本"的段落创建 `ParagraphTemplate`；不透明段落（字段、修订、图片、公式、注释与批注引用，以及链接内含这些结构的段落、被表格级不可遍历标记保护的整张表）留在模板之间的字节间隙里，保存时原样复制。
2. **模型只能改文本。** 保真写回逐段校验段落数与 `ParagraphId` 身份；数量或身份不符（新增、删除、重排、外部替换）一律返回 `DocxError::UnsupportedFidelityEdit`，绝不猜测原始位置。增删表格行列、单元格段落、页眉或页脚段落同样命中这条校验。校验是全局的（跨全部部件），因此重排"正文段落"与"页眉段落"也会被拒绝。
3. **需要编辑只读结构 = 结构编辑 = 显式拒绝。** 由于这些段落不在模型中，任何"编辑它们"的意图只能通过改变模型结构表达，从而命中上述拒绝路径；不存在绕过能力开关去改写原始 XML 的 API。
4. **共存不变量由能力表判定。** 解析器对段落内的书签、批注锚点调用 `CapabilityId::allows_coexistence()`：只有 `Unsupported` 会排除段落，`Editable`/`PreservedReadOnly` 允许共存。这些标记不占用文本槽（`slot_bounds` 只划分可编辑 `<w:t>`），文本编辑只重写槽位，标记字节不变；新增文本按槽位归属并入相邻原始文本节点，因此不会丢失 `w:rPr`/`w:pPr`。`w:commentReference` 是唯一的例外：它不查静态能力表，而查本次导入的共存结果（见第 15 条）。
5. **超链接是透明容器而不是不透明标记。** 第 2 轮把 `w:hyperlink` 解析为 `Node::Transparent`：其子节点按"段落子节点"的规则处理，`w:r`/`w:t` 成为普通文本槽；链接标签本身只出现在槽间字节里，因此永远不会被重写。链接内出现不支持的元素（drawing、field、smartTag、非 Word 命名空间、嵌套段落）时仍走 `mark_not_editable`，整段逐字节保留并产生警告。
6. **表格结构是透明容器，单元格段落是普通段落。** 第 3 轮把 `w:tbl` 解析为 `Node::Table`（持有 `TableFrame` 快照：表格开始时的模型段落数与模板数），把 `w:tr`/`w:tc` 解析为 `Node::TableGroup`（纯标记、无状态）。二者只在"表格子节点"规则下派发：`w:p` → 普通 `Node::Paragraph`（`in_table = true`，警告措辞为 `table cell paragraph N`），嵌套 `w:tbl` → 新的 `TableFrame`（递归支持嵌套表格），`w:tblPr`/`w:tblGrid`/`w:tblPrEx`/`w:trPr`/`w:tcPr` 与 range 标记 → 不透明。因此单元格段落的模板区间严格嵌套在表格字节之内，模板之间仍严格递增、互不重叠，`render_parts` 的游标只复制表格字节并在 `<w:t>` 处落笔。
7. **表格级不可遍历标记回滚整张表。** `w:sdt`、`w:customXml`、`w:altChunk`、块级 `w:hyperlink` 或非 Word 命名空间元素出现在表格结构层时，解析器把该 `TableFrame` 标记为 poisoned，按快照截断模型段落与模板（已收集的单元格段落全部丢弃），并产生 `table N contains ...; the whole table is preserved unchanged and is not editable`。之后的表格子节点一律按不透明处理，不再产生段落，也不会错位。poisoned 只作用于最内层仍可遍历的表格，外层表格的其他单元格保持可编辑。
8. **页眉/页脚部件是"第二个块容器"。** 第 4 轮把同一个解析器参数化：主部件只接受 `w:document` 根（内含唯一 `w:body`），页眉/页脚部件接受 `w:hdr`/`w:ftr` 根（根元素本身就是块容器）或 `w:document`。`Parent::Body` 的派发规则（`w:p`、`w:tbl`、`w:sectPr`、未知块警告）被逐字复用，因此页眉里的表格、超链接、书签与"段落退出模型"的判定与正文完全一致，警告措辞按部件换成 `header/footer paragraph N`。每个 `ParagraphTemplate` 记录它来自哪个部件（`part` 索引），字节区间只在该部件的 XML 内有意义；段落身份 `ParagraphId` 用全局（跨部件）模板序号，因此编辑器与既有校验无需改动。
9. **按部件分组渲染，未变化部件逐字节保留。** `render_parts` 先用一份全局段落计数与身份校验（顺序、身份、部件内区间递增），再把每个段落的文本写回它所属部件的输出缓冲区，最后为每个部件补齐尾部字节。只有渲染结果与原字节不同的部件才进入重写集合，其余条目（包括未变化的主部件与页眉/页脚部件）走 `raw_copy_file`，BOM 标志按部件保存与恢复；`[Content_Types].xml` 与所有 `.rels` 永不进入重写集合。共享部件（被多个节引用或经多个关系指向同一 Target）只导入一次、只写一次，因为部件名去重发生在导入阶段。
10. **引用解析失败只降级、不失败。** 关系部件缺失或无法解析、`r:id` 找不到关系、关系类型与页眉/页脚不符、`TargetMode="External"`、Target 逃出包根或部件缺失、部件根不是 `w:hdr`/`w:ftr`/`w:document`、部件 XML 畸形 —— 全部转成 `FidelityWarning` 并让该部件保持只读；主文档解析失败仍按既有语义直接报错。只有至少一个部件成功导入时 `HeaderFooterText` 才是 `Editable`。
11. **注释部件是"第三个块容器"，注释引用是"条件共存标记"。** 第 5 轮把注释部件接入同一个解析器：`w:footnotes`/`w:endnotes` 根作为块容器，其子节点 `w:footnote`/`w:endnote` 又各自作为与 `TableFrame` 同构的透明块容器（记录段落/模板快照，可整条回滚）；`w:p` 与 `w:tbl` 分别走既有的"段落"与"表格"规则，因此注释内的 pPr/rPr、超链接、书签、合并单元格、嵌套表格与正文完全同一条代码路径，警告主语换成 `footnote`/`endnote`。分隔符注与续行分隔符注按 `w:type` 与约定 id（-1/0）识别，直接作为不透明字节保留、不产生模板。注释内的 `w:footnoteRef`/`w:endnoteRef`（以及可能出现的 `w:separator`/`w:continuationSeparator`）是无文本的共存标记，因此"引用标记 + 正文"的普通注段落仍然可编辑。
12. **注释引用的可编辑性是"按导入结果"决定的，而不是静态能力表。** 正文里的 `w:footnoteReference`/`w:endnoteReference` 默认（`Unsupported`）仍让所在段落退出模型。为了在解析正文之前就知道"注释文本是否会导入"，导入流程先做两件轻量事：预扫描正文的注释引用 id，按关系 Type 解析并**试解析**对应注释部件；只有试解析成功的部件才进入导入计划，同时把"该类型注释引用可与文本共存"传给正文解析器。因此"部件缺失/关系无法解析/部件无法解析"三种情况都退回第 4 轮前行为（段落退出模型 + 警告），不存在"引用可编辑但注释只读"的中间状态。
13. **未变化部件仍逐字节保留。** 注释部件与页眉/页脚部件共用同一渲染路径（`render_parts` 的全局段落计数/身份/顺序校验 + 按部件缓冲 + 未变化部件 `raw_copy_file`），因此注释 id、分隔符注、`w:footnotePr`/`w:endnotePr` 与 `settings.xml` 永远不被重写；改动注释文本以外的任何东西（增删注释、增删注释段落、重排注释）都会命中段落计数/身份校验并被拒绝。
14. **批注部件是"第四个块容器"，复用注释的透明容器机制。** 第 6 轮把 `w:comments` 根接入同一解析器：根是块容器，每个 `w:comment` 是与 `ContainerFrame`（原 `NoteFrame`，现同时服务注释与批注）同构的透明块容器，记录段落/模板快照以便整条回滚；`w:p` 与 `w:tbl` 分别走既有的"段落"与"表格"规则，因此批注内的 pPr/rPr、超链接、书签、表格与正文完全同一条代码路径，警告主语换成 `comment`。与注释不同，`w:comment` 没有"分隔符"概念，因此 `w:type` 与约定 id（-1/0）的判定只对注释部件生效——批注 id 0 是正常批注。
15. **批注引用的可编辑性也是"按导入结果"决定的，且批注部件只在被引用时导入。** 导入流程先预扫描正文是否出现 `w:commentRangeStart`/`w:commentRangeEnd`/`w:commentReference`；只有出现过才按关系 Type 解析并**试解析** `word/comments.xml`，试解析成功的部件才进入导入计划，同时把"批注引用可与文本共存"传给正文解析器。因此：部件导入时 `w:commentReference` 作为 run 级共存标记逐字节保留、其段落可编辑；部件缺失/关系无法解析/部件无法解析时引用让段落退出模型并产生警告（与注释引用同一规则）。`w:commentRangeStart`/`w:commentRangeEnd` 不查导入结果，始终作为段落级共存锚点保留（它们本身不含文本），可跨 run 与跨段落。包内声明了 `word/comments.xml` 但正文没有任何批注引用时，该部件不导入、不产生段落，`Comments` 保持 `PreservedReadOnly` 并给出警告（见第 6 节）。
16. **批注部件与注释/页眉页脚共用同一渲染与哈希规则。** 每个 `w:comment` 的开始标签（含 `w:id`/`w:author`/`w:date`/`w:initials`）位于模板之间的字节间隙，永不进入文本槽；因此改动批注文本只会重写该段落的 `<w:t>`，批注元数据、锚点、引用、关系部件与内容类型逐字节不变。增删批注（或批注段落）会改变全局段落计数，被 `UnsupportedFidelityEdit` 拒绝且不产生输出文件。

第 1 轮把超链接从"整段不可编辑"调整为"标记只读、周边文本可编辑"；第 2 轮进一步把链接文本纳入模型，但链接元素与其属性仍只读；第 3 轮用同样的"透明容器 + 不透明属性组"模式把单元格段落纳入模型，表格结构字节仍只读；第 4 轮把"块容器"抽象参数化，让页眉/页脚部件复用同一解析器，并把渲染从"一个主部件"扩展为"按部件分组、未变化部件逐字节 raw copy"；第 5 轮把"透明块容器"模式复用到注释容器、把"共存标记"从静态能力表扩展为按导入结果决定；第 6 轮把同一机制复用到批注容器，并把"注释引用"的条件共存推广为"批注引用"的条件共存。后续把某一项从 `Unsupported` 提升为可编辑时，只需扩展能力状态与文本建模，共存判定无需再改。

## 4. 各轮已实现与后续计划

- **第 1 轮（tranche 1）**：第 1 项普通正文段落；第 2 项基础字符样式；第 3 项段落样式；以及第 4–12 项与图片、公式的**结构检测与能力开关**（只读保留，不给编辑）。
- **第 2 轮（tranche 2）**：第 4 项超链接文本（透明容器，链接目标只读）；第 5 项书签（标记逐字节保留，名称/id 不可改）；第 6 项简单列表（`numPr` 与 `numbering.xml` 逐字节保留）。三项的能力状态提升为 `Editable`。
- **第 3 轮（tranche 3）**：第 7 项表格文本。`w:tbl`/`w:tr`/`w:tc` 成为透明结构容器，单元格段落按文档顺序进入模型；第 7 项能力状态提升为 `Editable`，消息说明"单元格段落文本可编辑，表格标记/合并/宽度/行列结构/边框/底纹/阴影逐字节保留，表格结构调整不支持"。工作流 H 的 `write_atomic` 文件写入路径未改动。
- **第 4 轮（tranche 4）**：第 8 项页眉页脚文本。新增关系部件解析与 Target 解析、`w:hdr`/`w:ftr` 根支持、按部件分组渲染；页眉/页脚段落追加在正文之后，`paragraph_locations()` 暴露每段所属部件；第 8 项在至少一个被引用部件成功导入时提升为 `Editable`，否则保持 `PreservedReadOnly` 并给出原因警告。工作流 H 的 `write_atomic` 文件写入路径未改动。
- **第 5 轮（tranche 5）**：第 9 项脚注尾注文本。关系部件改为"只读一次、按需告警"，新增注释引用预扫描、`w:footnotes`/`w:endnotes` 根与 `w:footnote`/`w:endnote` 透明块容器、分隔符注识别、`w:footnoteRef`/`w:endnoteRef` 共存标记；注释段落追加在页眉页脚段落之后，`paragraph_locations()` 新增 `Footnote`/`Endnote`；正文注释引用在对应部件导入后作为共存标记留在可编辑段落里，否则维持第 4 轮前行为。第 9 项在至少一个被引用注释部件成功导入时提升为 `Editable`，否则保持 `Unsupported` 并给出原因警告。工作流 H 的 `write_atomic` 文件写入路径未改动，工作流 I 的 crate 未触碰。
- **第 6 轮（tranche 6）**：第 10 项批注文本。新增批注引用预扫描（`w:commentRangeStart`/`w:commentRangeEnd`/`w:commentReference`）、按关系 Type 解析 `word/comments.xml`（部件名可自定义，支持 transitional/strict）、`w:comments` 根与 `w:comment` 透明块容器、run 级 `w:commentReference` 条件共存标记；批注段落追加在尾注段落之后，`paragraph_locations()` 新增 `Comment`。第 10 项在正文引用批注且批注部件成功导入时提升为 `Editable`，否则保持 `PreservedReadOnly` 并给出原因警告，此时引用段落退回"退出模型"行为（与第 5 轮注释引用一致）。工作流 H 的 `write_atomic` 文件写入路径未改动，工作流 I 的 crate 未触碰。
- **仍不支持（后续轮次）**：**11 修订模式**（含修订标记的段落退出模型，不提供接受/拒绝）与 **12 字段与目录**（字段段落退出模型，不提供更新）。这两项在本轮刻意保持 `Unsupported`：接受/拒绝修订需要一套"修订栈 + 逐条决策 + 结果重排"的编辑模型，更新字段/目录需要重新计算结果并替换结果 run，二者都会改变段落的 run 结构与文本归属（而不只是重写既有 `<w:t>` 的内容），与当前"段落身份 + 文本槽保真写回"的模型不兼容，必须先引入新的编辑模型。每项补齐时按工作流要求提供：导入模型 / 编辑规则 / 保真写回规则 / 不支持场景 / 警告信息 / 合成测试 / 真实 Office 样本 / 部件哈希检查。

公开面兼容性：`Capability`、`CapabilityId`、`CapabilityState` 为第 1 轮新增导出，`CapabilityId`/`CapabilityState` 标记 `#[non_exhaustive]`，后续新增变体不破坏调用方；第 4 轮新增 `HeaderFooterKind`、`ParagraphLocation` 与 `ImportedDocx::paragraph_locations()`（均为附加，新类型标记 `#[non_exhaustive]`）；第 5 轮给 `ParagraphLocation` 追加 `Footnote`/`Endnote` 两个变体；第 6 轮再追加 `Comment` 变体（该枚举已是非穷尽，调用方必须带通配分支）。六轮都没有新增或改动任何公开函数签名、错误变体或 `FidelityWarning` 字段；`DocxError` 仍只有 crate 内部的 `with_part` 辅助方法。`CapabilityId::Comments` 的静态 `state()` 仍为 `PreservedReadOnly`，`message()` 改为说明"部件导入后批注文本可编辑、否则引用段落只读"，与第 5 轮 `FootnotesEndnotes` 的"静态默认 + 导入覆盖"模式一致。

## 5. 合成测试与真实 Office 样本

- 合成测试位于 `crates/tiangong-docx/tests/fidelity.rs`，复用其中的确定性包构建器（`build_package_with_parts` 可声明页眉/页脚/脚注/尾注/批注/编号部件，第 4 轮新增 `build_header_footer_package` 生成带 `w:sectPr` 引用、关系部件条目与部件实体的包，第 5 轮把它扩展为也可声明 footnotes/endnotes 关系并通过 `build_notes_package` 复用，第 6 轮再扩展为可声明 comments 关系并通过 `build_comments_package` 复用），覆盖：默认能力列表、14 种结构的能力检测、超链接与书签共存文本编辑、修订段落只读与拒绝、字符/段落样式字节保留、追加模型 run 时的 `rPr` 保留、非主部件 SHA-256 一致与"仅预期文本节点变化"。
- 第 2 轮新增：链接内/前/后编辑与跨边界替换、边界光标归属、删除全部链接文本保留空 `w:hyperlink`、`r:id` 与 `w:anchor` 两种链接的属性字节一致、书签前/内/后与跨标记删除、run 内标记与 id 复用顺序、列表段落文本编辑保留 `numPr` 与 `numbering.xml` 哈希、链接内 drawing/field 使整段不进入模型且结构性编辑被拒绝、以及 4–6 项状态为 `Editable` 且其余状态不变。
- 第 3 轮新增（`tests/fidelity.rs` 末尾"table cell text"小节）：2×2 表格单元格编辑（仅该 `<w:t>` 变化、`tblPr`/`tblGrid`/`trPr`/`tcPr`/`gridCol` 逐字节保留、重新导入得到 4 个单元格段落）；正文—表格—正文交错的文档顺序与中间单元格编辑；`gridSpan`+`vMerge` 合并单元格编辑（含 continuation 单元格的空 `<w:p/>` 原样保留）；嵌套表格递归编辑；单元格段落含字段时整段只读且同表另一单元格可编辑（警告 `table cell paragraph 1 contains a field ...`）；表格级 `w:sdt` 使整张表保留并给出 `table N contains a content control ...` 警告；新增单元格段落/重排单元格段落被 `UnsupportedFidelityEdit` 拒绝且不产生输出文件；表格包未改动保存全部件字节一致；表格段落内 `Editor` 撤销/重做后写回文本正确。
- 第 4 轮新增（`tests/fidelity.rs` 末尾"header and footer text"小节）：页眉编辑只改该部件的预期 `<w:t>`，主文档/其他页眉/页脚/`.rels`/`[Content_Types].xml` 的 SHA-256 不变，重新导入得到新页眉文本且正文不变；页脚编辑（保留 `w:pPr`）；同一节引用 default/first/even 三个页眉时的导入顺序与 `kind`；同一部件被两个节引用时只导入一次、只写一次（共享/链接页眉）；正文与页眉同一次保存（各部件只改预期文本节点）；含页眉页脚的包未改动保存时全部件字节一致；页眉段含字段时该段只读（警告 `header paragraph 1 contains a field ...`）而同部件另一段仍可编辑、字段指令字节不变；引用无法解析时导入成功、能力为 `PreservedReadOnly`、有警告、正文照常编辑保存；外来根（`w:altChunk`）部件整体只读且有警告；`paragraph_locations()` 与段落数对齐并正确区分正文/表格/页眉/页脚；页眉段落内 `Editor` 撤销/重做后写回文本正确；页眉内表格单元格文本可编辑且表格结构字节保留；页眉部件的 UTF-8 BOM 在重写后保留；自定义主部件名（`word/custom/main-document.xml`）通过自己的 `word/custom/_rels/main-document.xml.rels` 与相对 Target 解析页眉。`tests/package_fidelity.rs` 的旧"页眉页脚只读"期望已更新为"正文之后追加页眉页脚段落"。
- 第 5 轮新增（`tests/fidelity.rs` 末尾"footnote and endnote text"小节，新增 16 个测试）：注释文本编辑只改 `word/footnotes.xml`（或 `word/endnotes.xml`）的预期 `<w:t>`，正文/页眉/页脚/`.rels`/`[Content_Types].xml` 的 SHA-256 不变，分隔符注与 `w:footnoteRef`/`w:pPr`/`w:rPr` 字节保留，重新导入得到新注释文本；同一部件两条注释一次保存各改一处；分隔符注/续行分隔符注不进入模型且未被警告、未改动保存全部件字节一致（该用例使用带换行缩进的"Word 形状"注释部件）；正文注释引用（含 `w:customMarkFollows` 与 run 属性）在注释导入后仍可编辑且引用字节不变；注释段落含字段时该段只读（警告 `footnote paragraph 1 contains a field ...`）而同注另一段仍可编辑、字段指令字节不变；整条注含 `w:sdt` 时整注退出模型（警告 `footnote 1 contains a content control ...`）而同部件另一条注仍可编辑；注释部件缺失/关系不存在时导入成功、引用段落退出模型、能力为 `Unsupported`、有警告且正文照常保存；`paragraph_locations()` 与段落数对齐并正确标注 `Footnote`/`Endnote` 与注释 id；注释段落内 `Editor` 撤销/重做后写回文本正确；新增/删除注释段落被 `UnsupportedFidelityEdit` 拒绝且不产生输出文件；注释内表格单元格文本可编辑且表格结构字节保留；含脚注/尾注/页眉的包未改动保存时全部件字节一致；声明但未被引用的注释部件不产生段落、能力保持 `Unsupported` 且保存字节一致；`write_as_new_docx` 不把注释段落写进新正文。
- 第 6 轮新增（`tests/fidelity.rs` 末尾"comment text"小节，新增 15 个测试）：批注文本编辑只改 `word/comments.xml` 的预期 `<w:t>`，正文/页眉/页脚/脚注/`.rels`/`[Content_Types].xml` 的 SHA-256 不变，`w:commentRangeStart`/`w:commentRangeEnd`/`w:commentReference` 与 `w:comment` 的 `w:id`/`w:author`/`w:date`/`w:initials` 字节保留，重新导入得到新批注文本且正文文本不变；同一部件两条批注一次保存各改一处；正文批注引用（含 `w:customMarkFollows` 风格 run 属性）在批注导入后仍可编辑且引用与元数据字节不变；锚点跨 run、跨段落时两段都可编辑且锚点字节不变；声明但未被引用的批注部件不产生段落、能力保持 `PreservedReadOnly`、有警告且保存字节一致；批注部件缺失/关系不存在时导入成功、引用段落退出模型、能力为 `PreservedReadOnly` 且有警告，正文照常编辑保存；批注段落含字段时该段只读（警告 `comment paragraph 1 contains a field ...`）而同胞段落仍可编辑、字段指令字节不变；批注内表格单元格文本可编辑且表格结构字节保留；整条批注含 `w:sdt` 时整注退出模型（警告 `comment 0 contains a content control ...`）而另一条批注仍可编辑；`paragraph_locations()` 与段落数对齐并正确标注 `Comment` 与批注 id；批注段落内 `Editor` 撤销/重做后写回文本正确；新增/删除批注段落被 `UnsupportedFidelityEdit` 拒绝且不产生输出文件；含批注/页眉的包（批注部件带换行缩进）未改动保存时全部件字节一致；`write_as_new_docx` 不把批注段落写进新正文。第 1 轮两个总结性用例（`capability_detection_covers_every_optional_structure_in_the_package`、`editing_text_keeps_every_read_only_structure_verbatim`）的期望按"未导入批注部件时引用段落只读"更新。
- 真实 Office 样本方向：测试同时导入 `tests/support/office_samples.rs` 的确定性 `rich_docx()`（含标题样式、2×2 表格、图片、PAGE 字段、修订插入），断言其能力状态并断言 4 个单元格段落按文档顺序进入模型，无需真实 Word/WPS 文件。需要人工验证时设置 `TIANGONG_OFFICE_SAMPLE_DIR` 导出样本，按 `scripts/office/word-acceptance.ps1` / `wps-acceptance.ps1` 执行；Office 验收仍为外部步骤。**第 4 轮的页眉页脚路径、第 5 轮的注释路径与第 6 轮的批注路径都只用合成包验证过，未在真实 Word/WPS 生成的包上验证。**

## 6. 已知限制

- 超链接只开放文本：不能修改 `r:id`/`w:anchor`/`w:history`，不能新增超链接，不能在链接内插入段落或域；删除全部链接文本会留下空 `w:hyperlink` 元素（这是保留链接标记的代价，Word 打开时表现为零宽链接）。
- 边界光标归属固定为"从该偏移开始的槽"：链接左边界输入进入链接，右边界输入落到链接后的普通 run；编辑器暂不提供"贴到哪一侧"的显式选择。
- 书签只能编辑其周围与内部文本，名称与 id 只读；重命名或重新编号需要后续轮次。
- 简单列表只能编辑段落文本；层级、编号定义以及增删列表段落都属于结构编辑，被段落计数/身份校验拒绝。
- 表格只开放单元格段落文本：一个单元格段落对应一个模型段落，段落顺序即文档顺序；增删行列、修改宽度/边框/合并/表格样式都属于结构编辑，被段落计数/身份校验拒绝。合并单元格（`gridSpan`、`vMerge` continuation）可以编辑其中的非空文本，合并标记逐字节保留，但 continuation 单元格里的空段落也是模型段落，编辑它会在该空 `<w:p/>` 内生成新 run。
- 嵌套表格递归支持，但一个单元格里"表格 + 表格后段落"的段落顺序由文档顺序决定，编辑器不提供表格网格导航；表格级不可遍历标记（`w:sdt`、`w:customXml`、`w:altChunk`、非 Word 命名空间元素）会使整张表退出模型，即使是仅包裹一行的内容控件。
- 页眉页脚只开放已有部件的文本：新增/删除页眉页脚、切换"首页不同/奇偶页"、改变节引用哪个部件都属于结构编辑（新增/删除段落会命中段落计数校验；改引用需要改写 `sectPr` 与关系部件，当前没有 API 能表达）。"页眉不同/链接到前一节"这类关系本身只读。
- 页眉页脚部件只在 `w:sectPr` 引用了它时才导入：包内存在但未被引用（或引用的关系/部件缺失）的部件不产生段落，`HeaderFooterText` 保持 `PreservedReadOnly` 并给出警告。没有被任何实现使用的属性（`w:type` 之外）不读取。
- 脚注尾注只开放已有注释的文本：新增/删除注释、增删注释段落、改变编号格式/起始编号/编号方式都属于结构编辑（段落计数/身份校验拒绝，或根本没有 API 可表达）。注释 id、分隔符注与 `settings.xml` 中的编号设置只读。
- 注释部件只在正文确实引用了该类注释时才导入：包内声明了 `word/footnotes.xml` 但正文没有任何 `w:footnoteReference` 时，该部件不产生段落，`FootnotesEndnotes` 仍被检测到但保持 `Unsupported`。反过来，正文引用了注释但部件解析失败时同样退回"引用段落只读"。
- 注释内的引用标记 `w:footnoteRef`/`w:endnoteRef` 与 `w:separator`/`w:continuationSeparator` 作为共存标记保留：它们不贡献文本，因此注释段落的模型文本不包含自动编号/分隔符字形。
- `w:footnote`/`w:endnote` 的 `w:type` 与约定 id（-1/0）共同判定"分隔符注"；若某生产方用 id 0 存放正常注释，该注释会被当作分隔符注而保持只读（不产生段落，也不破坏字节）。
- 注释部件在导入时会被解析两次（正文解析前试解析一次以决定引用是否可共存，定序后再解析一次以取得正确的段落身份），大注释部件会因此多一次 O(n) 解析开销。
- 批注只开放已有批注的文本：新增/回复/删除批注、重新指向锚点或引用、编辑 `w:author`/`w:date`/`w:initials` 都属于结构编辑（段落计数/身份校验拒绝，或根本没有 API 可表达）。`w:comment` 的 `w:id` 与元数据、`w:commentRangeStart`/`w:commentRangeEnd`、`w:commentReference` 全部只读。
- 批注部件只在正文确实引用了批注时才导入：包内声明了 `word/comments.xml` 但正文没有任何 `w:commentRangeStart`/`w:commentRangeEnd`/`w:commentReference` 时，该部件不产生段落，`Comments` 仍被检测到但保持 `PreservedReadOnly` 并给出警告。反过来，正文引用了批注但部件缺失/关系无法解析/部件解析失败时，`w:commentReference` 让所在段落退出模型（警告 `body paragraph N contains a comment reference ...`），这与第 5 轮的注释引用规则一致；`w:commentRangeStart`/`w:commentRangeEnd` 本身不含文本，仍作为共存锚点保留，因此锚点段落可能仍可编辑而引用段落只读。
- 与注释不同，`w:comment` 没有"分隔符"概念，批注 id 0 是正常批注；`w:type` 与约定 id 的判定只作用于注释部件。批注部件在导入时同样会被解析两次（正文解析前试解析一次、定序后再解析一次）。
- `w:commentReference` 的共存是 run 级判定；段落级出现（非标准位置）同样只在批注部件导入时共存，否则整段退出模型。
- `w:type` 相同的页眉/页脚部件若被多个节以不同 `kind` 引用，`paragraph_locations()` 报告第一次引用的 `kind`。
- `write_as_new_docx` / `write_new_docx_file` 从模型新建最小包，会把模型里的页眉/页脚/注释/批注段落当作普通正文段落写入新的 `word/document.xml`（新包没有这些部件）。要保留页眉页脚、注释与批注必须用保真另存。
- 能力检测依赖 `[Content_Types].xml` 的 `Override`：仅靠 `Default` 扩展名映射声明、或声明了 `Override` 但 ZIP 中缺少实体的部件不会被报告。
- 书签、超链接、列表、表格当前就地保留但不产生 `FidelityWarning`（保持既有行为；能力开关是新的查询入口）；只有表格级不可遍历标记、单元格段落内、页眉页脚段落内、注释段落/注释内与批注段落/批注内的不支持结构，以及无法导入的注释/批注引用会产生警告。
- 修订只检测，不提供接受/拒绝、不提供修订模式编辑；字段与目录只检测，不提供更新。这两项（矩阵第 11、12 项）刻意保持 `Unsupported`：接受/拒绝修订需要"修订栈 + 逐条决策 + 结果重排"的编辑模型，更新字段/目录需要重新计算结果并替换结果 run，都会改变 run 结构与文本归属，超出"重写既有 `<w:t>` 内容"的当前模型，需先引入新的编辑模型。
- 能力列表是导入时快照，保真另存不会改写它；后续轮次扩展能力时需要重新导入或引入新的迁移语义。
