; Made by `cargo xtask bundle windows` from test.yard.lab's product config.

; `x64compatible` and a UTF-8 script without a byte order mark need Inno
; Setup 6.3. Its preprocessor's VER is the compiler's own version, which
; neither ISCC's banner nor a package manager's shim gives.
#if VER < EncodeVer(6,3,0)
#pragma error "bundle windows needs Inno Setup 6.3 or later, and this is Inno Setup " + DecodeVer(VER)
#endif

[Setup]
; The identifier: stable across versions, unique as a reverse-domain name,
; and readable in the uninstall key `test.yard.lab_is1`.
AppId=test.yard.lab
AppName=Lab
AppVersion=0.1.0
AppVerName=Lab 0.1.0
DefaultDirName={localappdata}\Programs\Lab
DefaultGroupName=Lab
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
OutputDir=.
OutputBaseFilename=Lab-0.1.0-aarch64-setup
SetupIconFile=Lab.ico
UninstallDisplayIcon={app}\Lab.exe
; The mutex the app creates as `Local\<this name>`. The installer runs in the
; user's session, where Windows opens a name without a prefix in the session
; namespace, which is the one `Local\` names.
AppMutex=test.yard.lab-instance
CloseApplications=yes
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "payload\Lab\Lab.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Lab"; Filename: "{app}\Lab.exe"; AppUserModelID: "test.yard.lab"

[Registry]
; Uninstall removes the values written here, then each key once it is empty,
; so what another program keeps under the scheme stays.
Root: HKCU; Subkey: "Software\Classes\yardlab"; ValueType: none; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\yardlab"; ValueType: string; ValueName: ""; ValueData: "URL:Lab"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\yardlab"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\yardlab\DefaultIcon"; ValueType: none; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\yardlab\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\Lab.exe"",0"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\yardlab\shell"; ValueType: none; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\yardlab\shell\open"; ValueType: none; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\yardlab\shell\open\command"; ValueType: none; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\yardlab\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Lab.exe"" ""%1"""; Flags: uninsdeletevalue

; Remove the login entry if the app created it after installation.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "test.yard.lab"; Flags: dontcreatekey uninsdeletevalue

[Run]
Filename: "{app}\Lab.exe"; Description: "Launch Lab"; Flags: nowait postinstall skipifsilent
