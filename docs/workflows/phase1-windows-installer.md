# Phase 1 Windows 安装包（A6）

- Status: partial —— GUI 安装脚本、图标与构建包装已落地；本机完成编译与静默安装/卸载闭环，干净 VM 与 GUI 产物仍未验
- Branch: `phase1-p0-offline`
- Baseline: `9d734d8`
- Scope: `scripts/installer/tiangong-office.iss`、`scripts/installer/build-gui-installer.ps1`、`scripts/installer/build-gui-installer.bat`、`scripts/installer/make-icon.py`、`scripts/installer/tiangong-office.ico`。不改工作区 crate 与 CI。

## Problem

A6 此前只有 `scripts/installer/tiangong-cli.iss`：一个把 CLI 放进 `Program Files` 的最小脚本，用来证明 Inno Setup 能在本机产出安装包。它不满足桌面产品的要求：没有版本信息资源、没有产品图标、没有日志/崩溃目录约定、没有升级路径说明，而且 CLI 是控制台程序，`[Run]` 直接启动也没有意义。

桌面应用还没有 crate，但安装脚本可以先定下来——它需要的全部输入只是"一个准备好的分发目录"。先把契约固定，等 GUI 二进制出现时只需要构建、不改脚本。

## Approach

### 脚本只打包，不构建

`tiangong-office.iss` 从 `SourceDir` 递归复制整个分发目录：

```
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
```

理由：Rust GUI 产物可能带运行时 DLL，甚至带资源目录。只复制一个 `exe` 会在有依赖的构建上产出打不开的安装包。目录为空或缺少主程序时，ISCC 直接失败而不是产出一个空壳。

四个 ISPP 变量都可从命令行覆盖，默认值指向 `target\release` 与 `tiangong-office.exe`：`AppVersion`、`VersionQuad`、`SourceDir`、`AppExe`。

### 安装形态

| 决策 | 取值 | 理由 |
| --- | --- | --- |
| 安装范围 | `PrivilegesRequired=lowest`，`{autopf}` 解析到用户目录 | alpha 只写用户配置，不需要 UAC；也便于在无管理员权限的 VM 上跑安装/卸载 |
| 升级 | 固定 `AppId`，`UsePreviousAppDir` 默认开启 | 新版本覆盖安装保留目录与卸载信息 |
| 版本信息 | `VersionInfoVersion={#VersionQuad}` 等四项 | 资源管理器与"应用和功能"都能看到版本，而不是只有安装目录名 |
| 图标 | `SetupIconFile=tiangong-office.ico`，`UninstallDisplayIcon` 指向主程序 | 安装包、快捷方式、卸载项三处一致 |
| 最低系统 | `MinVersion=10.0.22000` | 发布声明只覆盖 Windows 11 x64；若将来支持 Win10 需下调此值 |
| 许可证 | `LicenseFile=..\..\LICENSE` | 安装向导显示 AGPL-3.0 全文 |
| 日志目录 | `[Dirs]` 创建 `{userappdata}\Tiangong Office\logs` | 与应用约定崩溃/日志落点；卸载不删除 |
| 文件关联 | 不注册 | 把用户的 `.docx` 默认程序改成一个 0.1.0 alpha 不应是安装默认行为 |
| 关闭检测 | 不设 `CloseApplications` | 应用还没有 `AppMutex`；设了也检测不到，等桌面 crate 落地时两边一起接 |

### 图标是程序生成的

`make-icon.py` 用标准库画 16/32/48/64/256 五个尺寸（4× 超采样后盒式滤波），存成 ICO 容器里的 PNG 条目。仓库因此不带第三方美术资源，改配色只需改四个常量后重跑脚本。

### 构建包装

`build-gui-installer.ps1`：

1. 未给 `-Version` 时从根 `Cargo.toml` 的 `[workspace.package] version` 读取，避免安装包版本与 crate 版本漂移；
2. 检查载荷目录里存在主程序，缺了就报出"先 `cargo build --release`"并停止；
3. 在 `%LOCALAPPDATA%\Programs\Inno Setup 6`、`Program Files (x86)`、`Program Files` 三处找 `ISCC.exe`，找不到就提示安装地址；
4. 调 ISCC，非零退出码直接失败；
5. 校验产物存在并打印路径与字节数。

`build-gui-installer.bat` 是双击入口：调用上面的 ps1，失败时打印退出码并 `pause`，不会闪退。

## Compatibility

- 不改任何 crate 源码、测试或公开 API；工作区测试数量不变。
- 新增一个 4,085 B 的图标资产与四个脚本；`scripts/installer/dist/` 已在 `.gitignore` 中，编译产物不进入版本控制。
- 与 `tiangong-cli.iss` 并存、互不覆盖：两者 `AppId`、`OutputBaseFilename`、安装目录都不同，可以同时安装。
- 安装包内嵌 `LICENSE`（AGPL-3.0-only），与仓库许可一致。

## Tests

本机 Inno Setup 6（`ISCC.exe`，版本随安装目录 6.x）编译与安装闭环：

| 步骤 | 命令 | 结果 |
| --- | --- | --- |
| 编译 | `build-gui-installer.ps1 -PayloadDir .\target\installer-payload` | `Successful compile (13.406 sec)`，产出 `dist/tiangong-office-0.1.0-setup.exe`（10,246,458 B） |
| 版本资源 | 读取产物 `VersionInfo` | `FileVersion 0.1.0.0`、`ProductName Tiangong Office`、`CompanyName hoshimiyatenka` |
| 静默安装 | `tiangong-office-0.1.0-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART` | exit 0；`%LOCALAPPDATA%\Programs\Tiangong Office` 出现主程序与 `unins000.exe`，开始菜单出现快捷方式 |
| 静默卸载 | `unins000.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART` | exit 0；安装目录、开始菜单快捷方式、`HKCU\...\Uninstall` 条目均消失 |

两点必须和结果一起读：

- **载荷不是 GUI。** 验证时用 `target\debug\tiangong.exe`（CLI）复制成 `tiangong-office.exe` 作为载荷，只证明"打包、安装、卸载"这条链路，不证明桌面应用能启动。安装后的程序没有运行，"启动"一项未验。
- **不是干净 VM。** 安装/卸载在本机用户配置下完成，没有覆盖"全新 Windows 11、无 VC 运行时、无残留注册表"的场景。

## Benchmarks

| 指标 | 数值 | 条件 |
| --- | --- | --- |
| ISCC 编译耗时 | 13.406 s | 60,601,344 B 载荷，`lzma2/max` + `SolidCompression`，本机 SSD |
| 安装包大小 | 10,246,458 B | 同上；压缩比约 5.9:1 |

载荷是 debug 版 CLI，真实 GUI release 载荷会更小，这两个数字不能当成发布包体积预估。

## Validation

```
powershell -File scripts\installer\build-gui-installer.ps1 -PayloadDir .\target\installer-payload
  -> Successful compile (13.406 sec); installer 10,246,458 B
<installer> /VERYSILENT /SUPPRESSMSGBOXES /NORESTART      -> exit 0
unins000.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART     -> exit 0; directory, shortcut and uninstall entry gone
cargo test --workspace --locked                           -> 436 passed, 0 failed
```

## Known limitations

- **没有 GUI 二进制。** 桌面 crate 尚不存在，脚本默认的 `target\release\tiangong-office.exe` 现在构不出来；只有传入 `-PayloadDir` 才可用。
- **没有干净 VM 验收。** 安装/卸载在本机完成，未验证无残留、无运行时依赖、无 UAC 提示的全新环境。
- **未签名。** 没有代码签名证书，首次运行会触发 SmartScreen；发布说明必须写明。
- **没有升级/回滚实测。** 固定 `AppId` 的设计支持覆盖安装，但没有安装 0.1.0 → 0.1.1 → 回退 0.1.0 的记录。
- **没有 CI 产物。** 发布 workflow 未添加：现在没有 GUI 产物，加了也只能产出空包或失败。等桌面 crate 能构建后再接 `ISCC` 与 artifact 上传。
- **`[UninstallDelete]` 递归删除 `{app}`。** 如果用户把文档存进安装目录，卸载会一并删除；日志目录在 `{userappdata}` 下不受影响。
- **图标是程序化占位。** 五个尺寸都可用，但没有经过设计评审，替换时只需替换 `.ico` 并重跑构建。
- **只覆盖 x64 与 Windows 11。** ARM64 与 Windows 10 会被 `ArchitecturesAllowed`/`MinVersion` 拒绝。

## Affected files

- `scripts/installer/tiangong-office.iss`（新增）
- `scripts/installer/build-gui-installer.ps1`（新增）
- `scripts/installer/build-gui-installer.bat`（新增）
- `scripts/installer/make-icon.py`（新增）
- `scripts/installer/tiangong-office.ico`（新增，4,085 B）
- `docs/README.md`（状态同步）
