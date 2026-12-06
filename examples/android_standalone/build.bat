@echo off
setlocal enabledelayedexpansion

set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"
set "RAISIN_ROOT=%ROOT%\..\.."

if defined MANDA_BIN (
    set "MANDA=%MANDA_BIN%"
) else if exist "%RAISIN_ROOT%\..\manda.exe" (
    set "MANDA=%RAISIN_ROOT%\..\manda.exe"
) else (
    set "MANDA=manda"
)

if defined RAISIN_GEN_BIN (
    set "RAISIN_GEN=%RAISIN_GEN_BIN%"
) else if exist "%RAISIN_ROOT%\..\raisin-gen.exe" (
    set "RAISIN_GEN=%RAISIN_ROOT%\..\raisin-gen.exe"
) else (
    set "RAISIN_GEN=raisin-gen"
)

if not exist "%ROOT%\dist" mkdir "%ROOT%\dist"

echo [1/4] Generating direct-lowered UI via raisin-gen...
"%RAISIN_GEN%" --config "%ROOT%\raisin.kdl"
if errorlevel 1 exit /b 1

echo [2/4] Type-checking standalone Android app (zero Telegram stubs, zero KDL runtime)...
set "SRCS="%ROOT%\src\main_activity.manda" "%ROOT%\gen\counter_ui_gen.manda""
for %%F in ("%RAISIN_ROOT%\packages\raisin-core\src\*.manda") do (
    if /I not "%%~nxF"=="raisin_kdl.manda" if /I not "%%~nxF"=="raisin_kdl_node.manda" (
        set "SRCS=!SRCS! "%%F""
    )
)
for %%F in ("%RAISIN_ROOT%\packages\raisin-android\src\*.manda") do (
    set "SRCS=!SRCS! "%%F""
)

"%MANDA%" check !SRCS! --contracts guard
if errorlevel 1 exit /b 1

echo [3/4] Compiling standalone Android DEX...
"%MANDA%" build !SRCS! -o "%ROOT%\dist\android_standalone.dex" --contracts guard
if errorlevel 1 exit /b 1

echo [4/4] Auditing DEX with JADX (0 warnings, 0 KDL classes)...
where jadx >nul 2>&1
if not errorlevel 1 (
    set "JADX_TMP=%TEMP%\raisin_android_demo_jadx_%RANDOM%"
    if exist "!JADX_TMP!" rmdir /s /q "!JADX_TMP!"
    call jadx -d "!JADX_TMP!" --no-res --no-imports "%ROOT%\dist\android_standalone.dex" >nul 2>&1
    findstr /s /m /c:"JADX WARN:" /c:"/* Code decompiled incorrectly" "!JADX_TMP!\*.java" >nul 2>&1
    if not errorlevel 1 (
        echo [FAIL] JADX reported warnings!
        rmdir /s /q "!JADX_TMP!" >nul 2>&1
        exit /b 1
    )
    if exist "!JADX_TMP!\sources\org\grapesnt\raisin\RaisinKdl.java" (
        echo [FAIL] RaisinKdl should be stripped in direct mode!
        rmdir /s /q "!JADX_TMP!" >nul 2>&1
        exit /b 1
    )
    rmdir /s /q "!JADX_TMP!" >nul 2>&1
    echo [OK] JADX audit passed: 0 warnings, 0 KDL runtime classes
)

echo [DONE] %ROOT%\dist\android_standalone.dex
exit /b 0
