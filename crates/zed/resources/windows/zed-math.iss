#define AppUserId "Leinno2.ZedMath"
#define Editor "ZedMath.exe"
#define Application "Software\Classes\Applications\" + Editor
#define Capabilities "Software\Leinno2\ZedMath\Capabilities"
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
ChangesAssociations=yes
SetupIconFile=app-icon-dev.ico
UninstallDisplayIcon={app}\{#Editor}
WizardStyle=modern
Compression=lzma
SolidCompression=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "simplifiedChinese"; MessagesFile: "messages\Default.zh-cn.isl"

[CustomMessages]
english.ChooseEmptyDir=Please choose an empty folder or the existing Zed Math installation folder.
simplifiedChinese.ChooseEmptyDir=请选择空文件夹或已有的 Zed Math 安装目录。
english.EditorDescription=Edit text, source code and Markdown with math preview and PDF export.
simplifiedChinese.EditorDescription=编辑文本、代码和 Markdown，支持公式预览和 PDF 导出。
english.DocumentType=%1 File
simplifiedChinese.DocumentType=%1 文件
english.OpenWithZedMath=Open with Zed Math
simplifiedChinese.OpenWithZedMath=使用 Zed Math 打开
english.ChooseDefaults=Choose file types for Zed Math in Windows Default apps
simplifiedChinese.ChooseDefaults=打开 Windows“默认应用”设置，选择用 Zed Math 打开的文件类型

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Binaries}\zed.exe"; DestDir: "{app}"; DestName: "{#Editor}"; Flags: ignoreversion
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
Name: "{group}\Zed Math"; Filename: "{app}\{#Editor}"; AppUserModelID: "{#AppUserId}"
Name: "{userdesktop}\Zed Math"; Filename: "{app}\{#Editor}"; Tasks: desktopicon; AppUserModelID: "{#AppUserId}"

[Registry]
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\{#AppUserId}"; ValueType: string; ValueName: "DisplayName"; ValueData: "Zed Math"; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Zed Math"; ValueData: "{#Capabilities}"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Leinno2"; Flags: uninsdeletekeyifempty; Check: MissingUserKey('Software\Leinno2')
Root: HKCU; Subkey: "Software\Leinno2\ZedMath"; Flags: uninsdeletekeyifempty; Check: MissingUserKey('Software\Leinno2\ZedMath')
Root: HKCU; Subkey: "{#Capabilities}"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Zed Math"; Flags: uninsdeletekey
Root: HKCU; Subkey: "{#Capabilities}"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "{cm:EditorDescription}"
Root: HKCU; Subkey: "{#Capabilities}"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: """{app}\{#Editor}"",0"

Root: HKCU; Subkey: "{#Application}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Zed Math"; Flags: uninsdeletekey
Root: HKCU; Subkey: "{#Application}\DefaultIcon"; ValueType: string; ValueData: """{app}\{#Editor}"",0"
Root: HKCU; Subkey: "{#Application}\shell\open\command"; ValueType: string; ValueData: """{app}\{#Editor}"" -- ""%1"""

#define Extensions \
  "md markdown mdx mdown mdoc mdtext mdtxt mdwn mkd mkdn qmd rmd rst txt text log org adoc asciidoc " + \
  "tex latex ltx cls sty bib bbl bst dtx typ ipynb csv tsv " + \
  "json jsonc json5 jsonl toml yaml yml xml xsd xsl xslt dtd plist ini cfg conf config properties env " + \
  "editorconfig gitignore gitattributes gitconfig gitmodules dockerignore npmignore prettierrc eslintrc " + \
  "c h cc hh cpp hpp cxx hxx c++ h++ inl cu cuh m mm cs csx fs fsx fsi vb csproj fsproj sln asm s " + \
  "rs go zig swift java kt kts scala groovy gradle dart lua rb php pl pm r jl py pyw pyi pyx sql " + \
  "html htm xhtml svg css scss sass less js mjs cjs jsx ts mts cts tsx vue svelte astro hbs handlebars " + \
  "sh bash zsh fish bashrc bash_profile zshrc profile ps1 psd1 psm1 " + \
  "diff patch cmake mk makefile dockerfile containerfile code-workspace proto graphql gql wat nix " + \
  "ex exs erl hrl clj cljs edn hs ml mli el lisp vim vhdl v sv sol f f90 pas"

#sub RegisterFileType
  #define Ext Copy(Remaining, 1, Pos(" ", Remaining) - 1)
  #define ProgId AppUserId + "." + StringChange(StringChange(Ext, "+", "Plus"), "-", "")
Root: HKCU; Subkey: "{#Capabilities}\FileAssociations"; ValueType: string; ValueName: ".{#Ext}"; ValueData: "{#ProgId}"
Root: HKCU; Subkey: "{#Application}\SupportedTypes"; ValueType: string; ValueName: ".{#Ext}"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\.{#Ext}"; Flags: uninsdeletekeyifempty; Check: MissingUserKey('Software\Classes\.{#Ext}')
Root: HKCU; Subkey: "Software\Classes\.{#Ext}\OpenWithProgids"; ValueType: string; ValueName: "{#ProgId}"; ValueData: ""; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\{#ProgId}"; ValueType: string; ValueData: "{cm:DocumentType,{#UpperCase(Ext)}}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\{#ProgId}"; ValueType: string; ValueName: "AppUserModelID"; ValueData: "{#AppUserId}"
Root: HKCU; Subkey: "Software\Classes\{#ProgId}\DefaultIcon"; ValueType: string; ValueData: """{app}\{#Editor}"",0"
Root: HKCU; Subkey: "Software\Classes\{#ProgId}\shell\open\command"; ValueType: string; ValueData: """{app}\{#Editor}"" -- ""%1"""
#endsub
#define public Remaining
#for {Remaining = Extensions + " "; Len(Remaining) > 0; Remaining = Copy(Remaining, Pos(" ", Remaining) + 1)} RegisterFileType

; A quoted drive root would end in a backslash that escapes the closing quote.
#dim public ShellTargets[3] {"*", "Directory", "Directory\Background"}
#dim public Parameters[3] {"%1", "%1\.", "%V\."}
#sub RegisterVerb
  #define Verb "Software\Classes\" + ShellTargets[Index] + "\shell\" + AppUserId
Root: HKCU; Subkey: "{#Verb}"; ValueType: string; ValueData: "{cm:OpenWithZedMath}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "{#Verb}"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\{#Editor}"",0"
Root: HKCU; Subkey: "{#Verb}\command"; ValueType: string; ValueData: """{app}\{#Editor}"" -- ""{#Parameters[Index]}"""
#endsub
#define public Index
#for {Index = 0; Index < DimOf(ShellTargets); Index++} RegisterVerb

[Run]
Filename: "{app}\{#Editor}"; Description: "{cm:LaunchProgram,Zed Math}"; Flags: nowait postinstall skipifsilent
Filename: "{code:DefaultAppsUrl}"; Description: "{cm:ChooseDefaults}"; Flags: shellexec nowait postinstall unchecked skipifsilent

[Code]
var
  LegacyEditor: String;

function MissingUserKey(Key: String): Boolean;
begin
  Result := not RegKeyExists(HKCU, Key);
end;

function DefaultAppsUrl(Param: String): String;
begin
  Result := 'ms-settings:defaultapps';
  if GetWindowsVersion >= $0A0055F0 then
    Result := Result + '?registeredAppUser=Zed%20Math';
end;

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
  LegacyEditor := '';
  Directory := ExpandConstant('{app}');
  if (CompareText(Directory, GetPreviousData('InstallDir', '')) = 0) and
     FileExists(AddBackslash(Directory) + 'Zed-Math-licenses.md') then
  begin
    LegacyEditor := AddBackslash(Directory) + 'Zed.exe';
    Exit;
  end;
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

procedure CurStepChanged(CurStep: TSetupStep);
var
  Digest: String;
begin
  if (CurStep <> ssPostInstall) or (LegacyEditor = '') or not FileExists(LegacyEditor) then
    Exit;
  { Official Zed uses the old filename too. Only the editor hashes from
    the 1.34.0 and 1.34.1 personal installers identify files we can retire. }
  try
    Digest := Uppercase(GetSHA256OfFile(LegacyEditor));
    if (Digest = 'F1985716158AE9BDA34162C1BE87CFE784238F6B54410D2CE49CE0F29C27D7C6') or
       (Digest = '1FA6E9D5C41F338CAC31D6A0D9A14CA64525EC46E1893B81C9DEF9C963B338B4') then
      if not DeleteFile(LegacyEditor) then
        Log('Could not remove the previous Zed Math editor at ' + LegacyEditor);
  except
    Log('Keeping the previous executable: ' + GetExceptionMessage);
  end;
end;
