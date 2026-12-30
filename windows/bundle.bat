@echo off
rem Builds "target\windows\gerber-viewer.exe" and a zip of it to pass on.
rem Run it from a terminal or double-click it.
setlocal
cd /d "%~dp0.."

set "version="
for /f "tokens=2 delims==" %%v in ('findstr /b /c:"version = " Cargo.toml') do if not defined version set "version=%%v"
set "version=%version: =%"
set "version=%version:"=%"
set "out=target\windows"
set "zip=%out%\gerber-viewer-%version%-%PROCESSOR_ARCHITECTURE%.zip"

rem Puts the C runtime into the program, so it runs without the Visual C++ redistributable.
set "RUSTFLAGS=-C target-feature=+crt-static"
cargo build --release -p gerber-viewer || goto failed

if not exist "%out%" mkdir "%out%"
copy /y target\release\gerber-viewer.exe "%out%\" >nul || goto failed
if exist "%zip%" del "%zip%"
"%SystemRoot%\System32\tar.exe" -a -cf "%zip%" -C "%out%" gerber-viewer.exe || goto failed
echo Built %out%\gerber-viewer.exe
echo Built %zip%
set "result=0"
goto done

:failed
echo The build failed.
set "result=1"

:done
rem A double-clicked window would close before it can be read.
echo "%cmdcmdline:"=%" | "%SystemRoot%\System32\find.exe" /i "%~f0" >nul && pause
exit /b %result%
