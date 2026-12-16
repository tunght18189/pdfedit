@echo off
chcp 65001 >nul
rem ===================================================================
rem  Build PdfEdit cho Windows. Chạy: bấm đúp file này.
rem  Cần: Rust (https://rustup.rs) + Visual Studio Build Tools (C++).
rem  Kết quả trong thư mục dist\
rem ===================================================================
cd /d "%~dp0"

where cargo >nul 2>nul
if errorlevel 1 (
  echo [!] Chua co Rust. Cai tai https://rustup.rs roi chay lai.
  pause
  exit /b 1
)

echo === Build release (lan dau mat vai phut) ===
cargo build --release
if errorlevel 1 (
  echo [!] Build loi.
  pause
  exit /b 1
)

if not exist dist mkdir dist
copy /y target\release\PdfEdit.exe dist\PdfEdit.exe >nul
copy /y target\release\PdfEdit.exe dist\PdfEdit-Portable.exe >nul

echo === Dong goi ban portable (zip) ===
powershell -NoProfile -Command ^
  "$p='dist\PdfEdit-Portable'; Remove-Item -Recurse -Force $p -ErrorAction SilentlyContinue;" ^
  "New-Item -ItemType Directory -Force \"$p\PdfEdit-data\signatures\" | Out-Null;" ^
  "Copy-Item target\release\PdfEdit.exe \"$p\PdfEdit.exe\"; Copy-Item README.md \"$p\README.md\";" ^
  "Compress-Archive -Path \"$p\*\" -DestinationPath dist\PdfEdit-Portable.zip -Force; Remove-Item -Recurse -Force $p"

set ISCC=
where iscc >nul 2>nul && set ISCC=iscc
if not defined ISCC if exist "%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe" set ISCC="%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
if defined ISCC (
  echo === Tao bo cai dat ===
  %ISCC% installer\PdfEdit.iss
) else (
  echo [i] Khong thay Inno Setup, bo qua PdfEdit-Setup.exe ^(tai tai https://jrsoftware.org/isdl.php neu can^).
)

echo.
echo Xong. Cac file trong thu muc dist\
dir /b dist
pause
