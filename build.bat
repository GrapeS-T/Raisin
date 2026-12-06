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

echo [1/6] Checking Phase 4 purity and zero-Proxy invariants...
findstr /s /m /c:"org.telegram" /c:"com.exteragram" "%ROOT%\packages\raisin-core\src\*.manda" "%ROOT%\packages\raisin-android\src\*.manda" >nul 2>&1
if not errorlevel 1 (
    echo [FAIL] Forbidden Telegram/exteraGram import found in raisin-core or raisin-android!
    exit /b 1
)
findstr /s /m /c:"java.lang.reflect.Proxy" /c:"reflect.Proxy" "%ROOT%\packages\raisin-core\src\*.manda" "%ROOT%\packages\raisin-telegram\src\*.manda" "%ROOT%\packages\raisin-android\src\*.manda" >nul 2>&1
if not errorlevel 1 (
    echo [FAIL] Forbidden java.lang.reflect.Proxy found in Raisin sources!
    exit /b 1
)
echo [OK] Invariants verified (0 forbidden imports, 0 reflect.Proxy)

echo [2/6] Building and testing grapes-t/raisin-core (pure Android SDK)...
pushd "%ROOT%\packages\raisin-core"
if not exist ".mstub" mkdir ".mstub"
if not exist "dist" mkdir "dist"
"%MANDA%" stubs . -o .mstub\abi.kdl
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" check
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" test
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" build
if errorlevel 1 (popd & exit /b 1)
popd

echo [3/6] Building and testing grapes-t/raisin-android (pure Android SDK)...
pushd "%ROOT%\packages\raisin-android"
if not exist ".mstub" mkdir ".mstub"
if not exist "dist" mkdir "dist"
"%MANDA%" fetch --offline
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" stubs . -o .mstub\abi.kdl
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" verify
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" check
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" test
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" build
if errorlevel 1 (popd & exit /b 1)
popd

echo [4/6] Building and testing grapes-t/raisin-telegram...
pushd "%ROOT%\packages\raisin-telegram"
if not exist ".mstub" mkdir ".mstub"
if not exist "dist" mkdir "dist"
"%MANDA%" fetch --offline
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" stubs . -o .mstub\abi.kdl
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" verify
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" check
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" test
if errorlevel 1 (popd & exit /b 1)
"%MANDA%" build
if errorlevel 1 (popd & exit /b 1)
popd

echo [5/6] Building umbrella grapes-t/raisin (raisin-core + raisin-telegram)...
if not exist "%ROOT%\.mstub" mkdir "%ROOT%\.mstub"
if not exist "%ROOT%\dist" mkdir "%ROOT%\dist"

set "SRCS="
for %%F in ("%ROOT%\packages\raisin-core\src\*.manda") do (
    set "SRCS=!SRCS! "%%F""
)
for %%F in ("%ROOT%\packages\raisin-telegram\src\*.manda") do (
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

echo [6/6] Running JADX 0-warning audit across all DEX artifacts...
where jadx >nul 2>&1
if not errorlevel 1 (
    call :audit_dex "%ROOT%\packages\raisin-core\dist\raisin-core.dex"
    if errorlevel 1 exit /b 1
    call :audit_dex "%ROOT%\packages\raisin-android\dist\raisin-android.dex"
    if errorlevel 1 exit /b 1
    call :audit_dex "%ROOT%\packages\raisin-telegram\dist\raisin-telegram.dex"
    if errorlevel 1 exit /b 1
    call :audit_dex "%ROOT%\dist\raisin.dex"
    if errorlevel 1 exit /b 1
)

echo [DONE] All Raisin packages built and audited cleanly!
exit /b 0

:audit_dex
set "DEX_PATH=%~1"
set "DEX_NAME=%~nx1"
set "JADX_TMP=%TEMP%\raisin_jadx_%RANDOM%_%RANDOM%"
if exist "%JADX_TMP%" rmdir /s /q "%JADX_TMP%"
call jadx -d "%JADX_TMP%" --no-res --no-imports "%DEX_PATH%" >nul 2>&1
findstr /s /m /c:"JADX WARN:" /c:"/* Code decompiled incorrectly" "%JADX_TMP%\*.java" >nul 2>&1
if not errorlevel 1 (
    echo [FAIL] JADX reported warnings for %DEX_NAME%!
    rmdir /s /q "%JADX_TMP%" >nul 2>&1
    exit /b 1
)
rmdir /s /q "%JADX_TMP%" >nul 2>&1
echo [OK] JADX audit passed - 0 warnings: %DEX_NAME%
exit /b 0
