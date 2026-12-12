$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$CARGO_ABOUT_VERSION="0.8.2"
$outputFile=$args[0] ? $args[0] : "$(Get-Location)/assets/licenses.md"
$templateFile="script/licenses/template.md.hbs"

$needsInstall = $false
try {
    $versionOutput = cargo about --version
    if ($versionOutput -ne "cargo-about $CARGO_ABOUT_VERSION") {
        $needsInstall = $true
    } else {
        Write-Host "cargo-about@$CARGO_ABOUT_VERSION is already installed"
    }
} catch {
    $needsInstall = $true
}

if ($needsInstall) {
    Write-Host "Installing cargo-about@$CARGO_ABOUT_VERSION..."
    cargo install --locked "cargo-about@$CARGO_ABOUT_VERSION"
}

Write-Host "Generating cargo licenses"

$codeLicenses = New-TemporaryFile
try {
    # cargo-about refuses stdout under PowerShell and truncates its output file.
    $arguments = @('about', 'generate', '--locked', '-c', 'script/licenses/zed-licenses.toml', $templateFile, '-o', $codeLicenses.FullName)
    if (-not $env:ALLOW_MISSING_LICENSES) { $arguments += '--fail' }
    if ($env:CARGO_NET_OFFLINE -eq 'true') { $arguments += '--offline' }
    cargo @arguments
    $licenses = @(
        "# ###### THEME LICENSES ######"
        Get-Content -Raw -LiteralPath assets/themes/LICENSES
        "# ###### ICON LICENSES ######"
        Get-Content -Raw -LiteralPath assets/icons/LICENSES
        "# ###### FORMULA FONT LICENSES ######"
        Get-Content -Raw -LiteralPath crates/markdown/fonts/OFL.txt
        "# ###### CODE LICENSES ######"
        [Net.WebUtility]::HtmlDecode((Get-Content -Raw -LiteralPath $codeLicenses.FullName))
    ) -join "`n`n"
    Set-Content -LiteralPath $outputFile -Value $licenses -Encoding utf8
} finally {
    Remove-Item -LiteralPath $codeLicenses.FullName
}

Write-Host "generate-licenses completed. See $outputFile"
