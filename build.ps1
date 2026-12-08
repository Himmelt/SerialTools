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

$profile = if ($Debug) { 'debug' } else { 'release' }

# 1) Frontend: React + Vite (ui-react) -> ui-react/dist, embedded into the exe by Tauri.
$ui = Join-Path $root 'ui-react'
Push-Location $ui
try {
    if (-not (Test-Path -LiteralPath (Join-Path $ui 'node_modules'))) {
        npm install --registry=https://registry.npmmirror.com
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
try {
    Copy-Item -LiteralPath $exe -Destination $out -Force
}
catch {
    # 旧版正在运行时 exe 会被 Windows 锁定；改为输出带时间戳的副本，不当构建失败
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $alt = Join-Path $dist "serialtools-$stamp.exe"
    Copy-Item -LiteralPath $exe -Destination $alt -Force
    $out = $alt
    Write-Host "NOTE: 原 exe 正在运行，已改为输出副本：$alt"
}

$size = [math]::Round((Get-Item -LiteralPath $out).Length / 1MB, 2)
Write-Host "OUTPUT: $out ($size MB, $profile)"
