#Requires -Version 7.0
<#
.SYNOPSIS
    探测仓库里 Tauri 项目的位置和前端目录，输出 GitHub Actions 能直接吃的 KEY=VALUE 行。

.DESCRIPTION
    为什么需要它：UI 技术栈是 Tauri 2.x，但 app-shell 那边的目录布局还没最终锁死。
    与其在 workflow 里写死 crates/runtoy-app，不如每次都探一遍。探测不到不算错，
    只是把 tauri_found 输出成 false，后面依赖它的步骤会被 if 条件跳过。

    输出（每行一个，直接 append 到 $GITHUB_OUTPUT）：

        tauri_found    true | false
        project_path   tauri 项目根目录，相对仓库根，例如 crates/runtoy-app（没找到时为空）
        frontend_dir   前端目录，相对仓库根，包含 package.json（没找到时为空）
        has_before_build_command  true | false，tauri.conf.json 里有没有 beforeBuildCommand

.PARAMETER RepoRoot
    仓库根。默认取本脚本的上一级目录。

.EXAMPLE
    ./scripts/detect-tauri.ps1

.NOTES
    维护者：ci-release。
#>
[CmdletBinding()]
param(
    [string]$RepoRoot = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if (-not $RepoRoot) {
    $RepoRoot = Split-Path -Parent $PSScriptRoot
    if (-not $RepoRoot) { $RepoRoot = (Get-Location).Path }
}

function To-Relative {
    param([string]$FullPath, [string]$Root)
    $rootFull = [System.IO.Path]::GetFullPath($Root).TrimEnd('\', '/')
    $pathFull = [System.IO.Path]::GetFullPath($FullPath)
    if ($pathFull.StartsWith($rootFull, [StringComparison]::OrdinalIgnoreCase)) {
        $rel = $pathFull.Substring($rootFull.Length).TrimStart('\', '/')
        return $rel.Replace('\', '/')
    }
    return $pathFull
}

# ---------------------------------------------------------------------------
# 1. 找 tauri.conf.json
#    tauri v2 里这个文件一定在项目根（和它的 Cargo.toml 同级），前端产物路径由
#    build.frontendDist 指过去。已知的落点按优先级排，最后再兜底搜索一层。
# ---------------------------------------------------------------------------
$knownSpots = @(
    'crates/runtoy-app/tauri.conf.json'
    'crates/runtoy-app/src-tauri/tauri.conf.json'
    'src-tauri/tauri.conf.json'
    'tauri.conf.json'
)

$configPath = $null
foreach ($spot in $knownSpots) {
    $candidate = Join-Path $RepoRoot $spot
    if (Test-Path -LiteralPath $candidate -PathType Leaf) {
        $configPath = Get-Item -LiteralPath $candidate
        break
    }
}

if (-not $configPath) {
    $found = @(
        Get-ChildItem -LiteralPath $RepoRoot -Filter 'tauri.conf.json' -Recurse -File -Depth 4 -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -notmatch '[\\/](target|node_modules|\.git)[\\/]' }
    )
    if ($found.Count -eq 1) {
        $configPath = $found[0]
    }
    elseif ($found.Count -gt 1) {
        # 多个就取路径最短的那个（最可能是主项目），并把候选打出来方便排查。
        $sorted = $found | Sort-Object { $_.FullName.Length }
        $configPath = $sorted[0]
        Write-Host "找到多个 tauri.conf.json，取路径最短的：$($configPath.FullName)" -ForegroundColor Yellow
        foreach ($c in $sorted) { Write-Host "  候选: $($c.FullName)" -ForegroundColor Yellow }
    }
}

if (-not $configPath) {
    Write-Host '没有找到 tauri.conf.json —— 说明 Tauri 应用壳还没落地（app-shell 负责）。' -ForegroundColor DarkGray
    # 下面四行必须走 Write-Output：调用方是 `$x = @(& script)` 捕获的，Write-Host 捕获不到。
    Write-Output 'tauri_found=false'
    Write-Output 'project_path='
    Write-Output 'frontend_dir='
    Write-Output 'has_before_build_command=false'
    exit 0
}

$projectPath = To-Relative -FullPath $configPath.DirectoryName -Root $RepoRoot
Write-Host "找到 tauri.conf.json：$($configPath.FullName)" -ForegroundColor DarkGray
Write-Output 'tauri_found=true'

# ---------------------------------------------------------------------------
# 2. 解析 beforeBuildCommand（决定要不要我们在 CI 里显式跑前端构建）
# ---------------------------------------------------------------------------
$hasBeforeBuild = 'false'
try {
    $json = Get-Content -LiteralPath $configPath.FullName -Raw -Encoding utf8 | ConvertFrom-Json
    if ($json.build -and $json.build.PSObject.Properties.Name -contains 'beforeBuildCommand') {
        if ($json.build.beforeBuildCommand) { $hasBeforeBuild = 'true' }
    }
}
catch {
    Write-Host "警告：tauri.conf.json 解析失败（$($_.Exception.Message)）。假定有 beforeBuildCommand。" -ForegroundColor Yellow
    $hasBeforeBuild = 'true'
}
Write-Output "project_path=$projectPath"
Write-Output "has_before_build_command=$hasBeforeBuild"

# ---------------------------------------------------------------------------
# 3. 找前端目录
# ---------------------------------------------------------------------------
$frontendCandidates = @(
    (Join-Path $RepoRoot 'ui')
    (Join-Path $RepoRoot $projectPath)
    (Join-Path (Join-Path $RepoRoot $projectPath) 'ui')
    $RepoRoot
)

$frontendDir = ''
foreach ($dir in $frontendCandidates) {
    if (-not $dir) { continue }
    $pkg = Join-Path $dir 'package.json'
    if (Test-Path -LiteralPath $pkg -PathType Leaf) {
        $frontendDir = To-Relative -FullPath $dir -Root $RepoRoot
        if (-not $frontendDir) { $frontendDir = '.' }
        break
    }
}

if (-not $frontendDir) {
    $pkgFiles = @(
        Get-ChildItem -LiteralPath $RepoRoot -Filter 'package.json' -Recurse -File -Depth 3 -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -notmatch '[\\/](target|node_modules|\.git)[\\/]' }
    )
    if ($pkgFiles.Count -ge 1) {
        $best = $pkgFiles | Sort-Object { $_.FullName.Length } | Select-Object -First 1
        $frontendDir = To-Relative -FullPath $best.DirectoryName -Root $RepoRoot
        if (-not $frontendDir) { $frontendDir = '.' }
    }
}

Write-Output "frontend_dir=$frontendDir"
exit 0