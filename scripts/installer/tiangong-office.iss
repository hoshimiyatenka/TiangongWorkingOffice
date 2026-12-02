; A6: Windows installer for the Tiangong Office desktop application.
;
; This script packages a prepared distribution directory. It does not build the
; application: the GUI binary and every DLL it needs must already sit in
; SourceDir, because a Rust GUI build may ship runtime libraries beside the
; executable and this installer copies the directory as it is.
;
; Compile with scripts/installer/build-gui-installer.ps1, which resolves the
; Inno Setup compiler, reads the workspace version and passes the defines:
;   ISCC.exe /DAppVersion=0.1.0 /DVersionQuad=0.1.0.0 ^
;            /DSourceDir=<payload> /DAppExe=tiangong-office.exe tiangong-office.iss
;
; Design decisions:
; - Per-user install by default (PrivilegesRequired=lowest). An alpha that
;   writes only to the user profile does not need an elevation prompt, and a
;   per-user uninstall can be exercised on a clean VM without admin rights.
; - One AppId across versions, so installing a newer build upgrades in place and
;   keeps the chosen directory. Version info is written into the setup
;   executable, not only into the Add/Remove entry.
; - Unsigned. No code-signing certificate exists for this project; SmartScreen
;   will warn on first run. Do not remove this note without adding signing.
; - File associations are deliberately not registered. Repointing .docx at an
;   0.1.0 alpha is a user decision, not an installer default.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef VersionQuad
  #define VersionQuad "0.1.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\target\release"
#endif
#ifndef AppExe
  #define AppExe "tiangong-office.exe"
#endif

#define AppName "Tiangong Office"
#define AppPublisher "hoshimiyatenka"
#define AppUrl "https://github.com/hoshimiyatenka/TiangongWorkingOffice"
#define LogDir "{userappdata}\Tiangong Office\logs"

[Setup]
AppId={{9C4B1E62-7D35-4A18-8E0F-3B52C9D4A6E1}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases
VersionInfoVersion={#VersionQuad}
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} Setup
VersionInfoProductName={#AppName}
VersionInfoProductVersion={#AppVersion}
DefaultDirName={autopf}\Tiangong Office
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\{#AppExe}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; The 0.1.0-alpha release statement covers Windows 11 x64 only.
MinVersion=10.0.22000
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
OutputDir=dist
OutputBaseFilename=tiangong-office-{#AppVersion}-setup
SetupIconFile=tiangong-office.ico
LicenseFile=..\..\LICENSE
; No CloseApplications: the application does not define an AppMutex yet, so
; Inno cannot reliably detect a running instance. Wire both together when the
; desktop crate lands.

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Dirs]
; The agreed location for logs and crash reports. The application creates the
; files; the installer only guarantees the directory exists after install.
Name: "{#LogDir}"

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "Start {#AppName}"; Flags: nowait postinstall skipifsilent unchecked

[UninstallDelete]
; Logs and crash reports stay behind on uninstall: they are user data that may
; still be needed to report a defect.
Type: filesandordirs; Name: "{app}"
