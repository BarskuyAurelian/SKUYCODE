@echo off
setlocal EnableExtensions
title SKUYCODE - Installer
cd /d "%~dp0"

echo.
echo  SKUYCODE 2.0.0 - Windows x64 installer
echo  ======================================
echo.
echo  This installs SKUYCODE for your Windows account only.
echo  No administrator rights or development tools are needed.
echo.

for %%F in ("SKUYCODE.exe" "opencode-cli.exe" "SKUYCODE Connect.exe" "Install-SKUYCODE.ps1") do (
  if not exist "%%~F" (
    echo  Missing %%~F - please extract the whole ZIP first, then run Install.bat again.
    pause
    exit /b 1
  )
)

rem Clear Windows "downloaded from the internet" marks so the unsigned
rem app does not trigger SmartScreen when it is launched after install.
powershell -NoProfile -ExecutionPolicy Bypass -Command "Get-ChildItem -Recurse -File -ErrorAction SilentlyContinue | Unblock-File -ErrorAction SilentlyContinue" >nul 2>&1

powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Install-SKUYCODE.ps1" -Launch
if errorlevel 1 (
  echo.
  echo  Installation failed - please read the message above.
  pause
  exit /b 1
)

echo.
echo  Done. SKUYCODE is installed and starting now.
echo  You can also open it from the Start menu or your Desktop.
timeout /t 3 /nobreak >nul 2>&1
exit /b 0
