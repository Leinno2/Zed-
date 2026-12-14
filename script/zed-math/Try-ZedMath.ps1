#Requires -Version 7.4
[CmdletBinding()]
param(
    [ValidatePattern('^try-[a-z0-9-]{1,55}$')]
    [string]$ProfileName = 'try-zed-math-135',
    [switch]$AuthorizeService,
    [switch]$PromptForService,
    [switch]$PrepareOnly
)
$ErrorActionPreference = 'Stop'
$root = 'H:\temp\Zed-test'
function Assert-TrialPath([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path)
    if ($full -ne $Path -or !$full.StartsWith("$root\", [StringComparison]::OrdinalIgnoreCase)) {
        throw "路径越界 $Path"
    }
    while ($full) {
        if ((Test-Path -LiteralPath $full) -and
            ((Get-Item -LiteralPath $full -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "禁止链接或目录联接 $full"
        }
        $full = [IO.Path]::GetDirectoryName($full)
    }
}
function Write-TrialFile([string]$Path,[string]$Content) {
    Assert-TrialPath $Path
    if (!(Test-Path -LiteralPath $Path)) {
        $stream = [IO.File]::Open($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
        try { $stream.Write([Text.Encoding]::UTF8.GetBytes($Content)) }
        finally { $stream.Dispose() }
    }
}
Assert-TrialPath $PSScriptRoot
$program = Join-Path $PSScriptRoot 'portable\ZedMath.exe'
$profile = "$root\profiles\$ProfileName"
$project = "$root\tests\$ProfileName"
# R2025b resolves its Service Host below USERPROFILE, even when LOCALAPPDATA differs.
$homePath = "$root\profiles\home"
$logs = "$root\logs\$ProfileName"
$tempPath = "$root\temp\$ProfileName"
$cache = "$root\cache\$ProfileName"
foreach ($item in @($program,$profile,$project,$homePath,$logs,$tempPath,$cache,
    "$homePath\AppData\Local\MathWorks\ServiceHost","$PSScriptRoot\SHA256SUMS.txt")) {
    Assert-TrialPath $item
}
$verified = @{}
foreach ($line in [IO.File]::ReadAllLines("$PSScriptRoot\SHA256SUMS.txt")) {
    if ($line -notmatch '^([0-9a-fA-F]{64})  (.+)$') { throw '文件摘要格式错误。' }
    $expected = $Matches[1]
    $relative = $Matches[2].Replace('/','\')
    $check = Join-Path $PSScriptRoot $relative
    Assert-TrialPath $check
    if (!$check.StartsWith("$PSScriptRoot\") -or (Get-FileHash -LiteralPath $check).Hash -ne $expected) {
        throw "交付文件有变化 $relative"
    }
    $verified[$relative] = $true
}
foreach ($item in 'portable\ZedMath.exe','portable\bin\zed.exe','Install-matlab-math.ps1','Install-canvas-demo.ps1','plugins.json','matlab-keymap.json') {
    if (!$verified[$item]) { throw "缺少摘要 $item" }
}
$manifest = [IO.File]::ReadAllText("$PSScriptRoot\plugins.json") | ConvertFrom-Json
$service = $manifest.plugins | Where-Object id -eq 'matlab-math'
$grant = "$profile\config\plugin-permissions\matlab-math.sha256"
Assert-TrialPath $grant
if (!(Test-Path -LiteralPath $grant) -and !$AuthorizeService) {
    if (!$PromptForService) {
        throw '首次试用请核对插件后加 -AuthorizeService，允许插件在受信任项目中启动 Node、MATLAB 和终端。'
    }
    Write-Host 'Zed Math 试用版使用独立配置，不会更新正式安装。'
    Write-Host "插件 $($service.id) $($service.version) 将以你的账户运行本机 Node.js 和 MATLAB R2025b。"
    Write-Host '在你信任的项目里，允许它打开终端、保存并读取当前 MATLAB 文件、运行你提交的代码。'
    Write-Host "本次授权仅写入 $profile"
    Write-Host '确认试用请输入 Y 并回车，直接回车取消。'
    if ((Read-Host) -ine 'Y') {
        Write-Output '已取消试用。'
        return
    }
    $AuthorizeService = $true
}
foreach ($directory in @($profile,$project,$homePath,$logs,$tempPath,$cache,
    "$profile\config","$homePath\AppData\Local","$homePath\AppData\Roaming","$profile\matlab","$profile\plugin-webview2")) {
    Assert-TrialPath $directory
    [IO.Directory]::CreateDirectory($directory) | Out-Null
}
if (!(Test-Path -LiteralPath "$profile\extensions\installed\matlab-math")) {
    & "$PSScriptRoot\Install-matlab-math.ps1" -ProfileName $ProfileName -AuthorizeService:$AuthorizeService
}
if (!(Test-Path -LiteralPath $grant) -or [IO.File]::ReadAllText($grant).Trim() -ne $service.service_grant) {
    throw '试用配置中的授权不匹配。请指定新的 -ProfileName try-名称，或先按说明更新插件。'
}
if (!(Test-Path -LiteralPath "$profile\extensions\installed\canvas-demo")) {
    & "$PSScriptRoot\Install-canvas-demo.ps1" -ProfileName $ProfileName
}
$settings = @{
    "auto_update" = $false
    "telemetry" = @{ "metrics" = $false; "diagnostics" = $false }
    "disable_ai" = $true
    "restore_on_startup" = "none"
    "auto_install_extensions" = @{ "html" = $false }
    "auto_update_extensions" = @{ "matlab-math" = $false; "canvas-demo" = $false }
}
Write-TrialFile "$profile\config\settings.json" (ConvertTo-Json -InputObject $settings -Depth 5)
Write-TrialFile "$profile\config\keymap.json" ([IO.File]::ReadAllText("$PSScriptRoot\matlab-keymap.json"))
Write-TrialFile "$project\start_values.m" ("x = 1:5;" + [Environment]::NewLine)
$steps = @"
%% 求平方
y = x.^2;

%% 求平均
m = mean(y);

%% 绘图
figure; plot(x,y,'o-'); grid on
"@
Write-TrialFile "$project\steps.m" ($steps + [Environment]::NewLine)
Write-Output "隔离配置 $profile"
Write-Output "试用项目 $project"
if ($PrepareOnly) { return }
$start = [Diagnostics.ProcessStartInfo]::new($program)
$start.UseShellExecute = $false
$start.WorkingDirectory = $project
foreach ($argument in @('--user-data-dir',$profile,'--',$project,"$project\start_values.m")) { $start.ArgumentList.Add($argument) }
$variables = @{
    TEMP = $tempPath
    TMP = $tempPath
    TMPDIR = $tempPath
    HOME = $homePath
    USERPROFILE = $homePath
    HOMEDRIVE = 'H:'
    HOMEPATH = $homePath.Substring(2)
    LOCALAPPDATA = "$homePath\AppData\Local"
    APPDATA = "$homePath\AppData\Roaming"
    XDG_CACHE_HOME = "$cache\xdg"
    CARGO_HOME = "$cache\cargo"
    CARGO_TARGET_DIR = "$root\target\$ProfileName"
    RUSTUP_HOME = "$cache\rustup"
    npm_config_cache = "$cache\npm"
    NODE_COMPILE_CACHE = "$cache\node"
    NODE_REPL_HISTORY = "$homePath\node_history"
    MATLAB_PREFDIR = "$profile\matlab"
    MATLAB_LOG_DIR = $logs
    WEBVIEW2_USER_DATA_FOLDER = "$profile\plugin-webview2"
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--disable-gpu-shader-disk-cache --disable-background-networking --no-first-run --disable-component-update'
    PSModuleAnalysisCachePath = "$cache\ModuleAnalysisCache"
    ZED_GENERATE_MINIDUMPS = '0'
}
foreach ($variable in $variables.GetEnumerator()) { $start.Environment[$variable.Key] = $variable.Value }
foreach ($variable in 'NODE_OPTIONS','NODE_PATH','ZED_PLUGIN_TERMINAL','ZED_MATH_PROBE') {
    [void]$start.Environment.Remove($variable)
}
$process = [Diagnostics.Process]::Start($start)
Write-Output "Zed Math PID $($process.Id)"
$process.Dispose()
