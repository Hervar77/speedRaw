@echo off
rem Deletes everything that is created by building (Windows). The next build takes longer.
rem Settings, the catalog and website\owner.json stay.
setlocal
set "code=0"
rem target also contains the finished website and the photos for its screenshots, dist the installers.
for %%f in (target dist experiments\mask-models\target website\__pycache__ packaging\__pycache__ packaging\linux\__pycache__) do call :delete "%%f"
rem Keeps the window open after a double click, so that the error can be read.
if not "%code%"=="0" pause
if "%code%"=="0" echo Done.
exit /b %code%

:delete
if not exist "%~dp0%~1" exit /b 0
echo Deleting %~1
rmdir /s /q "%~dp0%~1"
rem rmdir does not report every error through errorlevel.
if not exist "%~dp0%~1" exit /b 0
echo %~1 could not be deleted completely. Is speedRaw or a build still running?
set "code=1"
exit /b 0
