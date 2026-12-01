#Requires -Version 7.0
<#
.SYNOPSIS
    解析出本次发布要用的版本号，只往 stdout 打一行。

.DESCRIPTION
    优先级（高 -> 低）：

        1. -Explicit 参数（workflow_dispatch 手动输入的 version，带不带 v 都行）
        2. -Tag 参数指定的 tag 名（push tag 触发时是 refs/tags/v0.1.0）
        3. 仓库根 Cargo.toml 的 [workspace.package] version，其次 [package] version
        4. cargo metadata（只在前面都失败时兜底）
        5. 全都没有 -> 抛错，绝不给一个 fabricated 的版本号

    CI 和本地用的是同一份逻辑，避免"本地打出 0.1.0、CI 打出 0.0.0"这种事。

.PARAMETER Explicit
    显式指定的版本号，例如 "0.1.0" 或 "v0.1.0"。

.PARAMETER Tag
    Git ref，例如 "refs/tags/v0.1.0" 或 "v0.1.0"。

.EXAMPLE
    $v = & ./scripts/resolve-version.ps1 -Tag 'refs/tags/v0.1.0'

.EXAMPLE
    ./scripts/resolve-version.ps1 -Explicit '0.2.0-rc1'

.NOTES
    维护者：ci-release。
#>
[CmdletBinding()]
param(
    [string]$Explicit = '',
    [string]$Tag = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $repoRoot) { $repoRoot = (Get-Location).Path }

$semverPattern = '^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$'

function Normalize-Version {
    param([string]$Value)
    if (-not $Value) { return '' }
    $v = $Value.Trim()
    # refs/tags/v0.1.0 -> v0.1.0
    if ($v -like 'refs/tags/*') { $v = $v.Substring('refs/tags/'.Length) }
    if ($v.StartsWith('refs/heads/')) { $v = $v.Substring('refs/heads/'.Length) }
    if ($v.StartsWith('v') -or $v.StartsWith('V')) { $v = $v.Substring(1) }
    return $v.Trim()
}

function Test-Semver {
    param([string]$Value)
    return [bool]($Value -match $semverPattern)
}

$resolved = ''
$source = ''

# 1. 显式参数
$candidate = Normalize-Version $Explicit
if ($candidate -and (Test-Semver $candidate)) {
    $resolved = $candidate
    $source = 'workflow_dispatch input (-Explicit)'
}

# 2. tag
if (-not $resolved) {
    $candidate = Normalize-Version $Tag
    if ($candidate -and (Test-Semver $candidate)) {
        $resolved = $candidate
        $source = "git tag (-Tag = $Tag)"
    }
    elseif ($candidate) {
        Write-Host "警告：tag '$Tag' 规范化成 '$candidate' 后不是合法 semver，忽略。" -ForegroundColor Yellow
    }
}

# 3. 直接解析 Cargo.toml（不依赖 cargo 是否存在）
if (-not $resolved) {
    $manifest = Join-Path $repoRoot 'Cargo.toml'
    if (Test-Path -LiteralPath $manifest) {
        $section = ''
        foreach ($line in (Get-Content -LiteralPath $manifest -Encoding utf8)) {
            $trimmed = $line.Trim()
            if ($trimmed -match '^\[(.+)\]$') {
                $section = $Matches[1].Trim()
                continue
            }
            if ($section -in @('workspace.package', 'package')) {
                if ($trimmed -match '^version\s*=\s*"([^"]+)"') {
                    $candidate = $Matches[1].Trim()
                    if (Test-Semver $candidate) {
                        $resolved = $candidate
                        $source = "Cargo.toml [$section] version"
                        break
                    }
                }
            }
        }
    }
}

# 4. cargo metadata 兜底
if (-not $resolved) {
    $cargo = Get-Command 'cargo' -CommandType Application -ErrorAction SilentlyContinue
    if ($cargo) {
        $manifest = Join-Path $repoRoot 'Cargo.toml'
        $raw = & cargo metadata --no-deps --format-version 1 --manifest-path $manifest | Out-String
        if ($LASTEXITCODE -eq 0 -and $raw.Trim()) {
            try {
                $meta = $raw | ConvertFrom-Json
                $packages = @($meta.packages)
                $app = $packages | Where-Object { $_.name -eq 'runtoy-app' } | Select-Object -First 1
                if (-not $app) { $app = $packages | Select-Object -First 1 }
                if ($app -and (Test-Semver $app.version)) {
                    $resolved = $app.version
                    $source = "cargo metadata ($($app.name))"
                }
            }
            catch {
                Write-Host "警告：cargo metadata 输出解析失败：$($_.Exception.Message)" -ForegroundColor Yellow
            }
        }
    }
}

if (-not $resolved) {
    Write-Host '无法确定版本号。' -ForegroundColor Red
    Write-Host '仓库根 Cargo.toml 里应当有 [workspace.package] version = "0.1.0"。' -ForegroundColor Red
    Write-Host '手动触发 workflow_dispatch 时也可以直接填 version 输入框。' -ForegroundColor Yellow
    throw 'resolve-version: 找不到任何可信的版本号来源。'
}

Write-Host "版本号 = $resolved  (来源: $source)" -ForegroundColor DarkGray
# 只往 stdout 打这一行，CI 侧取最后一行非空输出。
Write-Output $resolved
