@echo off
setlocal enabledelayedexpansion

set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"

if defined MANDA_BIN (
    set "MANDA=%MANDA_BIN%"
) else if exist "%ROOT%\..\manda.exe" (
    set "MANDA=%ROOT%\..\manda.exe"
) else (
    set "MANDA=manda"
)

if defined RAISIN_STUB (
    set "STUB=%RAISIN_STUB%"
) else (
    set "STUB=%ROOT%\..\stubs\exteragram.mstub"
)

if not exist "%STUB%" (
    echo [ERROR] Stub not found: %STUB%
    exit /b 1
)

if not exist "%ROOT%\.mstub" mkdir "%ROOT%\.mstub"
if not exist "%ROOT%\dist" mkdir "%ROOT%\dist"

set "SRCS="
for %%F in ("%ROOT%\src\*.manda") do (
    set "SRCS=!SRCS! "%%F""
)

"%MANDA%" stubs "%ROOT%" -o "%ROOT%\.mstub\abi.kdl"
if errorlevel 1 exit /b 1

"%MANDA%" check !SRCS! -s "%STUB%" --contracts guard
if errorlevel 1 exit /b 1

"%MANDA%" test !SRCS! -s "%STUB%"
if errorlevel 1 exit /b 1

"%MANDA%" build !SRCS! -s "%STUB%" -o "%ROOT%\dist\raisin.dex" --contracts guard
if errorlevel 1 exit /b 1

where jadx >nul 2>&1
if not errorlevel 1 (
    set "JADX_TMP=%TEMP%\raisin_jadx_%RANDOM%"
    if exist "!JADX_TMP!" rmdir /s /q "!JADX_TMP!"
    jadx -d "!JADX_TMP!" --no-res --no-imports "%ROOT%\dist\raisin.dex" >nul 2>&1
    findstr /s /m /c:"JADX WARN:" /c:"/* Code decompiled incorrectly" "!JADX_TMP!\*.java" >nul 2>&1
    if not errorlevel 1 (
        echo [FAIL] JADX reported warnings!
        rmdir /s /q "!JADX_TMP!" >nul 2>&1
        exit /b 1
    )
    rmdir /s /q "!JADX_TMP!" >nul 2>&1
    echo [OK] JADX audit passed: 0 warnings
)

echo [DONE] %ROOT%\dist\raisin.dex
exit /b 0
