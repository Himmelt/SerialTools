<#
.SYNOPSIS
    构建 SerialTools，并把可执行文件复制到仓库根目录 dist\。
.DESCRIPTION
    - 统一构建 Tauri 壳与 GPUI 壳：
        dist\serialtools-tauri.exe
        dist\serialtools-gpui.exe
    - 工具链位置现场探测（vswhere → vcvars64.bat），不写死本机路径。
    - cargo 的 target 目录可能被全局配置重定向，这里用 `cargo metadata` 查真实路径。
    - 默认 debug；加 -Release 构建发布版；-App 选择只构建某一端（默认 all）。
.EXAMPLE
    .\Tools\build.ps1
    .\Tools\build.ps1 -Release
    .\Tools\build.ps1 -App tauri -Release
    .\Tools\build.ps1 -App gpui
#>
[CmdletBinding()]
param(
    [ValidateSet('all', 'tauri', 'gpui')]
    [string]$App = 'all',

    [switch]$Release
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $repoRoot

$profile = 'debug'
if ($Release) { $profile = 'release' }

# 1) 装配 MSVC 环境（已在 VS 开发者命令行里时可忽略探测失败）
function Initialize-MsvcEnvironment {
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
}

function Get-TargetDirectory {
    $meta = & cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata 失败' }
    return $meta.target_directory
}

# 2) 构建指定 crate
function Build-CargoPackage {
    param([string]$Package)
    $cargoArgs = @('build', '-p', $Package)
    if ($Release) { $cargoArgs += '--release' }
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo $($cargoArgs -join ' ') 失败（退出码 $LASTEXITCODE）"
    }
}

# 3) 产物落位到根目录 dist\
function Publish-Artifact {
    param(
        [string]$Source,
        [string]$Name
    )
    if (-not (Test-Path -LiteralPath $Source)) {
        throw "未找到构建产物：$Source"
    }
    $dist = Join-Path $repoRoot 'dist'
    New-Item -ItemType Directory -Force -Path $dist | Out-Null
    $dest = Join-Path $dist $Name
    try {
        Copy-Item -LiteralPath $Source -Destination $dest -Force
    }
    catch {
        # 目标被正在运行的实例占用：把旧文件改名让位（进程继续用旧映像），再复制新产物
        $base = [System.IO.Path]::GetFileNameWithoutExtension($Name)
        $backup = Join-Path $dist ("{0}.{1}.bak.exe" -f $base, (Get-Date -Format 'HHmmss'))
        try {
            Move-Item -LiteralPath $dest -Destination $backup -Force
            Copy-Item -LiteralPath $Source -Destination $dest -Force
            Write-Warning "旧产物被占用，已改名保留：$backup（关闭旧窗口后可删除）"
        }
        catch {
            throw "复制到 ${dest} 失败（目标被占用？关闭正在运行的 SerialTools 后重试）：$($_.Exception.Message)"
        }
    }
    $size = [math]::Round((Get-Item -LiteralPath $dest).Length / 1MB, 1)
    Write-Host "已构建：$dest（$size MB）"
}

function Build-Tauri {
    # 先构建前端（tauri::generate_context! 编译期会读取 frontendDist）
    $ui = Join-Path $repoRoot 'Tauri2\ui-react'
    if (-not (Test-Path -LiteralPath (Join-Path $ui 'node_modules'))) {
        throw '未找到 Tauri2\ui-react\node_modules，请先在该目录执行 npm install（腾讯云镜像）'
    }
    $npm = Get-Command npm.cmd -ErrorAction SilentlyContinue
    if (-not $npm) { $npm = Get-Command npm -ErrorAction SilentlyContinue }
    if (-not $npm) { throw '未找到 npm（需要 Node.js 22+）' }
    Push-Location -LiteralPath $ui
    try {
        & $npm.Path run build
        if ($LASTEXITCODE -ne 0) { throw "前端构建失败（退出码 $LASTEXITCODE）" }
    }
    finally {
        Pop-Location
    }
    Build-CargoPackage 'serialtools'
    $src = Join-Path (Join-Path (Get-TargetDirectory) $profile) 'serialtools.exe'
    Publish-Artifact -Source $src -Name 'serialtools-tauri.exe'
}

function Build-Gpui {
    Build-CargoPackage 'serialtools-gpui'
    $src = Join-Path (Join-Path (Get-TargetDirectory) $profile) 'serialtools-gpui.exe'
    Publish-Artifact -Source $src -Name 'serialtools-gpui.exe'
}

Initialize-MsvcEnvironment

switch ($App) {
    'tauri' { Build-Tauri }
    'gpui' { Build-Gpui }
    'all' {
        Build-Tauri
        Build-Gpui
    }
}
