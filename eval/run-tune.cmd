@echo off
rem Searches the numbers of the language detection. Needs Python and the data that
rem eval\run-public-text.cmd names. Arguments go to the tuner, for example:
rem   eval\run-tune.cmd --insEn 0.1,0.05 --cap 5 --every 3
setlocal
set CSC=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe
cd /d "%~dp0.."
if not exist build mkdir build
python -I eval\make-tunable.py . || exit /b 1
"%CSC%" /nologo /codepage:65001 /optimize+ /target:exe /main:Tune /reference:System.Core.dll /resource:assets\lang-data.bin.gz,vietype.lang-data.gz /out:build\tune.exe src\Engine.cs src\Features.cs build\tune-src\LangModel.cs build\tune-src\Composer.cs eval\PublicText.cs eval\Tune.cs || exit /b 1
build\tune.exe . %*
