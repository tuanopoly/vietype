@echo off
rem Scores the M1 locked half through the Composer (counts only) or runs the data check.
rem Usage:
rem   eval\run-locked.cmd --check
rem   eval\run-locked.cmd <version> [source folder] [--again "reason"]
setlocal
set CSC=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe
if not exist "%CSC%" set CSC=%WINDIR%\Microsoft.NET\Framework\v4.0.30319\csc.exe
cd /d "%~dp0.."

if "%~1"=="" goto :usage

set MODE=score
set VER=
set SRC=
set AGAIN_SET=0
set AGAIN_REASON=

:parse
if "%~1"=="" goto :done_parse
if /i "%~1"=="--check" (
  set MODE=check
  shift
  goto :parse
)
if /i "%~1"=="--again" (
  if "%~2"=="" (
    echo --again requires a non-empty reason.
    goto :usage
  )
  set AGAIN_SET=1
  set "AGAIN_REASON=%~2"
  shift
  shift
  goto :parse
)
set "ARG=%~1"
if "%ARG:~0,1%"=="-" (
  echo Unknown option: %~1
  goto :usage
)
if not defined VER (
  set "VER=%~1"
  shift
  goto :parse
)
if not defined SRC (
  set "SRC=%~1"
  shift
  goto :parse
)
echo Unexpected argument: %~1
goto :usage

:done_parse
if "%MODE%"=="check" (
  if defined VER (
    echo --check does not take a version argument.
    goto :usage
  )
  if "%AGAIN_SET%"=="1" (
    echo --check cannot be combined with --again.
    goto :usage
  )
  set SRC_COMPILE=src
  goto :build
)

if not defined VER goto :usage

set SRC_COMPILE=src
if defined SRC set "SRC_COMPILE=%SRC%"

if not defined SRC (
  for /f "delims=" %%S in ('git status --porcelain src assets 2^>nul') do (
    echo Refused: uncommitted changes in src or assets. Commit first, or pass a source folder.
    exit /b 3
  )
)

:build
if not exist eval\m1\locked.tsv.gz (
  echo eval\m1\locked.tsv.gz is missing. Run eval\make-m1.cmd first.
  exit /b 2
)
if not exist build mkdir build
"%CSC%" /nologo /codepage:65001 /optimize+ /target:exe /main:Locked /reference:System.Core.dll /resource:assets\lang-data.bin.gz,vietype.lang-data.gz /out:build\locked.exe "%SRC_COMPILE%\Engine.cs" "%SRC_COMPILE%\Features.cs" "%SRC_COMPILE%\LangModel.cs" "%SRC_COMPILE%\Composer.cs" eval\PublicText.cs eval\MixedSet.cs eval\Locked.cs || exit /b 1

if "%MODE%"=="check" (
  build\locked.exe --check
  exit /b %ERRORLEVEL%
)

if defined SRC (
  if "%AGAIN_SET%"=="1" (
    build\locked.exe "%VER%" --source-dir "%SRC%" --again "%AGAIN_REASON%"
  ) else (
    build\locked.exe "%VER%" --source-dir "%SRC%"
  )
) else (
  if "%AGAIN_SET%"=="1" (
    build\locked.exe "%VER%" --again "%AGAIN_REASON%"
  ) else (
    build\locked.exe "%VER%"
  )
)
exit /b %ERRORLEVEL%

:usage
echo Usage:
echo   eval\run-locked.cmd --check
echo   eval\run-locked.cmd ^<version^> [source folder] [--again "reason"]
exit /b 2
