@echo off
setlocal

set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"

if defined MANDA_BIN (
    set "MANDA=%MANDA_BIN%"
) else if exist "%ROOT%\..\..\..\manda.exe" (
    set "MANDA=%ROOT%\..\..\..\manda.exe"
) else (
    set "MANDA=manda"
)

if defined RAISIN_GEN (
    set "GEN=%RAISIN_GEN%"
) else if exist "%ROOT%\..\..\tools\raisin-gen\target\release\raisin-gen.exe" (
    set "GEN=%ROOT%\..\..\tools\raisin-gen\target\release\raisin-gen.exe"
) else if exist "%ROOT%\..\..\..\raisin-gen.exe" (
    set "GEN=%ROOT%\..\..\..\raisin-gen.exe"
) else (
    set "GEN=raisin-gen"
)

pushd "%ROOT%" >nul

if not exist "ExteraWeather\res\dex" mkdir "ExteraWeather\res\dex"
if not exist "builds" mkdir "builds"

"%GEN%" --config raisin.kdl
if errorlevel 1 goto :fail

"%MANDA%" verify
if errorlevel 1 goto :fail

"%MANDA%" test manda_src\weather_models.manda
if errorlevel 1 goto :fail

"%MANDA%" check
if errorlevel 1 goto :fail

"%MANDA%" build
if errorlevel 1 goto :fail

powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "$ErrorActionPreference = 'Stop';" ^
  "Add-Type -AssemblyName System.IO.Compression;" ^
  "Add-Type -AssemblyName System.IO.Compression.FileSystem;" ^
  "$root = (Get-Location).Path;" ^
  "$out = Join-Path $root 'builds\ExteraWeather-1.0.0.elyx';" ^
  "if (Test-Path $out) { Remove-Item -Force $out };" ^
  "$fs = [System.IO.File]::Open($out, [System.IO.FileMode]::Create);" ^
  "$zip = New-Object System.IO.Compression.ZipArchive($fs, [System.IO.Compression.ZipArchiveMode]::Create, $false);" ^
  "try {" ^
  "  [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $root 'refmap.yml'), 'refmap.yml', [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null;" ^
  "  foreach ($d in @('ExteraWeather/', 'ExteraWeather/locales/', 'ExteraWeather/res/', 'ExteraWeather/res/dex/', 'ExteraWeather/res/video/', 'ExteraWeather/src/')) {" ^
  "    $e = $zip.CreateEntry($d);" ^
  "    $e.ExternalAttributes = 0x41ED0010;" ^
  "  }" ^
  "  $files = @(" ^
  "    @('ExteraWeather\meta.yml', 'ExteraWeather/meta.yml')," ^
  "    @('ExteraWeather\locales\strings_en.json', 'ExteraWeather/locales/strings_en.json')," ^
  "    @('ExteraWeather\locales\strings_ru.json', 'ExteraWeather/locales/strings_ru.json')," ^
  "    @('ExteraWeather\res\dex\classes.dex', 'ExteraWeather/res/dex/classes.dex')," ^
  "    @('ExteraWeather\src\__init__.py', 'ExteraWeather/src/__init__.py')," ^
  "    @('ExteraWeather\src\main.py', 'ExteraWeather/src/main.py')" ^
  "  );" ^
  "  foreach ($pair in $files) {" ^
  "    [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $root $pair[0]), $pair[1], [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null;" ^
  "  }" ^
  "  foreach ($mf in (Get-ChildItem (Join-Path $root 'ExteraWeather\res\video') -File | Sort-Object Name)) {" ^
  "    $lvl = if ($mf.Extension -eq '.mp4') { [System.IO.Compression.CompressionLevel]::NoCompression } else { [System.IO.Compression.CompressionLevel]::Optimal };" ^
  "    [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $mf.FullName, ('ExteraWeather/res/video/' + $mf.Name), $lvl) | Out-Null;" ^
  "  }" ^
  "} finally { $zip.Dispose() };" ^
  "$rd = [System.IO.Compression.ZipFile]::OpenRead($out);" ^
  "try {" ^
  "  $names = $rd.Entries | ForEach-Object { $_.FullName };" ^
  "  if ($names -notcontains 'refmap.yml' -or $names -notcontains 'ExteraWeather/res/dex/classes.dex') { throw 'Archive verification failed' };" ^
  "  Write-Host ('[DONE] ' + $out + ' (' + (Get-Item $out).Length + ' bytes, ' + $rd.Entries.Count + ' entries)');" ^
  "} finally { $rd.Dispose() }"
if errorlevel 1 goto :fail

popd >nul
exit /b 0

:fail
popd >nul
exit /b 1
