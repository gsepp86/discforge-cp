; Installer di Discforge CP per Windows (Inno Setup 6)
; Compilare dalla radice del repository:
;   ISCC.exe installer\discforge-cp.iss

#define MyAppName "Discforge CP"
#define MyAppVersion "1.2.0"
#define MyAppPublisher "Discforge CP"
#define MyAppExeName "discforge-cp.exe"
; Cartella del repository: lo script sta in installer\.
#define Radice AddBackslash(SourcePath) + ".."

[Setup]
AppId={{7B1C4B58-7E2F-4F5B-9E2A-3C1F6D0A5B41}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
SourceDir={#Radice}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
SetupIconFile={#Radice}\assets\discforge.ico
OutputDir={#Radice}\dist
OutputBaseFilename=DiscforgeCP-{#MyAppVersion}-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
DisableProgramGroupPage=yes

[Languages]
Name: "italian"; MessagesFile: "compiler:Languages\Italian.isl"

[Tasks]
Name: "desktopicon"; Description: "Crea un'icona sul desktop"; GroupDescription: "Icone:"; Flags: unchecked

[Files]
Source: "{#Radice}\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Radice}\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\Disinstalla {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Avvia {#MyAppName}"; Flags: nowait postinstall skipifsilent
