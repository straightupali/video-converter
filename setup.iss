; Inno Setup script, compiled by build_setup.ps1
#define AppName "Video Converter"
#define AppExe "Video Converter.exe"
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

; The "full shared" build: smaller builds lack the filter that makes new frames on NVIDIA cards.
#define FFmpegVersion "9.1"
#define FFmpegFolder "ffmpeg-" + FFmpegVersion + "-full_build-shared"
#define FFmpegUrl "https://github.com/GyanD/codexffmpeg/releases/download/" + FFmpegVersion + "/" + FFmpegFolder + ".7z"
#ifndef FFmpegHash
  #define FFmpegHash "6bc6f09cd4379ed914489728044c1e0115861a9d47f7a1c07d71b8bec02708d7"
#endif

[Setup]
AppId={{3D0B7C52-9E41-4C8A-B6F7-52A1D94E8C36}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=straightupali
AppPublisherURL=https://github.com/straightupali/video-converter
VersionInfoVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\{#AppName}
DisableDirPage=no
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
MinVersion=10.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ArchiveExtraction=enhanced/nopassword
; FFmpeg, which Setup cannot count by itself
ExtraDiskSpaceRequired=246000000
OutputDir=Output
OutputBaseFilename=Video-Converter-Setup
SetupIconFile=assets\icon.ico
UninstallDisplayIcon={app}\{#AppExe}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Messages]
ReadyLabel1=Setup will download FFmpeg (62 MB), the free tool that does the converting, and then install [name].

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"

[Files]
Source: "target\release\video-converter.exe"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion
; Downloaded and unpacked by the code below. Next to the app, so it is used before any other FFmpeg on the PC.
Source: "{tmp}\{#FFmpegFolder}\bin\*"; DestDir: "{app}"; Excludes: "ffplay.exe"; Flags: external ignoreversion; Check: FFmpegUnpacked
; Copied last: its name marks which FFmpeg version is completely installed.
Source: "{tmp}\{#FFmpegFolder}\LICENSE"; DestDir: "{app}"; DestName: "ffmpeg-{#FFmpegVersion}-LICENSE.txt"; Flags: external ignoreversion; Check: FFmpegUnpacked

[Icons]
Name: "{userprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{userdesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "Open {#AppName}"; Flags: nowait postinstall skipifsilent

[Code]
var
  DownloadPage: TDownloadWizardPage;
  ExtractPage: TExtractionWizardPage;
  Unpacked: Boolean;

function FFmpegUnpacked: Boolean;
begin
  Result := Unpacked;
end;

function FFmpegInstalled: Boolean;
var
  Dir: String;
begin
  Dir := AddBackslash(WizardDirValue);
  Result := FileExists(Dir + 'ffmpeg-{#FFmpegVersion}-LICENSE.txt') and FileExists(Dir + 'ffmpeg.exe') and FileExists(Dir + 'ffprobe.exe');
end;

procedure InitializeWizard;
begin
  DownloadPage := CreateDownloadPage('Downloading FFmpeg', 'The free tool that does the converting. 62 MB, only needed once.', nil);
  ExtractPage := CreateExtractionPage('Unpacking FFmpeg', 'This takes a few seconds.', nil);
end;

{ Runs when "Install" is clicked. Returning False keeps the wizard on that page, so clicking again retries. }
function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (CurPageID <> wpReady) or Unpacked or FFmpegInstalled then
    Exit;
  try
    DownloadPage.Clear;
    DownloadPage.Add('{#FFmpegUrl}', 'ffmpeg.7z', '{#FFmpegHash}');
    DownloadPage.Show;
    try
      DownloadPage.Download;
    finally
      DownloadPage.Hide;
    end;
    ExtractPage.Clear;
    ExtractPage.Add(ExpandConstant('{tmp}\ffmpeg.7z'), ExpandConstant('{tmp}'), True);
    ExtractPage.Show;
    try
      ExtractPage.Extract;
    finally
      ExtractPage.Hide;
    end;
    Unpacked := True;
  except
    Result := False;
    if not DownloadPage.AbortedByUser and not ExtractPage.AbortedByUser then
      SuppressibleMsgBox('FFmpeg could not be downloaded or unpacked. Check your internet connection, then click Install to try again.' + #13#10#13#10 + GetExceptionMessage, mbError, MB_OK, IDOK);
  end;
end;
