#Requires -Version 7.4
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidatePattern('^[A-Za-z0-9][A-Za-z0-9_-]{0,89}$')]
    [string]$OutputFolder
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$root = 'H:\temp\Zed-test'
$source = [IO.Path]::GetFullPath("$PSScriptRoot\..\..")
$build = "$root\target\bundle"
$target = 'x86_64-pc-windows-msvc'
$destination = "$root\release\$OutputFolder"
if (!$source.StartsWith("$root\") -or $env:TEMP -ne "$root\temp" -or (Test-Path -LiteralPath $destination)) {
    throw '请检查隔离环境并指定新的输出目录。'
}
foreach ($item in @($source, $build, "$root\release", "$root\target")) {
    if ((Get-Item -LiteralPath $item -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "禁止链接 $item"
    }
}
$commit = git -C $source rev-parse HEAD
if ((git -C $source status --porcelain) -or
    (git -C $source remote get-url origin) -cne 'https://github.com/Leinno2/Zed-.git') {
    throw '请从个人 fork 的干净检出打包。'
}
$reports = @(Get-ChildItem -LiteralPath $build -File -Filter "Zed-Math-*-$($commit.Substring(0,12)).exe.json")
if ($reports.Count -ne 1) { throw '未找到本次构建记录。' }
$record = [IO.File]::ReadAllText($reports[0].FullName) | ConvertFrom-Json
if ($record.commit -cne $commit -or $record.target -cne $target -or
    $record.installer -cne $reports[0].BaseName -or
    (Get-FileHash -LiteralPath "$source\Cargo.lock").Hash -ne $record.cargo_lock_sha256) {
    throw '检出、锁文件或构建记录不匹配。'
}
$binaries = "$build\$target\release"
$artifacts = @(
    @("$build\$($record.installer)", $record.sha256),
    @("$binaries\zed.exe", $record.editor_sha256),
    @("$binaries\cli.exe", $record.cli_sha256)
)
foreach ($item in $artifacts) {
    if ((Get-FileHash -LiteralPath $item[0]).Hash -ne $item[1]) { throw "文件摘要不匹配 $($item[0])" }
}
python -B -X utf8 "$PSScriptRoot\plugins.py" --output $OutputFolder
$portable = "$destination\portable"
foreach ($dir in "$portable\bin", "$portable\x64") {
    [IO.Directory]::CreateDirectory($dir) | Out-Null
}
[IO.File]::Copy("$binaries\zed.exe","$portable\ZedMath.exe")
[IO.File]::Copy("$binaries\cli.exe","$portable\bin\zed.exe")
[IO.File]::Copy("$binaries\x64\OpenConsole.exe","$portable\x64\OpenConsole.exe")
[IO.File]::Copy("$binaries\conpty.dll","$portable\conpty.dll")
[IO.File]::Copy("$source\crates\zed\resources\windows\zed.sh","$portable\bin\zed")
[IO.File]::Copy("$source\assets\licenses.md","$portable\Zed-Math-licenses.md")
Copy-Item -LiteralPath "$source\LICENSE-APACHE","$source\LICENSE-GPL","$source\crates\markdown\fonts\OFL.txt" -Destination $portable
Copy-Item -LiteralPath "$build\$($record.installer)",$reports[0].FullName,"$source\ZED_MATH.md",
    "$source\ZED_MATH_PLUGINS.md","$PSScriptRoot\Try-ZedMath.ps1","$PSScriptRoot\matlab-keymap.json" -Destination $destination
if ((git -C $source status --porcelain) -or (git -C $source rev-parse HEAD) -cne $commit) {
    throw '打包期间源码已变化。'
}
$starter = [IO.File]::ReadAllText("$PSScriptRoot\Try-ZedMath.cmd").ReplaceLineEndings([Environment]::NewLine)
[IO.File]::WriteAllText("$destination\Try-ZedMath.cmd", $starter, [Text.Encoding]::ASCII)
$hashes = Get-ChildItem -LiteralPath $destination -File -Recurse | Sort-Object FullName | ForEach-Object {
    $relative = [IO.Path]::GetRelativePath($destination, $_.FullName).Replace('\','/')
    (Get-FileHash -LiteralPath $_.FullName).Hash + '  ' + $relative
}
[IO.File]::WriteAllLines("$destination\SHA256SUMS.txt", [string[]]$hashes, [Text.UTF8Encoding]::new($false))
Write-Output "已校验并打包 $destination"
