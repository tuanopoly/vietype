@echo off
rem End-to-end test. Double-click this file, then keep your hands off the keyboard and mouse
rem for about 15 seconds. A small window opens, types into itself and prints the results here.
rem Windows only lets a window take focus when you start it yourself, so an agent cannot run this.
setlocal
set CSC=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe
if not exist "%CSC%" set CSC=%WINDIR%\Microsoft.NET\Framework\v4.0.30319\csc.exe
cd /d "%~dp0.."
call build.cmd || goto :end
"%CSC%" /nologo /codepage:65001 /target:exe /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /out:build\hook-smoke-test.exe tests\HookSmokeTest.cs || goto :end
set HADKEY=0
reg query HKCU\Software\vietype >nul 2>&1 && set HADKEY=1
taskkill /im vietype.exe >nul 2>&1
start "" build\vietype.exe
timeout /t 2 /nobreak >nul
build\hook-smoke-test.exe
taskkill /im vietype.exe >nul 2>&1
if "%HADKEY%"=="0" reg delete HKCU\Software\vietype /f >nul 2>&1
:end
echo.
pause
