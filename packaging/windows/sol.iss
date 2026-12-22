; Per-user Sol installer, built by release.ps1:
;   iscc /DVersion=0.0.2 /DBinDir=..\..\target\release /DOutputDir=..\..\dist sol.iss
; Sol's self-update runs the same installer with /VERYSILENT.

#ifndef Version
  #error Pass the version: /DVersion=x.y.z
#endif
#ifndef BinDir
  #define BinDir "..\..\target\release"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
; Never change AppId: it is how an update finds the installed Sol.
AppId={{C3FA905C-5AE9-481F-AD96-769EDCD99589}
AppName=Sol
AppVersion={#Version}
AppPublisher=Danjo Lab
AppPublisherURL=https://github.com/danjolabs/sol
VersionInfoVersion={#Version}
PrivilegesRequired=lowest
DefaultDirName={userpf}\Sol
DisableProgramGroupPage=yes
DisableDirPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=sol-{#Version}-setup
UninstallDisplayIcon={app}\sol.exe
UninstallDisplayName=Sol
; Sol is asked to quit through its control pipe instead (see [Code]).
CloseApplications=no

[Files]
Source: "{#BinDir}\sol.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\sol-url.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Sol"; Filename: "{app}\sol.exe"

; The same value Sol writes when it starts, so the two never fight over it.
[Registry]
Root: HKCU; Subkey: "Software\Classes\sol"; ValueType: string; ValueName: ""; ValueData: "URL:Sol"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\sol"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\sol\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\sol-url.exe"" ""%1"""
; Sol's Settings write this value; uninstalling removes it.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Sol"; Flags: dontcreatekey uninsdeletevalue

[Run]
Filename: "{app}\sol.exe"; Description: "Start Sol"; Flags: nowait postinstall skipifsilent
; A self-update is silent: start the new Sol in place of the one that ran it.
Filename: "{app}\sol.exe"; Flags: nowait skipifnotsilent

[Code]
// Asks a running Sol to quit, then waits until its exe can be deleted, which
// Windows refuses while it runs. Without a running Sol the request just fails.
function QuitSol(): Boolean;
var
  Exe: String;
  ResultCode, I: Integer;
begin
  Exe := ExpandConstant('{app}\sol.exe');
  Result := True;
  if not FileExists(Exe) then
    Exit;
  Exec(Exe, '--sol app/quit', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  for I := 1 to 100 do
  begin
    if DeleteFile(Exe) then
      Exit;
    Sleep(100);
  end;
  Result := False;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  if not QuitSol() then
    Result := 'Sol is still running. Quit it from the tray icon, then try again.';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    QuitSol();
end;
