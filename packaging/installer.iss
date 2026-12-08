; Instalador do VMS Lite (Inno Setup 6).
; Antes de compilar: `cargo build --release` e ffmpeg.exe + ffprobe.exe em
; packaging\ffmpeg\ (o CI faz isso sozinho). Depois:
;   ISCC /DAppVersion=1.4.0 packaging\installer.iss

#ifndef AppVersion
  #define AppVersion "1.4.0"
#endif

[Setup]
AppId={{7B0E3C52-4C0B-4C57-9E55-2A6D7F1B9C41}
AppName=VMS Lite
AppVersion={#AppVersion}
AppPublisher=dante-ernande
AppPublisherURL=https://github.com/dante-ernande/VMS-Lite-alternative
DefaultDirName={autopf}\VMS Lite
DefaultGroupName=VMS Lite
DisableProgramGroupPage=yes
; instala só para o usuário atual, sem pedir administrador
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile=..\LICENSE
OutputDir=output
OutputBaseFilename=VMSLite-{#AppVersion}-setup
UninstallDisplayIcon={app}\vms-lite.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "pt"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\target\release\vms-lite.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "ffmpeg\ffmpeg.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "ffmpeg\ffprobe.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "ffmpeg\FFMPEG-LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\VMS Lite"; Filename: "{app}\vms-lite.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\VMS Lite"; Filename: "{app}\vms-lite.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Registry]
; remove o "iniciar com o Windows" (criado pelo app) ao desinstalar
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "VMS Lite"; ValueType: none; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\vms-lite.exe"; Description: "{cm:LaunchProgram,VMS Lite}"; Flags: nowait postinstall skipifsilent
