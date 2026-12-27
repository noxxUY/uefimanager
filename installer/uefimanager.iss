; Built by installer/build.ps1, which passes the version.
#ifndef Version
  #error Run installer/build.ps1
#endif

[Setup]
AppId={{6C0B4F0E-6B0A-4C39-9D0B-5A7F2C1E8D34}
AppName=uefimanager
AppVersion={#Version}
AppVerName=uefimanager {#Version}
AppPublisher=noxxUY
AppPublisherURL=https://github.com/noxxUY/uefimanager
AppSupportURL=https://github.com/noxxUY/uefimanager/issues
VersionInfoVersion={#Version}
DefaultDirName={autopf}\uefimanager
DisableProgramGroupPage=yes
DisableDirPage=auto
; The app runs as administrator, so only administrators may replace its files.
PrivilegesRequired=admin
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0
WizardStyle=modern dynamic
SetupIconFile=..\assets\app.ico
UninstallDisplayIcon={app}\uefimanager.exe
OutputDir=..\target\dist
OutputBaseFilename=uefimanager-{#Version}-setup
Compression=lzma2/max
SolidCompression=yes

[Tasks]
Name: desktopicon; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "..\target\dist\uefimanager.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\uefimanager"; Filename: "{app}\uefimanager.exe"
Name: "{autodesktop}\uefimanager"; Filename: "{app}\uefimanager.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\uefimanager.exe"; Description: "Open uefimanager"; Flags: nowait postinstall skipifsilent
