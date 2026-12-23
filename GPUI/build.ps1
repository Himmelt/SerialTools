<#
.SYNOPSIS
    构建 GPUI 版 SerialTools，并把可执行文件复制到 GPUI\dist。
.DESCRIPTION
    - 工具链位置现场探测（vswhere → vcvars64.bat），不写死本机路径。
    - cargo 的 target 目录可能被全局配置重定向，这里用 `cargo metadata` 查真实路径。
    - 默认 debug；加 -Release 构建发布版。
.EXAMPLE
    .\build.ps1
    .\build.ps1 -Release
#>
[CmdletBinding()]
param(
    [switch]$Release
)

$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot

# 1) 装配 MSVC 环境（已在 VS 开发者命令行里时可忽略探测失败）
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (Test-Path -LiteralPath $vswhere) {
    $vs = & $vswhere -latest -products * `
        -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 `
        -property installationPath
    $vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
    if (Test-Path -LiteralPath $vcvars) {
        cmd /c "`"$vcvars`" >nul && set" | ForEach-Object {
            if ($_ -match '^([^=]+)=(.*)$') {
                Set-Item -Path ('env:' + $matches[1]) -Value $matches[2]
            }
        }
    }
    else {
        Write-Warning "未找到 vcvars64.bat：$vcvars（若已在 VS 开发者命令行中运行可忽略）"
    }
}
else {
    Write-Warning '未找到 vswhere.exe（若已在 VS 开发者命令行中运行可忽略）'
}

# 2) 构建
$profile = if ($Release) { 'release' } else { 'debug' }
$cargoArgs = @('build', '-p', 'serialtools-gpui')
if ($Release) { $cargoArgs += '--release' }
& cargo @cargoArgs
if ($LASTEXITCODE -ne 0) {
    throw "cargo $($cargoArgs -join ' ') 失败（退出码 $LASTEXITCODE）"
}

# 3) 产物落位：dist\serialtools-gpui.exe
$meta = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
$exe = Join-Path (Join-Path $meta.target_directory $profile) 'serialtools-gpui.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    throw "未找到构建产物：$exe"
}

$dist = Join-Path $PSScriptRoot 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$dest = Join-Path $dist 'serialtools-gpui.exe'
try {
    Copy-Item -LiteralPath $exe -Destination $dest -Force
}
catch {
    # 目标被正在运行的实例占用：把旧文件改名让位（进程继续用旧映像），再复制新产物
    $backup = Join-Path $dist ("serialtools-gpui.{0}.bak.exe" -f (Get-Date -Format 'HHmmss'))
    try {
        Move-Item -LiteralPath $dest -Destination $backup -Force
        Copy-Item -LiteralPath $exe -Destination $dest -Force
        Write-Warning "旧产物被占用，已改名保留：$backup（关闭旧窗口后可删除）"
    }
    catch {
        throw "复制到 ${dest} 失败（目标被占用？关闭正在运行的 SerialTools 后重试）：$($_.Exception.Message)"
    }
}

$size = [math]::Round((Get-Item -LiteralPath $dest).Length / 1MB, 1)
Write-Host "已构建：$dest（$size MB）"