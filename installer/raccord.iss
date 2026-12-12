; Raccord installer (Inno Setup): Raccord and ffmpeg in one folder, for the current user, so Windows
; asks for no administrator rights and setup asks no question. Built by .github/workflows/release.yml,
; which puts the files in dist\app first.
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{8E3B6C1D-4F2A-4B7E-9C55-1D0A7E64F3B2}
AppName=Raccord
AppVersion={#AppVersion}
AppPublisher=Ven0os
AppPublisherURL=https://github.com/Ven0os/raccord
DefaultDirName={autopf}\Raccord
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DisableWelcomePage=yes
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
WizardStyle=modern
UninstallDisplayIcon={app}\Raccord.exe
SetupIconFile=..\assets\raccord.ico
OutputDir=..\dist
OutputBaseFilename=Raccord-Setup
Compression=lzma2/max
SolidCompression=yes

[Languages]
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[Files]
Source: "..\dist\app\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Raccord"; Filename: "{app}\Raccord.exe"
Name: "{autodesktop}\Raccord"; Filename: "{app}\Raccord.exe"

[Run]
Filename: "{app}\Raccord.exe"; Description: "{cm:LaunchProgram,Raccord}"; Flags: nowait postinstall skipifsilent
