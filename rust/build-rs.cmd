@echo off
rem Builds build\vietype-rs.exe from the Rust rewrite in rust\.
setlocal
cd /d "%~dp0"
cargo build --release --bin vietype || exit /b 1
if not exist ..\build mkdir ..\build
copy /y target\release\vietype.exe ..\build\vietype-rs.exe >nul || exit /b 1
for %%F in (..\build\vietype-rs.exe) do echo Built %%~fF, %%~zF bytes
