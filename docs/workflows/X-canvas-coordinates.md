# X — PPTX 画布坐标映射与命中测试（A4）

## Problem

桌面端要在 PPTX 上做任何交互，先要回答两个问题：形状画在哪里，指针下面是谁。两个问题走的是同一条三级映射，而且顺序错了不会报错，只会把每个形状悄悄放到错误的位置。P0 决策记录（`docs/workflows/phase1-p0-decisions.md` §2.4）因此把"先冻结 EMU → 逻辑像素 → 屏幕像素映射并有固定样例测试"作为承诺画布编辑的前置条件。

本轮之前工作区没有任何坐标代码：`tiangong-pptx` 解析出 `Emu`、`Point`、`Size`、`Transform`，但没有人把它换算成点，也没有人做命中测试；更关键的是**组合形状的子坐标空间没有解析**，`p:grpSp` 分支只建了 children，丢掉 `a:chOff`/`a:chExt`。

## Approach

新增 `crates/tiangong-canvas`，把映射拆成三步，并在文档里写清每一步属于谁。

1. **文件空间 → 幻灯片空间。** 形状的 `a:off`/`a:ext` 是**父容器**坐标系里的 EMU。顶层形状的父容器就是幻灯片；组合内的形状，父容器是组的子坐标空间（`a:chOff`/`a:chExt`），DrawingML 把它通过**缩放**（不是平移）映射到组自己的 `a:off`/`a:ext`。缺 `a:xfrm` 是合法的（版式占位符继承几何），此时位置未知，crate 报 `Placement::Inherited` 而不是编造 0。
2. **幻灯片空间 → 逻辑空间。** 幻灯片由 `p:sldSz` 定尺，画布按某个缩放显示。逻辑空间 = 幻灯片除以缩放系数，单位是点（1 点 = 12700 EMU），这样调用方可以独立于缩放级别做滚动布局。
3. **逻辑空间 → 屏幕空间。** 视口原点与设备像素比属于窗口，不属于文件，所以 crate 止于逻辑空间，用 `Viewport` 声明契约而不是猜设备。

命中测试走同一条映射的逆向，并且刻意不做聪明事：几何未知的形状永不命中，组只能经由子形状命中——组的自身范围本来就是子形状的包围盒，点中空隙不等于点中组。

### 组合坐标空间

`crates/tiangong-pptx/src/shape.rs` 的 `grpSp` 分支现在读 `p:grpSpPr`，并且**先查 `a:xfrm` 内部**再查直接子元素：DrawingML 把 `a:chOff`/`a:chExt` 放在组的 `a:xfrm` 里，与 `a:off`/`a:ext` 并列，直接子元素查找会全部落空（这正是本轮第一个测试失败的原因）。少数生成器会把它们提到外面，所以保留了直接子元素的回退。

`GroupShape` 新增 `child_offset()`、`child_extent()`、`child_to_parent(point)`、`child_to_parent_scale()`：

```
parent = group_offset + (child - child_offset) * scale
scale  = group_extent / child_extent     // 任一维为 0 时返回 None
```

缩放为 0 或缺少任一侧的 `chOff`/`chExt` 时返回 `None`，调用方得到 `Placement::Inherited`，而不是一个除零后的坐标。

### 公共接口

| 类型 | 作用 |
| --- | --- |
| `SlidePoint` | 幻灯片坐标系里的点，EMU |
| `LogicalPoint` / `LogicalRect` | 缩放后的逻辑坐标系，点 |
| `SlideRect` | 幻灯片坐标系里的轴对齐矩形，右/下边排他 |
| `Placement` | `Known(SlideRect)` 或 `Inherited` |
| `PlacedShape` | 形状 id 路径、类型、放置、旋转（1/60000 度，原样上报不施加） |
| `SlideGeometry` | 一张幻灯片全部形状的解析结果，含 `hit_test` |
| `Viewport` | 缩放系数，`to_logical` / `to_slide` / `logical_size` |
| `ViewportError` | 缩放为 0、负数、NaN、无穷时拒绝 |

形状路径是组 id → 子 id 的链条，最外层在前，因此两个不同组里同 id 的形状仍可分辨。

## Compatibility

- 不新增依赖（`tiangong-canvas` 只依赖工作区内的 `tiangong-pptx`；测试用 `zip` 与 `tempfile`）。
- `tiangong-pptx` 的公开 API 只增不改：`GroupShape` 多了四个访问器；`set_child_space` 是 crate 内使用。
- 命中测试是**轴对齐**的：旋转只上报不施加。这条限制写进了 crate 文档与测试名（`a_rotation_is_reported_verbatim_and_not_applied`），Alpha 发布说明需要照抄。
- 缺少 `p:sldSz` 时回落到 OOXML 默认 10 × 7.5 英寸（9144000 × 6858000 EMU），与 PowerPoint 的行为一致。

## Tests

`crates/tiangong-canvas/tests/canvas.rs`，16 条，全部**手算期望值**：1 点 = 12700 EMU，16:9 幻灯片 12192000 × 6858000 EMU = 960 × 540 点。

| 测试 | 验证 |
| --- | --- |
| `a_declared_transform_maps_from_emu_to_points_at_unit_scale` | 1219200/685800 EMU → 96/54 点；2438400/1371600 EMU → 192/108 点 |
| `the_slide_size_converts_to_the_expected_point_extent` | 12192000 × 6858000 → 960 × 540 点 |
| `zooming_out_halves_the_logical_extent` | 缩放 2.0 时同一矩形逻辑尺寸减半 |
| `a_point_survives_the_round_trip_through_logical_space` | 缩放 1.5 下 `to_slide(to_logical(p)) == p` |
| `a_nonsense_scale_is_refused_rather_than_producing_a_mirrored_canvas` | 0 / −1 / NaN / ∞ 全部拒绝 |
| `a_grouped_child_is_scaled_into_the_group_and_then_translated` | 组 100,100,2000×1000、子空间 1000×500（缩放 2），子 (250,125) → (600,350)，尺寸 100×50 → 200×100 |
| `a_group_without_a_child_space_cannot_place_its_children` | 缺 `chOff`/`chExt` → `Placement::Inherited` |
| `the_topmost_shape_wins_where_two_shapes_overlap` | 重叠区返回更晚的形状；非重叠区各返回自己 |
| `an_empty_point_misses_everything` | 空白处 `None` |
| `the_right_and_bottom_edges_are_exclusive` | 共享边界的点只属于右侧形状 |
| `an_inherited_placeholder_never_hits` | 无 transform 的占位符不吞点击 |
| `a_grouped_shape_is_hit_through_its_resolved_geometry` | 组内子形状按缩放后的几何命中，路径 `["3","2"]` |
| `a_rotation_is_reported_verbatim_and_not_applied` | 2700000（45°）原样上报，命中仍按未旋转矩形 |
| `a_presentation_without_a_slide_size_falls_back_to_the_office_default` | 回落 9144000 × 6858000 |
| `the_emu_per_point_constant_matches_drawingml` | 12700；12192000/12700 = 960、6858000/12700 = 540 |
| `a_slide_keeps_its_index_and_shape_paths_are_addressable` | `index()`、`shape(&["4"])` 命中、未知路径返回 `None` |

## Benchmarks

n/a。坐标换算与命中测试是 O(形状数) 的纯算术；没有测量需求，也没有引入数据结构层面的复杂度。

## Validation

```
cargo test --workspace --locked            -> 370 passed, 0 failed（基线 354 + 16）
cargo clippy --workspace --all-targets --locked -- -D warnings -> exit 0
cargo fmt --all -- --check                 -> exit 0
cargo +1.89.0-x86_64-pc-windows-gnu check --workspace --all-targets --locked -> exit 0
sh scripts/check-docs.sh                   -> 31 files, 157 relative links, 0 broken
```

测试通过数与 Clippy 结果由本轮实际重跑确认；MSRV 与链接检查在同一次会话内执行。

## Known limitations

- **旋转不参与命中测试。** `rotation()` 原样上报，矩形保持轴对齐。旋转形状的命中会出现边角误判，必须在画布真正绘制前解决，或明确标注为只读。
- **占位符几何不解析。** 需要读版式（`p:sp` 的 `p:ph` → `p:layout`）才能知道位置。本轮把它标为 `Inherited`，即"知道不知道"，不是"知道在哪"。
- **不做 z-order 之外的裁剪。** 幻灯片外的形状仍然可命中，因为文件里它就是存在的；视口裁剪是渲染层的事。
- **组合嵌套只支持一层路径展开。** `place` 递归 children，但 `group_path` 只记录最近一层组 id。多层嵌套组的路径会丢失外层 id——本轮样本没有多层组，但这是真实缺口。

## Affected files

- `crates/tiangong-canvas/Cargo.toml`（新增）
- `crates/tiangong-canvas/src/lib.rs`（新增，约 500 行）
- `crates/tiangong-canvas/tests/canvas.rs`（新增）
- `Cargo.toml`（workspace members 增加 `crates/tiangong-canvas`）
- `crates/tiangong-pptx/src/shape.rs`（解析 `a:chOff`/`a:chExt`，新增 `child_space_element`）
- `crates/tiangong-pptx/src/model.rs`（`GroupShape` 新增子空间字段与四个访问器）
- `docs/README.md`、`docs/workflows/phase1-p0-decisions.md`（状态同步）
