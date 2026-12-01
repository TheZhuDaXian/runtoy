#Requires -Version 7.0
<#
.SYNOPSIS
    把 tauri-action 构建出来的东西收集成发布用的 dist/。

.DESCRIPTION
    打包本身交给官方 tauri-apps/tauri-action@v0（由它调 tauri build，产出 exe 和
    NSIS 安装包），这个脚本只负责"把散落在 target/ 里的产物整理成有版本号的发布
    资产"，不做任何编译。

        输入（自动搜索）：
            **/bundle/nsis/*.exe         NSIS 安装包
            **/release/*.exe             应用主程序（排除 build script 和 bundle 里的东西）

        输出：
            dist/Runtoy-<version>-x64-portable.zip    exe + PORTABLE-README.txt
            dist/Runtoy-<version>-x64-setup.exe       就是那个 NSIS 安装包
            dist/SHA256SUMS.txt

    任何一样缺了就**硬失败**，绝不静默放过半个包。

.PARAMETER Version
    版本号，必填。

.PARAMETER RepoRoot
    仓库根。默认取脚本上一级目录。

.PARAMETER ExeName
    指定主程序 exe 文件名，用来在多个候选里消歧。留空则按名字优先级猜。

.EXAMPLE
    pwsh -NoProfile -File .\scripts\collect-tauri-artifacts.ps1 -Version 0.1.0

.NOTES
    维护者：ci-release。调用点在 .github/workflows/release.yml。
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [string]$RepoRoot = '',
    [string]$ExeName = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if (-not $RepoRoot) {
    $RepoRoot = Split-Path -Parent $PSScriptRoot
    if (-not $RepoRoot) { $RepoRoot = (Get-Location).Path }
}

$Version = $Version.Trim()
if ($Version -notmatch '^\d+\.\d+\.\d+') {
    throw "版本号 '$Version' 不像 semver。收集产物中止，避免产出命名异常的文件。"
}

function Write-Step { param([string]$Text) Write-Host ''; Write-Host "==> $Text" -ForegroundColor Cyan }

$distDir = Join-Path $RepoRoot 'dist'
if (Test-Path -LiteralPath $distDir) { Remove-Item -LiteralPath $distDir -Recurse -Force }
New-Item -ItemType Directory -Path $distDir -Force | Out-Null

# ---------------------------------------------------------------------------
# 1. NSIS 安装包
# ---------------------------------------------------------------------------
Write-Step '查找 NSIS 安装包'

$nsisCandidates = @(
    Get-ChildItem -LiteralPath $RepoRoot -Filter '*.exe' -Recurse -File -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '[\\/]bundle[\\/]nsis[\\/]' }
)

if ($nsisCandidates.Count -eq 0) {
    Write-Host '  没找到 bundle/nsis/*.exe。' -ForegroundColor Red
    Write-Host '  通常是 tauri build 没带 --bundles nsis，或者 NSIS 打包那一步失败了。' -ForegroundColor Red
    Write-Host '  （没装 NSIS 时，tauri 会自己下载；如果下载被墙，改用 Inno Setup 兜底方案，' -ForegroundColor Yellow
    Write-Host '    见 docs/03-ci-and-release.md 第 9.3 节。）' -ForegroundColor Yellow
    throw '缺少 NSIS 安装包，拒绝产出不完整的发布资产。'
}

$setup = $nsisCandidates | Sort-Object LastWriteTime -Descending | Select-Object -First 1
$setupDest = Join-Path $distDir "Runtoy-$Version-x64-setup.exe"
Copy-Item -LiteralPath $setup.FullName -Destination $setupDest -Force
Write-Host "  源: $($setup.FullName)" -ForegroundColor DarkGray
Write-Host "  目标: $setupDest" -ForegroundColor DarkGray

# ---------------------------------------------------------------------------
# 2. 主程序 exe
# ---------------------------------------------------------------------------
Write-Step '查找应用主程序 exe'

$exeCandidates = @(
    Get-ChildItem -LiteralPath $RepoRoot -Filter '*.exe' -Recurse -File -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '[\\/]release[\\/]' } |
        Where-Object { $_.FullName -notmatch '[\\/]bundle[\\/]' } |
        Where-Object { $_.FullName -notmatch '[\\/]build[\\/]' } |
        Where-Object { $_.BaseName -notmatch '^build[-_]script' }
)

if ($exeCandidates.Count -eq 0) {
    throw '没找到任何 release/*.exe。tauri-action 的构建产物不在预期位置，发布中止。'
}

$mainExe = $null
if ($ExeName) {
    $mainExe = $exeCandidates | Where-Object { $_.Name -eq $ExeName } | Select-Object -First 1
    if (-not $mainExe) {
        $names = ($exeCandidates | ForEach-Object { $_.Name }) -join ', '
        throw "-ExeName '$ExeName' 没有匹配到任何候选。候选：$names"
    }
}
else {
    $preferredNames = @('runtoy', 'runtoy-app', 'Runtoy')
    $mainExe = $exeCandidates | Where-Object { $_.BaseName -in $preferredNames } | Select-Object -First 1
    if (-not $mainExe) {
        $distinct = @($exeCandidates | Sort-Object { $_.FullName.Length })
        $mainExe = $distinct[0]
        if ($distinct.Count -gt 1) {
            $names = ($distinct | ForEach-Object { $_.Name }) -join ', '
            Write-Host "  有多个候选（$names），按路径最短取了 $($mainExe.Name)。" -ForegroundColor Yellow
            Write-Host '  如果取错了，用 -ExeName 显式指定。' -ForegroundColor Yellow
        }
    }
}

Write-Host "  主程序: $($mainExe.FullName)" -ForegroundColor DarkGray
Write-Host ("  大小: {0:N0} 字节" -f $mainExe.Length) -ForegroundColor DarkGray

# ---------------------------------------------------------------------------
# 3. 便携版 zip
# ---------------------------------------------------------------------------
Write-Step '打便携版 zip'

$stageDir = Join-Path $distDir "Runtoy-$Version-x64-portable"
New-Item -ItemType Directory -Path $stageDir -Force | Out-Null
Copy-Item -LiteralPath $mainExe.FullName -Destination (Join-Path $stageDir $mainExe.Name) -Force

# Tauri 应用如果把资源放在 exe 同级目录，这里一起带上（有就带，没有不报错）。
foreach ($sibling in @('resources', 'assets')) {
    $candidate = Join-Path $mainExe.DirectoryName $sibling
    if (Test-Path -LiteralPath $candidate -PathType Container) {
        Copy-Item -LiteralPath $candidate -Destination $stageDir -Recurse -Force
        Write-Host "  + $sibling/" -ForegroundColor DarkGray
    }
}

$stamp = (Get-Date).ToUniversalTime().ToString('yyyy-MM-dd HH:mm:ss')
$readmeBody = @"
Runtoy $Version (portable / x64)
================================

使用方法
  1. 双击 $($mainExe.Name) 启动
  2. 用全局热键唤起命令面板（Win+Alt+Space，可在设置里改）
  3. 不需要时删掉整个目录即可，不写注册表

依赖
  * Microsoft Edge WebView2 Runtime —— Windows 11 自带；
    Windows 10 若没有，装一次：https://developer.microsoft.com/microsoft-edge/webview2/

想装成正常的程序而不是绿色版？用 Runtoy-$Version-x64-setup.exe。

版本 $Version，构建于 $stamp UTC
"@
Set-Content -LiteralPath (Join-Path $stageDir 'PORTABLE-README.txt') -Value $readmeBody -Encoding utf8

$zipPath = Join-Path $distDir "Runtoy-$Version-x64-portable.zip"
Compress-Archive -Path (Join-Path $stageDir '*') -DestinationPath $zipPath -CompressionLevel Optimal -Force

if (-not (Test-Path -LiteralPath $zipPath)) { throw "压缩完 zip 不存在：$zipPath" }

# 解压回来验一遍，绝不允许产出空壳 zip。
$verifyDir = Join-Path ([System.IO.Path]::GetTempPath()) ('runtoy-verify-' + (Get-Random))
try {
    Expand-Archive -LiteralPath $zipPath -DestinationPath $verifyDir -Force
    $verified = @(Get-ChildItem -LiteralPath $verifyDir -Recurse -File)
    if ($verified.Count -eq 0) { throw '便携包解开是空的。' }
    if (-not ($verified | Where-Object { $_.Name -eq $mainExe.Name })) {
        throw "便携包里没有 $($mainExe.Name)。"
    }
    Write-Host "  zip 内文件数: $($verified.Count)" -ForegroundColor DarkGray
}
finally {
    if (Test-Path -LiteralPath $verifyDir) { Remove-Item -LiteralPath $verifyDir -Recurse -Force -ErrorAction SilentlyContinue }
}

Remove-Item -LiteralPath $stageDir -Recurse -Force

# ---------------------------------------------------------------------------
# 4. 校验 + SHA256
# ---------------------------------------------------------------------------
Write-Step '汇总'

$zipInfo  = Get-Item -LiteralPath $zipPath
$setupInfo = Get-Item -LiteralPath $setupDest
if ($zipInfo.Length -lt 4096)    { throw "便携包只有 $($zipInfo.Length) 字节，明显不完整。" }
if ($setupInfo.Length -lt 102400) { throw "安装包只有 $($setupInfo.Length) 字节，明显不完整。" }

$sums = foreach ($f in @($zipInfo, $setupInfo) | Sort-Object Name) {
    $h = (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    "$h  $($f.Name)"
}
Set-Content -LiteralPath (Join-Path $distDir 'SHA256SUMS.txt') -Value $sums -Encoding ascii

Write-Host ''
Write-Host '  ------------------------------------------------------------' -ForegroundColor Green
foreach ($f in @($zipInfo, $setupInfo)) {
    Write-Host ("  {0,-46} {1,8:N2} MB" -f $f.Name, ($f.Length / 1MB)) -ForegroundColor White
}
Write-Host '  ------------------------------------------------------------' -ForegroundColor Green
Get-Content -LiteralPath (Join-Path $distDir 'SHA256SUMS.txt') | Write-Host
exit 0
