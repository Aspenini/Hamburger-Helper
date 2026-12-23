; Built by `just build`, which passes in AppVersion.
#ifndef AppVersion
  #error Run "just build" instead of compiling this directly
#endif

[Setup]
; Never change AppId: it's how a new version finds and replaces the old one.
AppId={{8D0B7C52-6E0F-4B57-9C1E-3A5F2E7B4D16}
AppName=Hamburger Helper
AppVersion={#AppVersion}
AppPublisher=Aspenini
AppPublisherURL=https://github.com/Aspenini/Hamburger-Helper
; Installs for the current user, so Windows doesn't ask for an admin password.
; {autopf} is then %LOCALAPPDATA%\Programs.
PrivilegesRequired=lowest
DefaultDirName={autopf}\Hamburger Helper
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=assets\icon.ico
UninstallDisplayIcon={app}\hamburger-helper.exe
WizardStyle=modern
OutputDir=target\dist
OutputBaseFilename=HamburgerHelper-{#AppVersion}-setup

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "target\release\hamburger-helper.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "THIRD_PARTY_NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Hamburger Helper"; Filename: "{app}\hamburger-helper.exe"
Name: "{autodesktop}\Hamburger Helper"; Filename: "{app}\hamburger-helper.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\hamburger-helper.exe"; Description: "{cm:LaunchProgram,Hamburger Helper}"; Flags: nowait postinstall skipifsilent
