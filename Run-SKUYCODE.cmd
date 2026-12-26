@echo off
setlocal
cd /d "%~dp0"
title SKUYCODE - Local build
set "app=%~dp0target\SKUYCODE\SKUYCODE.exe"
if /i "%~1"=="rebuild" goto build
if not exist "target\SKUYCODE\.ready-0.9.0" goto build
for %%F in ("SKUYCODE.exe" "SKUYCODE Connect.exe" "opencode-cli.exe" "gh.exe" "Browser\index.json" "Browser\engine.tar.zst") do if not exist "target\SKUYCODE\%%~F" goto build
goto run
:build
echo SKUYCODE 0.9.0   /   Local Windows x64 build
echo First build downloads dependencies and may take some time.
echo Leave this window open. The app will start when the build succeeds.
for %%P in (git rustup cargo node go powershell) do (
  where %%P >nul 2>&1
  if errorlevel 1 (
    echo Missing %%P. See LOCAL-BUILD.txt for setup.
    goto failed
  )
)
if exist "target\SKUYCODE\.ready-0.9.0" del "target\SKUYCODE\.ready-0.9.0"
powershell.exe -NoProfile -File "%~dp0Build-SKUYCODE.ps1" -Optimized
if errorlevel 1 goto failed
if not exist "%app%" goto failed
echo ready>"target\SKUYCODE\.ready-0.9.0"
:run
start "" /D "%~dp0target\SKUYCODE" "%app%"
if errorlevel 1 goto failed
exit /b 0
:failed
echo SKUYCODE could not start. Review the error above and LOCAL-BUILD.txt.
pause
exit /b 1
