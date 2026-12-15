; Inno Setup script for WeBeep Sync (per-user install, no admin rights).
; Build: packaging\windows\build.ps1  (or: iscc /DAppVersion=1.0.0 packaging\windows\webeep-sync.iss)
#ifndef AppVersion
  #define AppVersion "1.0.0"
#endif

[Setup]
AppId={{6F3C2B1E-7C2A-4D3B-9B8E-3A1F0C5E9D21}
AppName=WeBeep Sync
AppVersion={#AppVersion}
AppPublisher=Oblaxx
AppPublisherURL=https://github.com/Oblaxx/webeep-sync-rs
DefaultDirName={localappdata}\Programs\WeBeep Sync
DefaultGroupName=WeBeep Sync
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\..\target\windows
OutputBaseFilename=WeBeep.Sync.Windows.Setup
SetupIconFile=..\icons\icon.ico
UninstallDisplayIcon={app}\webeep-sync.exe
LicenseFile=..\..\LICENSE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible arm64
ArchitecturesInstallIn64BitMode=x64compatible arm64

[Languages]
Name: "it"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "..\..\target\release\webeep-sync.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
; The login window uses Microsoft Edge WebView2, preinstalled on Windows 10 (21H2+) and 11.
; For older systems ship the evergreen bootstrapper next to this script:
Source: "MicrosoftEdgeWebview2Setup.exe"; DestDir: "{tmp}"; Flags: deleteafterinstall skipifsourcedoesntexist

[Icons]
Name: "{group}\WeBeep Sync"; Filename: "{app}\webeep-sync.exe"; AppUserModelID: "io.github.webeep-sync-rs"
Name: "{userdesktop}\WeBeep Sync"; Filename: "{app}\webeep-sync.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Run]
Filename: "{tmp}\MicrosoftEdgeWebview2Setup.exe"; Parameters: "/silent /install"; Check: NeedsWebView2; Flags: skipifdoesntexist
Filename: "{app}\webeep-sync.exe"; Description: "{cm:LaunchProgram,WeBeep Sync}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "taskkill"; Parameters: "/IM webeep-sync.exe /F"; Flags: runhidden; RunOnceId: "KillApp"

[Code]
function NeedsWebView2(): Boolean;
var Version: String;
begin
  Result := not (RegQueryStringValue(HKLM, 'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', Version)
    or RegQueryStringValue(HKCU, 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', Version));
end;
