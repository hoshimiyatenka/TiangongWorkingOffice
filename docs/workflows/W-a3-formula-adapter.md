# A3：XLSX 公式 adapter 与三态缓存写回

## Problem

`tiangong-xlsx` 的公式编辑只写 `<f>`，不写缓存 `<v>`（见 [J-xlsx-edit.md](J-xlsx-edit.md) 的公式策略）。这在用户改完输入、公式结果已经变化时仍然成立，但发布说明要求公式单元格有三种可区分状态：已计算、错误、未计算。只写 `<f>` 的后果是：每个读到的应用都可能显示陈旧缓存，或者在没有引擎时干脆不显示任何结果。

A3 的目标是：把 IronCalc 的求值结果作为缓存写回，并且**永远不写引擎没有真正算出来的值**。

## Approach

新增 crate `crates/tiangong-formula`（workspace 成员，`unsafe_code = "forbid"`），一个入口：

```rust
pub fn recalculate(book: &mut EditableWorkbook) -> Result<Recalculation, FormulaError>
```

流程：保真写成字节 → `ironcalc::import::load_from_xlsx_bytes` → `Model::from_workbook` → **显式 `model.evaluate()`** → 逐公式单元格决定状态 → 用 `EditableWorksheet::set_formula_with_cache` 写回。

### 三态判定来自哪里

| 状态 | 判定来源 | 写回内容 |
| --- | --- | --- |
| `Calculated` | 文本通过白名单，且引擎给出数值/文本/布尔 | `<f>` + 对应 `t` 的 `<v>` |
| `Error` | 同上，但引擎给出错误值（`#DIV/0!`、`#REF!`、`#VALUE!`、`#N/A`、`#NAME?` …） | `<f>` + `t="e"` 的 `<v>` |
| `Circular` | 引擎给出 `#CIRC!` | 只写 `<f>`，缓存清空 |
| `Unsupported` | 文本里出现白名单外的函数调用 | 只写 `<f>`，缓存清空 |
| `Unreadable` | 公式文本为空（共享公式子单元格），或引擎对单个单元格拒绝求值 | 只写 `<f>`，缓存清空 |

**`Unsupported` 不能从引擎输出推断。** 实测 `=FOOBAR(1)`、`=ZORP(1,2)`、`=WEBSERVICE(...)` 全部返回 `#NAME?`，与真实的名称错误完全无法区分。所以状态由 `function_names()` 在求值前扫描公式文本得出：识别后跟 `(` 的标识符、跳过双引号字符串（含 `""` 转义）、剥离 `_xlfn.` 前缀、大小写不敏感比对白名单。只有白名单外的调用才使整个单元格变成 `Unsupported`——一个不支持的调用就足以让整格不可信。

**`#CIRC!` 单独建模。** Excel 对循环引用显示 0 并弹警告，从不把这个 token 写进文件。若把 `#CIRC!` 当普通错误缓存，就等于发明了一个任何表格都不会产出的值，所以它走"缓存清空"路径。这与 [phase1-p0-decisions.md](phase1-p0-decisions.md) §2.2 的约束一致。

**引擎的公式文本一律不采纳。** 实测 IronCalc 会把 `=FOOBAR(1)` 改写成 `=foobar(1)`、把 `=INDIRECT("A1")` 改写成 `=@INDIRECT("A1")`。因此 `recalculate` 只读引擎的值，公式文本始终取工作簿自己的 `<f>`。引擎在这里只是计算器，不是规范化器。

### 冻结的函数白名单

`SUPPORTED_FUNCTIONS` 共 **28 个**，是 P0 spike 已验证 39 个的真子集：

`ABS`、`AND`、`AVERAGE`、`CONCAT`、`COUNT`、`COUNTA`、`COUNTIF`、`IF`、`IFERROR`、`INT`、`LEFT`、`LEN`、`LOWER`、`MAX`、`MID`、`MIN`、`MOD`、`NOT`、`OR`、`POWER`、`PRODUCT`、`RIGHT`、`ROUND`、`SQRT`、`SUM`、`SUMIF`、`TRIM`、`UPPER`。

未列入的 11 个候选（`ROUNDUP`、`ROUNDDOWN`、`SIGN`、`CONCATENATE`、`VLOOKUP`、`INDEX`、`MATCH`、`TEXT`、`VALUE`、`SUMIFS`、`AVERAGEIF`）一律按"未支持"处理。contract test `the_frozen_list_stays_inside_the_spike_verified_surface` 断言名单长度落在 20–30、每项都在已验证集合内、且有序去重，防止后续随手扩容。

### 三态缓存的载体

`tiangong-xlsx` 新增：

```rust
pub enum FormulaCache { Number(f64), Text(String), Boolean(bool), Error(String) }

impl EditableWorksheet {
    pub fn set_formula_with_cache(
        &mut self,
        address: CellAddress,
        text: &str,
        cache: Option<FormulaCache>,
    ) -> Result<(), XlsxError>
}
```

`None` 等价于原 `set_formula`（只写 `<f>`）。写入走既有 `patch.rs` 的 `render_cell_body`，因此 `t` 与 payload 完全复用已测过的渲染路径：`Number` 无 `t`、`Text` 用 `t="str"`、`Boolean` 用 `t="b"`、`Error` 用 `t="e"`。缓存在写入前经与普通单元格输入相同的校验（有限数、XML 1.0 可承载字符），拒绝时不留下半写单元格。

## Compatibility

- **MSRV 1.88 → 1.89**：`ironcalc_base 0.9.1` 无条件依赖 `statrs ^0.19.1`，而 `statrs 0.19.1` 声明 `rust-version = "1.89.0"`，0.19.0 不满足 `^0.19.1`，也没有更旧的可选 `ironcalc`。因此工作区 `rust-version` 与 CI `msrv` job 一并从 1.88 推到 1.89；本机 `cargo +1.89.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked` 通过。XML 依赖面已在 T2 中解决（要求 `quick-xml ^0.42`，工作区已是 0.42.0）。
- **许可**：见 [phase1-p0-decisions.md §2.3](phase1-p0-decisions.md)。`ryu 1.0.23` 是 `Apache-2.0 OR BSL-1.0` 双许可，走 Apache 分支；`deny.toml` 未改动。
- **既有行为不变**：`set_formula`、`fill`、`clear_formula` 的语义没有变化；`set_formula_with_cache` 是新增路径。`FormulaCache` 是新增导出，不破坏既有调用点。
- **解包错误语义**：ZIP 层或应用层仍按原有 `XlsxError` 报告；本 crate 只新增 `FormulaError::{Serialize,Load,Write}`。

## Tests

| 测试 | 覆盖 |
| --- | --- |
| `the_frozen_list_stays_inside_the_spike_verified_surface` | 白名单长度 20–30、全为已验证项、有序去重 |
| `every_frozen_function_is_evaluated_and_cached` | 28 个函数各一条公式，全部 `Calculated`/`Error`，`is_complete()` |
| `a_function_outside_the_list_is_reported_unsupported_not_as_an_error` | `VLOOKUP`、`_xlfn.XLOOKUP`、混合公式、字符串里的 `VLOOKUP(`、未定义名称、纯支持公式 |
| `an_unsupported_cell_keeps_its_formula_text_and_loses_its_cache` | 不支持单元格保留 `<f>`、清空陈旧 `<v>` |
| `errors_are_cached_as_errors_and_count_as_calculated` | `#DIV/0!`、`SQRT(-1)` 写 `t="e"` 且计入已计算 |
| `a_circular_reference_stays_uncalculated_instead_of_caching_circ` | 环引用 → `Circular`、不写 `#CIRC!`、保留 `<f>` 无缓存 |
| `values_are_recomputed_rather_than_copied_from_the_file` | 改 `A1` 后 `SUM` 从陈旧值变为 144 |
| `text_and_boolean_results_use_the_matching_cell_type` | `t="str"`、`t="b"`、`IF` 的文本结果 |
| `a_shared_formula_child_is_reported_unreadable` | 规则本地公式经保真另存后再跑一遍仍是 `Calculated` |

`tiangong-xlsx` 侧另有 `formula_with_an_engine_cache_writes_the_value_beside_the_text`（四种 `t` 的精确载荷）与 `a_cache_the_editor_rejects_leaves_no_half_written_cell`（NaN / 空错误串被拒且不留痕）。

## Benchmarks

n/a。本轮未测求值耗时与内存；`recalculate` 会重写整个包并让引擎再解析一次，成本随工作簿增大，P1 接 Shell 时必须在真实的 3 格式样本上量一次。

## Validation

```
cargo test --workspace --locked            354 passed; 0 failed
cargo clippy --workspace --all-targets --locked -- -D warnings    exit 0
cargo fmt --all -- --check                  exit 0
cargo deny check licenses bans              bans ok, licenses ok
cargo deny check advisories                 advisories ok
cargo +1.89.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked   exit 0
sh scripts/check-docs.sh                    29 files, 147 relative links, 0 broken
```

Windows 本地跑需要 `RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`。

## Known limitations

- **重算粒度是整本**：`recalculate` 重新导入整包并求值全表，没有依赖图增量重算。改一个单元格的代价与改一万个相同。P1 接 Shell 前需要至少做"只在保存时算一次"的批处理，而不是每次编辑都算。
- **不翻译结构编辑后的引用**：插入/删除行列不会调整公式里的引用（既有 `J` 报告的已声明边界），重算只是按新位置求值，不会修公式。
- **共享公式子单元格不重算**：它们没有自己的文本，被报为 `Unreadable`，缓存清空。
- **数组/复合结果不能缓存**：`CellType::Array`、`CompoundData` 报错放弃该格。
- **`#CIRC!` 与 Excel 行为不同**：本机留空缓存让读方重算，Excel 显示 0。发布说明必须写明。
- **WPS 交叉验证只覆盖一个样本**：见下方 "WPS 重开交叉验证" 节。单一 WPS 自产工作簿，未覆盖微软 Excel、未覆盖文本/布尔/错误三种缓存类型的实际显示。
- **引擎版本锁定**：`ironcalc 0.9.1` 的白名单行为与错误码按实测写死；升级引擎必须重跑 `every_frozen_function_is_evaluated_and_cached`。

## WPS 重开交叉验证（2026-12-02）

用真实的 WPS 自产样本 `wps-authored.xlsx`（10,509 B，SHA-256 `c601522aa0d93f33e324cee6e50ea12c0f3f141d967634632553f2efa29a57f1`）跑一次完整链路：改 `B2=7`、给 `D2` 写 `=B2+C2`、给 `D3` 写 `=VLOOKUP(1,B2:C4,2,FALSE)` → `recalculate` → 保真另存为 `wps-a3-recalculated.xlsx`（10,530 B）。

`recalculate` 报告 7 个公式单元格：6 个 `Calculated`、1 个 `Unsupported { function: "VLOOKUP" }`。

再用 `KET.Application`（WPS 表格，`Visible=$false`，只读打开）重开该文件：

| 单元格 | 公式 | WPS 显示 | 结论 |
| --- | --- | --- | --- |
| `C2` | `=B2*2` | `14` | 缓存与引擎一致（原缓存 240 已被替换） |
| `D2` | `=B2+C2` | `21` | 新增公式的缓存生效 |
| `B6` | `=SUM(B2:B4)` | `307` | 依赖已变、缓存随之更新（原 420） |
| `B7` | `=AVERAGE(B2:B4)` | `102.333333333333` | 同上（原 140） |
| `D3` | `=VLOOKUP(1,B2:C4,2,FALSE)` | COM `Value2` = `-2146826246`（即 `#NAME?`） | **未缓存，WPS 自行重算**，证明清空缓存后读取方会重算，不会沿用陈旧值 |
| `A9` / `B9` | 文本 | `一本工作簿` / `指定性内容` | CJK 文本未受影响 |

工作表数仍为 2。这一步同时验证了 `Unsupported` 分支的实际后果：白名单外的公式在 WPS 里由应用自己算出错误，而不是由我们写进一个可能过期的值。


- `Cargo.toml`：workspace `members` 增加 `crates/tiangong-formula`
- `Cargo.lock`：新增 `ironcalc`、`ironcalc_base` 及其依赖
- `crates/tiangong-formula/Cargo.toml`（新）
- `crates/tiangong-formula/src/lib.rs`（新）
- `crates/tiangong-formula/tests/formula.rs`（新）
- `crates/tiangong-xlsx/src/edit.rs`：新增 `FormulaCache`、`set_formula_with_cache`、`apply_formula_with_value`
- `crates/tiangong-xlsx/src/lib.rs`：导出 `FormulaCache`
- `crates/tiangong-xlsx/tests/xlsx_edit.rs`：新增 2 条缓存写回测试
