#Requires -Version 7.0
<#
.SYNOPSIS
    打安装包：Runtoy-<version>-x64-setup.exe（Inno Setup 6）

.DESCRIPTION
    为什么用 Inno Setup 而不是 WiX / cargo-wix，见 docs/03-ci-and-release.md 第 9 节。
    一句话：WiX 需要手写 XML 描述目录树和组件 ID，cargo-wix 还要求本地有 cargo；Inno
    只要一个源目录 + 一个 .iss，而且天生支持"逐用户安装、不弹 UAC"，对一个托盘小工具
    是最合适的安装形态。

    流程：

        1. 确保 stage 目录存在（没有就调用 build-portable.ps1 铺一遍）
        2. 找到 ISCC.exe；找不到就 choco install innosetup（幂等）
        3. 跑 ISCC 编译 installer/runtoy-setup.iss
        4. 校验产物存在且大小合理 —— 绝不允许静默产出一个空安装包

.PARAMETER Version
    版本号。留空则调用 scripts/resolve-version.ps1 自动解析。

.PARAMETER StageDir
    已经铺好的源目录。留空则用 dist/Runtoy-<version>-x64-portable。

.PARAMETER IsccPath
    显式指定 ISCC.exe 路径。

.PARAMETER SkipBuild
    透传给 build-portable.ps1，表示不要再跑 cargo build。

.EXAMPLE
    pwsh -NoProfile -File .\scripts\build-installer.ps1

.NOTES
    维护者：ci-release。CI 里的调用点在 .github/workflows/release.yml。
#>
[CmdletBinding()]
param(
    [string]$Version = '',
    [string]$StageDir = '',
    [string]$IsccPath = '',
    [switch]$SkipBuild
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
# 1. 版本号
# ---------------------------------------------------------------------------
Write-Step '解析版本号'
if (-not $Version) {
    $Version = (& (Join-Path $PSScriptRoot 'resolve-version.ps1') | Select-Object -Last 1)
}
if (-not $Version) { throw '版本号为空，打包中止。' }
$Version = $Version.Trim()
if ($Version -notmatch '^\d+\.\d+\.\d+') {
    throw "版本号 '$Version' 不像 semver（期望形如 0.1.0）。打包中止。"
}
Write-Host "    版本号: $Version" -ForegroundColor DarkGray

$distDir = Join-Path $repoRoot 'dist'
if (-not $StageDir) {
    $StageDir = Join-Path $distDir "Runtoy-$Version-x64-portable"
}

# ---------------------------------------------------------------------------
# 2. 准备源目录
# ---------------------------------------------------------------------------
Write-Step '准备安装包源目录'

function Test-StageDir {
    param([string]$Dir)
    if (-not (Test-Path -LiteralPath $Dir -PathType Container)) { return $false }
    # Inno 的 [Files] 找不到源文件会直接编译失败，这里提前给出更清楚的报错。
    $exeCount = @(Get-ChildItem -LiteralPath $Dir -Filter '*.exe' -File -Recurse -ErrorAction SilentlyContinue).Count
    return ($exeCount -gt 0)
}

if (-not (Test-StageDir $StageDir)) {
    Write-Host "    $StageDir 还没有内容，先跑一遍 build-portable.ps1 铺出来。" -ForegroundColor DarkGray
    $portableArgs = @{ Version = $Version }
    if ($SkipBuild) { $portableArgs['SkipBuild'] = $true }
    & (Join-Path $PSScriptRoot 'build-portable.ps1') @portableArgs
    if (-not (Test-StageDir $StageDir)) {
        # 便携脚本在没有 cargo 时会以 0 退出，那种情况下 stage 目录依然是空的。
        Write-Host ''
        Write-Host '  ############################################################' -ForegroundColor Yellow
        Write-Host '  #   本机没有 cargo / 没有可用构建产物，安装包做不了。      #' -ForegroundColor Yellow
        Write-Host '  #   退出码 0（不是失败，只是本机不支持）。                 #' -ForegroundColor Yellow
        Write-Host '  ############################################################' -ForegroundColor Yellow
        Write-Host ''
        Write-Host '  安装包由 GitHub Actions 在打 tag 时自动产出。' -ForegroundColor Gray
        Write-Host '  https://github.com/TheZhuDaXian/runtoy/releases' -ForegroundColor White
        Write-Host ''
        exit 0
    }
}

$exeInStage = Get-ChildItem -LiteralPath $StageDir -Filter '*.exe' -File | Select-Object -First 1
if (-not $exeInStage) { throw "源目录里没有 exe：$StageDir" }
Write-Host "    源目录: $StageDir" -ForegroundColor DarkGray
Write-Host "    入口 exe: $($exeInStage.Name)" -ForegroundColor DarkGray

# ---------------------------------------------------------------------------
# 3. 找 ISCC.exe
# ---------------------------------------------------------------------------
Write-Step '定位 Inno Setup 编译器 (ISCC.exe)'

function Update-PathFromRegistry {
    # choco 装完会改注册表里的 PATH，但当前进程的 $env:PATH 还是旧的。
    $machinePath = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $userPath    = [Environment]::GetEnvironmentVariable('Path', 'User')
    $env:PATH = (@($machinePath, $userPath) | Where-Object { $_ }) -join ';'
}

function Find-Iscc {
    param([string]$Explicit)

    if ($Explicit) {
        if (Test-Path -LiteralPath $Explicit -PathType Leaf) { return $Explicit }
        throw "指定的 ISCC.exe 不存在：$Explicit"
    }

    $onPath = Get-Command 'ISCC.exe' -CommandType Application -ErrorAction SilentlyContinue
    if ($onPath) { return $onPath.Source }

    # 注意：不要写 [Environment]::GetEnvironmentVariable('ProgramFiles(x86)') 之外的花样，
    # 这里逐个 root 拼，root 为空就跳过。
    $roots = @(
        [Environment]::GetEnvironmentVariable('ProgramFiles(x86)')
        [Environment]::GetEnvironmentVariable('ProgramFiles')
        [Environment]::GetEnvironmentVariable('LOCALAPPDATA')
    )
    foreach ($root in $roots) {
        if (-not $root) { continue }
        foreach ($sub in @('Inno Setup 6\ISCC.exe', 'Programs\Inno Setup 6\ISCC.exe')) {
            $probe = Join-Path $root $sub
            if (Test-Path -LiteralPath $probe -PathType Leaf) { return $probe }
        }
    }
    return $null
}

$iscc = Find-Iscc -Explicit $IsccPath

if (-not $iscc) {
    $chocoCmd = Get-Command 'choco' -CommandType Application -ErrorAction SilentlyContinue
    if (-not $chocoCmd) {
        throw @'
找不到 Inno Setup 的 ISCC.exe，而且本机也没有 choco，安装包无法构建。

修法（任选其一）：
  1. 装 Inno Setup 6:  https://jrsoftware.org/isdl.php
     装完重新执行本脚本（默认路径是 Program Files (x86)\Inno Setup 6）
  2. 用 -IsccPath 显式指定 ISCC.exe 的位置
  3. 装 choco 之后重跑本脚本，它会自动执行 choco install innosetup
'@
    }

    Write-Host '    没找到 ISCC.exe，尝试 choco install innosetup（已装过会直接返回，幂等）' -ForegroundColor Yellow
    & choco install innosetup -y --no-progress
    $chocoCode = $LASTEXITCODE
    Update-PathFromRegistry

    # choco 退出码：0 = 成功；1641 / 3010 = 成功但需要重启；其他 = 失败。
    if ($chocoCode -notin @(0, 1641, 3010)) {
        throw "choco install innosetup 失败（exit $chocoCode）。安装包无法构建，本次发布中止。"
    }

    $iscc = Find-Iscc -Explicit ''
    if (-not $iscc) {
        throw @'
choco 报告成功，但仍然找不到 ISCC.exe。

这通常意味着 choco 装到了非默认目录，或者 PATH 没刷新。
请用 -IsccPath 显式指定，例如：
    pwsh -File .\scripts\build-installer.ps1 -IsccPath 'C:\Program Files (x86)\Inno Setup 6\ISCC.exe'
'@
    }
}

Write-Host "    ISCC: $iscc" -ForegroundColor DarkGray

# ---------------------------------------------------------------------------
# 4. 编译安装包
# ---------------------------------------------------------------------------
$issPath = Join-Path $repoRoot 'installer/runtoy-setup.iss'
if (-not (Test-Path -LiteralPath $issPath -PathType Leaf)) {
    throw "找不到 Inno Setup 脚本：$issPath"
}

New-Item -ItemType Directory -Path $distDir -Force | Out-Null
$expected = Join-Path $distDir "Runtoy-$Version-x64-setup.exe"
if (Test-Path -LiteralPath $expected) { Remove-Item -LiteralPath $expected -Force }

Write-Step "编译安装包：$expected"

# 参数通过环境变量传给 .iss（比 /D 命令行省心：路径里有空格、括号、中文都不会被吃掉）。
# 脚本进程结束后环境变量自然消失，不会污染用户环境。
$env:RUNTOY_APP_VERSION = $Version
$env:RUNTOY_STAGE_DIR   = $StageDir
$env:RUNTOY_OUTPUT_DIR  = $distDir
$env:RUNTOY_APP_EXE     = $exeInStage.Name

try {
    & $iscc $issPath
    $isccCode = $LASTEXITCODE
}
finally {
    Remove-Item Env:\RUNTOY_APP_VERSION, Env:\RUNTOY_STAGE_DIR, Env:\RUNTOY_OUTPUT_DIR, Env:\RUNTOY_APP_EXE -ErrorAction SilentlyContinue
}

if ($isccCode -ne 0) {
    throw "ISCC 编译失败（exit $isccCode）。安装包没有产出，本次发布中止。"
}

# ---------------------------------------------------------------------------
# 5. 校验产物
# ---------------------------------------------------------------------------
Write-Step '校验安装包'

if (-not (Test-Path -LiteralPath $expected)) {
    $found = @(Get-ChildItem -LiteralPath $distDir -Filter '*setup*.exe' -File -ErrorAction SilentlyContinue)
    if ($found.Count -eq 0) {
        throw "ISCC 返回 0 但没有任何安装包产出。检查 $issPath 里的 OutputBaseFilename。"
    }
    $foundNames = ($found | ForEach-Object { $_.Name }) -join ', '
    throw "没有产出预期的文件名 $expected，实际找到：$foundNames"
}

$setupInfo = Get-Item -LiteralPath $expected
# 一个真正的 Inno 安装包不可能小于 100 KB（里面至少有一个 PE 头和安装器 stub）。
if ($setupInfo.Length -lt 102400) {
    throw "安装包只有 $($setupInfo.Length) 字节，明显不完整。打包失败。"
}

$hash = (Get-FileHash -LiteralPath $expected -Algorithm SHA256).Hash.ToLowerInvariant()

Write-Host ''
Write-Host '  ------------------------------------------------------------' -ForegroundColor Green
Write-Host '  安装包完成' -ForegroundColor Green
Write-Host "  文件: $expected" -ForegroundColor White
Write-Host ("  大小: {0:N2} MB" -f ($setupInfo.Length / 1MB)) -ForegroundColor White
Write-Host "  SHA256: $hash" -ForegroundColor White
Write-Host '  ------------------------------------------------------------' -ForegroundColor Green
exit 0
