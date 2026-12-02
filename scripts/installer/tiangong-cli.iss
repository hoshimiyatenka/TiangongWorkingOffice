; A6 spike: minimal Inno Setup packaging script for the tiangong CLI.
; Produces a per-user Windows installer plus an uninstall entry, so the
; "install -> start -> open/save a sample -> uninstall" loop can be exercised
; on a clean Windows 11 VM. Code signing is intentionally out of scope here:
; no certificate exists on this machine and unsigned installers are expected.
#define AppName "Tiangong Office"
#define AppVersion "0.1.0"
#define AppPublisher "hoshimiyatenka"
#define AppExe "tiangong.exe"

[Setup]
AppId={{6E2F1A54-9C3B-4E27-9D5A-2B6C4F51A7D3}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={autopf}\TiangongOffice
DefaultGroupName={#AppName}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
OutputDir=dist
OutputBaseFilename=tiangong-office-{#AppVersion}-setup
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Unsigned by design for this spike: no code-signing certificate is available.

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "addtopath"; Description: "Add the tiangong CLI to PATH"; GroupDescription: "Options:"; Flags: unchecked

[Files]
Source: "..\..\target\release\tiangong.exe"; DestDir: "{app}\bin"; Flags: ignoreversion

[Icons]
Name: "{group}\Tiangong CLI"; Filename: "{app}\bin\{#AppExe}"

[Run]
Filename: "{app}\bin\{#AppExe}"; Parameters: ""; Description: "Show the Tiangong CLI"; Flags: postinstall nowait skipifsilent

[Code]
var
  AddToPath: Boolean;

procedure CurStepChanged(CurStep: TSetupStep);
var
  OldPath: String;
  NewPath: String;
begin
  if CurStep = ssPostInstall then
  begin
    AddToPath := WizardIsTaskSelected('addtopath');
    if AddToPath then
    begin
      OldPath := ExpandConstant('{registry:HKEY_CURRENT_USER\Environment,PATH|}');
      NewPath := ExpandConstant('{app}\bin');
      if Pos(UpperCase(NewPath), UpperCase(OldPath)) = 0 then
      begin
        if (OldPath <> '') and (OldPath[Length(OldPath)] <> ';') then
          NewPath := NewPath + ';' + OldPath;
        RegWriteStringValue(HKEY_CURRENT_USER, 'Environment', 'PATH', NewPath);
      end;
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  OldPath: String;
  NewPath: String;
  BinDir: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    OldPath := ExpandConstant('{registry:HKEY_CURRENT_USER\Environment,PATH|}');
    BinDir := ExpandConstant('{app}\bin');
    NewPath := OldPath;
    if Pos(UpperCase(BinDir), UpperCase(NewPath)) > 0 then
    begin
      StringChangeEx(NewPath, BinDir + ';', '', True);
      StringChangeEx(NewPath, BinDir, '', True);
      RegWriteStringValue(HKEY_CURRENT_USER, 'Environment', 'PATH', NewPath);
    end;
  end;
end;
