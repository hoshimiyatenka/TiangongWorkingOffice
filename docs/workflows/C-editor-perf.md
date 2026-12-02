# 编辑器性能与峰值内存基准（工作流 C）

> 注意：本文件表格中的数字在旧工作树 `6cdd285` 上测得，未覆盖 `slot_bounds`。正确基线
> `a9725fd`（含结构性编辑修复 `e5a34d9`）的重测数据见
> [C-editor-perf-remeasured.md](C-editor-perf-remeasured.md)，本文件仅保留方法说明与原始记录。

分支：`wf/c-editor-perf`。基线提交：`a9725fd`（本工作树基于 `6cdd285`，即纯文字 DOCX 读写与编辑内核）。

本文件记录 `tiangong-docx` 编辑器内核的可复现性能与内存测量：结论、方法、原始数据、建议回归阈值和已知限制。除 `crates/tiangong-docx/Cargo.toml` 与新增的 `benches/editor_perf.rs` 外，本次改动不涉及 `src/`、不改变公开接口、不引入任何新依赖。

## Problem

编辑器内核已通过功能测试，但缺少可复核的性能与内存证据，无法回答三个问题：

1. 一次编辑（槽位边界更新、段内插入、区间替换、跨段合并）的耗时量级是多少，是否随正文规模增长？
2. 撤销/重做栈的内存是否随编辑次数线性增长，`HistoryStats::logical_bytes` 与真实进程内存的关系是什么？
3. 中文、Emoji、组合字符（组合附加符）段落是否带来额外的编辑成本？

在此之前，只有 `examples/edit_baseline.rs` 一个固定场景脚本（240 次小插入，96 段、含 256 KiB 长段），无法参数化正文规模、编辑次数和历史预算，也没有进程级内存指标。

## Approach

### 测量目标：无依赖的自定义 bench

新增 `crates/tiangong-docx/benches/editor_perf.rs`，在 `Cargo.toml` 中以 `[[bench]] harness = false` + `test = false` 声明。选择该形式的原因：

- 每个场景必须独占一个进程，才能用 `Get-Process -Id <pid> PeakWorkingSet64` 读到干净的进程峰值工作集；`cargo test` 不会误跑它（`test = false`）。
- 不引入统计库（criterion 等）。**本次没有新增 dev-dependency**：计时用 `std::time::Instant`，分位数用最近秩法自行计算，内存用 PowerShell 子进程读取。因此 `Cargo.lock` 无变化，许可证面无新增第三方组件。

### 夹具（fixture）

| 区域 | 构造 | 用途 |
| --- | --- | --- |
| unicode 区（文档前部） | 每段 2 个 run，run 由 Emoji（含 ZWJ 家庭序列）、组合字符、混合三类种子重复而成 | 需求 4：Unicode 段落进入正文规模，并单独测量 |
| 纯文本区（文档主体） | 每段 2 个 run × 24 字素，ASCII 与汉字交替 | 字素偏移与字符偏移一一对应，可精确构造"槽位边界 / 段内"位置 |
| 单段窗口（`--workload=window`） | 整个正文为 1 个段落，含 2 万～44 万个 run | 最坏情况：字素定位要扫描整段 |

纯文本区段数取 `max(目标字节 / 96, 6 × 编辑操作数 + 1024)`，保证每个被测操作都落在一段未被先前操作改写过结构的段落上，避免"第一次是段内插入、之后变成边界插入"的测量漂移。

### 负载与阶段

| 负载 | 被测操作（每次 = 一次公开 API 调用） |
| --- | --- |
| `multi` | ①槽位边界插入（偏移 24，正好是 run 边界，不分裂 run）②段内插入（偏移 8，分裂 run 后 splice）③区间替换（`[8, 11)` 三字素换一个）④跨段删除合并（段尾到下一段段首，`delete` 后两段合一） |
| `paste` | 等长粘贴（默认 16 KiB）插入到段首，用于对比历史预算 |
| `unicode` | 在 Emoji / 组合 / 混合 / 纯文本四类段落上各做插入与一字素替换 |
| `window` | 单段正文，在段首、1/8、1/2、7/8 处插入并立即撤销 |

每次插入的标记在 ASCII、汉字、Emoji、组合序列 `e\u{301}` 之间轮换，因此 `multi` 与 `unicode` 负载同时覆盖了多字节与组合字素的路径。

测量规则：

- 计时区间恰好包住一次 API 调用；`p50`/`p95` 为该阶段全部样本的最近秩分位（样本数 = `edits × reps`）。
- 撤销/重做对整条事务栈计时；随后再做一次不计时的撤销，用 FNV-1a 指纹（段数、run 数、UTF-8 字节、内容哈希）验证文档逐字节回到基线，防止"快但错"。
- 峰值工作集在夹具生成后与场景结束时各读一次，读取自身进程（`std::process::id()`），不是 PowerShell 子进程。
- 场景开始前用小夹具（256 段）做 256 轮插入/粘贴/替换/撤销预热，消除首次触页偏差。未预热时的对照测量中，第一阶段 5 个样本的 p50 曾达 12.9 µs，预热后为 2.0 µs。
- 每个场景运行独立进程；矩阵中每行重复 3 次取中位数。

### 精确命令

```sh
export RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'

cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 主矩阵：正文 1/10 MiB × 编辑 1/50/200/1000 × 3 次重复
cargo bench --bench editor_perf -- --size-mb=1  --edits=1   --reps=32
cargo bench --bench editor_perf -- --size-mb=1  --edits=1000
cargo bench --bench editor_perf -- --size-mb=10 --edits=1000
# …

# 历史预算对比（10 MiB 正文，1000 次 16 KiB 粘贴）
cargo bench --bench editor_perf -- --workload=paste --size-mb=10 --edits=1000 --budget=zero
cargo bench --bench editor_perf -- --workload=paste --size-mb=10 --edits=1000 --budget=default
cargo bench --bench editor_perf -- --workload=paste --size-mb=10 --edits=1000 --budget=large

# Unicode 四类段落（1 MiB 正文，每类 200 次插入 + 200 次替换）
cargo bench --bench editor_perf -- --workload=unicode --size-mb=1 --edits=200

# 单段窗口（1 MiB / 10 MiB 单段正文）
cargo bench --bench editor_perf -- --workload=window --size-mb=1  --reps=5
cargo bench --bench editor_perf -- --workload=window --size-mb=10 --reps=3

# 大正文
cargo bench --bench editor_perf -- --size-mb=50  --edits=200
cargo bench --bench editor_perf -- --size-mb=100 --edits=200

# 一致性交叉核对（既有脚本，只读运行）
cargo run --release --example edit_baseline
```

`cargo bench` 会自动在参数末尾追加 `--bench`，bench 端已容忍该标记。完整运行日志（每场景一个文件，原始 `key=value` 行）保存在 `target/bench-results/`（被 `.gitignore` 忽略，可由上述命令重新生成）。

## Compatibility

- **公开接口**：未改动。`Editor::{new, with_history_budget, with_history_limits, replace, insert, delete, undo, redo, history_stats}`、`TextPosition`/`TextRange`、`Document`/`Paragraph`/`TextRun` 均按原样使用；未新增任何 `pub` 项。
- **依赖**：无新增。`Cargo.toml` 只增加 `[[bench]]` 段（`name = "editor_perf"`、`harness = false`、`test = false`），`Cargo.lock` 未变化。
- **构建**：`cargo test --workspace` 不会编译或运行该 bench（`test = false`），`cargo build` 亦不编译；只有 `cargo bench --bench editor_perf` 会构建它。
- **平台**：峰值工作集读取用 `#[cfg(windows)]` 包裹，非 Windows 目标返回 `unavailable`，可用 `--no-peak-ws` 跳过。文件本身 `#![forbid(unsafe_code)]`。
- **MSRV**：用到的 `usize::div_ceil`（1.73）、let-else（1.65）、内联格式化实参（1.58）均低于工作区 `rust-version = 1.85`。
- **文件格式**：不涉及 DOCX 读写行为，导入/导出既有测试全部通过。

## Tests

```text
cargo fmt --all -- --check                      通过（无输出）
cargo clippy --workspace --all-targets -- -D warnings
                                               通过（Finished，无警告，bench 目标同样受检）
cargo test --workspace                         通过
  unittests src/lib.rs            13 passed
  tests/docx.rs                    8 passed
  tests/editor_docx.rs             1 passed
  Doc-tests                        0 passed
```

bench 自身的正确性断言（任一失败即以非零码退出，故上述矩阵的每行同时是一次回归验证）：

- 每次编辑的 `EditOutcome::changed()` 必须为真（防止把"无变化 no-op"计时成编辑）。
- 插入返回 `EditOutcome` 成功，位置假设（偏移 24 为 run 边界、偏移 8 在 run 内、`[4,5)` 在 Emoji/组合段落内合法）若被打破会直接 panic，而不是静默降级。
- 撤销全部事务后文档指纹必须等于基线；重做全部事务后必须等于编辑态指纹。所有未发生历史淘汰的场景均为 `true`。
- 使用 `--budget=zero|default` 且粘贴总量超过预算时 `history_evicted=true`、`undo_restores_base=false`，这是预算语义的正常结果，不是缺陷。

## Benchmarks

### 机器与环境

| 项目 | 值 |
| --- | --- |
| OS | Windows 11 专业版，10.0.26200，build 26200 |
| CPU | AMD Ryzen 9 9950X3D，16 核 32 线程 |
| 内存 | 100,552,060,928 B（约 93.6 GiB） |
| 工具链 | rustc 1.99.0 (b940084d7 2026-09-28)，cargo 1.99.0，host `x86_64-pc-windows-gnu` |
| 构建 | `cargo bench`（bench profile，继承 Release 优化）；每次运行打印 `release_like=true` |
| 链接 | 需 `RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`（LLVM-MinGW 缺 libgcc/libgcc_eh） |
| 其他 | 未记录 GPU、电源模式、冷/热缓存状态；单机单会话测量，未交替测量其他分支 |

规模说明：`--size-mb` 指正文 UTF-8 文本字节数；实际值每行打印 `document_text_utf8_bytes`，误差 ≤0.2%。

### 表 1　多段正文编辑矩阵（`multi`，`--budget=default`，3 次取中位数）

时间单位为微秒；`p50 / p95`。`retained tx` = 撤销栈保留事务数。

| 正文 | edits | 样本/阶段 | 峰值 WS（夹具后） | 峰值 WS（结束） | 槽位边界插入 | 段内插入 | 区间替换 | 跨段删除合并 | 撤销 | 重做 | history 逻辑字节 | retained tx |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 MiB | 1 | 32 | 8.57 MB | 8.79 MB | 2.00 / 5.60 | 1.30 | 1.70 | 2.90 | 0.40 / 1.40 | 0.30 | 1,424 B | 128 |
| 1 MiB | 50 | 50 | 8.63 MB | 8.88 MB | 2.00 / 5.30 | 1.30 | 1.80 | 2.80 | 0.50 / 1.40 | 0.30 | 2,222 B | 200 |
| 1 MiB | 200 | 200 | 8.57 MB | 9.30 MB | 1.80 / 4.40 | 1.30 | 1.50 | 3.20 | 0.40 / 0.90 | 0.30 | 8,900 B | 800 |
| 1 MiB | 1000 | 1000 | 8.59 MB | 12.03 MB | 2.00 / 3.40 | 1.10 | 1.60 | 2.90 | 0.40 / 1.00 | 0.50 | 44,500 B | 4,000 |
| 10 MiB | 1 | 32 | 31.43 MB | 31.69 MB | 2.10 / 5.40 | 1.20 | 1.60 | 2.80 | 0.60 / 1.90 | 0.50 | 1,424 B | 128 |
| 10 MiB | 50 | 50 | 31.39 MB | 31.74 MB | 1.80 / 5.10 | 1.20 | 1.60 | 3.10 | 0.50 / 1.40 | 0.40 | 2,222 B | 200 |
| 10 MiB | 200 | 200 | 31.39 MB | 32.23 MB | 1.70 / 4.40 | 1.20 | 1.50 | 2.80 | 0.40 / 1.00 | 0.50 | 8,900 B | 800 |
| 10 MiB | 1000 | 1000 | 31.37 MB | 34.70 MB | 2.60 / 4.30 | 1.20 | 1.50 | 2.90 | 0.50 / 1.00 | 0.60 | 44,500 B | 4,000 |

结论：

- 编辑、撤销、重做耗时与正文规模基本无关（1 MiB → 10 MiB 后 p50 变化在噪声内）。原因是每次编辑只触及所在段落的 run，正文规模体现在夹具生成与内存，而不是单次编辑。
- 槽位边界插入（2.0 µs）略慢于段内插入（1.2 µs）：两者的 run 分裂成本都不显著，差异来自 `insert` 收尾时对插入点之后文本的字素扫描——边界阶段插在偏移 24，段内阶段插在偏移 8，扫描长度不同。绝对差异 < 1 µs。
- 单事务撤销/重做 0.3–0.6 µs（p95 ≤ 1.9 µs），比编辑快 3–5 倍，因为它用内部 run/字节位置，不重新解析字素。

### 表 2　内存是否有随编辑次数线性增长（10 MiB，`--budget=default`；1,000 次为 3 次中位数，其余 2 次）

| edits | 创建事务 | 保留事务 | history 逻辑字节 | 峰值 WS（夹具后） | 峰值 WS（结束） | 相对夹具增幅 |
| --- | --- | --- | --- | --- | --- | --- |
| 1,000 | 4,000 | 4,000 | 44,500 B | 31.37 MB | 34.70 MB | +10.6% |
| 2,000 | 8,000 | 4,096（上限） | 78,264 B | 31.38 MB | 35.86 MB | +14.3% |
| 4,000 | 16,000 | 4,096（上限） | 128,672 B | 31.38 MB | 37.49 MB | +19.5% |

结论：编辑次数 4 倍（1000 → 4000）只带来 +2.8 MB（相对夹具 +8.9 个百分点），且保留事务数被 `max_transactions`/预算封顶在 4096。保留状态是**有界**的，不存在"每次编辑留一份文本日志"的线性增长；残余增长来自每个事务的命令元数据（约 800 B/事务，含 `Vec<PatchCommand>` 与文本 `String` 容量）以及分配器在 16,000 次事务周转后的高水位，而不是文档或历史文本膨胀。

### 表 3　历史预算对比（10 MiB 正文，1000 次 16 KiB 粘贴，3 次取中位数）

粘贴载荷按种子整段补齐，实际为 18,316 B（运行日志 `paste_payload_utf8_bytes=18316`），因此 `large` 预算下的历史逻辑字节为 1000 × 18,316 B。

| 预算 | 保留事务 | history 逻辑字节 | 峰值 WS（夹具后） | 峰值 WS（结束） | 粘贴 p50 / p95 | 撤销 p50 | 重做 p50 | 历史淘汰 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `zero`（0 B） | 1 | 18,316 B | 31.35 MB | 49.95 MB | 325–358 µs / 546–572 µs | 10.2 µs | 9.4–11.0 µs | 是 |
| `default`（8 MiB） | 457 | 8,370,412 B | 31.39 MB | 58.53 MB | 326–350 µs / 520–571 µs | 0.5 µs | 7.8–9.3 µs | 是 |
| `large`（256 MiB） | 1,000 | 18,316,000 B | 31.38 MB | 68.75 MB | 341–361 µs / 567–595 µs | 0.4–0.5 µs | 7.0–8.9 µs | 否 |

结论：

- 进程峰值与保留的历史文本量同步：58.53 − 49.95 = 8.58 MB（保留 8.37 MB 逻辑字节）、68.75 − 58.53 = 10.22 MB（多保留 9.95 MB）。即"内存 ≈ 文档 + 保留的历史 + 固定开销"，预算就是内存上界。
- `default` 预算下 `history_logical_bytes` 停在 8,370,412 B < 8,388,608 B，逐出最早的事务，符合文档承诺的语义；`zero` 只保留最新 1 个事务。
- 粘贴 p50 约 0.33 ms 与预算无关：成本来自 `insert` 收尾对整段文本做字素扫描（16 KiB 段落 ≈ 1.6 万次字素判定），不来自历史。

### 表 4　Unicode / 中文 / Emoji / 组合字符段落（1 MiB 正文，每类 200 次，3 次取中位数）

| 段落类型 | 插入 p50 | 插入 p95 | 替换 p50 | 替换 p95 |
| --- | --- | --- | --- | --- |
| 纯文本（ASCII/汉字） | 1.00 µs | 1.60 µs | 1.00 µs | 1.40 µs |
| Emoji（含 ZWJ 家庭序列） | 1.70 µs | 5.10 µs | 1.50 µs | 2.90 µs |
| 组合字符（`e\u{301}`、`A\u{308}`） | 1.30 µs | 3.20 µs | 1.00 µs | 2.10 µs |
| 混合（中文 + Emoji + 组合） | 1.10 µs | 2.10 µs | 1.00 µs | 1.50 µs |

该场景：1.05 MB 正文、1600 个事务、撤销 p50 0.30 µs / p95 0.70 µs、峰值 WS 9.94 MB、`undo_restores_base=true`。Emoji 段落最慢（插入 p95 5.1 µs），仍低于 5 µs 量级；组合序列没有额外惩罚。

### 表 5　单段长正文：最坏情况（`window`，撤销不扫描）

| 正文 | 段首 0 | 1/8 | 1/2 | 7/8 | 撤销（段首 / 1/2 / 7/8） | 峰值 WS（夹具后 → 结束） |
| --- | --- | --- | --- | --- | --- | --- |
| 1 MiB（524,280 字素） | 1.09 ms | 4.40 ms | 11.92 ms（p95 14.2） | 22.10 ms（p95 24.9） | 9.0 / 12.8 / 7.7 µs | 8.16 → 9.27 MB |
| 10 MiB（5,242,872 字素） | 14.35 ms | 40.82 ms | 128.2 ms（p95 135.1） | 196.6 ms（p95 205.0） | 261.7 / 208.9 / 46.5 µs | 28.59 → 39.11 MB |

结论：单次编辑成本 ≈ `a × 段落字节数 + b × 插入点字素数`，与本基准的方法一致（`resolve_position` 从段首扫描到插入点，`insert_lines` 收尾再对整段做一次文本拼接与字素定位）。实测斜率约 43–48 ns/字素；撤销几乎与插入点无关（0.05–0.26 ms），因为撤销按内部 run/字节位置回放。10 MiB 单段的峰值比多段夹具高 10.5 MB，正是每次编辑临时拼接的整段文本副本。

对照既有 `examples/edit_baseline.rs`（256 KiB 长段、插入点最远 61k 字素）：`edit_ns_p50=1,264,900 ns`，`undo_ns_p50=1,600 ns`，`history_logical_bytes=660`，与本表 1 MiB 单段（1.09 ms @ 段首、4.4 ms @ 65k 字素）的量级一致，说明两套夹具测的是同一成本结构。

### 表 6　大正文（`multi`，`--edits=200`，2 次）

| 正文 | 段数 | 槽位边界插入 | 段内插入 | 区间替换 | 跨段删除合并 | 撤销 p50 | 峰值 WS（夹具后 → 结束） | 进程运行时长 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 50 MiB（52,428,738 B） | 489,548 | 1.7–2.1 µs | 1.1–1.2 µs | 1.5–2.0 µs | 2.9–4.5 µs | 0.5 µs | 132.8 → 133.6 MB | ≈2.0 s |
| 100 MiB（104,857,550 B） | 979,095 | 1.7–1.8 µs | 1.2–1.3 µs | 1.6 µs | 2.8–2.9 µs | 0.4–0.5 µs | 259.5 → 260.1 MB | ≈2.9–3.1 s |

50 MiB 与 100 MiB 均在本机稳定完成（各 2 次，`undo_restores_base=true`、`redo_restores_edited=true`），不是"仅保留开关、未运行"。峰值工作集与正文近似线性：约 `2.5 × 正文字节 + 6 MB`。单次编辑仍然与规模无关（≤ 4.5 µs），说明 100 MiB 文档的编辑延迟不随文档总量增长。

### 回归阈值建议（仅供评审，不作为硬性失败测试）

基准数字有 5–15% 的机器内波动（尤其 p95），阈值按 2 倍余量设定，并建议要求"连续 3 次超阈值"才判定回归。硬件或电源模式变化时应先复测基线。

| 编号 | 指标 | 建议阈值 | 本次实测 |
| --- | --- | --- | --- |
| T1 | 多段正文（≤100 MiB）槽位边界/段内插入 p50 | ≤ 5 µs | 1.1–2.7 µs |
| T2 | 同上 p95 | ≤ 15 µs | 2.8–7.2 µs |
| T3 | 区间替换 p50 | ≤ 5 µs | 1.4–1.8 µs |
| T4 | 跨段删除合并 p50 / p95 | ≤ 8 µs / ≤ 20 µs | 2.8–4.5 / 4.9–5.6 µs |
| T5 | 单事务撤销/重做 p50 / p95 | ≤ 2 µs / ≤ 6 µs | 0.3–0.6 / 0.9–2.1 µs |
| T6 | Emoji/组合/混合段落插入与替换 p50 / p95 | ≤ 5 µs / ≤ 12 µs | 1.0–1.9 / 1.4–5.1 µs |
| T7 | 峰值工作集（多段正文） | ≤ 3.0 × 正文 UTF-8 字节 + 16 MB | 1 MiB: 8.6 MB；10 MiB: 34.7 MB；50 MiB: 133.6 MB；100 MiB: 260.1 MB |
| T8 | 峰值工作集随编辑次数增长 | 1,000 → 4,000 次编辑的增幅 ≤ 夹具峰值 25% | +19.5%（+6.1 MB） |
| T9 | `history_logical_bytes` | 恒 ≤ `budget_bytes`；4,000 个小事务 ≤ 2 MiB | 44,500 B（预算 8 MiB） |
| T10 | 单段正文插入 | p50 ≤ 60 ns × 插入点字素数 | 42.8–48.1 ns/字素 |
| T11 | 单段正文撤销 | p50 ≤ 1 ms，且与插入点无关 | 0.05–0.26 ms |
| T12 | 预算语义 | `zero` 保留 1 个事务；`default` 逻辑字节 ≤ 8 MiB；`large` 保留全部 | 1 / 8,370,412 B / 1,000 |

T10 是本轮最重要的守门指标：它把"大段文档编辑卡顿"量化为可测的每字素成本；T7/T8 守住内存预算；T1–T6 守住常规文档的单次编辑延迟。

## Known limitations

1. **未做分配计数**。crate 禁止 `unsafe`，安全的全局分配器包装也需要实现 `GlobalAlloc`（`unsafe`）或改动 `src/`，两者都超出本次范围。内存全部用峰值工作集（含约 6 MB 进程固有开销、分配器碎片与 PowerShell 查询前的临时分配），不是"编辑器净内存"。
2. **单机单次会话**。未在第二台机器、不同电源模式或交替分支条件下复测；p95 的稳定性弱于 p50，矩阵中 p95 列的波动最大约 15%。
3. **夹具是合成文本**。段长 96 字节（2 run × 24 字素）、ASCII/汉字交替，覆盖 Unicode 类别但不等同真实文档的段长分布、run 数与样式结构；真实 DOCX 的 run 数通常更少、段更长。
4. **`multi` 夹具的段数下限会放大正文**：当 `编辑次数 × 6 + 1024` 超过正文可容纳段数时（例如 1 MiB 配 2000 次编辑），实际正文会大于名义规模。每次运行都打印 `document_text_utf8_bytes` 与 `zone_plain_paragraphs`，据此判断；本次矩阵未出现该情况（1 MiB 上限为 1000 次编辑）。
5. **预算淘汰时 `undo_restores_base=false` 是预期结果**，`zero`/`default` + 大粘贴场景就是如此；不要把它当作回归。
6. **未覆盖导入/导出路径**。`import_docx`/`write_new_docx` 的耗时与内存不在本次测量范围；任务说明中提到的 `examples/import_memory.rs`、`examples/edit_memory.rs` 在本基线并不存在（只有 `examples/edit_baseline.rs`，已只读运行作交叉核对）。导入路径需要单独工作流（`wf/b-package-fidelity` 方向）。
7. **未测交互指标**。输入延迟、滚动帧时间、IME 路径需要 GPUI 侧的真实界面与真实键盘事件，本内核基准不能替代。
8. **未实现硬性失败门禁**。阈值仅写入本文件；如需 CI 门禁，建议新增一个只比较 `target/bench-results/` 中 p50 与预算不变量的脚本，并允许 2 倍波动。

## Affected files

| 文件 | 变更 |
| --- | --- |
| `crates/tiangong-docx/Cargo.toml` | 新增 `[[bench]] name = "editor_perf"`（`harness = false`、`test = false`）及说明注释；无依赖变更 |
| `crates/tiangong-docx/benches/editor_perf.rs` | 新增（约 910 行）：夹具生成、四种负载、计时/分位、FNV-1a 指纹校验、PowerShell 峰值工作集读取、CLI |
| `docs/workflows/C-editor-perf.md` | 新增：本报告 |

未修改：`crates/tiangong-docx/src/**`、`tests/**`、`examples/edit_baseline.rs`、`Cargo.lock`、根 `Cargo.toml`。

## 附录：原始输出片段

`target/bench-results/run-multi-10-1000-1.log`（10 MiB，1000 次编辑，`--budget=default`）：

```text
bench=tiangong-docx-editor-perf-v1
workload=multi
size_mb_requested=10
edits=1000
reps=1
samples_per_pass=1000
budget=default
budget_bytes=8388608
max_transactions=4096
release_like=true
document_paragraphs=97907
document_runs=195814
document_text_utf8_bytes=10485728
fixture_fingerprint=e4efa3a820fff458
zone_unicode_paragraphs=4369
zone_plain_paragraphs=93538
peak_ws_after_fixture_bytes=31457280
op_insert_boundary_samples=1000
op_insert_boundary_p50_ns=1800
op_insert_boundary_p95_ns=3000
op_insert_midrun_p50_ns=1200
op_replace_range_p50_ns=1700
op_delete_join_p50_ns=4100
op_undo_p50_ns=500
op_undo_p95_ns=900
op_redo_p50_ns=400
transactions_created=4000
undo_observed=4000
redo_observed=4000
history_evicted=false
undo_restores_base=true
redo_restores_edited=true
second_undo_restores_base=true
history_undo_transactions=4000
history_logical_bytes=44500
peak_ws_final_bytes=34811904
total_runtime_ms=1027
```

`target/bench-results/run-budget-default-1.log`（10 MiB，1000 次 16 KiB 粘贴，`--budget=default`）：

```text
op_paste_samples=1000
op_paste_p50_ns=349900
op_paste_p95_ns=579000
transactions_created=1000
undo_observed=457
history_evicted=true
undo_restores_base=false
history_undo_transactions=457
history_logical_bytes=8370412
peak_ws_after_fixture_bytes=31391744
peak_ws_final_bytes=58531840
edited_text_utf8_bytes=28801728
```
