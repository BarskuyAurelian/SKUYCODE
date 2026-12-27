; SKUYCODE Windows installer (Inno Setup 6).
; Packages the staged portable build in target\SKUYCODE produced by
; Build-SKUYCODE.ps1. Keep AppVersion and OutputBaseFilename in sync with
; apps\desktop\src\skuycode\version.rs and Build-SKUYCODE.ps1.

[Setup]
AppId=SKUYCODE
AppName=SKUYCODE
AppVersion=1.9.0
AppVerName=SKUYCODE 1.9.0
AppPublisher=BarskuyAurelian
AppPublisherURL=https://github.com/BarskuyAurelian/SKUYCODE
AppSupportURL=https://github.com/BarskuyAurelian/SKUYCODE
AppUpdatesURL=https://github.com/BarskuyAurelian/SKUYCODE/releases/latest
DefaultDirName={localappdata}\Programs\SKUYCODE
DefaultGroupName=SKUYCODE
DisableProgramGroupPage=yes
OutputDir=userdesktop
OutputBaseFilename=SKUYCODE-Setup-1.9.0
SetupIconFile=apps\desktop\assets\icon.ico
UninstallDisplayIcon={app}\SKUYCODE.exe
UninstallDisplayName=SKUYCODE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
UsePreviousAppDir=yes
VersionInfoVersion=1.9.0.0
VersionInfoProductName=SKUYCODE
VersionInfoDescription=SKUYCODE Setup
VersionInfoCompany=BarskuyAurelian

[Files]
; Copies the complete staged build: SKUYCODE.exe, SKUYCODE Connect.exe,
; opencode-cli.exe, gh.exe, Browser\, Bundled\, licenses and docs.
Source: "target\SKUYCODE\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\SKUYCODE"; Filename: "{app}\SKUYCODE.exe"; WorkingDir: "{app}"; IconFilename: "{app}\SKUYCODE.exe"
Name: "{autodesktop}\SKUYCODE"; Filename: "{app}\SKUYCODE.exe"; WorkingDir: "{app}"; IconFilename: "{app}\SKUYCODE.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Buat shortcut di Desktop"; GroupDescription: "Opsi tambahan:"

[Run]
Filename: "{app}\SKUYCODE.exe"; WorkingDir: "{app}"; Description: "Jalankan SKUYCODE sekarang"; Flags: nowait postinstall skipifsilent
