@echo off
rem =====================================================================
rem  PD Power Mini - one-click release build
rem
rem  Double-click this file. It will:
rem    1) cargo build --release
rem    2) cargo test
rem    3) build the installer with Inno Setup (if installed)
rem    4) copy the results to .\release
rem
rem  Requirements on this machine:
rem    - Rust (rustup, toolchain stable-x86_64-pc-windows-gnu)
rem    - tools\mingw64-bin (as.exe / windres.exe / rcpp.exe / dlltool.exe ...)
rem =====================================================================
setlocal EnableExtensions
cd /d "%~dp0"
title PD Power Mini - build

echo ============================================================
echo   PD Power Mini - release build
echo ============================================================
echo.

set "CARGO=%USERPROFILE%\.cargo\bin\cargo.exe"
if not exist "%CARGO%" (
    echo [X] cargo.exe not found: %CARGO%
    echo     Install Rust from https://rustup.rs
    echo     then: rustup toolchain install stable-x86_64-pc-windows-gnu
    echo.
    pause
    exit /b 1
)

rem ---- GNU toolchain: rustc needs its self-contained dir on PATH ----
set "TC=%USERPROFILE%\.rustup\toolchains\stable-x86_64-pc-windows-gnu"
if not exist "%TC%\bin\rustc.exe" (
    for /d %%d in ("%USERPROFILE%\.rustup\toolchains\*windows-gnu*") do set "TC=%%d"
)
set "SELF=%TC%\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained"
if not exist "%SELF%\dlltool.exe" (
    echo [X] GNU toolchain not found: %TC%
    echo     rustup toolchain install stable-x86_64-pc-windows-gnu
    echo.
    pause
    exit /b 1
)

rem ---- binutils (as / windres) and helper exes ----
rem 首次编译：tools 里没有就从镜像下载（bootstrap.ps1 自带链接与校验）
set "TOOLS=%~dp0tools\mingw64-bin"
if not exist "%TOOLS%\windres.exe" if not exist "%~dp0..\tools\mingw64-bin\windres.exe" (
    echo [i] binutils not found, bootstrapping...
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\bootstrap.ps1"
)
if not exist "%TOOLS%\windres.exe" set "TOOLS=%~dp0..\tools\mingw64-bin"
set "WRAP=%~dp0tools\dlltool.exe"
if not exist "%WRAP%" set "WRAP=%~dp0..\tools\dlltool.exe"
if not exist "%TOOLS%\windres.exe" (
    echo [X] binutils 仍不可用，请手动准备 tools\mingw64-bin（见 tools\bootstrap.ps1）
    echo     required: as.exe ar.exe ld.exe dlltool.exe windres.exe rcpp.exe
    echo.
    pause
    exit /b 1
)

set "PATH=%TOOLS%;%USERPROFILE%\.cargo\bin;%SELF%;%PATH%"
rem rustc calls dlltool with "--temp-prefix name:" which is invalid on Windows,
rem so we ship a wrapper that strips it and forwards to the real dlltool.
set "PDPM_DLLTOOL_REAL=%TOOLS%\dlltool.exe"

rem ---- install the dlltool wrapper into the toolchain (once) ----
if not exist "%SELF%\dlltool-real.exe" (
    if exist "%SELF%\dlltool.exe" move /y "%SELF%\dlltool.exe" "%SELF%\dlltool-real.exe" >nul
)
if exist "%WRAP%" copy /y "%WRAP%" "%SELF%\dlltool.exe" >nul

echo [1/3] cargo build --release
"%CARGO%" build --release
if errorlevel 1 goto fail

echo.
echo [2/3] cargo test
"%CARGO%" test
if errorlevel 1 goto fail

echo.
echo [3/3] installer
set "ISCC=%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" set "ISCC=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
if exist "%ISCC%" (
    "%ISCC%" installer.iss
    if errorlevel 1 goto fail
) else (
    echo [!] Inno Setup 6 not found - installer skipped.
    echo     winget install JRSoftware.InnoSetup
)

echo.
echo [copy] release
if not exist "%~dp0release" mkdir "%~dp0release"
copy /y "target\release\pd-power-mini.exe" "%~dp0release\" >nul
copy /y "README.md" "%~dp0release\" >nul
copy /y "LICENSE" "%~dp0release\" >nul

echo.
echo ============================================================
echo   Done
echo     exe   : %~dp0target\release\pd-power-mini.exe
if exist "%~dp0release\PDPowerMini-Setup-1.0.0.exe" echo     setup : %~dp0release\PDPowerMini-Setup-1.0.0.exe
echo ============================================================
echo.
pause
exit /b 0

:fail
echo.
echo ============================================================
echo   BUILD FAILED - see the messages above
echo ============================================================
echo.
pause
exit /b 1
