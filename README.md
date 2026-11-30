# 天工 Office

天工 Office 是一个使用 Rust 开发的开源桌面办公套件，面向文字处理、电子表格和演示文稿。首发目标平台是 Windows 11 x64。项目优先实现离线编辑，关注低内存占用、流畅交互以及与 WPS Office、Microsoft Office 的文件互通。

## 项目状态

项目处于早期开发阶段。下表列出三类文件的首批目标；当前已实现的能力见下一节。

| 顺序 | 文件格式 | 首批功能 |
| --- | --- | --- |
| 1 | DOCX | 打开、分页、中文输入、选区、撤销重做、保真另存（保留样式、图片和表格），并在 WPS 文字和 Microsoft Word 中重新打开 |
| 2 | XLSX | 浏览大表格、编辑单元格、复制粘贴、常用公式和保存 |
| 3 | PPTX | 浏览幻灯片、编辑文本和图片、拖动对象并保存 |

## 当前能力

首个可运行批次是无界面的文档核心，已提供：

- **DOCX**：文本导入、字素簇编辑与撤销重做、新建最小包导出、保真另存；可编辑范围为第 1–10 项（正文、字符/段落样式、超链接、书签、列表、表格文本、页眉页脚、脚注尾注、批注），修订与字段/目录刻意只读。
- **XLSX / PPTX**：只读导入，保留原始包但不写回。
- **文件会话**：格式识别、修改/保存状态、按格式保存策略、最近文件与自动保存接口。
- **命令行**：`tiangong` 提供 `inspect`、`verify`、`hash`、`export`、`replace`、`benchmark`、`validate`、`import`。

桌面界面尚未开始；真实 Word/WPS 重开没有可复现的自动化验收（本机 Office COM 自动化不可用），待外部机器。

## 文档

- [文档索引与工作流状态](docs/README.md)
- [架构：文档模型](docs/architecture/document-model.md)、[DOCX 可编辑范围](docs/architecture/docx-editable-scope.md)、[兼容性矩阵](docs/architecture/compatibility-matrix.md)
- [贡献与提交规范](CONTRIBUTING.md)

## 技术方向

- **桌面界面**采用 Rust 和 GPUI，为文字、表格和演示提供共享的工具栏、快捷键和主题。编辑区按视口绘制，从原型阶段验证中文输入法和高 DPI。
- **本地编辑**使用 Rust 实现三类文档模型，共享编辑事务、撤销重做、文件保存和崩溃恢复。设置及恢复数据先用本地文件保存。
- **格式兼容**按 OOXML 规范实现三种文件的读取和写回。测试覆盖用 WPS Office 和 Microsoft Office 生成的样本，以及编辑后在两套应用中的重新打开。
- **性能验收**在固定硬件和样本上用 Release 构建记录冷启动、私有工作集、输入延迟和滚动帧时间。解析、解码、排版和公式重算采用分批、按需或增量处理。

数据库、云同步和在线协作留待联网上线阶段选型。

## 获取源码

```sh
git clone https://github.com/hoshimiyatenka/iangongWorkingOffice.git
cd iangongWorkingOffice
```

## 参与贡献

提交改动前请阅读[贡献与提交规范](CONTRIBUTING.md)。报告问题时请附上受影响的版本、复现步骤、预期结果和实际结果。格式兼容问题可附一份允许公开分发的最小样本。

## 开源许可证与原始署名

天工 Office 的原创材料以 [GNU Affero General Public License 第 3 版](LICENSE) 发布，仅适用第 3 版，另附[第 7(b) 节署名条款](LICENSE-ATTRIBUTION.md)。单独标注许可的第三方材料依其附带许可使用。

- **原作者** [hoshimiyatenka](https://github.com/hoshimiyatenka)
- **原始项目** [hoshimiyatenka/iangongWorkingOffice](https://github.com/hoshimiyatenka/iangongWorkingOffice)

分发许可证覆盖的作品时，按 AGPL 第 4 至 6 节向接收者提供对应源代码或符合条款的获取方式。通过网络向用户提供修改版时，按第 13 节在该版本中显著提供免费获取对应源代码的入口。商业分发或运营受覆盖的修改版时，按[署名条款](LICENSE-ATTRIBUTION.md)显著保留原作者和原始仓库地址。
