# Builds APM for Windows and, if Inno Setup is installed, makes the installer.
#
# Usage (in PowerShell, from the project folder):
#   powershell -ExecutionPolicy Bypass -File .\build-windows.ps1 -FfmpegDir "C:\dev\ffmpeg\ffmpeg-XXXX-essentials_build"
#
# -FfmpegDir is the folder you unzipped FFmpeg into (the one that has a "bin" folder inside).

param(
    [Parameter(Mandatory = $true)]
    [string]$FfmpegDir
)

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

# --- Find the FFmpeg programs ---
$bin = $FfmpegDir
if (Test-Path (Join-Path $FfmpegDir "bin\ffmpeg.exe")) {
    $bin = Join-Path $FfmpegDir "bin"
}
foreach ($f in @("ffmpeg.exe", "ffprobe.exe", "ffplay.exe")) {
    if (-not (Test-Path (Join-Path $bin $f))) {
        throw "Could not find $f in '$bin'. Point -FfmpegDir at the folder you unzipped FFmpeg into."
    }
}

# --- Version number from Cargo.toml ---
$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $version) { throw "Could not read the version from Cargo.toml." }

# --- Build ---
Write-Host "== Building APM $version (a few minutes the first time)"
cargo build --release --bin apm
if ($LASTEXITCODE -ne 0) { throw "The build failed. See the messages above." }

# --- Collect everything that goes into the installer ---
Write-Host "== Collecting files"
if (Test-Path dist) { Remove-Item -Recurse -Force dist }
New-Item -ItemType Directory -Path dist\licenses | Out-Null

Copy-Item target\release\apm.exe dist\
foreach ($f in @("ffmpeg.exe", "ffprobe.exe", "ffplay.exe")) {
    Copy-Item (Join-Path $bin $f) dist\
}

# FFmpeg's own licence files, if the download included them
foreach ($doc in @("LICENSE", "README.txt")) {
    $p = Join-Path $FfmpegDir $doc
    if (Test-Path $p) { Copy-Item $p ("dist\licenses\ffmpeg-" + $doc) }
}

# A note about FFmpeg, its version, and where to get its source code
$ffver = (& (Join-Path $bin "ffmpeg.exe") -version | Select-Object -First 1)
@"
APM includes FFmpeg (ffmpeg.exe, ffprobe.exe and ffplay.exe), which is free software
licensed under the GNU General Public License (see the ffmpeg-LICENSE file in this folder).

Version included with this release:
  $ffver

APM runs FFmpeg as a separate program. The FFmpeg source code and build
information are available here:
  https://ffmpeg.org/download.html
  https://www.gyan.dev/ffmpeg/builds/
"@ | Set-Content -Encoding UTF8 dist\licenses\FFMPEG.txt

Write-Host "Files ready in the 'dist' folder."

# --- Make the installer, if Inno Setup is installed ---
$candidates = @(
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "${env:ProgramFiles(x86)}\Inno Setup 7\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 7\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 7\ISCC.exe"
)
$iscc = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1

if (-not $iscc) {
    Write-Host ""
    Write-Host "Inno Setup was not found, so no installer was made."
    Write-Host "Install it from https://jrsoftware.org/isdl.php and run this script again."
    Write-Host "You can already try the program: dist\apm.exe"
    exit 0
}

Write-Host "== Making the installer"
& $iscc "/DAppVersion=$version" installer\apm.iss
if ($LASTEXITCODE -ne 0) { throw "Making the installer failed. See the messages above." }

Write-Host ""
Write-Host "Done. Your installer:"
Get-ChildItem build\windows\*.exe | ForEach-Object { Write-Host ("  " + $_.FullName + "  (" + [math]::Round($_.Length / 1MB, 1) + " MB)") }
