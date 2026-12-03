@echo off
setlocal
"%~dp0..\tools\featherkey-manager.exe" apply-profile "%~dp0..\profiles\shanjie.ini"
if errorlevel 1 echo Profile application failed.
pause
