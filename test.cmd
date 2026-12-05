@echo off
rem Builds and runs the engine tests with the C# compiler that ships with Windows.
setlocal
set CSC=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe
if not exist "%CSC%" set CSC=%WINDIR%\Microsoft.NET\Framework\v4.0.30319\csc.exe
cd /d "%~dp0"
if not exist build mkdir build
rem The privacy promises in README.md, checked against src\.
powershell -NoProfile -ExecutionPolicy Bypass -File tests\source-rules.ps1 || exit /b 1
powershell -NoProfile -ExecutionPolicy Bypass -File tests\locked-rules.ps1 || exit /b 1
call eval\run-locked.cmd --check || exit /b 1
rem The word tables go in as they do in the app, so the tests read them through the same code.
"%CSC%" /nologo /codepage:65001 /optimize+ /target:exe /resource:assets\lang-data.bin.gz,vietype.lang-data.gz /out:build\engine-tests.exe src\Engine.cs src\Features.cs src\LangModel.cs src\Composer.cs src\PasswordWatch.cs src\CrashReport.cs src\UpdateCheck.cs src\Usage.cs tests\EngineTests.cs tests\ComposerTests.cs tests\PropertyTests.cs tests\PasswordModelTests.cs tests\KnownLimitTests.cs tests\HookWatchTests.cs tests\CrashReportTests.cs tests\UpdateCheckTests.cs tests\UsageTests.cs /main:EngineTests || exit /b 1
build\engine-tests.exe %* || exit /b 1
