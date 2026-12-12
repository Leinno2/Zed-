#define AppUserId "Leinno2.ZedMath"
#define Repository "https://github.com/Leinno2/Zed-"

[Setup]
AppId={{3C71D254-A4EA-4548-A506-3F8CE93CDB26}
AppName=Zed Math
AppVersion={#Version}
AppPublisher=Leinno2
AppPublisherURL={#Repository}
AppSupportURL={#Repository}/tree/{#Commit}
VersionInfoVersion={#Version}
VersionInfoDescription=Zed Math Setup ({#Commit})
DefaultDirName={localappdata}\Programs\Zed Math
DefaultGroupName=Zed Math
DisableProgramGroupPage=yes
AllowNoIcons=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.16299
AppMutex=Local\ZedMathInstallerRunning
SetupMutex=Zed-Math-Editor-Setup
CloseApplications=no
SetupIconFile=app-icon-dev.ico
UninstallDisplayIcon={app}\Zed.exe
WizardStyle=modern
Compression=lzma
SolidCompression=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "simplifiedChinese"; MessagesFile: "messages\Default.zh-cn.isl"

[CustomMessages]
english.ChooseEmptyDir=Please choose an empty folder or the existing Zed Math installation folder.
simplifiedChinese.ChooseEmptyDir=请选择空文件夹或已有的 Zed Math 安装目录。

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Binaries}\zed.exe"; DestDir: "{app}"; DestName: "Zed.exe"; Flags: ignoreversion
Source: "{#Binaries}\cli.exe"; DestDir: "{app}\bin"; DestName: "zed.exe"; Flags: ignoreversion
Source: "zed.sh"; DestDir: "{app}\bin"; DestName: "zed"; Flags: ignoreversion
Source: "{#Binaries}\conpty.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Binaries}\x64\OpenConsole.exe"; DestDir: "{app}\x64"; Flags: ignoreversion
Source: "{#Binaries}\arm64\OpenConsole.exe"; DestDir: "{app}\arm64"; Flags: ignoreversion
Source: "..\..\..\..\LICENSE-GPL"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\..\..\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\..\markdown\fonts\OFL.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\..\..\assets\licenses.md"; DestDir: "{app}"; DestName: "Zed-Math-licenses.md"; Flags: ignoreversion

[Icons]
Name: "{group}\Zed Math"; Filename: "{app}\Zed.exe"; AppUserModelID: "{#AppUserId}"
Name: "{userdesktop}\Zed Math"; Filename: "{app}\Zed.exe"; Tasks: desktopicon; AppUserModelID: "{#AppUserId}"

[Registry]
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\{#AppUserId}"; ValueType: string; ValueName: "DisplayName"; ValueData: "Zed Math"; Flags: uninsdeletevalue uninsdeletekeyifempty

[Run]
Filename: "{app}\Zed.exe"; Description: "{cm:LaunchProgram,Zed Math}"; Flags: nowait postinstall skipifsilent

[Code]
procedure RegisterPreviousData(PreviousDataKey: Integer);
begin
  SetPreviousData(PreviousDataKey, 'InstallDir', ExpandConstant('{app}'));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Directory: String;
  Entry: TFindRec;
begin
  Result := '';
  Directory := ExpandConstant('{app}');
  if (CompareText(Directory, GetPreviousData('InstallDir', '')) = 0) and
     FileExists(AddBackslash(Directory) + 'Zed-Math-licenses.md') then
    Exit;
  if FindFirst(AddBackslash(Directory) + '*', Entry) then
  begin
    try
      repeat
        if (Entry.Name <> '.') and (Entry.Name <> '..') then
        begin
          Result := CustomMessage('ChooseEmptyDir');
          Exit;
        end;
      until not FindNext(Entry);
    finally
      FindClose(Entry);
    end;
  end;
end;
