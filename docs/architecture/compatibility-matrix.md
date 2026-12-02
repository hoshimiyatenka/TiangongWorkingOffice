# 兼容性矩阵

- 基线：`9a9b49f`（分支 `phase1-p0-offline`；A2/A5/A6 的落地见 [Z](../workflows/Z-docx-adapter.md)、[AA](../workflows/phase1-office-acceptance.md)、[AB](../workflows/phase1-windows-installer.md)，窗口层的落地见 [AC](../workflows/AC-desktop-app.md)）
- 作用：按 crate 汇总公开 API 面、支持的格式、保存/写回能力与 DOCX 可编辑范围，并列出平台、MSRV、依赖许可和不支持项。
- 依据：各 crate 的 `src/lib.rs` 导出、`Cargo.toml`、`Cargo.lock`、`deny.toml`、[docx-editable-scope.md](docx-editable-scope.md) 与对应工作流报告。未执行或未记录的验证不写成结论。

## 1. 工作区事实

| 项目 | 值 | 来源 |
| --- | --- | --- |
| 包版本 | `0.1.0` | `Cargo.toml` `[workspace.package]` |
| Rust edition | 2024 | 同上 |
| MSRV | `rust-version = "1.89"`；CI `msrv` job（ubuntu-latest，Rust 1.89.0，`cargo check --workspace --all-targets --locked`）；本机已装 1.89 并实测通过 | 同上 |
| 许可 | `AGPL-3.0-only`（仅第 3 版）+ 第 7(b) 节署名条款 | `Cargo.toml`、[LICENSE](../../LICENSE)、[LICENSE-ATTRIBUTION.md](../../LICENSE-ATTRIBUTION.md) |
| resolver | 3 | `Cargo.toml` |
| 工作区成员 | 10 项：`tiangong-app`、`tiangong-canvas`、`tiangong-cli`、`tiangong-docx`、`tiangong-docx-adapter`、`tiangong-formula`、`tiangong-pptx`、`tiangong-session`、`tiangong-shell`、`tiangong-xlsx` | `Cargo.toml` |
| 工作区外成员 | `apps/tiangong-desktop`：独立工作区（自带 `Cargo.lock` 与 `deny.toml`），不进根工作区的测试与许可审计面 | 同上、[AC](../workflows/AC-desktop-app.md) |
| CI 平台 | `windows-latest`、`ubuntu-latest` | [.github/workflows/ci.yml](../../.github/workflows/ci.yml) |
| 本机特殊要求 | Windows 构建需 `RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`；CI 不使用该垫片 | 各工作流 `Validation` 小节、`ci.yml` 注释 |

## 2. 格式与能力总览

| 能力 | DOCX | XLSX | PPTX |
| --- | --- | --- | --- |
| 打开/解析 | 是（WordprocessingML；解析接受 transitional 与 strict 命名空间） | 是（SpreadsheetML；过渡与 strict 关系类型） | 是（PresentationML；过渡与 strict 关系类型） |
| 文本编辑 | 是，范围项 1–10（见 §4） | 是：单元格值/公式、批量填充、样式序号复制 | 是：形状文本替换、形状位置/尺寸/旋转 |
| 结构编辑 | DOCX 编辑器可在内存中拆分/合并段落；保真写回拒绝段落数量、身份或顺序变化 | 是：行列增删、工作表增删改名（公式文本不随引用平移） | 是：幻灯片删除/排序/复制、图片字节替换 |
| 保真写回 | 是（只重写变化的 `<w:t>`，其余部件逐字节复制） | 是（只重写脏工作表/工作簿/关系/内容类型部件） | 是（只重写脏幻灯片/演示文稿部件） |
| 新建最小包 | 是（纯文本 DOCX，`write_new_docx` / `write_as_new_docx`） | 否 | 否 |
| 渲染/GUI | 窗口层有文本视图（一段一行、固定行高、无换行无滚动），未人工验收 | 仅占位视图（保存/另存为可用） | 仅占位视图（保存/另存为可用） |
| 无 GUI 的命令/视图层 | `tiangong-docx-adapter`：段落文本视图、字素光标与选区、可保存编辑集（换行与字符格式显式拒绝） | `tiangong-formula`：28 个冻结函数、三态缓存写回 | `tiangong-canvas`：EMU → 幻灯片空间 → 逻辑空间、命中测试 |
| 无 GUI 的应用层 | `tiangong-app`：标签栏、可编辑文本面板、UTF-16 输入桥、组合期状态、按键表、视图快照（58 条测试） | 同左 | 同左 |
| 窗口层 | `apps/tiangong-desktop`（独立工作区）：GPUI 0.2.2 窗口、标签/工具栏/状态栏、`handle_input` 绑定、原生文件对话框 | 同左；渲染与 IME 未人工验收 | 同左；仅 Windows |
| 真实 Office 重开验收 | WPS Writer 侧已脚本化通过（2026-12-02，见 [D](../workflows/D-office-acceptance.md)；本机 `Word.Application` 由 WPS 注册，Microsoft Word 侧仍需外部机器） | 未执行 | 未执行 |

格式识别由 `tiangong-session` 负责：扩展名只是线索，以 `[Content_Types].xml` 的主部件内容类型为准；`.doc`/`.xls`/`.ppt` 旧二进制格式在读取前拒绝；`.docm`、`.xlsb` 等会被识别为对应家族但导入失败（见 [M-session.md](../workflows/M-session.md)）。`tiangong-docx` 也能导入严格 OOXML 关系/元素命名空间；XLSX/PPTX 按本地名匹配 transitional 与 strict 元素。

## 3. 各 crate 的公开 API 面与写回能力

### 3.1 `tiangong-docx`

- **公开类型**：`Document`、`Paragraph`、`TextRun`；`ImportedDocx`、`ParagraphLocation`、`HeaderFooterKind`、`DocxError`；`FidelityWarning`；`Capability`、`CapabilityId`、`CapabilityState`；编辑器类型 `Editor`、`EditCommand`、`EditOutcome`、`BatchOutcome`、`EditError`、`TextPosition`、`TextRange`、`HistoryStats` 及常量 `DEFAULT_HISTORY_BUDGET_BYTES`、`DEFAULT_MAX_HISTORY_TRANSACTIONS`。
- **公开函数**：`import_docx`、`import_docx_file`、`write_new_docx`、`write_new_docx_file`。
- **`ImportedDocx` 方法**：`document`/`document_mut`/`into_document`、`replace_document`、`paragraph_locations`、`source_path`、`warnings`、`capabilities`、`capability`、`write_as_new_docx`、`write_fidelity_copy`、`write_fidelity_copy_file`。
- **支持格式**：DOCX（`.docx`）。旧二进制 `.doc` 与宏启用 `.docm` 不属于可导入范围（会话层拒绝或导入失败）。
- **写回能力**：两种策略共用临时文件—结构校验—替换的原子写入；失败保留原目标。保真写回只改变化段落的文本节点；新建导出只写正文段落（页眉/页脚/脚注/尾注/批注段落不会进入新包）。
- **文档**：[docx-editable-scope.md](docx-editable-scope.md)、[document-model.md](document-model.md)、[H](../workflows/H-docx-write-strategy.md)。

### 3.2 `tiangong-xlsx`

- **公开类型**：`CellAddress`、`CellRange`、`MAX_COLUMN_INDEX`、`MAX_ROW_INDEX`；`XlsxError`、`XlsxWarning`；`ImportedXlsx`；编辑 API `EditableWorkbook`、`EditableWorksheet`、`CellInput`、`MAX_SHEET_NAME_CHARACTERS`、`validate_sheet_name`；模型 `Cell`、`CellAlignment`、`CellFormat`、`CellValue`、`ColumnInfo`、`Formula`、`FormulaKind`、`PaneState`、`PreservedPart`、`PreservedPartKind`、`RowInfo`、`Sheet`、`SheetKind`、`SheetPane`、`SheetRelationship`、`SheetRelationshipKind`、`SheetVisibility`、`Styles`、`TargetMode`、`Workbook`、`Worksheet`；`limits` 模块的部件与容器大小上限。
- **公开函数**：`import_xlsx`、`import_xlsx_file`；编辑类上的 `open`/`open_file`/`from_import`、`sheet_mut`、`insert_sheet`/`rename_sheet`/`remove_sheet`、`write_fidelity_copy`/`write_fidelity_copy_file`，以及工作表上的 `set_cell`/`set_cell_a1`/`set_formula`/`clear_cell`/`clear_formula`/`fill`/`copy_style`/`insert_rows`/`remove_rows`/`insert_columns`/`remove_columns`。
- **支持格式**：XLSX（`.xlsx`，以及只读导入的宏启用 `.xlsm`，带警告）。`.xlsb`/`.xls` 不支持。
- **写回能力**：保真另存只重写脏工作表、工作簿、关系与 `[Content_Types].xml`；未改动部件逐字节复制。字符串单元格写为 `inlineStr`，`sharedStrings.xml` 保持不变；设置公式会丢弃旧 `<v>` 缓存并由表格应用打开时重算，公式文本本身不计算，行列平移**不**调整公式引用；样式只复制序号，不改 `styles.xml`。文件保存使用临时文件—结构校验—原子替换。会话层已接入该保真保存（`Session::save`/`save_as`).
- **文档**：[I-xlsx-readonly.md](../workflows/I-xlsx-readonly.md)、[J-xlsx-edit.md](../workflows/J-xlsx-edit.md)。

### 3.3 `tiangong-pptx`

- **公开类型**：`PptxError`、`PptxWarning`；`ImportedPptx`；编辑 API `PptxEditor`、`PptxEditError`、`ShapeGeometryEdit`、`ShapeEditability`；模型 `Presentation`、`Slide`、`SlideSize`、`Shape`、`AutoShape`、`Picture`、`GroupShape`、`GraphicFrame`、`GraphicFrameKind`、`UnsupportedShape`、`ShapeCommon`、`ShapeKind`、`Transform`、`Emu`、`Point`、`Size`、`TextBody`、`Paragraph`、`Run`、`RunKind`、`RunProperties`、`TextAlignment`、`Placeholder`、`Background`、`Color`、`Theme`、`ThemeColor`、`ThemeColors`、`LayoutRef`、`MasterRef`、`Notes`、`NotesMasterRef`、`PptxRelationship`、`PptxRelationshipKind`、`PreservedPart`、`PreservedPartKind`、`TargetMode` 等；`limits` 模块。
- **公开函数**：`import_pptx`、`import_pptx_file`；`PptxEditor` 上的 `open`/`open_package`/`open_file`、`replace_text_in_shape`/`replace_text_in_slide`/`replace_text_in_presentation`、`edit_shape_geometry` 与位置/尺寸/旋转辅助方法、`delete_slide`/`move_slide`/`duplicate_slide`、`replace_picture_image`、`package`/`save_to`/`save_to_file`/`write_fidelity_copy`/`write_fidelity_copy_file`。
- **支持格式**：PPTX（`.pptx`）。`.ppt` 旧二进制格式在读取前拒绝。
- **写回能力**：保真另存只重写脏幻灯片与演示文稿部件；未改动部件原样复制（压缩方式、时间戳、权限、ZIP 注释保留）。支持形状文本替换、形状几何、幻灯片删除/排序/复制与图片字节替换；图表、SmartArt、OLE、动画/切换、母版/版式/主题与备注保持只读，编辑请求返回 `Unsupported`。会话层已接入该保真保存（`Session::save`/`save_as`）。
- **文档**：[K-pptx-readonly.md](../workflows/K-pptx-readonly.md)、[L-pptx-edit.md](../workflows/L-pptx-edit.md)。

### 3.4 `tiangong-session`

- **公开类型**：`Session`；`SessionDocument`、`DocumentState`、`SaveState`；`DocumentFormat`、`DetectedFormat`、`FormatEvidence`、`LegacyFormat`；`FormatDetectError`、`FormatError`、`SessionError`、`SessionWarning`；`RecentFiles`、`DEFAULT_RECENT_FILES_CAPACITY`；`AutoSaveHook`、`AutosaveDecision`、`AutosaveOutcome`、`AutosavePolicy`；`LockProbe`。
- **公开函数**：`detect_format`、`detect_format_bytes`、`probe_writable`。
- **写回能力**：三种格式都走各自 crate 的保真保存（DOCX `write_fidelity_copy_file`、XLSX `EditableWorkbook`、PPTX `PptxEditor`）；`save_as_new_docx` 仅 DOCX 的有损正文导出且不改会话状态；`revert` 三格式均从源文件重载；目标扩展名与内容家族不符时 `ExtensionMismatch`。
- **文档**：[M-session.md](../workflows/M-session.md)。

### 3.5 `tiangong-cli`

- **公开类型**：`CommandOutcome`；常量 `EXIT_OK`、`EXIT_FAILURE`、`EXIT_USAGE`。
- **公开函数**：`run(&[String]) -> CommandOutcome`；二进制 `tiangong`（`src/main.rs` 薄包装）。
- **子命令**：`inspect`、`verify`、`hash`、`export`、`replace`、`benchmark`、`validate`、`import`。`export` 对三种格式写保真副本（DOCX 另有 `--new-docx` 正文导出），`replace`/`import` 写 DOCX；`validate` 对三种格式在内存中重序列化并再导入比较。
- **依赖**：组合前四个 crate，外加工作区同版本 `zip`（读取 `hash --part`）；无自行实现的 XML/OPC 解析器。
- **文档**：[N-cli.md](../workflows/N-cli.md)。

### 3.6 桌面决策层 crate（均不含 GUI 依赖）

| Crate | 公开 API 要点 | 是否写盘 | 文档 |
| --- | --- | --- | --- |
| `tiangong-docx-adapter` | `DocxAdapter`（`new`/`from_editor`/`editor_snapshot`/`document`/`text`/`paragraph_text`/`selection_text`/`execute`/`capabilities`）、`EditRequest`、`Motion`、`FormatRequest`、`Outcome`、`Refusal`、`EditCapabilities` | 否；保存仍走 `Session` | [Z](../workflows/Z-docx-adapter.md) |
| `tiangong-shell` | `Shell`（`open`/`close`/`resolve_close`/`save`/`save_as`/`revert`/`mark_modified`）、`SessionId`、`Capabilities`、`CloseOutcome`、`CloseDecision`、`ShellEvent`、`ShellError`、`OpenError`/`OpenFailure` | 只经 `Session::save`/`save_as` | [Y](../workflows/Y-shell-commands.md) |
| `tiangong-formula` | `recalculate(&mut EditableWorkbook)`、`SUPPORTED_FUNCTIONS`（28 个）、`Recalculation`、`FormulaError` | 否；写回经 `tiangong-xlsx` 的缓存接口 | [W](../workflows/W-a3-formula-adapter.md) |
| `tiangong-canvas` | `Viewport`、幻灯片/逻辑空间坐标与命中测试 | 否 | [X](../workflows/X-canvas-coordinates.md) |
| `tiangong-app` | `App`（`open`/`command`/`can`/`view`/`save`/`close`/`resolve_close`/替换与组合接口）、`Command`、`Effect`、`Notice`、`DocxPane`、`DisplayText`、`AppView` 一族、`Key`/`KeyPress`/`command_for`、`text` 模块的 UTF-16 桥 | 只经 `Shell` → `Session::save`/`save_as` | [AC](../workflows/AC-desktop-app.md) |

这五个 crate 都只依赖本工作区的格式 crate（`tiangong-docx-adapter` 与 `tiangong-app` 另需已在依赖图中的 `unicode-segmentation`），没有新增第三方包，也没有渲染器。

窗口层 `apps/tiangong-desktop` 不在同一个工作区：它依赖 `gpui 0.2.2` 与 `rfd 0.18.0`（Windows 目标下 489 个包，含 BSD 系与 MPL-2.0），因此拥有独立的 `Cargo.lock`、独立的 `deny.toml` 与独立的 CI job。根工作区的十项成员与上述许可审计面不因它改变。

## 4. DOCX 可编辑范围矩阵（12 项）

完整规则（导入模型、编辑规则、保真写回规则、不支持场景、警告文本）见 [docx-editable-scope.md §2](docx-editable-scope.md)。下表是该矩阵的摘要。

| # | 项 | 状态 | 一句话说明 |
| --- | --- | --- | --- |
| 1 | [普通正文段落](docx-editable-scope.md) | Editable | 段落文本按字素簇编辑，只重写变化的 `<w:t>`；不能增删/重排段落。 |
| 2 | [基础字符样式](docx-editable-scope.md) | Editable | 文本可编辑，`w:rPr`（样式、粗斜体、颜色、字号、字体）逐字节保留；不能在模型中新增独立格式 run。 |
| 3 | [段落样式](docx-editable-scope.md) | Editable | 文本可编辑，`w:pPr` 逐字节保留；修改 `styles.xml` 不属于写回范围。 |
| 4 | [超链接](docx-editable-scope.md) | Editable | 链接文本可编辑；`r:id`/`w:anchor` 与链接标记只读，不能新增链接或改目标。 |
| 5 | [书签](docx-editable-scope.md) | Editable | 标记内外文本可编辑；书签名称、id、数量只读。 |
| 6 | [简单列表](docx-editable-scope.md) | Editable | 列表段落文本可编辑；`numPr` 与 `numbering.xml` 逐字节保留，层级/增删段落属结构编辑。 |
| 7 | [表格文本](docx-editable-scope.md) | Editable | 单元格段落文本可编辑；表格、行列、宽度、合并、边框等结构只读。 |
| 8 | [页眉页脚文本](docx-editable-scope.md) | Editable（至少一个被引用部件成功导入）/ PreservedReadOnly | 页眉/页脚段落文本可编辑；新增/删除页眉页脚、改节引用属结构编辑。 |
| 9 | [脚注和尾注](docx-editable-scope.md) | Editable（被引用注释部件成功导入）/ Unsupported | 注释段落文本可编辑；注释 id、分隔符注、编号设置只读。 |
| 10 | [批注](docx-editable-scope.md) | Editable（正文引用且批注部件成功导入）/ PreservedReadOnly | 批注文本可编辑；作者/日期/锚点/引用只读。 |
| 11 | [修订模式](docx-editable-scope.md) | **Unsupported（刻意）** | 含 `w:ins`/`w:del` 等修订标记的段落退出模型；接受/拒绝修订需要修订栈与结果重排，与当前“段落身份 + 文本槽”模型不兼容。 |
| 12 | [字段和目录](docx-editable-scope.md) | **Unsupported（刻意）** | 含 `w:fldSimple`/`w:fldChar`/`w:instrText` 的段落退出模型；更新字段/目录需要重算并替换结果 run，改变 run 结构。 |

图片/绘图/嵌入对象与公式同属 `Unsupported`（附录项）：整段逐字节保留，只检测并告警。能力列表是导入时快照，保真保存不改写它。

## 5. 依赖与许可

运行时依赖（`Cargo.lock` 实际解析版本）：

| 依赖 | 声明 | 锁定版本 | 用于 |
| --- | --- | --- | --- |
| `quick-xml` | `0.42.0` | 0.42.0 | docx/xlsx/pptx 的 XML 解析；IronCalc 要求 `^0.42` |
| `similar` | `3.2.1` | 3.2.1 | docx 计算变化文本节点 |
| `zip` | `9.0.5`（仅 `deflate`） | 9.0.5 | 四个 crate 读写 OPC 包（cli 仅读取 `hash --part`） |
| `unicode-segmentation` | `1.12.0` | 1.13.3 | docx 字素簇坐标 |
| `tempfile`（dev） | `3.20.0` | 3.27.0 | 文件级测试 |
| `sha2`（dev） | `0.10.9` | 0.10.9 | 测试比较部件哈希 |
| `roxmltree`（dev） | `0.21.2` | 0.21.2 | 独立 XML 良构校验 |

- `tiangong-session` 不引入任何第三方依赖；`tiangong-cli` 只把工作区已在用的同版本 `zip` 变为直接依赖，不新增第三方包。
- `deny.toml` 的许可允许列表：`MIT`、`Apache-2.0`、`Apache-2.0 WITH LLVM-exception`、`Unicode-3.0`、`Zlib`、`Unlicense`、`AGPL-3.0-only`；`wildcards = "deny"`，`multiple-versions = "warn"`，无 per-crate 例外。
- `advisories` job 当前仍为非阻塞；历史快照在旧版 `quick-xml 0.37.5`/`zip 2.6.1` 上报告 8 条公告。锁文件已升级至 `quick-xml 0.42.0`/`zip 9.0.5`。`cargo deny check advisories` 已在本机实测 `advisories ok`，CI 运行 `46884569047` 的 advisories job 同样报 `advisories ok`。

## 6. 不支持 / 已知限制（跨 crate 汇总）

- **会话层已覆盖三格式保存**：`Session::save`/`save_as` 对 DOCX/XLSX/PPTX 都调用各自 crate 的保真写入；XLSX/PPTX 仍没有“新建最小包”，`save_as_new_docx` 仅限 DOCX。
- **窗口层已有最小实现，但未人工验收**：`apps/tiangong-desktop` 能启动窗口、打开/保存 DOCX、编辑正文、拖选、粘贴与组合输入；但没有任何截图，光标位置、DPI、输入法候选窗、剪贴板与指针精度都还没有人眼确认。XLSX/PPTX 在该窗口里只有占位视图（保存与另存为可用，编辑不可用）。窗口是独立工作区，根工作区的测试与许可审计面不包含 GPUI。
- **DOCX alpha 不提供段落换行与字符格式**：`tiangong-docx-adapter` 对换行、段首退格、段尾删除、跨段替换与粗体/斜体/下划线/字号统一返回 `Refusal`，因为保真写回要求段落数量与身份顺序不变、`TextRun` 也没有 run 属性可写（见 [Z](../workflows/Z-docx-adapter.md)）。
- **DOCX 不编辑修订、字段与目录**（第 11–12 项）；图片、绘图、公式只保留不编辑；超链接目标、书签名称、列表层级、表格结构、页眉页脚/注释/批注的结构与元数据都只读。
- **真实 Office 验收只有 WPS 一侧**：2026-12-02 在本机用 `scripts/office/wps-acceptance.ps1` 对确定性合成 DOCX 完成了一次脚本化重开+另存并通过（文本、样式、表格、图片、域、修订均保留，见 [D](../workflows/D-office-acceptance.md)）。本机没有安装 Microsoft Word，`Word.Application` 由 WPS Office 注册，因此 `word-acceptance.ps1` 的通过结果不能算作 Word 验收；Word 侧与跨应用重开仍需外部机器。XLSX/PPTX 没有对应验收脚本。
- **测试不含 Office/LibreOffice 产物**：XLSX/PPTX 只用测试内构造的最小包验证；LibreOffice、Google Sheets、加密包等生产者未覆盖（I/K 的 Untested 小节）。
- **MSRV 与 CI**：工作区 `rust-version` 为 1.89（`statrs 0.19.1` 的硬下限，由 `ironcalc_base 0.9.1` 引入）；CI 的 `msrv` job 固定 Rust 1.89.0 并执行 `cargo check --all-targets --locked`；本机已装 1.89 并实测通过。1.85→1.88→1.89 的演进见 [Q-ci.md](../workflows/Q-ci.md)。
- **依赖公告**：quick-xml 与 zip 已迁移到评估的修复版本；当前 RustSec 数据库扫描尚未由远端 CI 确认，advisory job 暂不阻塞其他门禁。
- **会话层限制**：最近文件不持久化、无崩溃恢复发现、无跨保存撤销；保存目标只校验扩展名而不重新嗅探内容；`revert` 无冲突检测；占用探测是尽力而为（安全 Rust 无法申请 Win32 共享模式）。
- **CLI 限制**：`hash` 是 FNV-1a 64 非加密摘要（SHA-256 需新依赖，属后续决策）；`replace` 不支持跨段或 CR/LF；`validate` 只比较段落文本；输出无 JSON/静默模式；`hash --part` 的 ZIP64/加密/压缩方法支持范围取决于工作区共享的 `zip` 读取器。
- **XLSX 编辑边界**：行列平移不调整公式引用文本；样式定义不可编辑；重命名工作表不重写定义名称/打印区域等引用。会话层已接入 XLSX 保真保存。公式重算由独立 crate `tiangong-formula` 负责：`set_formula` 仍只写 `<f>` 并清缓存，`recalculate` 用 28 个冻结函数把引擎结果写成缓存；白名单外、空文本与 `#CIRC!` 一律不写缓存（见 [W-a3-formula-adapter.md](../workflows/W-a3-formula-adapter.md)）。
- **PPTX 编辑边界**：文本替换要求匹配位于单个 `<a:t>` 内（不合并 run）；复制幻灯片不复制备注/批注；无新建版式幻灯片；图表/动画/母版只读；删除幻灯片不清理孤立媒体。
