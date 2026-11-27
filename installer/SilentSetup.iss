#ifndef AppVersion
  #define AppVersion GetVersionNumbersString(SourcePath + "..\target\release\silent.exe")
#endif
#ifndef PublisherUrl
  #define PublisherUrl "https://github.com/sheijuro/Silent"
#endif

[Setup]
AppId={{2F77C298-C7EE-46BE-9764-4FB66D989799}
AppName=Silent
AppVersion={#AppVersion}
AppPublisher=sheijuro
AppPublisherURL={#PublisherUrl}
VersionInfoCompany=sheijuro
VersionInfoDescription=Silent Browser Setup
VersionInfoVersion={#AppVersion}
VersionInfoProductName=Silent
DefaultDirName={localappdata}\Silent
DefaultGroupName=Silent
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
DisableWelcomePage=no
DisableProgramGroupPage=yes
WizardImageFile=wizard.bmp
WizardSmallImageFile=wizard-small.bmp
SetupIconFile=..\assets\silent.ico
UninstallDisplayIcon={app}\silent.exe
OutputDir=.
OutputBaseFilename=SilentSetup
Compression=lzma2/ultra64
SolidCompression=yes
ChangesAssociations=yes
CloseApplications=force
RestartApplications=no
#ifdef LocalSigning
SignTool=SilentLocal
SignedUninstaller=yes
#endif

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\target\release\silent.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Silent"; Filename: "{app}\silent.exe"; IconFilename: "{app}\silent.exe"; IconIndex: 0; AppUserModelID: "sheijuro.Silent.Browser"
Name: "{userdesktop}\Silent"; Filename: "{app}\silent.exe"; IconFilename: "{app}\silent.exe"; IconIndex: 0; AppUserModelID: "sheijuro.Silent.Browser"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Silent"; ValueData: "Software\Clients\StartMenuInternet\Silent\Capabilities"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Silent"; ValueType: string; ValueData: "Silent"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Silent\DefaultIcon"; ValueType: string; ValueData: """{app}\silent.exe"",0"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Silent\shell\open\command"; ValueType: string; ValueData: """{app}\silent.exe"""
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Silent\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Silent"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Silent\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Silent Lightweight Web Browser"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Silent\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: """{app}\silent.exe"",0"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Silent\Capabilities\URLAssociations"; ValueType: string; ValueName: "http"; ValueData: "Silent.URL"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Silent\Capabilities\URLAssociations"; ValueType: string; ValueName: "https"; ValueData: "Silent.URL"
Root: HKCU; Subkey: "Software\Classes\Silent.URL"; ValueType: string; ValueData: "Silent Browser URL"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Silent.URL"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\Silent.URL\DefaultIcon"; ValueType: string; ValueData: """{app}\silent.exe"",0"
Root: HKCU; Subkey: "Software\Classes\Silent.URL\shell\open\command"; ValueType: string; ValueData: """{app}\silent.exe"" ""%1"""

[Run]
Filename: "{app}\silent.exe"; Description: "{cm:LaunchProgram,Silent}"; Flags: nowait postinstall skipifsilent

[Code]
function FindWindowEx(parent, after: HWND; cls: Integer; title: String): HWND;
  external 'FindWindowExW@user32.dll stdcall';
function WindowProcess(window: HWND; var pid: Cardinal): Cardinal;
  external 'GetWindowThreadProcessId@user32.dll stdcall';
function OpenProcess(access: Cardinal; inherit: Boolean; pid: Cardinal): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function QueryImage(process: THandle; flags: Cardinal; name: String; var size: Cardinal): Boolean;
  external 'QueryFullProcessImageNameW@kernel32.dll stdcall';
function CloseHandle(handle: THandle): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

function InitializeUninstall(): Boolean;
var
  window: HWND;
  pid, size: Cardinal;
  process: THandle;
  image, target: String;
  attempt: Integer;
  running: Boolean;
begin
  target := ExpandConstant('{app}\silent.exe');
  for attempt := 0 to 50 do begin
    running := False;
    window := FindWindowEx(0, 0, 0, 'Silent');
    while window <> 0 do begin
      WindowProcess(window, pid);
      process := OpenProcess($1000, False, pid);
      if process <> 0 then begin
        size := 32768;
        SetLength(image, size);
        if QueryImage(process, 0, image, size) then begin
          SetLength(image, size);
          if CompareText(target, image) = 0 then begin
            running := True;
            if attempt = 0 then PostMessage(window, $0010, 0, 0);
          end;
        end;
        CloseHandle(process);
      end;
      window := FindWindowEx(0, window, 0, 'Silent');
    end;
    if not running then break;
    Sleep(100);
  end;
  Result := not running;
  if not Result then MsgBox('Закройте Silent и повторите удаление.', mbInformation, MB_OK);
end;
