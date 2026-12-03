@echo off
setlocal
"%~dp0..\tools\featherkey-manager.exe" apply-profile "%~dp0..\profiles\upstream.ini"
if errorlevel 1 echo Profile application failed.
pause
