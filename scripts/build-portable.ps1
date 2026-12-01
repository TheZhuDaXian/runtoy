#Requires -Version 7.0
<#
.SYNOPSIS
    打便携版 zip：Runtoy-<version>-x64-portable.zip

.DESCRIPTION
    流程：

        1. 探测 cargo（没有就清晰提示并退出码 0，和 check.ps1 一致）
        2. cargo build --workspace --release（除非 -SkipBuild）
        3. 在 target/release 里找出主程序 exe
        4. 把 exe + 资源目录 + README/LICENSE 铺到
           dist/Runtoy-<version>-x64-portable/
        5. 把该目录压成 dist/Runtoy-<version>-x64-portable.zip
        6. 解压回来校验里面确实有那个 exe —— 绝不允许产出一个空壳 zip

    第 4 步铺好的目录（stage 目录）会保留下来，build-installer.ps1 直接拿它当
    Inno Setup 的源目录，不用再铺一遍。

.PARAMETER Version
    版本号。留空则调用 scripts/resolve-version.ps1 自动解析。

.PARAMETER SkipBuild
    不跑 cargo build，直接用 target/release 里现成的产物。CI 里已经编过了就用这个。

.PARAMETER ExePath
    显式指定主程序 exe。留空则自动发现。

.PARAMETER ExtraResources
    额外要打进包里的目录或文件（相对仓库根），例如 -ExtraResources 'plugins'

.EXAMPLE
    pwsh -NoProfile -File .\scripts\build-portable.ps1

.EXAMPLE
    pwsh -NoProfile -File .\scripts\build-portable.ps1 -Version 0.1.0 -SkipBuild

.NOTES
    维护者：ci-release。CI 里的调用点在 .github/workflows/release.yml。
#>
[CmdletBinding()]
param(
    [string]$Version = '',
    [switch]$SkipBuild,
    [string]$ExePath = '',
    [string[]]$ExtraResources = @()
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

# ---------------------------------------------------------------------------
# 0. 前置检查：cargo 在不在
# ---------------------------------------------------------------------------
$cargoCmd = Get-Command 'cargo' -CommandType Application -ErrorAction SilentlyContinue
if (-not $cargoCmd) {
    Write-Host ''
    Write-Host '  ############################################################' -ForegroundColor Yellow
    Write-Host '  #   本机没有 cargo，打包这一步做不了。                     #' -ForegroundColor Yellow
    Write-Host '  #   退出码 0（这不是失败，只是本机不支持）。               #' -ForegroundColor Yellow
    Write-Host '  ############################################################' -ForegroundColor Yellow
    Write-Host ''
    Write-Host '  便携包由 GitHub Actions 在打 tag 时自动产出，不需要本地跑。' -ForegroundColor Gray
    Write-Host '  看 Actions: https://github.com/TheZhuDaXian/runtoy/actions' -ForegroundColor White
    Write-Host '  看发布页:   https://github.com/TheZhuDaXian/runtoy/releases' -ForegroundColor White
    Write-Host ''
    Write-Host '  想在本机打包的话先装 rustup: https://rustup.rs' -ForegroundColor Gray
    Write-Host ''
    exit 0
}

# ---------------------------------------------------------------------------
# 1. 版本号
# ---------------------------------------------------------------------------
Write-Step '解析版本号'
if (-not $Version) {
    $Version = (& (Join-Path $PSScriptRoot 'resolve-version.ps1') | Select-Object -Last 1)
}
if (-not $Version) { throw '版本号为空，打包中止。' }
$Version = $Version.Trim()
if ($Version -notmatch '^\d+\.\d+\.\d+') {
    throw "版本号 '$Version' 不像 semver（期望形如 0.1.0）。打包中止，避免产出命名异常的包。"
}
Write-Host "    版本号: $Version" -ForegroundColor DarkGray

$distDir  = Join-Path $repoRoot 'dist'
$stageDir = Join-Path $distDir "Runtoy-$Version-x64-portable"
$zipPath  = Join-Path $distDir "Runtoy-$Version-x64-portable.zip"

# ---------------------------------------------------------------------------
# 2. 构建
# ---------------------------------------------------------------------------
if (-not $SkipBuild) {
    Write-Step 'cargo build --workspace --release'
    Push-Location -LiteralPath $repoRoot
    try {
        & cargo build --workspace --release
        $buildCode = $LASTEXITCODE
    }
    finally {
        Pop-Location
    }
    if ($buildCode -ne 0) {
        throw "cargo build 失败（exit $buildCode）。修好编译错误再打包；不会产出任何包。"
    }
}
else {
    Write-Host '    -SkipBuild：复用 target/release 里现有产物。' -ForegroundColor DarkGray
}

# ---------------------------------------------------------------------------
# 3. 找主程序 exe
# ---------------------------------------------------------------------------
Write-Step '定位主程序 exe'

$releaseDir = Join-Path $repoRoot 'target/release'
if (-not (Test-Path -LiteralPath $releaseDir)) {
    throw '找不到 target/release。先跑一次 cargo build --release，或者去掉 -SkipBuild。'
}

if ($ExePath) {
    if (-not (Test-Path -LiteralPath $ExePath)) { throw "指定的 exe 不存在：$ExePath" }
    $exe = Get-Item -LiteralPath $ExePath
}
else {
    # 排除构建脚本产物；库 crate 不产出 exe，所以候选一般只有应用壳那一个。
    $candidates = @(
        Get-ChildItem -LiteralPath $releaseDir -Filter '*.exe' -File |
            Where-Object { $_.BaseName -notmatch '^build[-_]script' }
    )
    if ($candidates.Count -eq 0) {
        throw 'target/release 里没有 .exe。要么应用壳 crate 还没写（app-shell 负责），要么它没有二进制目标。'
    }

    $preferredNames = @('runtoy', 'runtoy-app', 'Runtoy')
    $exe = $candidates | Where-Object { $_.BaseName -in $preferredNames } | Select-Object -First 1
    if (-not $exe) {
        if ($candidates.Count -eq 1) {
            $exe = $candidates[0]
        }
        else {
            $list = ($candidates | ForEach-Object { $_.Name }) -join ', '
            throw "target/release 里有多个候选 exe（$list），无法判断哪个是主程序。请用 -ExePath 显式指定。"
        }
    }
}

Write-Host "    exe: $($exe.FullName)" -ForegroundColor DarkGray
Write-Host ("    大小: {0:N0} 字节" -f $exe.Length) -ForegroundColor DarkGray
if ($exe.Length -lt 10240) {
    Write-Host '    警告：这个 exe 小于 10 KB，可能不是真正的应用壳。' -ForegroundColor Yellow
}

# ---------------------------------------------------------------------------
# 4. 铺 stage 目录
# ---------------------------------------------------------------------------
Write-Step "铺 stage 目录：$stageDir"

if (Test-Path -LiteralPath $stageDir) {
    Remove-Item -LiteralPath $stageDir -Recurse -Force
}
New-Item -ItemType Directory -Path $stageDir -Force | Out-Null

Copy-Item -LiteralPath $exe.FullName -Destination (Join-Path $stageDir $exe.Name) -Force
Write-Host "    + $($exe.Name)" -ForegroundColor DarkGray

# 常见资源目录：存在才拷，不存在不报错。
foreach ($resourceName in @('assets', 'resources', 'themes', 'ui')) {
    $src = Join-Path $repoRoot $resourceName
    if (Test-Path -LiteralPath $src -PathType Container) {
        Copy-Item -LiteralPath $src -Destination $stageDir -Recurse -Force
        Write-Host "    + $resourceName/" -ForegroundColor DarkGray
    }
}

# 额外指定的目录 / 文件
foreach ($extra in $ExtraResources) {
    if (-not $extra) { continue }
    $src = $extra
    if (-not [System.IO.Path]::IsPathRooted($extra)) { $src = Join-Path $repoRoot $extra }
    if (-not (Test-Path -LiteralPath $src)) {
        throw "-ExtraResources 指定的路径不存在：$src"
    }
    Copy-Item -LiteralPath $src -Destination $stageDir -Recurse -Force
    Write-Host "    + $extra" -ForegroundColor DarkGray
}

# 文档附件
foreach ($docName in @('README.md', 'LICENSE', 'LICENSE.md')) {
    $src = Join-Path $repoRoot $docName
    if (Test-Path -LiteralPath $src -PathType Leaf) {
        Copy-Item -LiteralPath $src -Destination $stageDir -Force
        Write-Host "    + $docName" -ForegroundColor DarkGray
    }
}

# 便携版说明，直接写进包里，用户解压第一眼就能看到。
$stamp = (Get-Date).ToUniversalTime().ToString('yyyy-MM-dd HH:mm:ss')
$readmeBody = @"
Runtoy $Version (portable / x64)
================================

使用方法
  1. 双击 $($exe.Name) 启动
  2. 用全局热键唤起命令面板（默认 Win+Alt+Space，可在设置里改）
  3. 不需要时删掉整个目录即可，不写注册表

注意
  * 这是便携版，换机器把整个目录拷过去就行
  * 配置文件在 %APPDATA%\Runtoy\config.toml，便携版也会用它
  * 需要 WebView2 运行时（Windows 11 自带；Windows 10 可能需要单独装一次）

版本 $Version，构建于 $stamp UTC
"@
Set-Content -LiteralPath (Join-Path $stageDir 'PORTABLE-README.txt') -Value $readmeBody -Encoding utf8

$stagedCount = @(Get-ChildItem -LiteralPath $stageDir -Recurse -File).Count
if ($stagedCount -eq 0) { throw 'stage 目录是空的，打包中止。' }
Write-Host "    共 $stagedCount 个文件" -ForegroundColor DarkGray

# ---------------------------------------------------------------------------
# 5. 压 zip
# ---------------------------------------------------------------------------
Write-Step "压缩：$zipPath"

New-Item -ItemType Directory -Path $distDir -Force | Out-Null
if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }

# -Path "<stage>\*" 让 zip 根目录直接是文件，而不是再嵌套一层同名目录。
Compress-Archive -Path (Join-Path $stageDir '*') -DestinationPath $zipPath -CompressionLevel Optimal -Force

if (-not (Test-Path -LiteralPath $zipPath)) {
    throw "Compress-Archive 没报错但 zip 不存在：$zipPath"
}

# ---------------------------------------------------------------------------
# 6. 校验：解压回来确认里面真有 exe
# ---------------------------------------------------------------------------
Write-Step '校验 zip 内容'

$zipInfo = Get-Item -LiteralPath $zipPath
if ($zipInfo.Length -lt 4096) {
    throw "zip 只有 $($zipInfo.Length) 字节，明显是空包。打包失败。"
}

$verifyRoot = [System.IO.Path]::GetTempPath()
$verifyDir = Join-Path $verifyRoot ('runtoy-verify-' + (Get-Random))
try {
    Expand-Archive -LiteralPath $zipPath -DestinationPath $verifyDir -Force
    $verifiedFiles = @(Get-ChildItem -LiteralPath $verifyDir -Recurse -File)
    if ($verifiedFiles.Count -eq 0) {
        throw 'zip 解开是空的，打包失败。'
    }
    $exeInZip = $verifiedFiles | Where-Object { $_.Name -eq $exe.Name } | Select-Object -First 1
    if (-not $exeInZip) {
        $names = ($verifiedFiles | ForEach-Object { $_.Name }) -join ', '
        throw "zip 里没有 $($exe.Name)。内容：$names"
    }
    Write-Host "    zip 内文件数: $($verifiedFiles.Count)（含 $($exe.Name)）" -ForegroundColor DarkGray
}
finally {
    if (Test-Path -LiteralPath $verifyDir) {
        Remove-Item -LiteralPath $verifyDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

$hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()

Write-Host ''
Write-Host '  ------------------------------------------------------------' -ForegroundColor Green
Write-Host '  便携包完成' -ForegroundColor Green
Write-Host "  文件: $zipPath" -ForegroundColor White
Write-Host ("  大小: {0:N2} MB" -f ($zipInfo.Length / 1MB)) -ForegroundColor White
Write-Host "  SHA256: $hash" -ForegroundColor White
Write-Host "  stage 目录（安装包会复用）: $stageDir" -ForegroundColor DarkGray
Write-Host '  ------------------------------------------------------------' -ForegroundColor Green
exit 0
