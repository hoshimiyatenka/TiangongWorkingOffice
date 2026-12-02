# TiangongWorkingOffice — 待修复问题交接报告

- 报告日期：2026-12-02（quick-xml 合并后的更新）
- 仓库：`D:\001_TiangongWorkingOffice`
- 集成分支 `integration/phase3-gh`：**至少包含** `febcc15`（PR #2 合并点）与 `d1f92ff`（合并后公告数校正）；实时 head 以 `origin/integration/phase3-gh` 为准
- quick-xml 升级已通过 PR #2 **合并**到集成分支（`febcc15`，2026-12-02T08:29:57Z）；分支 `wf-dep-quickxml-041` 保留在 `04223dc`
- `origin/main` = `6cdd285`；本地 `main` = `a9725fd`（1 个提交领先，且已是集成分支祖先，快进合并安全）
- PR #1：<https://github.com/hoshimiyatenka/TiangongWorkingOffice/pull/1> `integration/phase3-gh` → `main`，`OPEN` / `MERGEABLE` / `CLEAN`
- PR #2：<https://github.com/hoshimiyatenka/TiangongWorkingOffice/pull/2> `wf-dep-quickxml-041` → `integration/phase3-gh`，**`MERGED`**
- 本报告列**仍未修复**的问题；已修复项（quick-xml 0.41.0、WPS 验收脚本缺陷、文档与 CI 运行号校正、`check-docs.sh` 的 CRLF、非阻塞 advisories job）在各条内以删除线或状态标记说明。


---

## 本机环境前提（复现任何问题前先确认）

```powershell
# 1. Windows 构建必须带垫片，否则链接失败（LLVM-MinGW 缺 libgcc/libgcc_eh）
$env:RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'

# 2. 基线门禁（在集成分支 d1f92ff 上实测全绿）
cargo test --workspace --locked        # 343 passed, 0 failed
cargo clippy --workspace --all-targets --locked -- -D warnings   # exit 0
cargo fmt --all -- --check             # exit 0
# 337 是 quick-xml 升级前的基线数；343 = 337 + 6 条实体引用回归
```

- 依赖锁定版本（`Cargo.lock` @ `d1f92ff`）：`quick-xml` **0.41.0**、`zip` **2.6.1**、`roxmltree` 0.21.2、`miniz_oxide` 0.9.1；锁内共 53 个 package。
- 未安装 `cargo-deny`（`error: no such command: deny`），本地无法跑 advisories；改由 CI 的非阻塞 job 出结果。
- 未安装 Git for Windows 的 `sh`；只有 `C:\Windows\System32\bash.exe`（WSL）。`scripts/check-docs.sh` 的 CRLF 缺陷已由 `.gitattributes` + LF 化修复，现在 Windows 下直接 `sh scripts/check-docs.sh` 可跑。

---

## P0 — 安全或阻塞性

### P0-1 依赖有已知 RUSTSEC 漏洞（`zip` 6 条仍在；监测已接上）

`zip 2.6.1`：`RUSTSEC-2026-0367`、`-0368`、`-0369`、`-0429`、`-0545`、`-0548`（部分涉及 `extract` 到文件系统，本仓库未使用该路径）。
~~`quick-xml 0.37.5`：`RUSTSEC-2026-0194`、`RUSTSEC-2026-0195`~~ → 已随 PR #2 合并到集成分支（`febcc15`），0.41.0 下两条均消失，合并后 head 实测确认（运行 `46841837319`）。

证据：
- `docs/workflows/Q-ci.md:131` 与 `:321` 记录 `advisories` 为非阻塞 job 及其原因。
- `.github/workflows/ci.yml` 现已有 `advisories` job（`check advisories`，步骤级 `continue-on-error: true`）；`licenses` job 仍只跑 `licenses` + `bans`。
- 升级前（`052c257`）运行 `46836686148`：8 条（quick-xml 2 条 + zip 6 条）。
- 升级后（`febcc15` 与 `d1f92ff`）运行 `46841837319`：6 条，全部 zip。

需要做：`zip` 升级（P0-3）完成后，把 `continue-on-error` 去掉，让它成为必过检查。
验收：`cargo deny check advisories` 本地 exit 0；`ci.yml` 的 `advisories` job 变必过后 PR 仍绿。

### P0-2 ~~`quick-xml` 0.37.5 → 0.41.0 升级~~（**已修复并合并**）

**状态：`12a62ba` 已完成（22 files，+464/−46），经 PR #2 合并为 `febcc15`，现已在集成分支 `d1f92ff` 上生效。** 门禁：`cargo test --workspace --locked` **343 passed**（337 + 6 条新回归）、clippy `-D warnings`、`fmt --check`、`cargo +1.85.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked` 全绿；MSRV 保持 1.85。

原方案的坑：0.41 起 `&amp;`/`&#65;` 不再并进 `Text` 事件，而是独立的 `Event::GeneralRef`，文本被切成 `[text][ref][text]`；只补一个空 match 分支会**静默丢字符**。实际实现是三个 crate 各加 `decode_ref`：字符引用走 `BytesRef::resolve_char_ref()`，命名引用只接受 `quick_xml::escape::resolve_xml_entity` 的五个预定义实体，其余报 `InvalidXml`；`unescape_value()` 改 `normalized_value(XmlVersion::Implicit1_0)`；`MAX_XML_ATTRIBUTES` 预算与深度上限全部保留。

以下保留原始测绘供追溯：

`0.41.0` 的 `rust-version = 1.79`，**不抬 MSRV**，是三者中最容易的一项，建议先做。
（`0.42.0` 要 1.86，且额外破坏 `BytesCData::iter` / `decode` 与 `QName::as_ref` 的 `&str` 返回，别一步跳到 0.42。）

改动清单（4 个 `Cargo.toml` 声明 `quick-xml = "0.37.2"`，实际解析到 0.37.5）：
`crates/tiangong-docx/Cargo.toml:14`、`crates/tiangong-pptx/Cargo.toml:13`、`crates/tiangong-xlsx/Cargo.toml:13`

**E0004 `Event::GeneralRef(_)` 未覆盖（10 处）** — 新版 `Event` 多了 `GeneralRef` 变体，所有穷举 match 要处理：

| 文件:行 |
|---|
| `crates/tiangong-docx/src/docx.rs:2007` |
| `crates/tiangong-docx/src/docx.rs:2229` |
| `crates/tiangong-docx/src/fidelity.rs:1340` |
| `crates/tiangong-pptx/src/xml.rs:142` |
| `crates/tiangong-xlsx/src/package.rs:240` |
| `crates/tiangong-xlsx/src/package.rs:395` |
| `crates/tiangong-xlsx/src/shared_strings.rs:59` |
| `crates/tiangong-xlsx/src/styles.rs:49` |
| `crates/tiangong-xlsx/src/workbook.rs:43` |
| `crates/tiangong-xlsx/src/worksheet.rs:106` |

**E0599 `BytesText::unescape` 已移除（5 处）** — 改为 `decode()`（或按需 `decode_and_unescape_value` / `xml_content()`）：

| 文件:行 |
|---|
| `crates/tiangong-docx/src/docx.rs:2765` |
| `crates/tiangong-docx/src/fidelity.rs:1691` |
| `crates/tiangong-pptx/src/raw.rs:352` |
| `crates/tiangong-pptx/src/xml.rs:323` |
| `crates/tiangong-xlsx/src/xml.rs:117` |

**弃用警告 9 处**（`Attribute::unescape_value` → `decode_and_unescape_value`），在 `-D warnings` 下会直接变红：
`crates/tiangong-docx/src/docx.rs:2736`、`crates/tiangong-docx/src/fidelity.rs:618,2375,2446,2626`、`crates/tiangong-pptx/src/raw.rs:482`、`crates/tiangong-pptx/src/xml.rs:300`、`crates/tiangong-xlsx/src/xml.rs:69,105`

注意：`crates/tiangong-docx/src/docx.rs:119` / `fidelity.rs:2432` / `pptx/src/lib.rs:160` / `pptx/src/raw.rs:468` / `pptx/src/xml.rs:280` / `xlsx/src/lib.rs:170` / `xlsx/src/xml.rs:161` 都有 `MAX_XML_ATTRIBUTES = 1024` 的防爆检查；改 `Event` 分支时**不要顺手把这个预算绕过去**，那些检查必须保留。

参考实现：`wf-dep-quickxml-041` 分支的 `12a62ba`，已随 PR #2 合入集成分支（`febcc15`）。原 `stash@{1} quickxml-0.41-trial` 已被它取代，可忽略。

验收：`cargo test --workspace --locked` 337 全过；`clippy -D warnings` 与 `fmt --check` 通过；`Cargo.lock` 中 `quick-xml` 为 0.41.x；无新增 RUSTSEC。

### P0-3 `zip` 2.6.1 → 9.x 升级 + MSRV 抬升（38 处唯一位置）

升级 `zip` 必然把 `rust-version` 从 `1.85` 抬到 **`>= 1.88`**（`9.0.5` 要 1.88，`9.9.0` 要 1.89），这是跨工作流的决定，不只是改代码。

**计数口径**（2026-12-02 在 `12a62ba`（quick-xml 已升）之上用 `cargo check --workspace --all-targets` 重测）：**43 个 `error[E…]` 块 / 38 个唯一 `-->` 源位置**；错误码 E0277 ×16、E0599 ×15、E0308 ×7、E0631 ×4、E0369 ×1。之前报告里的「39 行 / 33 个唯一位置」是 quick-xml 升级前的测绘，行号已随 quick-xml 改动整体偏移，且修掉类型错误后新暴露 2 处（`pptx/editor.rs:1161`、`pptx/import.rs:902`），**不能直接沿用旧数字**。错误块多于唯一位置是因为 `lib` 与 `lib test` 各编译一遍。
根因两条：`ZipFile::name()` / `ZipArchive::file_names()` 现在返回 `ZipResult<Cow<'_, str>>`；`ZipError` 没有 `Ord`，`start_file` 的 `ToString` 约束不满足。

| 文件 | 行 |
|---|---|
| `crates/tiangong-docx/src/docx.rs` | 944:47, 959:24, 1005:17, 1016:23, 2110:29, 2113:14, 2114:10, 2139:41 |
| `crates/tiangong-pptx/src/editor.rs` | 220:22, 221:18, 1065:44, 1068:36, 1081:37, 1089:21, 1092:24, 1092:33, 1161:8, 1317:46, 1317:61 |
| `crates/tiangong-pptx/src/import.rs` | 902:4, 955:26, 1001:15, 1003:47, 1007:64 |
| `crates/tiangong-pptx/src/package.rs` | 63:17, 74:23 |
| `crates/tiangong-xlsx/src/edit.rs` | 549:67, 549:82 |
| `crates/tiangong-xlsx/src/import.rs` | 601:26, 612:64, 618:66, 624:79 |
| `crates/tiangong-xlsx/src/package.rs` | 68:17, 79:23 |
| `crates/tiangong-xlsx/src/save.rs` | 501:35, 504:24, 505:47, 520:24 |

复现命令（在 worktree `.agents/worktrees/wf-dep-quickxml-041` 上，该 worktree 当前 HEAD 是 `04223dc`；把 `zip905-trial-copy` 或 `zip905-trial` stash apply 后再跑）：
```
$env:RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'
$env:CARGO_TARGET_DIR='D:/001_TiangongWorkingOffice/target/wt-zip905'
cargo check --workspace --all-targets --locked
```

`zip` 声明点（5 处 `version = "2.2.2"`）：`crates/tiangong-docx/Cargo.toml:17`、`crates/tiangong-pptx/Cargo.toml:15`、`crates/tiangong-xlsx/Cargo.toml:15`、`crates/tiangong-session/Cargo.toml:23`、`crates/tiangong-cli/Cargo.toml:27`。

连带必须同步改的点（漏一个就会造成文档/CI 与实际不符）：
- `Cargo.toml:14` `rust-version = "1.85"` → `1.88`（或 `1.89`）
- `.github/workflows/ci.yml:87,90,92,100,102-103,116`（`dtolnay/rust-toolchain@1.85.0`、`shared-key: msrv-1.85.0`）
- 文档中约 30 处 `1.85` 提及：`docs/README.md:12,40,56`、`docs/architecture/compatibility-matrix.md:13,122`、`docs/workflows/Q-ci.md:34,78-79,97-100,109,213-217,245,293,327-330,337`、`docs/workflows/C-editor-perf.md:102`、`docs/workflows/dependency-upgrade-assessment.md:37,39,49,147,172,181`、`docs/workflows/phase3-integration-review.md:47,67,135,143`
- `deny.toml` 许可清单：zip 9 的 DEFLATE 后端是 zlib-rs（Zlib 许可），并引入 typed-path（nix 等），必须重跑 `cargo deny check licenses bans` 并更新 allow 列表

参考实现：worktree `.agents/worktrees/wf-dep-quickxml-041` 的 `stash@{0} zip905-trial-copy` 与 `stash@{1} zip905-trial`（内容相同，仅含 5 个 `Cargo.toml` 与 `Cargo.lock` 的版本改动，**不含任何源码适配**；上面 38 个位置实测即来自该 stash + `cargo check`）。`stash@{2} quickxml-0.41-trial` 已被 `12a62ba` 取代，可以忽略。

建议顺序：quick-xml 已完成 → 现在只剩 zip。目标组合的错误位置不再是「54」，而是 quick-xml 已清零、zip 独立 38 处。

---

## P1 — 与事实不符 / 影响交付可信度

### P1-1 真正的 Microsoft Word 机械验收仍然缺失（本机做不到）

本机没装 Word：`C:\Program Files`、`C:\Program Files (x86)` 下无 `WINWORD.EXE`。COM 探测显示 `Word.Application` 被 WPS 抢注：
- `Word.Application` → `Name = "Microsoft Word"`、`Version = "12.0"`、`Path = D:\Applications\Regarding work and learning\WPS Office\12.1.0.29690\office6`
- `KWPS.Application` → 同一路径

结论：`scripts/office/word-acceptance.ps1` 通过**不能**当作 Word 验收证据。
WPS 侧已在 2026-12-02 实测通过（`checksPassed=true`，tables=1、inlineShapes=1、fields=1、revisions=1、textLength=96、`textSha256=0198bafc22d0cd7e73d5456b4c4548591cd8fcc5e0d26d1bf7de13e00ce4db5a`）。
需要做：在一台装了真 Word 的机器上跑 `scripts/office/word-acceptance.ps1`，把 JSON 里的 `progId` / `applicationName` / `applicationPath` 贴进 `docs/workflows/D-office-acceptance.md`。
注意：跑之前先 `Get-Process wps -ErrorAction SilentlyContinue | Stop-Process -Force` 并等 2 秒，否则文件被锁。

### P1-2 ~~PR #1 正文已过期~~（**已修复**）

原文写 `GitHub runs 46672592017, 46673799158 and 46675039963 ...`（旧运行号）与 `Real Word/WPS reopening remains an external acceptance step.`（把已通过的 WPS 也算作待验）。

已做：`gh pr edit 1 --body-file` 更新为新正文——运行号改为 `46815766666` / `46815764544`，Office 段拆成「WPS 已脚本化通过（含 `checksPassed: true` 与 text SHA-256）+ Microsoft Word 仍待外部机器」，并注明 quick-xml 0.41.0 已在本分支外完成。

### P1-3 ~~审核文档基线提交号过期~~（**已修复**）

`docs/workflows/phase3-integration-review.md:6` 已改为 `- 审核基线：`052c257``，当前状态表、完成判定、PR 草案与审核记录里的提交号与 CI 运行号同步更新（`be1990c`）。

### ~~P1-4 `D-office-acceptance.md` 内部自相矛盾~~（**已修复**）

同一个文件里，2026-12-02 重测小节说 WPS 已通过，旧的 Known limitations 却说做不到。已统一为「本机没有 Microsoft Word，`Word.Application` 被 WPS 注册」：

- `docs/workflows/D-office-acceptance.md` 的 `## Known limitations` 段改为解释 ProgID 被 WPS 抢占、`0xFFF40005` 是脚本缺陷 + 缺 Word 实现，而不是 Office 拒绝合法文档。
- 手工步骤末尾的 `mark the result as pending` 改为「WPS 已记录、Word 侧仍 pending」。

`0xFFF40005` 的真实原因是脚本自身缺陷（SaveAs2 后没关文档、输出文件被独占锁，导致随后的 `Get-FileSha256` 报 `being used by another process`）**加上**本机没有 Word 实现，不是 Office 打不开合法文档。

### ~~P1-5 `docs/README.md` 同样的过期表述~~（**已修复**）

原问题：`docs/README.md:70` 写「受 COM 自动化限制 `0xFFF40005`，没有可复现的真实 Office 验收」；`:40`、`:56` 用旧 CI 运行号 `46672592017`。

已做：`:70` 改为「WPS 侧 2026-12-02 脚本化通过；本机未安装 Microsoft Word，`Word.Application` 被 WPS 注册，Word 侧重开仍待外部机器」；`Q` 行的运行号改为 `46815766666`、`46815764544`；链接数改为 112；「本轮未创建 PR」改为「PR #1 已创建且 MERGEABLE/CLEAN」。

**仍未修**：`docs/workflows/Q-ci.md` 与 `docs/architecture/compatibility-matrix.md` 中可能残留的旧运行号引用（`46672592017` 等在 Q 文档中作为历史记录保留是有意的，兼容性矩阵侧未逐条核）。

### P1-6 提交信息不合规：64 个提交里 22 个正文为空

`CONTRIBUTING.md:14` 要求 Conventional Commits + 作用域 + 验证记录；`:19-21` 给了 `<body>` / `Validation: <已执行的检查及结果>` 模板；`:56` 明确「每个提交必须有 `Validation:`」。

空正文的 22 个（`origin/main..integration/phase3-gh`）：
`545cdad6`、`fbf73ed8`、`bff8e4d2`、`301070f`、`82a55b2`、`af36c34`、`24ae9d1`、`922d8c8`、`d89eb5d`、`31ef937`、`d384c03`、`7f8b34b`、`f5fc46b`、`1b3076b`、`43a2a71`、`ebd2c80`、`a923f5f`、`6662c98`、`49f1629`、`cfca6e1`、`d74b480`、`7f72586`

已推送的历史无法改（要改就得 force-push 集成分支并重建 PR，需评估代价）。可选做法：PR 描述里补一份 `Validation` 汇总表，或后续提交严格执行。**这条需要负责人决定策略，不是纯技术修复。**

---

## P2 — 工具链与流程缺陷

### P2-1 ~~`scripts/check-docs.sh` 在 Windows 上无法执行~~（**已修复**）

原症状：`sh scripts/check-docs.sh` → `` line 14: $'\r': command not found ``。原因：`core.autocrlf = true`，git blob 是 LF，工作树是 CRLF，而仓库**没有 `.gitattributes`**。

已做：仓库根新增 `.gitattributes`（`* text=auto`、`*.sh text eol=lf`、`*.ps1 text eol=crlf`、Office 与图片二进制），把 `scripts/check-docs.sh` 实际改写为 LF 并 `git add --renormalize`。现在直接跑：
```
check-docs: 21 files, 112 relative links, 0 broken
```
exit 0。`.ps1` 的 CRLF 是刻意保留的，PowerShell 对 LF 也能读，但保持 Windows 原生行尾减少差异噪声。

原临时方案：`C:\Users\Administrator\AppData\Local\Temp\check_docs.py`（临时文件，**不要**当正式工具依赖）。

### P2-2 ~~advisories 无法本地验证~~（**已绕过**）

本机无 `cargo-deny`（`cargo install cargo-deny` 未做）。已加非阻塞 `advisories` CI job 替代本地验证：

- 升级前（`052c257`）运行 `46836686148`：8 条（quick-xml 2 + zip 6）。
- 升级后（`febcc15`）运行 `46841837319`：6 条，全部 zip。

仍缺：一个**必过**的本地或 CI 门禁。`cargo install cargo-deny` 之后可本地复现。

### P2-3 MSRV job 只编译不测试，且两个 Windows-only 项未覆盖

`.github/workflows/ci.yml:92-116` 的 `msrv` job 只做 `cargo check --workspace --all-targets --locked`，不跑测试。
`docs/workflows/Q-ci.md:326-339` 记录：`tiangong-docx/benches/editor_perf.rs` 的 peak-working-set reader 与 `tiangong-session/tests/session.rs` 的 Windows-only 测试因 Linux runner 从不编译，**1.85 下从未验证**。P0-3 抬到 1.88 后这条影响变小，但仍未覆盖。

### P2-4 工作树有未提交改动

`docs/workflows/D-office-acceptance.md` 已修改未提交（本轮把 `:13-15`、`:86`、`:107` 三处过期说法改成「本机只能跑 WPS 侧」）。链接检查 112 条 0 断。
需要做：连同 P1-4/P1-5 一起改完，一次提交。

### P2-5 环境注意事项（不是 bug，但会误判）

- PowerShell 5.1 传中文参数到 `.ps1` 会乱码，验收脚本里用码点拼接：`$expected = -join ([char]0x8FD9,[char]0x662F,...)`。
- 控制台把中文渲染成方块是显示层问题，文件本身无乱码（全仓 114 个文本文件无 UTF-8 解码错误、无 U+FFFD）。
- 曾有把工具名打错（`pwwsh`）导致的无效调用，与仓库无关，已确认无副作用。

---

## 建议执行顺序（2026-12-02 更新）

已完成：~~P0-2~~ quick-xml 0.41.0（`12a62ba`，PR #2）、~~P2-1~~ `.gitattributes` + check-docs 可跑、~~P1-2/P1-3/P1-4/P1-5~~ 文档与 PR 正文校正（`be1990c`、`3dbf310`）、~~P0-1 的监测部分~~ 非阻塞 advisories job（`2c4338d`、`99cf33c`）。

剩余：

1. **P0-3（唯一 P0）** zip 9.x + MSRV 抬升（需负责人先批准 `1.85 → 1.88`；38 处源码适配 + 5 个声明点 + CI/文档/deny.toml 连带改动）
2. **P1-1** 外部机器上的真 Word 验收（并行，不阻塞代码）
3. **P0-1 收口** zip 升完后把 `continue-on-error` 去掉，让 advisories 变必过
4. **P1-6** 提交规范策略由负责人决定（已推送提交不改写，后续提交落实 `Validation:`）

## 明确不需要改的

- 337 个测试（quick-xml 分支上 343）、clippy、fmt 在集成分支与 `wf-dep-quickxml-041` 上全绿，基线健康。
- WPS 侧验收脚本已修好并实测通过（`052c257`），不必再动。
- `pwsh` 侧 `RUSTFLAGS` 垫片是本机 LLVM-MinGW 缺 libgcc 的既知问题，CI 不用垫片且绿，无需修。
