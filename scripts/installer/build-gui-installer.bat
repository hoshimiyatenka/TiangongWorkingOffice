@echo off
rem SPDX-License-Identifier: AGPL-3.0-only
rem Copyright (C) 2026 hoshimiyatenka
rem
rem One-click wrapper for build-gui-installer.ps1. Double-click it after a
rem release build; every failure stops here with the exit code visible instead
rem of closing the window.
setlocal
set "SCRIPT=%~dp0build-gui-installer.ps1"
powershell -NoProfile -ExecutionPolicy Bypass -File "%SCRIPT%" %*
set "CODE=%ERRORLEVEL%"
echo.
if not "%CODE%"=="0" (
    echo BUILD FAILED with exit code %CODE%
) else (
    echo BUILD OK - see scripts\installer\dist
)
echo.
pause
exit /b %CODE%
