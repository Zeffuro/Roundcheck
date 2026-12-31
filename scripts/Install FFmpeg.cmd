@echo off
setlocal
set "RC_DEST=%~dp0ffmpeg.exe"
echo Install FFmpeg 9.1 Essentials for Roundcheck from www.gyan.dev
echo This downloads the Windows build and checks its SHA-256 before extraction.
echo FFmpeg is a separate GPL tool. See https://www.gyan.dev/ffmpeg/builds/
echo.
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -Command ^
  "$ErrorActionPreference='Stop';" ^
  "if ([IO.File]::Exists($env:RC_DEST)) { [Console]::WriteLine('ffmpeg.exe already exists here. No files changed.'); exit 0 };" ^
  "$zip=[IO.Path]::GetTempFileName(); $tmp=$env:RC_DEST+'.'+[guid]::NewGuid().ToString('N')+'.tmp';" ^
  "try {" ^
  "  $local=[IO.Path]::Combine([IO.Path]::GetDirectoryName($env:RC_DEST),'ffmpeg-9.1-essentials_build.zip');" ^
  "  if ([IO.File]::Exists($local)) { [IO.File]::Copy($local,$zip,$true) } else {" ^
  "    & ($env:SystemRoot+'\System32\curl.exe') -fL --proto '=https' --connect-timeout 15 --speed-limit 1024 --speed-time 45 --max-time 900 --output $zip 'https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-essentials_build.zip';" ^
  "    if ($LASTEXITCODE) {throw 'FFmpeg download failed. Please try again or install manually.'}" ^
  "  };" ^
  "  $sha=[Security.Cryptography.SHA256]::Create(); $file=[IO.File]::OpenRead($zip);" ^
  "  try { $hash=[BitConverter]::ToString($sha.ComputeHash($file)).Replace('-','');" ^
  "    if ($hash -ne 'b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd') {throw 'Unexpected FFmpeg archive. Installation cancelled.'};" ^
  "    [void][Reflection.Assembly]::Load('System.IO.Compression.FileSystem, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089'); $archive=[IO.Compression.ZipFile]::OpenRead($zip);" ^
  "  try { [IO.Compression.ZipFileExtensions]::ExtractToFile($archive.GetEntry('ffmpeg-9.1-essentials_build/bin/ffmpeg.exe'),$tmp) } finally { $archive.Dispose() };" ^
  "  } finally { $file.Dispose(); $sha.Dispose() };" ^
  "  [IO.File]::Move($tmp,$env:RC_DEST); [Console]::WriteLine('FFmpeg installed beside Roundcheck.')" ^
  "} finally { [IO.File]::Delete($zip); [IO.File]::Delete($tmp) }"
set "result=%errorlevel%"
if /i not "%~1"=="--no-pause" pause
exit /b %result%
