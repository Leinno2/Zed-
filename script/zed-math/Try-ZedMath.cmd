@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "root=H:\temp\Zed-test"
set "pwsh=%root%\tools\pwsh\pwsh.exe"
if not exist "%pwsh%" goto :missing
set "TEMP=%root%\temp"
set "TMP=%TEMP%"
set "TMPDIR=%TEMP%"
set "DOTNET_CLI_HOME=%root%\cache\dotnet"
set "DOTNET_CLI_TELEMETRY_OPTOUT=1"
set "PSModuleAnalysisCachePath=%root%\cache\powershell\ModuleAnalysisCache"
set "POWERSHELL_TELEMETRY_OPTOUT=1"
set "POWERSHELL_UPDATECHECK=Off"
set "USERPROFILE=%root%\profiles\home"
set "HOME=%USERPROFILE%"
set "HOMEDRIVE=H:"
set "HOMEPATH=\temp\Zed-test\profiles\home"
set "APPDATA=%USERPROFILE%\AppData\Roaming"
set "LOCALAPPDATA=%USERPROFILE%\AppData\Local"
"%pwsh%" -NoLogo -NoProfile -File "%~dp0Try-ZedMath.ps1" -PromptForService
if errorlevel 1 goto :failed
exit /b 0
:missing
echo PowerShell 7 is missing at "%pwsh%".
:failed
echo Zed Math could not start. See ZED_MATH_PLUGINS.md.
pause
exit /b 1
