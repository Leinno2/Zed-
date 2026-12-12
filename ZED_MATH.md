# Zed Math · Windows x64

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

## 与正式版并存

| 项目 | 默认位置 |
| --- | --- |
| 程序 | `%LOCALAPPDATA%\Programs\Zed Math\Zed.exe` |
| 设置和快捷键 | `%APPDATA%\Zed Math` |
| 数据库、扩展、缓存和日志 | `%LOCALAPPDATA%\Zed Math` |

第一次打开工作区时，若检测到正式版配置，可选择 **Import** 或 **Skip**。导入只复制 `settings.json` 和 `keymap.json`，保留注释和已有文件。文件缺失时跳过，失败可以重试。之后两边的修改各自保存。使用 `--user-data-dir X` 时，配置在 `X\config`，导入来源也隔离到 `X\Zed`。

安装器保留原有 PATH、文件关联、`zed://` 协议和资源管理器右键菜单。若要从命令行启动，请显式指定本版本的 `bin\zed.exe`。更新时退出 Zed Math，再运行新版安装器。卸载时保留个人配置和数据。

## 从 fork 构建

在干净的检出目录中使用仓库指定的 Rust 工具链和 [Windows 开发环境](./docs/src/development/windows.md)。需要 MSVC x64、Spectre 库、Windows SDK（含 `fxc.exe`）、CMake、PowerShell 7.4 或更高版本和 Inno Setup 6。构建机可联网下载依赖。下面的命令在具备开发环境的 PowerShell 中运行。

```powershell
cargo test --locked -p markdown
cargo test --locked -p markdown_preview
cargo test --locked -p settings zed_import
pwsh -File ./script/bundle-windows.ps1 -Architecture x86_64
```

打包脚本仅接受 `dev` 渠道和 x64，会校验 ConPTY 包摘要、生成许可清单，并在 Cargo 目标目录写入安装器和配套的 `.exe.json`。后者记录 Git 提交、各程序的 SHA-256 和安装器的实际签名状态。
