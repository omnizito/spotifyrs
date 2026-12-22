; Per-user installer. Build with: iscc /DAppVersion=1.2.3 packaging\windows\spotifyrs.iss
; The app runs the next version of this installer silently to update itself.
#ifndef AppVersion
  #error Define AppVersion on the command line
#endif
#define Project "..\.."

[Setup]
; Never change AppId: updates and uninstalling rely on it.
AppId={{6E0B7E4B-3C1B-4B7E-9B0F-5D0C5B1F7A42}
AppName=SpotifyRS
AppVersion={#AppVersion}
AppVerName=SpotifyRS {#AppVersion}
AppPublisher=omnizito
AppPublisherURL=https://github.com/omnizito/spotifyrs
AppSupportURL=https://github.com/omnizito/spotifyrs/issues
VersionInfoVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\SpotifyRS
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile={#Project}\ui\assets\spotifyrs.ico
UninstallDisplayIcon={app}\spotifyrs.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir={#Project}\dist
OutputBaseFilename=SpotifyRS-Windows-x64-Setup

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "pt"; MessagesFile: "compiler:Languages\Portuguese.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Project}\target\release\spotifyrs.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Project}\..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Project}\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Project}\SOLOIST.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Project}\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\SpotifyRS"; Filename: "{app}\spotifyrs.exe"
Name: "{autodesktop}\SpotifyRS"; Filename: "{app}\spotifyrs.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\spotifyrs.exe"; Description: "{cm:LaunchProgram,SpotifyRS}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\spotifyrs.exe"; Flags: nowait; Check: RelaunchRequested

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\SpotifyRS\updates"

[Code]
function RelaunchRequested: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;
