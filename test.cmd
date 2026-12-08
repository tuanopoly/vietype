@echo off
rem Checks privacy rules, locked-set rules, and runs the Rust test suite in rust\.
setlocal
where cargo >nul 2>&1
if errorlevel 1 (
  echo Could not find cargo. Install Rust via https://rustup.rs
  exit /b 1
)
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File rust\source-rules.ps1 || exit /b 1
powershell -NoProfile -ExecutionPolicy Bypass -File tests\locked-rules.ps1 || exit /b 1
pushd rust
cargo test --release || (popd & exit /b 1)
popd
