@echo off
rem Builds build\vietype.exe with the C# compiler that ships with Windows (.NET Framework 4.8).
rem Nothing is downloaded. Anyone can read the files in src\ and run this to get the same app.
setlocal
set CSC=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe
if not exist "%CSC%" set CSC=%WINDIR%\Microsoft.NET\Framework\v4.0.30319\csc.exe
if not exist "%CSC%" (
  echo Could not find csc.exe. It comes with .NET Framework 4, which Windows 10 and 11 include.
  exit /b 1
)
cd /d "%~dp0"
if not exist build mkdir build
"%CSC%" /nologo /codepage:65001 /optimize+ /target:winexe /platform:anycpu32bitpreferred ^
  /win32manifest:src\app.manifest /win32icon:assets\vietype.ico ^
  /reference:System.Windows.Forms.dll /reference:System.Drawing.dll ^
  /resource:assets\lang-data.bin.gz,vietype.lang-data.gz ^
  /out:build\vietype.exe src\Engine.cs src\Features.cs src\LangModel.cs src\Composer.cs src\PasswordWatch.cs src\CrashReport.cs src\UpdateCheck.cs src\Usage.cs src\KeyboardHook.cs src\ShortcutsDialog.cs src\TrayApp.cs || exit /b 1
for %%F in (build\vietype.exe) do echo Built %%~fF, %%~zF bytes
