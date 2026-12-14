#Requires -Version 7.4
[CmdletBinding()]
param(
    [ValidateSet('canvas','canvas-update','canvas-restore','untrusted','objective','no-grant',
        'matlab','matlab-input','matlab-transfer','matlab-safety','matlab-data','matlab-refusal',
        'matlab-transient','matlab-missing','matlab-crash','matlab-license','matlab-fault',
        'matlab-restart','matlab-windows')]
    [string]$Case = 'canvas',
    [Parameter(Mandatory)]
    [ValidatePattern('^[A-Za-z0-9_-]+$')][string]$PluginSet,
    [ValidatePattern('^-[a-z0-9-]+$')][string]$Slot = '-retest',
    [switch]$ReuseBinary,
    [switch]$ReplaceClient,
    [switch]$FileOnly
)
$ErrorActionPreference = 'Stop'
$root = 'H:\temp\Zed-test'
if ($env:TEMP -ne "$root\temp" -or $env:USERPROFILE -ne "$root\profiles\home" -or
    $env:LOCALAPPDATA -ne "$root\profiles\home\AppData\Local" -or
    $env:APPDATA -ne "$root\profiles\home\AppData\Roaming") {
    throw '请先在隔离开发进程中加载 H:\temp\Zed-test\tools\env.ps1。'
}
$Timeout = 100
$stamp = Get-Date -Format yyyyMMdd-HHmmss-fff
$profile = "$root\profiles\probe-$Case-$stamp"
$files = "$root\tests\probe-$Case-$stamp"
$binaryRoot = "$root\tools\zed-probe$Slot"
$env:ZED_LOG='warn,plugin_host=info,plugin_ui=info'
$logs = "$root\logs\probe-$Case-$stamp"
$env:ZED_MATH_PROBE = if ($Case -eq 'canvas-restore') { 'canvas' } else { $Case }
$env:ZED_MATH_ISOLATED_TEST='1'
$env:ZED_GENERATE_MINIDUMPS='0'
$env:WEBVIEW2_USER_DATA_FOLDER="$profile\plugin-webview2"
$env:MATLAB_PREFDIR="$profile\matlab"
$env:RUST_BACKTRACE='1'
$env:ZED_MATH_PROBE_ROOT=$files
foreach ($target in @($profile,$files,$binaryRoot,"$root\release\$PluginSet")) {
    if ((Test-Path -LiteralPath $target) -and ((Get-Item -LiteralPath $target -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "禁止链接 $target"
    }
}
if (Test-Path -LiteralPath $profile) { throw '试验配置冲突' }
if (Test-Path -LiteralPath $files) { throw '试验路径冲突' }
if ((Test-Path -LiteralPath $binaryRoot) -and (Get-ChildItem -LiteralPath $binaryRoot -Attributes ReparsePoint -Recurse -Force)) {
    throw '测试工具目录中存在链接'
}
foreach ($path in @("$profile\config","$profile\extensions\installed",$files,$env:MATLAB_PREFDIR,"$binaryRoot\x64")) { [IO.Directory]::CreateDirectory($path) | Out-Null }
if (!$ReuseBinary) {
   foreach ($item in @('zed.exe','cli.exe','conpty.dll','x64\OpenConsole.exe')) {
      Copy-Item -LiteralPath "$root\target\debug\$item" -Destination "$binaryRoot\$item" -Force
   }
}
foreach ($name in @('catppuccin','make','html')) {
    $source="C:\Users\lein\AppData\Local\Zed Math\extensions\installed\$name"
    if (Get-ChildItem -LiteralPath $source -Attributes ReparsePoint -Recurse -Force) { throw "Link inside $name" }
    Copy-Item -LiteralPath $source -Destination "$profile\extensions\installed" -Recurse
}
$settings = '{"use_system_prompts":false,"auto_update":false,"auto_install_extensions":{"html":false},"auto_update_extensions":{"html":false,"make":false,"catppuccin":false,"canvas-demo":false,"matlab-math":false},"theme":"Catppuccin Mocha","disable_ai":true,"telemetry":{"diagnostics":false,"metrics":false},"restore_on_startup":"none","enable_language_server":false}'
if ($Case -ne 'untrusted') { $settings=$settings.Replace('{"use_system_prompts"', '{"session":{"trust_all_worktrees":true},"use_system_prompts"') }
[IO.File]::WriteAllText("$profile\config\settings.json",$settings,[Text.UTF8Encoding]::new($false))
if ($Case -eq 'matlab') {
    Copy-Item -LiteralPath "$PSScriptRoot\matlab-keymap.json" -Destination "$profile\config\keymap.json"
}
if ($Case -like 'canvas*') {
    & "$root\release\$PluginSet\Install-canvas-demo.ps1" -ProfileName ([IO.Path]::GetFileName($profile))
    $document=Join-Path $files 'demo.txt'
    [IO.File]::WriteAllText($document, 'Canvas Demo',[Text.UTF8Encoding]::new($false))
} else {
    & "$root\release\$PluginSet\Install-matlab-math.ps1" -ProfileName ([IO.Path]::GetFileName($profile)) -AuthorizeService
    python -B -X utf8 "$PSScriptRoot\fixtures.py" $profile $Case $files
    if ($LASTEXITCODE) {throw 'Plugin setup failed'}
    $document=Join-Path $files 'start_values.m'
    if ($Case -like 'matlab*') { $Timeout=[Math]::Max($Timeout,360) }
    if ($Case -in 'matlab-transfer','matlab-refusal','matlab-restart','matlab-windows') { $Timeout=700 }
}
$arguments = @('--user-data-dir',$profile,'--')
if (($Case -like 'matlab*' -and !$FileOnly) -or $Case -eq 'canvas-restore') { $arguments+=$files }
$arguments+=$document
$process = Start-Process -FilePath "$binaryRoot\zed.exe" -WorkingDirectory "$root\repo" -WindowStyle Hidden -ArgumentList $arguments -RedirectStandardOutput "$logs.out" -RedirectStandardError "$logs.err" -PassThru
Write-Output "Started $($process.Id) $profile"
if ($ReplaceClient -and $Case -eq 'matlab-input') {
    $limit = (Get-Date).AddSeconds(145)
    while ((Get-Date) -lt $limit -and !$process.HasExited) {
        if ((Test-Path "$profile\probe.log") -and (Select-String -LiteralPath "$profile\probe.log" -Pattern "PASS one terminal" -SimpleMatch -Quiet)) {break}
        Start-Sleep -Milliseconds 125
    }
    $client = "$profile\extensions\installed\matlab-math\backend\client.mjs"
    if ((Get-Date) -ge $limit -or $process.HasExited -or !$client.StartsWith("$root\profiles\probe-matlab-input-") -or (Resolve-Path -LiteralPath $client).Path -ne $client) { throw 'Client path or state' }
    [IO.File]::WriteAllText($client,"throw new Error('unapproved code must not run');",[Text.UTF8Encoding]::new($false))
    Write-Output 'Changed only the staged test installation after first attachment'
}
if ($Case -eq 'canvas-update') {
    $installed = "$profile\extensions\installed\canvas-demo"
    $original = [IO.File]::ReadAllText("$installed\extension.toml")
    $before = (Get-FileHash -LiteralPath "$binaryRoot\zed.exe").Hash
    foreach ($stage in @('invalid','update','uninstall')) {
        $limit = (Get-Date).AddSeconds(33)
        while ((Get-Date) -lt $limit -and !$process.HasExited) {
            if ((Test-Path -LiteralPath "$profile\probe.log") -and (Select-String -LiteralPath "$profile\probe.log" -Pattern "WAIT $stage" -SimpleMatch -Quiet)) {break}
            Start-Sleep -Milliseconds 125
        }
        if ($process.HasExited) {break}
        if ((Get-Date) -ge $limit) {throw "Missing $stage"}
        if ((Resolve-Path -LiteralPath $installed).Path -ne $installed -or !$installed.StartsWith("$root\profiles\probe-canvas-update-")) { throw 'Unexpected test directory' }
        switch ($stage) {
            'invalid' {
                [IO.File]::WriteAllText("$installed\extension.toml",$original.Replace('ui/canvas.html','ui/missing.html'),[Text.UTF8Encoding]::new($false))
            }
            'update' {
                $html = [IO.File]::ReadAllText("$installed\ui\canvas.html").Replace('<title>交互画布</title>','<title>升级后的画布</title>')
                $js = [IO.File]::ReadAllText("$installed\ui\canvas.js").Replace('zoomTo(zoom + 0.1)','zoomTo(zoom + 0.2)')
                [IO.File]::WriteAllText("$installed\ui\canvas.html",$html,[Text.UTF8Encoding]::new($false))
                [IO.File]::WriteAllText("$installed\ui\canvas.js",$js,[Text.UTF8Encoding]::new($false))
                [IO.File]::WriteAllText("$installed\extension.toml",$original.Replace('0.1.0','0.1.1'),[Text.UTF8Encoding]::new($false))
            }
            'uninstall' {
                $destination = "$profile\uninstalled-canvas"
                if (!$destination.StartsWith("$root\profiles\probe-canvas-update-") -or (Test-Path -LiteralPath $destination)) {throw 'Unexpected test destination'}
                Move-Item -LiteralPath $installed -Destination $destination
            }
        }
        if ((Get-FileHash -LiteralPath "$binaryRoot\zed.exe").Hash -ne $before) {throw 'Host changed'}
    }
    "Host SHA-256 $before" | Tee-Object -FilePath "$logs.host-hash"
}
if (!$process.WaitForExit($Timeout * 1000)) {throw "Timed out. Check test instance $($process.Id)"}
if (!(Test-Path "$profile\probe.log")) { throw "See $profile\logs" }
Get-Content "$profile\probe.log" -Tail 14
if (!(Select-String -LiteralPath "$profile\probe.log" -Pattern '^PASS complete$' -Quiet)) {throw "Check $profile\logs"}

if ($Case -eq 'canvas-restore') {
    if ((Resolve-Path -LiteralPath "$profile\probe.log").Path -ne "$profile\probe.log" -or !$profile.StartsWith("$root\profiles\probe-canvas-restore-")) { throw 'Unexpected profile' }
    Move-Item -LiteralPath "$profile\probe.log" -Destination "$profile\initial.log"
    $env:ZED_MATH_PROBE='canvas-restore'
    $process = Start-Process -FilePath "$binaryRoot\zed.exe" -WorkingDirectory "$root\repo" -WindowStyle Hidden -ArgumentList $arguments -RedirectStandardOutput "$logs.second.out" -RedirectStandardError "$logs.second.err" -PassThru
    if (!$process.WaitForExit($Timeout * 1000)) {throw "Timed out. Check test instance $($process.Id)"}
    Get-Content "$profile\probe.log" -Tail 6
    if (!(Select-String -LiteralPath "$profile\probe.log" -Pattern '^PASS complete$' -Quiet)) {throw "Check $profile\logs"}
}
