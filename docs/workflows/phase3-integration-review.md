# Phase 3 集成收口方案审核

- 审核日期：2026-12-02
- 审核轮次：最终收口复核
- 审核分支：`integration/phase3-gh`
- 审核基线：`d1f92ff`
- 审核范围：S1 会话层保存接线、S3 依赖升级评估、性能重测、CI、远端同步、工作树清理与后续验收
- 审核依据：当前 Git 状态、提交历史、集成索引、性能报告、依赖评估、CI 回执、兼容性矩阵和本轮执行记录

## 审核结论

本方案已经完成本地集成收口和 GitHub CI 验证，且审查入口已建立。HEAD `d1f92ff` 与本地 `origin/integration/phase3-gh` 跟踪引用一致，PR #1 的 CI 全部通过、`mergeStateStatus=CLEAN`。

本轮保留两项后续工作。真实 Microsoft Word 重开仍需要外部 Windows 机器（WPS 侧已于 2026-12-02 在本机脚本化通过），依赖公告只剩 `zip` 的 6 条（quick-xml 0.41.0 已通过 PR #2 合并为 `febcc15`，zip 9.x 因 MSRV 1.85→1.88 待定）。`main` 合并等待 PR 审查决定。

## 当前状态

| 项目 | 状态 | 证据 |
| --- | --- | --- |
| 集成分支 | `integration/phase3-gh` | 当前工作树分支 |
| 集成提交 | `d1f92ff` | quick-xml 0.41.0 合并（`febcc15`）后的文档校正，已推送 |
| 远端集成分支 | 已推送并同步 | `origin/integration/phase3-gh` 指向 `d1f92ff` |
| `main` | 本轮未合并、未推送 | 本地 `main` 为 `a9725fd`，`origin/main` 为 `6cdd285`，本地领先 1 个既有提交 |
| 工作树 | 只有主工作树 | `git worktree list` 返回单项 |
| 本地分支 | 48 个 | 工作流分支保留用于追溯 |
| 工作区测试 | 343 passed | 本地门禁已重跑（337 + 6 条实体引用回归），GitHub Windows/Linux check 也成功 |
| 文档链接 | 22 个文件、113 条链接、0 断链（未计未跟踪的 `phase1-desktop-release-plan.md`；含它时 23/114） | `scripts/check-docs.sh`（Windows 下直接执行） |
| 远端 CI | PR #1 最新运行全部通过 | `46841837319`（check ×2、MSRV 1.85.0 ×2、advisories 非阻塞 ×2、licenses ×2） |
| 审核文档 | 已提交并推送 | `052c257` 之后又经 `be1990c`/`d1f92ff` 更新，基线已改为 `d1f92ff` |
| 依赖公告 | 剩 6 条，全部 `zip` | 运行 `46841837319`；quick-xml 两条已随 PR #2 消失 |
| 审查入口 | 已创建 | https://github.com/hoshimiyatenka/TiangongWorkingOffice/pull/1 ，`mergeable=CLEAN` |
| 真实 Office | WPS 侧通过，Word 待外部 | 2026-12-02 本机 `wps-acceptance.ps1` `checksPassed=true`；本机 `Word.Application` 由 WPS 注册，Microsoft Word 侧仍需外部机器 |
| 依赖公告 | 已评估，未升级 | 锁文件仍为 `zip 2.6.1` 与 `quick-xml 0.37.5` |

## 决策逐项复核

| 编号 | 已确认范围 | 审核结果 |
| --- | --- | --- |
| 1 | A1，会话层接入 XLSX/PPTX 保存，CLI 支持三格式 | 已完成。Session 的保存、另存和恢复覆盖 DOCX、XLSX、PPTX，CLI `export` 和 `validate` 覆盖三格式。提交 `82a55b2`。 |
| 2 | A1，重测四类编辑器负载、结构编辑和 `edit_memory` | 已完成。数据写入 [C-editor-perf-remeasured.md](C-editor-perf-remeasured.md)，提交 `9e2e975`。 |
| 3 | A2，继续合成包验收 | 已完成。报告保留真实 Word/WPS 未验证的边界。 |
| 4 | A3，先评估依赖升级影响 | 已完成。`quick-xml 0.41.x` 约 15 处适配，`zip 9.0.5` 约 39 处适配，zip 升级需要 MSRV 1.88。提交 `301070f`。 |
| 5 | A2，推送集成分支，暂不改动 `main` | 已完成。集成分支已推送，`main` 未合并、未推送。 |
| 6 | 修正仓库地址拼写 | 已完成。仓库地址与 `TiangongWorkingOffice` 远端一致。提交 `d85c94c`。 |
| 7 | B2，暂缓 GPUI 和 O/P | 已完成。本轮没有启动 GUI crate 或 MSVC 可行性验证。 |
| 8 | B2，删除工作树目录，保留分支 | 已完成。只保留主工作树，48 个本地分支仍在。 |
| 9 | 不做 benchmark 数值门禁 | 已执行。CI 只编译 bench，数值保留在性能报告。 |
| 10 | 增加 MSRV 1.85 job | 已完成并验证。GitHub runner 的 MSRV job 成功。 |
| 11 | 保持 FNV-1a | 已执行。CLI 继续使用 FNV-1a，并保留非加密说明。 |

## CI 修复与验证

真实 GitHub runner 暴露了两处本地环境没有发现的问题。

1. `8069b4a` 修复 Linux clippy 的 `unused import: std::process::Command`。该导入只服务于 Windows 峰值内存读取路径，已改为函数内全限定路径。
2. `7f50027` 为 CLI 和 session 的内部路径依赖补充 `version = "0.1.0"`，解决 `cargo-deny` 将 path-only 依赖视为隐式通配版本的问题。`Cargo.lock` 未变。

本地门禁已经通过以下检查（在 `d1f92ff` 上重跑，测试数含 quick-xml 升级新增的 6 条回归）。

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`，343 passed
- `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps`
- `cargo bench --workspace --no-run`
- `sh scripts/check-docs.sh`，22 个文件、113 条链接、0 断链（未计未跟踪的 `phase1-desktop-release-plan.md`）
- `cargo deny check licenses bans`，bans 和 licenses 通过；`advisories` 由 CI 非阻塞 job 出结果

GitHub Actions 的三次运行均成功，覆盖 Windows check、Ubuntu check、Rust 1.85.0 MSRV 和 dependency licenses 四个 job。Q 报告和兼容性矩阵已经记录失败原因、修复提交和绿色运行结果。

## 后续执行顺序

### 1. 进行 PR 审查

使用本文档的 PR 草案创建从 `integration/phase3-gh` 到 `main` 的审查入口。审查重点包括三格式 Session 保存、XLSX/PPTX 结构编辑边界、性能数据、CI 绿色结果和依赖公告处理计划。

本地 `main` 为 `a9725fd`，`origin/main` 为 `6cdd285`。PR 说明已经记录本地 `main` 相对远端多出的既有提交，本轮没有对 `main` 执行合并或推送。

### 2. 执行外部 Office 验收

在具备 Word 或 WPS 的外部 Windows 机器上，使用仓库已有脚本和确定性样本执行以下步骤。

- 打开 DOCX、XLSX、PPTX 样本
- 检查应用是否成功打开并显示预期内容
- 保存到新文件
- 再次解析保存后的文件
- 记录应用名称、版本、系统版本、文件哈希和失败信息

结果返回后更新 [D-office-acceptance.md](D-office-acceptance.md) 和 [compatibility-matrix.md](../architecture/compatibility-matrix.md)。当前合成包测试和 GitHub CI 结果不替代真实 Office 重开记录。

### 3. 另行安排依赖升级

依赖升级建立独立工作流，并按评估报告分两步处理。

1. `quick-xml 0.37.5 → 0.41.x`，适配调用点并验证 XML 实体、属性预算和三种格式读写。
2. `zip 2.6.1 → 9.0.5`，适配 API，更新 MSRV 到至少 1.88，复核压缩后端、许可和 CI。

每次升级单独运行完整门禁，并记录 `Cargo.lock`、MSRV、三种格式生成和解析结果。依赖升级完成后再决定是否把 advisories 纳入 CI 门禁。

## 剩余事项

| 事项 | 当前状态 | 后续证据 |
| --- | --- | --- |
| 真实 Microsoft Word 重开 | 未完成（WPS 侧已通过） | 外部 Word 机器上的脚本输出、应用版本、文件哈希和再次解析结果 |
| RustSec 公告清零 | 未完成 | 独立依赖升级工作流，目标为 quick-xml 0.41.x 和 zip 9.0.5 |
| `main` 合并 | 等待 PR 审查 | 审查通过后的合并提交和远端 `main` 引用 |
| benchmark 数值门禁 | 按决定不启用 | 继续使用性能报告中的单机测量数据 |
| O/P 前端 | 暂缓 | 单独的前端可行性与实现工作流 |

## 完成判定

代码集成收口和 CI 验证的完成条件已经满足。最终审核文档已经整理完成并推送到集成分支，审查入口已建立。

- 集成分支提交与远端引用一致为 `d1f92ff`，PR #1 的 CI 全部通过
- 代码和 CI 修复均有提交与验证记录，最终审核文档已经推送
- 本地门禁通过，PR #1 的两次 GitHub 运行通过
- `docs/README.md`、Q 报告和兼容性矩阵已同步
- 工作树只保留主工作树，工作流分支保留
- PR 说明草案已经写入本文档，并用于创建 PR #1
- WPS 侧重开验收已完成，Microsoft Word 重开与依赖升级已明确列为后续事项

## PR 说明草案

**标题**：Phase 3 backend closure: three-format session saves, XLSX/PPTX editing, CLI and CI

```markdown
## Summary

- Session now saves, saves-as and reverts DOCX, XLSX and PPTX. CLI `export`
  and `validate` cover all three formats (`82a55b2`).
- XLSX and PPTX editing land with fidelity save paths and documented structural
  boundaries (`b2f6580`, `ffaba58`).
- Editor performance was re-measured after G/J/L and session wiring with no
  regression (`9e2e975`).
- Dependency upgrade impact was assessed without changing locked versions
  (`301070f`). The planned targets are quick-xml 0.41.x and zip 9.0.5.
- CI includes the Rust 1.85 MSRV job and dependency license checks. Two runner
  failures were fixed by `8069b4a` and `7f50027`.

## Verification

- Local fmt, clippy, 343 workspace tests, docs, bench compilation,
  `check-docs.sh`, and `cargo deny check licenses bans` passed.
- GitHub runs `46841797711` and `46841837319` passed the Windows/Linux check
  jobs, Rust 1.85 MSRV, dependency licenses and the non-blocking advisories
  scan. Earlier green runs were `46815766666`, `46815764544`, `46812932916`,
  `46813064805`, `46672592017`, `46673799158` and `46675039963`.
- Office acceptance uses deterministic synthetic DOCX/XLSX/PPTX packages under
  the agreed A2 scope. WPS Writer passed the scripted reopen on 2026-12-02;
  Microsoft Word still needs an external machine.

## Limits and follow-ups

- Microsoft Word reopening remains an external acceptance step. WPS Writer was
  verified locally; the host has no installed Word, and `Word.Application` is
  served by WPS Office there.
- Six RustSec advisories remain, all in zip 2.6.1. The quick-xml 0.41.0
  upgrade merged through PR #2 (`febcc15`) and cleared its two advisories;
  zip 9.x needs a 1.85 -> 1.88 MSRV decision before it can move.
- MSRV checks compile all targets but do not run tests. Benchmark numbers are
  not gated on shared runners.
- The O/P desktop frontend remains deferred.

## Branch and refs

- `integration/phase3-gh` is pushed at `d1f92ff`, the head of PR #1.
- `main` was not merged or pushed. `origin/main` is `6cdd285` and local
  `main` is `a9725fd`, one commit ahead.
- One main worktree remains and the workflow branches are retained.
- The quick-xml 0.41.0 upgrade was merged through PR #2 (`febcc15`); the
  `wf-dep-quickxml-041` branch stays at `04223dc` for reference.
```

## 相关文档

- [文档索引与工作流状态](../README.md)
- [会话工作流](M-session.md)
- [CLI 工作流](N-cli.md)
- [性能重测报告](C-editor-perf-remeasured.md)
- [依赖升级评估](dependency-upgrade-assessment.md)
- [CI 工作流](Q-ci.md)
- [真实 Office 验收](D-office-acceptance.md)
- [兼容性矩阵](../architecture/compatibility-matrix.md)

## 本轮审核记录

- 当前环境的 `git ls-remote` 曾因 DNS 暂不可用失败，因此远端实时引用以用户回执和本地跟踪引用共同记录；本轮确认 `origin/integration/phase3-gh` 为 `d1f92ff`。
- 本次最终整理先生成 `bff8e4d`，随后用 `fbf73ed` 校正最终提交引用，再用 `545cdad` 校正文档中的提交号，用 `052c257` 修复验收脚本并记录 WPS 重开，用 `be1990c`/`2c4338d`/`99cf33c`/`3dbf310` 校正文档与非阻塞 advisories job，`febcc15` 通过 PR #2 合入 quick-xml 0.41.0，最后 `d1f92ff` 更新合并后的公告数。以上均已推送到集成分支。
- 本轮在 `d1f92ff` 上重跑了代码门禁：**343 passed**、clippy、fmt 全绿；`scripts/check-docs.sh` 在新增 `.gitattributes` 后可在 Windows 直接执行，22 文件 / 113 链接 / 0 断链（含未跟踪的 `phase1-desktop-release-plan.md` 时为 23 / 114）。
- 2026-12-02 在本机补做了 Office 重开：WPS 侧脚本化通过，Word 侧因本机未安装 Microsoft Word 而仍待外部机器，详见 [D-office-acceptance.md](D-office-acceptance.md)。
