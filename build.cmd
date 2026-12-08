@echo off
rem Builds build\vietype.exe as a native Windows binary from rust\ with zero external crates.
rem Toolchain pinned in rust\rust-toolchain.toml (stable-x86_64-pc-windows-gnu).
setlocal
where cargo >nul 2>&1
if errorlevel 1 (
  echo Could not find cargo. Install Rust via https://rustup.rs and run:
  echo   rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal
  exit /b 1
)
cd /d "%~dp0"
if not exist build mkdir build
pushd rust
cargo build --release --bin vietype || (popd & exit /b 1)
popd
copy /y rust\target\release\vietype.exe build\vietype.exe >nul || exit /b 1
for %%F in (build\vietype.exe) do echo Built %%~fF, %%~zF bytes
