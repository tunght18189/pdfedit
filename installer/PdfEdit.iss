; Bộ cài PdfEdit (Inno Setup 6). Build:  iscc installer\PdfEdit.iss
; Cài cho người dùng hiện tại, không cần quyền Administrator.
; Trang "Chế độ cài đặt" cho chọn: Cài bình thường hoặc Portable (giải nén vào thư mục tuỳ ý, không ghi registry).

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

[Setup]
AppId={{6B0C3E52-6F0B-4C55-9C0E-2E6C1F6A5D11}
AppName=PdfEdit
AppVersion={#MyAppVersion}
AppPublisher=PdfEdit
DefaultDirName={localappdata}\Programs\PdfEdit
DefaultGroupName=PdfEdit
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=PdfEdit-Setup
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\PdfEdit.exe
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
Uninstallable=not IsPortable
CreateUninstallRegKey=not IsPortable

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Tạo lối tắt ngoài Desktop"; Check: not IsPortable
Name: "openwith"; Description: "Thêm PdfEdit vào ""Open with"" cho file PDF và ảnh"; Check: not IsPortable
Name: "defaultpdf"; Description: "Đặt PdfEdit làm trình mở PDF (biểu tượng PdfEdit cho file .pdf)"; Check: not IsPortable

[Files]
Source: "..\target\release\PdfEdit.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Dirs]
Name: "{app}\PdfEdit-data\signatures"; Check: IsPortable

[Icons]
Name: "{userprograms}\PdfEdit"; Filename: "{app}\PdfEdit.exe"; Check: not IsPortable
Name: "{userdesktop}\PdfEdit"; Filename: "{app}\PdfEdit.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\Applications\PdfEdit.exe\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\PdfEdit.exe"" ""%1"""; Flags: uninsdeletekey; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\Applications\PdfEdit.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "PdfEdit"; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\Applications\PdfEdit.exe\SupportedTypes"; ValueType: string; ValueName: ".pdf"; ValueData: ""; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\Applications\PdfEdit.exe\SupportedTypes"; ValueType: string; ValueName: ".png"; ValueData: ""; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\Applications\PdfEdit.exe\SupportedTypes"; ValueType: string; ValueName: ".jpg"; ValueData: ""; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.pdf\OpenWithList\PdfEdit.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.png\OpenWithList\PdfEdit.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.jpg\OpenWithList\PdfEdit.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: openwith

[Run]
Filename: "{app}\PdfEdit.exe"; Parameters: "--register"; Flags: runhidden waituntilterminated; Tasks: defaultpdf
Filename: "{app}\PdfEdit.exe"; Description: "Chạy PdfEdit"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\PdfEdit.exe"; Parameters: "--unregister"; Flags: runhidden waituntilterminated; RunOnceId: "UnregPdf"

[Code]
var
  ModePage: TInputOptionWizardPage;

procedure InitializeWizard;
begin
  ModePage := CreateInputOptionPage(wpWelcome,
    'Chế độ cài đặt', 'Chọn cách cài PdfEdit',
    'Portable: chỉ giải nén vào thư mục bạn chọn (ví dụ USB), không tạo lối tắt, không ghi registry, không có mục gỡ cài đặt. Mọi dữ liệu nằm trong thư mục PdfEdit-data.',
    True, False);
  ModePage.Add('Cài đặt bình thường (khuyên dùng)');
  ModePage.Add('Portable');
  ModePage.SelectedValueIndex := 0;
end;

function IsPortable: Boolean;
begin
  Result := (ModePage <> nil) and (ModePage.SelectedValueIndex = 1);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (CurPageID = ModePage.ID) and IsPortable then
    WizardForm.DirEdit.Text := ExpandConstant('{userdesktop}\PdfEdit-Portable');
end;
