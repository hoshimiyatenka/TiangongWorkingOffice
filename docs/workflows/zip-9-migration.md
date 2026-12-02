# ZIP 9.0.5 迁移

- Status: 本地代码迁移与回归测试通过；远端 MSRV、依赖公告和 Linux runner 验收待确认。
- Branch: `phase1-p0-offline`
- Baseline: `4ca2ffa`（P0 文档提交；ZIP 迁移随后实施）
- Scope: 将工作区 `zip` 从 2.6.1 升至 9.0.5，并将声明 MSRV 从 1.85 升至 1.88；不改变 OOXML 公共编辑能力或格式范围。

## Problem

当前锁定的 `zip 2.6.1` 有 6 条此前由 CI 报告的 RustSec 公告。修复版本 `zip 9.0.5` 要求 Rust 1.88，并将 ZIP 文件名读取 API 改为 fallible；工作区需同步升级、适配所有读写点，并在 DOCX/XLSX/PPTX 安全与保真测试中验证。

## Approach

- 五个 crate 的 `zip` 声明统一锁定 `9.0.5`，保持 `default-features = false` 与仅启用 `deflate`；Cargo lock 通过 `cargo update --offline -p zip --precise 9.0.5` 更新。
- 根 `Cargo.toml` 与 CI MSRV job/cache key 同步设为 Rust `1.88`。CI advisory job仍为非阻塞，直到新锁文件在联网 runner 上完成一次最新 RustSec 数据库扫描。
- `ZipFile::name()` 和 `ZipArchive::file_names()` 现在返回 `Result<Cow<str>, ZipError>`。生产路径把无效名称转成原有 `InvalidZip`，或在 CLI 部件列表中给出明确诊断；不新增公开错误类型。
- ZIP 注释写入方法现在返回 `Result`。DOCX/XLSX/PPTX 保存路径传播失败，测试构造器对有效样例显式 `unwrap()`。
- ZIP 9 对实际解压长度超过中央目录声明长度的条目会先拒绝，错误可能来自 ZIP 层而非应用层预算。三格式安全测试接受这两种明确拒绝原因，不依赖具体错误变体/文案作为安全边界。
- 锁文件移除 `adler2`、`arbitrary`、`crossbeam-utils`、`derive_arbitrary`、`miniz_oxide`，加入 `cfg_aliases`、`nix`、`typed-path`、`zlib-rs`。`cargo metadata --offline --format-version 1 --all-features` 确认新增许可为 MIT、MIT OR Apache-2.0、Zlib；均已由 `deny.toml` allowlist 覆盖。移除已不再出现的 `0BSD` allow 项。

## Compatibility

| 维度 | 变化 |
| --- | --- |
| 依赖 | `zip 2.6.1` → `9.0.5`；仅启用 `deflate` |
| MSRV | `1.85` → `1.88`，属于工作区公开构建前提变化 |
| 公共 Rust 类型/API | 不变；错误继续映射至现有格式 crate 错误类型 |
| 错误细节 | 畸形 ZIP 的具体拒绝层/错误文本可能改变；导入仍拒绝，不放宽包预算 |
| 文件格式与写回 | DOCX/XLSX/PPTX 结构不变；测试覆盖原始部件、顺序、压缩方式和 ZIP 注释保留 |
| 压缩后端 | DEFLATE 依赖图切换到 `zlib-rs`；压缩字节可能不同，解压后 OOXML 内容与既有回归行为一致 |

## Tests

- `cargo fmt --all -- --check`：通过。
- `cargo check --offline --locked --workspace --all-targets`（Windows GNU，本地 MinGW 垫片 `RUSTFLAGS='-C link-arg=-LD:/001_TiangongWorkingOffice/target/mingw-shim'`）：通过。
- `cargo test --offline --workspace`（同一垫片）：343 passed、0 failed、0 ignored；含 DOCX/XLSX/PPTX 畸形容器与保真回归。
- `cargo metadata --offline --format-version 1 --all-features`：完成；核验新增传递依赖许可证。
- `cargo clippy --offline --workspace --all-targets -- -D warnings`：通过（Rust/Clippy 1.99.0）；为兼容当前 Clippy 检查，按建议合并了 23 处现有嵌套条件。
- `RUSTDOCFLAGS='-D warnings' cargo doc --offline --workspace --no-deps`：通过。
- `cargo build --offline --workspace --release`：通过。
- `cargo bench --offline --workspace --no-run`：通过，所有 benchmark target 编译完成（未运行基准）。
- `sh scripts/check-docs.sh`（PortableGit Bash）：26 files、124 relative links、0 broken。
- Rust 1.88 本机未安装；远端 CI 首次运行尚未发生。RustSec 数据库未在线刷新，advisory 结果待远端确认。

## Benchmarks

n/a — 这是依赖/兼容性迁移，不改变应用算法；本次未运行性能基准。

## Known limitations

- 本机无 Rust 1.88 工具链，MSRV 只能由 CI/其他已安装 1.88 的环境验证。
- 本机 crates.io TLS 握手失败，RustSec 数据库与在线 cargo-deny 结果未刷新；不得据本地缓存宣称最新公告扫描已清零。
- 没有真实 Word/Excel/PowerPoint 往返样本可用于验证压缩端差异；现有通过结果为本地合成包测试。
- 迁移不解决 GUI、DOCX 段落结构保真写回、XLSX 公式重算、PPTX 渲染等产品范围问题。

## Affected files

- 根依赖/CI：`Cargo.toml`、`Cargo.lock`、`.github/workflows/ci.yml`、`deny.toml`。
- crate manifests：`crates/tiangong-cli/Cargo.toml`、`crates/tiangong-docx/Cargo.toml`、`crates/tiangong-pptx/Cargo.toml`、`crates/tiangong-session/Cargo.toml`、`crates/tiangong-xlsx/Cargo.toml`。
- 生产适配：`crates/tiangong-cli/src/commands/hash.rs`、`crates/tiangong-docx/src/docx.rs`、`crates/tiangong-pptx/src/editor.rs`、`crates/tiangong-pptx/src/import.rs`、`crates/tiangong-pptx/src/package.rs`、`crates/tiangong-xlsx/src/edit.rs`、`crates/tiangong-xlsx/src/import.rs`、`crates/tiangong-xlsx/src/package.rs`、`crates/tiangong-xlsx/src/save.rs`。
- Rust lint cleanup: `crates/tiangong-docx/src/editor.rs`, `crates/tiangong-docx/src/fidelity.rs`, `crates/tiangong-pptx/src/shape.rs`, `crates/tiangong-xlsx/src/index.rs`, `crates/tiangong-xlsx/src/patch.rs`（按 Clippy 合并嵌套条件，不改变分支逻辑）。
- 测试/示例：`crates/tiangong-docx/examples/fidelity_acceptance.rs`、`crates/tiangong-docx/tests/docx.rs`、`crates/tiangong-docx/tests/fidelity.rs`、`crates/tiangong-docx/tests/office_samples.rs`、`crates/tiangong-docx/tests/package_fidelity.rs`、`crates/tiangong-docx/tests/security.rs`、`crates/tiangong-pptx/tests/pptx_edit.rs`、`crates/tiangong-pptx/tests/security.rs`、`crates/tiangong-xlsx/tests/security.rs`、`crates/tiangong-xlsx/tests/xlsx_edit.rs`。
- 文档：`docs/README.md`、`docs/architecture/compatibility-matrix.md`、`docs/workflows/dependency-upgrade-assessment.md`、`docs/workflows/phase1-desktop-release-plan.md`、本文档。
