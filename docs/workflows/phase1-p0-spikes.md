# Phase 1 P0 技术切片执行记录（A1 / A3 / A5 / A6）

- Status: spike 部分通过；A1/A3/A6 的本机可验证部分已产出证据，A5 样本清单仍缺 10 个来源样本，A2/A4 仅完成 RFC 适配准备
- Branch: `phase1-p0-offline`
- Baseline: `aee81b9`（远端 CI 全绿）
- Scope: 按 [phase1-p0-gates.md](phase1-p0-gates.md) 的六项闸门执行真实 spike，记录命令、版本、哈希与失败边界

## 前置条件更新（2026-12-02 晚）

上一版 `phase1-p0-gates.md` 记录的网络与工具阻塞已部分解除，实测结果如下。

| 项目 | 现状 | 证据 |
| --- | --- | --- |
| crates.io | **已恢复** | `cargo search gpui` 返回 `gpui = "0.2.2"`；`cargo info gpui` 成功下载 crate；`curl https://crates.io/api/v1/crates/gpui` 返回 403 是 API 端限流，不影响 registry 下载 |
| Rust 1.88 | 本机仍**未安装** | `rustup toolchain list` 只有 stable(1.99.0) 与 1.85 GNU/MSVC；远端 CI `msrv (Rust 1.88.0)` 已通过 |
| Inno Setup 6 | **已安装** | `winget install --id JRSoftware.InnoSetup` → `C:\Users\Administrator\AppData\Local\Programs\Inno Setup 6\ISCC.exe`（6.7.3） |
| WiX / NSIS / signtool | 仍缺失 | `Get-Command iscc, makensis, signtool, wix` 中除 iscc 外全部 MISSING |
| 签名证书 | 无 | 无可用代码签名证书，安装包按设计为未签名 |

## A1 桌面壳 / GPUI / 中文 IME

结论：**技术可行，已产出可运行的 Windows 窗口与 IME 契约验证**；真实中文输入法候选窗仍需人工验收。

证据：

- `gpui = "0.2.2"`（Apache-2.0）在 Rust 1.99.0 stable GNU 工具链下完整编译，709 个依赖全部来自 crates.io，无本地补丁。
- 编译命令：`RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim' cargo build --manifest-path .agents/probe-a1-gpui/Cargo.toml`，产物 `target/probe-a1/debug/probe-a1-gpui.exe`（463,142,912 bytes，debug 未裁剪）。
- 运行后确实创建 Win32 窗口：`Get-Process probe-a1-gpui` 返回 `hasWindow=True`，`GetWindowRect` 为 700×420，截图为 `a1-window-cjk.png`（`D:\001_TiangongWorkingOffice\.agents\handoff\a1-window-cjk.png`，19,155 bytes），能正确渲染中文标题「A1 GPUI / 中文 IME 探针」与占位文字「点此输入中文」，说明 CJK 字形、DPI 缩放与 DirectComposition 路径正常。
- IME 契约：gpui 暴露 `EntityInputHandler`（`text_for_range` / `selected_text_range` / `marked_text_range` / `unmark_text` / `replace_text_in_range` / `replace_and_mark_text_in_range` / `bounds_for_range` / `character_index_for_point`），Windows 侧 `src/platform/windows/events.rs` 已接 `WM_IME_STARTCOMPOSITION`、`WM_IME_COMPOSITION` 与 `ImmGetCompositionStringW`（`events.rs:100-103`、`events.rs:631`、`events.rs:1433-1455`）。探针实现了全部 8 个方法。
- 组合输入状态机已单元测试：`cargo test` **8 passed / 0 failed**，覆盖 ASCII 插入、CJK 单码位、UTF-16 代理对（`😀` = 2 units）、marked range 生成与提交清除、范围内替换保持尾部、越界 range 钳制、`text_for_range` 回报实际使用范围。

未完成（必须人工）：
- 真实微软拼音/搜狗输入法的候选窗位置、上屏、退格取消组合、光标随组合移动，需在目标 Win11 机器上手工录制。
- 焦点往返（窗口切换后 IME 状态恢复）、复制粘贴中文、DPI 100%/150%/200% 缩放逐项验证。
- 探针没有实现文本测量与自定义 `Element` 绘制，`bounds_for_range` 目前返回固定矩形，真实候选窗定位需接入 `ShapedLine`。

## A3 XLSX 公式引擎

结论：**引擎技术可行，选定 `ironcalc 0.9.1` 为候选**；20–30 函数清单与缓存写回规则仍需定稿。

候选对比（实测 `cargo info`）：

| 引擎 | 版本 | 许可 | MSRV 声明 | 适配判断 |
| --- | --- | --- | --- | --- |
| ironcalc | 0.9.1 | MIT OR Apache-2.0 | 未声明（实际 Rust 1.99 与 zip 9.0.5 均可构建） | **选中**：Excel 语义原生（区分 `#DIV/0!` / `#NAME?`）、支持引用/范围/依赖重算、可读回公式文本 |
| formualizer | 0.16.0 | MIT OR Apache-2.0 | 未声明 | 备选，未见其 XLSX 直读能力 |
| evalexpr | 13.1.0（最新 14.0.0） | **AGPL-3.0-only** | 1.65.0 | 排除：与本项目 AGPL 兼容但通用表达式语义，非 Excel |
| rhai | 1.27.0 | MIT OR Apache-2.0 | 1.66.0 | 排除：脚本语言，非表格语义，体积大 |
| fasteval | 0.2.4 | MIT | 未声明 | 排除：仅数学表达式 |

实测证据（`.agents/probe-a3-formula`，`cargo run` 输出）：

```
arith   = 14          # =A1+A2*4   (2 + 3*4)
chain   = 28          # =A3*2
sum     = 5           # =SUM(A1:A2)
if      = small       # =IF(A1>A2,"big","small")
div0    = #DIV/0!     # =1/0
unknown = #NAME?      # =NOSUCHFN(A1)
formula = Some("=A1+A2*4")   # 公式文本可回读
dep     = 28 -> 44    # A1 由 2 改为 10 后自动重算
```

依赖影响：

- `ironcalc 0.9.1` 拉入 90 个 crate（本次探测），其中 `zip 9.0.5` 与工作区一致，`rustc 1.99` 编译通过。
- 许可面新增 `BSL-1.0`（`ryu`）、`Unlicense/MIT`（`csv`、`csv-core`）、`Zlib`（`bytemuck`、`zlib-rs`）；`deny.toml` 已含 `Zlib`/`Unlicense`，需补 `BSL-1.0`。
- `ironcalc` 依赖 `statrs 0.19.1`、`chrono-tz 0.10.4`、`bitcode 0.6.9`、`regex 1.13.2`，体积与编译时间需在 P1 前测一次 release 构建。

未完成：
- 20–30 个函数候选清单未逐条验证（当前只验证 SUM/IF/四则/引用/范围/错误值）。
- 循环引用、跨表引用、未支持函数的「保留原文 + 标未计算」写回尚未实现。
- 与 `tiangong-xlsx` 的集成本身未做（缓存值丢弃与公式文本保留的现有语义需接入引擎结果）。

## A5 Office 样本

结论：**验收模板与哈希记录方式已建立，样本来源仍严重不足**。

已记录样本（`TIANGONG_OFFICE_SAMPLE_DIR=C:\Users\Administrator\AppData\Local\Temp\p0-a5-samples` 由 `cargo test -p tiangong-docx --test office_samples` 生成，3 passed）：

| 样本 | 字节 | SHA-256（前 32 位） | 来源 | 覆盖维度 |
| --- | --- | --- | --- | --- |
| `tiangong-office-rich-source.docx` | 4,955 | BBF80011BC5CBA352DE733371397F34A | 本仓库合成（`tests/support/office_samples.rs`） | 段落、表格、内嵌图、域、修订 |
| `tiangong-office-rich-edited.docx` | 4,957 | 161C11969851CA03E7F39026A4600672 | 同上，经 `Editor` + 保真另存 | 文本替换保真 |
| `tiangong-office-malformed.docx` | 906 | 0753FA2165FE8329ABB63AE1D1B89DA4 | 同上，故意损坏 | 拒绝路径 |
| `wps-resaved.docx` | 17,680 | （每次重存不同） | **WPS Office 12.1.0.29690 重开并另存** | 真实 WPS 往返 |
| `word-resaved.docx` | — | — | 无（本机无 Microsoft Word） | 缺口 |

缺口（发布前必须补齐或明确降级声明）：
- 需要 DOCX/XLSX/PPTX 各至少 10 个来自 WPS/Office 的真实样本，登记取得人、版本、许可与覆盖维度；当前只有 1 个真实 WPS 往返样本与 3 个合成样本。
- 无 Microsoft Word 样本；Word 侧验收仍为外部事项。
- XLSX/PPTX 尚无任何真实 WPS/Excel/PowerPoint 往返样本。

## A6 Windows 打包

结论：**Inno Setup 路径本机跑通安装/启动/卸载闭环**；干净 VM 与签名仍缺。

证据：

- 脚本 `scripts/installer/tiangong-cli.iss`（Inno Setup 6，`Compression=lzma2/max`，`ArchitecturesAllowed=x64compatible`，未签名）。
- 编译：`ISCC.exe scripts/installer/tiangong-cli.iss` → `scripts/installer/dist/tiangong-office-0.1.0-setup.exe`（3,607,088 bytes，SHA-256 `B790F7136F6B5CCCDA257146DAF5D573A3636EF15F909DA4B248D152ACAEFF01`）。
- 静默安装：`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=C:\Temp\tg-install-probe` → exit 0，`bin\tiangong.exe` 存在。
- 安装后运行：`tiangong --help` 输出命令清单（exit 0）、`tiangong --version` 输出 `tiangong 0.1.0`（exit 0）、`tiangong inspect <docx 样本>` 正确识别 `format: word-processing document` 与段落统计（exit 0）。
- 卸载：`unins000.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART` → exit 0，安装目录被移除。
- PATH 勾选项写入 `HKCU\Environment\PATH`，卸载时回滚对应段（`[Code]` 段 `CurStepChanged` / `CurUninstallStepChanged`）。

未完成：
- 干净 Windows 11 VM 未执行；当前为开发机原地安装/卸载。
- 无签名（`SignTool` 段已删除，避免 Inno 报 invalid），未验证 SmartScreen 提示与证书链。
- 升级/回滚、日志位置、版本可追溯性、DLL 依赖（当前为单个静态 exe）未验证。
- 仅有 CLI 目标；桌面 GUI 尚无发布产物，安装包不能替代 A1 交付。

## A2 / A4 的 RFC 适配准备

- 已复核 `docs/architecture/phase1-desktop-interface-rfc.md` 的 Session/adapter 边界，与当前 API 一致：`Session::open/save/save_as`、`as_word/as_spreadsheet/as_presentation`、`commit_word_editor`、`PptxEditor` 形状编辑接口。
- A2 阻塞点：`FaithfulSource::render_parts` 只接受段落数量与身份顺序不变，拆分/合并写回会返回 `DocxError::UnsupportedFidelityEdit`，所以首版可写回集合必须先冻结。
- A4 阻塞点：`PptxEditor` 有 `set_shape_position/set_shape_size/set_shape_rotation/shape_editability`，但无渲染与命中测试；EMU 坐标到屏幕像素的映射需在 A1 的画布层定义。
- 本轮未写代码，只把上述边界写入 RFC 复核项。

## Tests / Verified

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 分支基线 | `cargo test --workspace --locked` | 全绿（各 crate 分项，无失败） |
| A1 构建 | `cargo build --manifest-path .agents/probe-a1-gpui/Cargo.toml` | 成功，709 crates |
| A1 单测 | `cargo test --manifest-path .agents/probe-a1-gpui/Cargo.toml` | 8 passed |
| A1 窗口 | `Start-Process probe-a1-gpui.exe` + 截图 | `hasWindow=True`，700×420，中文渲染正确 |
| A3 构建 | `cargo build --manifest-path .agents/probe-a3-formula/Cargo.toml` | 成功，90 crates |
| A3 语义 | `cargo run --manifest-path .agents/probe-a3-formula/Cargo.toml` | 8 项断言输出如上 |
| A5 样本 | `TIANGONG_OFFICE_SAMPLE_DIR=... cargo test -p tiangong-docx --test office_samples` | 3 passed，3 个样本落盘 |
| A6 打包 | `ISCC.exe scripts/installer/tiangong-cli.iss` | 成功，3.6 MB |
| A6 安装 | 静默安装 + 运行 + 卸载 | 全部 exit 0 |

## Benchmarks

n/a — 本轮是可行性 spike；仅记录编译耗时（A1 首次 3m24s、A3 首次 2m15s）与产物大小，未做吞吐/延迟测量。

## Known limitations

- 探针位于未跟踪的 `.agents/probe-a1-gpui`、`.agents/probe-a3-formula`，不是工作区成员，不会进入 CI；它们只证明依赖可构建与语义可用，不是产品代码。
- 本机 Rust 1.88 未安装，MSRV 结论依赖远端 CI。
- A1 的真实 IME 候选窗与 A6 的干净 VM 均需人工执行，不能由本文件替代。
- A3 引擎许可需补 `BSL-1.0` 到 `deny.toml`；引入前必须重跑 `cargo deny check licenses bans`。
- A5 样本数量远低于闸门要求的每种格式 10 个。

## Affected files

- 新增：`docs/workflows/phase1-p0-spikes.md`（本文件）。
- 新增：`scripts/installer/tiangong-cli.iss`（A6 安装脚本，未提交 dist 产物）。
- 修改：`docs/workflows/phase1-p0-gates.md`（前置条件表与 Tests 表更新为实测状态）。
- 修改：`docs/README.md`（U 行状态与入口）。
