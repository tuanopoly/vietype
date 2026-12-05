@echo off
rem Types public chat text through the Composer and counts the wrong words.
rem The data is not in this repository. Put it in scratch\public-text\ first:
rem   vilexnorm\train.csv, dev.csv, test.csv   ViLexNorm, 10,467 Vietnamese social media
rem       comments, CC BY-NC-SA 4.0, from https://github.com/ngxtnhi/ViLexNorm (folder data)
rem   sms\SMSSpamCollection.txt   SMS Spam Collection v.1, 5,574 English text messages, free
rem       to use, the file SMSSpamCollection in
rem       https://archive.ics.uci.edu/static/public/228/sms+spam+collection.zip
rem Whole messages go only to scratch\public-text\detail.txt, which git ignores.
rem An argument names another source folder, to measure an older version:
rem   eval\run-public-text.cmd build\v039-src
setlocal
set CSC=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe
cd /d "%~dp0.."
if not exist build mkdir build
if not exist scratch\public-text\vilexnorm\train.csv (
  echo scratch\public-text\vilexnorm\train.csv is missing. Read the top of this file.
  exit /b 2
)
set SRC=src
if not "%~1"=="" set SRC=%~1
"%CSC%" /nologo /codepage:65001 /optimize+ /target:exe /reference:System.Core.dll /resource:assets\lang-data.bin.gz,vietype.lang-data.gz /out:build\public-text.exe %SRC%\Engine.cs %SRC%\Features.cs %SRC%\LangModel.cs %SRC%\Composer.cs eval\PublicText.cs || exit /b 1
set SMS=
if exist scratch\public-text\sms\SMSSpamCollection.txt set SMS=--sms scratch\public-text\sms\SMSSpamCollection.txt
build\public-text.exe scratch\public-text\vilexnorm\train.csv scratch\public-text\vilexnorm\dev.csv scratch\public-text\vilexnorm\test.csv %SMS% --detail scratch\public-text\detail.txt
