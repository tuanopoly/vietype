@echo off
rem Scores the M1 tuning half through the Composer and prints wrong-word counts.
rem Whole lines go only to scratch\m1\detail.txt, which git ignores.
rem An argument names another source folder, to measure an older version:
rem   eval\run-mixed.cmd build\v039-src
setlocal
set CSC=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe
if not exist "%CSC%" set CSC=%WINDIR%\Microsoft.NET\Framework\v4.0.30319\csc.exe
cd /d "%~dp0.."
if not exist build mkdir build
if not exist eval\m1\tuning.tsv (
  echo eval\m1\tuning.tsv is missing. Run eval\make-m1.cmd first.
  exit /b 2
)
set SRC=src
if not "%~1"=="" set SRC=%~1
"%CSC%" /nologo /codepage:65001 /optimize+ /target:exe /main:MixedSet /reference:System.Core.dll /resource:assets\lang-data.bin.gz,vietype.lang-data.gz /out:build\mixed.exe %SRC%\Engine.cs %SRC%\Features.cs %SRC%\LangModel.cs %SRC%\Composer.cs eval\PublicText.cs eval\MixedSet.cs || exit /b 1
if not exist scratch\m1 mkdir scratch\m1
set SRC_LABEL=%SRC%
if "%~1"=="" (
  for /f %%H in ('git rev-parse --short HEAD 2^>nul') do set SRC_LABEL=src ^(%%H^)
)
build\mixed.exe eval\m1\tuning.tsv --detail scratch\m1\detail.txt --source "%SRC_LABEL%"
