@echo off
rem Builds speedRaw if something has changed, and starts it (Windows).
rem Arguments are passed on to the program: .\run.cmd C:\path\to\folder
setlocal
where cargo >nul 2>nul
if errorlevel 1 (
    echo cargo not found. Install Rust from https://rustup.rs and open a new terminal.
    pause
    exit /b 1
)
rem No cd, so that relative paths in the arguments still work.
rem Otherwise a library of the AI program is missed there and everything is built again each time.
if not exist "%~dp0target\release\deps" mkdir "%~dp0target\release\deps"
rem AI features are a program of their own, which lies next to speedRaw. Everything else works without.
cargo build --release --manifest-path "%~dp0Cargo.toml" -p rd-ai-helper
if errorlevel 1 echo The program for AI features could not be built, speedRaw starts without them.
cargo run --release --manifest-path "%~dp0Cargo.toml" -p rd-app -- %*
set "code=%errorlevel%"
rem Keeps the window open after a double click, so that the error can be read.
if not "%code%"=="0" pause
exit /b %code%
