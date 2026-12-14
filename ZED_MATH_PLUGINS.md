# Zed Math 1.35.0 · 本机试用与插件

适用于这台 Windows x64 电脑。使用已安装的 WebView2、`D:\nodejs\node.exe`、`D:\MATLAB\R2025b` 和 PowerShell 7.4 以上。首次试用可保留当前 1.34.2 的安装、快捷键与配置。

## 先在独立配置试用

**双击交付目录里的 `Try-ZedMath.cmd`。** 第一次启动会显示后台权限和试用配置路径。读完后输入 Y 并回车确认，直接回车会取消。随后在 Zed Math 中确认信任新建的示例项目。这个入口只使用试用配置，不安装程序，也不修改系统 PATH。

本机便携版 PowerShell 7.6.9 位于 `H:\temp\Zed-test\tools\pwsh`。如果要从命令行启动，在交付目录打开 Windows PowerShell，确认要允许运行配套的本地 MATLAB 后台后执行下面的命令。

```powershell
& 'H:\temp\Zed-test\tools\pwsh\pwsh.exe' -NoProfile -File .\Try-ZedMath.ps1 -AuthorizeService
```

脚本核对 `SHA256SUMS.txt`，在 `H:\temp\Zed-test\profiles\try-zed-math-135` 装入两份独立插件，用同目录下的便携版启动 Zed Math，并将 `--user-data-dir` 指向试用配置。示例位于 `H:\temp\Zed-test\tests\try-zed-math-135`。重复运行会保留你改过的示例和设置。下次可省略 `-AuthorizeService`。想从头试时，另加 `-ProfileName try-second`。试用不注册文件关联。

**保留运行目录。** 试用配置共用 `H:\temp\Zed-test\profiles\home` 中已验证的 MathWorks Service Host。请保留这个目录以及 `tools\pwsh`。Zed 的项目、设置、插件授权、WebView2 数据和受管会话的 MATLAB 首选项仍分别隔离。普通终端的用户主目录也在 H 盘试用环境内。

**首次连接需要等待。** 打开 `start_values.m` 后，编辑器保留焦点，下方出现 MATLAB 终端。第一次连接可能要一分多钟。见到 `>>` 再输入命令。还没运行用户代码时，工作区不会自动弹出。

| 在示例项目里操作 | 预期结果 |
| --- | --- |
| 在 `start_values.m` 按 Ctrl+Alt+R | 先保存再运行脚本，右侧出现工作区，`x` 是 1×5 行向量 |
| 打开 `steps.m`，只选中 `y = x.^2;`，按 Ctrl+Alt+S | 选区执行后，`y` 为 1、4、9、16、25 |
| 光标放在“求平均”一节，按 Ctrl+Alt+E | 只执行当前 `%%` 代码节，`m` 为 11 |
| 按 Ctrl+Alt+T，终端输入 `m` 后回车 | 在同一个 MATLAB 工作区读出 11 |
| 在终端执行 `figure; plot(x,y,'o-'); grid on` | MATLAB 自己打开图窗，第三点为 (3, 9)。关闭图窗不清空变量 |
| 执行 `signal = reshape(1:96000,48000,2);`，单击工作区里的变量名 | 只读数据页的首行第二列为 48001，选中单元格后按 Ctrl+End 到达 96000 |
| 在终端执行 `signal(end,2)=12345;`，再执行 `signal=signal(1:100,:);` | 查看器先显示新值，再缩小至 100×2。执行 `clear signal` 后旧单元格消失 |

## 常用操作

按 **Ctrl+Shift+P** 输入 `MATLAB`。下表快捷键只写入试用配置的 `.m` 编辑器上下文。个人配置可按需复制后面的键位示例。

| 命令面板 | 试用快捷键 | 说明 |
| --- | --- | --- |
| MATLAB · 运行脚本 | Ctrl+Alt+R | 仅运行可确认路径的脚本。函数文件请从终端调用函数 |
| MATLAB · 运行选区 | Ctrl+Alt+S | 选择单段可执行代码 |
| MATLAB · 运行当前节 | Ctrl+Alt+E | 使用本机 MATLAB 分析器识别当前节 |
| MATLAB · 打开终端 | Ctrl+Alt+T | 连接已有会话。异常退出后可手动启动新会话 |
| MATLAB · 打开工作区 | | 手动恢复变量列表。点击变量名查看数据 |
| MATLAB · 打开数据查看器 | | 显示查看器。先在工作区选择变量 |
| MATLAB · 中断计算 | | 也可在 MATLAB 终端按 Ctrl+C。等待提示符确认 |
| MATLAB · 结束会话 | | 终止这个项目窗口的受管会话。需要保留的变量请先保存 |

```json
[
  {
    "context": "Editor && extension == m",
    "bindings": {
      "ctrl-alt-r": ["plugin::RunCommand", {"plugin":"matlab-math","command":"run-script"}],
      "ctrl-alt-s": ["plugin::RunCommand", {"plugin":"matlab-math","command":"run-selection"}],
      "ctrl-alt-e": ["plugin::RunCommand", {"plugin":"matlab-math","command":"run-section"}],
      "ctrl-alt-t": ["plugin::RunCommand", {"plugin":"matlab-math","command":"terminal"}]
    }
  }
]
```

**视图位置。** 用标题栏中的位置按钮，或右键单击侧栏图标，选择左侧、右侧、编辑区或独立窗口。插件决定哪些位置可用。移动保留输入、滚动、选择和当前业务数据。位置与侧栏宽度按项目保存。关闭视图后再打开会重新读取会话数据。网页获得键盘焦点后，可用 F6 移出页面。

**试验普通插件。** 在命令面板先选“画布 · 打开工具栏”，再选“画布 · 打开交互画布”。试着选色、拖动物体、缩放、输入文字和移动画布。工具栏只能停靠在侧栏。只安装 `canvas-demo` 即可单独使用，无需 MATLAB。

**会话与目录。** 在可信任的本地项目里，激活 MATLAB 文件会切换到所在目录，按 MATLAB 的 `genpath` 规则加入子目录。进入范围内的子目录时保留范围，离开后只移除能确认由插件添加的目录。直接进入包、类、private 或 resources 时按父目录解析。计算或等待输入时暂缓切换，空闲后采用最后一个活动 MATLAB 文件。插件不会执行 `savepath`。自己输入的命令、脚本和启动文件依然具有当前用户的 MATLAB 权限，请只运行可信代码。

关闭终端、工作区和查看器不会中止计算。重新打开终端可接回 `input`、多行语句或 `pause`，无需再提交原命令。查看器只在 MATLAB 空闲时读取数据，忙时保留标注过的上次快照。工作区每页 200 个变量，筛选作用于本页，数据页每次最多 80 行、20 列。

同一个主窗口可浏览另一个项目。新项目真正请求启动 MATLAB 时，旧会话空闲则结束，正忙会要求选择。“保留原会话”或关闭提示框会取消本次切换。要重试，回到目标项目的 MATLAB 文件并主动打开终端。**切换、显式结束和关闭所属主窗口都会丢失尚未另存的内存变量。** 另行启动的 MATLAB 不归 Zed 管理。

## 个人安装、更新和回退

便携试用与个人正式配置相互独立。想继续用便携版时无需执行下面的安装步骤。

1. 保存工作，显式结束需要关闭的受管会话，退出 Zed Math。先备份当前设置与键位。运行交付目录内的 `Zed-Math-1.35.0-x86_64-*.exe` 会更新个人 Zed Math 安装。安装器为自用未签名构建。先核对同名 `.exe.json` 里的 SHA-256 和提交。不要改动官方 Zed 的目录或关联。
2. 不要勾选安装结束立即启动。在交付目录用 PowerShell 运行下面第一行，授权本机 Node.js、固定版 MATLAB Language Server、MATLAB R2025b、终端和活动文档读写。第二行的画布可选。确认脚本和 ZIP 来自同一份交付。
3. 启动 **Zed Math**，在你信任的项目中打开 MATLAB 文件。使用命令面板，或把上面的键位对象追加到个人 `keymap.json` 数组。安装脚本不会替你覆盖设置或键位。

```powershell
& 'H:\temp\Zed-test\tools\pwsh\pwsh.exe' -NoProfile -File .\Install-matlab-math.ps1 -Personal -AuthorizeService
& 'H:\temp\Zed-test\tools\pwsh\pwsh.exe' -NoProfile -File .\Install-canvas-demo.ps1 -Personal
```

个人插件位于 `%LOCALAPPDATA%\Zed Math\extensions\installed`，服务授权位于 `%APPDATA%\Zed Math\plugin-permissions`。试用配置用 `-ProfileName try-zed-math-135` 替代 `-Personal`。更新需要再次确认本地服务权限。请先关闭对应 Zed Math 进程。以下两行按需单独执行。

```powershell
& 'H:\temp\Zed-test\tools\pwsh\pwsh.exe' -NoProfile -File .\Install-matlab-math.ps1 -Personal -AuthorizeService -Update
& 'H:\temp\Zed-test\tools\pwsh\pwsh.exe' -NoProfile -File .\Install-matlab-math.ps1 -Personal -Remove
```

脚本会保留旧包和旧授权，并输出备份路径。恢复插件时，优先用旧版完整 ZIP 和匹配的安装脚本重新安装。卸载画布则用 `Install-canvas-demo.ps1 -Personal -Remove`。

若需要恢复原宿主，先备份最近的用户数据，关闭受管会话并移出新插件。保留的 1.34.2 安装器在 `H:\temp\Zed-test\release\rollback`。原来的键位与设置备份在 `H:\temp\Zed-test\profiles\rollback`。先比较差异，再恢复需要的内容。不要用这些文件覆盖后来修改过的设置。安装器无法找回未保存的内存变量。

## 排查问题

| 现象 | 处理 |
| --- | --- |
| 未出现终端 | 查看语言是否为 MATLAB、项目是否可信、插件是否已授权。含 Objective-C 标记的文件会跳过。先用“MATLAB · 打开终端”查看原因 |
| 连接超时或离线 | 首次启动上限为 150 秒。确认 R2025b 可用且本机许可正常。最后快照仅供参考，先确认实际执行结果，再决定是否手动重试 |
| 选区或脚本没有执行 | 检查只读状态、保存取消、外部修改、格式化与文件切换。确认保存后的内容和选区再重新运行。还要检查脚本名和同名变量或函数遮挡 |
| 目录同步失败 | 阅读终端中的实际路径。确认文件存在且可访问，通过真实本地路径重新打开。避免目录联接、网络路径、驱动器根和含分号的路径 |
| 视图无法加载 | 检查 WebView2，使用“重新加载”。更新后若提示授权不符，使用配套安装脚本重新安装正确版本，勿手改授权文件 |
| 需要核对日志 | 试用配置可查看 `H:\temp\Zed-test\profiles\try-zed-math-135\logs\Zed.log` 的 `plugin_host` 行。留意代次、快照和受管进程号 |

编辑器入口支持 UTF-8（含 BOM）、Windows 换行、空格、中文和单引号路径。对无法确认的运行范围会停止，文件上限为 4 MiB。变量页为只读，长文本和大数组使用摘要。首版不提供断点调试、Simulink、MEX 编译、独立 EXE 编译或变量编辑。MATLAB 语言支持随增强包提供语法、缩进和大纲。运行连接独立于普通语言服务器。

## 通用界面 API v1

参考源码中的 `extensions/canvas_demo`。普通 UI 包可独立放入选定配置的 `extensions/installed/<插件 ID>`。包根目录放 `extension.toml`，页面放 `ui/`，SVG 图标放 `assets/`。文件夹名与清单 ID 一致。新的同类页面、交互、图标和布局可以独立更新。WebView2 是首版渲染器，Rust `plugin_ui::Surface` 保留原生 GPUI 渲染接入点。

```toml
id = "example-panel"
name = "Example Panel"
version = "0.1.0"
schema_version = 1
authors = ["Leinno2"]
description = "本机测试视图"

[zed_math]
api_version = 1
capabilities = ["views"]

[[zed_math.views]]
id = "board"
title = "工作板"
icon = "assets/board.svg"
entry = "ui/board.html"
renderer = "webview2"
placements = ["sidebar", "window", "tab"]
dock_sides = ["left", "right"]
default_placement = "tab"
default_dock = "right"

[[zed_math.commands]]
id = "show"
label = "示例 · 打开工作板"
target = "view"
view = "board"
```

在 HTML 中用相对路径引用包内 CSS 与外部 JS 文件。页面只加载宿主映射的资源。网络、任意导航、浏览器权限请求和弹窗默认受限。页面到宿主的消息上限为 128 KiB。不要在状态中传整张矩阵、文件正文或凭据。

| 方向 | 消息 | 规则 |
| --- | --- | --- |
| 页面发给宿主 | `ready` | 安装好监听器后发送。宿主下发主题和 `open` 数据 |
| 页面发给宿主 | `open`、`move`、`close` | 打开同一插件的已声明视图，或移动、关闭当前视图。位置受清单限制 |
| 双向 | `broadcast` | 在同一工作区、同一插件的视图间传递业务事件 |
| 宿主与页面 | `capture` → `state`，`restore` → `restored` | 回传同一请求编号，恢复成功后再确认。迁移失败时保留原位置 |
| 有授权的服务与页面 | `status`、`request`、`response` | 只允许清单列出的视图请求。拒绝过期实例、位置和请求编号 |

```js
const bridge = window.chrome.webview;
const send = (type, payload = {}) => bridge.postMessage({api: 1, type, payload});
bridge.addEventListener('message', ({data}) => {
    if (data.api !== 1) return;
    if (data.type === 'capture') {
        send('state', {request: data.request, state: capture()});
    }
    if (data.type === 'restore') {
        restore(data.payload);
        send('restored', {request: data.request});
    }
});
send('ready');
```

页面自行实现 `capture()` 和 `restore(state)`。移动时保留现有控制器。各页面通过宿主通信，项目与会话身份由宿主绑定。完整例子见 `extensions/canvas_demo/ui/canvas.js`。

本地服务是具有当前 Windows 用户权限的程序，只应授权自行核对过的包。配套后台示例见 `extensions/matlab_math/backend/manager.mjs`。清单另外声明 `service`、`active_file`、`terminal` 和 `save_read` 等所需能力。宿主校验服务包摘要，将本次快照独立暂存，按窗口管理进程。终端只持有本次连接凭据，编辑器请求需完成保存和执行前核对。重新授权前，改过的后台不能替换正在使用的授权副本。

## 在本机复查和重建

在新的 PowerShell 7 进程中执行开发命令。可在 Windows PowerShell 中运行 `& 'H:\temp\Zed-test\tools\pwsh\pwsh.exe' -NoProfile`。再加载开发目录里的 env.ps1。配置只影响当前进程与子进程。对旧仓库只读。用已核对的锁文件、Windows x64 Rust 工具链、MSVC、Windows SDK、Inno Setup 和离线依赖。

```powershell
. H:\temp\Zed-test\tools\env.ps1
Set-Location H:\temp\Zed-test\repo
node --test .\extensions\matlab_math\tests\protocol.test.mjs
python -B -X utf8 .\script\zed-math\plugins.py --output review-plugins
cargo build --locked --offline -p zed --features plugin-probe --bin zed -p cli --bin cli
.\script\zed-math\probe.ps1 -Case canvas-restore -PluginSet review-plugins
.\script\zed-math\probe.ps1 -Case canvas-update -PluginSet review-plugins -ReuseBinary
.\script\zed-math\probe.ps1 -Case matlab -PluginSet review-plugins -ReuseBinary
```

每次打包要使用新的目录名。插件脚本负责校验固定提交的 MATLAB Language Server、语法和本地运行依赖。测试版只在指定的独立测试配置启用后台验收入口。运行 MATLAB 用例会启动本机 R2025b。文件和配置样本在 `tests\probe-*`、`profiles\probe-*`，结果在对应的 `probe.log` 和 `logs\Zed.log`。额外用例包括 `matlab-input`、`matlab-data`、`matlab-safety`、`matlab-restart`、`matlab-transfer`、`matlab-transient`、`matlab-windows`。错误注入仅针对各自的试验副本。

可用单独的隔离配置直接复查后台的目录、分页和失效请求。测试目录以 `live-` 开头。

```powershell
$env:ZED_MATH_LIVE_PROFILE = 'live-' + (Get-Date -Format yyyyMMdd-HHmmss)
& ..\release\review-plugins\Install-matlab-math.ps1 -ProfileName $env:ZED_MATH_LIVE_PROFILE -AuthorizeService
node .\extensions\matlab_math\tests\session.live.mjs
```

交付版从个人 fork 的已确认提交单独克隆到 `H:\temp\Zed-test\build-source`。确认检出干净、README 首两行提示保留、`dev` 渠道未改变。按仓库规则用 Git Bash 运行 `./script/clippy`，通过后打包。以下命令只生成文件。交付版不启用 `plugin-probe`。

```powershell
. H:\temp\Zed-test\tools\env.ps1
Set-Location H:\temp\Zed-test\build-source
$env:CARGO_TARGET_DIR = 'H:\temp\Zed-test\target\bundle'
$env:CARGO_BUILD_JOBS = '5'
$env:CARGO_NET_OFFLINE = 'true'
& 'H:\temp\Zed-test\tools\pwsh\pwsh.exe' -NoProfile -File .\script\bundle-windows.ps1 -Architecture x86_64
if ($LASTEXITCODE -eq 0) {
    .\script\zed-math\package.ps1 -OutputFolder Zed-Math-1_35_0
}
```
