#Requires -Version 7.4
[CmdletBinding()]
Param(
    [Parameter()][Alias('i')][switch]$Install,
    [Parameter()][Alias('h')][switch]$Help,
    [Parameter()][Alias('a')][string]$Architecture = 'x86_64'
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$target = "$Architecture-pc-windows-msvc"

if ($Help) {
    Write-Output "Usage: pwsh -File ./script/bundle-windows.ps1 -Architecture x86_64 [-Install]"
    Write-Output "Build Zed Math from a clean dev checkout in an x64 developer shell."
    Write-Output "Put ISCC.exe (Inno Setup 6) on PATH. ZED_CONPTY_PACKAGE can point to a cached nupkg."
    Write-Output "  -Architecture, -a x86_64 for Zed Math"
    Write-Output "  -Install, -i      Run the installer after building."
    Write-Output "  -Help, -h         Show this help message."
    exit 0
}

$channel = (Get-Content -LiteralPath "$PSScriptRoot/../crates/zed/RELEASE_CHANNEL" -Raw).Trim()
if ($channel -cne 'dev') {
    throw "Refusing to package release channel '$channel'. This fork uses the dev channel only."
}
$env:ZED_RELEASE_CHANNEL = $channel
$env:RELEASE_CHANNEL = $channel

function Build-ZedMathInstaller {
    if ($Architecture -ne 'x86_64') {
        throw 'Zed Math supports Windows x86_64 only.'
    }
    $compiler = (Get-Command ISCC.exe -CommandType Application -ErrorAction SilentlyContinue).Source
    if (-not $compiler) {
        $compiler = @(
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
            "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
        ) | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    }
    if (-not $compiler) { throw 'Install Inno Setup 6 and add ISCC.exe to PATH.' }
    if (git status --porcelain) { throw 'Build Zed Math from a clean checkout.' }
    $env:ZED_COMMIT_SHA = git rev-parse --verify HEAD
    $metadata = cargo metadata --no-deps --offline --locked --format-version 1 | ConvertFrom-Json -AsHashtable
    $version = ($metadata.packages | Where-Object name -eq 'zed').version
    $env:RELEASE_VERSION = $version
    $output = $metadata.target_directory
    $binaries = Join-Path $output "$target\release"
    $stage = Join-Path $output 'zed-math'
    New-Item -ItemType Directory -Path $stage -Force | Out-Null

    $package = 'Microsoft.Windows.Console.ConPTY.1.25.261109001.nupkg'
    $digest = '2D4F846E9B59AB85977D4D15022C696B36E5400F6320608BE1C75D3D0195FEE7'
    if (-not $env:ZED_CONPTY_PACKAGE) {
        $env:ZED_CONPTY_PACKAGE = Join-Path $stage $package
        if (-not (Test-Path -LiteralPath $env:ZED_CONPTY_PACKAGE)) {
            $uri = "https://github.com/microsoft/terminal/releases/download/v1.25.3131.0/$package"
            Invoke-WebRequest -Uri $uri -OutFile $env:ZED_CONPTY_PACKAGE
        }
    }
    $env:ZED_CONPTY_PACKAGE = (Resolve-Path -LiteralPath $env:ZED_CONPTY_PACKAGE).Path
    if ((Get-FileHash -LiteralPath $env:ZED_CONPTY_PACKAGE).Hash -ne $digest) {
        throw "Invalid SHA-256 for $env:ZED_CONPTY_PACKAGE. Replace it with $package."
    }

    & "$PSScriptRoot/generate-licenses.ps1"
    cargo --config .cargo/bundle-config.toml build --release --locked --package zed --package cli --target $target
    if ((git rev-parse --verify HEAD) -ne $env:ZED_COMMIT_SHA -or (git status --porcelain)) {
        throw 'The checkout changed while building Zed Math.'
    }

    $name = "Zed-Math-$version-$Architecture-$($env:ZED_COMMIT_SHA.Substring(0, 12))"
    $installer = Join-Path $output "$name.exe"
    & $compiler "/DVersion=$version" "/DCommit=$env:ZED_COMMIT_SHA" "/DBinaries=$binaries" `
        "/O$output" "/F$name" "crates/zed/resources/windows/zed-math.iss"
    if ($env:GITHUB_ENV) {
        Add-Content -LiteralPath $env:GITHUB_ENV -Value "SETUP_PATH=$installer" -Encoding utf8
    }
    $record = [ordered]@{
        installer = "$name.exe"
        target = $target
        version = $version
        commit = $env:ZED_COMMIT_SHA
        rustc = (rustc --version)
        cargo_lock_sha256 = (Get-FileHash -LiteralPath 'Cargo.lock').Hash
        conpty_sha256 = $digest
        editor_sha256 = (Get-FileHash -LiteralPath "$binaries\zed.exe").Hash
        cli_sha256 = (Get-FileHash -LiteralPath "$binaries\cli.exe").Hash
        sha256 = (Get-FileHash -LiteralPath $installer).Hash
        signature = (Get-AuthenticodeSignature -LiteralPath $installer).Status.ToString()
    }
    $record | ConvertTo-Json | Tee-Object -FilePath "$installer.json"
    if ($Install) { Start-Process -FilePath $installer }
}

Push-Location -LiteralPath "$PSScriptRoot/.."
try {
    Build-ZedMathInstaller
} finally {
    Pop-Location
}
