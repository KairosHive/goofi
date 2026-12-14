; The per-user installer of the update prototype. One installer per version.
;
;   ISCC /Q /DVersion=1.0.0 /DStage=<dir> /DOut=<dir> /DSigned "/Stsign=<sign command> $f" goofi.iss
;
; <Stage> holds exactly what is installed:
;   goofi.exe                      the launcher (PE, signed before ISCC runs), for a terminal
;   goofi-open.exe                 the icon entry (PE of the GUI subsystem, signed before ISCC
;                                  runs): it starts `goofi open` with no console window
;   install.json                   the receipt: who updates this install, from where
;   versions\<Version>\...         one version tree, as its release archive unpacks
;   components\<name>-<v>\...      optional, the components that version names
;
; With SignTool set, Inno signs Setup, its temporary copy and the uninstaller. The files in
; [Files] are signed by the build before ISCC runs: their hashes are in the tree description.

#ifndef Version
#error Version is not defined
#endif

[Setup]
; AppId names the uninstall key: HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\goofi_is1.
; install.json carries the same name as "arp_key", and an update writes DisplayVersion there.
AppId=goofi
AppName=goofi
AppVersion={#Version}
AppPublisher=goofi
UninstallDisplayName=goofi
DefaultDirName={localappdata}\Programs\goofi
PrivilegesRequired=lowest
DisableProgramGroupPage=yes
DisableDirPage=yes
; The launcher holds this mutex while it runs. Setup and Uninstall stop when it exists: no
; file of a running goofi is replaced or removed, and no session is closed by an installer.
AppMutex=goofi-is-running
CloseApplications=no
RestartApplications=no
OutputDir={#Out}
OutputBaseFilename=goofi-{#Version}-setup
#ifdef Signed
SignTool=tsign
#endif

[Files]
Source: "{#Stage}\goofi.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\goofi-open.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\install.json"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\versions\{#Version}\*"; DestDir: "{app}\versions\{#Version}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#Stage}\components\*"; DestDir: "{app}\components"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist

[Icons]
; The Start menu entry of this user. It starts the icon entry, which starts `goofi open` with no
; console window: goofi serves if it does not, and the default browser shows its page.
Name: "{userprograms}\goofi"; Filename: "{app}\goofi-open.exe"; WorkingDir: "{app}"; Comment: "Start goofi and open it in the browser"

[Run]
; The pointers belong to the update module, not to the installer. First install: this version
; is current. Over an older goofi: it is tried at the next start and rolled back if it does
; not come up. Over a newer goofi: nothing changes.
Filename: "{app}\goofi.exe"; Parameters: "--adopt {#Version}"; Flags: runhidden

[UninstallDelete]
; Everything the updater made after the install. Inno removes only what it installed.
Type: filesandordirs; Name: "{app}\versions"
Type: filesandordirs; Name: "{app}\components"
Type: filesandordirs; Name: "{app}\staging"
Type: filesandordirs; Name: "{app}\run"
Type: filesandordirs; Name: "{app}\log"
Type: files; Name: "{app}\current"
Type: files; Name: "{app}\previous"
Type: files; Name: "{app}\next.json"
Type: files; Name: "{app}\ready"
Type: files; Name: "{app}\update-error.json"
Type: files; Name: "{app}\update.lock"
Type: files; Name: "{app}\*.part"
Type: dirifempty; Name: "{app}"
