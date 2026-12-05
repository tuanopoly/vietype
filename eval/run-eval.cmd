@echo off
rem Builds and runs the language detection study. Needs data\*.tsv from scripts\build-freq.py.
setlocal
set CSC=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe
cd /d "%~dp0.."
if not exist build mkdir build
"%CSC%" /nologo /codepage:65001 /optimize+ /target:exe /reference:System.Core.dll /out:build\eval.exe src\Engine.cs src\Features.cs src\LangModel.cs src\Composer.cs eval\Eval.cs || exit /b 1
build\eval.exe .
