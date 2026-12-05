@echo off
rem Builds build\real-window-test.exe from tests\RealWindowTest.cs, and the two helper programs
rem when their downloads are there. tests\real-window\README.md lists the downloads.
rem Usage: tests\build-real-window.cmd [folder with the downloaded programs]
setlocal
set CSC=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe
set WPF=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\WPF
cd /d "%~dp0.."
if not exist build mkdir build
set PROGRAMS=%~1
if "%PROGRAMS%"=="" set PROGRAMS=%VIETYPE_TEST_PROGRAMS%
if "%PROGRAMS%"=="" set PROGRAMS=scratch\real-window-programs
"%CSC%" /nologo /codepage:65001 /target:exe /out:build\real-window-test.exe /r:"%WPF%\UIAutomationClient.dll" /r:"%WPF%\UIAutomationTypes.dll" /r:"%WPF%\WindowsBase.dll" /r:"%WPF%\PresentationFramework.dll" /r:"%WPF%\PresentationCore.dll" /r:System.Xaml.dll /r:System.Windows.Forms.dll /r:System.Drawing.dll /r:Microsoft.CSharp.dll tests\RealWindowTest.cs || exit /b 1
rem kptype.exe calls into KeePass.exe, so it is built beside it.
set KP=%PROGRAMS%\keepass\app
if exist "%KP%\KeePass.exe" (
  "%CSC%" /nologo /codepage:65001 /target:exe /out:"%KP%\kptype.exe" /r:"%KP%\KeePass.exe" /r:System.Windows.Forms.dll tests\real-window\KpType.cs || exit /b 1
) else echo KeePass is not in %KP%, so the keepass part will be skipped
rem webhost.exe loads the WebView2 files from its own folder.
set WV=%PROGRAMS%\webview2\host
if exist "%WV%\Microsoft.Web.WebView2.Core.dll" (
  "%CSC%" /nologo /codepage:65001 /target:winexe /platform:x64 /out:"%WV%\webhost.exe" /r:"%WV%\Microsoft.Web.WebView2.Core.dll" /r:"%WV%\Microsoft.Web.WebView2.WinForms.dll" /r:System.Windows.Forms.dll /r:System.Drawing.dll tests\real-window\WebHost.cs || exit /b 1
) else echo The WebView2 files are not in %WV%, so the webview part will be skipped
echo built build\real-window-test.exe
