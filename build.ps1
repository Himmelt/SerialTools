# Build SerialTools and copy the single-file exe into the project dist/ folder.
# Compilation still uses the shared cargo target dir (saves disk, reuses deps);
# only the final exe is copied into the project.
#
# Usage:
#   .\build.ps1            # release build
#   .\build.ps1 -Debug     # debug build
param([switch]$Debug)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path

# Rust is installed under D:\tools on this machine; set it if the session has none.
if (-not $env:CARGO_HOME) { $env:CARGO_HOME = 'D:\tools\cargo' }
if (-not $env:RUSTUP_HOME) { $env:RUSTUP_HOME = 'D:\tools\rustup' }

# Windows MSVC linker environment. The VS 18 install is a stripped-down setup
# (no vcvars64.bat, no MSVC include dir), so we point at the complete
# VS 2022 BuildTools toolchain + Windows SDK explicitly.
$bt = 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207'
$sdkVer = '10.0.26100.0'
$sdk = "C:\Program Files (x86)\Windows Kits\10"
$env:PATH = "$bt\bin\HostX64\x64;$env:PATH"
$env:INCLUDE = "$bt\include;$sdk\Include\$sdkVer\ucrt;$sdk\Include\$sdkVer\um;$sdk\Include\$sdkVer\shared"
$env:LIB = "$bt\lib\x64;$sdk\Lib\$sdkVer\ucrt\x64;$sdk\Lib\$sdkVer\um\x64"

$profile = if ($Debug) { 'debug' } else { 'release' }

# 1) Frontend: React + Vite (ui-react) -> ui-react/dist, embedded into the exe by Tauri.
$ui = Join-Path $root 'ui-react'
Push-Location $ui
try {
    if (-not (Test-Path -LiteralPath (Join-Path $ui 'node_modules'))) {
        npm install --registry=https://mirrors.cloud.tencent.com/npm/
        if ($LASTEXITCODE -ne 0) { throw "npm install failed (exit code $LASTEXITCODE)" }
    }
    npm run build
    if ($LASTEXITCODE -ne 0) { throw "frontend build failed (exit code $LASTEXITCODE)" }
}
finally {
    Pop-Location
}

# 2) Backend: Rust / Tauri.
Push-Location (Join-Path $root 'src-tauri')
try {
    # Ask cargo where it puts artifacts (works for both shared and project-local target dirs).
    $meta = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
    $targetDir = $meta.target_directory

    if ($Debug) { cargo build } else { cargo build --release }
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed (exit code $LASTEXITCODE)" }
}
finally {
    Pop-Location
}

$exe = Join-Path $targetDir "$profile\serialtools.exe"
if (-not (Test-Path -LiteralPath $exe)) { throw "build artifact not found: $exe" }

$dist = Join-Path $root 'dist'
if (-not (Test-Path -LiteralPath $dist)) { New-Item -ItemType Directory -Path $dist | Out-Null }

$out = Join-Path $dist 'serialtools.exe'
$locked = $false
try {
    Copy-Item -LiteralPath $exe -Destination $out -Force -ErrorAction Stop
}
catch {
    $locked = $true
}

if ($locked) {
    # The old exe is running and locked by Windows. Write a timestamped copy
    # instead so the fresh build is still usable; warn loudly about the stale main file.
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $alt = Join-Path $dist "serialtools-$stamp.exe"
    Copy-Item -LiteralPath $exe -Destination $alt -Force -ErrorAction Stop
    $out = $alt
    Write-Host "NOTE: dist\serialtools.exe is locked (app running). Wrote a fresh copy here instead:"
}

$item = Get-Item -LiteralPath $out
$size = [math]::Round($item.Length / 1MB, 2)
Write-Host "OUTPUT: $out ($size MB, $profile)"
if ($locked) {
    Write-Host "WARNING: dist\serialtools.exe is STALE. Close the running app and re-run this script to replace it."
}
