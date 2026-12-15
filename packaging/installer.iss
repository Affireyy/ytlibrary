; Inno Setup script. Build with:  iscc /DAppVersion=1.0.0 packaging\installer.iss
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{6B1D2C8E-4F0A-4E55-9C7B-1A2B3C4D5E6F}
AppName=YT Library
AppVersion={#AppVersion}
AppPublisher=YT Library
DefaultDirName={autopf}\YT Library
DefaultGroupName=YT Library
DisableProgramGroupPage=yes
OutputDir=..\dist
OutputBaseFilename=YT-Library-Setup-{#AppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
UninstallDisplayIcon={app}\ytlibrary.exe
ArchitecturesInstallIn64BitMode=x64compatible

[Files]
Source: "..\target\release\ytlibrary.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\YT Library"; Filename: "{app}\ytlibrary.exe"
Name: "{autodesktop}\YT Library"; Filename: "{app}\ytlibrary.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Run]
Filename: "{app}\ytlibrary.exe"; Description: "Launch YT Library"; Flags: nowait postinstall skipifsilent
