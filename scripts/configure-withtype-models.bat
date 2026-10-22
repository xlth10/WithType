@echo off
setlocal

set "BASE=%~dp0"
set "SCRIPT=%BASE%provision-withtype-models.ps1"
set "PROFILE=%~1"
set "APP=%LOCALAPPDATA%\WithType\withtype.exe"
if "%PROFILE%"=="" set "PROFILE=%BASE%withtype-model-profile.json"

if not exist "%SCRIPT%" (
  echo Missing provision-withtype-models.ps1 next to this BAT file.
  pause
  exit /b 1
)

if not exist "%BASE%WithTypeCredentialWriter.dll" (
  echo Missing WithTypeCredentialWriter.dll next to this BAT file.
  echo Please use the current private installer to configure models.
  pause
  exit /b 1
)

if not exist "%PROFILE%" (
  echo Missing private profile: %PROFILE%
  echo Keep withtype-model-profile.json in the same folder as this BAT file.
  pause
  exit /b 1
)

:wait_for_withtype_exit
tasklist /FI "IMAGENAME eq withtype.exe" /NH 2>nul | find /I "withtype.exe" >nul
if not errorlevel 1 (
  echo WithType is still running in the tray.
  echo Exit WithType from the tray, then press any key to retry.
  pause
  goto wait_for_withtype_exit
)

"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%SCRIPT%" -ProfilePath "%PROFILE%"
if errorlevel 1 (
  echo Configuration failed. No API key was printed.
  pause
  exit /b 1
)

echo WithType model settings were configured for this Windows user.
echo API key fields stay blank because saved keys are never displayed.
if exist "%APP%" (
  echo Starting WithType to load the imported settings...
  start "" "%APP%"
) else (
  echo Installed WithType was not found at: %APP%
  echo Start your portable WithType manually to load the imported settings.
)
pause
exit /b 0
