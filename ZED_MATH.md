# Zed Math · Windows x64

1.35.0 的独立试用、插件安装、MATLAB 操作与回退步骤见 [本机插件指南](ZED_MATH_PLUGINS.md)。

这是基于 Zed 的独立 Windows 构建。用开始菜单中的 **Zed Math** 打开 Markdown 文件，按 `Ctrl+Shift+V` 打开预览。想在编辑时对照预览，先按 `Ctrl+K`，松开后再按 `V`。自定义快捷键时可在命令面板中查找 `markdown: open preview`。

## 试用公式

将下列内容复制到 Markdown 文件。两种行内写法在正文中显示，另外三种写法单独成行。

````markdown
已知 $x^2$ 非负。另一种写法是 \(x^2\)。

$$x^2$$

\[x^2\]

```math
x^2
```
````

下面的例子展示中文、分段函数、矩阵和编号。

```markdown
$$
f(t)=
\begin{cases}
t^2 & \text{当 } t \ge 0,\\
-t & \text{其他情况。}
\end{cases}
\tag{1}
$$

$$
\begin{aligned}
A &= \begin{bmatrix}1 & 2\\3 & 4\end{bmatrix}\\
\det A &= -2
\end{aligned}
$$
```

- 公式由随程序编译的 RaTeX 0.1.16 排版，使用内置的 KaTeX 字体与 Noto Sans SC。公式预览首次运行即可离线使用。字体来源与许可见 [OFL.txt](./crates/markdown/fonts/OFL.txt)。
- 单个美元符号后需要紧跟非空白字符才能开启公式。结束符前需要非空白字符，后面不能紧跟数字。价格范围如 `$5–$10` 保持为文字，字面量美元符可写成 `\$`。普通代码与行内代码保持原样。
- 独立公式过宽时拖动下方滚动条，或用触控板水平滚动。顶层 `\tag{…}` 对齐右侧，横滚时位置固定。纵向滚轮继续滚动文档。
- 公式无法排版时保留原文。悬停可查看原因，修改后会重新渲染。支持的命令以 RaTeX 为准。过度嵌套、超大输入和缺失字形也会触发回退。

## 从预览导出 PDF

打开本地 Markdown 的预览，点击预览右上角的 **PDF** 按钮。也可以在正文上右键选择 **Export to PDF**，或聚焦预览后按 `Ctrl+Shift+P`，搜索 `PDF` 并执行 `markdown: export to PDF`（动作名为 `markdown::ExportToPDF`）。三个入口都会导出整篇文档，选区不会限制导出范围。

**已有的同名 PDF 会直接覆盖。** 例如，`实验.第二版.md` 会在同一目录生成 `实验.第二版.pdf`。若要保留旧版，请事先给它改名。导出成功后由系统默认 PDF 阅读器打开。

- 有修改时会先保存源文档，包含编辑器设置的保存时格式化。新文档只需选择一次 Markdown 保存路径，建议使用 `.md` 扩展名。取消保存即停止导出。
- 找不到 Chrome 时会使用 Edge。浏览器在后台使用临时配置，不需要 Node.js、Puppeteer 或另装 TeX。浏览器未安装、打印失败或目标文件被锁定时保留原 PDF。遇到占用提示，请关闭阅读器中的该文件后重试。若只有阅读器打开失败，可按提示路径找到新文件。
- 默认使用 A4 纵向，四边各 10 mm，白底深色文字。代码按固定浅色配色高亮，未识别的语言保留原代码。公式使用矢量字形，过宽的独立公式等比缩小主体，右侧编号保持正常字号。
- 图片相对路径从保存后的文档目录解析。支持常见本地图片及内嵌的 `data:image/`。不执行文档脚本，不下载远程资源。缺失、损坏、不支持或超过 64 MiB 的本地图片显示占位和替代文字，原图注保留，完成时按缺图位置汇总提示一次。

在文档开头添加下面的样式可以单独设置打印边距和字号。没有设置的属性沿用默认值。

```html
<style>
@page { margin: 27mm 25mm }
@media print {
  body { font-size: 16pt }
  table, .caption { font-size: 12pt }
}
</style>
```

## 在 Windows 中打开文件和文件夹

安装后，右键单个文件、文件夹或文件夹内的空白处，选择 **使用 Zed Math 打开**（英文菜单为 **Open with Zed Math**）。在 Windows 11 上先选择 **显示更多选项**，或按 `Shift+F10`。这条命令也适用于没有扩展名的文件。

要让双击文件时默认启动 Zed Math，在安装完成页勾选 **打开 Windows“默认应用”设置，选择用 Zed Math 打开的文件类型**。也可以稍后打开 **设置 → 应用 → 默认应用**，搜索 **Zed Math**。选中 `.md`、`.txt`、`.tex`、`.py` 等想迁移的类型，逐个将默认应用设为 **Zed Math**。另一种方法是右键文件，选择 **打开方式 → 选择其他应用 → Zed Math → 始终**。

安装器只为当前用户登记候选应用，不会替你修改默认打开方式。注意区分官方 **Zed** 和 **Zed Math**。如果列表里找不到 Zed Math，可浏览到本版安装目录，选择 `ZedMath.exe`。保留 PDF 阅读器作为 `.pdf` 的默认应用，以便在导出后自动查看文件。

## 与正式版并存

| 项目 | 默认位置 |
| --- | --- |
| 程序 | `%LOCALAPPDATA%\Programs\Zed Math\ZedMath.exe` |
| 设置和快捷键 | `%APPDATA%\Zed Math` |
| 数据库、扩展、缓存和日志 | `%LOCALAPPDATA%\Zed Math` |

第一次打开工作区时，若检测到正式版配置，可选择 **Import** 或 **Skip**。导入只复制 `settings.json` 和 `keymap.json`，保留注释和已有文件。文件缺失时跳过，失败可以重试。之后两边的修改各自保存。使用 `--user-data-dir X` 时，配置在 `X\config`，导入来源也隔离到 `X\Zed`。

更新时退出 Zed Math，再运行新版安装器，使用原 Zed Math 安装目录。1.34.2 起图形程序改名为 `ZedMath.exe`。从 1.34.0 或 1.34.1 直接升级时，安装器会在新版安装成功后清理已知旧版本的主程序。自行创建的快捷方式需要改指向新文件。命令行仍使用安装目录中的 `bin\zed.exe`。原有 PATH、`zed://` 协议和官方 Zed 的菜单保持不变。

如需卸载或回退，先把已迁移的文件类型切换到其他应用，退出 Zed Math 并备份上表中的配置和数据。卸载当前版本以清理文件关联候选项和右键命令，个人配置和数据会保留。需要回退时再安装 1.34.1，仍可预览公式和导出 PDF。旧版的图形程序名为 `Zed.exe`。

## 从 fork 构建

在干净的检出目录中使用仓库指定的 Rust 工具链和 [Windows 开发环境](./docs/src/development/windows.md)。需要 MSVC x64、Spectre 库、Windows SDK（含 `fxc.exe`）、CMake、PowerShell 7.4 或更高版本和 Inno Setup 6。构建机可联网下载依赖。下面的命令在具备开发环境的 PowerShell 中运行。

```powershell
cargo test --locked -p cli --bin cli
cargo test --locked -p markdown
cargo test --locked -p markdown_preview
cargo test --locked -p settings zed_import
cargo test --locked -p paths windows_profile
cargo fmt --all -- --check
pwsh -File ./script/bundle-windows.ps1 -Architecture x86_64
```

打包脚本仅接受 `dev` 渠道和 x64，会校验 ConPTY 包摘要、生成许可清单，并在 Cargo 目标目录写入安装器和配套的 `.exe.json`。后者记录 Git 提交、各程序的 SHA-256 和安装器的实际签名状态。

静态检查在 Bash 中运行 `./script/clippy -p cli -p paths -p markdown -p markdown_preview -p language -p workspace -p zed --locked`。回归打印时可用上面的公式和打印样式，确认独立公式的右侧编号、中文与矩阵在 PDF 中完整，再锁定目标 PDF 验证失败时旧文件保持原样。

检查 Windows 集成时，使用带中文和空格的路径。在编辑器退出及已启动两种状态下分别验证双击文件、右键打开文件夹、从空白处打开当前目录。在同一个目录中分别打开 `测量%20结果.md` 和 `测量 结果.md`，确认它们是两个不同的文件。确认 `bin\zed.exe --version` 指向同一安装目录中的 `ZedMath.exe`。在默认应用中仅修改测试用的类型，确认其他类型及官方 Zed 的注册项不受影响。

验证批量打开时，为每轮测试使用全新的临时数据目录。并发启动多个 `ZedMath.exe --user-data-dir <同一个临时目录> -- <不同的测试文件>` 进程，确认只保留一个编辑器进程，所有文件都已打开。退出后检查临时目录的日志中没有 `database is locked` 或 `Opening fallback in-memory database`，再检查工作区中的文件记录已保存到磁盘。
