@echo off
rem Downloads raw sources (if missing) and builds the M1 files under eval\m1\.
setlocal
cd /d "%~dp0.."
python -I eval\m1_fetch.py || exit /b 1
python -I eval\m1_build.py || exit /b 1
