#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

#ifndef OutputBaseName
  #define OutputBaseName "Echo-Setup-" + MyAppVersion + "-x64"
#endif

[Setup]
AppId={{8C9E5B2A-4D7E-4B1C-9E3A-7F1B2C3D4E5F}}
AppName=Echo
AppVersion={#MyAppVersion}
AppVerName=Echo {#MyAppVersion}
AppPublisher=leanwell
AppPublisherURL=https://github.com/leanwell/echo-windows
AppSupportURL=https://github.com/leanwell/echo-windows/issues
AppUpdatesURL=https://github.com/leanwell/echo-windows/releases
DefaultDirName={autopf}\Echo
DefaultGroupName=Echo
AllowNoIcons=yes
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename={#OutputBaseName}
SetupIconFile=..\assets\echo.ico
UninstallDisplayIcon={app}\echo.exe
UninstallDisplayName=Echo
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
AppMutex=EchoMusicPlayerMutex
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\echo.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\CREDITS.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Echo"; Filename: "{app}\echo.exe"; AppUserModelID: "Echo.MusicPlayer"
Name: "{group}\{cm:UninstallProgram,Echo}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Echo"; Filename: "{app}\echo.exe"; Tasks: desktopicon; AppUserModelID: "Echo.MusicPlayer"

[Run]
Filename: "{app}\echo.exe"; Description: "{cm:LaunchProgram,Echo}"; Flags: nowait postinstall skipifsilent

[Code]
var
  DeleteUserData: Boolean;

function InitializeUninstall(): Boolean;
begin
  DeleteUserData := False;
  if UninstallSilent then
    DeleteUserData := ExpandConstant('{param:DELETEUSERDATA|0}') = '1';
  Result := True;
end;

procedure PromptDeleteUserData();
var
  Form: TSetupForm;
  InfoLabel: TNewStaticText;
  NoteLabel: TNewStaticText;
  CheckBox: TNewCheckBox;
  ContinueBtn: TNewButton;
begin
  Form := CreateCustomForm(ScaleX(420), ScaleY(165), False, False);
  try
    Form.Caption := 'Echo User Data';
    Form.Position := poScreenCenter;

    InfoLabel := TNewStaticText.Create(Form);
    InfoLabel.Parent := Form;
    InfoLabel.Left := ScaleX(16);
    InfoLabel.Top := ScaleY(16);
    InfoLabel.Width := Form.ClientWidth - ScaleX(32);
    InfoLabel.WordWrap := True;
    InfoLabel.AutoSize := True;
    InfoLabel.Caption := 'Choose whether to keep or remove your Echo user data:';

    CheckBox := TNewCheckBox.Create(Form);
    CheckBox.Parent := Form;
    CheckBox.Left := ScaleX(16);
    CheckBox.Top := ScaleY(46);
    CheckBox.Width := Form.ClientWidth - ScaleX(32);
    CheckBox.Checked := False;
    CheckBox.Caption := 'Delete user data (preferences, database, cache, and temp files)';

    NoteLabel := TNewStaticText.Create(Form);
    NoteLabel.Parent := Form;
    NoteLabel.Left := ScaleX(34);
    NoteLabel.Top := ScaleY(70);
    NoteLabel.Width := Form.ClientWidth - ScaleX(50);
    NoteLabel.WordWrap := True;
    NoteLabel.AutoSize := True;
    NoteLabel.Caption := 'Leave unchecked to preserve your library and settings for future reinstalls. On all-users installs, this cleans only the current user profile.';

    ContinueBtn := TNewButton.Create(Form);
    ContinueBtn.Parent := Form;
    ContinueBtn.Width := ScaleX(90);
    ContinueBtn.Height := ScaleY(26);
    ContinueBtn.Left := Form.ClientWidth - ScaleX(106);
    ContinueBtn.Top := Form.ClientHeight - ScaleY(40);
    ContinueBtn.Caption := 'Continue';
    ContinueBtn.ModalResult := mrOk;
    ContinueBtn.Default := True;

    if Form.ShowModal() = mrOk then
      DeleteUserData := CheckBox.Checked;
  finally
    Form.Free();
  end;
end;

procedure DeleteEchoStreamTempFiles(const TempDir: string);
var
  FindRec: TFindRec;
  Pattern: string;
begin
  Pattern := AddBackslash(TempDir) + 'echo-stream-*.tmp';
  if FindFirst(Pattern, FindRec) then
  begin
    try
      repeat
        if (FindRec.Attributes and FILE_ATTRIBUTE_DIRECTORY) = 0 then
          DeleteFile(AddBackslash(TempDir) + FindRec.Name);
      until not FindNext(FindRec);
    finally
      FindClose(FindRec);
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  TempRoot: string;
begin
  if (CurUninstallStep = usUninstall) and (not UninstallSilent) then
    PromptDeleteUserData();

  if (CurUninstallStep = usPostUninstall) and DeleteUserData then
  begin
    DelTree(ExpandConstant('{userappdata}\Echo'), True, True, True);
    DelTree(ExpandConstant('{localappdata}\Echo'), True, True, True);

    TempRoot := GetTempDir();
    if TempRoot <> '' then
    begin
      DelTree(AddBackslash(TempRoot) + 'echo-audio-cache', True, True, True);
      DelTree(AddBackslash(TempRoot) + 'echo-karaoke-stems', True, True, True);
      DelTree(AddBackslash(TempRoot) + 'echo-motion', True, True, True);
      DeleteEchoStreamTempFiles(TempRoot);
    end;

    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\AppUserModelId\Echo.MusicPlayer');
  end;
end;
