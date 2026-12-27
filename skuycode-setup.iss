[Setup]
AppName=SKUYCODE
AppVersion=1.9.0
AppPublisher=BarskuyAurelian
AppPublisherURL=https://github.com/BarskuyAurelian/SKUYCODE
DefaultDirName={localappdata}\Programs\SKUYCODE
DefaultGroupName=SKUYCODE
OutputDir=userdesktop
OutputBaseFilename=SKUYCODE-Setup-1.9.0
SetupIconFile=apps\desktop\assets\icon.ico
Compression=lzma2
SolidCompression=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Files]
Source: "target\SKUYCODE\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\SKUYCODE"; Filename: "{app}\SKUYCODE.exe"
Name: "{autodesktop}\SKUYCODE"; Filename: "{app}\SKUYCODE.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Buat shortcut di Desktop"; GroupDescription: "Opsi tambahan:"

[Run]
Filename: "{app}\SKUYCODE.exe"; Description: "Jalankan SKUYCODE sekarang"; Flags: nowait postinstall skipifsilent