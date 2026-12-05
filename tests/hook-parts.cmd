@echo off
rem Builds build\hook-parts-test.exe and runs it against build\vietype.exe, or against the
rem vietype.exe given as the first argument. The test sends no key and takes no focus, so it
rem can run while the PC is in use. Build the app first with build.cmd.
setlocal
set CSC=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe
if not exist "%CSC%" set CSC=%WINDIR%\Microsoft.NET\Framework\v4.0.30319\csc.exe
cd /d "%~dp0.."
if not exist build mkdir build
"%CSC%" /nologo /codepage:65001 /target:exe /out:build\hook-parts-test.exe tests\HookPartsTest.cs || exit /b 1
set APP=%~1
if "%APP%"=="" set APP=build\vietype.exe
build\hook-parts-test.exe "%APP%"
