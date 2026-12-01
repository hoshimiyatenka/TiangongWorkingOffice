# Phase 3 集成收口方案审核

- 审核日期：2026-12-01
- 复核轮次：第二次
- 审核分支：`integration/phase3-gh`
- 当前提交：`9e2e975`
- 审核范围：S1 会话层保存接线、S3 依赖升级评估、性能重测、CI MSRV、远端同步、工作树清理与后续验收
- 审核依据：当前 Git 状态、提交历史、`docs/README.md`、性能重测报告、依赖升级评估报告、CI 文档，以及本轮执行回执

## 审核结论

当前方案可以作为集成收口方案继续执行，但暂时不能标记为本地工作树已收口。代码集成、性能重测、依赖评估、远端分支同步和工作树目录清理已经完成。审核文档目前仍是一个未跟踪文件，`docs/README.md` 仍有旧状态，且本地 `main` 与 `origin/main` 存在 1 个提交差异。这三项需要在 PR 审查材料中如实记录。

方案中原本用于确认分支和推送状态的步骤已经由实际状态完成。当前应把它作为证据留档步骤，避免重复推送或重复清理。依赖升级、真实 Office 验收和 `main` 合并属于后续决策，不应混入本次集成收口的完成条件。

## 当前事实

| 项目 | 当前状态 | 证据或说明 |
| --- | --- | --- |
| 集成分支 | `integration/phase3-gh` | 当前工作树分支 |
| 本地提交 | `9e2e975` | `git log` 顶部提交 |
| 远端提交 | 本地 `origin/integration/phase3-gh` 跟踪引用指向 `9e2e975` | 与回执一致，当前网络无法解析 GitHub，未能用 `git ls-remote` 验证服务器实时引用 |
| `main` | 本轮未执行合并或推送 | 本地 `main` 为 `a9725fd`，`origin/main` 为 `6cdd285`，本地比远端多 1 个提交 |
| 工作树 | 只有主工作树 | `git worktree list` 返回单项 |
| 本地分支 | 48 个 | 分支仍保留，便于追溯各工作流 |
| S1 | 已合并 | `82a55b2`，会话层支持 DOCX、XLSX、PPTX 保存与恢复，CLI `export` 和 `validate` 覆盖三种格式 |
| S3 | 已合并 | `301070f` 合并依赖升级评估文档，锁文件仍为 `zip 2.6.1` 与 `quick-xml 0.37.5` |
| 性能重测 | 已完成 | `9e2e975` 更新 [C-editor-perf-remeasured.md](C-editor-perf-remeasured.md) |
| MSRV CI | 已配置 | Rust 1.85.0 的 `msrv` job 已加入 CI，GitHub runner 尚未由本机执行确认 |
| 工作区测试 | 回执记录 337 个通过 | 当前文档与回执记录一致，本轮审核没有重新运行测试 |
| 审核文档 | 未跟踪 | `docs/workflows/phase3-integration-review.md` 是本轮新增文件，尚未提交 |

## 方案审核结果

### 已完成事项

S1 的功能范围已经达到 A1 要求。`Session` 保存、另存和恢复路径覆盖三种格式，CLI `export` 支持 DOCX、XLSX、PPTX，`validate` 覆盖三种格式的内存往返。S1 合并提交为 `82a55b2`。

性能重测已经覆盖编辑器四类负载、结构编辑和 `edit_memory`。报告记录了 G/J/L 以及会话层接线完成后的复测数据，结果与既有基线一致，提交为 `9e2e975`。

S3 已按 A3 完成依赖升级影响评估。评估确认 `quick-xml 0.41.0` 的适配量约为 15 处，MSRV 为 1.79。`zip 9.0.5` 的适配量约为 39 处，MSRV 需要提升到 1.88。当前锁文件和源码仍保持原依赖版本，符合“先评估再决定升级”的答复。

回执称集成分支已经推送到 `origin`，本地 `origin/integration/phase3-gh` 跟踪引用也指向 `9e2e975`。当前网络无法解析 GitHub，因此本轮没有验证服务器实时引用。工作树目录已经清理，分支仍然保留。这满足已知本地证据和回执所描述的推送范围。本轮没有对 `main` 执行合并或推送，但仓库原有的本地 `main` 与 `origin/main` 差异仍然存在，不能将整个仓库描述为“main 未修改”。

### 需要修正的事项

二次审核确认了以下三项需要处理的事项：

1. **状态索引过期**。`docs/README.md` 的基线仍是 `24ae9d1`，工作区测试仍写为 332 个通过。它需要更新到当前集成证据，并保留历史工作流的原始基线说明。
2. **当前工作树不是干净状态**。审核文档尚未提交，Git 状态显示一个未跟踪文件。完成本轮文档交付后，需要决定是否将它提交到集成分支，或由用户在 PR 准备阶段提交。
3. **本地 `main` 有未推送提交**。这不是本轮集成分支的改动，但它影响“仓库未改动 main”的表述。PR 材料应写明本轮只操作 `integration/phase3-gh`，并单独记录本地 `main` 相对 `origin/main` 的 1 个提交差异。

`docs/README.md` 仍然使用旧的文档索引状态。文件记录的基线是 `24ae9d1`，工作区测试是 332 个通过，部分工作流状态也停留在会话保存接线和性能重测之前。当前集成分支已经进入 `9e2e975`，回执和性能报告记录 337 个通过，因此索引摘要需要更新。

这个问题不会影响当前代码构建结果，但会让读者从文档索引得到过期结论。它应当在 PR 审查前修正，并在提交验证中运行 `sh scripts/check-docs.sh`。当前审核只核对了提交记录和文档内容，没有重新运行 337 个工作区测试。

CI 的 `msrv` job 已经写入配置，但 GitHub runner 尚未执行确认。该项应记录为“配置完成，远端运行待确认”，不能写成完整 CI 验收已完成。

真实 Word/WPS 重开仍然依赖外部机器。当前合成包测试可以作为自动化证据，真实 Office 兼容性应继续沿用 D 报告中的未验证状态，直到外部验收记录返回。

## 修订后的执行顺序

### 1. 更新集成状态索引

修正 `docs/README.md` 中的基线、测试数量、工作流状态和证据提交。至少应覆盖以下内容：

- 基线更新为 `9e2e975`
- 工作区测试更新为回执实际记录的 337 个通过
- M、N 的状态反映 S1 已合并后的三格式保存和 CLI 行为
- C 重测入口指向 `9e2e975` 的复测报告
- S3 依赖评估入口指向 `301070f` 合并的评估文档
- Q 的 MSRV 状态写成“CI 配置完成，GitHub runner 待确认”
- 真实 Office 条目保留“合成包已验收，真实 Word/WPS 重开待外部机器”的表述

索引更新后应保留各工作流文档自身的历史基线。历史基线用于说明某一批次当时的验证范围，当前集成基线用于说明集成分支的整体状态，两者不能互相覆盖。

### 2. 验证文档一致性

完成索引修改后运行：

```sh
sh scripts/check-docs.sh
```

记录文件数量、链接数量和断链数量。随后检查新文档与索引中的相对链接，确保所有证据入口可打开。

### 3. 留档集成分支证据

在 PR 说明中引用以下已完成内容：

- `82a55b2` 的 Session 三格式保存、恢复和 CLI 三格式支持
- `9e2e975` 的性能重测与兼容性矩阵更新
- `301070f` 的依赖升级影响评估
- Rust 1.85.0 `msrv` job 的配置位置
- 回执记录的 337 个工作区测试通过
- 合成包验收范围和真实 Office 外部验收缺口

PR 说明应明确当前分支已经推送，并把 `main` 合并列为后续审查决定。

### 4. 运行远端 CI 并记录结果

等待 GitHub runner 执行当前提交的 CI。重点确认：

- Windows 与 Linux 的稳定版构建、测试和文档检查
- Rust 1.85.0 的 `cargo check --workspace --all-targets --locked`
- bench 目标的编译检查
- 许可检查和现有 CI 任务的结果

远端结果返回后，将 Q 的状态从“配置完成，待确认”更新为实际结果。共享 runner 不收集 benchmark 数值，性能数字继续以 C 重测报告为准。

### 5. 执行外部 Office 验收

在具备 Word 或 WPS 的外部 Windows 机器上，使用仓库已有脚本和合成样本执行：

- 打开 DOCX、XLSX、PPTX 样本
- 检查应用是否成功打开并显示预期内容
- 保存到新文件
- 再次解析保存后的文件
- 记录应用名称、版本、系统版本、文件哈希和失败信息

验收结果返回后，更新 D 报告和兼容性矩阵。业务数据样本不属于当前验收前提，优先使用仓库生成的确定性样本。

### 6. 另行安排依赖升级

依赖升级应建立独立工作流，并按评估报告的顺序分两次提交：

1. `quick-xml 0.37.5 → 0.41.x`，适配调用点并验证 XML 实体、属性预算和三种格式读写。
2. `zip 2.6.1 → 9.0.5`，适配 API，更新 MSRV 到至少 1.88，复核压缩后端、许可和 CI。

每次升级都应单独运行完整门禁，并单独记录 `Cargo.lock`、MSRV、三种格式生成和解析结果。依赖升级完成后再考虑把 advisories 纳入 CI 门禁。

## 完成条件

本次集成收口满足以下条件后，可以结束本轮：

- `integration/phase3-gh` 的本地分支、远端跟踪引用和服务器实时引用一致。服务器实时引用需要在网络可用时用 `git ls-remote` 确认
- 审核文档已经提交或明确纳入 PR 提交范围，工作树没有未预期的文件
- 本轮没有对 `main` 执行合并或推送，且 PR 说明记录本地 `main` 相对 `origin/main` 的 1 个提交差异
- S1、S3、性能重测和 MSRV 配置都有可定位的提交与文档证据
- `docs/README.md` 已更新到当前集成提交和实际测试记录
- `sh scripts/check-docs.sh` 通过，文档链接无断链
- PR 说明已经具备审查所需的范围、验证、限制和后续事项

真实 Office 重开和 GitHub runner 结果属于外部验收证据。它们返回后更新报告即可，不阻塞当前集成分支的文档收口。

## 风险与边界

| 事项 | 当前判断 | 处理方式 |
| --- | --- | --- |
| 远端状态重复推送 | 本地证据已一致，服务器状态待确认 | 本地与 `origin/integration/phase3-gh` 同为 `9e2e975`，网络恢复后用 `git ls-remote` 核对 |
| `main` 合并 | 延后 | 保持用户已确认的 A2 范围，等待 PR 审查决定。当前本地 `main` 与 `origin/main` 已存在 1 个提交差异 |
| 依赖 RustSec 公告 | 已评估，未修复 | 按 S3 报告另开升级工作流 |
| 真实 Office 兼容性 | 未完成 | 使用外部机器执行现有验收脚本和合成样本 |
| MSRV 1.85 | 已配置，runner 待确认 | 以 GitHub job 实际结果更新 Q 文档 |
| benchmark 数值门禁 | 当前不启用 | 保留 bench 编译检查和单机性能报告 |
| GPUI 与 O/P 前端 | 暂缓 | 不纳入本轮集成完成条件 |

## 相关文档

- [文档索引与工作流状态](../README.md)
- [会话工作流](M-session.md)
- [CLI 工作流](N-cli.md)
- [性能重测报告](C-editor-perf-remeasured.md)
- [依赖升级评估](dependency-upgrade-assessment.md)
- [CI 工作流](Q-ci.md)
- [真实 Office 验收](D-office-acceptance.md)
- [兼容性矩阵](../architecture/compatibility-matrix.md)

## 本轮复核验证

- Git 状态确认：当前分支为 `integration/phase3-gh`，本地与本地 `origin/integration/phase3-gh` 跟踪引用均为 `9e2e975`。
- Git 引用确认：本地 `main` 为 `a9725fd`，`origin/main` 为 `6cdd285`，本地多 1 个提交。
- 工作树确认：只有主工作树，当前有 1 个未跟踪审核文档。
- 文档链接确认：用 PowerShell 对本文件的 8 个相对链接逐一解析，0 条断链。
- `sh scripts/check-docs.sh`：当前 PowerShell 找不到 `sh`，PortableGit Bash 在本机启动失败，因此本轮没有把脚本检查写成已通过。
- 远端实时引用：`git ls-remote origin refs/heads/integration/phase3-gh refs/heads/main` 因 DNS 无法解析 `github.com` 失败，服务器状态待网络恢复后确认。
- 测试与性能：引用已有提交和回执中的结果，本轮没有重新执行测试、clippy、doc 或 benchmark。


## 集成方处置记录（2026-12-01）

本节由集成方在审核后补充，不修改上文审核内容。

- **审核文档入库**：本文件随提交 `ad36af2` 纳入 `integration/phase3-gh`，工作树无未跟踪的审核文件。
- **状态索引更新**：`docs/README.md` 基线改为 `9e2e975`（并注明索引更新提交紧随其后、仅文档），工作区测试改为 **337 passed**，补入 S1 `82a55b2`、S3 `301070f`、性能复测 `9e2e975`、MSRV `af36c34` 与远端引用证据；各工作流文档自身的历史基线保持不变。
- **门禁实跑**：本次处置重新执行了 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`（337 passed）、`RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps`、`git diff --check`、`sh scripts/check-docs.sh`（21 文件、106 链接、0 断链），全部通过。
- **远端实时引用**：`git ls-remote` 已恢复可用，确认 `refs/heads/integration/phase3-gh` 与本地一致（审核时 `9e2e975`，本次文档提交后更新）；`refs/heads/main` 仍为 `6cdd285`。
- **`main` 边界**：本轮仍未对 `main` 执行合并或推送；本地 `main` 保持 `a9725fd`，相对 `origin/main` 领先 1 个提交，属既有状态。
- **仍未关闭的外部项**：真实 Word/WPS 重开（需外部机器）、GitHub runner 的 CI 实际结果、依赖公告升级（按 S3 报告另立工作流）。

## 远端 CI 落地回执（2026-12-01，续）

在上一节之后，GitHub runner 结果已返回，并顺带修复了两个只在远端暴露的问题：

1. **Linux clippy 失败**：`9e2e975` 与 `cf4c9b6` 的 `check (ubuntu-latest)` 在
   `crates/tiangong-docx/benches/editor_perf.rs` 报 `unused import:
   std::process::Command`（`-D warnings` 隐含 `-D unused-imports`）。该导入只服务于
   `#[cfg(windows)]` 的峰值内存读取函数，已改为函数内全限定路径，提交 `8069b4a`。
2. **依赖许可失败**：`8069b4a` 除 `dependency licenses` 外全部通过。`cargo-deny`
   把只有 `path` 的内部依赖视为通配版本（隐式 `*`）。CLI 与 session 清单已为内部依赖
   补上 `version = "0.1.0"`，提交 `7f50027`，`Cargo.lock` 未变。

最终运行 **46672592017**（提交 `7f50027`，2026-12-01 14:53–14:55 UTC）四个 job 全部
成功：`check (ubuntu-latest)`、`check (windows-latest)`、`msrv (Rust 1.85.0)`、
`dependency licenses`。因此 Q 的状态从“配置完成、runner 待确认”更新为“runner 已通过”，
对应记录写入 [Q-ci.md](Q-ci.md#github-runner-results) 与 [docs/README.md](../README.md)。

仍未关闭的只有外部项：真实 Word/WPS 重开、依赖公告升级（按 S3 报告另立工作流）。
`main` 仍未合并、未推送。

## PR 说明草案

以下文本可直接用作从 `integration/phase3-gh` 到 `main` 的 PR 说明。建议按草稿
（draft）创建，由审查决定是否合并；本轮没有创建 PR。

**标题**：Phase 3 backend closure: three-format session saves, XLSX/PPTX editing, CLI and CI

**正文**：

```markdown
## Summary

- Session layer now saves, saves-as and reverts DOCX, XLSX and PPTX; the CLI
  `export` and `validate` commands cover all three formats (`82a55b2`).
- XLSX editing (`b2f6580`) and PPTX editing (`ffaba58`) land with fidelity
  save paths and explicit structural boundaries (XLSX formula references do
  not shift with rows/columns; PPTX charts and animations stay read-only).
- Editor performance re-measured after G/J/L and session wiring with no
  regression (`9e2e975`, report C-editor-perf-remeasured).
- Dependency upgrade impact assessed only, no version bump (`301070f`):
  quick-xml 0.37.5 -> 0.41.x is ~15 sites and keeps MSRV 1.79; zip 2.6.1 ->
  9.0.5 is ~39 sites and raises MSRV to >= 1.88. Upgrading is a separate
  workflow.
- CI: Rust 1.85 MSRV job added (`af36c34`). First full green GitHub run is
  46672592017 on `7f50027`; two configuration failures were fixed on the way
  (`8069b4a` for a Windows-only import breaking Linux clippy, `7f50027` for
  cargo-deny wildcard bans on path-only internal dependencies).

## Verification

- Local gates run during this closure on the integration tip (`7f50027` plus
  documentation-only commits): `cargo fmt --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, `cargo test --workspace` (337 passed),
  `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps`,
  `cargo bench --workspace --no-run`, `sh scripts/check-docs.sh` (21 files,
  110 relative links, 0 broken), and `cargo deny check licenses bans`
  (bans ok, licenses ok; one non-fatal unmatched-license warning on Windows).
- GitHub run 46673799158 on `88aa519` is green across
  `check (ubuntu-latest)`, `check (windows-latest)`, `msrv (Rust 1.85.0)` and
  `dependency licenses`.
- Office acceptance uses deterministic synthetic DOCX/XLSX/PPTX packages
  only, per the agreed A2 scope.

## Limits and follow-ups

- Real Word/WPS reopening remains external; the compatibility matrix keeps
  the synthetic-only status until an external machine runs the acceptance
  scripts (D-office-acceptance).
- The MSRV job type-checks but does not run tests; benchmark numbers are not
  gated because the shared runner is noisy.
- Eight RustSec advisories remain in quick-xml 0.37.5 and zip 2.6.1; all
  reachable-path analysis and adaptation counts are in the dependency
  assessment. Fixing them means a separate, two-step upgrade.
- O/P desktop frontend is deferred; there is no GUI crate.

## Branch and refs

- Only `integration/phase3-gh` was pushed. `main` was not merged or pushed.
- `origin/main` is `6cdd285`; local `main` is `a9725fd`, one commit ahead
  (`feat(docx): add import-bound fidelity save-as with slot-boundary replay`).
  The integration branch contains that commit and all later workflow commits,
  so a merge would also land it.
- Worktrees are removed (one main worktree remains); 48 local workflow
  branches are kept for traceability.
```
