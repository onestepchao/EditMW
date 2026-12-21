@echo off
rem Runs cargo with the MSVC build environment and vendor FFmpeg DLLs on PATH.
rem Usage: scripts\cargo.cmd build / test / ...
setlocal
set "ROOT=%~dp0.."
for %%I in ("%ROOT%") do set "ROOT=%%~fI"
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
set "VCVARS="
for /f "usebackq delims=" %%i in (`"%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -find VC\Auxiliary\Build\vcvars64.bat 2^>nul`) do set "VCVARS=%%i"
if not defined VCVARS set "VCVARS=%ProgramFiles(x86)%\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
where link.exe >nul 2>nul || call "%VCVARS%" >nul
if not defined FFMPEG_DIR set "FFMPEG_DIR=%ROOT%\vendor\ffmpeg\win64-lgpl-shared"
if exist "%FFMPEG_DIR%\bin" set "PATH=%FFMPEG_DIR%\bin;%PATH%"
cd /d "%ROOT%"
cargo %*
