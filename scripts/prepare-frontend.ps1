#Requires -Version 7.0
<#
.SYNOPSIS
    在 CI 里构建 Tauri 的前端产物。

.DESCRIPTION
    为什么需要显式跑这一步：Tauri 的 build script（tauri-build）在编译期就会检查
    tauri.conf.json 里的 frontendDist 目录是否存在，不存在直接编译失败。所以
    \`cargo build\` / \`cargo check\` 之前必须先有前端产物 —— 光靠 tauri.conf.json 里
    的 beforeBuildCommand 是来不及的（那是 tauri build 的阶段才跑）。

    没有前端目录、没有 package.json、package.json 里没有 build 脚本时，统统
    跳过并退出码 0。这是预期情况，不是错误。

.PARAMETER FrontendDir
    前端目录（相对仓库根）。留空则用 detect-tauri.ps1 探测的结果。

.PARAMETER InstallCommand
    覆盖依赖安装命令。留空则按 package-lock.json / pnpm-lock.yaml / yarn.lock 自动判断。

.EXAMPLE
    pwsh -NoProfile -File .\scripts\prepare-frontend.ps1

.NOTES
    维护者：ci-release。
#>
[CmdletBinding()]
param(
    [string]$FrontendDir = '',
    [string]$InstallCommand = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $repoRoot) { $repoRoot = (Get-Location).Path }

function Write-Step {
    param([string]$Text)
    Write-Host ''
    Write-Host "==> $Text" -ForegroundColor Cyan
}

if (-not $FrontendDir) {
    $detected = & (Join-Path $PSScriptRoot 'detect-tauri.ps1') -RepoRoot $repoRoot
    $line = @($detected) | Where-Object { $_ -like 'frontend_dir=*' } | Select-Object -First 1
    if ($line) { $FrontendDir = $line.Substring('frontend_dir='.Length).Trim() }
}

if (-not $FrontendDir) {
    Write-Host '  没有探测到前端目录，跳过前端构建。' -ForegroundColor Yellow
    Write-Host '  （ui/ 由 app-shell 负责，还没落地时这就是正常情况。）' -ForegroundColor DarkGray
    exit 0
}

$dir = $FrontendDir
if (-not [System.IO.Path]::IsPathRooted($dir)) { $dir = Join-Path $repoRoot $FrontendDir }
if (-not (Test-Path -LiteralPath $dir -PathType Container)) {
    Write-Host "  前端目录不存在：$dir，跳过。" -ForegroundColor Yellow
    exit 0
}

$pkgPath = Join-Path $dir 'package.json'
if (-not (Test-Path -LiteralPath $pkgPath -PathType Leaf)) {
    Write-Host "  $dir 下没有 package.json，跳过前端构建。" -ForegroundColor Yellow
    exit 0
}

$pkg = Get-Content -LiteralPath $pkgPath -Raw -Encoding utf8 | ConvertFrom-Json
$hasBuildScript = $false
if ($pkg.PSObject.Properties.Name -contains 'scripts' -and $pkg.scripts) {
    $hasBuildScript = ($pkg.scripts.PSObject.Properties.Name -contains 'build')
}
if (-not $hasBuildScript) {
    Write-Host "  package.json 里没有 build 脚本，跳过前端构建。" -ForegroundColor Yellow
    exit 0
}

$npm = Get-Command 'npm' -CommandType Application -ErrorAction SilentlyContinue
if (-not $npm) {
    throw '     找不到 npm，但仓库里有前端项目。请在 workflow 里加 actions/setup-node。'
}

Write-Step "安装前端依赖：$dir"
Push-Location -LiteralPath $dir
try {
    if ($InstallCommand) {
        Write-Host "  自定义安装命令: $InstallCommand" -ForegroundColor DarkGray
        Invoke-Expression $InstallCommand
        $installCode = $LASTEXITCODE
    }
    elseif (Test-Path -LiteralPath (Join-Path $dir 'pnpm-lock.yaml')) {
        Write-Host '  检测到 pnpm-lock.yaml' -ForegroundColor DarkGray
        & npm install -g pnpm
        if ($LASTEXITCODE -ne 0) { throw 'pnpm 安装失败。' }
        & pnpm install --frozen-lockfile
        $installCode = $LASTEXITCODE
    }
    elseif (Test-Path -LiteralPath (Join-Path $dir 'yarn.lock')) {
        Write-Host '  检测到 yarn.lock' -ForegroundColor DarkGray
        & npm install -g yarn
        if ($LASTEXITCODE -ne 0) { throw 'yarn 安装失败。' }
        & yarn install --frozen-lockfile
        $installCode = $LASTEXITCODE
    }
    elseif (Test-Path -LiteralPath (Join-Path $dir 'package-lock.json')) {
        Write-Host '  检测到 package-lock.json，用 npm ci' -ForegroundColor DarkGray
        & npm ci
        $installCode = $LASTEXITCODE
    }
    else {
        Write-Host '  没有锁文件，退化成 npm install' -ForegroundColor DarkGray
        & npm install
        $installCode = $LASTEXITCODE
    }

    if ($installCode -ne 0) {
        throw "前端依赖安装失败（exit $installCode）。"
    }

    Write-Step '构建前端（npm run build）'
    & npm run build
    if ($LASTEXITCODE -ne 0) {
        throw "前端构建失败（exit $LASTEXITCODE）。Tauri 的 frontendDist 会不存在，后面的 cargo 步骤一定会挂。"
    }
}
finally {
    Pop-Location
}

Write-Host ''
Write-Host '  前端构建完成。' -ForegroundColor Green
exit 0
