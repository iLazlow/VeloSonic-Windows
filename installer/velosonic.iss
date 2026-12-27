; Setup for the current Windows user, without administrator rights.
; Built by installer\build.ps1, which passes AppVersion.
;
; /DTestSetup gives a second, separate product (own folder, shortcut and uninstall entry,
; and it leaves the registry alone) to try the installer on a PC where VeloSonic is in use.

#ifndef AppVersion
  #error Build with installer\build.ps1
#endif
#define Build "..\target\setup\release"
#ifdef TestSetup
  #define Name "VeloSonic Setup Test"
  #define Id "{{3F1C7A52-0B8E-4C55-9C21-7D9E6A4B1F08}"
#else
  #define Name "VeloSonic"
  #define Id "{{8E0C6B1F-5A57-4E1B-9C3A-2D6F4B7A9E15}"
#endif

[Setup]
; Never change the AppId: updates find the installed copy through it.
AppId={#Id}
AppName={#Name}
AppVersion={#AppVersion}
AppVerName={#Name} {#AppVersion}
AppPublisher=iLazlow
DefaultDirName={localappdata}\Programs\{#Name}
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
SetupIconFile=..\crates\app\assets\velosonic.ico
UninstallDisplayIcon={app}\velosonic.exe
OutputDir=..\target\installer
OutputBaseFilename={#StringChange(Name, " ", "-")}-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; An update closes the running app, whose files would otherwise be locked.
CloseApplications=yes

[Languages]
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
; Listed by kind, so nothing else cargo leaves in the folder gets packed.
Source: "{#Build}\velosonic.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\target\setup\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Build}\*.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Build}\*.pri"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Build}\*.mui"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs
Source: "{#Build}\Microsoft.UI.Xaml\*"; DestDir: "{app}\Microsoft.UI.Xaml"; Flags: ignoreversion recursesubdirs

[Icons]
; The identity has to match the one the app sets, or the media controls show no name.
Name: "{userprograms}\{#Name}"; Filename: "{app}\velosonic.exe"; AppUserModelID: "VeloSonic.Rust"
Name: "{userdesktop}\{#Name}"; Filename: "{app}\velosonic.exe"; AppUserModelID: "VeloSonic.Rust"; Tasks: desktopicon

#ifndef TestSetup
[Registry]
; Written by the app itself; removed with it. Settings, downloads and the login stay.
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\VeloSonic.Rust"; Flags: dontcreatekey uninsdeletekey
; Opens velosonic:// links.
Root: HKCU; Subkey: "Software\Classes\velosonic"; ValueType: string; ValueData: "URL:VeloSonic"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\velosonic"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\velosonic\DefaultIcon"; ValueType: string; ValueData: "{app}\velosonic.exe,0"
Root: HKCU; Subkey: "Software\Classes\velosonic\shell\open\command"; ValueType: string; ValueData: """{app}\velosonic.exe"" ""%1"""
#endif

[Run]
Filename: "{app}\velosonic.exe"; Description: "{cm:LaunchProgram,{#Name}}"; Flags: nowait postinstall skipifsilent
; The app updates itself with a silent setup and /UPDATE=1, and wants to be back afterwards.
Filename: "{app}\velosonic.exe"; Flags: nowait; Check: StartedByApp

[Code]
function StartedByApp: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;
