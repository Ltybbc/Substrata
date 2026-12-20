; Substrata — Inno Setup 6 Release Installer
#define MyAppName "Substrata"
#define MyAppVersion "1.0.0"
#define MyAppPublisher "Substrata Project"
#define MyAppExeName "control-center.exe"
#define MyDaemonExeName "core-daemon.exe"

[Setup]
AppId={{7B2E8C4A-9D1F-4B6E-8A3C-5F0D2E7B1C9A}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
OutputDir=..\dist-release
OutputBaseFilename=Substrata-Setup-{#MyAppVersion}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
CloseApplications=yes
UninstallDisplayIcon={app}\{#MyAppExeName}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "autostart"; Description: "Launch Substrata with Windows"; Flags: unchecked

[Files]
Source: "..\target\release\core-daemon.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\renderer-native.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\control-center.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\crates\shared-protocol\assets\shaders\*"; DestDir: "{app}\assets\shaders"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\Uninstall {#MyAppName}"; Filename: "{uninstallexe}"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Substrata"; ValueData: """{app}\{#MyDaemonExeName}"""; Tasks: autostart; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Launch {#MyAppName}"; Flags: nowait postinstall skipifsilent

[Code]
procedure StopSubstrataProcesses();
var
  ResultCode: Integer;
begin
  Exec('taskkill.exe', '/F /IM control-center.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/F /IM renderer-native.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/F /IM core-daemon.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopSubstrataProcesses();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  StopSubstrataProcesses();
  Result := True;
end;
