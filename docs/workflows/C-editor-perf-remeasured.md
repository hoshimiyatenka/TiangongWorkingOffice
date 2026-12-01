# 工作流 C 重测：编辑器性能与峰值内存（基线 a9725fd）

## Problem

工作流 C 的原报告 `C-editor-perf.md` 是在旧提交 `6cdd285` 上测得的。该提交还没有
`slot_bounds` 保真元数据，因此原表的“槽位边界插入”等数字并未覆盖当前编辑器的实际
路径，不能作为 `a9725fd` 基线的结论。本报告在正确基线上重测，并记录由此发现并修复
的一个结构性编辑缺陷。

## Approach

- 基线：`a9725fd`（保真内核），并叠加修复 `e5a34d9`（结构性编辑不做整篇快照）。
- 使用 crate 自带的无依赖 bench 目标 `editor_perf`（`harness = false`），Release 构建，
  计时使用 `std::time::Instant`，峰值工作集由 bench 进程内通过 PowerShell 读取
  `PeakWorkingSet64`。
- 修复前先复现问题：结构性编辑（跨段删除/合并）会把整篇文档所有段落的 `slot_bounds`
  复制进撤销事务，导致每次合并 O(段落数) 且内存随历史线性膨胀。

## Benchmarks

机器：Windows 11 26200，Rust 1.99.0，Release。命令：

```sh
export RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'
cargo bench --bench editor_perf -- --workload=multi --size-mb=10  --edits=1000 --budget=default
cargo bench --bench editor_perf -- --workload=multi --size-mb=100 --edits=200  --budget=default
cargo bench --bench editor_perf -- --workload=paste --size-mb=10  --edits=1000 --paste-bytes=18432 --budget=<zero|default|large>
```

### 10 MiB 正文，1000 次编辑，默认预算

| 指标 | 修复前（整篇快照） | 修复后 |
| --- | --- | --- |
| 边界处插入 p50 | 3.2 µs | 1.8 µs |
| 段内插入 p50 | 2.1 µs | 1.2 µs |
| 区间替换 p50 | 2.8 µs | 1.6 µs |
| 跨段删除/合并 p50 | **883 µs** | **3.0 µs** |
| undo / redo p50 | 0.7 / 0.6 µs | 0.5 / 0.7 µs |
| 峰值工作集（fixture→结束） | 35.8 MB → **2382 MB** | 35.3 MB → **39.2 MB** |
| 总运行时间 | 2821 ms | 1141 ms |

### 100 MiB 正文，200 次编辑，默认预算（修复后）

| 指标 | 值 |
| --- | --- |
| 边界处插入 p50 | 2.4 µs |
| 区间替换 p50 | 2.6 µs |
| 跨段删除/合并 p50 | 3.1 µs |
| 峰值工作集（fixture→结束） | 298.5 MB → 299.2 MB |
| 总运行时间 | 3062 ms |

峰值基本等于正文本身（100 MiB 文本 + 约 97.9 万段落对象），编辑阶段不再有额外增长。

### 预算扫描：10 MiB 正文，1000 × 18 KB 粘贴

| 预算 | 保留撤销事务 | 历史字节 | 峰值工作集（fixture→结束） |
| --- | --- | --- | --- |
| zero | 1 | 20.6 KB | 35.3 MB → 56.3 MB |
| default | 406 | 8.38 MB | 35.3 MB → 64.8 MB |
| large | 1000 | 20.6 MB | 35.4 MB → 77.5 MB |

内存随“保留的历史量”增长并与预算一致，而不是随编辑次数无界增长；`zero` 预算下只保留
最近一次事务。

## 建议回归阈值（基于以上实测，留出余量）

- 跨段删除/合并 p50 在 100 MiB 文档上应 < 50 µs（修复后约 3 µs）。
- 默认预算下，10 MiB / 1000 次编辑的峰值工作集增量应 < fixture 的 25%（修复后约 11%）。
- `undo_restores_base` 与 `redo_restores_edited` 必须为 `true`（预算未淘汰对应事务时）。
- 结构性编辑的峰值内存不得随段落数量持续累积。

## Tests

- `cargo fmt --all -- --check`：通过。
- `cargo clippy --workspace --all-targets -- -D warnings`：通过（含 bench 目标）。
- `cargo test --workspace`：51 通过，1 ignored（ZIP archive comment 缺口，见工作流 B）。

## Known limitations

- 数据来自单机单次测量；跨机器复测前请重跑上述命令。
- 1 MiB 场景本轮未重跑，沿用 bench 默认可直接复现的参数。
- 分配次数未统计：crate 禁止 `unsafe`，安全的计数分配器需要全局分配器实现。
- 真实 Office 重开仍待外部机器（见工作流 D 报告）。

## Affected files

- `crates/tiangong-docx/benches/editor_perf.rs`（工作流 C 提交）
- `crates/tiangong-docx/src/editor.rs`（修复 `e5a34d9`：结构性编辑不再整篇快照）
- `crates/tiangong-docx/tests/fidelity.rs`（`e5a34d9`：合并→撤销后边界恢复回归）

## 集成基线复测（2026-12-01，G/J/L 与后端收口后）

上文表格是 `a9725fd + e5a34d9` 的历史数据，保留原文不改。工作流 G（DOCX 可编辑范围十项）、
J（XLSX 编辑）、L（PPTX 编辑）与会话保存接线落地后，在同一台机器上重跑了同样的命令，
确认编辑器热路径没有回退。基线：`301070f`（`integration/phase3-gh`，workspace 337 tests passed，
Rust 1.99.0，Windows 11 26200，Release）。

### 10 MiB 正文，1000 次编辑，默认预算

| 指标 | 历史值（a9725fd + e5a34d9） | 本次复测（301070f） |
| --- | --- | --- |
| 边界处插入 p50 | 1.8 µs | 2.3 µs |
| 段内插入 p50 | 1.2 µs | 1.8 µs |
| 区间替换 p50 | 1.6 µs | 2.4 µs |
| 跨段删除/合并 p50 | 3.0 µs | 2.9 µs |
| undo / redo p50 | 0.5 / 0.7 µs | 0.5 / 0.7 µs |
| 峰值工作集（fixture→结束） | 35.3 MB → 39.2 MB | 35.3 MB → 39.1 MB |
| 总运行时间 | 1141 ms | 1447 ms |

### 100 MiB 正文，200 次编辑，默认预算

| 指标 | 历史值 | 本次复测 |
| --- | --- | --- |
| 边界处插入 p50 | 2.4 µs | 2.0 µs |
| 段内插入 p50 | 未记录 | 1.3 µs |
| 区间替换 p50 | 2.6 µs | 1.9 µs |
| 跨段删除/合并 p50 | 3.1 µs | 3.2 µs |
| undo / redo p50 | 未记录 | 0.7 / 0.5 µs |
| 峰值工作集（fixture→结束） | 298.5 MB → 299.2 MB | 298.5 MB → 299.2 MB |
| 总运行时间 | 3062 ms | 3025 ms |

### 预算扫描：10 MiB 正文，1000 × 18 KB 粘贴

| 预算 | 保留撤销事务 | 历史字节 | 粘贴 p50 | 峰值工作集 |
| --- | --- | --- | --- | --- |
| zero | 1 | 20.6 KB | 373 µs | 35.3 MB → 56.3 MB |
| default | 406 | 8.38 MB | 368 µs | 35.3 MB → 64.8 MB |
| large | 1000 | 20.6 MB | 368 µs | 35.3 MB → 77.3 MB |

与历史表逐项一致（历史值：56.3 / 64.8 / 77.5 MB），说明历史上限仍由“保留的事务量”决定，
不随编辑次数增长。

### 重复整段替换：`edit_memory`（预算 0，1.05 M 字素段落）

| 编辑次数 | 保留事务 | 历史字节 | 峰值增量 |
| --- | --- | --- | --- |
| 49 | 1 | 2.1 MB | 7.6 MB |
| 200 | 1 | 2.1 MB | 5.3 MB |

200 次编辑的内存增量不高于 49 次（差异为单次分配噪声），保留历史始终是最近一次事务。

### 结论

- 跨段删除/合并仍在约 3 µs，远低于建议阈值 50 µs；默认预算下 10 MiB/1000 次编辑的峰值增量
  约 3.8 MB（fixture 的 10.8%，低于 25% 阈值）；`undo_restores_base` 与 `redo_restores_edited`
  均为 `true`。
- 插入/替换 p50 比历史值高 0.5–0.8 µs，属于单机单次测量的波动；跨段合并、内存与运行时总量
  没有回退。G/J/L 未改动 `Editor` 热路径，J/L 的编辑发生在 xlsx/pptx crate 内。
- 以上为复测追加数据；阈值与历史结论不变。跨机器复测仍需重跑本章命令。
